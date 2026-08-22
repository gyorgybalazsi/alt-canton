use altcanton_execution::neo4j::Neo4jReader;
use altcanton_execution::reader::ContractReader;
use altcanton_model::transaction::{Action, Create, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
use altcanton_store::Neo4jStore;
use altcanton_model::fm;
use std::rc::Rc;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

// Mirrors e2e.rs's store+reader wiring, and altcanton-store's
// resolve_contract_reconstructs_original_json (integration.rs) at the interpreter's
// read boundary: Neo4jReader::resolve is a thin bridge over Neo4jStore::resolve_contract
// (Task 8's native-property reconstruction), reached via the sync block_in_place path
// instead of a direct async call.
#[tokio::test(flavor = "multi_thread")]
async fn neo4j_reader_resolve_round_trips_native_property_payload() {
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

    let args = fm!{"amount" => 42i64, "owner" => "alice", "meta_ref" => "r9", "tags" => vec!["x", "y"]};
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-reader-rt".into()), code_ref: CodeRef::new("m", "Iou"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![PartyId("bob".into())],
            arguments: args.clone() })] };
    store.commit(&tx).await.unwrap();

    let reader = Neo4jReader::new(store.clone(), tokio::runtime::Handle::current());
    let resolved = reader.resolve(&ContractId("cid-reader-rt".into())).unwrap();

    assert_eq!(resolved.arguments, args); // byte-identical round-trip through the sync bridge
    assert_eq!(resolved.code_ref, CodeRef::new("m", "Iou"));
    assert_eq!(resolved.signatories, vec![PartyId("alice".into())]);
    assert!(resolved.active);
}
