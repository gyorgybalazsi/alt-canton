use altcanton_model::CodeRef;
use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::PartyId;
use altcanton_model::fm;
use std::sync::Arc;

#[tokio::test]
async fn nested_exercise_builds_subtree_and_threads_result() {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("counter"), "5#0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]); // outer
    r.insert(fixture_package("counter"), "6#0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 40i64}, &["alice"], &[]); // other
    let tx = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "5#0", "IncrementOther", fm!{"other" => altcanton_model::Value::ContractId("6#0".into())}).await.unwrap();
    match &tx.roots[0] {
        Action::Exercise(outer) => {
            assert_eq!(outer.consequences.len(), 1);
            match &outer.consequences[0] {
                Action::Exercise(inner) => {
                    assert_eq!(inner.target, altcanton_model::ContractId("6#0".into()));
                    match &inner.consequences[0] { Action::Create(c) => assert_eq!(c.arguments.0["count"], altcanton_model::Value::Int64(41)), _ => panic!() }
                }
                _ => panic!("expected nested exercise"),
            }
        }
        _ => panic!("expected outer exercise"),
    }
}

#[tokio::test]
async fn unbounded_recursion_traps_at_depth_limit() {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("counter"), "9#0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    let err = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "9#0", "Recur", fm!{}).await.unwrap_err();
    assert!(matches!(err, ExErr::Trap(_)));
}
