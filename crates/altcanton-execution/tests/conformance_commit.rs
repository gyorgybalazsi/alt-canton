use altcanton_execution::conformance::{conformance_and_commit, ConformanceError};
use altcanton_execution::interp::Interpreter;
use altcanton_model::transaction::Action;
use altcanton_model::{CodeRef, PartyId, Seed};
use std::sync::Arc;
use altcanton_store::testing::TestServer;

#[tokio::test(flavor = "multi_thread")]
async fn conformance_and_commit_commits_a_faithful_tx() {
    let _server = TestServer::start().await;
    let store = Arc::new(_server.store("ledger").await);
    store.bootstrap().await.unwrap();

    let interp = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();

    let tx = interp
        .run_create_command(
            vec![PartyId("alice".into())],
            Seed::ZERO,
            &CodeRef::new("counter", "Counter"),
            altcanton_model::fm!{"owner" => "alice", "count" => 0i64},
        ).await
        .unwrap();

    let committed = conformance_and_commit(&interp, &store, &tx).await.unwrap();
    assert_eq!(committed.contract_ids.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn conformance_and_commit_rejects_tampered_before_commit() {
    let _server = TestServer::start().await;
    let store = Arc::new(_server.store("ledger").await);
    store.bootstrap().await.unwrap();

    let interp = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();

    let mut tx = interp
        .run_create_command(
            vec![PartyId("alice".into())],
            Seed::ZERO,
            &CodeRef::new("counter", "Counter"),
            altcanton_model::fm!{"owner" => "alice", "count" => 0i64},
        ).await
        .unwrap();
    if let Action::Create(c) = &mut tx.roots[0] {
        c.arguments = altcanton_model::fm!{"owner" => "alice", "count" => 42i64};
    }

    let err = conformance_and_commit(&interp, &store, &tx).await.unwrap_err();
    assert!(matches!(err, ConformanceError::Nonconformant { .. }));

    let cid = match &tx.roots[0] {
        Action::Create(c) => c.contract_id.clone(),
        _ => unreachable!(),
    };
    assert!(store.resolve_contract(&cid).await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn conformance_and_commit_surfaces_layer1_rejection() {
    let _server = TestServer::start().await;
    let store = Arc::new(_server.store("ledger").await);
    store.bootstrap().await.unwrap();

    let interp = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();

    // owner=alice => signatory alice, recomputed by the code on re-interpretation => conformant.
    // submitter=bob => Layer 1 authorization rejects (alice not a requester).
    let tx = interp
        .run_create_command(
            vec![PartyId("bob".into())],
            Seed::ZERO,
            &CodeRef::new("counter", "Counter"),
            altcanton_model::fm!{"owner" => "alice", "count" => 0i64},
        ).await
        .unwrap();

    let err = conformance_and_commit(&interp, &store, &tx).await.unwrap_err();
    assert!(
        matches!(err, ConformanceError::Rejected(_)),
        "conformant tx that Layer 1 rejects must surface as ConformanceError::Rejected, got {err:?}"
    );
}
