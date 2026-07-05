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

use altcanton_model::{CodeRef, LocalId, PartyId};
use altcanton_model::transaction::{Action, Create, Transaction};
use serde_json::json;

#[tokio::test]
async fn commit_create_then_read_active() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![], arguments: json!({"x":1}) })
    ] };
    let committed = store.commit(&tx).await.unwrap();
    assert_eq!(committed.contract_ids.len(), 1);
    let (_local, cid) = &committed.contract_ids[0];
    let info = store.contract_info_async(cid).await.unwrap();
    assert_eq!(info.status, ContractStatus::Active);
    assert_eq!(info.signatories, vec![PartyId("alice".into())]);
}

#[tokio::test]
async fn double_archive_is_rejected_by_uniqueness_constraint() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    // Create c, then commit two separate archiving transactions on it.
    let create = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![], arguments: json!({}) })
    ] };
    let committed = store.commit(&create).await.unwrap();
    let cid = committed.contract_ids[0].1.clone();

    let archive = |cid: altcanton_model::ContractId| Transaction {
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(altcanton_model::transaction::Exercise {
            target: altcanton_model::transaction::ContractRef::Existing(cid),
            choice: "Archive".into(), actors: vec![PartyId("alice".into())],
            choice_observers: vec![], argument: json!({}), consuming: true, consequences: vec![] })],
    };
    store.commit(&archive(cid.clone())).await.unwrap();
    // Second archive of the same contract must fail on the CONSUMES uniqueness constraint.
    assert!(store.commit(&archive(cid)).await.is_err());

    // Sanity check that the store is still usable after a rejected archival — NOT a
    // regression guard for the rollback fix itself: this test runs sequentially on a
    // single pooled connection, so deadpool's checkout-time `RESET` would absorb an
    // un-rolled-back transaction here too, masking a missing `txn.rollback()`. Rollback
    // correctness is established by code review of the explicit commit-or-rollback
    // branch in `Neo4jStore::commit()`, not by this assertion.
    let another = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![], arguments: json!({}) })
    ] };
    assert!(store.commit(&another).await.is_ok());
}
