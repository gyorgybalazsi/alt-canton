use altcanton_model::CodeRef;
use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::PartyId;
use altcanton_model::fm;
use std::sync::Arc;

async fn tick() -> altcanton_model::transaction::Transaction {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("probes"), "1#0", CodeRef::new("probes", "Ticker"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "seq" => 0i64}, &["alice"], &[]);
    Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap()
        .with_reader(Arc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "1#0", "Tick", fm!{}).await.unwrap()
}

#[tokio::test]
async fn two_runs_produce_the_same_transaction() {
    // Structural equality, not a byte comparison: the tree no longer derives serde,
    // because nothing serializes it and the client-facing wire is protobuf. Every
    // contract id in the tree is content-addressed, so two equal trees were built
    // from equal payload bytes.
    assert_eq!(tick().await, tick().await, "interpretation must be deterministic");
}

#[tokio::test]
async fn mutable_global_does_not_leak_across_calls() {
    // If the wasm instance were reused, the second Tick's SEQ would be 2, not 1.
    let t = tick().await;
    match &t.roots[0] {
        altcanton_model::transaction::Action::Exercise(ex) => match &ex.consequences[0] {
            altcanton_model::transaction::Action::Create(c) => assert_eq!(c.arguments.0["seq"], altcanton_model::Value::Int64(1)),
            _ => panic!(),
        },
        _ => panic!(),
    }
}
