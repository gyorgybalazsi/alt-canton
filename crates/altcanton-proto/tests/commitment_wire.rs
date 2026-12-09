//! The ACS commitments design's `AcsCommitment` on the wire.
//!
//! **Every fixture value differs from its default**, per this repository's
//! measurement discipline: a zero time, an empty name or an all-zero digest
//! would hide a dropped field. The two times differ from each other too, so a
//! swapped pair fails.

use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::DomainId;
use altcanton_proto::codec::CodecError;
use altcanton_proto::commitment::{decode_acs_commitment_bytes, encode_acs_commitment,
    encode_acs_commitment_bytes};
use altcanton_proto::confirmation::{decode_reassignment_envelope_bytes,
    decode_settlement_notice_bytes, decode_verdict_bytes, decode_view_envelope_bytes,
    encode_settlement_notice_bytes, encode_verdict_bytes, encode_view_envelope_bytes};
use altcanton_proto::confirmation_proto as conf;
use altcanton_proto::topology::{decode_topology_transaction_bytes,
    encode_topology_transaction_bytes};
use altcanton_validation::commitment::AcsCommitment;
use altcanton_validation::topology::SignedTopologyTransaction;
use altcanton_validation::{Hash, ReasonCode, SettlementNotice, Verdict, ViewEnvelope,
    ViewRejection};
use prost::Message;

fn commitment() -> AcsCommitment {
    AcsCommitment {
        domain: DomainId::new("eu").unwrap(),
        sender: "participant-p".into(),
        counter_participant: "participant-q".into(),
        from_exclusive: 1_764_000_029_999_999,
        to_inclusive: 1_764_000_060_000_000,
        digest: Hash([7; 32]),
        signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([9; 32]), [9; 64]),
    }
}

#[test]
fn a_commitment_round_trips() {
    let c = commitment();
    assert_eq!(decode_acs_commitment_bytes(&encode_acs_commitment_bytes(&c)).unwrap(), c);
}

#[test]
fn a_dropped_digest_signature_or_kind_fails_to_decode() {
    let mut w = encode_acs_commitment(&commitment());
    w.digest.clear();
    assert!(matches!(decode_acs_commitment_bytes(&w.encode_to_vec()), Err(CodecError::BadHashLength(0))));
    let mut w = encode_acs_commitment(&commitment());
    w.signature = None;
    assert!(matches!(decode_acs_commitment_bytes(&w.encode_to_vec()),
        Err(CodecError::MissingField("AcsCommitment.signature"))));
    let mut w = encode_acs_commitment(&commitment());
    w.kind.clear();
    assert!(matches!(decode_acs_commitment_bytes(&w.encode_to_vec()), Err(CodecError::MissingField(_))));
    let mut w = encode_acs_commitment(&commitment());
    w.domain = "not a domain!".into();
    assert!(matches!(decode_acs_commitment_bytes(&w.encode_to_vec()), Err(CodecError::BadDomain(_))));
}

#[test]
fn a_commitment_and_every_other_payload_never_decode_as_each_other() {
    let view = encode_view_envelope_bytes(&ViewEnvelope { ledger_time: 1_764_000_000_000_000,
        request_signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), party_signatures: vec![], root_hash: Hash([1; 32]),
        submitters: vec![altcanton_model::PartyId("alice".into())],
        root_view_hashes: vec![Hash([2; 32])], tops: Vec::new() });
    let verdict = encode_verdict_bytes(&Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: Hash([1; 32]),
        approve: false, reason: Some(ViewRejection::new(ReasonCode::Conflict, "x")),
        counted: Vec::new(), reject_view_hash: None });
    let notice = encode_settlement_notice_bytes(&SettlementNotice { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        root_hash: Hash([1; 32]), rejected: None });
    let reassignment = conf::ReassignmentEnvelope { kind: "reassignment".into(),
        submitter: "alice".into(), ..Default::default() }.encode_to_vec();
    let topology = encode_topology_transaction_bytes(&SignedTopologyTransaction {
        tx: TopologyTransaction { op: Op::Replace, serial: 3,
            mapping: Mapping::Member { id: "participant-a".into(), key: Some(altcanton_model::PublicKey::ed25519([3; 32])) } },
        signature: Some(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([5; 32]), [5; 64])), co_signatures: vec![altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([11; 32]), [12; 64])] });
    for other in [&view, &verdict, &notice, &reassignment, &topology] {
        assert!(decode_acs_commitment_bytes(other).is_err());
    }
    let b = encode_acs_commitment_bytes(&commitment());
    assert!(decode_view_envelope_bytes(&b).is_err());
    assert!(decode_verdict_bytes(&b).is_err());
    assert!(decode_settlement_notice_bytes(&b).is_err());
    assert!(decode_reassignment_envelope_bytes(&b).is_err());
    assert!(decode_topology_transaction_bytes(&b).is_err());
}
