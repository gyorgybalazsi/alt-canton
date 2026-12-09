//! The `disclosure` guest, whose contracts declare an observer. The other
//! example contracts declare none, so the `observers` export and the
//! stakeholder half of projection had no end-to-end coverage before this.

use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::fm;
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{CodeRef, PartyId, Seed};
use std::sync::Arc;

fn party(s: &str) -> PartyId { PartyId(s.into()) }

fn interp(reader: InMemoryContracts) -> Interpreter {
    Interpreter::new(vec![("disclosure".into(), "tests/fixtures/disclosure.wasm".into())])
        .unwrap()
        .with_reader(Arc::new(reader))
}

async fn create_shared() -> Transaction {
    interp(InMemoryContracts::new())
        .run_commands(vec![party("alice")], Seed::ZERO, &[Command::Create {
            code_ref: CodeRef::new("disclosure", "Shared"),
            args: altcanton_model::fm!{"owner" => altcanton_model::Value::Party("alice".into()), "watcher" => altcanton_model::Value::Party("bob".into()), "amount" => 100i64},
        }]).await
        .unwrap()
}

#[tokio::test]
async fn a_shared_contract_declares_its_watcher_as_an_observer() {
    let tx = create_shared().await;
    let Action::Create(c) = &tx.roots[0] else { panic!("expected a create") };
    assert_eq!(c.signatories.to_vec(), vec![party("alice")]);
    assert_eq!(c.observers, vec![party("bob")]);
}

#[tokio::test]
async fn owner_and_watcher_must_differ() {
    let err = interp(InMemoryContracts::new())
        .run_commands(vec![party("alice")], Seed::ZERO, &[Command::Create {
            code_ref: CodeRef::new("disclosure", "Shared"),
            args: altcanton_model::fm!{"owner" => altcanton_model::Value::Party("alice".into()), "watcher" => altcanton_model::Value::Party("alice".into()), "amount" => 1i64},
        }]).await
        .unwrap_err();
    assert!(format!("{err:?}").contains("must differ"), "got: {err:?}");
}

#[tokio::test]
async fn archiving_a_shared_contract_is_consuming_and_has_no_consequence() {
    let created = create_shared().await;
    let Action::Create(c) = &created.roots[0] else { panic!("expected a create") };

    let mut reader = InMemoryContracts::new();
    reader.insert(c.package, &c.contract_id.0, c.code_ref.clone(), c.arguments.clone(), &["alice"], &["bob"]);
    let tx = interp(reader)
        .run_commands(vec![party("alice")], Seed::ZERO, &[Command::Exercise {
            target: c.contract_id.0.clone(),
            code_ref: Some(c.code_ref.clone()),
            choice: "Archive".into(),
            arg: fm!{},
            interface: None,
        }]).await
        .unwrap();

    let Action::Exercise(e) = &tx.roots[0] else { panic!("expected an exercise") };
    assert!(e.consuming);
    assert_eq!(e.actors.to_vec(), vec![party("alice")]);
    assert!(e.consequences.is_empty());
}

/// The whole point of `Reveal`: a party that is a stakeholder of neither contract
/// witnesses the exercise as a choice observer, and so learns of the contract it
/// creates. That is divulgence, and it is what the Layer 3 demo shows.
#[tokio::test]
async fn reveal_consumes_the_private_contract_and_creates_a_revealed_one() {
    let created = interp(InMemoryContracts::new())
        .run_commands(vec![party("alice")], Seed::ZERO, &[Command::Create {
            code_ref: CodeRef::new("disclosure", "Private"),
            args: altcanton_model::fm!{"owner" => altcanton_model::Value::Party("alice".into()), "amount" => 7i64},
        }]).await
        .unwrap();
    let Action::Create(c) = &created.roots[0] else { panic!("expected a create") };
    assert!(c.observers.is_empty(), "a private contract has no observers");

    let mut reader = InMemoryContracts::new();
    reader.insert(c.package, &c.contract_id.0, c.code_ref.clone(), c.arguments.clone(), &["alice"], &[]);
    let tx = interp(reader)
        .run_commands(vec![party("alice")], Seed::ZERO, &[Command::Exercise {
            target: c.contract_id.0.clone(),
            code_ref: Some(c.code_ref.clone()),
            choice: "Reveal".into(),
            arg: altcanton_model::fm!{"to" => altcanton_model::Value::Party("bob".into())},
            interface: None,
        }]).await
        .unwrap();

    let Action::Exercise(e) = &tx.roots[0] else { panic!("expected an exercise") };
    assert!(e.consuming);
    assert_eq!(e.choice_observers, vec![party("bob")]);
    assert_eq!(e.consequences.len(), 1);
    let Action::Create(child) = &e.consequences[0] else { panic!("expected a create consequence") };
    assert_eq!(child.code_ref, CodeRef::new("disclosure", "Revealed"));
    assert_eq!(child.signatories.to_vec(), vec![party("alice")]);
    assert!(child.observers.is_empty(), "bob holds it only by divulgence, not as a stakeholder");
}
