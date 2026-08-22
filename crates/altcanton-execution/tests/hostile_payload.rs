//! The host against a guest that builds its own leaves badly.
//!
//! `tests/payload_validation.rs` pins the same four rules by calling
//! `payload_from_wit` directly. These do not re-prove the rules. They prove the
//! real WebAssembly path reaches them: a guest reaches the host through
//! `Ledger::create`, and nothing between the two flattens a payload any more.
//!
//! The probe builds each payload by hand. `#[derive(Payload)]` emits one leaf per
//! field, named after the field, so it can produce none of these four.

use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use std::rc::Rc;

/// Exercise `probes#Ticker.Malformed`, which creates a contract from a payload the
/// derive could not have built. `which` selects the malformation.
fn malformed(which: i64) -> String {
    let mut reader = InMemoryContracts::new();
    reader.insert("c0", CodeRef::new("probes", "Ticker"),
                  fm!{"owner" => "alice", "seq" => 0i64}, &["alice"], &[]);
    let interp = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())])
        .unwrap()
        .with_reader(Rc::new(reader));
    let err = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Exercise {
            target: "c0".into(),
            code_ref: Some(CodeRef::new("probes", "Ticker")),
            choice: "Malformed".into(),
            arg: fm!{"which" => which},
        }],
    ).unwrap_err();
    format!("{err:?}")
}

#[test]
fn a_guest_that_names_one_leaf_twice_is_rejected() {
    let err = malformed(0);
    assert!(err.contains("`owner` twice"), "{err}");
}

#[test]
fn a_guest_that_sends_an_unnamed_leaf_is_rejected() {
    let err = malformed(1);
    assert!(err.contains("empty name"), "{err}");
}

#[test]
fn a_guest_that_sends_a_dotted_leaf_name_is_rejected() {
    let err = malformed(2);
    assert!(err.contains("owner.inner") && err.contains("flat"), "{err}");
}

#[test]
fn a_guest_that_sends_a_reserved_leaf_name_is_rejected() {
    let err = malformed(3);
    assert!(err.contains("_lock") && err.contains("reserved"), "{err}");
}

/// The control, and it must use the **same** hand-built path. An earlier version
/// exercised `Tick`, which builds its payload through `#[derive(Payload)]`, so it
/// shared no line with the four tests above and proved nothing about them. `which = 4`
/// sends a well-formed payload through `Malformed` itself.
#[test]
fn the_same_hand_built_path_succeeds_on_a_well_formed_payload() {
    let mut reader = InMemoryContracts::new();
    reader.insert("c0", CodeRef::new("probes", "Ticker"),
                  fm!{"owner" => "alice", "seq" => 0i64}, &["alice"], &[]);
    let interp = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())])
        .unwrap()
        .with_reader(Rc::new(reader));
    let tx = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Exercise {
            target: "c0".into(),
            code_ref: Some(CodeRef::new("probes", "Ticker")),
            choice: "Malformed".into(),
            arg: fm!{"which" => 4i64},
        }],
    );
    assert!(tx.is_ok(), "a well-formed hand-built payload must commit: {tx:?}");
}
