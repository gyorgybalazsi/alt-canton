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
        value: Some(tx::Value { v: Some(tx::value::V::Int(i)) }),
    }
}

#[test]
fn a_create_command_round_trips() {
    let req = SubmitCommandsRequest {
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

/// The demo builds its requests from the contract types: `exercise_args` hands it
/// `Vec<Leaf>`, `From` turns that into a `FieldMap`, and this turns that into the
/// wire. Both halves must be reachable, and they must agree.
#[test]
fn args_to_proto_is_reachable_and_round_trips_with_its_twin() {
    let entries = vec![entry("a", 1), entry("b", 2)];
    let fm = altcanton_proto::codec::proto_to_args(&entries).unwrap();
    assert_eq!(altcanton_proto::codec::args_to_proto(&fm), Ok(entries));
}

/// A client's command stays flat, so a kind a `FieldEntry` has no case for is refused,
/// naming its field, at the top and inside a list.
#[test]
fn args_to_proto_refuses_a_kind_a_flat_entry_lacks() {
    use altcanton_model::value::Value;
    use altcanton_proto::codec::{args_to_proto, CodecError};
    let top = altcanton_model::fm!{"a" => 1i64, "p" => Value::Party("alice".into())};
    assert_eq!(args_to_proto(&top), Err(CodecError::NotFlat("p".into())));
    let inner = altcanton_model::fm!{"xs" => vec![Value::Unit]};
    assert_eq!(args_to_proto(&inner), Err(CodecError::NotFlat("xs".into())));
}
