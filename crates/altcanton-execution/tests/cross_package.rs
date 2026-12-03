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

use altcanton_execution::testing::fixture_package;
use altcanton_contract::{create_args, exercise_args};
use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_validation::validate;
use altcanton_model::fm;
use std::sync::Arc;
use token_lib::{Token, Transfer};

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

/// The facts both directions run against. Built fresh each call, because `validate` needs a store of
/// its own beside the one the interpreter read from.
///
/// `acme` issues the token and `alice` holds it. That split is load-bearing: a token signed by its
/// holder cannot be transferred, because the new contract would be signed by a recipient who has
/// authorized nothing at that point in the tree. See the note on `Token` in `token-lib`.
fn facts() -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("market"), "1#0", CodeRef::new("market", "Listing"), fm!{"seller" => "alice"}, &["alice"], &[]);
    r.insert(
        fixture_package("token"), "2#0",
        CodeRef::new("token", "Token"),
        fm!{"issuer" => "acme", "owner" => "alice", "amount" => 7i64},
        &["acme"],
        &["alice"],
    );
    r
}

#[tokio::test]
async fn a_package_creates_another_packages_template() {
    let tx = Interpreter::new(both_components())
        .unwrap()
        .with_reader(Arc::new(facts()))
        .run_exercise_command(alice(), Seed::ZERO, "1#0", "Mint", fm!{"amount" => 7i64}).await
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
    assert_eq!(token.arguments.0["amount"], altcanton_model::Value::Int64(7));
    // The signatories are the ones the `token` component computed, not the ones `market` would.
    assert_eq!(token.signatories.to_vec(), vec![PartyId("alice".into())]);

    // And the tree the interpreter built is one Layer 1 accepts. Without this the suite could not
    // tell a routable transaction from a committable one, which is how an unauthorized create
    // survived review three times.
    validate(&tx, &facts()).expect("the fact store never fails")
        .expect("the create direction must produce a valid Layer 1 transaction");
}

/// Registering two components under one module id fails at startup.
///
/// This is the mirror of the test below, and it used to be the silent one. `HashMap::insert` let
/// the last entry win, so a deployment with a copy-pasted key started cleanly and every call to the
/// shadowed package came back `unknown template` — a contract-logic rejection standing in for a
/// deployment fault. Registering one component per module only became the normal case with
/// cross-package work, which is why this had never bitten.
#[test]
fn registering_one_module_twice_fails_at_startup() {
    // `Interpreter` is not `Debug`, so `unwrap_err` is unavailable; this also gives a readable
    // failure if the guard is ever removed.
    let err = match Interpreter::new(vec![
        ("token".into(), "tests/fixtures/token.wasm".into()),
        ("token".into(), "tests/fixtures/market.wasm".into()),
    ]) {
        Ok(_) => panic!("registering one module twice should not succeed"),
        Err(e) => e,
    };

    let msg = format!("{err}");
    assert!(
        msg.contains("module token is registered twice"),
        "startup should name the duplicated module, got: {msg}"
    );
}

/// A cross-package call into a package the host has not registered aborts the transaction, and the
/// message names the module it could not find.
///
/// **It deliberately does not reach the guest as a catchable error**, unlike a rejected `fetch` or
/// `exercise`. Letting a guest observe which components a host has registered would make the
/// transaction it produces depend on that host's configuration. Two participants with different
/// registries would then build different trees from one command, and conformance re-interpretation
/// would disagree about which is right. A missing component is a deployment fault, not something a
/// contract author can handle.
///
/// Before this sub-project a guest could only reach its own package, so this path was unreachable
/// from guest code and nothing covered it. It is now the routine failure mode for a misconfigured
/// host, which is why it gets a test.
#[tokio::test]
async fn a_call_into_an_unregistered_package_aborts_and_names_it() {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("market"), "1#0", CodeRef::new("market", "Listing"), fm!{"seller" => "alice"}, &["alice"], &[]);

    let err = Interpreter::new(vec![("market".into(), "tests/fixtures/market.wasm".into())])
        .unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(alice(), Seed::ZERO, "1#0", "Mint", fm!{"amount" => 5i64}).await
        .unwrap_err();

    let msg = format!("{err:?}");
    assert!(
        msg.contains("unknown module: token"),
        "the failure should say which package it could not find, got: {msg}"
    );
}

/// The create direction, on the failure path, which discriminates where the happy path cannot.
///
/// `Listing` and `Token` both name a single signatory, and in the test above both resolve to
/// "alice", so that assertion alone would hold whichever component answered. This one cannot: the
/// rule lives in `token-lib` and `market` has no row for `token#Token` at all. Getting this message
/// back means the host asked the `token` component for the precondition of a contract the `market`
/// component's choice body created.
#[tokio::test]
async fn the_defining_package_runs_the_precondition() {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("market"), "1#0", CodeRef::new("market", "Listing"), fm!{"seller" => "alice"}, &["alice"], &[]);

    let err = Interpreter::new(both_components())
        .unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(alice(), Seed::ZERO, "1#0", "Mint", fm!{"amount" => 0i64}).await
        .unwrap_err();

    let msg = format!("{err:?}");
    assert!(msg.contains("token#Token"), "the message should name the defining package, got: {msg}");
    assert!(
        msg.contains("amount must be positive"),
        "the message should carry the cause only token-lib defines, got: {msg}"
    );
}

#[tokio::test]
async fn a_package_exercises_another_packages_choice() {
    let tx = Interpreter::new(both_components())
        .unwrap()
        .with_reader(Arc::new(facts()))
        .run_exercise_command(
            alice(),
            Seed::ZERO,
            "1#0",
            "Resell",
            fm!{"token" => "2#0", "to" => "bob"},
        ).await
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
    assert_eq!(moved.arguments.0["owner"], altcanton_model::Value::Text("bob".into()));
    assert_eq!(moved.arguments.0["amount"], altcanton_model::Value::Int64(7));

    // The issuer carries over and still signs; only the holder changed, and a holder is an observer.
    // That is what makes the transfer authorizable at all.
    assert_eq!(moved.signatories.to_vec(), vec![PartyId("acme".into())]);
    assert_eq!(moved.observers, vec![PartyId("bob".into())]);

    validate(&tx, &facts()).expect("the fact store never fails")
        .expect("the exercise direction must produce a valid Layer 1 transaction");
}

// --- §14 item 5: typed client commands -------------------------------------------------------
//
// A submitter used to write a code ref beside an untyped `serde_json::Value`, which is the same
// pair the guests wrote before `guest!` derived their dispatch. A typo in either half compiled.
//
// These two build the command from the Rust type instead, and from the *same* type the `token`
// component compiles, because `token-lib` is a plain library crate both can depend on. That
// sharing is what the library crate bought beyond the cross-package path itself.
//
// `create_args` and `exercise_args` live in `altcanton-contract`. Neither returns a `Command`,
// because a `Command` carries an `altcanton_model::CodeRef` and the authoring crate does not depend
// on the model crate — taking that dependency would make every guest compile it into wasm. So the
// host needs no change, which is what §14 item 5 said.
//
// `create_args` takes `CodeRef::new` and calls it. That is how it can order the module and the name
// without naming the type they go into.

#[tokio::test]
async fn a_client_builds_a_create_command_from_the_template_type() {
    let cmd = create_args(
        &Token { issuer: "alice".into(), owner: "alice".into(), amount: altcanton_contract::Int::new(3) },
        |module, name, leaves| Command::Create {
            code_ref: CodeRef::new(module, name),
            args: leaves.into(),
        },
    );

    // Nothing in the two statements above names the package or the template, and neither orders the
    // module against the name — `create_args` hands both to `CodeRef::new`. The assertion below
    // does name them, which is the point: it checks what the type
    // produced against what the package is called.
    let Command::Create { code_ref, .. } = &cmd else { panic!("expected a create command") };
    assert_eq!(*code_ref, CodeRef::new("token", "Token"));

    let tx = Interpreter::new(both_components())
        .unwrap()
        .run_commands(alice(), Seed::ZERO, &[cmd]).await
        .unwrap();

    let Action::Create(created) = &tx.roots[0] else { panic!("expected a create root") };
    assert_eq!(created.code_ref, CodeRef::new("token", "Token"));
    assert_eq!(created.arguments.0["amount"], altcanton_model::Value::Int64(3));
    assert_eq!(created.signatories.to_vec(), vec![PartyId("alice".into())]);
}

#[tokio::test]
async fn a_client_builds_an_exercise_command_from_the_choice_type() {
    // The choice name and its template both come from the type. The template is what the
    // host compares against the target's own code ref, which is what closes #40.
    let cmd = exercise_args(
        &Transfer { to: "bob".into() },
        |module, name, choice, leaves| Command::Exercise {
            target: "2#0".into(),
            code_ref: Some(CodeRef::new(module, name)),
            choice: choice.into(),
            arg: leaves.into(),
        },
    );
    let Command::Exercise { choice, code_ref, .. } = &cmd else { panic!("expected an exercise command") };
    assert_eq!(choice, "Transfer");
    assert_eq!(code_ref.as_ref(), Some(&CodeRef::new("token", "Token")));

    let tx = Interpreter::new(both_components())
        .unwrap()
        .with_reader(Arc::new(facts()))
        .run_commands(alice(), Seed::ZERO, &[cmd]).await
        .unwrap();

    let Action::Exercise(ex) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert_eq!(ex.choice, "Transfer");
    assert!(ex.consuming);
    let Action::Create(moved) = &ex.consequences[0] else { panic!("expected Transfer to create") };
    assert_eq!(moved.code_ref, CodeRef::new("token", "Token"));
    assert_eq!(moved.arguments.0["owner"], altcanton_model::Value::Text("bob".into()));
}

/// The claim `exercise_args` supplies is not decoration. A target of the wrong template
/// is rejected before any contract code runs, which is what issue #40 asked for.
///
/// `facts()` holds `2#0` as a `token#Token`. Aiming the same choice at `1#0`, a
/// `market#Listing`, used to run `Listing`'s package instead of failing.
#[tokio::test]
async fn a_choice_aimed_at_another_packages_contract_is_rejected() {
    let cmd = exercise_args(
        &Transfer { to: "bob".into() },
        |module, name, choice, leaves| Command::Exercise {
            target: "1#0".into(),
            code_ref: Some(CodeRef::new(module, name)),
            choice: choice.into(),
            arg: leaves.into(),
        },
    );
    let err = Interpreter::new(both_components())
        .unwrap()
        .with_reader(Arc::new(facts()))
        .run_commands(alice(), Seed::ZERO, &[cmd]).await
        .unwrap_err();
    let ExErr::Reject(msg) = err else { panic!("expected a rejection, got {err:?}") };
    assert!(msg.contains("token#Token") && msg.contains("market#Listing"), "{msg}");
}
