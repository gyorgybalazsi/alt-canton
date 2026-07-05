use altcanton_store::Neo4jStore;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, Neo4jStore) {
    let container = Neo4j::default()
        .with_password("password")
        .start()
        .await
        .unwrap();
    let uri = format!(
        "neo4j://127.0.0.1:{}",
        container.get_host_port_ipv4(7687).await.unwrap()
    );
    let store = Neo4jStore::connect(&uri, "neo4j", "password")
        .await
        .unwrap();
    (container, store)
}

#[tokio::test]
async fn bootstrap_is_idempotent() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.bootstrap().await.unwrap(); // second run must not error
}

use altcanton_model::ContractId;
use altcanton_validation::{ContractStatus, LedgerStore};

#[tokio::test]
async fn reads_active_and_archived_and_unknown() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    // Seed one active and one archived contract directly via Cypher.
    store.graph.run(neo4rs::query(
        "CREATE (c:Created {contract_id:'a1', template_name:'m#T', offset:1}) \
         CREATE (p:Party {party_id:'alice'}) MERGE (c)-[:SIGNATORY]->(p)"
    )).await.unwrap();
    store.graph.run(neo4rs::query(
        "CREATE (c:Created {contract_id:'a2', template_name:'m#T', offset:1}) \
         CREATE (e:Exercised {choice_name:'Archive', offset:2}) \
         MERGE (e)-[:TARGET]->(c) MERGE (e)-[:CONSUMES {target:'a2'}]->(c)"
    )).await.unwrap();

    let snap = store.snapshot_for(&[
        ContractId("a1".into()), ContractId("a2".into()), ContractId("zzz".into()),
    ]).await.unwrap();

    assert_eq!(snap.contract_info(&ContractId("a1".into())).unwrap().status, ContractStatus::Active);
    assert_eq!(snap.contract_info(&ContractId("a2".into())).unwrap().status, ContractStatus::Archived);
    assert_eq!(snap.contract_info(&ContractId("zzz".into())).unwrap().status, ContractStatus::Unknown);
    assert_eq!(snap.contract_info(&ContractId("a1".into())).unwrap().signatories,
               vec![altcanton_model::PartyId("alice".into())]);
}
