use altcanton_model::CodeRef;
use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::PartyId;
use altcanton_validation::validate;
use altcanton_model::fm;
use std::sync::Arc;

#[tokio::test]
async fn counter_increment_validates() {
    let mut reader = InMemoryContracts::new();
    reader.insert(fixture_package("counter"), "7#0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 4i64}, &["alice"], &[]);
    let store = reader; // one fake serves both reads and validation
    // interpret against a clone of the same facts
    let mut r2 = InMemoryContracts::new();
    r2.insert(fixture_package("counter"), "7#0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 4i64}, &["alice"], &[]);
    let tx = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Arc::new(r2))
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "7#0", "Increment", fm!{}).await.unwrap();
    validate(&tx, &store).expect("the store never fails")
        .expect("interpreter output must be a valid Layer 1 transaction");
}
