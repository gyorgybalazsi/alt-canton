//! What one submission says about itself.
//!
//! A request crosses the service, the sequencer and this participant's own apply
//! loop. Sub-project 3d adds the mediator to that path, so the span that ties the
//! three together is what makes a wrong verdict readable.
//!
//! Needs the `surreal` program and the WASM fixtures (`just build-contracts`). One test in this
//! file on purpose: `set_global_default` takes effect once per process.
//!
//! The harness helpers below are copied from `apply_loop.rs` rather than shared
//! through a `tests/common/mod.rs`. That extraction would rewrite three test
//! files this branch otherwise leaves alone, so it is filed as a follow-up.

use altcanton_model::Topology;
use altcanton_participant::{client, run};
use altcanton_proto::SequencerServer;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{mediator, SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use std::io::Write;
use std::sync::{Arc, Mutex};
use altcanton_store::testing::TestServer;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

/// Anchored to the manifest rather than the working directory. cargo sets the cwd
/// to the package root, so a bare relative path works under `cargo test` and breaks
/// when the binary is run straight from `target/debug/deps/`, as a debugger does.
/// `apply_loop.rs` still carries the bare form; issue #59 covers both, because the
/// shared harness it proposes is where this constant belongs.
const COUNTER_WASM: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../altcanton-execution/tests/fixtures/counter.wasm");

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
    let parties = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse("alice=p1").unwrap()));
    // Subscribe, then spawn. Delivery is live-only, so a mediator that
    // subscribed inside its own spawned future could miss a tree submitted
    // meanwhile.
    let cfg = MediatorConfig {
        mediator: "mediator".to_string(),
        parties: parties.clone().into(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: None,
        domain: altcanton_model::DomainId::default_domain(),
        signers: altcanton_validation::testing::topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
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

async fn start_store() -> (TestServer, ParticipantStore) {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("p1", &server.database("p1").await).await.unwrap();
    store.bootstrap().await.unwrap();
    (server, store)
}

/// A participant with both halves running: the apply loop, and the submission
/// service in front of it. Mirrors what `main.rs` wires together.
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
    let topologies = altcanton_participant::topology::Topologies::from_genesis([(dom(), altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(altcanton_model::Topology::parse("alice=p1").unwrap())))]);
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

/// A create aimed at a package this participant did not register.
fn create_in_package(module: &str, owner: &str) -> altcanton_proto::participant::Command {
    use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand};
    use altcanton_proto::transaction as tx;
    Command {
        kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: module.into(), name: "Counter".into() }),
            arguments: Some(Arguments {
                fields: vec![tx::FieldEntry {
                    key: "owner".into(),
                    value: Some(altcanton_proto::codec::value_to_proto(&altcanton_model::Value::Party(owner.into()))),
                }],
            }),
        })),
    }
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
                        value: Some(altcanton_proto::codec::value_to_proto(&altcanton_model::Value::Party(owner.into()))),
                    },
                    tx::FieldEntry {
                        key: "count".into(),
                        value: Some(altcanton_proto::codec::value_to_proto(&altcanton_model::Value::Int64(count))),
                    },
                ],
            }),
        })),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_submission_carries_its_span_from_the_request_to_the_sequence() {
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    // Scoped to this project's targets rather than a bare max level. These
    // assertions match on `fields.message` alone, so an unscoped capture would be
    // correct only for as long as no dependency emits an event by the same name.
    // It also keeps the buffer small: hyper, h2, tonic, surrealdb and a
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
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut client = start_participant(&addr, store, components).await;

    let response = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".to_string()],
            seed: vec![0u8; 32],
            commands: vec![create_counter("alice", 1)],
            user_id: String::new(),
        })
        .await
        .unwrap()
        .into_inner();

    let after_submit = events(&buffer);

    let submitted = with_message(&after_submit, "submitted");
    assert_eq!(submitted.len(), 1, "one event for the one request");
    assert_eq!(
        submitted[0]["fields"]["seq"], response.sequence,
        "the event's sequence is the one the client was told"
    );
    assert_eq!(submitted[0]["span"]["name"], "submit");
    assert_eq!(submitted[0]["span"]["node"], "p1");
    assert_eq!(
        submitted[0]["span"]["seq"], response.sequence,
        "the sequence goes on the span too: the JSON writer emits a span's fields and \
         its name but never an id, so nothing else pairs two concurrent submissions \
         with their outcomes"
    );
    assert_eq!(
        submitted[0]["fields"]["node"], "p1",
        "a consumer that does not project span fields onto events sees only fields"
    );
    assert_eq!(
        submitted[0]["span"]["act_as"], "alice",
        "a consumer filtering by party must not have to re-parse Rust Debug syntax"
    );

    // The apply loop's own event, under its own span. That pair is the
    // correlation 3d needs — but **it is no longer one number**. A verdict is a
    // later sequenced message than the request it settles, so the submitter's
    // event carries the request's sequence and the apply loop's carries the
    // verdict's. §7.3 is why the response reports both, and reading one event
    // against each field is what pins that.
    let applied = with_message(&after_submit, "applied");
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0]["fields"]["seq"], response.verdict_sequence,
        "the apply loop names the verdict's sequence, not the request's");
    assert!(response.verdict_sequence > response.sequence,
        "a verdict is sequenced after the request it settles");
    assert_eq!(applied[0]["span"]["name"], "participant");
    // The root hash is what actually pairs the two halves, because it is the one
    // identity they share and the only one that is the same at every
    // participant. §7.3 puts it on the response for that reason, and this reads
    // the response's bytes against the event's hex.
    let hex: String = response.root_hash.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex.len(), 64, "a root hash is 32 bytes");
    assert_eq!(applied[0]["fields"]["root_hash"], hex,
        "the response names the same transaction the apply loop applied");

    // A second request, this one refused. Four faults end this path and each is a
    // `Status`; before the review that closed this, three of the four answered the
    // client and wrote nothing at all.
    let refused = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["mallory".to_string()],
            seed: vec![0u8; 32],
            commands: vec![create_counter("mallory", 1)],
            user_id: String::new(),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), tonic::Code::InvalidArgument);

    let after_refusal = events(&buffer);
    let failed = with_message(&after_refusal, "request failed");
    assert_eq!(failed.len(), 1, "a request refused in silence is the thing this closes");
    assert_eq!(
        failed[0]["level"], "INFO",
        "the level says how far the request got: this one was rejected before the node \
         did anything"
    );
    assert_eq!(failed[0]["fields"]["node"], "p1");
    assert_eq!(
        failed[0]["fields"]["code"], "InvalidArgument",
        "one event covers all four faults, so the code is what tells them apart"
    );
    assert_eq!(
        failed[0]["fields"]["act_as"], "mallory",
        "the parties are a field as well as the span's, so the event stands alone"
    );
    // The label survives. A field named `message` would have replaced it, because
    // that is where tracing puts the event's own text and a JSON reader keeps the
    // last duplicate key.
    assert!(
        failed[0]["fields"]["detail"]
            .as_str()
            .is_some_and(|d| d.contains("mallory")),
        "the status text belongs under `detail`: {:?}",
        failed[0]
    );

    // The other half of the split. This participant registered only `counter`, so a
    // create for another package is a misconfigured node rather than a bad request,
    // and it must stay above the default filter. Without this, widening the
    // client-error set would drop a node fault below WARN and the suite would pass.
    let misconfigured = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".to_string()],
            seed: vec![0u8; 32],
            commands: vec![create_in_package("nosuch", "alice")],
            user_id: String::new(),
        })
        .await
        .unwrap_err();
    assert_eq!(misconfigured.code(), tonic::Code::FailedPrecondition);

    let after_misconfig = events(&buffer);
    let node_faults: Vec<&serde_json::Value> = with_message(&after_misconfig, "request failed")
        .into_iter()
        .filter(|e| e["fields"]["code"] == "FailedPrecondition")
        .collect();
    assert_eq!(node_faults.len(), 1);
    assert_eq!(
        node_faults[0]["level"], "WARN",
        "this node began work and could not finish, which is what WARN means here"
    );

    // The level comes from how far the request got, not from its status code. The
    // interpreter raises `ExErr::Reject` for a guest that fails a precondition, and
    // `status_of` maps that to `InvalidArgument` — the same code a malformed request
    // carries. A create for `counter#Counter` missing its `count` field reaches that
    // path: it passes `validate_request` and fails inside the guest.
    let after_validation = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".to_string()],
            seed: vec![0u8; 32],
            commands: vec![create_in_package("counter", "alice")],
            user_id: String::new(),
        })
        .await
        .unwrap_err();
    assert_eq!(
        after_validation.code(),
        tonic::Code::InvalidArgument,
        "the premise: this carries the same code a malformed request does"
    );

    let latest = events(&buffer);
    let interpreter_faults: Vec<&serde_json::Value> = with_message(&latest, "request failed")
        .into_iter()
        .filter(|e| e["fields"]["code"] == "InvalidArgument")
        .collect();
    // Two events now carry `InvalidArgument`: the `mallory` request, which failed
    // validation, and this one, which failed inside the guest. That they share a
    // code is the whole reason the split cannot be made from the code.
    assert_eq!(interpreter_faults.len(), 2, "both faults carry the same status code");
    let levels: Vec<&str> =
        interpreter_faults.iter().map(|e| e["level"].as_str().unwrap()).collect();
    assert_eq!(
        levels,
        vec!["INFO", "WARN"],
        "one was rejected before the node did anything and one failed inside the guest, \
         though tonic gives both the same code — which is why the level cannot be read \
         off the code"
    );
}

