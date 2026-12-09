//! The implicit `Archive` choice. Daml's compiler gives every template one, consuming and
//! controlled by the template's signatories, and `guest!` now does the same. `counter` declares
//! no `Archive` of its own, so before `guest!` generated one, every test here failed with the
//! guest's unknown-choice error.

use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create};
use altcanton_model::{CodeRef, PartyId, Seed};
use std::sync::Arc;

fn party(s: &str) -> PartyId { PartyId(s.into()) }

fn interp(reader: InMemoryContracts) -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())])
        .unwrap()
        .with_reader(Arc::new(reader))
}

async fn created_counter() -> Create {
    let tx = interp(InMemoryContracts::new())
        .run_commands(vec![party("alice")], Seed::ZERO, &[Command::Create {
            code_ref: CodeRef::new("counter", "Counter"),
            args: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64},
        }]).await
        .unwrap();
    let Action::Create(c) = &tx.roots[0] else { panic!("expected a create") };
    c.clone()
}

fn archive(c: &Create, arg: altcanton_model::FieldMap) -> Command {
    Command::Exercise {
        target: c.contract_id.0.clone(),
        code_ref: Some(c.code_ref.clone()),
        choice: "Archive".into(),
        arg,
        interface: None,
    }
}

fn reader_holding(c: &Create) -> InMemoryContracts {
    let mut reader = InMemoryContracts::new();
    reader.insert(c.package, &c.contract_id.0, c.code_ref.clone(), c.arguments.clone(), &["alice"], &[]);
    reader
}

#[tokio::test]
async fn a_template_without_an_archive_choice_of_its_own_can_be_archived() {
    let c = created_counter().await;
    let tx = interp(reader_holding(&c))
        .run_commands(vec![party("alice")], Seed::ZERO, &[archive(&c, fm!{})]).await
        .unwrap();

    let Action::Exercise(e) = &tx.roots[0] else { panic!("expected an exercise") };
    assert_eq!(e.choice, "Archive");
    assert!(e.consuming, "Archive consumes its target");
    assert_eq!(e.actors.to_vec(), vec![party("alice")], "the signatories control Archive");
    assert!(e.choice_observers.is_empty());
    assert!(e.consequences.is_empty(), "Archive does nothing but consume");
}

#[tokio::test]
async fn the_implicit_archive_refuses_an_argument() {
    let c = created_counter().await;
    let err = interp(reader_holding(&c))
        .run_commands(vec![party("alice")], Seed::ZERO, &[archive(&c, fm!{"extra" => 1i64})]).await
        .unwrap_err();
    assert!(format!("{err:?}").contains("Archive takes no argument"), "got: {err:?}");
}
