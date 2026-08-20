use altcanton_model::CodeRef;
use altcanton_execution::interp::{ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::PartyId;
use serde_json::json;
use std::rc::Rc;

#[test]
fn nested_exercise_builds_subtree_and_threads_result() {
    let mut r = InMemoryContracts::new();
    r.insert("5#0", CodeRef::new("counter", "Counter"), json!({"owner":"alice","count":0}), &["alice"], &[]); // outer
    r.insert("6#0", CodeRef::new("counter", "Counter"), json!({"owner":"alice","count":40}), &["alice"], &[]); // other
    let tx = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "5#0", "IncrementOther", json!({"other":"6#0"})).unwrap();
    match &tx.roots[0] {
        Action::Exercise(outer) => {
            assert_eq!(outer.consequences.len(), 1);
            match &outer.consequences[0] {
                Action::Exercise(inner) => {
                    assert_eq!(inner.target, altcanton_model::ContractId("6#0".into()));
                    match &inner.consequences[0] { Action::Create(c) => assert_eq!(c.arguments["count"], 41), _ => panic!() }
                }
                _ => panic!("expected nested exercise"),
            }
        }
        _ => panic!("expected outer exercise"),
    }
}

#[test]
fn unbounded_recursion_traps_at_depth_limit() {
    let mut r = InMemoryContracts::new();
    r.insert("9#0", CodeRef::new("counter", "Counter"), json!({"owner":"alice","count":0}), &["alice"], &[]);
    let err = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "9#0", "Recur", json!(null)).unwrap_err();
    assert!(matches!(err, ExErr::Trap(_)));
}
