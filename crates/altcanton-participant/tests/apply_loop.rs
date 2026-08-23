//! The subscribe loop's failure behaviour, against a real sequencer and a real
//! Neo4j store. Needs Docker, so run with `-- --test-threads=1`.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_participant::client;
use altcanton_participant::run;
use altcanton_proto::{codec, SequencerServer, SubmitRequest};
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use testcontainers_modules::neo4j::{Neo4j, Neo4jImage};
use testcontainers_modules::testcontainers::{runners::AsyncRunner, ContainerAsync};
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

async fn start_store() -> (ContainerAsync<Neo4jImage>, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect(&uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

fn a_create() -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: fm!{"amount" => 1i64},
        })],
    }
}

/// A store failure leaves the sequence unapplied and the watermark unmoved.
/// Delivery is live-only, so nothing redelivers it. Carrying on would advance
/// the watermark past it on the next success and lose the transaction without a
/// trace, so the loop must stop and report instead.
///
/// The failure here is the database going away, which is a genuine store fault.
/// A malformed payload is not: that is the sender's mistake and the pipeline
/// rejects it, because otherwise any peer could halt every participant.
#[tokio::test]
async fn a_store_failure_stops_the_loop() {
    let addr = start_sequencer().await;
    let (container, store) = start_store().await;

    // Subscribe before submitting. The sequencer registers before it answers,
    // so this is exact — sleeping and hoping is not, and delivery is live-only.
    let mut subscriber = client::connect(addr.clone()).await.unwrap();
    let stream = run::subscribe(&mut subscriber, "p1").await.unwrap();
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let loop_handle = tokio::spawn(run::apply_stream(
        stream,
        store,
        "p1".to_string(),
        vec![PartyId("alice".into())],
        outcomes,
    ));

    // Take the database away, then feed the node a transaction to apply.
    container.stop().await.unwrap();

    let mut submitter = client::connect(addr).await.unwrap();
    submitter.submit(SubmitRequest {
        sender: "s".into(),
        payload: codec::encode_bytes(&a_create()),
    }).await.unwrap();

    let outcome = tokio::time::timeout(std::time::Duration::from_secs(60), loop_handle)
        .await
        .expect("the loop should return once the store fails, not wait for another message")
        .unwrap();
    let err = outcome.expect_err("a store failure must surface");
    assert!(err.to_string().contains("store error"), "unexpected error: {err}");
}

/// A submitting request learns its own verdict from this channel and nothing else,
/// so an outcome that is applied but never published leaves that request waiting
/// forever. Assert the publish, not just the apply.
#[tokio::test(flavor = "multi_thread")]
async fn every_applied_sequence_is_published_to_subscribers() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;

    let (outcomes, mut rx) = tokio::sync::broadcast::channel(16);
    let mut c = client::connect(addr).await.unwrap();
    let stream = run::subscribe(&mut c, "p1").await.unwrap();
    let _loop_handle = tokio::spawn(run::apply_stream(
        stream,
        store,
        "p1".to_string(),
        vec![PartyId("alice".into())],
        outcomes,
    ));

    let seq = client::submit(&mut c, "p1".into(), codec::encode_bytes(&a_create()))
        .await
        .unwrap();

    let (got_seq, outcome) =
        tokio::time::timeout(std::time::Duration::from_secs(60), rx.recv())
            .await
            .expect("the loop should publish this sequence, not leave a request waiting")
            .unwrap();
    assert_eq!(got_seq, seq);
    assert_eq!(outcome, altcanton_view::ApplyOutcome::Applied);
}
