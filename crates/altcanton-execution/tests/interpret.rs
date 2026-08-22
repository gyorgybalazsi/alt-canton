use altcanton_model::CodeRef;
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::PartyId;
use altcanton_model::fm;
use std::rc::Rc;

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
}

#[test]
fn create_command_yields_root_create() {
    let tx = interp().run_create_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, &CodeRef::new("counter", "Counter"), fm!{"owner" => "alice", "count" => 0i64}).unwrap();
    assert_eq!(tx.roots.len(), 1);
    match &tx.roots[0] {
        Action::Create(c) => { assert_eq!(c.signatories.to_vec(), vec![PartyId("alice".into())]); assert_eq!(c.arguments, fm!{"owner" => "alice", "count" => 0i64}); }
        _ => panic!("expected create"),
    }
}

#[test]
fn increment_yields_consuming_exercise_with_create_consequence() {
    let mut reader = InMemoryContracts::new();
    reader.insert("7#0", CodeRef::new("counter", "Counter"), fm!{"owner" => "alice", "count" => 4i64}, &["alice"], &[]);
    let tx = interp().with_reader(Rc::new(reader))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "7#0", "Increment", fm!{}).unwrap();
    assert_eq!(tx.roots.len(), 1);
    match &tx.roots[0] {
        Action::Exercise(ex) => {
            assert!(ex.consuming);
            assert_eq!(ex.actors.to_vec(), vec![PartyId("alice".into())]);
            assert_eq!(ex.target, altcanton_model::ContractId("7#0".into()));
            assert_eq!(ex.consequences.len(), 1);
            match &ex.consequences[0] {
                Action::Create(c) => assert_eq!(c.arguments, fm!{"owner" => "alice", "count" => 5i64}),
                _ => panic!("expected create consequence"),
            }
        }
        _ => panic!("expected exercise root"),
    }
}
