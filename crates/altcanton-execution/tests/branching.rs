use altcanton_model::CodeRef;
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::PartyId;
use serde_json::json;
use std::rc::Rc;

fn run(other_id: &str, other_amount: i64) -> altcanton_model::transaction::Transaction {
    let mut r = InMemoryContracts::new();
    r.insert("1#0", CodeRef::new("iou", "Iou"), json!({"owner":"alice","amount":10}), &["alice"], &[]);
    r.insert(other_id, CodeRef::new("iou", "Iou"), json!({"owner":"bob","amount":other_amount}), &["bob"], &[]);
    Interpreter::new(vec![("iou".into(), "tests/fixtures/iou.wasm".into())]).unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "1#0", "FetchAndFlag", json!({"other": other_id})).unwrap()
}

fn created_amount(tx: &altcanton_model::transaction::Transaction) -> i64 {
    match &tx.roots[0] {
        Action::Exercise(ex) => {
            assert!(matches!(ex.consequences[0], Action::Fetch(_)), "fetch recorded first");
            match &ex.consequences[1] { Action::Create(c) => c.arguments["amount"].as_i64().unwrap(), _ => panic!() }
        }
        _ => panic!("expected exercise"),
    }
}

#[test]
fn branches_on_fetched_amount() {
    assert_eq!(created_amount(&run("2#0", 50)), 999); // other bigger
    assert_eq!(created_amount(&run("3#0", 5)), 0);     // other smaller
}
