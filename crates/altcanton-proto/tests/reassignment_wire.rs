//! Piece 2c's envelope on the wire.
//!
//! **Every fixture value differs from its default**, per this repository's
//! measurement discipline: a counter of 0, an empty observer list or a zero
//! sequence would hide a dropped field.

use altcanton_model::{fm, CodeRef, ContractId, DomainId, PartyId, Seed};
use altcanton_proto::codec::CodecError;
use altcanton_proto::confirmation::{decode_reassignment_envelope_bytes,
    decode_view_envelope_bytes, encode_reassignment_envelope_bytes, encode_view_envelope_bytes};
use altcanton_validation::reassignment::{stakeholder_informees, ReassignmentEnvelope,
    ReassignmentKind, ReassignmentView};
use altcanton_validation::{Hash, InputContract, ViewEnvelope};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn envelope(kind: ReassignmentKind) -> ReassignmentEnvelope {
    let contract = InputContract { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId("c-17".into()),
        code_ref: CodeRef::new("iou", "Iou"),
        signatories: vec![p("alice"), p("carol")],
        observers: vec![p("bob")],
        arguments: fm!{"amount" => 7i64, "note" => "x"},
    };
    let (informees, threshold) = stakeholder_informees(&contract);
    ReassignmentEnvelope {
        request_signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), party_signatures: vec![altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([9; 32]), [9; 64]),
            altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([10; 32]), [10; 64])],
        submitter: p("carol"),
        view: ReassignmentView {
            seed: Seed([5; 32]),
            kind,
            contract,
            counter: 3,
            source: DomainId::new("domain-a").unwrap(),
            target: DomainId::new("domain-b").unwrap(),
            informees,
            threshold,
        },
    }
}

#[test]
fn an_unassignment_round_trips() {
    let e = envelope(ReassignmentKind::Unassign { target_topology_seq: 41 });
    assert_eq!(e.view.threshold, 2);
    assert_eq!(decode_reassignment_envelope_bytes(&encode_reassignment_envelope_bytes(&e)).unwrap(), e);
}

#[test]
fn an_assignment_round_trips() {
    // An assignment carries no party signature (K13), so this one's absence round-trips too.
    let e = ReassignmentEnvelope { party_signatures: Vec::new(),
        ..envelope(ReassignmentKind::Assign { unassignment_seq: 12, reassignment_id: Hash([9; 32]) }) };
    assert_eq!(decode_reassignment_envelope_bytes(&encode_reassignment_envelope_bytes(&e)).unwrap(), e);
}

/// Both directions, as `a_settlement_notice_does_not_decode_as_a_verdict`
/// measures its pair. The apply loop tries a reassignment first, so the first
/// direction is the one a view envelope's safety rests on.
#[test]
fn a_reassignment_and_a_view_envelope_never_decode_as_each_other() {
    let view = ViewEnvelope { ledger_time: 1_764_000_000_000_000, request_signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), party_signatures: vec![], root_hash: Hash([1; 32]), submitters: vec![p("alice")],
        root_view_hashes: vec![Hash([2; 32])], tops: Vec::new() };
    assert!(decode_reassignment_envelope_bytes(&encode_view_envelope_bytes(&view)).is_err());
    let r = envelope(ReassignmentKind::Unassign { target_topology_seq: 41 });
    assert!(decode_view_envelope_bytes(&encode_reassignment_envelope_bytes(&r)).is_err());
}

/// A domain name `DomainId::new` refuses never reaches a check.
#[test]
fn a_malformed_domain_is_a_decode_failure() {
    use prost::Message;
    let e = envelope(ReassignmentKind::Unassign { target_topology_seq: 41 });
    let mut wire = altcanton_proto::confirmation_proto::ReassignmentEnvelope::decode(
        encode_reassignment_envelope_bytes(&e).as_slice()).unwrap();
    wire.view.as_mut().unwrap().target = "a b".into();
    let got = decode_reassignment_envelope_bytes(&wire.encode_to_vec());
    assert!(matches!(got, Err(CodecError::BadDomain(_))), "{got:?}");
}

/// K13: both signatures are exactly their scheme's 64 bytes, the party's when present.
#[test]
fn a_reassignment_signature_of_the_wrong_width_is_a_decode_failure() {
    use prost::Message;
    let e = envelope(ReassignmentKind::Unassign { target_topology_seq: 41 });
    let good = altcanton_proto::confirmation_proto::ReassignmentEnvelope::decode(
        encode_reassignment_envelope_bytes(&e).as_slice()).unwrap();
    let mut short_request = good.clone();
    short_request.request_signature.as_mut().unwrap().signature.pop();
    let mut short_party = good;
    short_party.party_signatures[1].signature.pop();
    for (field, wire) in [("ReassignmentEnvelope.request_signature", short_request),
        ("ReassignmentEnvelope.party_signatures", short_party)]
    {
        let got = decode_reassignment_envelope_bytes(&wire.encode_to_vec());
        assert!(matches!(got, Err(CodecError::BadLength { field: f, len: 63 }) if f == field), "{got:?}");
    }
}
