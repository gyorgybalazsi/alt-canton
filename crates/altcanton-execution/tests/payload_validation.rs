//! The trust boundary a typed payload creates.
//!
//! A guest builds its own value arena, so its well-formedness is a check in `wire.rs`. These pin the name rules (no duplicate, no reserved name, and
//! `value::validate`'s identifier rule) and the agreement rule,
//! at the level each one actually decides something.

use altcanton_execution::testing::fixture_package;
use altcanton_execution::host::ledger;
use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::wire::{check_agreement, payload_from_wit};
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use std::sync::Arc;

/// A payload whose root record holds `fields`, each field one node after the root.
fn payload_of(fields: Vec<(&str, ledger::Node)>) -> ledger::Payload {
    let mut nodes = vec![ledger::Node::Record(
        fields.iter().enumerate().map(|(i, (k, _))| (k.to_string(), i as u32 + 1)).collect(),
    )];
    nodes.extend(fields.into_iter().map(|(_, n)| n));
    ledger::Payload {
        code: ledger::CodeRef { module: "m".into(), name: "T".into() },
        choice: None,
        args: ledger::Value { nodes },
    }
}
fn payload(names: Vec<&str>) -> ledger::Payload {
    payload_of(names.into_iter().map(|n| (n, ledger::Node::Int64(1))).collect())
}

#[test]
fn a_duplicate_name_is_rejected_and_named() {
    let err = payload_from_wit(payload(vec!["a", "a"])).unwrap_err();
    assert!(err.contains("a record holds one key twice"), "{err}");
}

#[test]
fn an_empty_name_is_rejected() {
    let err = payload_from_wit(payload(vec![""])).unwrap_err();
    assert!(err.contains("`` is not a name"), "{err}");
}

#[test]
fn a_dotted_name_is_rejected_because_it_is_no_identifier() {
    let err = payload_from_wit(payload(vec!["a.b"])).unwrap_err();
    assert!(err.contains("`a.b` is not a name"), "{err}");
}

/// A field named after a structural store property is rejected at the boundary, not
/// left for the store. A store error stops the node, and the host owes a rejection.
#[test]
fn a_reserved_field_name_is_rejected_and_named() {
    let err = payload_from_wit(payload(vec!["contract_id"])).unwrap_err();
    assert!(err.contains("contract_id") && err.contains("reserved"), "{err}");
}

/// `_lock` is the subtle one. `altcanton-store` sets it on the target of an exercise
/// and removes it at the end of the commit, so before the guard existed a payload
/// field of that name was deleted in silence.
#[test]
fn a_field_named_lock_is_rejected() {
    let err = payload_from_wit(payload(vec!["_lock"])).unwrap_err();
    assert!(err.contains("_lock"), "{err}");
}

/// `domain` joined the reserved names with piece 2a. Every `Created` node carries
/// the domain it was created on, and a payload field of that name would overwrite
/// it, moving the contract to whatever domain the payload named.
#[test]
fn a_field_named_domain_is_rejected() {
    let err = payload_from_wit(payload(vec!["domain"])).unwrap_err();
    assert!(err.contains("domain") && err.contains("reserved"), "{err}");
}

/// The rule holds for a choice argument too, though the store keeps it as its own
/// `choice_argument` object and it cannot collide. That layout is one writer's detail rather than
/// a guarantee, and an author should not have to know which payload makes a name legal.
#[test]
fn a_reserved_field_name_is_rejected_in_a_choice_payload_too() {
    let mut p = payload(vec!["offset"]);
    p.choice = Some("Transfer".into());
    let err = payload_from_wit(p).unwrap_err();
    assert!(err.contains("offset") && err.contains("reserved"), "{err}");
}

/// The control: `choice_name` is not reserved, so it passes. Without this a check
/// that rejected every name would read the same as one that rejects the eight.
#[test]
fn a_field_named_choice_name_is_accepted() {
    let (_, _, args) = payload_from_wit(payload(vec!["choice_name"])).unwrap();
    assert_eq!(args, fm!{"choice_name" => 1i64});
}

/// A well-formed payload passes, which is what says the four rules reject something
/// specific rather than everything.
#[test]
fn a_well_formed_payload_is_accepted_and_keeps_its_code_ref() {
    let (code, choice, args) =
        payload_from_wit(payload(vec!["a", "b"])).unwrap();
    assert_eq!(code, CodeRef::new("m", "T"));
    assert_eq!(choice, None);
    assert_eq!(args, fm!{"a" => 1i64, "b" => 1i64});
}

/// A timestamp the store cannot represent is a value fault, not a name fault. Left to
/// the write path it is a store error, and a store error stops the node, so the
/// boundary rejects it beside the four name rules.
#[test]
fn an_unrepresentable_timestamp_field_is_rejected() {
    for t in [i64::MAX, i64::MIN] {
        let bad = payload_of(vec![("at", ledger::Node::Timestamp(t))]);
        let err = payload_from_wit(bad).unwrap_err();
        assert!(err.contains("at") && err.contains("outside the range"), "{err}");
    }
}

/// The same timestamp as an item of a list. the projection converts a list's
/// items, so it is the same store error, and the boundary rejects it on both paths:
/// a guest's arena and a client's field map.
#[test]
fn an_unrepresentable_timestamp_inside_a_list_is_rejected() {
    for t in [i64::MAX, i64::MIN] {
        let mut bad = payload_of(vec![("at", ledger::Node::List(vec![2, 3]))]);
        bad.args.nodes.push(ledger::Node::Timestamp(0));
        bad.args.nodes.push(ledger::Node::Timestamp(t));
        let err = payload_from_wit(bad).unwrap_err();
        assert!(err.contains("at") && err.contains("outside the range"), "{err}");

        use altcanton_model::value::Value;
        let fm = altcanton_model::FieldMap(std::collections::BTreeMap::from([("at".to_string(),
            Value::List(vec![Value::Timestamp(0), Value::Timestamp(t)]))]));
        let err = altcanton_execution::wire::check_field_map(&fm).unwrap_err();
        assert!(err.contains("outside the range"), "{err}");
    }
}

/// The control: a timestamp the store *can* represent passes. Without it a check that
/// rejected every timestamp would read the same.
#[test]
fn a_representable_timestamp_field_is_accepted() {
    let ok = payload_of(vec![("at", ledger::Node::Timestamp(1_700_000_000_000_000))]);
    let (_, _, args) = payload_from_wit(ok).unwrap();
    assert_eq!(args, fm!{"at" => altcanton_model::value::Value::Timestamp(1_700_000_000_000_000)});
}

/// A client's command carries a field map, not an arena, so it misses the guest path
/// entirely. Before this check it built a transaction that only failed at commit.
#[tokio::test]
async fn a_client_command_naming_a_reserved_field_is_rejected() {
    let interp = Interpreter::new(vec![]).unwrap();
    let err = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Create { code_ref: CodeRef::new("m", "T"), args: fm!{"_lock" => 1i64} }],
    ).await.unwrap_err();
    let ExErr::Reject(msg) = err else { panic!("expected a rejection, got {err:?}") };
    assert!(msg.contains("_lock") && msg.contains("reserved"), "{msg}");
}

/// The same for a choice argument, which lands on a different node but reaches the
/// store through the same commit.
#[tokio::test]
async fn a_client_exercise_argument_naming_a_reserved_field_is_rejected() {
    let interp = Interpreter::new(vec![]).unwrap();
    let err = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Exercise {
            target: "c0".into(), code_ref: None,
            choice: "Transfer".into(), arg: fm!{"offset" => 1i64},
            interface: None,
        }],
    ).await.unwrap_err();
    let ExErr::Reject(msg) = err else { panic!("expected a rejection, got {err:?}") };
    assert!(msg.contains("offset") && msg.contains("reserved"), "{msg}");
}

#[test]
fn a_claim_naming_another_template_is_rejected() {
    // The host resolved `m#T`; the caller claimed `m#Other`.
    let err = check_agreement(
        &CodeRef::new("m", "T"), Some(&CodeRef::new("m", "Other")), "Go", None,
    ).unwrap_err();
    assert!(err.contains("m#T") && err.contains("m#Other"), "{err}");
}

#[test]
fn a_claim_naming_another_choice_is_rejected() {
    let err = check_agreement(
        &CodeRef::new("m", "T"), Some(&CodeRef::new("m", "T")), "Archive", Some("Reveal"),
    ).unwrap_err();
    assert!(err.contains("Archive") && err.contains("Reveal"), "{err}");
}

/// A caller that claims nothing passes. `reinterpret` takes this path, because an
/// `Exercise` action records no template to claim.
#[test]
fn an_empty_claim_asserts_nothing() {
    assert_eq!(check_agreement(&CodeRef::new("m", "T"), None, "Go", None), Ok(()));
}

#[tokio::test]
async fn a_command_naming_the_wrong_template_is_rejected() {
    // The check fires straight after `resolve` and before any wasm call, so this
    // needs a reader and no component. That ordering is the point: a wrong-target
    // command never reaches contract code.
    let mut reader = InMemoryContracts::new();
    reader.insert(fixture_package("token"), "c0", CodeRef::new("token", "Token"),
                  fm!{"owner" => altcanton_model::Value::Party("alice".into())}, &["alice"], &[]);
    let interp = Interpreter::new(vec![]).unwrap().with_reader(Arc::new(reader));
    let err = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Exercise {
            target: "c0".into(),
            code_ref: Some(CodeRef::new("market", "Listing")),   // wrong template
            choice: "Transfer".into(),
            arg: fm!{},
            interface: None,
        }],
    ).await.unwrap_err();
    let ExErr::Reject(msg) = err else { panic!("expected a rejection, got {err:?}") };
    assert!(msg.contains("market#Listing") && msg.contains("token#Token"), "{msg}");
}

/// The same command with the right template gets past the check and fails later, on
/// the missing component. Without this the test above would pass even if the check
/// rejected everything.
#[tokio::test]
async fn a_command_naming_the_right_template_gets_past_the_check() {
    let mut reader = InMemoryContracts::new();
    reader.insert(fixture_package("token"), "c0", CodeRef::new("token", "Token"),
                  fm!{"owner" => altcanton_model::Value::Party("alice".into())}, &["alice"], &[]);
    let interp = Interpreter::new(vec![]).unwrap().with_reader(Arc::new(reader));
    let err = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Exercise {
            target: "c0".into(),
            code_ref: Some(CodeRef::new("token", "Token")),
            choice: "Transfer".into(),
            arg: fm!{},
            interface: None,
        }],
    ).await.unwrap_err();
    let want = format!("token (package {})", fixture_package("token"));
    assert!(matches!(err, ExErr::MissingModule(ref m) if *m == want), "got {err:?}");
}
