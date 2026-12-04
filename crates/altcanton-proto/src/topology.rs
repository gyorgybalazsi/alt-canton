//! Piece 3's codec: a signed topology transaction to and from its wire form.
//! Decoding is the untrusted path, and every fixed-width field is checked here
//! so that nothing downstream sees a short key or signature.

use crate::codec::CodecError;
use crate::topology_proto as topo;
use altcanton_model::topology::{Mapping, Op, Permission, TopologyTransaction};
use std::collections::BTreeMap;
use altcanton_model::{PackageId, PartyId, SourceId};
use altcanton_validation::topology::{CoSignature, SignedTopologyTransaction};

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

pub fn member_to_wire(id: &str, key: &Option<[u8; 32]>) -> topo::Member {
    topo::Member { id: id.to_string(), key: key.map(|k| k.to_vec()) }
}

pub fn member_from_wire(m: topo::Member) -> Result<Mapping, CodecError> {
    Ok(Mapping::Member {
        id: m.id,
        key: m.key.map(|k| k.as_slice().try_into()
            .map_err(|_| CodecError::BadLength { field: "Member.key", len: k.len() }))
            .transpose()?,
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

pub fn party_key_to_wire(party: &PartyId, key: &[u8; 32]) -> topo::PartyKey {
    topo::PartyKey { party: party.0.clone(), key: key.to_vec() }
}

pub fn party_key_from_wire(k: topo::PartyKey) -> Result<Mapping, CodecError> {
    let key = k.key.as_slice().try_into()
        .map_err(|_| CodecError::BadLength { field: "PartyKey.key", len: k.key.len() })?;
    Ok(Mapping::PartyKey { party: PartyId(k.party), key })
}

pub fn vetted_package_to_wire(participant: &str, module: &str, package: &PackageId, source: &SourceId) -> topo::VettedPackage {
    topo::VettedPackage { participant: participant.into(), module: module.into(), package: package.0.to_vec(),
        source: source.0.to_vec() }
}

pub fn domain_parameters_to_wire(ledger_time_tolerance_micros: i64, reconciliation_interval_secs: u64)
    -> topo::DomainParameters {
    topo::DomainParameters { ledger_time_tolerance_micros, reconciliation_interval_secs }
}

/// The domain's parameters off the wire. The fold, not the codec, refuses a
/// tolerance that is not positive, as it refuses every other content fault.
pub fn domain_parameters_from_wire(p: topo::DomainParameters) -> Mapping {
    Mapping::DomainParameters { ledger_time_tolerance_micros: p.ledger_time_tolerance_micros,
        reconciliation_interval_secs: p.reconciliation_interval_secs }
}

/// A vetting off the wire. The package and the source are 32 bytes each, as every hash is, so
/// a vetting sent without a source fails here rather than reading as an empty one.
pub fn vetted_package_from_wire(v: topo::VettedPackage) -> Result<Mapping, CodecError> {
    let package = v.package.as_slice().try_into()
        .map_err(|_| CodecError::BadLength { field: "VettedPackage.package", len: v.package.len() })?;
    let source = v.source.as_slice().try_into()
        .map_err(|_| CodecError::BadLength { field: "VettedPackage.source", len: v.source.len() })?;
    Ok(Mapping::VettedPackage { participant: v.participant, module: v.module, package: PackageId(package),
        source: SourceId(source) })
}

pub fn co_signatures_to_wire(c: &[CoSignature]) -> Vec<topo::CoSignature> {
    c.iter().map(|(key, signature)| topo::CoSignature { key: key.to_vec(), signature: signature.to_vec() })
        .collect()
}

/// Every co-signature off the wire, each key 32 bytes and each signature 64.
pub fn co_signatures_from_wire(c: Vec<topo::CoSignature>) -> Result<Vec<CoSignature>, CodecError> {
    c.into_iter().map(|c| {
        let key = c.key.as_slice().try_into()
            .map_err(|_| CodecError::BadLength { field: "CoSignature.key", len: c.key.len() })?;
        let signature = c.signature.as_slice().try_into()
            .map_err(|_| CodecError::BadLength { field: "CoSignature.signature", len: c.signature.len() })?;
        Ok((key, signature))
    }).collect()
}

pub fn encode_topology_transaction_bytes(s: &SignedTopologyTransaction) -> Vec<u8> {
    use prost::Message;
    let mapping = match &s.tx.mapping {
        Mapping::Member { id, key } =>
            topo::topology_transaction::Mapping::Member(member_to_wire(id, key)),
        Mapping::Hosting { party, threshold, hosts } =>
            topo::topology_transaction::Mapping::Hosting(hosting_to_wire(party, *threshold, hosts)),
        Mapping::PartyKey { party, key } =>
            topo::topology_transaction::Mapping::PartyKey(party_key_to_wire(party, key)),
        Mapping::VettedPackage { participant, module, package, source } =>
            topo::topology_transaction::Mapping::VettedPackage(vetted_package_to_wire(participant, module, package, source)),
        Mapping::DomainParameters { ledger_time_tolerance_micros, reconciliation_interval_secs } =>
            topo::topology_transaction::Mapping::DomainParameters(
                domain_parameters_to_wire(*ledger_time_tolerance_micros, *reconciliation_interval_secs)),
    };
    topo::TopologyTransaction {
        kind: TOPOLOGY_KIND.to_string(),
        op: op_to_wire(s.tx.op),
        serial: s.tx.serial,
        mapping: Some(mapping),
        signature: s.signature.to_vec(),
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
        topo::topology_transaction::Mapping::DomainParameters(p) => domain_parameters_from_wire(p),
    };
    let signature = t.signature.as_slice().try_into().map_err(|_| CodecError::BadLength {
        field: "TopologyTransaction.signature", len: t.signature.len() })?;
    let co_signatures = co_signatures_from_wire(t.co_signatures)?;
    Ok(SignedTopologyTransaction { tx: TopologyTransaction { op, serial: t.serial, mapping }, signature,
        co_signatures })
}
