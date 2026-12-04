//! Piece 4's order-item fields through the wire: `nullifiers` and `release` on
//! `SubmitRequest` and `SequencedMessage`.
//!
//! **Three distinct nullifiers, never one or none.** A dropped `repeated bytes`
//! field decodes as an empty list, so a fixture of none hides everything, and a
//! fixture of one hides a reordering or a collapse to the first value.

use altcanton_proto::order::{nullifiers_from_wire, nullifiers_to_wire};
use altcanton_proto::codec::CodecError;
use altcanton_proto::{Envelope, SequencedMessage, SubmitRequest};
use altcanton_validation::Hash;
use prost::Message;

fn three() -> Vec<Hash> { vec![Hash([1; 32]), Hash([2; 32]), Hash([3; 32])] }

#[test]
fn a_submit_request_keeps_its_nullifiers_and_its_release() {
    let req = SubmitRequest { sender: "mediator".into(), envelopes: vec![Envelope::broadcast(vec![9])],
        nullifiers: nullifiers_to_wire(&three()), release: Some(7), max_record_time: None };
    let back = SubmitRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    assert_eq!(nullifiers_from_wire(&back.nullifiers).unwrap(), three());
    assert_eq!(back.release, Some(7));
}

#[test]
fn a_sequenced_message_keeps_its_nullifiers_and_its_release() {
    let msg = SequencedMessage { sequence: 4, sender: "p1".into(), envelopes: vec![],
        domain: "default".into(), nullifiers: nullifiers_to_wire(&three()), release: Some(7),
        // Not 0, which a dropped field would decode to (the ledger time design's L1).
        record_time: 1_796_291_891_000_000 };
    let back = SequencedMessage::decode(msg.encode_to_vec().as_slice()).unwrap();
    assert_eq!(nullifiers_from_wire(&back.nullifiers).unwrap(), three());
    assert_eq!(back.release, Some(7));
    assert_eq!(back.record_time, 1_796_291_891_000_000);
}

/// **A release of sequence 0 is a release.** The first request a domain orders
/// is at 0, so `release` is `optional`: a plain `uint64` would decode 0 as unset,
/// and the mediator's release of that request would vanish.
#[test]
fn a_release_of_sequence_zero_survives_and_differs_from_none() {
    for release in [Some(0), None] {
        let msg = SequencedMessage { sequence: 4, sender: "mediator".into(), envelopes: vec![],
            domain: "default".into(), nullifiers: vec![], release, record_time: 0 };
        assert_eq!(SequencedMessage::decode(msg.encode_to_vec().as_slice()).unwrap().release, release);
    }
}

#[test]
fn a_nullifier_of_the_wrong_width_is_refused() {
    let mut wire = nullifiers_to_wire(&three());
    wire[1].pop();
    assert_eq!(nullifiers_from_wire(&wire), Err(CodecError::BadHashLength(31)));
}
