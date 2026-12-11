//! Piece 3's store half: a participant records every topology transaction it
//! accepts in its own graph, and rebuilds its topology from there on restart
//! (T10). **Configuration never rebuilds it**: the topology key is the only
//! topology a configuration names.
//!
//! **One `topology_transaction` record per accepted transaction**, its id
//! `[domain, offset, position]`: its domain, the sequence that ordered it as
//! `offset`, and its position among that sequence's topology transactions. It
//! carries its op, serial, mapping and signature, which is absent on an owner's mapping
//! its owners ordered themselves (#315 R1). A hosting or a party key links
//! to its party with `hosts` or `keys`, so the graph answers "which transactions
//! placed alice" without parsing a field.
//!
//! **Piece 5 stores the consent too** (K14): `co_signatures` is one bytes
//! field of canonical, self-delimiting signature records (#285 A1), so `rebuild_topology` can
//! check every one of them again. A record without it was not written by this
//! code, and the rebuild refuses it rather than folding a transaction nobody
//! consented to. A rejected
//! transaction is written nowhere (T11); its sequence still moves the
//! watermark.
//!
//! **The records and the watermark move in one transaction.** A crash between
//! them would either replay a sequence whose transactions are stored, and fold
//! them twice, or skip one whose transactions are not.

use crate::pipeline::{advance_watermark, check_watermark, ApplyOutcome, Position};
use crate::store::ParticipantStore;
use altcanton_model::topology::{Mapping, Op, PartyKeys, Permission, Topology, TopologyTransaction};
use altcanton_model::{DomainId, PackageId, PartyId, PublicKey, Signature, SourceId};
use altcanton_validation::topology::{consent_and_fold, CoSignature, SignedTopologyTransaction};
use altcanton_validation::StoreError;
use altcanton_store::script::{self, bytes, int, opt, rows, string, strings, Script};

fn backend(e: impl std::fmt::Display) -> StoreError { StoreError::Backend(e.to_string()) }

/// The co-signatures as one byte string of canonical signatures back to back,
/// each self-delimiting (#285 A1: its tag, its signer's fingerprint, and its
/// length-prefixed bytes).
fn co_signatures_bytes(c: &[CoSignature]) -> Vec<u8> {
    let mut out = Vec::new();
    for s in c { s.put(&mut out); }
    out
}

fn co_signatures_of(b: &[u8]) -> Result<Vec<CoSignature>, StoreError> {
    Signature::read_all(b).map_err(|e| backend(format!("stored co-signatures do not read back: {e}")))
}

fn key_of(b: &[u8], what: &str) -> Result<PublicKey, StoreError> {
    PublicKey::from_canonical(b).map_err(|e| backend(format!("a stored {what} does not read back: {e}")))
}

fn signature_of(b: &[u8], what: &str) -> Result<Signature, StoreError> {
    match Signature::read(b) {
        Ok((s, [])) => Ok(s),
        Ok(_) => Err(backend(format!("a stored {what} has bytes after it"))),
        Err(e) => Err(backend(format!("a stored {what} does not read back: {e}"))),
    }
}

/// Record the topology transactions `accepted` at `seq` on `domain`, in the
/// order they folded, and advance that domain's watermark past `seq`.
///
/// **The caller folds first and stores only what folded.** An empty slice is a
/// sequence whose every topology transaction was refused, and it still moves
/// the watermark.
pub async fn apply_topology(
    store: &ParticipantStore,
    domain: &DomainId,
    seq: u64,
    accepted: &[SignedTopologyTransaction],
    cursor: Option<&str>,
    record_time: Option<i64>,
) -> Result<ApplyOutcome, StoreError> {
    if let Position::AlreadyPassed = check_watermark(store, domain, seq).await? {
        return Ok(ApplyOutcome::Skipped);
    }
    let mut sc = Script::transaction();
    let d = sc.bind(string(domain.as_str()));
    let off = sc.bind(int(seq as i64));
    for (position, signed) in accepted.iter().enumerate() {
        let (kind, member_id, member_key, party, hosting, party_key) = match &signed.tx.mapping {
            Mapping::Member { id, key } =>
                ("member", Some(id.clone()), key.as_ref().map(PublicKey::canonical), None, None, None),
            Mapping::Hosting { party, threshold, hosts } =>
                ("hosting", None, None, Some(party.0.clone()), Some((*threshold, hosts)), None),
            // #306 A4b: the set's keys back to back, each canonical, and its threshold beside.
            Mapping::PartyKey { party, keys } =>
                ("party_key", None, None, Some(party.0.clone()), None,
                 Some((keys.keys.iter().flat_map(PublicKey::canonical).collect::<Vec<u8>>(), keys.threshold))),
            Mapping::VettedPackage { .. } =>
                ("vetted_package", None, None, None, None, None),
            Mapping::DomainParameters { .. } => ("domain_parameters", None, None, None, None, None),
            Mapping::DomainKey { .. } => ("domain_key", None, None, None, None, None),
        };
        // #306 A4a: a rotated topology key, as its canonical bytes.
        let domain_key = match &signed.tx.mapping {
            Mapping::DomainKey { key } => Some(key.canonical()),
            _ => None,
        };
        let (tolerance, interval, schemes) = match &signed.tx.mapping {
            Mapping::DomainParameters { ledger_time_tolerance_micros, reconciliation_interval_secs, signing_schemes } =>
                (Some(*ledger_time_tolerance_micros), Some(*reconciliation_interval_secs as i64),
                 Some(signing_schemes.iter().map(|s| s.as_str().to_string()).collect::<Vec<_>>())),
            _ => (None, None, None),
        };
        let (participant, module, package, version, source) = match &signed.tx.mapping {
            Mapping::VettedPackage { participant, module, package, version, source } =>
                (Some(participant.clone()), Some(module.clone()), Some(package.0.to_vec()),
                 Some(version.to_string()), Some(source.0.to_vec())),
            _ => (None, None, None, None, None),
        };
        let pos = sc.bind(int(position as i64));
        let op = sc.bind(string(signed.tx.op.as_str()));
        let serial = sc.bind(int(signed.tx.serial as i64));
        let k = sc.bind(string(kind));
        let mid = sc.bind(opt(member_id.map(string)));
        let mkey = sc.bind(opt(member_key.map(bytes)));
        let pty = sc.bind(opt(party.clone().map(string)));
        // Piece 6: a hosting's threshold, and its hosts and their permissions as two
        // lists in the same order, so no separator inside a participant id can split one.
        let thr = sc.bind(opt(hosting.map(|(t, _)| int(t as i64))));
        let hps = sc.bind(opt(hosting.map(|(_, h)| strings(h.keys().cloned()))));
        let hpm = sc.bind(opt(hosting.map(|(_, h)| strings(h.values().map(|p| p.as_str().to_string())))));
        let pkey = sc.bind(opt(party_key.as_ref().map(|(k, _)| bytes(k.clone()))));
        let pthr = sc.bind(opt(party_key.map(|(_, t)| int(t as i64))));
        let ptc = sc.bind(opt(participant.map(string)));
        let md = sc.bind(opt(module.map(string)));
        let pkg = sc.bind(opt(package.map(bytes)));
        let src = sc.bind(opt(source.map(bytes)));
        // The smart contract upgrading design, U1: the build's version, in its one spelling.
        let ver = sc.bind(opt(version.map(string)));
        let tol = sc.bind(opt(tolerance.map(int)));
        let ivl = sc.bind(opt(interval.map(int)));
        // The crypto agility design, A3: the accepted schemes by name, as the CLI spells them.
        let sch = sc.bind(opt(schemes.map(strings)));
        let dkey = sc.bind(opt(domain_key.map(bytes)));
        // #315 R1: absent on an owner's mapping its owners ordered themselves.
        let sig = sc.bind(opt(signed.signature.as_ref().map(|s| bytes(s.canonical()))));
        let co = sc.bind(bytes(co_signatures_bytes(&signed.co_signatures)));
        let t = sc.let_var(format!("type::record('topology_transaction', [{d}, {off}, {pos}])"));
        sc.stmt(format!(
            "CREATE {t} CONTENT {{ domain: {d}, offset: {off}, position: {pos}, op: {op}, \
             serial: {serial}, mapping: {k}, member_id: {mid}, member_key: {mkey}, party: {pty}, \
             threshold: {thr}, hosts: {hps}, permissions: {hpm}, participant: {ptc}, party_keys: {pkey}, \
             party_key_threshold: {pthr}, \
             module: {md}, package: {pkg}, version: {ver}, source: {src}, ledger_time_tolerance_micros: {tol}, \
             reconciliation_interval_secs: {ivl}, signing_schemes: {sch}, domain_key: {dkey}, signature: {sig}, \
             co_signatures: {co} }} RETURN NONE"));
        // The edge's table depends on the mapping: a hosting `hosts` its party, a party
        // key `keys` it, and a member names no party.
        let rel = match kind { "hosting" => Some("hosts"), "party_key" => Some("keys"), _ => None };
        if let (Some(rel), Some(party)) = (rel, party) {
            let p = sc.party(&party);
            sc.relate(rel, &t, &p, &[]);
        }
    }
    advance_watermark(&mut sc, domain, seq, cursor, record_time);
    store.inner.run(sc).await?;
    Ok(ApplyOutcome::Applied)
}

/// Every topology transaction stored for `domain`, with the sequence that
/// ordered it, in the order they folded.
pub async fn stored_topology(store: &ParticipantStore, domain: &DomainId)
    -> Result<Vec<(u64, SignedTopologyTransaction)>, StoreError>
{
    let mut sc = Script::new();
    let d = sc.bind(string(domain.as_str()));
    let i = sc.stmt(format!(
        "SELECT * FROM topology_transaction WHERE domain = {d} ORDER BY offset, position"));
    let mut response = store.inner.run(sc).await?;
    let v = script::take(&mut response, i)?;
    let mut out = Vec::new();
    for r in rows(&v)? {
        let offset = r.i64("offset")?;
        let op = match r.str("op")?.as_str() {
            "replace" => Op::Replace,
            "remove" => Op::Remove,
            other => return Err(backend(format!("a stored topology op is {other:?}"))),
        };
        let serial = r.i64("serial")?;
        let mapping = match r.str("mapping")?.as_str() {
            "member" => {
                let key = r.opt_bytes("member_key")?;
                Mapping::Member {
                    id: r.str("member_id")?,
                    key: key.map(|k| key_of(&k, "member key")).transpose()?,
                }
            }
            "hosting" => {
                let hosts = r.strs("hosts")?;
                let permissions = r.strs("permissions")?;
                if hosts.len() != permissions.len() {
                    return Err(backend(format!("a stored hosting names {} hosts and {} permissions",
                        hosts.len(), permissions.len())));
                }
                let hosts = hosts.into_iter().zip(permissions).map(|(h, p)| Permission::parse(&p)
                    .map(|p| (h, p)).ok_or_else(|| backend(format!("a stored permission is {p:?}"))))
                    .collect::<Result<_, _>>()?;
                let threshold = u32::try_from(r.i64("threshold")?)
                    .map_err(|_| backend("a stored hosting threshold is not a u32"))?;
                Mapping::Hosting { party: PartyId(r.str("party")?), threshold, hosts }
            }
            // #306 A4b is a clean break: a record written before it holds `party_key`, whose
            // co-signatures cover the retired 0x03 hash, so a rebuild could not fold it anyway.
            "party_key" => {
                let threshold = u32::try_from(r.i64("party_key_threshold")?)
                    .map_err(|_| backend("a stored party key threshold is not a u32"))?;
                let b = r.bytes("party_keys")?;
                let mut rest = b.as_slice();
                let mut keys = std::collections::BTreeSet::new();
                while !rest.is_empty() {
                    let (k, tail) = PublicKey::read(rest)
                        .map_err(|e| backend(format!("a stored party key does not read back: {e}")))?;
                    keys.insert(k);
                    rest = tail;
                }
                let keys = PartyKeys { threshold, keys };
                Mapping::PartyKey { party: PartyId(r.str("party")?), keys }
            }
            "vetted_package" => {
                let package = r.bytes("package")?;
                let source = r.bytes("source")?;
                // U1: a vetting stored before the version existed has none, and was signed under
                // another tag, so it is refused rather than read as some default.
                let version = r.str("version")?;
                let version = altcanton_model::schema::Version::parse(&version)
                    .map_err(|_| backend(format!("a stored vetting's version is {version:?}")))?;
                Mapping::VettedPackage {
                    participant: r.str("participant")?,
                    module: r.str("module")?,
                    package: PackageId(package.as_slice().try_into()
                        .map_err(|_| backend("a stored vetted package is not 32 bytes"))?),
                    version,
                    source: SourceId(source.as_slice().try_into()
                        .map_err(|_| backend("a stored vetting's source is not 32 bytes"))?),
                }
            }
            // A record written before the ACS commitments design has no interval, and reads as
            // the default it was folded under.
            "domain_parameters" => {
                // A3: a record written before the set existed has none, and was signed under
                // another separator, so it is refused rather than read as some default.
                let names = r.strs("signing_schemes")?;
                if names.is_empty() { return Err(backend("a stored DomainParameters names no signing scheme")); }
                let signing_schemes = names.iter()
                    .map(|n| altcanton_model::SigningScheme::parse(n)
                        .ok_or_else(|| backend(format!("a stored signing scheme is {n:?}"))))
                    .collect::<Result<_, _>>()?;
                Mapping::DomainParameters {
                    ledger_time_tolerance_micros: r.i64("ledger_time_tolerance_micros")?,
                    reconciliation_interval_secs: r.opt_i64("reconciliation_interval_secs")?
                        .map(|s| s as u64).unwrap_or(altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS),
                    signing_schemes,
                }
            }
            "domain_key" => Mapping::DomainKey { key: key_of(&r.bytes("domain_key")?, "topology key")? },
            other => return Err(backend(format!("a stored topology mapping is {other:?}"))),
        };
        // #315 R1: an owner's mapping may have none. The rebuild never checks it (below), and
        // a domain-owned mapping was refused without one before it was stored.
        let signature = r.opt_bytes("signature")?
            .map(|sig| signature_of(&sig, "topology signature")).transpose()?;
        // **Absent is an error, not an empty list.** A record without
        // `co_signatures` was not written by this code, and reading it as none
        // would fold a transaction whose consent nobody stored.
        let co = r.opt_bytes("co_signatures")?;
        let co = co.ok_or_else(|| backend(format!(
            "the topology transaction stored at sequence {offset} has no co_signatures; \
             this code always writes them")))?;
        out.push((offset as u64, SignedTopologyTransaction {
            tx: TopologyTransaction { op, serial: serial as u32, mapping }, signature,
            co_signatures: co_signatures_of(&co)? }));
    }
    Ok(out)
}

/// The greatest ledger time tolerance any stored `DomainParameters` of `domain` sets, whatever
/// its operation, or `None` when none is stored (issue #407). **It reads the rows, folds nothing,
/// so it needs no genesis**: a domain whose genesis this node no longer holds, a chain domain's
/// included, still answers. Every stored transaction passed the fold before it was written, so
/// reading them unfolded is sound for a bound that only needs "ever held".
pub async fn greatest_stored_tolerance(store: &ParticipantStore, domain: &DomainId)
    -> Result<Option<i64>, StoreError>
{
    Ok(stored_topology(store, domain).await?.into_iter()
        .filter_map(|(_, s)| match s.tx.mapping {
            Mapping::DomainParameters { ledger_time_tolerance_micros, .. } => Some(ledger_time_tolerance_micros),
            _ => None,
        })
        .max())
}

/// `domain`'s topology as this store holds it: `genesis` with every stored
/// transaction folded in order.
///
/// **The topology key's signature is not checked again.** It was checked
/// before the transaction was stored, and the store is this participant's
/// own. **The co-signatures and the fold's checks do run again** (piece 5's
/// section 10), and a stored transaction that no longer passes is a store
/// error: it means the store was written by other code than this, and a
/// participant that guessed past it would judge requests against a topology
/// no other node holds.
pub async fn rebuild_topology(store: &ParticipantStore, domain: &DomainId, genesis: Topology)
    -> Result<Topology, StoreError>
{
    let mut topology = genesis;
    for (seq, signed) in stored_topology(store, domain).await? {
        consent_and_fold(&mut topology, domain, seq, &signed).map_err(|e| backend(format!(
            "the topology transaction stored at sequence {seq} on domain {domain} no longer \
             folds: {e}")))?;
    }
    Ok(topology)
}
