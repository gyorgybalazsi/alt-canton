//! The host against a guest that builds its own value arena badly.
//!
//! `tests/payload_validation.rs` pins the same rules by calling
//! `payload_from_wit` directly. These do not re-prove the rules. They prove the
//! real WebAssembly path reaches them: a guest reaches the host through the
//! `create` import, and nothing between the two repairs an arena.
//!
//! The probe builds each arena by hand, as WIT nodes. `guest!`'s bridge writes a
//! well-formed arena from a `Value` whose records are maps, so it can produce none of these.

use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use std::sync::Arc;

/// Exercise `probes#Ticker.Malformed`, which creates a contract from a payload the
/// derive could not have built. `which` selects the malformation.
async fn malformed(which: i64) -> String {
    let mut reader = InMemoryContracts::new();
    reader.insert(fixture_package("probes"), "c0", CodeRef::new("probes", "Ticker"),
                  fm!{"owner" => altcanton_model::Value::Party("alice".into()), "seq" => 0i64}, &["alice"], &[]);
    let interp = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())])
        .unwrap()
        .with_reader(Arc::new(reader));
    let err = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Exercise {
            target: "c0".into(),
            code_ref: Some(CodeRef::new("probes", "Ticker")),
            choice: "Malformed".into(),
            arg: fm!{"which" => which},
            interface: None,
        }],
    ).await.unwrap_err();
    format!("{err:?}")
}

#[tokio::test]
async fn a_guest_that_names_one_field_twice_is_rejected() {
    let err = malformed(0).await;
    assert!(err.contains("a record holds one key twice"), "{err}");
}

#[tokio::test]
async fn a_guest_that_sends_an_unnamed_field_is_rejected() {
    let err = malformed(1).await;
    assert!(err.contains("`` is not a name"), "{err}");
}

#[tokio::test]
async fn a_guest_that_sends_a_dotted_field_name_is_rejected() {
    let err = malformed(2).await;
    assert!(err.contains("`owner.inner` is not a name"), "{err}");
}

#[tokio::test]
async fn a_guest_that_sends_a_reserved_field_name_is_rejected() {
    let err = malformed(3).await;
    assert!(err.contains("_lock") && err.contains("reserved"), "{err}");
}

#[tokio::test]
async fn a_guest_that_sends_a_cycle_is_rejected() {
    let err = malformed(10).await;
    assert!(err.contains("arena node 0 names node 0, which is not after it"), "{err}");
}

#[tokio::test]
async fn a_guest_that_shares_a_node_is_rejected() {
    let err = malformed(11).await;
    assert!(err.contains("arena node 2 is named twice"), "{err}");
}

#[tokio::test]
async fn a_guest_that_nests_too_deep_is_rejected() {
    let err = malformed(12).await;
    assert!(err.contains("nests deeper than 100"), "{err}");
}

#[tokio::test]
async fn a_guest_that_sends_an_orphan_is_rejected() {
    let err = malformed(13).await;
    assert!(err.contains("arena node 3 is named by no node"), "{err}");
}

/// The control, and it must use the **same** hand-built path. An earlier version
/// exercised `Tick`, which builds its payload through `#[derive(Payload)]`, so it
/// shared no line with the tests above and proved nothing about them. `which = 99`
/// sends a well-formed arena through `Malformed` itself.
#[tokio::test]
async fn the_same_hand_built_path_succeeds_on_a_well_formed_payload() {
    let mut reader = InMemoryContracts::new();
    reader.insert(fixture_package("probes"), "c0", CodeRef::new("probes", "Ticker"),
                  fm!{"owner" => altcanton_model::Value::Party("alice".into()), "seq" => 0i64}, &["alice"], &[]);
    let interp = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())])
        .unwrap()
        .with_reader(Arc::new(reader));
    let tx = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Exercise {
            target: "c0".into(),
            code_ref: Some(CodeRef::new("probes", "Ticker")),
            choice: "Malformed".into(),
            arg: fm!{"which" => 99i64},
            interface: None,
        }],
    ).await;
    assert!(tx.is_ok(), "a well-formed hand-built payload must commit: {tx:?}");
}
