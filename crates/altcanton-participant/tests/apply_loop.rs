//! The subscribe loop's failure behaviour, against a real sequencer and a real
//! Neo4j store. Needs Docker, so run with `-- --test-threads=1`.

use altcanton_model::transaction::{Action, Create, Transaction};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_participant::client;
use altcanton_participant::run::subscribe_and_apply;
use altcanton_proto::{codec, SequencerServer, SubmitRequest};
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

async fn start_sequencer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle);
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    format!("http://{addr}")
}

async fn start_store() -> (impl Sized, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect(&uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

/// A payload field named like a structural property makes the write fail, which
/// is a store error rather than a rejection.
fn create_with_reserved_payload_key() -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())],
            observers: vec![],
            arguments: serde_json::json!({"offset": 1}),
        })],
    }
}

/// A store failure leaves the sequence unapplied and the watermark unmoved.
/// Delivery is live-only, so nothing redelivers it. Carrying on would advance
/// the watermark past it on the next success and lose the transaction without a
/// trace, so the loop must stop and report instead.
#[tokio::test]
async fn a_store_failure_stops_the_loop_instead_of_skipping_the_transaction() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;

    let subscriber = client::connect(addr.clone()).await.unwrap();
    let loop_handle = tokio::spawn(subscribe_and_apply(
        subscriber,
        store,
        "p1".to_string(),
        vec![PartyId("alice".into())],
    ));

    // Give the subscription time to register before submitting: delivery is live-only.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let mut submitter = client::connect(addr).await.unwrap();
    submitter.submit(SubmitRequest {
        sender: "s".into(),
        payload: codec::encode_bytes(&create_with_reserved_payload_key()).unwrap(),
    }).await.unwrap();

    let outcome = tokio::time::timeout(std::time::Duration::from_secs(20), loop_handle)
        .await
        .expect("the loop should return promptly, not wait for another message")
        .unwrap();
    let err = outcome.expect_err("a store failure must surface");
    assert!(err.to_string().contains("seq 0"), "error should name the sequence: {err}");
}
