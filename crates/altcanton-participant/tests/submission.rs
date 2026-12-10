//! The submission service's request validation and its status mapping.
//!
//! These need no Docker and no sequencer: they stop before the interpreter runs.
//! The paths that do reach the store are covered by the integration tests this file's
//! sibling module drives; see the plan's Task 6 integration step.

use altcanton_participant::submission::{change_of, status_of, validate_request};
use altcanton_proto::participant::{
    command::Kind, Arguments, Command, CreateCommand, SubmitCommandsRequest,
};
use altcanton_proto::transaction as tx;

fn a_create() -> Command {
    Command {
        kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
            arguments: Some(Arguments {
                fields: vec![tx::FieldEntry {
                    key: "count".into(),
                    value: Some(altcanton_proto::codec::value_to_proto(&altcanton_model::Value::Int64(1))),
                }],
            }),
        })),
    }
}

fn req(act_as: &[&str], seed_len: usize, commands: Vec<Command>) -> SubmitCommandsRequest {
    SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: None,
        act_as: act_as.iter().map(|s| s.to_string()).collect(),
        seed: vec![0u8; seed_len],
        commands,
        user_id: String::new(),
    }
}

const HOSTED: &[&str] = &["alice", "bob"];

#[test]
fn a_well_formed_request_validates() {
    let (submitters, _seed, commands) =
        validate_request(req(&["alice"], 32, vec![a_create()]), HOSTED).unwrap();
    assert_eq!(submitters.len(), 1);
    assert_eq!(commands.len(), 1);
}

/// A request names the change it makes, and an empty command id names none.
#[test]
fn an_empty_command_id_is_refused() {
    let mut r = req(&["alice"], 32, vec![a_create()]);
    change_of(&r).unwrap();
    r.command_id.clear();
    let err = change_of(&r).unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    assert!(err.message().contains("command_id"), "{}", err.message());
}

/// A participant that acted for a party it does not host would build a transaction
/// it cannot then witness.
#[test]
fn a_party_this_participant_does_not_host_is_refused() {
    let err = validate_request(req(&["carol"], 32, vec![a_create()]), HOSTED).unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    assert!(err.message().contains("carol"), "{}", err.message());
}

#[test]
fn an_empty_act_as_is_refused() {
    let err = validate_request(req(&[], 32, vec![a_create()]), HOSTED).unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    assert!(err.message().contains("act_as"), "{}", err.message());
}

#[test]
fn a_seed_of_the_wrong_length_is_refused() {
    let err = validate_request(req(&["alice"], 31, vec![a_create()]), HOSTED).unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    assert!(err.message().contains("32"), "{}", err.message());
}

#[test]
fn no_commands_is_refused() {
    let err = validate_request(req(&["alice"], 32, vec![]), HOSTED).unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    assert!(err.message().contains("commands"), "{}", err.message());
}

/// This asserts the status mapping only. That `run_commands` actually applies the
/// reserved-name rule to a client's field map is a separate claim, and
/// `tests/apply_loop.rs` asserts it by submitting such a create through the service.
#[test]
fn a_rejected_field_name_maps_to_invalid_argument() {
    use altcanton_execution::interp::ExErr;
    let s = status_of(ExErr::Reject("payload leaf name `_lock` is reserved".into()));
    assert_eq!(s.code(), tonic::Code::InvalidArgument);
    assert!(s.message().contains("_lock"), "{}", s.message());
}

/// Six ExErr variants, five different statuses. Collapsing them into one status
/// tells a client "your request was wrong" when the participant is misconfigured
/// or a contract trapped.
#[test]
fn each_interpreter_failure_gets_its_own_status() {
    use altcanton_execution::interp::ExErr;
    assert_eq!(status_of(ExErr::Reject("x".into())).code(), tonic::Code::InvalidArgument);
    assert_eq!(status_of(ExErr::NotFound("x".into())).code(), tonic::Code::NotFound);
    assert_eq!(
        status_of(ExErr::MissingModule("counter".into())).code(),
        tonic::Code::FailedPrecondition
    );
    assert_eq!(
        status_of(ExErr::Trap(anyhow::anyhow!("fuel exhausted"))).code(),
        tonic::Code::Internal
    );
    assert_eq!(status_of(ExErr::Store("down".into())).code(), tonic::Code::Unavailable);
    // Canton's `UpgradeValidationFailed` is FAILED_PRECONDITION (#332 U4, U5).
    let s = status_of(ExErr::Upgrade("memo holds a value".into()));
    assert_eq!(s.code(), tonic::Code::FailedPrecondition);
    assert!(s.message().starts_with("upgrade validation failed: "), "{}", s.message());
}

/// Check 3 reports a contract that cannot run under its target build as `upgrade_validation`,
/// and every other re-interpretation failure as `conformance` (#332 U4, U5).
#[test]
fn an_upgrade_failure_is_rejected_as_upgrade_validation() {
    use altcanton_execution::conformance::ConformanceError;
    use altcanton_participant::confirm::conformance_rejection;
    use altcanton_validation::ReasonCode;
    let r = conformance_rejection(ConformanceError::Upgrade("field memo holds a value".into()));
    assert_eq!((r.code, r.detail.as_str()), (ReasonCode::UpgradeValidation, "field memo holds a value"));
    assert_eq!(conformance_rejection(ConformanceError::NonconformantReject("x".into())).code, ReasonCode::Conformance);
}

/// Section 4's rule 3. Once the demo drives everything through `exercise_args`,
/// this is the only thing exercising the path a client in another language takes,
/// so it imports no contract crate and writes the field names by hand.
#[test]
fn a_request_built_without_the_contract_crate_validates() {
    let hand_built = SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: None,
        act_as: vec!["alice".to_string()],
        seed: vec![9u8; 32],
        commands: vec![Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef {
                    module: "counter".to_string(),
                    name: "Counter".to_string(),
                }),
                arguments: Some(Arguments {
                    fields: vec![
                        tx::FieldEntry {
                            key: "owner".to_string(),
                            value: Some(altcanton_proto::codec::value_to_proto(&altcanton_model::Value::Party("alice".to_string()))),
                        },
                        tx::FieldEntry {
                            key: "count".to_string(),
                            value: Some(altcanton_proto::codec::value_to_proto(&altcanton_model::Value::Int64(0))),
                        },
                    ],
                }),
            })),
        }],
        user_id: String::new(),
    };
    let (_, _, commands) = validate_request(hand_built, HOSTED).unwrap();
    assert_eq!(commands.len(), 1);
}
