//! The 3c submission wire. These messages carry a client's commands to one
//! participant, so every field a client sets must survive prost's round trip.

use altcanton_proto::participant::{
    command::Kind, Arguments, Command, CreateCommand, ExerciseCommand, Outcome,
    SubmitCommandsRequest, SubmitCommandsResponse,
};
use altcanton_proto::transaction as tx;
use prost::Message;

fn entry(key: &str, i: i64) -> tx::FieldEntry {
    tx::FieldEntry {
        key: key.to_string(),
        value: Some(altcanton_proto::codec::value_to_proto(&altcanton_model::Value::Int64(i))),
    }
}

#[test]
fn a_create_command_round_trips() {
    let req = SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: "wire-test".into(),
        domain: None,
        act_as: vec!["alice".into()],
        seed: vec![7u8; 32],
        commands: vec![Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
                arguments: Some(Arguments { fields: vec![entry("count", 1)] }),
            })),
        }],
        user_id: String::new(),
    };
    let back = SubmitCommandsRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    assert_eq!(back, req);
}

/// The optional code ref is the whole point of the field: a client that names the
/// choice's template gets the host's agreement check, and one that does not is
/// still a valid request. Both cases must survive the wire.
#[test]
fn an_exercise_command_carries_its_template_claim_or_no_claim() {
    let claimed = ExerciseCommand {
        target: "3#0".into(),
        choice: "Increment".into(),
        argument: Some(Arguments { fields: vec![] }),
        code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
        interface: None,
    };
    let bare = ExerciseCommand { code_ref: None, ..claimed.clone() };

    let back_claimed = ExerciseCommand::decode(claimed.encode_to_vec().as_slice()).unwrap();
    let back_bare = ExerciseCommand::decode(bare.encode_to_vec().as_slice()).unwrap();

    assert_eq!(back_claimed.code_ref.unwrap().name, "Counter");
    assert!(back_bare.code_ref.is_none(), "an absent claim must stay absent");
}

/// proto3 reads an unset enum field as its zero value. If zero meant APPLIED, a
/// response that set nothing would report success.
#[test]
fn an_unset_outcome_is_unspecified_rather_than_applied() {
    let empty = SubmitCommandsResponse::decode(&[] as &[u8]).unwrap();
    assert_eq!(empty.outcome(), Outcome::Unspecified);
    assert_eq!(Outcome::Unspecified as i32, 0);
}

/// The service decodes a client's arguments with this. It was private before 3c.
#[test]
fn proto_to_args_is_reachable_and_rejects_a_repeated_name() {
    let ok = altcanton_proto::codec::proto_to_args(&[entry("a", 1), entry("b", 2)]).unwrap();
    assert_eq!(ok.0.len(), 2);
    let err = altcanton_proto::codec::proto_to_args(&[entry("a", 1), entry("a", 2)]).unwrap_err();
    assert!(format!("{err:?}").contains('a'), "{err:?}");
}

/// The demo builds its requests from the contract types: `exercise_args` hands it a guest
/// type's fields, `FieldMap::from_guest` turns them into a `FieldMap`, and this turns that
/// into the wire. Both halves must be reachable, and they must agree.
#[test]
fn args_to_proto_is_reachable_and_round_trips_with_its_twin() {
    let entries = vec![entry("a", 1), entry("b", 2)];
    let fm = altcanton_proto::codec::proto_to_args(&entries).unwrap();
    assert_eq!(altcanton_proto::codec::args_to_proto(&fm), entries);
}

/// A client's command carries every kind, nested, through the wire and back: the arena
/// survives prost's round trip and the codec's two halves agree. A dropped field, such as a
/// numeric's scale or an optional's child, reddens here, because every value below differs
/// from what a dropped field would decode to.
#[test]
fn a_nested_value_of_every_kind_crosses_a_client_command() {
    use altcanton_model::value::{Numeric, Value};
    let rec = |pairs: &[(&str, Value)]| {
        Value::Record(pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    };
    let fm = altcanton_model::fm!{
        "u" => Value::Unit, "b" => true, "n" => -7i64,
        "d" => Value::Numeric(Numeric::new(-(10i128.pow(37)) - 5, 7).unwrap()),
        "t" => "x", "ts" => Value::Timestamp(1_700_000_000_000_000), "dt" => Value::Date(-2),
        "p" => Value::Party("alice".into()), "c" => Value::ContractId("00ab".into()),
        "xs" => Value::List(vec![Value::List(vec![Value::Int64(1)]), Value::List(vec![])]),
        "o" => Value::Optional(Some(Box::new(Value::Optional(None)))),
        "o2" => Value::Optional(Some(Box::new(Value::Int64(0)))),
        "tm" => Value::TextMap([("k".to_string(), Value::Unit)].into()),
        "gm" => Value::gen_map(vec![(Value::Int64(2), Value::Bool(false)), (Value::Int64(1), Value::Bool(true))]).unwrap(),
        "r" => rec(&[("inner", Value::Enum("Red".into()))]),
        "v" => Value::Variant("K".into(), Box::new(Value::Int64(3))),
    };
    let args = Arguments { fields: altcanton_proto::codec::args_to_proto(&fm) };
    let back = Arguments::decode(args.encode_to_vec().as_slice()).unwrap();
    assert_eq!(altcanton_proto::codec::proto_to_args(&back.fields).unwrap(), fm);
}

/// A value nested 100 deep crosses a client command. A recursive message would not: prost
/// refuses a message nested deeper than 100 levels, and each value level costs one or more.
#[test]
fn a_value_at_the_depth_limit_crosses_a_client_command() {
    use altcanton_model::value::{Value, MAX_DEPTH};
    let mut v = Value::Unit;
    for _ in 1..MAX_DEPTH { v = Value::Optional(Some(Box::new(v))); }
    let fm = altcanton_model::fm!{"deep" => v};
    fm.validate().unwrap();
    let args = Arguments { fields: altcanton_proto::codec::args_to_proto(&fm) };
    let back = Arguments::decode(args.encode_to_vec().as_slice()).unwrap();
    assert_eq!(altcanton_proto::codec::proto_to_args(&back.fields).unwrap(), fm);
}

/// A malformed arena is refused at decode, naming its field: a node with no kind, a cycle,
/// and a mantissa that is not an integer.
#[test]
fn a_malformed_client_value_is_refused_naming_its_field() {
    use altcanton_proto::codec::{proto_to_args, CodecError};
    use tx::value_node::Kind as K;
    let field = |nodes: Vec<tx::ValueNode>| tx::FieldEntry {
        key: "f".into(), value: Some(tx::Value { nodes }),
    };
    let node = |k: K| tx::ValueNode { kind: Some(k) };
    for nodes in [
        vec![tx::ValueNode { kind: None }],
        vec![node(K::List(tx::ValueChildren { children: vec![0] }))],
        vec![node(K::Numeric(tx::ValueNumeric { mantissa: "1.5".into(), scale: 1 }))],
        vec![],
    ] {
        let err = proto_to_args(&[field(nodes)]).unwrap_err();
        assert!(matches!(err, CodecError::BadValue { ref field, .. } if field == "f"), "{err:?}");
    }
}
