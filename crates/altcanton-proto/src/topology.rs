//! Piece 3's codec: a signed topology transaction to and from its wire form.
//! Decoding is the untrusted path, and every fixed-width field is checked here
//! so that nothing downstream sees a short key or signature.

use crate::codec::CodecError;
use crate::topology_proto as topo;
use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::PartyId;
use altcanton_validation::topology::SignedTopologyTransaction;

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

pub fn hosting_to_wire(party: &PartyId, participant: &str) -> topo::Hosting {
    topo::Hosting { party: party.0.clone(), participant: participant.to_string() }
}

pub fn hosting_from_wire(h: topo::Hosting) -> Mapping {
    Mapping::Hosting { party: PartyId(h.party), participant: h.participant }
}

pub fn encode_topology_transaction_bytes(s: &SignedTopologyTransaction) -> Vec<u8> {
    use prost::Message;
    let mapping = match &s.tx.mapping {
        Mapping::Member { id, key } =>
            topo::topology_transaction::Mapping::Member(member_to_wire(id, key)),
        Mapping::Hosting { party, participant } =>
            topo::topology_transaction::Mapping::Hosting(topo::Hosting {
                party: party.0.clone(), participant: participant.clone() }),
    };
    topo::TopologyTransaction {
        kind: TOPOLOGY_KIND.to_string(),
        op: op_to_wire(s.tx.op),
        serial: s.tx.serial,
        mapping: Some(mapping),
        signature: s.signature.to_vec(),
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
        topo::topology_transaction::Mapping::Hosting(h) => hosting_from_wire(h),
    };
    let signature = t.signature.as_slice().try_into().map_err(|_| CodecError::BadLength {
        field: "TopologyTransaction.signature", len: t.signature.len() })?;
    Ok(SignedTopologyTransaction { tx: TopologyTransaction { op, serial: t.serial, mapping }, signature })
}
