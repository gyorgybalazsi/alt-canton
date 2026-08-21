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

// --- §14 item 5: typed client commands -------------------------------------------------------
//
// A submitter used to write a code ref beside an untyped `serde_json::Value`, which is the same
// pair the guests wrote before `guest!` derived their dispatch. A typo in either half compiled.
//
// These two build the command from the Rust type instead, and from the *same* type the `token`
// component compiles, because `token-lib` is a plain library crate both can depend on. That
// sharing is what the library crate bought beyond the cross-package path itself.

use altcanton_execution::interp::Command;
use token_lib::{Token, Transfer};

#[test]
fn a_client_builds_a_create_command_from_the_template_type() {
    let cmd = Command::create(&Token { owner: "alice".into(), amount: 3 });

    // The code ref came from the type. No string in this test names the package or the template.
    let Command::Create { code_ref, .. } = &cmd else { panic!("expected a create command") };
    assert_eq!(*code_ref, CodeRef::new("token", "Token"));

    let tx = Interpreter::new(both_components())
        .unwrap()
        .run_commands(alice(), Seed::ZERO, &[cmd])
        .unwrap();

    let Action::Create(created) = &tx.roots[0] else { panic!("expected a create root") };
    assert_eq!(created.code_ref, CodeRef::new("token", "Token"));
    assert_eq!(created.arguments["amount"], 3);
    assert_eq!(created.signatories.to_vec(), vec![PartyId("alice".into())]);
}

#[test]
fn a_client_builds_an_exercise_command_from_the_choice_type() {
    let mut r = InMemoryContracts::new();
    r.insert("2#0", CodeRef::new("token", "Token"), json!({"owner":"alice","amount":7}), &["alice"], &[]);

    // The choice name came from the type, and the choice's template never appears: the host
    // resolves the target's own code ref and routes by that.
    let cmd = Command::exercise("2#0", &Transfer { to: "bob".into() });
    let Command::Exercise { choice, .. } = &cmd else { panic!("expected an exercise command") };
    assert_eq!(choice, "Transfer");

    let tx = Interpreter::new(both_components())
        .unwrap()
        .with_reader(Rc::new(r))
        .run_commands(alice(), Seed::ZERO, &[cmd])
        .unwrap();

    let Action::Exercise(ex) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert_eq!(ex.choice, "Transfer");
    assert!(ex.consuming);
    let Action::Create(moved) = &ex.consequences[0] else { panic!("expected Transfer to create") };
    assert_eq!(moved.code_ref, CodeRef::new("token", "Token"));
    assert_eq!(moved.arguments["owner"], "bob");
}
