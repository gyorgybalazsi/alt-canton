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

pub fn encode_topology_transaction_bytes(s: &SignedTopologyTransaction) -> Vec<u8> {
    use prost::Message;
    let mapping = match &s.tx.mapping {
        Mapping::Member { id, key } => topo::topology_transaction::Mapping::Member(topo::Member {
            id: id.clone(), key: key.map(|k| k.to_vec()) }),
        Mapping::Hosting { party, participant } =>
            topo::topology_transaction::Mapping::Hosting(topo::Hosting {
                party: party.0.clone(), participant: participant.clone() }),
    };
    topo::TopologyTransaction {
        kind: TOPOLOGY_KIND.to_string(),
        op: match s.tx.op { Op::Replace => 1, Op::Remove => 2 },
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
    let op = match t.op {
        1 => Op::Replace,
        2 => Op::Remove,
        n => return Err(CodecError::UnknownOp(n)),
    };
    let mapping = match t.mapping.ok_or(CodecError::MissingField("TopologyTransaction.mapping"))? {
        topo::topology_transaction::Mapping::Member(m) => Mapping::Member {
            id: m.id,
            key: m.key.map(|k| k.as_slice().try_into()
                .map_err(|_| CodecError::BadLength { field: "Member.key", len: k.len() }))
                .transpose()?,
        },
        topo::topology_transaction::Mapping::Hosting(h) =>
            Mapping::Hosting { party: PartyId(h.party), participant: h.participant },
    };
    let signature = t.signature.as_slice().try_into().map_err(|_| CodecError::BadLength {
        field: "TopologyTransaction.signature", len: t.signature.len() })?;
    Ok(SignedTopologyTransaction { tx: TopologyTransaction { op, serial: t.serial, mapping }, signature })
}
