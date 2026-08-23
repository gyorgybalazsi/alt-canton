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

const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";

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

/// A participant with both halves running: the apply loop, and the submission
/// service in front of it. Mirrors what `main.rs` wires together.
async fn start_participant(
    seq_addr: &str,
    store: ParticipantStore,
    components: Vec<(String, std::path::PathBuf)>,
) -> altcanton_proto::participant::submission_client::SubmissionClient<tonic::transport::Channel> {
    use altcanton_proto::participant::submission_server::SubmissionServer;
    // Task 3's `Clone` is what makes this possible: one pool, two handles.
    let inner = store.inner.clone();
    let (outcomes, _) = tokio::sync::broadcast::channel(altcanton_participant::run::QUEUE);
    let mut c = client::connect(seq_addr.to_string()).await.unwrap();
    let stream = run::subscribe(&mut c, "p1").await.unwrap();
    tokio::spawn(run::apply_stream(
        stream, store, "p1".to_string(), vec![PartyId("alice".into())], outcomes.clone(),
    ));
    let svc = altcanton_participant::submission::SubmissionService::new(
        "p1".to_string(), vec!["alice".to_string()], inner, components, c, outcomes,
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        Server::builder()
            .add_service(SubmissionServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    altcanton_proto::participant::submission_client::SubmissionClient::connect(format!("http://{addr}"))
        .await
        .unwrap()
}

/// The one active contract of a template, read from the participant's own graph.
async fn active_contract_id(store: &ParticipantStore, module: &str, name: &str) -> String {
    let mut rows = store
        .inner
        .graph
        .execute(
            neo4rs::query(
                "MATCH (c:Created {template_module:$m, template_name:$n}) \
                 WHERE NOT (c)<-[:CONSUMES]-() RETURN c.contract_id AS id",
            )
            .param("m", module)
            .param("n", name),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().expect("exactly one active contract");
    row.get::<String>("id").unwrap()
}

fn create_counter(owner: &str, count: i64) -> altcanton_proto::participant::Command {
    use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand};
    use altcanton_proto::transaction as tx;
    Command {
        kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
            arguments: Some(Arguments {
                fields: vec![
                    tx::FieldEntry {
                        key: "owner".into(),
                        value: Some(tx::Value { v: Some(tx::value::V::Str(owner.into())) }),
                    },
                    tx::FieldEntry {
                        key: "count".into(),
                        value: Some(tx::Value { v: Some(tx::value::V::Int(count)) }),
                    },
                ],
            }),
        })),
    }
}

fn exercise_increment(target: &str) -> altcanton_proto::participant::Command {
    use altcanton_proto::participant::{command::Kind, Arguments, Command, ExerciseCommand};
    Command {
        kind: Some(Kind::Exercise(ExerciseCommand {
            target: target.into(),
            choice: "Increment".into(),
            argument: Some(Arguments { fields: vec![] }),
            code_ref: None,
        })),
    }
}

/// This is success criterion 2: it passes only if the service read the
/// participant's own store, because nothing else knows that contract exists.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_command_targets_what_the_first_created() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    // A clone shares the connection pool with the store `start_participant` takes,
    // so reads against it see what the apply loop just wrote.
    let reader = ParticipantStore { inner: store.inner.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut client = start_participant(&addr, store, components).await;

    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest {
            act_as: vec!["alice".into()],
            seed: vec![1u8; 32],
            commands: vec![create_counter("alice", 0)],
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32);

    let id = active_contract_id(&reader, "counter", "Counter").await;

    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest {
            act_as: vec!["alice".into()],
            seed: vec![2u8; 32],
            commands: vec![exercise_increment(&id)],
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32);
}

/// `Increment` is consuming, so the second command targets an archived contract.
/// The interpreter does not check activeness, so it interprets cleanly and Layer 1
/// rejects it at apply time — the behaviour §7's last paragraph describes and the
/// demo depends on.
#[tokio::test(flavor = "multi_thread")]
async fn archiving_twice_is_rejected_with_layer_ones_reason() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut client = start_participant(&addr, store, components).await;

    client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest {
            act_as: vec!["alice".into()],
            seed: vec![3u8; 32],
            commands: vec![create_counter("alice", 0)],
        })
        .await
        .unwrap();

    let id = active_contract_id(&reader, "counter", "Counter").await;

    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest {
            act_as: vec!["alice".into()],
            seed: vec![4u8; 32],
            commands: vec![exercise_increment(&id)],
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32);

    // The contract `id` names is now archived. The interpreter does not check
    // activeness, so this reaches the sequencer and Layer 1 rejects it on apply.
    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest {
            act_as: vec!["alice".into()],
            seed: vec![5u8; 32],
            commands: vec![exercise_increment(&id)],
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Rejected as i32);
    assert!(!resp.reason.is_empty(), "a rejection must carry a reason");
}
