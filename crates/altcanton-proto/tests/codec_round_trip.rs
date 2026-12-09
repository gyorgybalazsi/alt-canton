use altcanton_model::transaction::{Action, Create, Exercise, Fetch, InterfaceRef, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_proto::codec::{decode_bytes, encode_bytes, CodecError};
use altcanton_proto::transaction as pb;
use altcanton_model::fm;
use altcanton_model::value::{Value, ValueError};
use prost::Message;

#[test]
fn round_trip_every_scalar_kind_and_consequences() {
    let t = Transaction {
        seed: Seed([7u8; 32]),
        submitters: vec![PartyId("alice".into())],
        roots: vec![
            Action::Create(Create { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789, package: altcanton_model::PackageId([7; 32]),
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
                    // Set on both actions, with distinct non-zero builds (#264 I6): a `None`
                    // fixture is what a dropped field decodes to, so it would hide one.
                    interface: Some(InterfaceRef { code_ref: CodeRef::new("asset", "Holding"),
                        package: altcanton_model::PackageId([10; 32]) }),
                })],
                interface: Some(InterfaceRef { code_ref: CodeRef::new("asset", "Asset"),
                    package: altcanton_model::PackageId([9; 32]) }),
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
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789, package: altcanton_model::PackageId([7; 32]),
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
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: fm!{"at" => Value::Timestamp(1_700_000_000_000_000), "n" => 1i64},
        })],
    };
    let back = decode_bytes(&encode_bytes(&t)).unwrap();
    let Action::Create(c) = &back.roots[0] else { panic!("expected a create") };
    assert_eq!(c.arguments.0.get("at"), Some(&Value::Timestamp(1_700_000_000_000_000)));
    assert_eq!(c.arguments.0.get("n"), Some(&Value::Int64(1)));
    assert_eq!(back, t);
}

// A peer's payload arrives as canonical bytes, and the codec runs the strict decoder over
// them (`altcanton_model::value`), so it meets every rule a guest's payload does. The
// decoder's own tests cover each rule; these show the codec runs it, on both payload fields.

/// A wire create whose payload field holds `arguments`.
fn create_with(arguments: Vec<u8>) -> pb::Transaction {
    pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create { salt: vec![0; 32], created_at: 0,
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments,
            })),
        }],
    }
}

/// A wire exercise whose payload field holds `argument`.
fn exercise_with(argument: Vec<u8>) -> pb::Transaction {
    pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Exercise(pb::Exercise {
                target: "c0".into(),
                choice: "Go".into(),
                actors: vec!["alice".to_string()],
                choice_observers: vec![],
                consuming: true,
                consequences: vec![],
                argument,
                interface: None,
            })),
        }],
    }
}

/// A dropped payload field decodes as empty bytes, and empty bytes are no payload: even
/// an empty one holds its 4-byte count. So the field defends itself, as `hash_of` does.
#[test]
fn a_dropped_payload_field_is_rejected_rather_than_read_as_empty() {
    assert_eq!(
        decode_bytes(&create_with(vec![]).encode_to_vec()),
        Err(CodecError::BadPayload { field: "Create.arguments", error: ValueError::Truncated }),
    );
    assert_eq!(
        decode_bytes(&exercise_with(vec![]).encode_to_vec()),
        Err(CodecError::BadPayload { field: "Exercise.argument", error: ValueError::Truncated }),
    );
}

/// A repeated name would silently overwrite, because the field map is a `BTreeMap`, and an
/// empty one is no identifier. The strict decoder refuses both, and keys out of order.
#[test]
fn a_peers_malformed_payload_is_rejected_on_decode() {
    let unit = |name: &str| {
        let mut b = (name.len() as u32).to_be_bytes().to_vec();
        b.extend(name.as_bytes());
        b.push(0x06);
        b
    };
    let payload = |names: &[&str]| {
        let mut b = (names.len() as u32).to_be_bytes().to_vec();
        for n in names { b.extend(unit(n)); }
        b
    };
    let bad = |names: &[&str]| match decode_bytes(&create_with(payload(names)).encode_to_vec()) {
        Err(CodecError::BadPayload { field: "Create.arguments", error }) => error,
        other => panic!("{names:?}: {other:?}"),
    };
    assert_eq!(bad(&["a", "a"]), ValueError::Duplicate("payload"));
    assert_eq!(bad(&["b", "a"]), ValueError::Unsorted("payload"));
    assert_eq!(bad(&[""]), ValueError::BadName(String::new()));
    assert_eq!(bad(&["a.b"]), ValueError::BadName("a.b".into()));
    // The control: two distinct names in order decode. Without it a codec that rejected
    // every payload would read the same.
    let ok = decode_bytes(&create_with(payload(&["a", "b"])).encode_to_vec()).unwrap();
    let Action::Create(c) = &ok.roots[0] else { panic!("expected a create") };
    assert_eq!(c.arguments, fm!{"a" => Value::Unit, "b" => Value::Unit});
}

/// Every kind crosses the wire unchanged, nested, in both payload fields.
#[test]
fn a_nested_payload_round_trips_through_the_wire() {
    let record = Value::Record(std::collections::BTreeMap::from([
        ("owner".to_string(), Value::Party("alice::12".into())),
        ("price".to_string(), Value::Numeric(altcanton_model::Numeric::new(12_345, 2).unwrap())),
        ("tags".to_string(), Value::TextMap(std::collections::BTreeMap::from([
            ("k".to_string(), Value::Optional(Some(Box::new(Value::Date(19_000))))),
        ]))),
    ]));
    let args = fm!{
        "order" => record,
        "side" => Value::Enum("Buy".into()),
        "fill" => Value::Variant("Partial".into(), Box::new(Value::Int64(3))),
        "book" => Value::gen_map(vec![(Value::ContractId("00ab".into()), Value::Unit)]).unwrap(),
    };
    let t = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: args.clone(),
        })],
    };
    assert_eq!(decode_bytes(&encode_bytes(&t)).unwrap(), t);
    let p = exercise_with(altcanton_proto::codec::args_to_bytes(&args));
    let back = decode_bytes(&p.encode_to_vec()).unwrap();
    let Action::Exercise(e) = &back.roots[0] else { panic!("expected an exercise") };
    assert_eq!(e.argument, args);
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
            kind: Some(pb::action::Kind::Create(pb::Create { salt: vec![0; 32], created_at: 0,
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "mod".into(), name: "Iou".into() }),
                signatories: vec![],            // the fault under test
                observers: vec![],
                arguments: vec![0, 0, 0, 0], // an empty payload: its count, zero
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
                argument: vec![0, 0, 0, 0], // an empty payload: its count, zero
                consuming: false,
                consequences: vec![],
                interface: None,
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
                interface: None,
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
            kind: Some(pb::action::Kind::Create(pb::Create { salt: vec![0; 32], created_at: 0,
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![0, 0, 0, 0], // an empty payload: its count, zero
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
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([3; 32]), created_at: 1_764_000_123_456_789, package: altcanton_model::PackageId([7; 32]),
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
            kind: Some(pb::action::Kind::Create(pb::Create { salt: vec![0; 32], created_at: 0,
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: None,                 // the fault under test
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![0, 0, 0, 0], // an empty payload: its count, zero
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
            kind: Some(pb::action::Kind::Create(pb::Create { salt: vec![0; 32], created_at: 0,
                package: vec![7; 32],
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: String::new(), name: String::new() }),
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![0, 0, 0, 0], // an empty payload: its count, zero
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
            kind: Some(pb::action::Kind::Create(pb::Create { salt: vec![0; 32], created_at: 0,
                package: vec![],                // the fault under test
                contract_id: "c0".into(),
                code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
                signatories: vec!["alice".to_string()],
                observers: vec![],
                arguments: vec![0, 0, 0, 0], // an empty payload: its count, zero
            })),
        }],
    };
    let err = altcanton_proto::codec::decode(&p).unwrap_err();
    assert!(
        matches!(err, CodecError::BadLength { field: "Create.package", len: 0 }),
        "expected BadLength(Create.package, 0), got {err:?}"
    );
}

/// The ledger time design, L3 and L4: a create's salt is exactly 32 bytes, so a dropped
/// one is refused rather than read as some salt, and a creation time no store can hold
/// is refused as a ledger time is.
#[test]
fn a_create_with_a_bad_salt_or_an_unstorable_creation_time_is_rejected_on_decode() {
    let with = |salt: Vec<u8>, created_at: i64| {
        let mut p = create_with(vec![0, 0, 0, 0]);
        let Some(pb::action::Kind::Create(c)) = &mut p.roots[0].kind else { unreachable!() };
        c.salt = salt;
        c.created_at = created_at;
        altcanton_proto::codec::decode(&p)
    };
    assert!(with(vec![3; 32], 1_764_000_123_456_789).is_ok());
    for len in [0, 31, 33] {
        assert_eq!(with(vec![3; len], 0).unwrap_err(), CodecError::BadLength { field: "Create.salt", len });
    }
    for t in [i64::MIN, i64::MAX] {
        assert_eq!(with(vec![3; 32], t).unwrap_err(),
            CodecError::UnstorableLedgerTime { field: "Create.created_at", micros: t });
    }
}

/// #264 I6 on the transaction codec's own path: a present interface needs its code ref and a
/// 32-byte package, on an exercise and on a fetch, as the confirmation codec's does.
#[test]
fn a_malformed_interface_is_rejected_on_decode() {
    let iref = |code_ref: Option<pb::CodeRef>, package: Vec<u8>| Some(pb::InterfaceRef { code_ref, package });
    let asset = || Some(pb::CodeRef { module: "asset".into(), name: "Asset".into() });
    let with_exercise = |interface| {
        let mut p = exercise_with(vec![0, 0, 0, 0]);
        match p.roots[0].kind.as_mut().unwrap() { pb::action::Kind::Exercise(e) => e.interface = interface, _ => unreachable!() }
        p
    };
    let with_fetch = |interface| pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action { kind: Some(pb::action::Kind::Fetch(pb::Fetch {
            target: "c0".into(), actors: vec!["alice".into()], interface })) }],
    };
    let err = |p: &pb::Transaction| altcanton_proto::codec::decode(p).unwrap_err();
    assert!(matches!(err(&with_exercise(iref(asset(), vec![9; 31]))),
        CodecError::BadLength { field: "Exercise.interface.package", len: 31 }));
    assert!(matches!(err(&with_exercise(iref(None, vec![9; 32]))),
        CodecError::MissingField("Exercise.interface.code_ref")));
    assert!(matches!(err(&with_fetch(iref(asset(), vec![]))),
        CodecError::BadLength { field: "Fetch.interface.package", len: 0 }));
    assert!(matches!(err(&with_fetch(iref(None, vec![9; 32]))),
        CodecError::MissingField("Fetch.interface.code_ref")));
    // The controls: the same messages with a well-formed interface decode.
    altcanton_proto::codec::decode(&with_exercise(iref(asset(), vec![9; 32]))).unwrap();
    altcanton_proto::codec::decode(&with_fetch(iref(asset(), vec![9; 32]))).unwrap();
}
