//! What the apply loop says about each sequence it handles.
//!
//! This is the correlation machinery sub-project 3d needs. A verdict is
//! aggregated from several participants, so reconstructing a wrong one means
//! knowing which node said what about which sequence. The `participant` span
//! carries the node and every event carries the sequence.
//!
//! Needs Docker. One test in this file on purpose: `set_global_default` takes
//! effect once per process, and a second test here would share this buffer.

use altcanton_model::Topology;
use altcanton_participant::{client, run};
use altcanton_proto::{Envelope, SequencerServer};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{mediator, SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use std::io::Write;
use std::sync::{Arc, Mutex};
use testcontainers_modules::neo4j::{Neo4j, Neo4jImage};
use testcontainers_modules::testcontainers::{runners::AsyncRunner, ContainerAsync};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";

/// A writer the test can read back. `tracing_subscriber` accepts any
/// `Fn() -> impl Write` as its writer factory, so a clone per event is enough.
#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn events(buffer: &Buffer) -> Vec<serde_json::Value> {
    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    captured
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON object"))
        .collect()
}

fn with_message<'a>(events: &'a [serde_json::Value], message: &str) -> Vec<&'a serde_json::Value> {
    events.iter().filter(|e| e["fields"]["message"] == message).collect()
}

/// A sequencer with a mediator behind it. Under B2 a submission's outcome
/// arrives only when a verdict does, and no verdict exists without
/// `mediator::run`, so a harness without one makes a submitting test hang
/// rather than fail.
async fn start_sequencer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let parties = altcanton_validation::testing::keyed(Topology::parse("alice=p1").unwrap());
    // Subscribe, then spawn. Delivery is live-only, so a mediator that
    // subscribed inside its own spawned future could miss a tree submitted
    // meanwhile.
    let cfg = MediatorConfig {
        mediator: "mediator".to_string(),
        parties: parties.clone().into(),
        deadline_offset: 20,
        deadline_backstop_ms: 30_000,
        topology_key: None,
        domain: dom(),
        signer: altcanton_validation::testing::topology_key(),
    };
    let inbox = handle.subscribe("mediator".to_string()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));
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
    let store = ParticipantStore::connect("p1", &uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

/// A participant with both halves running: the apply loop, and the submission
/// service in front of it. Mirrors what `main.rs` wires together, and what
/// `submission_events.rs` and `apply_loop.rs` each build for themselves — a test
/// binary cannot share a helper with another.
async fn start_participant(
    seq_addr: &str,
    store: ParticipantStore,
    components: Vec<(String, std::path::PathBuf)>,
) -> altcanton_proto::participant::submission_client::SubmissionClient<tonic::transport::Channel> {
    use altcanton_proto::participant::submission_server::SubmissionServer;
    let inner = store.inner.clone();
    let (outcomes, _) = tokio::sync::broadcast::channel(altcanton_participant::run::QUEUE);
    let submission_outcomes = outcomes.subscribe();
    let mut c = client::connect(seq_addr.to_string()).await.unwrap();
    let stream = run::subscribe(&mut c, "p1").await.unwrap();
    let topologies = altcanton_participant::topology::Topologies::from_genesis([(dom(), altcanton_validation::testing::keyed(altcanton_model::Topology::parse("alice=p1").unwrap()))]);
    tokio::spawn(run::apply_stream(
        vec![(dom(), stream)],
        store,
        "p1".to_string(),
        run::default_route("mediator".to_string(), c.clone(), altcanton_validation::testing::topology_public(), altcanton_validation::testing::signer("p1")),
        components.clone(),
        outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone()));
    let svc = altcanton_participant::submission::SubmissionService::new(
        "p1".to_string(),
        altcanton_participant::submission::one_route(dom(),
            "mediator".to_string(), c, altcanton_validation::testing::signer("p1")),
        inner,
        components,
        submission_outcomes,
        topologies.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        Server::builder()
            .add_service(SubmissionServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    altcanton_proto::participant::submission_client::SubmissionClient::connect(format!(
        "http://{addr}"
    ))
    .await
    .unwrap()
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

fn submit(commands: Vec<altcanton_proto::participant::Command>, seed: u8)
    -> altcanton_proto::participant::SubmitCommandsRequest
{
    altcanton_proto::participant::SubmitCommandsRequest {
        domain: None,
        act_as: vec!["alice".into()],
        seed: vec![seed; 32],
        commands,
    }
}

/// **This test was a broadcast-`Transaction` one, and the confirmation flip
/// rewrote it.** The three arms are the same three: a sequence that applied, a
/// payload that would not decode, and a sequence that was rejected. Each must
/// name the node, the sequence and — for the rejection — the reason.
///
/// **The sequences are read off the responses rather than written down.** §7.3
/// has the response carry `verdict_sequence` beside the request's own sequence,
/// and the apply loop's events carry the verdict's. Asserting one against the
/// other pins §7.3 as well as the event, and it survives the mediator changing
/// how many sequences a request costs.
#[tokio::test(flavor = "multi_thread")]
async fn the_apply_loop_names_the_node_the_sequence_and_the_reason() {
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    // Scoped to this project's targets rather than a bare max level. These
    // assertions match on `fields.message` alone, so an unscoped capture would be
    // correct only for as long as no dependency emits an event by the same name.
    // It also keeps the buffer small: bollard, hyper, h2, tonic, neo4rs and a
    // wasmtime compile all run under this subscriber.
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "altcanton_sync=debug,altcanton_participant=debug,altcanton_view=debug",
        ))
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut client = start_participant(&addr, store, components).await;

    // One create, which applies.
    let created = client.submit_commands(submit(vec![create_counter("alice", 0)], 1))
        .await.unwrap().into_inner();
    assert_eq!(created.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "the create must apply: {}", created.reason);

    // A payload nobody can decode, straight to the sequencer and addressed to
    // this node. It is a sender's fault rather than this node's, and the loop
    // must carry on.
    //
    // It goes here rather than last on purpose. A watermark that does not
    // account for this sequence leaves the next one looking like a missed
    // delivery, and the node stops for good. Submitted last, this test could not
    // see that.
    let raw = client::connect(addr.clone()).await.unwrap();
    altcanton_chain::Orderer::submit(&raw, "p2".into(),
        vec![Envelope::to(vec!["p1".into()], vec![0xff, 0xff, 0xff])]).await.unwrap();

    // `Increment` is consuming, so the second exercise targets an archived
    // contract. The interpreter does not check activeness, so it interprets
    // cleanly and §9's consistency check rejects it. It arrives after the
    // undecodable payload, so it only reaches that check if the loop survived it.
    let id = active_contract_id(&reader, "counter", "Counter").await;
    let incremented = client.submit_commands(submit(vec![exercise_increment(&id)], 2))
        .await.unwrap().into_inner();
    assert_eq!(incremented.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "the first increment must apply: {}", incremented.reason);
    let replayed = client.submit_commands(submit(vec![exercise_increment(&id)], 3))
        .await.unwrap().into_inner();
    assert_eq!(replayed.outcome, altcanton_proto::participant::Outcome::Rejected as i32,
        "the replay targets an archived contract");

    // Every response above returned only once its verdict was applied, so the
    // events are written by the time this reads them.
    let seen = events(&buffer);

    let applied = with_message(&seen, "applied");
    assert_eq!(applied.len(), 2, "the create and the first increment applied, and nothing else");
    let create_event = applied.iter()
        .find(|e| e["fields"]["seq"] == created.verdict_sequence)
        .unwrap_or_else(|| panic!(
            "no applied event at the create's verdict sequence {}: {:?}",
            created.verdict_sequence, applied));
    assert_eq!(create_event["span"]["name"], "participant");
    assert_eq!(create_event["fields"]["discarded"], 0,
        "nothing was discarded, and this is the number PartiallyApplied would carry");
    assert_eq!(
        create_event["fields"]["node"], "p1",
        "on the event, not only the span: a consumer that does not project span \
         fields onto events sees only fields"
    );
    assert_eq!(
        create_event["span"]["node"], "p1",
        "the demo runs two participants in one process, so an event must name its node"
    );

    let rejected = with_message(&seen, "rejected");
    assert_eq!(rejected.len(), 1, "one event for the one rejected request");
    assert_eq!(rejected[0]["fields"]["seq"], replayed.verdict_sequence,
        "the event names the verdict's sequence, which is what the response reports");
    assert_eq!(rejected[0]["level"], "WARN");
    assert_eq!(
        rejected[0]["fields"]["node"], "p1",
        "node is a field here as well as the span's, so the event stands alone"
    );
    assert!(
        rejected[0]["fields"]["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "a rejection with no reason cannot be acted on: {:?}",
        rejected[0]
    );
    assert!(
        rejected[0]["fields"]["root_hash"].as_str().is_some_and(|h| h.len() == 64),
        "the root hash is the identity every participant shares: {:?}",
        rejected[0]
    );

    let undecodable = with_message(&seen, "undecodable payload");
    assert_eq!(undecodable.len(), 1);
    assert_eq!(undecodable[0]["level"], "WARN");
    assert_eq!(undecodable[0]["fields"]["node"], "p1");
    assert!(
        undecodable[0]["fields"]["seq"].as_u64().is_some_and(|s| s > created.verdict_sequence),
        "it was submitted after the create settled: {:?}",
        undecodable[0]
    );
    assert!(
        undecodable[0]["fields"]["error"].as_str().is_some_and(|e| !e.is_empty()),
        "the decode failure is the whole content of this event: {:?}",
        undecodable[0]
    );
}
