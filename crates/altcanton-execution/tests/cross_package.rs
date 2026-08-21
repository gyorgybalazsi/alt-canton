//! A package can create and exercise across a package boundary.
//!
//! The dispatch-codegen spec's §7.1 claimed this and nothing tested it. The claim is not that the
//! call succeeds — it is that the host routes each call by the code ref it receives, to the
//! component that serves *that* package. A test asserting only `is_ok` would pass against a host
//! that sent everything to one component, which is the exact thing §7.1 says it does not do.
//!
//! So both tests assert the shape of the tree, and both name the package in the code ref.
//!
//! `market` defines `Listing` and imports the `token` package's Rust types from `token-lib`.
//! `Mint` creates a `Token`; `Resell` exercises `Transfer` on one.

use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use serde_json::json;
use std::rc::Rc;

/// Both components, registered under the module each one serves.
fn both_components() -> Vec<(String, std::path::PathBuf)> {
    vec![
        ("market".into(), "tests/fixtures/market.wasm".into()),
        ("token".into(), "tests/fixtures/token.wasm".into()),
    ]
}

fn alice() -> Vec<PartyId> {
    vec![PartyId("alice".into())]
}

#[test]
fn a_package_creates_another_packages_template() {
    let mut r = InMemoryContracts::new();
    r.insert("1#0", CodeRef::new("market", "Listing"), json!({"seller":"alice"}), &["alice"], &[]);

    let tx = Interpreter::new(both_components())
        .unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(alice(), Seed::ZERO, "1#0", "Mint", json!({"amount": 7}))
        .unwrap();

    let Action::Exercise(mint) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert_eq!(mint.choice, "Mint");
    assert_eq!(mint.consequences.len(), 1);

    let Action::Create(token) = &mint.consequences[0] else {
        panic!("expected Mint to create, got {:?}", mint.consequences[0])
    };
    // The load-bearing assertion. `market` ran the choice body, and the created contract belongs to
    // `token`, because `ac::create` passed `Token::MODULE` from the library crate.
    assert_eq!(token.code_ref, CodeRef::new("token", "Token"));
    assert_eq!(token.arguments["amount"], 7);
    // The signatories are the ones the `token` component computed, not the ones `market` would.
    assert_eq!(token.signatories.to_vec(), vec![PartyId("alice".into())]);
}

#[test]
fn a_package_exercises_another_packages_choice() {
    let mut r = InMemoryContracts::new();
    r.insert("1#0", CodeRef::new("market", "Listing"), json!({"seller":"alice"}), &["alice"], &[]);
    r.insert("2#0", CodeRef::new("token", "Token"), json!({"owner":"alice","amount":7}), &["alice"], &[]);

    let tx = Interpreter::new(both_components())
        .unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(
            alice(),
            Seed::ZERO,
            "1#0",
            "Resell",
            json!({"token": "2#0", "to": "bob"}),
        )
        .unwrap();

    let Action::Exercise(resell) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert_eq!(resell.choice, "Resell");
    assert_eq!(resell.consequences.len(), 1);

    // The nested exercise ran inside the `token` component: `Transfer` is a choice `market` does
    // not define and does not list.
    let Action::Exercise(transfer) = &resell.consequences[0] else {
        panic!("expected Resell to exercise, got {:?}", resell.consequences[0])
    };
    assert_eq!(transfer.choice, "Transfer");
    assert_eq!(transfer.target, ContractId("2#0".into()));
    assert!(transfer.consuming, "Transfer archives the token it moves");

    // And its own consequence is a `token` contract, so the tree crosses the boundary twice.
    let Action::Create(moved) = &transfer.consequences[0] else {
        panic!("expected Transfer to create, got {:?}", transfer.consequences[0])
    };
    assert_eq!(moved.code_ref, CodeRef::new("token", "Token"));
    assert_eq!(moved.arguments["owner"], "bob");
    assert_eq!(moved.arguments["amount"], 7);
    assert_eq!(moved.signatories.to_vec(), vec![PartyId("bob".into())]);
}
