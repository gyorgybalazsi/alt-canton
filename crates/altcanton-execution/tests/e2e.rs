use altcanton_execution::interp::Interpreter;
use altcanton_execution::neo4j::Neo4jReader;
use altcanton_ledger::validate_and_commit;
use altcanton_model::{CodeRef, ContractId, PartyId};
use altcanton_store::Neo4jStore;
use altcanton_model::fm;
use std::rc::Rc;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

#[tokio::test(flavor = "multi_thread")]
async fn create_then_increment_commits_against_neo4j() {
    let container = Neo4j::default()
        .with_password("password")
        .start()
        .await
        .unwrap();
    let uri = format!(
        "neo4j://127.0.0.1:{}",
        container.get_host_port_ipv4(7687).await.unwrap()
    );
    let store = Rc::new(Neo4jStore::connect(&uri, "neo4j", "password").await.unwrap());
    store.bootstrap().await.unwrap();

    let interp = || Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();

    // 1. create a Counter and commit it
    let create_tx = interp().run_create_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, &CodeRef::new("counter", "Counter"), fm!{"owner" => "alice", "count" => 0i64}).unwrap();
    let committed = validate_and_commit(&store, &create_tx).await.unwrap();
    let cid: ContractId = committed.contract_ids[0].clone();

    // 2. increment the committed Counter, reading it back from Neo4j, and commit
    let reader = Rc::new(Neo4jReader::new(store.clone(), tokio::runtime::Handle::current()));
    let inc_tx = interp().with_reader(reader)
        .run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, &cid.0, "Increment", fm!{}).unwrap();
    let committed2 = validate_and_commit(&store, &inc_tx).await.unwrap();
    assert_eq!(committed2.contract_ids.len(), 1); // the successor Counter{count:1}
}
