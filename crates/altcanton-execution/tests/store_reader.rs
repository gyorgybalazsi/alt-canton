use altcanton_execution::store_reader::StoreReader;
use altcanton_execution::reader::ContractReader;
use altcanton_model::transaction::{Action, Create, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
use altcanton_model::fm;
use std::sync::Arc;
use altcanton_store::testing::TestServer;

// Mirrors e2e.rs's store+reader wiring, and altcanton-store's
// resolve_contract_reconstructs_original_json (integration.rs) at the interpreter's
// read boundary: StoreReader::resolve is a thin bridge over SurrealStore::resolve_contract
// (Task 8's native-property reconstruction), reached through the reader's async trait method.
#[tokio::test(flavor = "multi_thread")]
async fn store_reader_resolve_round_trips_native_payload() {
    let _server = TestServer::start().await;
    let store = Arc::new(_server.store("ledger").await);
    store.bootstrap().await.unwrap();

    let args = fm!{"amount" => 42i64, "owner" => altcanton_model::Value::Party("alice".into()), "meta_ref" => "r9", "tags" => vec!["x", "y"]};
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("cid-reader-rt".into()), code_ref: CodeRef::new("m", "Iou"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![PartyId("bob".into())],
            arguments: args.clone() })] };
    store.commit(&tx).await.unwrap();

    let reader = StoreReader::new(store.clone());
    let resolved = reader.resolve(&ContractId("cid-reader-rt".into())).await.unwrap();

    assert_eq!(resolved.arguments, args); // byte-identical round-trip through the reader
    assert_eq!(resolved.code_ref, CodeRef::new("m", "Iou"));
    assert_eq!(resolved.signatories, vec![PartyId("alice".into())]);
    assert!(resolved.active);
}
