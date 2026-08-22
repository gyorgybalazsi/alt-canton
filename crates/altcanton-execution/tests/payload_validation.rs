//! The trust boundary a typed payload creates.
//!
//! A guest builds its own leaves now, so the well-formedness `lower` used to guarantee
//! becomes a check in `wire.rs`. These pin the three name rules and the agreement rule,
//! at the level each one actually decides something.

use altcanton_execution::host::ledger;
use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::wire::{check_agreement, payload_from_wit};
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use std::rc::Rc;

fn leaf(path: &str) -> ledger::Leaf {
    ledger::Leaf { path: path.into(), val: ledger::Scalar::Num(1) }
}
fn payload(leaves: Vec<ledger::Leaf>) -> ledger::Payload {
    ledger::Payload {
        code: ledger::CodeRef { module: "m".into(), name: "T".into() },
        choice: None,
        leaves,
    }
}

#[test]
fn a_duplicate_name_is_rejected_and_named() {
    let err = payload_from_wit(payload(vec![leaf("a"), leaf("a")])).unwrap_err();
    assert!(err.contains("`a` twice"), "{err}");
}

#[test]
fn an_empty_name_is_rejected() {
    let err = payload_from_wit(payload(vec![leaf("")])).unwrap_err();
    assert!(err.contains("empty name"), "{err}");
}

#[test]
fn a_dotted_name_is_rejected_because_payloads_are_flat() {
    let err = payload_from_wit(payload(vec![leaf("a.b")])).unwrap_err();
    assert!(err.contains("flat"), "{err}");
}

/// A leaf named after a structural store property is rejected at the boundary, not
/// left for the store. A store error stops the node, and the host owes a rejection.
#[test]
fn a_reserved_leaf_name_is_rejected_and_named() {
    let err = payload_from_wit(payload(vec![leaf("contract_id")])).unwrap_err();
    assert!(err.contains("contract_id") && err.contains("reserved"), "{err}");
}

/// `_lock` is the subtle one. `altcanton-store` sets it on the target of an exercise
/// and removes it at the end of the commit, so before the guard existed a payload
/// field of that name was deleted in silence.
#[test]
fn a_leaf_named_lock_is_rejected() {
    let err = payload_from_wit(payload(vec![leaf("_lock")])).unwrap_err();
    assert!(err.contains("_lock"), "{err}");
}

/// The rule holds for a choice argument too, though its keys land under an `arg.`
/// prefix and cannot collide today. That prefix is one writer's detail rather than a
/// guarantee, and an author should not have to know which payload makes a name legal.
#[test]
fn a_reserved_leaf_name_is_rejected_in_a_choice_payload_too() {
    let mut p = payload(vec![leaf("offset")]);
    p.choice = Some("Transfer".into());
    let err = payload_from_wit(p).unwrap_err();
    assert!(err.contains("offset") && err.contains("reserved"), "{err}");
}

/// The control: `choice_name` is not reserved, so it passes. Without this a check
/// that rejected every name would read the same as one that rejects the eight.
#[test]
fn a_leaf_named_choice_name_is_accepted() {
    let (_, _, args) = payload_from_wit(payload(vec![leaf("choice_name")])).unwrap();
    assert_eq!(args, fm!{"choice_name" => 1i64});
}

/// A well-formed payload passes, which is what says the three rules reject something
/// specific rather than everything.
#[test]
fn a_well_formed_payload_is_accepted_and_keeps_its_code_ref() {
    let (code, choice, args) =
        payload_from_wit(payload(vec![leaf("a"), leaf("b")])).unwrap();
    assert_eq!(code, CodeRef::new("m", "T"));
    assert_eq!(choice, None);
    assert_eq!(args, fm!{"a" => 1i64, "b" => 1i64});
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

#[test]
fn a_command_naming_the_wrong_template_is_rejected() {
    // The check fires straight after `resolve` and before any wasm call, so this
    // needs a reader and no component. That ordering is the point: a wrong-target
    // command never reaches contract code.
    let mut reader = InMemoryContracts::new();
    reader.insert("c0", CodeRef::new("token", "Token"),
                  fm!{"owner" => "alice"}, &["alice"], &[]);
    let interp = Interpreter::new(vec![]).unwrap().with_reader(Rc::new(reader));
    let err = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Exercise {
            target: "c0".into(),
            code_ref: Some(CodeRef::new("market", "Listing")),   // wrong template
            choice: "Transfer".into(),
            arg: fm!{},
        }],
    ).unwrap_err();
    let ExErr::Reject(msg) = err else { panic!("expected a rejection, got {err:?}") };
    assert!(msg.contains("market#Listing") && msg.contains("token#Token"), "{msg}");
}

/// The same command with the right template gets past the check and fails later, on
/// the missing component. Without this the test above would pass even if the check
/// rejected everything.
#[test]
fn a_command_naming_the_right_template_gets_past_the_check() {
    let mut reader = InMemoryContracts::new();
    reader.insert("c0", CodeRef::new("token", "Token"),
                  fm!{"owner" => "alice"}, &["alice"], &[]);
    let interp = Interpreter::new(vec![]).unwrap().with_reader(Rc::new(reader));
    let err = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Exercise {
            target: "c0".into(),
            code_ref: Some(CodeRef::new("token", "Token")),
            choice: "Transfer".into(),
            arg: fm!{},
        }],
    ).unwrap_err();
    assert!(matches!(err, ExErr::MissingModule(ref m) if m == "token"), "got {err:?}");
}
