//! `Interpreter::run_core`: one view core, under a seed the caller gives.

use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::fieldmap::canonical_bytes;
use altcanton_model::transaction::Action;
use altcanton_model::{derive_contract_id, derive_node_seed, fm, CodeRef, ContractId, PartyId, Seed};
use altcanton_validation::view::InputContract;
use std::sync::Arc;

fn counter_args(count: i64) -> altcanton_model::FieldMap { fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => count} }

/// The topmost action's recorded required authorizers, which stand in for the parent's context.
fn alice() -> Vec<PartyId> { vec![PartyId("alice".into())] }

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
}

fn input(id: &str, count: i64) -> InputContract {
    InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: fixture_package("counter"),
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("counter", "Counter"),
        signatories: vec![PartyId("alice".into())],
        observers: vec![],
        arguments: counter_args(count),
    }
}

/// The core's input contract is the only place the target exists: the
/// interpreter's own reader holds nothing. §16 names this case.
#[tokio::test]
async fn a_core_resolves_its_target_from_the_views_inputs() {
    let cmd = Command::Exercise { target: "5#0".into(), code_ref: None,
        choice: "Increment".into(), arg: fm!{}, interface: None };
    let action = interp().run_core(Seed([4u8; 32]), &cmd, &alice(), &[input("5#0", 7)]).await.unwrap();
    let ex = match &action { Action::Exercise(e) => e, _ => panic!("expected an exercise") };
    assert_eq!(ex.target, ContractId("5#0".into()));
    match &ex.consequences[0] {
        Action::Create(c) => assert_eq!(c.arguments.0["count"], altcanton_model::Value::Int64(8)),
        _ => panic!("expected the incremented counter"),
    }
}

/// Every id below the topmost derives from the seed the caller gave, and from
/// nothing else. This is the property a recipient holding one subtree needs.
#[tokio::test]
async fn a_cores_nested_create_derives_from_the_given_seed() {
    let given = Seed([4u8; 32]);
    let cmd = Command::Exercise { target: "5#0".into(), code_ref: None,
        choice: "Increment".into(), arg: fm!{}, interface: None };
    let action = interp().run_core(given, &cmd, &alice(), &[input("5#0", 7)]).await.unwrap();
    let ex = match &action { Action::Exercise(e) => e, _ => panic!("expected an exercise") };
    let created = match &ex.consequences[0] { Action::Create(c) => c, _ => panic!() };
    let expected = derive_contract_id(&altcanton_model::derive_salt(&derive_node_seed(&given, 0)), 0, &created.package, &created.code_ref,
        &canonical_bytes(&created.arguments), &created.signatories, &created.observers);
    assert_eq!(created.contract_id, expected);
}

/// The interpreter's own reader still answers for a contract the view does not
/// carry. A recipient re-interpreting a core reads its own store for anything
/// the core reaches beyond its inputs.
#[tokio::test]
async fn the_participants_reader_answers_what_the_view_does_not_carry() {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("counter"), "6#0", CodeRef::new("counter", "Counter"), counter_args(40), &["alice"], &[]);
    let cmd = Command::Exercise { target: "5#0".into(), code_ref: None,
        choice: "IncrementOther".into(), arg: fm!{"other" => altcanton_model::Value::ContractId("6#0".into())}, interface: None };
    let action = interp().with_reader(Arc::new(own))
        .run_core(Seed([4u8; 32]), &cmd, &alice(), &[input("5#0", 0)]).await.unwrap();
    let outer = match &action { Action::Exercise(e) => e, _ => panic!() };
    let inner = match &outer.consequences[0] { Action::Exercise(e) => e, _ => panic!() };
    assert_eq!(inner.target, ContractId("6#0".into()));
}

/// A view's input wins over the participant's own store, so a recipient
/// re-interprets against what the submitter sent rather than against a stale
/// copy of its own.
#[tokio::test]
async fn a_views_input_stands_in_front_of_the_participants_reader() {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("counter"), "5#0", CodeRef::new("counter", "Counter"), counter_args(100), &["alice"], &[]);
    let cmd = Command::Exercise { target: "5#0".into(), code_ref: None,
        choice: "Increment".into(), arg: fm!{}, interface: None };
    let action = interp().with_reader(Arc::new(own))
        .run_core(Seed([4u8; 32]), &cmd, &alice(), &[input("5#0", 7)]).await.unwrap();
    let ex = match &action { Action::Exercise(e) => e, _ => panic!() };
    match &ex.consequences[0] {
        Action::Create(c) => assert_eq!(c.arguments.0["count"], altcanton_model::Value::Int64(8)),
        _ => panic!(),
    }
}

/// A core's command arguments pass the same leaf rules a submitted command
/// does. On the wire these arrive from a submitter this participant does not
/// trust, and a field named `offset` reaching the store stops the node.
#[tokio::test]
async fn a_core_command_with_a_reserved_field_name_is_rejected() {
    let cmd = Command::Create { code_ref: CodeRef::new("counter", "Counter"),
        args: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 1i64, "offset" => 2i64} };
    let err = interp().run_core(Seed([4u8; 32]), &cmd, &alice(), &[]).await.unwrap_err();
    assert!(matches!(err, altcanton_execution::interp::ExErr::Reject(_)), "got {err:?}");
}

fn an_interface() -> Option<altcanton_model::transaction::InterfaceRef> {
    Some(altcanton_model::transaction::InterfaceRef { code_ref: CodeRef::new("asset", "Asset"),
        package: altcanton_model::PackageId([9; 32]) })
}

/// #264: a core whose action names an interface dispatches through it (stage I-2), rather than
/// run as the template action it is not. The counter has no instance of `asset`'s `Asset`, so
/// the core is refused naming the interface. The same command without the interface runs, so
/// the refusal is the interface's and not the fixture's.
#[tokio::test]
async fn a_core_through_an_interface_dispatches_through_it() {
    use altcanton_execution::interp::ExErr;
    let exercise = |interface| Command::Exercise { target: "5#0".into(), code_ref: None,
        choice: "Increment".into(), arg: fm!{}, interface };
    let fetch = |interface| Command::Fetch { target: "5#0".into(), interface };
    for (cmd, control) in [(exercise(an_interface().map(Into::into)), exercise(None)), (fetch(an_interface().map(Into::into)), fetch(None))] {
        match interp().run_core(Seed([4u8; 32]), &cmd, &alice(), &[input("5#0", 7)]).await {
            Err(ExErr::Reject(m)) => assert!(m.contains("does not implement interface asset:Asset"), "{m}"),
            other => panic!("expected a refusal naming the interface, got {other:?}"),
        }
        interp().run_core(Seed([4u8; 32]), &control, &alice(), &[input("5#0", 7)]).await.unwrap();
    }
}

/// `reinterpret` carries a root's recorded interface into the command it rebuilds, so a
/// transaction recording one dispatches through it as a core does, and is not re-run as a template
/// choice.
#[tokio::test]
async fn reinterpret_carries_a_roots_interface() {
    use altcanton_execution::interp::ExErr;
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("counter"), "5#0", CodeRef::new("counter", "Counter"), counter_args(7), &["alice"], &[]);
    let interp = interp().with_reader(Arc::new(own));
    let tx = interp.run_exercise_command(alice(), Seed([4u8; 32]), "5#0", "Increment", fm!{}).await.unwrap();
    assert_eq!(interp.reinterpret(&tx).await.unwrap(), tx);
    let mut through = tx.clone();
    match &mut through.roots[0] { Action::Exercise(e) => e.interface = an_interface(), _ => panic!() }
    match interp.reinterpret(&through).await {
        Err(ExErr::Reject(m)) => assert!(m.contains("does not implement interface asset:Asset"), "{m}"),
        other => panic!("expected a refusal naming the interface, got {other:?}"),
    }
}
