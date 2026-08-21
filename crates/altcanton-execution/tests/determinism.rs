use altcanton_model::CodeRef;
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::PartyId;
use serde_json::json;
use std::rc::Rc;

fn tick() -> altcanton_model::transaction::Transaction {
    let mut r = InMemoryContracts::new();
    r.insert("1#0", CodeRef::new("probes", "Ticker"), json!({"owner":"alice","seq":0}), &["alice"], &[]);
    Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "1#0", "Tick", json!(null)).unwrap()
}

#[test]
fn two_runs_are_byte_identical() {
    let a = serde_json::to_vec(&tick()).unwrap();
    let b = serde_json::to_vec(&tick()).unwrap();
    assert_eq!(a, b, "interpretation must be deterministic");
}

#[test]
fn mutable_global_does_not_leak_across_calls() {
    // If the wasm instance were reused, the second Tick's SEQ would be 2, not 1.
    let t = tick();
    match &t.roots[0] {
        altcanton_model::transaction::Action::Exercise(ex) => match &ex.consequences[0] {
            altcanton_model::transaction::Action::Create(c) => assert_eq!(c.arguments["seq"], 1),
            _ => panic!(),
        },
        _ => panic!(),
    }
}
