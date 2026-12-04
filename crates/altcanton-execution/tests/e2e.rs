use altcanton_execution::interp::Interpreter;
use altcanton_execution::store_reader::StoreReader;
use altcanton_ledger::validate_and_commit;
use altcanton_model::{CodeRef, ContractId, PartyId};
use altcanton_model::fm;
use std::sync::Arc;
use altcanton_store::testing::TestServer;

#[tokio::test(flavor = "multi_thread")]
async fn create_then_increment_commits_against_the_store() {
    let _server = TestServer::start().await;
    let store = Arc::new(_server.store("ledger").await);
    store.bootstrap().await.unwrap();

    let interp = || Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();

    // 1. create a Counter and commit it
    let create_tx = interp().run_create_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, &CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}).await.unwrap();
    let committed = validate_and_commit(&store, &create_tx).await.unwrap();
    let cid: ContractId = committed.contract_ids[0].clone();

    // 2. increment the committed Counter, reading it back from the store, and commit
    let reader = Arc::new(StoreReader::new(store.clone()));
    let inc_tx = interp().with_reader(reader)
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, &cid.0, "Increment", fm!{}).await.unwrap();
    let committed2 = validate_and_commit(&store, &inc_tx).await.unwrap();
    assert_eq!(committed2.contract_ids.len(), 1); // the successor Counter{count:1}
}
