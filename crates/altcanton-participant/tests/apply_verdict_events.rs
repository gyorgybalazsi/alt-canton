//! §11's discarded-view warning, captured.
//!
//! **This file holds one test and no more.** A test that captures events sets
//! the global default subscriber, which is why `sequencer_events.rs`,
//! `apply_events.rs` and `submission_events.rs` each hold one — CLAUDE.md
//! records the rule.
//!
//! **§11's second warning has a test now, and it is not here.** A tolerated
//! input needs one transaction in which one top creates a contract another top
//! consumes. Two root commands give it, because `resolve` reads the
//! in-transaction table before the store, and `two_phase.rs`'s `token` fixture
//! is built on that. Three tests there assert `Settled.tolerated` directly,
//! which is the value this warning renders. Issue #112 remains open for the
//! shape it actually describes: a choice consuming what its own body created.
//!
//! Needs Docker.

use altcanton_model::Topology;
use altcanton_participant::{client, run};
use altcanton_proto::SequencerServer;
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
/// `mediator::run`.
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
        domain: altcanton_model::DomainId::default_domain(),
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

/// A participant with both halves running. A test binary cannot share a helper
/// with another, so `apply_loop.rs`, `submission_events.rs`, `apply_events.rs`
/// and this file each build their own.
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

/// §11: "It writes one warning per discarded view, naming that view's failed
/// gate."
///
/// **Two discarded views produce two warnings, and a count could not have said
/// that.** `Pending.discarded` is a `Vec<ViewRejection>` for exactly this
/// reason: each entry carries the gate its view failed, and the warning writes
/// it as the `gate` field.
///
/// The fixture archives one contract and then submits two exercises against it
/// in one request. Both roots consume a contract this participant knows is
/// archived, so §9's consistency check discards both views — two, from one
/// verdict, which is what makes "per view" distinguishable from "per
/// transaction".
#[tokio::test(flavor = "multi_thread")]
async fn a_discarded_view_warns_once_and_names_its_gate() {
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    // Scoped to this project's targets rather than a bare max level, as
    // `apply_events.rs` is and for the same two reasons: these assertions match
    // on `fields.message` alone, and an unscoped capture would also buffer
    // bollard, hyper, h2, tonic, neo4rs and a wasmtime compile.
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

    let created = client.submit_commands(submit(vec![create_counter("alice", 0)], 1))
        .await.unwrap().into_inner();
    assert_eq!(created.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "the create must apply: {}", created.reason);
    let archived = active_contract_id(&reader, "counter", "Counter").await;

    // `Increment` is consuming, so this archives it.
    let incremented = client.submit_commands(submit(vec![exercise_increment(&archived)], 2))
        .await.unwrap().into_inner();
    assert_eq!(incremented.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "the first increment must apply: {}", incremented.reason);

    // Two roots, each consuming the contract just archived. The interpreter does
    // not check activeness, so both interpret cleanly and both are discarded.
    let replayed = client
        .submit_commands(submit(
            vec![exercise_increment(&archived), exercise_increment(&archived)], 3))
        .await.unwrap().into_inner();
    assert_eq!(replayed.outcome, altcanton_proto::participant::Outcome::Rejected as i32,
        "both roots target an archived contract");

    let seen = events(&buffer);
    let discarded = with_message(&seen, "discarded a view");
    assert_eq!(discarded.len(), 2,
        "one warning per discarded view, not one per transaction: {discarded:?}");
    for e in &discarded {
        assert_eq!(e["level"], "WARN");
        assert_eq!(e["fields"]["node"], "p1",
            "node is a field here as well as the span's, so the event stands alone");
        assert_eq!(e["fields"]["seq"], replayed.verdict_sequence,
            "the event names the verdict's sequence, which is what the response reports");
        assert!(e["fields"]["gate"].as_str().is_some_and(|g| !g.is_empty()),
            "a discarded view that does not name its gate cannot be acted on: {e:?}");
        assert!(e["fields"]["reason"].as_str().is_some_and(|r| !r.is_empty()),
            "the gate says which check, the reason says what it found: {e:?}");
        assert!(e["fields"]["root_hash"].as_str().is_some_and(|h| h.len() == 64),
            "the root hash is the identity every participant shares: {e:?}");
    }
}
