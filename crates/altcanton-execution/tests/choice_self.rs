//! A choice body reads the id of the contract it is exercised on, Daml's `self` (the #284
//! design). The host passes the target it resolved, so the id is the same for a contract in the
//! store and for one created earlier in the same transaction. `probes`' `Peek` fetches its own
//! id, which puts that id into the tree, and `Selfish` archives its own contract from a consuming
//! body, which Daml's pre-consuming rule refuses (§5): the interpreter records it, and the
//! consistency walk every confirmer runs (check 4 reuses Layer 1's) rejects it.

use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::testing::fixture_package;
use altcanton_model::transaction::{Action, Exercise, Transaction};
use altcanton_model::{fm, CodeRef, PartyId, Seed, Value};
use altcanton_validation::error::RejectionReason;
use altcanton_validation::validate;
use std::sync::Arc;

const STORED: &str = "1#0";

fn alice() -> Vec<PartyId> { vec![PartyId("alice".into())] }

fn ticker() -> altcanton_model::FieldMap {
    fm!{"owner" => Value::Party("alice".into()), "seq" => 0i64}
}

fn stored() -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("probes"), STORED, CodeRef::new("probes", "Ticker"), ticker(), &["alice"], &[]);
    r
}

fn interp(reader: InMemoryContracts) -> Interpreter {
    Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())])
        .unwrap()
        .with_reader(Arc::new(reader))
}

fn create() -> Command {
    Command::Create { code_ref: CodeRef::new("probes", "Ticker"), args: ticker() }
}

fn exercise(target: &str, choice: &str) -> Command {
    Command::Exercise { target: target.into(), code_ref: Some(CodeRef::new("probes", "Ticker")),
        choice: choice.into(), arg: fm!{}, interface: None }
}

/// The id the first create of a transaction under `Seed::ZERO` gets. A contract id is final when
/// it is created, so the same create in the same place gets it again.
async fn first_created_id() -> String {
    let tx = interp(InMemoryContracts::new())
        .run_commands(alice(), Seed::ZERO, &[create()]).await.unwrap();
    let Action::Create(c) = &tx.roots[0] else { panic!("expected a create") };
    c.contract_id.0.clone()
}

fn only_exercise(tx: &Transaction) -> &Exercise {
    let Some(Action::Exercise(e)) = tx.roots.last() else { panic!("expected an exercise root, got {:?}", tx.roots) };
    e
}

/// The body's fetch names the id the body was given.
fn peeked(e: &Exercise) -> &str {
    let [Action::Fetch(f)] = e.consequences.as_slice() else {
        panic!("expected Peek to fetch once, got {:?}", e.consequences)
    };
    &f.target.0
}

#[tokio::test]
async fn a_body_reads_the_id_of_a_stored_contract() {
    let tx = interp(stored())
        .run_commands(alice(), Seed::ZERO, &[exercise(STORED, "Peek")]).await.unwrap();
    let e = only_exercise(&tx);
    assert_eq!((e.target.0.as_str(), e.consuming), (STORED, false));
    assert_eq!(peeked(e), STORED);
    // The control for the rejections below: the same contract, used through `self_id` from a
    // nonconsuming body, is valid, so their rejection comes from the self-archive.
    validate(&tx, &stored()).expect("the fact store never fails").expect("Peek is valid");
}

#[tokio::test]
async fn a_body_reads_the_id_of_a_contract_created_earlier_in_the_transaction() {
    let id = first_created_id().await;
    let tx = interp(InMemoryContracts::new())
        .run_commands(alice(), Seed::ZERO, &[create(), exercise(&id, "Peek")]).await.unwrap();
    let Action::Create(c) = &tx.roots[0] else { panic!("expected the create first") };
    assert_eq!(c.contract_id.0, id);
    assert_eq!(peeked(only_exercise(&tx)), id);
    validate(&tx, &InMemoryContracts::new()).expect("the fact store never fails").expect("Peek is valid");
}

fn assert_inconsistent(tx: &Transaction, store: &InMemoryContracts) {
    let e = only_exercise(tx);
    assert!(e.consuming, "Selfish consumes its target");
    let [Action::Exercise(archive)] = e.consequences.as_slice() else {
        panic!("expected one nested Archive, got {:?}", e.consequences)
    };
    assert_eq!((archive.choice.as_str(), &archive.target), ("Archive", &e.target), "the body archived self_id");
    let rejection = validate(tx, store).expect("the fact store never fails")
        .expect_err("a consuming body that archives its own contract must be rejected");
    assert!(matches!(rejection.reason, RejectionReason::Inconsistent(_)), "{rejection}");
}

#[tokio::test]
async fn a_consuming_body_that_archives_its_stored_contract_is_rejected() {
    let tx = interp(stored())
        .run_commands(alice(), Seed::ZERO, &[exercise(STORED, "Selfish")]).await.unwrap();
    assert_inconsistent(&tx, &stored());
}

#[tokio::test]
async fn a_consuming_body_that_archives_a_contract_created_in_the_transaction_is_rejected() {
    let id = first_created_id().await;
    let tx = interp(InMemoryContracts::new())
        .run_commands(alice(), Seed::ZERO, &[create(), exercise(&id, "Selfish")]).await.unwrap();
    assert_inconsistent(&tx, &InMemoryContracts::new());
}
