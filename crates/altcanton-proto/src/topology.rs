//! Piece 3's codec: a signed topology transaction to and from its wire form.
//! Decoding is the untrusted path, and every fixed-width field is checked here
//! so that nothing downstream sees a short key or signature.

use crate::codec::CodecError;
use crate::topology_proto as topo;
use altcanton_model::topology::{Mapping, Op, PartyKeys, Permission, TopologyTransaction};
use std::collections::{BTreeMap, BTreeSet};
use altcanton_model::{PackageId, PartyId, SourceId};
use altcanton_model::schema::Version;
use altcanton_validation::topology::{CoSignature, SignedTopologyTransaction};
use altcanton_model::{PublicKey, SigningScheme};
use crate::crypto::{decode_key, decode_present_key, decode_present_signature, encode_key, encode_signature};

/// Field 1 of every topology payload. The decoder refuses anything else, which
/// is what keeps a topology transaction and every other payload apart.
pub const TOPOLOGY_KIND: &str = "topology";

/// An op on the wire: 1 replace, 2 remove.
pub fn op_to_wire(op: Op) -> u32 { match op { Op::Replace => 1, Op::Remove => 2 } }

/// An op off the wire. 0, what a dropped field decodes to, is refused.
pub fn op_from_wire(n: u32) -> Result<Op, CodecError> {
    match n {
        1 => Ok(Op::Replace),
        2 => Ok(Op::Remove),
        n => Err(CodecError::UnknownOp(n)),
    }
}

pub fn member_to_wire(id: &str, key: &Option<PublicKey>) -> topo::Member {
    topo::Member { id: id.to_string(), key: key.as_ref().map(encode_key) }
}

pub fn member_from_wire(m: topo::Member) -> Result<Mapping, CodecError> {
    Ok(Mapping::Member {
        id: m.id,
        key: m.key.as_ref().map(|k| decode_present_key(k, "Member.key")).transpose()?,
    })
}

/// A permission on the wire: 1 observe, 2 confirm, 3 submit.
pub fn permission_to_wire(p: Permission) -> u32 {
    match p { Permission::Observation => 1, Permission::Confirmation => 2, Permission::Submission => 3 }
}

/// A permission off the wire. 0, what a dropped field decodes to, is refused.
pub fn permission_from_wire(n: u32) -> Result<Permission, CodecError> {
    match n {
        1 => Ok(Permission::Observation),
        2 => Ok(Permission::Confirmation),
        3 => Ok(Permission::Submission),
        n => Err(CodecError::UnknownPermission(n)),
    }
}

pub fn hosting_to_wire(party: &PartyId, threshold: u32, hosts: &BTreeMap<String, Permission>) -> topo::Hosting {
    topo::Hosting {
        party: party.0.clone(),
        threshold,
        hosts: hosts.iter().map(|(h, p)| topo::HostEntry {
            participant: h.clone(), permission: permission_to_wire(*p) }).collect(),
    }
}

/// A hosting off the wire. **A participant named twice is refused**, never
/// merged (piece 6, H1), so the map the fold reads is exactly the list sent.
pub fn hosting_from_wire(h: topo::Hosting) -> Result<Mapping, CodecError> {
    let mut hosts = BTreeMap::new();
    for e in h.hosts {
        let permission = permission_from_wire(e.permission)?;
        if hosts.insert(e.participant.clone(), permission).is_some() {
            return Err(CodecError::DuplicateHost(e.participant));
        }
    }
    Ok(Mapping::Hosting { party: PartyId(h.party), threshold: h.threshold, hosts })
}

pub fn party_key_to_wire(party: &PartyId, keys: &PartyKeys) -> topo::PartyKey {
    topo::PartyKey { party: party.0.clone(), keys: keys.keys.iter().map(encode_key).collect(), threshold: keys.threshold }
}

/// A4b: the set off the wire, refusing one key named twice. The keys may come in any
/// order: the signing hash sorts them, so every order signs the same set. The fold
/// checks the threshold against the set's size.
pub fn party_key_from_wire(k: topo::PartyKey) -> Result<Mapping, CodecError> {
    let mut keys = BTreeSet::new();
    for key in &k.keys {
        if !keys.insert(decode_present_key(key, "PartyKey.keys")?) {
            return Err(CodecError::DuplicatePartyKey(k.party));
        }
    }
    Ok(Mapping::PartyKey { party: PartyId(k.party), keys: PartyKeys { threshold: k.threshold, keys } })
}

pub fn vetted_package_to_wire(participant: &str, module: &str, package: &PackageId, version: &Version,
    source: &SourceId) -> topo::VettedPackage
{
    topo::VettedPackage { participant: participant.into(), module: module.into(), package: package.0.to_vec(),
        source: source.0.to_vec(), version: version.to_string() }
}

pub fn domain_parameters_to_wire(ledger_time_tolerance_micros: i64, reconciliation_interval_secs: u64,
    signing_schemes: &BTreeSet<SigningScheme>) -> topo::DomainParameters {
    topo::DomainParameters { ledger_time_tolerance_micros, reconciliation_interval_secs,
        signing_schemes: signing_schemes.iter().map(|s| s.tag()).collect() }
}

/// The domain's parameters off the wire. The fold, not the codec, refuses a
/// tolerance that is not positive, as it refuses every other content fault, an
/// empty set of signing schemes included, which is what a dropped field reads as.
/// A tag that names no scheme is the codec's.
pub fn domain_parameters_from_wire(p: topo::DomainParameters) -> Result<Mapping, CodecError> {
    // A tag sent twice is refused, never merged, as a hosting's host is (piece 6, H1),
    // so one transaction has one encoding.
    let mut signing_schemes = BTreeSet::new();
    for &tag in &p.signing_schemes {
        let scheme = SigningScheme::from_tag(tag)
            .ok_or(CodecError::UnknownScheme { field: "DomainParameters.signing_schemes", tag })?;
        if !signing_schemes.insert(scheme) {
            return Err(CodecError::DuplicateScheme { tag });
        }
    }
    Ok(Mapping::DomainParameters { ledger_time_tolerance_micros: p.ledger_time_tolerance_micros,
        reconciliation_interval_secs: p.reconciliation_interval_secs, signing_schemes })
}

pub fn domain_key_to_wire(key: &PublicKey) -> topo::DomainKey {
    topo::DomainKey { key: Some(encode_key(key)) }
}

/// A rotated topology key off the wire (#306, A4a). A dropped key fails here.
pub fn domain_key_from_wire(k: topo::DomainKey) -> Result<Mapping, CodecError> {
    Ok(Mapping::DomainKey { key: decode_key(k.key.as_ref(), "DomainKey.key")? })
}

/// A vetting off the wire. The package and the source are 32 bytes each, as every hash is, so
/// a vetting sent without a source fails here rather than reading as an empty one.
pub fn vetted_package_from_wire(v: topo::VettedPackage) -> Result<Mapping, CodecError> {
    let package = v.package.as_slice().try_into()
        .map_err(|_| CodecError::BadLength { field: "VettedPackage.package", len: v.package.len() })?;
    let source = v.source.as_slice().try_into()
        .map_err(|_| CodecError::BadLength { field: "VettedPackage.source", len: v.source.len() })?;
    let version = Version::parse(&v.version)
        .map_err(|_| CodecError::BadVersion { field: "VettedPackage.version", value: v.version.clone() })?;
    Ok(Mapping::VettedPackage { participant: v.participant, module: v.module, package: PackageId(package),
        version, source: SourceId(source) })
}

pub fn co_signatures_to_wire(c: &[CoSignature]) -> Vec<crate::crypto_proto::Signature> {
    c.iter().map(encode_signature).collect()
}

/// Every co-signature off the wire, each of a known scheme and its length.
pub fn co_signatures_from_wire(c: Vec<crate::crypto_proto::Signature>) -> Result<Vec<CoSignature>, CodecError> {
    c.iter().map(|c| decode_present_signature(c, "TopologyTransaction.co_signatures")).collect()
}

pub fn encode_topology_transaction_bytes(s: &SignedTopologyTransaction) -> Vec<u8> {
    use prost::Message;
    let mapping = match &s.tx.mapping {
        Mapping::Member { id, key } =>
            topo::topology_transaction::Mapping::Member(member_to_wire(id, key)),
        Mapping::Hosting { party, threshold, hosts } =>
            topo::topology_transaction::Mapping::Hosting(hosting_to_wire(party, *threshold, hosts)),
        Mapping::PartyKey { party, keys } =>
            topo::topology_transaction::Mapping::PartyKey(party_key_to_wire(party, keys)),
        Mapping::VettedPackage { participant, module, package, version, source } =>
            topo::topology_transaction::Mapping::VettedPackage(vetted_package_to_wire(participant, module, package, version, source)),
        Mapping::DomainParameters { ledger_time_tolerance_micros, reconciliation_interval_secs, signing_schemes } =>
            topo::topology_transaction::Mapping::DomainParameters(
                domain_parameters_to_wire(*ledger_time_tolerance_micros, *reconciliation_interval_secs, signing_schemes)),
        Mapping::DomainKey { key } => topo::topology_transaction::Mapping::DomainKey(domain_key_to_wire(key)),
    };
    topo::TopologyTransaction {
        kind: TOPOLOGY_KIND.to_string(),
        op: op_to_wire(s.tx.op),
        serial: s.tx.serial,
        mapping: Some(mapping),
        signature: s.signature.as_ref().map(encode_signature),
        co_signatures: co_signatures_to_wire(&s.co_signatures),
    }
    .encode_to_vec()
}

pub fn decode_topology_transaction_bytes(b: &[u8]) -> Result<SignedTopologyTransaction, CodecError> {
    use prost::Message;
    let t = topo::TopologyTransaction::decode(b)?;
    if t.kind != TOPOLOGY_KIND {
        return Err(CodecError::MissingField("TopologyTransaction.kind"));
    }
    let op = op_from_wire(t.op)?;
    let mapping = match t.mapping.ok_or(CodecError::MissingField("TopologyTransaction.mapping"))? {
        topo::topology_transaction::Mapping::Member(m) => member_from_wire(m)?,
        topo::topology_transaction::Mapping::Hosting(h) => hosting_from_wire(h)?,
        topo::topology_transaction::Mapping::PartyKey(k) => party_key_from_wire(k)?,
        topo::topology_transaction::Mapping::VettedPackage(v) => vetted_package_from_wire(v)?,
        topo::topology_transaction::Mapping::DomainParameters(p) => domain_parameters_from_wire(p)?,
        topo::topology_transaction::Mapping::DomainKey(k) => domain_key_from_wire(k)?,
    };
    // #315 R1: absent on an owner's mapping its owners ordered themselves. The fold, not the
    // codec, refuses a domain-owned mapping without one; a present one must still decode.
    let signature = t.signature.as_ref()
        .map(|s| decode_present_signature(s, "TopologyTransaction.signature")).transpose()?;
    let co_signatures = co_signatures_from_wire(t.co_signatures)?;
    Ok(SignedTopologyTransaction { tx: TopologyTransaction { op, serial: t.serial, mapping }, signature,
        co_signatures })
}

/// Whether a message's broadcast envelopes carry a topology transaction beside anything else
/// (#315 R1). **A topology transaction must travel alone**: the mediator and every participant
/// refuse every topology transaction of such a message, and fold the same. Any member may order
/// an owner's mapping since P1, and a participant reads nothing else of a delivery that carries
/// topology.
///
/// **Only broadcast envelopes count**, because every node receives exactly those. An addressed
/// envelope reaches its recipients alone (§7.1), so a rule that counted it would fold on one node
/// and refuse on another. A topology transaction in an addressed envelope never folds: a
/// participant discards it before this rule runs and reads the rest of its message as though it
/// were absent (#430), so the nodes it does not reach read the same, and the mediator refuses it
/// as not a broadcast.
pub fn mixes_topology(envelopes: &[crate::Envelope]) -> bool {
    let (mut topology, mut other) = (false, false);
    for e in envelopes.iter().filter(|e| e.recipients.is_empty()) {
        if decode_topology_transaction_bytes(&e.payload).is_ok() { topology = true } else { other = true }
    }
    topology && other
}
