use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_proto::codec::{decode_bytes, encode_bytes, CodecError};
use altcanton_proto::transaction as pb;
use prost::Message;
use serde_json::json;

#[test]
fn round_trip_nested_args_and_consequences() {
    let t = Transaction {
        seed: Seed([7u8; 32]),
        submitters: vec![PartyId("alice".into())],
        roots: vec![
            Action::Create(Create {
                contract_id: ContractId("c0".into()),
                code_ref: CodeRef("m#T".into()),
                signatories: NonEmpty::one(PartyId("alice".into())),
                observers: vec![PartyId("bob".into())],
                arguments: json!({"amount": 10, "nested": {"flag": true, "tags": ["a","b"]}}),
            }),
            Action::Exercise(Exercise {
                target: ContractId("c0".into()),
                choice: "Transfer".into(),
                actors: NonEmpty::one(PartyId("alice".into())),
                choice_observers: vec![],
                argument: json!({"to": "bob"}),
                consuming: true,
                consequences: vec![Action::Fetch(Fetch {
                    target: ContractId("c1".into()),
                    actors: NonEmpty::one(PartyId("bob".into())),
                })],
            }),
        ],
    };
    let bytes = encode_bytes(&t).unwrap();
    assert_eq!(t, decode_bytes(&bytes).unwrap());
}

#[test]
fn empty_args_round_trip() {
    let t = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef("m#T".into()),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: json!({}),
        })],
    };
    assert_eq!(t, decode_bytes(&encode_bytes(&t).unwrap()).unwrap());
}

// Everything below decodes bytes a peer could put on the wire. The sequencer
// hands the payload over untouched, so a malformed message must produce an
// error the participant can log, never a panic that kills its apply worker.

#[test]
fn wrong_length_seed_is_an_error() {
    let bad = pb::Transaction { seed: vec![0u8; 7], submitters: vec![], roots: vec![] };
    assert!(matches!(decode_bytes(&bad.encode_to_vec()), Err(CodecError::BadSeedLength(7))));
}

#[test]
fn unset_seed_is_an_error() {
    // proto3 leaves an unset bytes field empty rather than absent.
    let bad = pb::Transaction { seed: vec![], submitters: vec![], roots: vec![] };
    assert!(matches!(decode_bytes(&bad.encode_to_vec()), Err(CodecError::BadSeedLength(0))));
}

#[test]
fn action_without_a_kind_is_an_error() {
    let bad = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec![],
        roots: vec![pb::Action { kind: None }],
    };
    assert!(matches!(decode_bytes(&bad.encode_to_vec()), Err(CodecError::MissingField("Action.kind"))));
}

#[test]
fn field_entry_without_a_value_is_an_error() {
    let bad = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec![],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                contract_id: "c0".into(),
                code_ref: "m#T".into(),
                signatories: vec!["alice".into()],
                observers: vec![],
                arguments: vec![pb::FieldEntry { key: "amount".into(), value: None }],
            })),
        }],
    };
    assert!(matches!(decode_bytes(&bad.encode_to_vec()), Err(CodecError::MissingField("FieldEntry.value"))));
}

#[test]
fn value_without_a_variant_is_an_error() {
    let bad = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec![],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                contract_id: "c0".into(),
                code_ref: "m#T".into(),
                signatories: vec!["alice".into()],
                observers: vec![],
                arguments: vec![pb::FieldEntry {
                    key: "amount".into(),
                    value: Some(pb::Value { v: None }),
                }],
            })),
        }],
    };
    assert!(matches!(decode_bytes(&bad.encode_to_vec()), Err(CodecError::MissingField("Value.v"))));
}

#[test]
fn truncated_bytes_are_a_decode_error() {
    assert!(matches!(decode_bytes(&[0xff, 0xff, 0xff]), Err(CodecError::Decode(_))));
}

// A null payload field does not survive the trip. `fieldmap::lower` treats null
// as an absent optional and drops the leaf, so the codec cannot restore it. The
// arguments round-trip, the nulls do not.
#[test]
fn null_payload_fields_are_dropped_not_preserved() {
    let t = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef("m#T".into()),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: json!({"kept": 1, "dropped": null}),
        })],
    };
    let back = decode_bytes(&encode_bytes(&t).unwrap()).unwrap();
    let Action::Create(c) = &back.roots[0] else { panic!("expected a create") };
    assert_eq!(c.arguments, json!({"kept": 1}));
}

#[test]
fn a_create_with_no_signatory_is_rejected_on_decode() {
    // A peer's transaction reaches the model types through this codec, before
    // any validation sees it. Empty signatories must not get that far.
    // This file already imports `altcanton_proto::transaction as pb` and `CodecError`.
    let mut p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                contract_id: "c0".into(),
                code_ref: "mod#Iou".into(),
                signatories: vec![],            // the fault under test
                observers: vec![],
                arguments: vec![],
            })),
        }],
    };
    let err = altcanton_proto::codec::decode(&p).unwrap_err();
    assert!(
        matches!(err, CodecError::EmptyPartySet("Create.signatories")),
        "expected EmptyPartySet(Create.signatories), got {err:?}"
    );

    // Control: the same message with one signatory decodes.
    if let Some(pb::action::Kind::Create(c)) = p.roots[0].kind.as_mut() {
        c.signatories = vec!["alice".to_string()];
    }
    assert!(altcanton_proto::codec::decode(&p).is_ok());
}

#[test]
fn an_exercise_with_no_actor_is_rejected_on_decode() {
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Exercise(pb::Exercise {
                target: "c0".into(),
                choice: "Do".into(),
                actors: vec![],            // the fault under test
                choice_observers: vec![],
                argument: vec![],
                consuming: false,
                consequences: vec![],
            })),
        }],
    };
    let err = altcanton_proto::codec::decode(&p).unwrap_err();
    assert!(
        matches!(err, CodecError::EmptyPartySet("Exercise.actors")),
        "expected EmptyPartySet(Exercise.actors), got {err:?}"
    );
}

#[test]
fn a_fetch_with_no_actor_is_rejected_on_decode() {
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Fetch(pb::Fetch {
                target: "c0".into(),
                actors: vec![],            // the fault under test
            })),
        }],
    };
    let err = altcanton_proto::codec::decode(&p).unwrap_err();
    assert!(
        matches!(err, CodecError::EmptyPartySet("Fetch.actors")),
        "expected EmptyPartySet(Fetch.actors), got {err:?}"
    );
}
