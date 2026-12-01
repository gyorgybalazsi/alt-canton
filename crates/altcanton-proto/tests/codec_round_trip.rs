use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_proto::codec::{decode_bytes, encode_bytes, CodecError};
use altcanton_proto::transaction as pb;
use altcanton_model::fm;
use altcanton_model::fieldmap::Scalar;
use prost::Message;

#[test]
fn round_trip_every_scalar_kind_and_consequences() {
    let t = Transaction {
        seed: Seed([7u8; 32]),
        submitters: vec![PartyId("alice".into())],
        roots: vec![
            Action::Create(Create { package: altcanton_model::PackageId([7; 32]),
                contract_id: ContractId("c0".into()),
                code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(PartyId("alice".into())),
                observers: vec![PartyId("bob".into())],
                arguments: fm!{"amount" => 10i64, "flag" => true, "tags" => vec!["a", "b"]},
            }),
            Action::Exercise(Exercise {
                target: ContractId("c0".into()),
                choice: "Transfer".into(),
                actors: NonEmpty::one(PartyId("alice".into())),
                choice_observers: vec![],
                argument: fm!{"to" => "bob"},
                consuming: true,
                consequences: vec![Action::Fetch(Fetch {
                    target: ContractId("c1".into()),
                    actors: NonEmpty::one(PartyId("bob".into())),
                })],
            }),
        ],
    };
    let bytes = encode_bytes(&t);
    assert_eq!(t, decode_bytes(&bytes).unwrap());
}

#[test]
fn empty_args_round_trip() {
    let t = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: fm!{},
        })],
    };
    assert_eq!(t, decode_bytes(&encode_bytes(&t)).unwrap());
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
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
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
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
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

// `Timestamp` is the one scalar kind the wire gained with the typed payload, and it
// carries the same i64 an `Int` does. Only the oneof tag separates them, so a round
// trip that came back as `Int` would look identical in every other assertion.
#[test]
fn a_timestamp_stays_a_timestamp_and_does_not_arrive_as_an_int() {
    let t = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: fm!{"at" => Scalar::Timestamp(1_700_000_000_000_000), "n" => 1i64},
        })],
    };
    let back = decode_bytes(&encode_bytes(&t)).unwrap();
    let Action::Create(c) = &back.roots[0] else { panic!("expected a create") };
    assert_eq!(c.arguments.0.get("at"), Some(&Scalar::Timestamp(1_700_000_000_000_000)));
    assert_eq!(c.arguments.0.get("n"), Some(&Scalar::Int(1)));
    assert_eq!(back, t);
}

// A guest's leaves are checked in `altcanton_execution::wire`. A peer's arrive through the
// codec, and were checked nowhere until these two.

/// An empty field name, when the store was Neo4j, reached it as a property name, and it
/// answered `Neo.ClientError.Schema.TokenNameError`. That is a store error, and a store error
/// stops the node — so one peer could halt every participant with one nameless field. The rule
/// stays, matching the guest boundary's.
#[test]
fn an_empty_payload_field_name_is_rejected_on_decode() {
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![pb::FieldEntry {
                    key: String::new(),
                    value: Some(pb::Value { v: Some(pb::value::V::Int(1)) }),
                }],
            })),
        }],
    };
    assert_eq!(
        decode_bytes(&p.encode_to_vec()),
        Err(CodecError::BadFieldName(String::new())),
    );
}

/// A repeated name silently overwrote, because the field map is a `BTreeMap`. The decoded
/// payload then held fewer fields than the message listed, and nothing said so.
#[test]
fn a_repeated_payload_field_name_is_rejected_rather_than_overwriting() {
    let entry = |k: &str, n: i64| pb::FieldEntry {
        key: k.into(),
        value: Some(pb::Value { v: Some(pb::value::V::Int(n)) }),
    };
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![entry("a", 1), entry("a", 2)],
            })),
        }],
    };
    assert_eq!(
        decode_bytes(&p.encode_to_vec()),
        Err(CodecError::BadFieldName("a".into())),
    );
}

/// The control for both: two distinct, non-empty names decode. Without it a check that
/// rejected every payload would read the same.
#[test]
fn two_distinct_field_names_still_decode() {
    let entry = |k: &str, n: i64| pb::FieldEntry {
        key: k.into(),
        value: Some(pb::Value { v: Some(pb::value::V::Int(n)) }),
    };
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![entry("a", 1), entry("b", 2)],
            })),
        }],
    };
    let back = decode_bytes(&p.encode_to_vec()).unwrap();
    let Action::Create(c) = &back.roots[0] else { panic!("expected a create") };
    assert_eq!(c.arguments, fm!{"a" => 1i64, "b" => 2i64});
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
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "mod".into(), name: "Iou".into() }),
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

/// Directional: pins which wire field carries the module. A round-trip test
/// cannot fail on a symmetric swap of the two, because both are `String` and
/// both ends share this codec.
#[test]
fn decode_reads_the_module_from_the_module_field() {
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![],
            })),
        }],
    };
    let model = altcanton_proto::codec::decode(&p).unwrap();
    let Action::Create(c) = &model.roots[0] else { panic!("expected a create") };
    assert_eq!(c.code_ref, CodeRef::new("m", "T"));
}

/// The other direction of the same property.
#[test]
fn encode_writes_the_module_to_the_module_field() {
    let t = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: fm!{},
        })],
    };
    let out = altcanton_proto::codec::encode(&t);
    let Some(pb::action::Kind::Create(c)) = &out.roots[0].kind else { panic!("expected a create") };
    assert_eq!(c.code_ref.as_ref().unwrap().module, "m");
    assert_eq!(c.code_ref.as_ref().unwrap().name, "T");
}

/// proto3 makes a message field optional on the wire. The fixture keeps one
/// signatory, because `proto_to_action`'s Create arm is a struct literal
/// evaluated in field order: `code_ref` is checked before `signatories`.
#[test]
fn a_create_with_no_code_ref_is_rejected_on_decode() {
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: None,                 // the fault under test
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![],
            })),
        }],
    };
    let err = altcanton_proto::codec::decode(&p).unwrap_err();
    assert!(
        matches!(err, CodecError::MissingField("Create.code_ref")),
        "expected MissingField(Create.code_ref), got {err:?}"
    );
}

/// Pins an accepted gap, so a later change to it shows up in a diff. The codec
/// does not reject an empty module or name. Conformance is the only thing that
/// can detect a code ref naming code that does not exist, and Layer 3
/// sub-project 3b does not re-interpret a received transaction. A peer can
/// already send a name no guest defines, which no length check catches.
#[test]
fn an_empty_module_and_name_decode_successfully() {
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: String::new(), name: String::new() }),
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![],
            })),
        }],
    };
    let model = altcanton_proto::codec::decode(&p).unwrap();
    let Action::Create(c) = &model.roots[0] else { panic!("expected a create") };
    assert_eq!(c.code_ref, CodeRef::new("", ""));
}

/// A create names its package in exactly 32 bytes. An unset field is 0 bytes, and
/// decoding refuses it rather than recording a create under no build.
#[test]
fn a_create_with_no_package_is_rejected_on_decode() {
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                package: vec![],                // the fault under test
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![],
            })),
        }],
    };
    let err = altcanton_proto::codec::decode(&p).unwrap_err();
    assert!(
        matches!(err, CodecError::BadLength { field: "Create.package", len: 0 }),
        "expected BadLength(Create.package, 0), got {err:?}"
    );
}
