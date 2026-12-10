//! Piece 3's wire-facing half of a topology transaction: the bytes its domain's
//! topology key signs, the signature check, and the two checks that need the
//! envelope before `Topology::fold` runs the rest (the topology ledger design,
//! section 4).
//!
//! **The domain is signed** (T3, and section 4's fourth bullet), so a
//! transaction signed for one domain fails the signature on every other. That
//! is Canton's reason for binding a trust certificate to its synchronizer.
//! **The key signs a hash**, `H(TOPOLOGY_DS ‖ body)`, so the separator is part
//! of what is signed and joins the others in `hash.rs`.
//!
//! **Piece 5 adds consent** (K7 and K8): the keys a mapping names co-sign the
//! same hash, and the co-signatures present must be exactly the ones the state
//! asks for. The topology key's own signature still runs first.
//!
//! **Since #315 P1 the topology key signs only the domain's own mappings** (R1, Canton's
//! rule, `TopologyMapping.scala`'s `PartyToParticipant.requiredAuthInternal` and
//! `VettedPackages.requiredAuth` in `digital-asset/canton` at `3694e3f`, read 2026-12-08):
//! `Member`, `DomainParameters` and `DomainKey`. On an owner's mapping, a `Hosting`,
//! a `PartyKey` or a `VettedPackage`, its signature is optional: verified when present and
//! the transaction refused when it does not verify, so nothing unchecked is stored (K8).
//! It cannot be refused outright, because every owner mapping ordered before P1 carries it
//! and a chain mediator re-folds its whole history at every start (Q9).
//!
//! **Since #285 A1 every signature here is scheme-tagged and goes through
//! `signature::verify`**, so the topology key's is `verify_strict` too, as
//! every co-signature's already was. A co-signature carries no key: its
//! `signed_by` names one of the keys the consent asks for, and the key a
//! mapping introduces is in the mapping itself, so the fold's consent already
//! holds it (the design's §4.1, "carries the whole key only when the key is
//! new", met by the mapping).

use crate::hash::{hash_with, Hash, TOPOLOGY_DS};
use altcanton_model::canon::{put_bool, put_str, put_u32};
use altcanton_model::topology::{Mapping, Op, Permission, Topology, TopologyRejection, TopologyTransaction};
use altcanton_model::{DomainId, Fingerprint, PublicKey, Signature};
/// Re-exported so that a caller co-signing with [`co_sign`] finds the key type
/// beside it. It is the scheme-agnostic key of [`crate::signature`] (#285, stage B).
pub use crate::signature::SigningKey;
use std::fmt;

/// One consenting key's signature over [`signing_hash`] (K8). Its
/// `signed_by` names the key.
pub type CoSignature = Signature;

/// A topology transaction, the domain topology key's signature over
/// [`signing_hash`], and each consenting key's signature over the same hash
/// (K8).
///
/// **`signature` is `None` only on an owner's mapping** (#315 R1): [`check_and_fold`]
/// refuses a domain-owned mapping without it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SignedTopologyTransaction {
    pub tx: TopologyTransaction,
    pub signature: Option<Signature>,
    pub co_signatures: Vec<CoSignature>,
}

/// What the topology key signs: the canonical bytes of `{domain, op, serial,
/// mapping}` under [`TOPOLOGY_DS`].
///
/// **Every field is length-prefixed or fixed-width**, per `canon`, and each
/// variant opens with its own tag byte, so no two transactions share a body.
pub fn signing_hash(domain: &DomainId, tx: &TopologyTransaction) -> Hash {
    let mut out = Vec::new();
    put_str(&mut out, domain.as_str());
    out.push(match tx.op { Op::Replace => 0x01, Op::Remove => 0x02 });
    put_u32(&mut out, tx.serial);
    match &tx.mapping {
        Mapping::Member { id, key } => {
            out.push(0x01);
            put_str(&mut out, id);
            match key {
                None => put_bool(&mut out, false),
                Some(k) => { put_bool(&mut out, true); k.put(&mut out); }
            }
        }
        // Piece 6 retired tag 0x02, the one-host shape, so no hosting signed
        // before it verifies as a hosting after it.
        Mapping::Hosting { party, threshold, hosts } => {
            out.push(0x04);
            put_str(&mut out, &party.0);
            put_u32(&mut out, *threshold);
            put_u32(&mut out, hosts.len() as u32);
            for (host, permission) in hosts {
                put_str(&mut out, host);
                out.push(match permission {
                    Permission::Observation => 0x01,
                    Permission::Confirmation => 0x02,
                    Permission::Submission => 0x03,
                });
            }
        }
        // 0x09 since the crypto agility design's A4b made a party's key a set with a
        // threshold, so a single key signed under 0x03 never verifies as a set. The
        // keys go in order of their canonical bytes, whatever order a set keeps.
        Mapping::PartyKey { party, keys } => {
            out.push(0x09);
            put_str(&mut out, &party.0);
            put_u32(&mut out, keys.threshold);
            put_u32(&mut out, keys.keys.len() as u32);
            let mut each: Vec<Vec<u8>> = keys.keys.iter().map(|k| { let mut b = Vec::new(); k.put(&mut b); b }).collect();
            each.sort_unstable();
            for k in each { out.extend_from_slice(&k); }
        }
        // 0x06 since #321: a vetting shared 0x04 with a hosting, and a hosting
        // with a 56-byte host and a vetting of a one-byte module could then
        // write the same bytes.
        // 0x0A since the smart contract upgrading design's U1 added the version, so a
        // vetting signed before it carries 0x06 and never verifies as one at a version.
        // 0x08 and 0x09 are the crypto agility design's A4 tags.
        Mapping::VettedPackage { participant, module, package, version, source } => {
            out.push(0x0A);
            put_str(&mut out, participant);
            put_str(&mut out, module);
            out.extend_from_slice(&package.0);
            // A version has one spelling (`Version::parse`), so its text is canonical.
            put_str(&mut out, &version.to_string());
            out.extend_from_slice(&source.0);
        }
        // 0x07 since the crypto agility design's A3 added the signing schemes, so
        // parameters signed before carry 0x05 and never verify as a set of them.
        Mapping::DomainParameters { ledger_time_tolerance_micros, reconciliation_interval_secs, signing_schemes } => {
            out.push(0x07);
            out.extend_from_slice(&ledger_time_tolerance_micros.to_be_bytes());
            out.extend_from_slice(&reconciliation_interval_secs.to_be_bytes());
            put_u32(&mut out, signing_schemes.len() as u32);
            // By tag, ascending, whatever order the enum's variants are declared in.
            let mut tags: Vec<u32> = signing_schemes.iter().map(|s| s.tag()).collect();
            tags.sort_unstable();
            for tag in tags { put_u32(&mut out, tag); }
        }
        // 0x08: the crypto agility design's A4a.
        Mapping::DomainKey { key } => {
            out.push(0x08);
            key.put(&mut out);
        }
    }
    hash_with(TOPOLOGY_DS, &out)
}

/// Sign `tx` for `domain`. The synchronizer's admin call and the tests use it;
/// a chain domain's Solana keypair signs the same hash to the same bytes.
pub fn sign(key: &SigningKey, domain: &DomainId, tx: TopologyTransaction) -> SignedTopologyTransaction {
    let signature = crate::signature::sign(key, &signing_hash(domain, &tx));
    SignedTopologyTransaction { tx, signature: Some(signature), co_signatures: Vec::new() }
}

/// `tx` with no topology key signature and no co-signature yet (#315 R1): the shape an
/// owner's mapping takes when its owners order it themselves. The owners' consent goes into
/// `co_signatures`, through [`co_sign`].
pub fn unsigned(tx: TopologyTransaction) -> SignedTopologyTransaction {
    SignedTopologyTransaction { tx, signature: None, co_signatures: Vec::new() }
}

/// `key`'s consent to `tx` on `domain`: its signature over [`signing_hash`],
/// naming its fingerprint. A Solana keypair signing the same hash gives the
/// same bytes.
pub fn co_sign(key: &SigningKey, domain: &DomainId, tx: &TopologyTransaction) -> CoSignature {
    crate::signature::sign(key, &signing_hash(domain, tx))
}

/// Whether `signed` carries `topology_key`'s signature for `domain`. A key that
/// is not a curve point verifies nothing, and an absent signature is not one.
/// [`check_and_fold`] passes the key in force at the transaction's sequence.
pub fn verify(topology_key: &PublicKey, domain: &DomainId, signed: &SignedTopologyTransaction) -> bool {
    signed.signature.as_ref()
        .is_some_and(|s| crate::signature::verify(topology_key, &signing_hash(domain, &signed.tx), s))
}

/// Why a node refused a topology transaction (T11: logged, stored nowhere).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TopologyCheckError {
    /// Check 1: it was addressed to named recipients. A targeted topology
    /// transaction forks the state between those who received it and those who
    /// did not, which is Canton's stated reason.
    NotBroadcast,
    /// Check 2: the signature does not verify against the domain's topology key in
    /// force at the transaction's sequence (A4a). Present on an owner's mapping, it must
    /// verify all the same (#315 R1).
    BadSignature,
    /// Check 2: a domain-owned mapping (`Member`, `DomainParameters`, `DomainKey`) without
    /// the topology key's signature (#315 R1).
    MissingSignature,
    /// Piece 5's step 3: a key the state requires did not co-sign.
    MissingConsent { key: Fingerprint },
    /// Piece 5's step 3: a co-signature by a key the state does not require,
    /// or a second one by the same key. Nothing unchecked is stored (K8).
    UnexpectedSignature { key: Fingerprint },
    /// Piece 5's step 3: a required key's co-signature does not verify.
    BadCoSignature { key: Fingerprint },
    /// A3: a co-signature by a key whose scheme the domain does not accept: one it
    /// retired, so a party left there can no longer change its key, or one it never
    /// accepted, such as a new key brought in before its scheme is.
    UnacceptedSigner { key: Fingerprint },
    /// A3: a `DomainParameters` that would stop accepting the topology key's own scheme.
    /// The domain rotates its topology key first (stage A4a).
    TopologyKeyScheme,
    /// Checks 3 to 6, from the fold.
    Refused(TopologyRejection),
}

impl fmt::Display for TopologyCheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TopologyCheckError::NotBroadcast => write!(f, "a topology transaction must be a broadcast"),
            TopologyCheckError::BadSignature =>
                write!(f, "the signature does not verify against this domain's topology key"),
            TopologyCheckError::MissingSignature =>
                write!(f, "the domain's own mappings need its topology key's signature, and this has none"),
            TopologyCheckError::MissingConsent { key } =>
                write!(f, "key {key} did not co-sign, and this transaction needs it"),
            TopologyCheckError::UnexpectedSignature { key } =>
                write!(f, "key {key} co-signed, and this transaction does not ask it to"),
            TopologyCheckError::BadCoSignature { key } =>
                write!(f, "the co-signature by key {key} does not verify"),
            TopologyCheckError::UnacceptedSigner { key } =>
                write!(f, "key {key} co-signed, and the domain does not accept its scheme"),
            TopologyCheckError::TopologyKeyScheme =>
                write!(f, "the domain cannot stop accepting its topology key's scheme"),
            TopologyCheckError::Refused(r) => write!(f, "{r}"),
        }
    }
}

impl std::error::Error for TopologyCheckError {}

/// Piece 5's step 3: the co-signatures on `signed` are exactly the ones
/// `topology`'s latest state asks for, and each verifies. Then the fold.
///
/// **No separate curve-point check exists, because consent subsumes it.** A
/// mapping that introduces a key always needs that key's own signature (K6,
/// K7), and a key off the curve verifies nothing, so it fails here as
/// `BadCoSignature`.
///
/// **The topology key's signature is not checked here**, so `rebuild_topology`
/// can run this over a participant's own store; [`check_and_fold`] checks it
/// first.
pub fn consent_and_fold(
    topology: &mut Topology,
    domain: &DomainId,
    seq: u64,
    signed: &SignedTopologyTransaction,
) -> Result<(), TopologyCheckError> {
    check_consent(topology, domain, signed)?;
    topology.fold(seq, signed.tx.clone()).map_err(TopologyCheckError::Refused)
}

/// Piece 5's step 3 alone, changing nothing: [`consent_and_fold`] without the fold. The
/// synchronizer's admin call dry-runs with it and `Topology::check_fold` against its live
/// state, rather than a copy of the whole topology per call (#315 R7).
pub fn check_consent(
    topology: &Topology,
    domain: &DomainId,
    signed: &SignedTopologyTransaction,
) -> Result<(), TopologyCheckError> {
    use std::collections::{BTreeMap, BTreeSet};
    let consent = topology.consent(&signed.tx).map_err(TopologyCheckError::Refused)?;
    // Each key that may sign, by the fingerprint a co-signature names it with.
    let allowed: BTreeMap<Fingerprint, PublicKey> =
        consent.allowed().into_iter().map(|k| (k.fingerprint(), k)).collect();
    let mut present = BTreeSet::new();
    for co in &signed.co_signatures {
        let fp = co.signed_by();
        if !present.insert(fp) || !allowed.contains_key(&fp) {
            return Err(TopologyCheckError::UnexpectedSignature { key: fp });
        }
    }
    if let Some(key) = consent.all.iter().find(|k| !present.contains(&k.fingerprint())) {
        return Err(TopologyCheckError::MissingConsent { key: key.fingerprint() });
    }
    // Each either-or clause (piece 6, H7) needs one of its quorums met: one key, or
    // the threshold of an external party's key set (A4b).
    for clause in &consent.any {
        if let Some(key) = clause.first().and_then(|q| q.keys.first())
            && !clause.iter().any(|q| q.met_by(|k| present.contains(&k.fingerprint())))
        {
            return Err(TopologyCheckError::MissingConsent { key: key.fingerprint() });
        }
    }
    let hash = signing_hash(domain, &signed.tx);
    let accepted = topology.signing_schemes_latest();
    for co in &signed.co_signatures {
        let fp = co.signed_by();
        if !accepted.contains(&allowed[&fp].scheme()) {
            return Err(TopologyCheckError::UnacceptedSigner { key: fp });
        }
        if !crate::signature::verify(&allowed[&fp], &hash, co) {
            return Err(TopologyCheckError::BadCoSignature { key: fp });
        }
    }
    Ok(())
}

/// A3: `tx` leaves the domain accepting its topology key's own scheme. Only a check that
/// holds that key can run it: `check_and_fold`, and the admin call's dry run, so an
/// operator's mistake costs no sequence. Since A4a `topology_key` is the key in force once
/// every fold so far takes effect, [`Topology::topology_key_latest`]: a rotation earlier in
/// the same batch frees the old key's scheme.
pub fn check_topology_key_scheme(topology_key: &PublicKey, tx: &TopologyTransaction)
    -> Result<(), TopologyCheckError>
{
    match Topology::signing_schemes_after(tx) {
        Some(s) if !s.contains(&topology_key.scheme()) => Err(TopologyCheckError::TopologyKeyScheme),
        _ => Ok(()),
    }
}

/// The design's section 4, in order: the broadcast rule, the signature, piece
/// 5's consent, then the fold's checks. The signature is required on a domain-owned
/// mapping and verified wherever present (#315 R1). On success `topology` holds `signed`
/// from `seq + 1`; on any failure it is unchanged.
///
/// **The signature runs second, before the state checks.** Canton checks
/// authorization last because its validator mutates a cache first; the fold
/// here mutates nothing until every check has passed.
///
/// **`genesis_key` is the topology key a node is configured with** (A4a). The
/// signature is checked against the key in force at `seq`, which is the genesis key
/// until a `DomainKey` takes effect. A rotation ordered at `seq` takes effect from
/// `seq + 1`, so every transaction ordered beside it is still the old key's.
pub fn check_and_fold(
    topology: &mut Topology,
    domain: &DomainId,
    genesis_key: &PublicKey,
    seq: u64,
    signed: &SignedTopologyTransaction,
    broadcast: bool,
) -> Result<(), TopologyCheckError> {
    if !broadcast { return Err(TopologyCheckError::NotBroadcast); }
    match &signed.signature {
        Some(_) if !verify(&topology.topology_key(genesis_key, seq), domain, signed) =>
            return Err(TopologyCheckError::BadSignature),
        None if signed.tx.mapping.domain_owned() => return Err(TopologyCheckError::MissingSignature),
        _ => {}
    }
    check_topology_key_scheme(&topology.topology_key_latest(genesis_key), &signed.tx)?;
    consent_and_fold(topology, domain, seq, signed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::topology::default_signing_schemes;
    use altcanton_model::{PackageId, PartyId, SigningScheme, SourceId};
    fn v(s: &str) -> altcanton_model::schema::Version { altcanton_model::schema::Version::parse(s).unwrap() }

    fn domain(s: &str) -> DomainId { DomainId::new(s).unwrap() }
    fn key() -> SigningKey { SigningKey::from_bytes(&[3; 32]) }
    fn pubkey() -> PublicKey { crate::signature::public_key(&key()) }
    /// A member's or a party's own key, distinct per seed.
    fn own(seed: u8) -> SigningKey { SigningKey::from_bytes(&[seed; 32]) }
    /// A party as the fold names it, `name::fingerprint` (K12), under the key
    /// that creates it: alice and carol are local to p1 (seed 11), bob is
    /// external under seed 21. Any other name stays plain.
    fn p(s: &str) -> PartyId {
        match s {
            "alice" | "carol" => PartyId::with_fingerprint(s, &crate::signature::public_key(&own(11))),
            "bob" => PartyId::with_fingerprint(s, &crate::signature::public_key(&own(21))),
            other => PartyId(other.into()),
        }
    }

    fn member(serial: u32, id: &str, k: &SigningKey) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::Member { id: id.into(), key: Some(crate::signature::public_key(k)) } }
    }

    fn hosting(op: Op, serial: u32, party: &str, participant: &str) -> TopologyTransaction {
        TopologyTransaction { op, serial, mapping: Mapping::single_host(p(party), participant) }
    }

    fn party_key(op: Op, serial: u32, party: &str, k: &SigningKey) -> TopologyTransaction {
        TopologyTransaction { op, serial, mapping: Mapping::PartyKey { party: p(party), keys: altcanton_model::topology::PartyKeys::single(crate::signature::public_key(k)) } }
    }

    /// `tx` signed by the topology key and co-signed by `co`.
    fn signed(d: &DomainId, tx: TopologyTransaction, co: &[&SigningKey]) -> SignedTopologyTransaction {
        let co_signatures = co.iter().map(|k| co_sign(k, d, &tx)).collect();
        SignedTopologyTransaction { co_signatures, ..sign(&key(), d, tx) }
    }

    fn fold(t: &mut Topology, d: &DomainId, seq: u64, s: &SignedTopologyTransaction) -> Result<(), TopologyCheckError> {
        check_and_fold(t, d, &pubkey(), seq, s, true)
    }

    /// A domain with member p1 (key seed 11) from 1 and alice on it from 2.
    fn ledger(d: &DomainId) -> Topology {
        let mut t = Topology::genesis();
        fold(&mut t, d, 0, &signed(d, member(1, "p1", &own(11)), &[&own(11)])).unwrap();
        fold(&mut t, d, 1, &signed(d, hosting(Op::Replace, 1, "alice", "p1"), &[&own(11)])).unwrap();
        t
    }

    fn domain_key(serial: u32, k: &SigningKey) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::DomainKey { key: crate::signature::public_key(k) } }
    }

    /// `tx` signed by `signer` in place of the genesis topology key, co-signed by `co`.
    fn signed_by(d: &DomainId, signer: &SigningKey, tx: TopologyTransaction, co: &[&SigningKey]) -> SignedTopologyTransaction {
        let co_signatures = co.iter().map(|k| co_sign(k, d, &tx)).collect();
        SignedTopologyTransaction { co_signatures, ..sign(signer, d, tx) }
    }

    /// #306 A4a: a rotation signed by the key in force and co-signed by the new key folds.
    /// From the next sequence the new key signs, and the old key's signature is refused;
    /// a transaction ordered beside the rotation is still the old key's.
    #[test]
    fn a_rotated_topology_key_signs_from_the_next_sequence() {
        let d = domain("a");
        let mut t = ledger(&d);
        let next = own(40);
        // The new key must consent: without it the rotation is refused.
        assert_eq!(fold(&mut t, &d, 2, &signed(&d, domain_key(1, &next), &[])),
            Err(TopologyCheckError::MissingConsent { key: crate::signature::public_key(&next).fingerprint() }));
        fold(&mut t, &d, 2, &signed(&d, domain_key(1, &next), &[&next])).unwrap();
        // Ordered at 2 beside it, the old key still signs.
        fold(&mut t, &d, 2, &signed(&d, party_key(Op::Replace, 1, "bob", &own(21)), &[&own(21)])).unwrap();
        // From 3 the old key's signature does not verify, and the new key's does.
        let tx = hosting(Op::Replace, 1, "bob", "p1");
        assert_eq!(fold(&mut t, &d, 3, &signed(&d, tx.clone(), &[&own(11), &own(21)])),
            Err(TopologyCheckError::BadSignature));
        fold(&mut t, &d, 3, &signed_by(&d, &next, tx, &[&own(11), &own(21)])).unwrap();
        assert_eq!(t.hosts(&p("bob"), 4), Some("p1"));
        // And the next rotation is the new key's to sign.
        let third = own(41);
        assert_eq!(fold(&mut t, &d, 4, &signed(&d, domain_key(2, &third), &[&third])),
            Err(TopologyCheckError::BadSignature));
        fold(&mut t, &d, 4, &signed_by(&d, &next, domain_key(2, &third), &[&third])).unwrap();
        assert_eq!(t.topology_key(&pubkey(), 5), crate::signature::public_key(&third));
    }

    #[test]
    fn a_signed_transaction_folds() {
        let d = domain("a");
        let t = ledger(&d);
        assert!(t.members(1).contains_key("p1"));
        assert_eq!(t.hosts(&p("alice"), 2), Some("p1"));
    }

    /// Check 1. The sabotage row for the broadcast rule reddens this.
    #[test]
    fn a_topology_transaction_addressed_to_named_recipients_is_refused() {
        let mut t = Topology::genesis();
        let d = domain("a");
        assert_eq!(check_and_fold(&mut t, &d, &pubkey(), 0, &signed(&d, member(1, "p1", &own(11)), &[&own(11)]), false),
            Err(TopologyCheckError::NotBroadcast));
        assert!(t.members(1).is_empty());
    }

    /// The domain is signed, so a transaction replayed from another domain
    /// fails the signature there.
    #[test]
    fn a_transaction_replayed_from_another_domain_fails_the_signature() {
        let mut t = Topology::genesis();
        let s = signed(&domain("a"), member(1, "p1", &own(11)), &[&own(11)]);
        assert_eq!(fold(&mut t, &domain("b"), 0, &s), Err(TopologyCheckError::BadSignature));
    }

    /// The same for a co-signature: one domain's consent never folds on
    /// another, even under that domain's own topology signature.
    #[test]
    fn a_co_signature_replayed_from_another_domain_fails() {
        let mut t = Topology::genesis();
        let tx = member(1, "p1", &own(11));
        let s = SignedTopologyTransaction { co_signatures: vec![co_sign(&own(11), &domain("a"), &tx)],
            ..sign(&key(), &domain("b"), tx) };
        assert_eq!(fold(&mut t, &domain("b"), 0, &s),
            Err(TopologyCheckError::BadCoSignature { key: crate::signature::public_key(&own(11)).fingerprint() }));
    }

    #[test]
    fn a_transaction_signed_by_another_key_fails_the_signature() {
        let mut t = Topology::genesis();
        let d = domain("a");
        let other = SigningKey::from_bytes(&[4; 32]);
        let s = SignedTopologyTransaction { signature: sign(&other, &d, member(1, "p1", &own(11))).signature,
            ..signed(&d, member(1, "p1", &own(11)), &[&own(11)]) };
        assert_eq!(fold(&mut t, &d, 0, &s), Err(TopologyCheckError::BadSignature));
    }

    /// Every field is under the signature: changing any one of them after
    /// signing fails the check.
    #[test]
    fn every_field_is_signed() {
        let d = domain("a");
        let base = TopologyTransaction { op: Op::Replace, serial: 2,
            mapping: Mapping::Member { id: "p1".into(), key: Some(PublicKey::ed25519([9; 32])) } };
        let s = sign(&key(), &d, base.clone());
        let variants = [
            TopologyTransaction { op: Op::Remove, ..base.clone() },
            TopologyTransaction { serial: 3, ..base.clone() },
            TopologyTransaction { mapping: Mapping::Member { id: "p2".into(), key: Some(PublicKey::ed25519([9; 32])) }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::Member { id: "p1".into(), key: Some(PublicKey::ed25519([8; 32])) }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::Member { id: "p1".into(), key: None }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::single_host(p("p1"), String::new()), ..base.clone() },
            TopologyTransaction { mapping: Mapping::PartyKey { party: p("p1"), keys: altcanton_model::topology::PartyKeys::single(PublicKey::ed25519([9; 32])) }, ..base.clone() },
            TopologyTransaction { mapping: Mapping::VettedPackage { participant: "p1".into(), module: String::new(),
                package: PackageId([9; 32]), version: v("1.0.0"), source: SourceId([9; 32]) }, ..base.clone() },
        ];
        assert!(verify(&pubkey(), &d, &s));
        for tx in variants {
            assert!(!verify(&pubkey(), &d, &SignedTopologyTransaction { tx: tx.clone(), ..s.clone() }),
                "{tx:?} verified under the base transaction's signature");
        }
        let params = |micros| TopologyTransaction {
            mapping: Mapping::DomainParameters { ledger_time_tolerance_micros: micros,
                reconciliation_interval_secs: altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS,
                signing_schemes: default_signing_schemes() }, ..base.clone() };
        assert_ne!(signing_hash(&d, &params(1)), signing_hash(&d, &params(2)));
        let interval = |secs| TopologyTransaction { mapping: Mapping::DomainParameters {
            ledger_time_tolerance_micros: 1, reconciliation_interval_secs: secs,
            signing_schemes: default_signing_schemes() }, ..base.clone() };
        assert_ne!(signing_hash(&d, &interval(1)), signing_hash(&d, &interval(2)));
        // A3: the schemes are signed, so the topology key's set cannot be swapped for another.
        let set = |set: &[SigningScheme]| TopologyTransaction { mapping: Mapping::DomainParameters {
            ledger_time_tolerance_micros: 1, reconciliation_interval_secs: 1,
            signing_schemes: set.iter().copied().collect() }, ..base.clone() };
        let hashes = [set(&[SigningScheme::Ed25519]), set(&[SigningScheme::MlDsa65]),
            set(&[SigningScheme::Ed25519, SigningScheme::MlDsa65])].map(|tx| signing_hash(&d, &tx));
        for (i, a) in hashes.iter().enumerate() {
            for b in &hashes[i + 1..] { assert_ne!(a, b, "two sets of schemes share a signing hash"); }
        }
        // A4b: the threshold and every key of the set are signed.
        let pk = |threshold, keys: &[u8]| TopologyTransaction { mapping: Mapping::PartyKey { party: p("bob"),
            keys: altcanton_model::topology::PartyKeys { threshold,
                keys: keys.iter().map(|b| PublicKey::ed25519([*b; 32])).collect() } }, ..base.clone() };
        let hashes = [pk(1, &[1]), pk(1, &[2]), pk(1, &[1, 2]), pk(2, &[1, 2])].map(|tx| signing_hash(&d, &tx));
        for (i, a) in hashes.iter().enumerate() {
            for b in &hashes[i + 1..] { assert_ne!(a, b, "two party key sets share a signing hash"); }
        }
        let vet = |participant: &str, module: &str, b, s| TopologyTransaction { mapping: Mapping::VettedPackage {
            participant: participant.into(), module: module.into(), package: PackageId([b; 32]),
            version: v("1.0.0"), source: SourceId([s; 32]) }, ..base.clone() };
        let at = |version: &str| TopologyTransaction { mapping: Mapping::VettedPackage {
            participant: "p1".into(), module: "token".into(), package: PackageId([1; 32]),
            version: v(version), source: SourceId([1; 32]) }, ..base.clone() };
        // O2: the source is signed too, so a vetting of one package from another bundle is
        // another transaction. U1: so is the version, so a vetting cannot be replayed at another.
        let hashes = [vet("p1", "token", 1, 1), vet("p2", "token", 1, 1), vet("p1", "iou", 1, 1),
            vet("p1", "token", 2, 1), vet("p1", "token", 1, 2), at("1.0.1"), at("1.0")]
            .map(|tx| signing_hash(&d, &tx));
        for (i, a) in hashes.iter().enumerate() {
            for b in &hashes[i + 1..] { assert_ne!(a, b, "two vettings share a signing hash"); }
        }
    }

    fn schemes(serial: u32, set: &[SigningScheme]) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial, mapping: Mapping::DomainParameters {
            ledger_time_tolerance_micros: altcanton_model::topology::DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
            reconciliation_interval_secs: altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS,
            signing_schemes: set.iter().copied().collect() } }
    }

    /// The crypto agility design, A3: the domain cannot stop accepting its topology key's
    /// scheme, by a replace or otherwise, while it may add schemes beside it.
    #[test]
    fn the_topology_keys_scheme_cannot_be_retired() {
        let d = domain("a");
        let mut t = Topology::genesis();
        assert_eq!(fold(&mut t, &d, 0, &signed(&d, schemes(1, &[SigningScheme::MlDsa65]), &[])),
            Err(TopologyCheckError::TopologyKeyScheme));
        fold(&mut t, &d, 0, &signed(&d, schemes(1, &[SigningScheme::Ed25519, SigningScheme::MlDsa65]), &[])).unwrap();
        assert!(t.accepts(SigningScheme::MlDsa65, 1));
    }

    /// A3: the one retirement a checked domain can make today. ML-DSA-65 is added beside
    /// Ed25519 and taken out again, and from then on no `DomainParameters` brings it back.
    #[test]
    fn a_domain_can_retire_a_scheme_it_added_and_never_take_it_back() {
        let d = domain("a");
        let mut t = Topology::genesis();
        fold(&mut t, &d, 0, &signed(&d, schemes(1, &[SigningScheme::Ed25519, SigningScheme::MlDsa65]), &[])).unwrap();
        fold(&mut t, &d, 1, &signed(&d, schemes(2, &[SigningScheme::Ed25519]), &[])).unwrap();
        assert!(t.accepts(SigningScheme::MlDsa65, 1) && !t.accepts(SigningScheme::MlDsa65, 2));
        assert_eq!(fold(&mut t, &d, 2, &signed(&d, schemes(3, &[SigningScheme::Ed25519, SigningScheme::MlDsa65]), &[])),
            Err(TopologyCheckError::Refused(TopologyRejection::RetiredScheme { scheme: SigningScheme::MlDsa65 })));
    }

    /// A3: once a party's scheme is retired, its key co-signs nothing, so it cannot
    /// remove or rotate its key: the party is frozen. The retirement here is folded
    /// past the topology key's check, which an Ed25519 topology key would refuse until
    /// stage A4a rotates it.
    #[test]
    fn a_key_on_a_retired_scheme_co_signs_nothing() {
        let d = domain("a");
        let mut t = Topology::genesis();
        fold(&mut t, &d, 0, &signed(&d, party_key(Op::Replace, 1, "bob", &own(21)), &[&own(21)])).unwrap();
        t.fold(1, schemes(1, &[SigningScheme::MlDsa65])).unwrap();
        let bob = crate::signature::public_key(&own(21)).fingerprint();
        assert_eq!(fold(&mut t, &d, 2, &signed(&d, party_key(Op::Remove, 2, "bob", &own(21)), &[&own(21)])),
            Err(TopologyCheckError::UnacceptedSigner { key: bob }));
    }

    /// A hosting and a vetting never share a signing hash. Before #321 both
    /// opened with tag 0x04, and this pair wrote the same bytes: the vetting's
    /// one-byte module and its package and source spell the hosting's
    /// threshold, host count, 56-byte host and permission.
    #[test]
    fn a_hosting_and_a_vetting_never_share_a_signing_hash() {
        let d = domain("a");
        let host = "h".repeat(56);
        let hosting = TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::Hosting {
            party: PartyId("p".into()), threshold: 1,
            hosts: std::collections::BTreeMap::from([(host.clone(), Permission::Confirmation)]) } };
        let mut tail = vec![0, 0, 1, 0, 0, 0, 56];
        tail.extend_from_slice(host.as_bytes());
        tail.push(0x02);
        let vetting = TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::VettedPackage {
            participant: "p".into(), module: "\0".into(), package: PackageId(tail[..32].try_into().unwrap()),
            version: v("0"), source: SourceId(tail[32..].try_into().unwrap()) } };
        assert_ne!(signing_hash(&d, &hosting), signing_hash(&d, &vetting));
    }

    /// A refused fold leaves the state as it was, whichever check refused it.
    #[test]
    fn a_state_check_failure_is_reported_and_changes_nothing() {
        let mut t = Topology::genesis();
        let d = domain("a");
        assert_eq!(fold(&mut t, &d, 0, &signed(&d, hosting(Op::Replace, 1, "alice", "p1"), &[&own(11)])),
            Err(TopologyCheckError::Refused(TopologyRejection::UnknownMember { participant: "p1".into() })));
        assert_eq!(t.head(), None);
    }

    /// A key that is not a point on the curve verifies nothing, rather than
    /// panicking on a configured key an operator mistyped.
    #[test]
    fn a_topology_key_off_the_curve_verifies_nothing() {
        let d = domain("a");
        let s = sign(&key(), &d, member(1, "p1", &own(11)));
        let mut bad = [0u8; 32];
        bad[31] = 0x80; bad[0] = 2;
        assert!(!verify(&PublicKey::ed25519(bad), &d, &s));
    }

    /// K7: a member consents to its own admission. The topology key alone no
    /// longer admits anyone.
    #[test]
    fn a_member_admitted_without_its_own_signature_is_refused() {
        let mut t = Topology::genesis();
        let d = domain("a");
        let k11 = crate::signature::public_key(&own(11));
        assert_eq!(fold(&mut t, &d, 0, &signed(&d, member(1, "p1", &own(11)), &[])),
            Err(TopologyCheckError::MissingConsent { key: k11.fingerprint() }));
        assert_eq!(t.head(), None);
    }

    /// K7: hosting needs its participant's consent. The sabotage row that drops
    /// the participant from the required set reddens this.
    #[test]
    fn a_hosting_without_its_participants_consent_is_refused() {
        let d = domain("a");
        let mut t = ledger(&d);
        assert_eq!(fold(&mut t, &d, 2, &signed(&d, hosting(Op::Replace, 1, "carol", "p1"), &[])),
            Err(TopologyCheckError::MissingConsent { key: crate::signature::public_key(&own(11)).fingerprint() }));
        fold(&mut t, &d, 2, &signed(&d, hosting(Op::Replace, 1, "carol", "p1"), &[&own(11)])).unwrap();
    }

    /// K8: a co-signature the mapping does not ask for is refused, and so is a
    /// second one by the same key.
    #[test]
    fn a_co_signature_nobody_asked_for_is_refused() {
        let d = domain("a");
        let mut t = ledger(&d);
        let tx = hosting(Op::Replace, 1, "carol", "p1");
        assert_eq!(fold(&mut t, &d, 2, &signed(&d, tx.clone(), &[&own(11), &own(12)])),
            Err(TopologyCheckError::UnexpectedSignature { key: crate::signature::public_key(&own(12)).fingerprint() }));
        assert_eq!(fold(&mut t, &d, 2, &signed(&d, tx, &[&own(11), &own(11)])),
            Err(TopologyCheckError::UnexpectedSignature { key: crate::signature::public_key(&own(11)).fingerprint() }));
    }

    /// A co-signature in the right place by the wrong key does not verify.
    #[test]
    fn a_forged_co_signature_is_refused() {
        let d = domain("a");
        let mut t = ledger(&d);
        let tx = hosting(Op::Replace, 1, "carol", "p1");
        let k11 = crate::signature::public_key(&own(11));
        let s = SignedTopologyTransaction { co_signatures: vec![Signature::new(k11.scheme(), k11.fingerprint(),
            co_sign(&own(12), &d, &tx).bytes().to_vec()).unwrap()],
            ..sign(&key(), &d, tx) };
        assert_eq!(fold(&mut t, &d, 2, &s), Err(TopologyCheckError::BadCoSignature { key: k11.fingerprint() }));
    }

    /// K6 and K7 together: an external party consents to its own hosting, and
    /// its current key must agree to a rotation. A leaked topology key alone
    /// cannot re-key it.
    #[test]
    fn an_external_party_consents_to_its_hosting_and_its_rotation() {
        let d = domain("a");
        let mut t = ledger(&d);
        fold(&mut t, &d, 2, &signed(&d, party_key(Op::Replace, 1, "bob", &own(21)), &[&own(21)])).unwrap();
        assert_eq!(fold(&mut t, &d, 3, &signed(&d, hosting(Op::Replace, 1, "bob", "p1"), &[&own(11)])),
            Err(TopologyCheckError::MissingConsent { key: crate::signature::public_key(&own(21)).fingerprint() }));
        fold(&mut t, &d, 3, &signed(&d, hosting(Op::Replace, 1, "bob", "p1"), &[&own(11), &own(21)])).unwrap();
        assert_eq!(fold(&mut t, &d, 4, &signed(&d, party_key(Op::Replace, 2, "bob", &own(22)), &[&own(22)])),
            Err(TopologyCheckError::MissingConsent { key: crate::signature::public_key(&own(21)).fingerprint() }));
        fold(&mut t, &d, 4, &signed(&d, party_key(Op::Replace, 2, "bob", &own(22)), &[&own(21), &own(22)])).unwrap();
        assert_eq!(t.party_keys(&p("bob"), 5),
            Some(altcanton_model::topology::PartyKeys::single(crate::signature::public_key(&own(22)))));
    }

    /// K7: either side unhosts alone, and the topology key alone does not.
    #[test]
    fn either_side_unhosts_alone() {
        let d = domain("a");
        let mut t = ledger(&d);
        fold(&mut t, &d, 2, &signed(&d, party_key(Op::Replace, 1, "bob", &own(21)), &[&own(21)])).unwrap();
        fold(&mut t, &d, 3, &signed(&d, hosting(Op::Replace, 1, "bob", "p1"), &[&own(11), &own(21)])).unwrap();
        let unhost = hosting(Op::Remove, 2, "bob", "p1");
        assert!(matches!(fold(&mut t.clone(), &d, 4, &signed(&d, unhost.clone(), &[])),
            Err(TopologyCheckError::MissingConsent { .. })));
        fold(&mut t.clone(), &d, 4, &signed(&d, unhost.clone(), &[&own(11)])).unwrap();
        fold(&mut t.clone(), &d, 4, &signed(&d, unhost.clone(), &[&own(21)])).unwrap();
        fold(&mut t, &d, 4, &signed(&d, unhost, &[&own(11), &own(21)])).unwrap();
    }

    /// Piece 6, H7: each either-or clause needs one of its keys. Dropping two
    /// hosts makes two clauses, and the second host's consent cannot stand in
    /// for the third's. The sabotage row that checks only the first clause
    /// reddens this.
    #[test]
    fn every_either_or_clause_needs_its_own_consent() {
        let d = domain("a");
        let mut t = ledger(&d);
        fold(&mut t, &d, 2, &signed(&d, member(1, "p2", &own(12)), &[&own(12)])).unwrap();
        fold(&mut t, &d, 3, &signed(&d, member(1, "p3", &own(13)), &[&own(13)])).unwrap();
        let hosting = |serial, hosts: &[&str]| TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::Hosting { party: p("carol"), threshold: 1,
                hosts: hosts.iter().map(|h| (h.to_string(), Permission::Confirmation)).collect() } };
        fold(&mut t, &d, 4, &signed(&d, hosting(1, &["p1", "p2", "p3"]), &[&own(11), &own(12), &own(13)])).unwrap();
        let shrink = hosting(2, &["p1"]);
        assert!(matches!(fold(&mut t.clone(), &d, 5, &signed(&d, shrink.clone(), &[&own(12)])),
            Err(TopologyCheckError::MissingConsent { .. })), "p3 never agreed to leave");
        assert!(matches!(fold(&mut t.clone(), &d, 5, &signed(&d, shrink.clone(), &[&own(13)])),
            Err(TopologyCheckError::MissingConsent { .. })), "nor p2");
        fold(&mut t.clone(), &d, 5, &signed(&d, shrink.clone(), &[&own(12), &own(13)])).unwrap();
        fold(&mut t, &d, 5, &signed(&d, shrink, &[&own(11)])).unwrap();
    }

    /// A key off the curve cannot prove possession of itself, so consent
    /// refuses it, and no separate curve check is needed.
    #[test]
    fn a_party_key_off_the_curve_is_refused() {
        let d = domain("a");
        let mut t = ledger(&d);
        let mut bad = [0u8; 32];
        bad[31] = 0x80; bad[0] = 2;
        let bad = PublicKey::ed25519(bad);
        let tx = TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::PartyKey { party: p("bob"), keys: altcanton_model::topology::PartyKeys::single(bad.clone()) } };
        let co = Signature::ed25519(bad.fingerprint(), [0; 64]);
        let s = SignedTopologyTransaction { co_signatures: vec![co], ..sign(&key(), &d, tx) };
        assert_eq!(fold(&mut t, &d, 2, &s), Err(TopologyCheckError::BadCoSignature { key: bad.fingerprint() }));
        assert_eq!(t.party_keys(&p("bob"), 3), None);
    }

    /// `tx` co-signed by `co`, with no topology key signature (#315 R1).
    fn owners_only(d: &DomainId, tx: TopologyTransaction, co: &[&SigningKey]) -> SignedTopologyTransaction {
        let co_signatures = co.iter().map(|k| co_sign(k, d, &tx)).collect();
        SignedTopologyTransaction { co_signatures, ..unsigned(tx) }
    }

    /// #315 R1: an owner's mapping folds on its owners' consent alone. A participant
    /// allocates a local party, vets a package and unhosts the party, and an external party
    /// sets its key, none of them signed by the topology key.
    #[test]
    fn an_owners_mapping_folds_without_the_topology_key() {
        let d = domain("a");
        let mut t = ledger(&d);
        fold(&mut t, &d, 2, &owners_only(&d, hosting(Op::Replace, 1, "carol", "p1"), &[&own(11)])).unwrap();
        assert_eq!(t.hosts(&p("carol"), 3), Some("p1"));
        let vet = TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::VettedPackage {
            participant: "p1".into(), module: "counter".into(), package: PackageId([7; 32]),
            version: v("1.0.0"), source: SourceId([9; 32]) } };
        fold(&mut t, &d, 3, &owners_only(&d, vet, &[&own(11)])).unwrap();
        assert!(t.vets("p1", "counter", &PackageId([7; 32]), 4));
        fold(&mut t, &d, 4, &owners_only(&d, hosting(Op::Remove, 2, "carol", "p1"), &[&own(11)])).unwrap();
        assert_eq!(t.hosts(&p("carol"), 5), None);
        fold(&mut t, &d, 5, &owners_only(&d, party_key(Op::Replace, 1, "bob", &own(21)), &[&own(21)])).unwrap();
        assert!(t.party_keys(&p("bob"), 6).is_some());
    }

    /// #315 R1: the domain's own mappings still need the topology key. The sabotage row that
    /// drops the domain-owned requirement reddens this.
    #[test]
    fn a_domain_owned_mapping_without_the_topology_key_is_refused() {
        let d = domain("a");
        let mut t = ledger(&d);
        assert_eq!(fold(&mut t, &d, 2, &owners_only(&d, member(1, "p2", &own(12)), &[&own(12)])),
            Err(TopologyCheckError::MissingSignature));
        let params = TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::DomainParameters {
            ledger_time_tolerance_micros: 1, reconciliation_interval_secs: 1,
            signing_schemes: default_signing_schemes() } };
        assert_eq!(fold(&mut t, &d, 2, &owners_only(&d, params, &[])), Err(TopologyCheckError::MissingSignature));
        assert_eq!(fold(&mut t, &d, 2, &owners_only(&d, domain_key(1, &own(30)), &[&own(30)])),
            Err(TopologyCheckError::MissingSignature));
        assert_eq!(t.head(), Some(1), "nothing folded");
    }

    /// #315 R1: a topology signature on an owner's mapping is optional, and verified when
    /// present, so nothing unchecked is stored. The sabotage row that skips verifying a present
    /// signature on an owner's mapping reddens this.
    #[test]
    fn an_owners_mapping_whose_present_signature_fails_is_refused() {
        let d = domain("a");
        let mut t = ledger(&d);
        let other = SigningKey::from_bytes(&[4; 32]);
        let tx = hosting(Op::Replace, 1, "carol", "p1");
        let s = SignedTopologyTransaction { signature: sign(&other, &d, tx.clone()).signature,
            ..owners_only(&d, tx.clone(), &[&own(11)]) };
        assert_eq!(fold(&mut t, &d, 2, &s), Err(TopologyCheckError::BadSignature));
        // Signed for another domain: refused too.
        let s = SignedTopologyTransaction { signature: sign(&key(), &domain("b"), tx.clone()).signature,
            ..owners_only(&d, tx.clone(), &[&own(11)]) };
        assert_eq!(fold(&mut t, &d, 2, &s), Err(TopologyCheckError::BadSignature));
        assert_eq!(t.hosts(&p("carol"), 3), None);
        // The topology key's own signature still folds, so a history ordered before P1 re-folds.
        fold(&mut t, &d, 2, &signed(&d, tx, &[&own(11)])).unwrap();
        assert_eq!(t.hosts(&p("carol"), 3), Some("p1"));
    }

    /// #315 R7: `check_consent` and `check_fold` answer as the fold would and change nothing,
    /// so the admin call's dry run needs no copy of the topology.
    #[test]
    fn a_dry_run_answers_as_the_fold_and_changes_nothing() {
        let d = domain("a");
        let t = ledger(&d);
        let ok = owners_only(&d, hosting(Op::Replace, 1, "carol", "p1"), &[&own(11)]);
        assert_eq!(check_consent(&t, &d, &ok), Ok(()));
        assert_eq!(t.check_fold(2, &ok.tx), Ok(()));
        let unconsented = owners_only(&d, hosting(Op::Replace, 1, "carol", "p1"), &[]);
        assert!(matches!(check_consent(&t, &d, &unconsented), Err(TopologyCheckError::MissingConsent { .. })));
        let bad_serial = owners_only(&d, hosting(Op::Replace, 2, "carol", "p1"), &[&own(11)]);
        assert_eq!(t.check_fold(2, &bad_serial.tx),
            Err(TopologyRejection::BadSerial { expected: 1, got: 2 }));
        assert_eq!(t.hosts(&p("carol"), u64::MAX), None);
        assert_eq!(t.head(), Some(1));
    }
}
