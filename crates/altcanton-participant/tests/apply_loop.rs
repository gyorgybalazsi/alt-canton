//! The subscribe loop's failure behaviour, against a real sequencer and a real
//! SurrealDB store, one server per test. Several tests time their waits, so run with
//! `-- --test-threads=1`.

use altcanton_chain::Delivery;
use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_participant::client;
use altcanton_participant::run;
use altcanton_proto::confirmation::{decode_confirmation_response_bytes,
    decode_informee_tree_bytes, encode_settlement_notice_bytes, encode_verdict_bytes};
use altcanton_proto::{codec, Envelope, SequencedMessage, SequencerServer, SubmitRequest};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{mediator, SequencerHandle, SequencerService};
use altcanton_validation::{ConfirmationResponse, CountedResponse, SettlementNotice, Verdict};
use altcanton_view::ParticipantStore;
use altcanton_store::testing::TestServer;
use altcanton_store::testing::strings;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::Server;

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";

/// A sequencer with a mediator behind it.
///
/// **Every test in this file needs the mediator, even the ones that never reach
/// a verdict.** Under B2 a submission's outcome arrives only when a verdict
/// does, so a harness without one makes a submitting test hang rather than
/// fail — worse than either. A mediator with no tree to aggregate does nothing,
/// and two spawn functions in one file is how the two drift apart.
async fn start_sequencer() -> String {
    start_sequencer_inner(true).await.0
}

/// The same harness with the mediator left out, for a test that plays the
/// mediator itself. It returns the handle as well, because such a test
/// subscribes and submits in process, exactly as `mediator::run`'s caller does.
///
/// **This is the one shape that escapes the rule above**, and it escapes it by
/// answering the submission itself rather than by leaving it unanswered.
async fn start_sequencer_without_mediator() -> (String, SequencerHandle) {
    start_sequencer_inner(false).await
}

/// One body, so the two harnesses cannot drift. `mediator_running` says whether
/// `mediator::run` is spawned behind the identifier every test configures.
async fn start_sequencer_inner(mediator_running: bool) -> (String, SequencerHandle) {
    start_sequencer_on(dom(), mediator_running.then_some("mediator")).await
}

/// The harness for a named domain, whose sequencer stamps that name on every
/// message, with its mediator under `mediator` when one is given.
async fn start_sequencer_on(domain: altcanton_model::DomainId, mediator: Option<&str>)
    -> (String, SequencerHandle)
{
    start_sequencer_holding(domain, mediator, 1024).await
}

/// [`start_sequencer_on`] with each subscriber's channel `capacity` deep, for a test
/// that has a subscriber reaped.
async fn start_sequencer_holding(domain: altcanton_model::DomainId, mediator: Option<&str>, capacity: usize)
    -> (String, SequencerHandle)
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn_on(domain.clone(), mediator.unwrap_or("mediator"), capacity);
    let parties = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse("alice=p1").unwrap()));
    if let Some(name) = mediator {
        // Subscribe, then spawn. Delivery is live-only, so a mediator that
        // subscribed inside its own spawned future could miss a tree submitted
        // meanwhile.
        let cfg = MediatorConfig {
            mediator: name.to_string(),
            parties: parties.clone().into(),
            confirmation_timeout_ms: 30_000,
            deadline_backstop_ms: 30_000,
            topology_key: None,
            domain,
            signers: altcanton_validation::testing::topology_key().into(),
            limits: altcanton_sync::MediatorLimits::default(),
        };
        let inbox = handle.subscribe(name.to_string()).await;
        tokio::spawn(mediator::run(handle.clone(), cfg, inbox));
    }
    let svc = SequencerService::new(handle.clone());
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    (format!("http://{addr}"), handle)
}

async fn start_store() -> (TestServer, ParticipantStore) {
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("p1", &server.database("p1").await).await.unwrap();
    store.bootstrap().await.unwrap();
    (server, store)
}

fn a_create(cid: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId(cid.into()),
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
// `multi_thread`, like the participant's own runtime. The apply loop used to
// reach `block_in_place` on a view envelope, which panics on a current-thread
// runtime; it awaits the interpreter now, and this test keeps the runtime the
// node really runs on.
#[tokio::test(flavor = "multi_thread")]
async fn a_store_failure_stops_the_loop() {
    let addr = start_sequencer().await;
    let (mut container, store) = start_store().await;

    // Subscribe before submitting. The sequencer registers before it answers,
    // so this is exact — sleeping and hoping is not, and delivery is live-only.
    let mut subscriber = client::connect(addr.clone()).await.unwrap();
    let stream = run::subscribe(&mut subscriber, "p1").await.unwrap();
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let topologies = alice_on_p1(&["default"]);
    let loop_handle = tokio::spawn(run::apply_stream(
        vec![(dom(), stream)],
        store,
        "p1".to_string(),
        run::default_route("mediator".to_string(), subscriber.clone(), altcanton_validation::testing::topology_public(), altcanton_validation::testing::signer("p1")),
        vec![("counter".to_string(), COUNTER_WASM.into())],
        outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone()));

    // Take the database away, then feed the node a transaction to apply.
    container.stop();

    let mut submitter = client::connect(addr).await.unwrap();
    submitter.submit(SubmitRequest {
        sender: "s".into(),
        envelopes: vec![Envelope::broadcast(codec::encode_bytes(&a_create("c0")))],
        nullifiers: vec![],
        release: None, max_record_time: None
    }).await.unwrap();

    let outcome = tokio::time::timeout(std::time::Duration::from_secs(60), loop_handle)
        .await
        .expect("the loop should return once the store fails, not wait for another message")
        .unwrap();
    let err = outcome.expect_err("a store failure must surface");
    assert!(err.to_string().contains("store error"), "unexpected error: {err}");
}

/// §11 and §19 point 1. A participant that receives deliveries it cannot apply
/// keeps applying: its watermark advances across them, so a later real delivery
/// is not read as a gap.
///
/// **This test replaces a broadcast-`Transaction` one that the confirmation
/// flip deleted.** The property is unchanged and nothing else covers it —
/// measured 2026-09-07, `tolerated`-style, by grepping this crate's tests for
/// the watermark. Task 7 step 7 names the same gap.
///
/// **The first request is what arms it, and without one the test cannot fail.**
/// `check_watermark` exempts a fresh store from its gap check: `applied_seq`
/// reads -1 until something is applied, and the gap branch is guarded by
/// `applied >= 0` (`altcanton-view/src/pipeline.rs`, `altcanton-view/src/store.rs`).
/// A test that sent only the unreadable deliveries would meet that exemption on
/// its next verdict, apply it, and stay green with the trailing `skip` deleted.
///
/// With one request applied first, the watermark sits at that verdict's
/// sequence. Delete the trailing `skip` and the second request's verdict arrives
/// against a stale watermark, which is the hole `check_watermark` refuses. The
/// node stops, the apply loop drops the broadcast sender, and the second
/// `submit_commands` answers `Aborted` rather than `Applied`.
///
/// **Both unreadable arms are here.** Two deliveries are addressed to another
/// subscriber, so this node receives them empty; one is addressed to this node
/// and carries bytes that decode as neither a view envelope nor a verdict.
#[tokio::test(flavor = "multi_thread")]
async fn deliveries_this_node_cannot_apply_do_not_read_as_a_gap() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (mut client, _apply) = start_participant(&addr, store, components).await;

    let first = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![7u8; 32],
            commands: vec![create_counter("alice", 0)],
            user_id: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(first.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "the first request must apply, or nothing arms the gap check: {}", first.reason);

    // Three deliveries this node cannot apply. They are submitted straight to
    // the sequencer rather than through the service, because the service only
    // sends things this node can read.
    //
    // **The trait by its full path, never imported.** With `Orderer` in scope,
    // `submitter.submit(SubmitRequest { .. })` in `a_store_failure_stops_the_loop`
    // resolves to the trait's `&self` method before the generated client's
    // `&mut self` one, and stops compiling.
    let raw = client::connect(addr.clone()).await.unwrap();
    for _ in 0..2 {
        altcanton_chain::Orderer::submit(&raw, "p2".into(),
            vec![Envelope::to(vec!["p2".into()], vec![0xff])]).await.unwrap();
    }
    altcanton_chain::Orderer::submit(&raw, "p2".into(),
        vec![Envelope::to(vec!["p1".into()], vec![0xff])]).await.unwrap();

    let second = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![8u8; 32],
            commands: vec![create_counter("alice", 1)],
            user_id: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(second.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "the unreadable deliveries must not stop the node: {}", second.reason);
    assert!(second.verdict_sequence > second.sequence,
        "a verdict is sequenced after the request it settles");
}

/// A participant with both halves running: the apply loop, and the submission
/// service in front of it. Mirrors what `main.rs` wires together.
///
/// Returns the apply loop's handle as well as a client, so a test can stop the
/// loop and see what the service then answers.
async fn start_participant(
    seq_addr: &str,
    store: ParticipantStore,
    components: Vec<(String, std::path::PathBuf)>,
) -> (
    altcanton_proto::participant::submission_client::SubmissionClient<tonic::transport::Channel>,
    tokio::task::JoinHandle<Result<(), Box<dyn std::error::Error + Send + Sync>>>,
) {
    let responder = client::connect(seq_addr.to_string()).await.unwrap();
    start_participant_responding_through(seq_addr, store, components, responder, false).await
}

/// The same participant, with its confirmation responses ordered through
/// `responder` rather than through the synchronizer. Its client requests still go
/// to the synchronizer, so a request is sequenced whatever `responder` does.
/// One body, so the two harnesses cannot drift.
///
/// `cursors` gives each delivery the cursor `sig-<sequence>`, as the Solana
/// ordering design's reader gives each its signature. Without it every delivery
/// carries none, which is what the synchronizer's subscription converts into.
async fn start_participant_responding_through<O>(
    seq_addr: &str,
    store: ParticipantStore,
    components: Vec<(String, std::path::PathBuf)>,
    responder: O,
    cursors: bool,
) -> (
    altcanton_proto::participant::submission_client::SubmissionClient<tonic::transport::Channel>,
    tokio::task::JoinHandle<Result<(), Box<dyn std::error::Error + Send + Sync>>>,
)
where
    O: altcanton_chain::Orderer + Clone + Send + Sync + 'static,
{
    let submitter = client::connect(seq_addr.to_string()).await.unwrap();
    start_participant_with(seq_addr, store, components, responder, submitter, cursors).await
}

/// The same participant, with its client requests ordered through `submitter`.
async fn start_participant_with<O, S>(
    seq_addr: &str,
    store: ParticipantStore,
    components: Vec<(String, std::path::PathBuf)>,
    responder: O,
    submitter: S,
    cursors: bool,
) -> (
    altcanton_proto::participant::submission_client::SubmissionClient<tonic::transport::Channel>,
    tokio::task::JoinHandle<Result<(), Box<dyn std::error::Error + Send + Sync>>>,
)
where
    O: altcanton_chain::Orderer + Clone + Send + Sync + 'static,
    S: altcanton_chain::Orderer + Clone + Send + Sync + 'static,
{
    use altcanton_proto::participant::submission_server::SubmissionServer;
    // Task 3's `Clone` is what makes this possible: one pool, two handles.
    let inner = store.inner.clone();
    let (outcomes, _) = tokio::sync::broadcast::channel(altcanton_participant::run::QUEUE);
    // The apply loop takes the sender itself, not a clone, so it holds the last
    // one. Anything else keeps the channel open past the loop's death, exactly as
    // `main.rs` avoids.
    let submission_outcomes = outcomes.subscribe();
    let mut c = client::connect(seq_addr.to_string()).await.unwrap();
    let stream = run::subscribe(&mut c, "p1").await.unwrap()
        .map(move |item| item.map(|message| {
            let cursor = cursors.then(|| format!("sig-{}", message.sequence));
            Delivery { message, cursor, root: None }
        }));
    let topologies = alice_on_p1(&["default"]);
    let apply = tokio::spawn(run::apply_stream(
        vec![(dom(), stream)], store, "p1".to_string(),
        run::default_route("mediator".to_string(), responder, altcanton_validation::testing::topology_public(), altcanton_validation::testing::signer("p1")), components.clone(), outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone()));
    let svc = altcanton_participant::submission::SubmissionService::new(
        "p1".to_string(),
        altcanton_participant::submission::one_route(dom(),
            "mediator".to_string(), submitter, altcanton_validation::testing::signer("p1")),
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
    let client = altcanton_proto::participant::submission_client::SubmissionClient::connect(
        format!("http://{addr}"),
    )
    .await
    .unwrap();
    (client, apply)
}

/// The one active contract of a template, read from the participant's own graph.
async fn active_contract_id(store: &ParticipantStore, module: &str, name: &str) -> String {
    let sql = format!("SELECT VALUE contract_id FROM created WHERE template_module = '{module}' \
         AND template_name = '{name}' AND array::len(<-consumes) = 0");
    let ids = strings(&store.inner, &sql).await;
    assert_eq!(ids.len(), 1, "exactly one active contract: {ids:?}");
    ids[0].clone()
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

fn exercise_increment(target: &str) -> altcanton_proto::participant::Command {
    use altcanton_proto::participant::{command::Kind, Arguments, Command, ExerciseCommand};
    Command {
        kind: Some(Kind::Exercise(ExerciseCommand {
            target: target.into(),
            choice: "Increment".into(),
            argument: Some(Arguments { fields: vec![] }),
            code_ref: None,
            interface: None,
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
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (mut client, _apply) = start_participant(&addr, store, components).await;

    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![1u8; 32],
            commands: vec![create_counter("alice", 0)],
            user_id: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32);
    // The sequencer numbers from zero and this is the run's first submission, so
    // the first request's own sequence is exact. **No later one is.** Under B2 a
    // request costs three sequences — itself, this participant's confirmation
    // response, and the mediator's verdict — and this client is no longer the
    // sequencer's only submitter.
    assert_eq!(resp.sequence, 0);
    assert!(resp.verdict_sequence > resp.sequence,
        "a verdict is sequenced after the request it settles");
    let first_verdict = resp.verdict_sequence;

    let id = active_contract_id(&reader, "counter", "Counter").await;

    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![2u8; 32],
            commands: vec![exercise_increment(&id)],
            user_id: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32);
    assert!(resp.sequence > first_verdict,
        "the second request is submitted after the first one settled");
}

/// The participant derives the transaction seed with its own entropy, so a
/// client that sends one seed twice still gets two contracts. Taking the
/// client's seed as is gave the second create the first one's id, and the
/// store refused it.
#[tokio::test(flavor = "multi_thread")]
async fn a_reused_client_seed_still_creates_a_fresh_contract() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (mut client, _apply) = start_participant(&addr, store, components).await;

    for attempt in 0..2 {
        let resp = client
            .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
                command_id: altcanton_participant::dedup::fresh_command_id(),
                domain: None,
                act_as: vec!["alice".into()],
                seed: vec![9u8; 32],
                commands: vec![create_counter("alice", 0)],
                user_id: String::new(),
            })
            .await
            .unwrap_or_else(|e| panic!("submission {attempt} failed: {e}"))
            .into_inner();
        assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32,
            "submission {attempt} applied");
    }
    let sql = "SELECT VALUE contract_id FROM created WHERE template_module = 'counter' \
         AND template_name = 'Counter' AND array::len(<-consumes) = 0";
    let ids = strings(&reader.inner, sql).await;
    assert_eq!(ids.len(), 2, "two distinct active contracts: {ids:?}");
    assert_ne!(ids[0], ids[1]);
}

/// **A client that resends a command it has no answer for commits it once.** The
/// second request carries the first one's command id, so the node refuses it as a
/// duplicate, and the ledger holds one counter.
#[tokio::test(flavor = "multi_thread")]
async fn a_resent_command_is_refused_as_a_duplicate() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (mut client, _apply) = start_participant(&addr, store, components).await;

    let request = altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: "create-alices-counter".into(),
        domain: None,
        act_as: vec!["alice".into()],
        seed: vec![9u8; 32],
        commands: vec![create_counter("alice", 0)],
        user_id: String::new(),
    };
    let first = client.submit_commands(request.clone()).await.unwrap().into_inner();
    assert_eq!(first.outcome, altcanton_proto::participant::Outcome::Applied as i32);
    let resent = client.submit_commands(request).await.unwrap_err();
    assert_eq!(resent.code(), tonic::Code::AlreadyExists, "{}", resent.message());
    assert!(resent.message().contains(&format!("committed at offset {} on domain default",
        first.verdict_sequence)), "{}", resent.message());
    active_contract_id(&reader, "counter", "Counter").await;
}

/// **A restarted participant still refuses a command it accepted.** The table
/// lives in the participant's database, so a submission service started afresh
/// on that database, with nothing in memory, refuses the resend. Its outcome
/// channel is closed, so a resend it let through would fail with another code
/// rather than wait.
#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_participant_still_refuses_an_accepted_command() {
    use altcanton_proto::participant::submission_server::Submission;
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let inner = store.inner.clone();
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (mut client, _apply) = start_participant(&addr, store, components.clone()).await;

    let request = altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: "create-alices-counter".into(),
        domain: None,
        act_as: vec!["alice".into()],
        seed: vec![9u8; 32],
        commands: vec![create_counter("alice", 0)],
        user_id: String::new(),
    };
    let first = client.submit_commands(request.clone()).await.unwrap().into_inner();
    assert_eq!(first.outcome, altcanton_proto::participant::Outcome::Applied as i32);

    let (_, closed) = tokio::sync::broadcast::channel(altcanton_participant::run::QUEUE);
    let restarted = altcanton_participant::submission::SubmissionService::new(
        "p1".to_string(),
        altcanton_participant::submission::one_route(dom(), "mediator".to_string(),
            client::connect(addr.clone()).await.unwrap(), altcanton_validation::testing::signer("p1")),
        inner,
        components,
        closed,
        alice_on_p1(&["default"]));
    let resent = restarted.submit_commands(tonic::Request::new(request)).await.unwrap_err();
    assert_eq!(resent.code(), tonic::Code::AlreadyExists, "{}", resent.message());
    assert!(resent.message().contains(&format!("committed at offset {}", first.verdict_sequence)),
        "{}", resent.message());
}

/// Piece 4 through the real route. Another request in flight holds the
/// counter's nullifier, so the ordering authority refuses this node's consume of
/// the same contract, and the client reads `ABORTED` naming §7.2's `conflict`.
///
/// **The test orders the rival item itself**, through the in-process handle, so
/// nothing settles it first. It declares `nullifier(default, id, 0)`, which is
/// what the submitter must compute from its store: a submitter declaring nothing,
/// or another value, has its request ordered and applied, and this test fails.
#[tokio::test(flavor = "multi_thread")]
async fn a_consume_of_a_contract_another_request_holds_is_refused_as_a_conflict() {
    let (addr, handle) = start_sequencer_inner(true).await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (mut client, _apply) = start_participant(&addr, store, components).await;

    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![1u8; 32],
            commands: vec![create_counter("alice", 0)],
            user_id: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32);
    let id = active_contract_id(&reader, "counter", "Counter").await;

    let held = altcanton_validation::nullifier(&dom(), &altcanton_model::ContractId(id.clone()), 0);
    handle.order(altcanton_chain::OrderItem { sender: "rival".into(), envelopes: vec![],
        nullifiers: vec![held], release: None, max_record_time: None }).await.unwrap();

    let err = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![2u8; 32],
            commands: vec![exercise_increment(&id)],
            user_id: String::new(),
        })
        .await
        .expect_err("the rival holds the contract, so nothing is ordered");
    assert_eq!(err.code(), tonic::Code::Aborted, "{}", err.message());
    assert!(err.message().starts_with("conflict"), "{}", err.message());
}

/// The synchronizer's client, ordering every item with its nullifiers dropped: a
/// submitter that declares nothing.
#[derive(Clone)]
struct Undeclaring(altcanton_proto::SequencerClient<tonic::transport::Channel>);

impl altcanton_chain::Orderer for Undeclaring {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros()))
    }

    fn order(&self, mut item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        item.nullifiers.clear();
        let client = self.0.clone();
        async move { altcanton_chain::Orderer::order(&client, item).await }
    }
}

/// Piece 4, N7, through the apply loop. A consume ordered without its nullifier
/// takes no lock, so the ordering authority cannot refuse a rival; the node that
/// holds the contract is what rejects it, under `undeclared_consumption`. Without
/// the loop handing each item's nullifiers to the check, it applies.
#[tokio::test(flavor = "multi_thread")]
async fn a_consume_ordered_without_its_nullifier_is_rejected_by_the_holder() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let responder = client::connect(addr.clone()).await.unwrap();
    let submitter = Undeclaring(client::connect(addr.clone()).await.unwrap());
    let (mut client, _apply) =
        start_participant_with(&addr, store, components, responder, submitter, false).await;

    let req = |seed: u8, command| altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: None, act_as: vec!["alice".into()], seed: vec![seed; 32], commands: vec![command], user_id: String::new() };
    let resp = client.submit_commands(req(1, create_counter("alice", 0))).await.unwrap().into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "a create consumes nothing, so it declares nothing and applies");
    let id = active_contract_id(&reader, "counter", "Counter").await;

    let resp = client.submit_commands(req(2, exercise_increment(&id))).await.unwrap().into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Rejected as i32);
    assert!(resp.reason.contains("undeclared_consumption"), "{}", resp.reason);
}

/// The synchronizer's client, rewriting the holder's record of every contract to name
/// another package just before it orders a consume. The submitter has already declared
/// its inputs by then, so the holder's own copy and the declared one now differ.
#[derive(Clone)]
struct Rerecording(altcanton_proto::SequencerClient<tonic::transport::Channel>, altcanton_store::SurrealStore);

impl altcanton_chain::Orderer for Rerecording {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros()))
    }

    fn order(&self, item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        let (client, store) = (self.0.clone(), self.1.clone());
        async move {
            if !item.nullifiers.is_empty() {
                altcanton_store::testing::query(&store, &format!("UPDATE created SET package = '{}'",
                    "08".repeat(32))).await;
            }
            altcanton_chain::Orderer::order(&client, item).await
        }
    }
}

/// Issue #71, through the apply loop: the node compares each declared input with its
/// own store's record, and refuses the view under `input_contract` when they differ.
/// Without the loop handing the check a reader over its store, the check reads nothing
/// and the exercise applies.
#[tokio::test(flavor = "multi_thread")]
async fn an_input_unlike_the_holders_record_is_rejected_by_the_holder() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let responder = client::connect(addr.clone()).await.unwrap();
    let submitter = Rerecording(client::connect(addr.clone()).await.unwrap(), store.inner.clone());
    let (mut client, _apply) =
        start_participant_with(&addr, store, components, responder, submitter, false).await;

    let req = |seed: u8, command| altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: None, act_as: vec!["alice".into()], seed: vec![seed; 32], commands: vec![command], user_id: String::new() };
    let resp = client.submit_commands(req(1, create_counter("alice", 0))).await.unwrap().into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "a create consumes nothing, so its order leaves the store alone: {}", resp.reason);
    let id = active_contract_id(&reader, "counter", "Counter").await;

    let resp = client.submit_commands(req(2, exercise_increment(&id))).await.unwrap().into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Rejected as i32, "{}", resp.reason);
    assert!(resp.reason.contains("input_contract"), "{}", resp.reason);
}

/// `Increment` is consuming, so the second command targets an archived contract.
/// The interpreter does not check activeness, so it interprets cleanly and Layer 1
/// rejects it at apply time — the behaviour §7's last paragraph describes and the
/// demo depends on.
#[tokio::test(flavor = "multi_thread")]
async fn archiving_twice_is_rejected_with_layer_ones_reason() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (mut client, _apply) = start_participant(&addr, store, components).await;

    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![3u8; 32],
            commands: vec![create_counter("alice", 0)],
            user_id: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32);
    assert_eq!(resp.sequence, 0);

    let id = active_contract_id(&reader, "counter", "Counter").await;

    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![4u8; 32],
            commands: vec![exercise_increment(&id)],
            user_id: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32);
    // Not an exact number: under B2 a request costs three sequences, and this
    // client is not the sequencer's only submitter.
    assert!(resp.verdict_sequence > resp.sequence,
        "a verdict is sequenced after the request it settles");

    // The contract `id` names is now archived. The interpreter does not check
    // activeness, so this reaches the sequencer and Layer 1 rejects it on apply.
    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![5u8; 32],
            commands: vec![exercise_increment(&id)],
            user_id: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Rejected as i32);
    // The sequencer orders a rejected submission like any other, so it carries a
    // sequence too — and a rejected request still draws a verdict, at a sequence
    // of its own. Neither number is exact under B2: a request costs three
    // sequences and this client is not the only submitter.
    assert!(resp.sequence > 0, "it was sequenced");
    assert!(resp.verdict_sequence > resp.sequence,
        "the mediator's reject verdict follows the request it settles");
    assert!(!resp.reason.is_empty(), "a rejection must carry a reason");
}

/// A create whose one field carries a name the store writes structurally.
/// `check_field_map` must reject it, and only a request through the service
/// proves that `run_commands` applies those rules to a client's field map.
fn create_with_a_reserved_field(owner: &str) -> altcanton_proto::participant::Command {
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
                        key: "_lock".into(),
                        value: Some(altcanton_proto::codec::value_to_proto(&altcanton_model::Value::Int64(1))),
                    },
                ],
            }),
        })),
    }
}

/// `_lock` is reserved for a structural store property, so a create carrying it
/// would only fail at commit, and a commit failure stops the participant.
/// PR #53 found this exact class of gap once: a client's field map missed the
/// leaf-name rules entirely, and only a request through the real route shows
/// that `run_commands` now applies them.
///
/// The message assertion is what discriminates. With the check disabled the guest
/// rejects the same create for a missing `count`, which is also
/// `InvalidArgument`, and only `check_field_map` names `_lock`.
#[tokio::test(flavor = "multi_thread")]
async fn a_reserved_field_name_is_rejected_on_the_clients_route() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (mut client, _apply) = start_participant(&addr, store, components).await;

    let err = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![7u8; 32],
            commands: vec![create_with_a_reserved_field("alice")],
            user_id: String::new(),
        })
        .await
        .expect_err("a reserved field name must not reach the sequencer");
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    assert!(err.message().contains("_lock"), "{}", err.message());
}

/// The apply loop holds the last sender, so stopping it closes the outcome
/// channel and a waiting request learns that nobody will ever report its
/// sequence. This asserts that against the assembled participant: the unit test
/// in `submission.rs` drops a sender by hand, a shape the wiring never produces.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_apply_loop_aborts_the_request() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (mut client, apply) = start_participant(&addr, store, components).await;

    // Aborting drops the apply loop's own future, which drops the queue sender
    // feeding its worker. The worker then ends, and the broadcast sender it holds
    // goes with it.
    apply.abort();

    let result = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        client.submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![8u8; 32],
            commands: vec![create_counter("alice", 0)],
            user_id: String::new(),
        }),
    )
    .await
    .expect("the request must fail, not wait for a verdict nobody will publish");
    let err = result.expect_err("a stopped apply loop cannot report an outcome");
    assert_eq!(err.code(), tonic::Code::Aborted);
}

/// The first confirmation response this test's mediator inbox carries.
///
/// **A tree is tried first, and that order is not tidiness.** `handle_payload`
/// (`altcanton-sync::mediator`) discriminates the two payload types in exactly
/// this order, and its own comment carries why: no encoded response reaches the
/// tree arm, because field 2 of a response is a `ViewResponse` where a tree
/// carries a 32-byte `submitters_hash`.
async fn next_confirmation_response(
    inbox: &mut tokio::sync::mpsc::Receiver<altcanton_proto::SequencedMessage>,
) -> ConfirmationResponse {
    while let Some(msg) = inbox.recv().await {
        for env in &msg.envelopes {
            // §13 has a participant address its response to the mediator, and
            // the submission path broadcasts other traffic this inbox also sees.
            if !env.recipients.iter().any(|r| r == "mediator") {
                continue;
            }
            if decode_informee_tree_bytes(&env.payload).is_ok() {
                continue;
            }
            if let Ok(r) = decode_confirmation_response_bytes(&env.payload, &msg.sender) {
                return r;
            }
        }
    }
    panic!("the sequencer dropped this subscription before the participant answered");
}

/// Issue #120. **The notice envelope arrives first, and the node still writes
/// the transaction.**
///
/// The mediator sends the addressed verdicts and the broadcast settlement
/// notice in one sequenced batch, so a node reads both in one delivery. `run.rs`
/// drains every verdict in `msg.envelopes` first and acts on the notices after,
/// which is what makes the order of that list irrelevant. Handle a notice inline
/// instead and it drops the `Pending` the verdict beside it is about to read.
/// The node then writes nothing for a transaction it was addressed and audited,
/// and the only record is a warning naming the wrong cause.
///
/// **`a_notice_after_its_verdict_changes_nothing` (`two_phase.rs`) pins the
/// invariant, not the order.** That order lives in `apply_stream`'s loop, which
/// needs a store and a delivery stream, so it can only be seen from here.
///
/// **`submit_addressed_verdict` always pushes the notice last**, so the real
/// mediator cannot produce this order. This test plays the mediator instead. It
/// reads the participant's confirmation response off its own inbox, builds the
/// approving verdict that response earns, and submits the batch notice first.
///
/// Sabotage: move the `for notice in notices` block into the envelope loop.
/// `on_settlement_notice` then takes the root, `on_verdict` finds nothing to
/// settle, and the request answers `Skipped` over an empty graph.
#[tokio::test(flavor = "multi_thread")]
async fn a_notice_before_its_verdict_in_one_batch_still_applies() {
    let (addr, handle) = start_sequencer_without_mediator().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    // Subscribe before the participant starts. Delivery is live-only, so a
    // subscription opened afterwards could miss the response this test needs.
    let mut inbox = handle.subscribe("mediator".to_string()).await;
    let (mut client, _apply) = start_participant(&addr, store, components).await;

    // Nothing answers this until the verdict below, so the test cannot await it
    // here. Under B2 a submission's outcome arrives only when a verdict does.
    let mut submitted = tokio::spawn(async move {
        client
            .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
                command_id: altcanton_participant::dedup::fresh_command_id(),
                domain: None,
                act_as: vec!["alice".into()],
                seed: vec![9u8; 32],
                commands: vec![create_counter("alice", 0)],
                user_id: String::new(),
            })
            .await
    });

    // **The submission is watched alongside the inbox, and that is not
    // belt-and-braces.** Nothing answers the request until the verdict below, so
    // a finished handle here means the submission failed — a store fault, a dead
    // apply loop, a refused command. Waiting on the inbox alone would report that
    // as a timeout blaming the response, and the real `Status` would sit unread
    // in the handle.
    let response = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::select! {
            response = next_confirmation_response(&mut inbox) => response,
            ended = &mut submitted => {
                panic!("the submission ended before this test answered it: {ended:?}")
            }
        }
    })
    .await
    .expect("the participant must answer the request before this test verdicts it");

    // **Every view approved, checked rather than assumed.** The counted list
    // below claims an approve per party, and `audit_verdict`'s check 3 compares
    // each entry against the answer this node actually sent. A rejecting answer
    // fails that check, the request then reports `Rejected`, and the assertion
    // at the end of this test would blame the envelope order for a confirmation
    // this test never made.
    assert!(
        response.views.iter().all(|v| v.approve),
        "this test verdicts an approving response, and one view rejected: {:?}",
        response.views,
    );

    // The approve every entry of that response earns. `audit_verdict`'s checks 2
    // and 3 quantify over the views this node holds and over the answers it
    // sent; p1 hosts every confirming party here, so this covers both.
    let counted: Vec<CountedResponse> = response
        .views
        .iter()
        .flat_map(|v| {
            v.parties.iter().map(move |p| CountedResponse {
                view_hash: v.view_hash,
                party: p.clone(),
                participant: "p1".into(),
                approve: true,
            })
        })
        .collect();
    // A verdict crediting nothing satisfies check 2 vacuously, so an empty
    // response would make the assertions below hold for the wrong reason.
    assert!(!counted.is_empty(), "the participant confirmed at least one view");
    let verdict = Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        root_hash: response.root_hash,
        approve: true,
        reason: None,
        counted,
        reject_view_hash: None,
    };
    let mut verdict = verdict;
    altcanton_validation::signature::sign_verdict(&altcanton_validation::testing::topology_key(),
        &altcanton_model::DomainId::default_domain(), &mut verdict);
    let mut notice = SettlementNotice { signature: altcanton_model::Signature::unsigned(), root_hash: response.root_hash, rejected: None };
    altcanton_validation::signature::sign_notice(&altcanton_validation::testing::topology_key(),
        &altcanton_model::DomainId::default_domain(), &mut notice);

    // **The notice first.** `addressed_to` filters this list and preserves its
    // order, so this is the order p1 reads. Swap these two lines and the test
    // passes for the reason `run.rs` holds without its second pass.
    handle
        .submit(
            "mediator".to_string(),
            vec![
                Envelope::broadcast(encode_settlement_notice_bytes(&notice)),
                Envelope::to(vec!["p1".to_string()], encode_verdict_bytes(&verdict)),
            ],
        )
        .await.unwrap();

    let resp = tokio::time::timeout(std::time::Duration::from_secs(60), submitted)
        .await
        .expect("the verdict is sequenced, so an outcome must arrive")
        .unwrap()
        .unwrap()
        .into_inner();
    assert_eq!(
        resp.outcome,
        altcanton_proto::participant::Outcome::Applied as i32,
        "the notice must not pre-empt the verdict beside it: {}",
        resp.reason
    );
    // The outcome alone would still read `Applied` over a write of nothing, so
    // this reads the graph. `active_contract_id`'s own `expect` is the
    // assertion: it fails when the apply loop wrote no create.
    active_contract_id(&reader, "counter", "Counter").await;
}

/// Records every batch once something polls its order, and never answers, the way
/// a finality wait looks from a caller that awaits it. **Recorded on the first poll,
/// not at the call**, so a response that is built and never ordered records nothing.
#[derive(Clone)]
struct NeverFinal {
    handed: tokio::sync::mpsc::UnboundedSender<Vec<Envelope>>,
}

impl altcanton_chain::Orderer for NeverFinal {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros()))
    }

    fn order(&self, item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        let envelopes = item.envelopes;
        let handed = self.handed.clone();
        async move {
            let _ = handed.send(envelopes);
            std::future::pending::<Result<u64, altcanton_chain::OrderError>>().await
        }
    }
}

/// The first informee tree this test's mediator inbox carries: the request the
/// participant's submission service sequenced.
async fn next_informee_tree(
    inbox: &mut tokio::sync::mpsc::Receiver<altcanton_proto::SequencedMessage>,
) -> altcanton_validation::informee::InformeeTree {
    while let Some(msg) = inbox.recv().await {
        for env in &msg.envelopes {
            if !env.recipients.iter().any(|r| r == "mediator") {
                continue;
            }
            if let Ok(tree) = decode_informee_tree_bytes(&env.payload) {
                return tree;
            }
        }
    }
    panic!("the sequencer dropped this subscription before the request arrived");
}

/// **The Solana ordering design, decision 9: a confirmation response orders off the
/// apply loop.** This node's response never finishes ordering, and its worker must
/// still reach the settlement notice sequenced after the request.
///
/// **A notice, not a verdict**, because no verdict can be built: the response it
/// would credit never reaches the inbox. The notice needs only the root, which the
/// informee tree carries, and `on_settlement_notice` answers a pending request
/// `Skipped`. Awaited inline, the response's wait holds the worker before it reads
/// the notice, and the request answers nothing within the minute.
#[tokio::test(flavor = "multi_thread")]
async fn a_response_still_ordering_does_not_hold_the_apply_loop() {
    let (addr, handle) = start_sequencer_without_mediator().await;
    let (_container, store) = start_store().await;
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut inbox = handle.subscribe("mediator".to_string()).await;
    let (handed, mut batches) = tokio::sync::mpsc::unbounded_channel();
    let (mut client, _apply) =
        start_participant_responding_through(&addr, store, components, NeverFinal { handed }, false)
            .await;

    let mut submitted = tokio::spawn(async move {
        client
            .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
                command_id: altcanton_participant::dedup::fresh_command_id(),
                domain: None,
                act_as: vec!["alice".into()],
                seed: vec![10u8; 32],
                commands: vec![create_counter("alice", 0)],
                user_id: String::new(),
            })
            .await
    });
    // Watched beside the inbox for the reason `a_notice_before_its_verdict_in_one_batch_still_applies`
    // gives: a finished handle here is a failed submission, not a slow one.
    let tree = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::select! {
            tree = next_informee_tree(&mut inbox) => tree,
            ended = &mut submitted => panic!("the submission ended before its request was read: {ended:?}"),
        }
    })
    .await
    .expect("the participant must sequence its request");

    // **The response reached the orderer, checked rather than assumed.** A worker
    // that built no response would reach the notice below for a reason that has
    // nothing to do with decision 9, and the test would pass without testing it.
    let response = tokio::time::timeout(std::time::Duration::from_secs(60), batches.recv())
        .await
        .expect("the participant must answer its own request")
        .unwrap();
    assert_eq!(response.len(), 1, "{response:?}");
    assert_eq!(response[0].recipients, vec!["mediator".to_string()]);

    let mut notice = SettlementNotice { signature: altcanton_model::Signature::unsigned(), root_hash: tree.root_hash, rejected: None };
    altcanton_validation::signature::sign_notice(&altcanton_validation::testing::topology_key(),
        &altcanton_model::DomainId::default_domain(), &mut notice);
    handle
        .submit("mediator".to_string(),
            vec![Envelope::broadcast(encode_settlement_notice_bytes(&notice))])
        .await
        .unwrap();

    let resp = tokio::time::timeout(std::time::Duration::from_secs(60), submitted)
        .await
        .expect("the worker must reach the notice while its response is still ordering")
        .unwrap()
        .unwrap()
        .into_inner();
    assert_eq!(
        resp.outcome,
        altcanton_proto::participant::Outcome::Skipped as i32,
        "a notice with no verdict settles the request as skipped: {}",
        resp.reason
    );
}

/// Drive `apply_stream` over `items` to the end of the stream, and return what it
/// returned. No sequencer: the stream is the whole input.
async fn apply_items<E>(store: ParticipantStore, items: Vec<Result<Delivery, E>>)
    -> Result<(), Box<dyn std::error::Error + Send + Sync>>
where
    E: Into<Box<dyn std::error::Error + Send + Sync>> + Send + 'static,
{
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let responder = client::connect(start_sequencer().await).await.unwrap();
    let topologies = alice_on_p1(&["default"]);
    tokio::time::timeout(std::time::Duration::from_secs(60), run::apply_stream(
        vec![(dom(), tokio_stream::iter(items))], store, "p1".to_string(),
        run::default_route("mediator".to_string(), responder, altcanton_validation::testing::topology_public(), altcanton_validation::testing::signer("p1")),
        vec![("counter".to_string(), COUNTER_WASM.into())], outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone())).await.expect("the loop must return once its stream ends")
}

fn delivered(sequence: u64, envelopes: Vec<Envelope>, cursor: &str) -> Delivery {
    delivered_on("default", sequence, envelopes, cursor)
}

/// Assert that the loop stopped because the default domain's stream ended, and
/// for nothing else: since issue #61 that end is an error, never `Ok`.
fn ended_cleanly(returned: Result<(), Box<dyn std::error::Error + Send + Sync>>) {
    let err = returned.expect_err("the loop never returns Ok");
    assert_eq!(err.downcast_ref::<run::SubscriptionEnded>(), Some(&run::SubscriptionEnded { domain: dom() }),
        "the stream's end, not another error: {err}");
}

/// [`delivered`] stamped with a named domain, as that domain's sequencer stamps it.
fn delivered_on(domain: &str, sequence: u64, envelopes: Vec<Envelope>, cursor: &str) -> Delivery {
    Delivery { message: SequencedMessage { sequence, sender: "p2".into(), envelopes,
        domain: domain.into(), nullifiers: vec![], release: None,
            record_time: 0 },
        cursor: Some(cursor.to_string()), root: None }
}

/// The Solana ordering design's reader hands the loop its signatures, and the loop
/// writes each beside the watermark. Each arm of the worker that moves the
/// watermark gets a test of its own, because each passes the cursor at a different
/// line. This one is the empty delivery's arm.
#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_with_nothing_addressed_here_writes_its_cursor() {
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    ended_cleanly(apply_items::<tonic::Status>(store, vec![Ok(delivered(0, vec![], "sig-0")), Ok(delivered(1, vec![], "sig-1"))])
        .await);
    assert_eq!(reader.applied_seq(&dom()).await.unwrap(), 1);
    assert_eq!(reader.last_signature(&dom()).await.unwrap().as_deref(), Some("sig-1"));
}

/// The arm after the envelopes: a delivery addressed here that decodes as nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_that_decodes_as_nothing_writes_its_cursor() {
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    ended_cleanly(apply_items::<tonic::Status>(store, vec![Ok(delivered(0, vec![Envelope::to(vec!["p1".into()], vec![0xff])], "sig-0"))])
        .await);
    assert_eq!(reader.applied_seq(&dom()).await.unwrap(), 0);
    assert_eq!(reader.last_signature(&dom()).await.unwrap().as_deref(), Some("sig-0"));
}

/// The verdict's arm, through `apply_views`. The verdict is the last sequence, so
/// the store's cursor is the verdict's own, and the skip after it writes nothing
/// because the watermark has already passed.
#[tokio::test(flavor = "multi_thread")]
async fn an_applied_verdict_writes_its_cursor() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let responder = client::connect(addr.clone()).await.unwrap();
    let (mut client, _apply) = start_participant_responding_through(&addr, store, components, responder, true).await;
    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![11u8; 32],
            commands: vec![create_counter("alice", 0)],
            user_id: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32, "{}", resp.reason);
    assert_eq!(reader.applied_seq(&dom()).await.unwrap(), resp.verdict_sequence as i64);
    assert_eq!(reader.last_signature(&dom()).await.unwrap(), Some(format!("sig-{}", resp.verdict_sequence)));
}

/// An error from any stream stops the loop with that error: the reader's own error
/// type is not tonic's.
#[tokio::test(flavor = "multi_thread")]
async fn an_error_from_the_stream_stops_the_loop_with_it() {
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let err = apply_items(store, vec![Ok(delivered(0, vec![], "sig-0")),
        Err(std::io::Error::other("the relay lied")), Ok(delivered(1, vec![], "sig-1"))])
        .await.unwrap_err();
    assert_eq!(err.to_string(), "the relay lied");
    assert!(reader.applied_seq(&dom()).await.unwrap() <= 0, "nothing after the error may apply");
}

/// A backlog four times the apply queue, as a resumed chain reader pages it (issue #161).
/// Every delivery holds nothing addressed here, so each one costs the worker only a
/// watermark write. `cursor` says whether each carries the signature that ordered it.
fn backlog(cursor: bool) -> Vec<Result<Delivery, tonic::Status>> {
    (0..4 * run::QUEUE as u64).map(|sequence| Ok(Delivery {
        message: SequencedMessage { sequence, sender: "p2".into(), envelopes: vec![],
            domain: "default".into(), nullifiers: vec![], release: None,
            record_time: 0 },
        cursor: cursor.then(|| format!("sig-{sequence}")), root: None,
    })).collect()
}

/// Drive `apply_stream` over a backlog with `queue_wait` as its bound, and return
/// what it returned and how long it took. `within` bounds the whole run.
async fn apply_backlog(store: ParticipantStore, items: Vec<Result<Delivery, tonic::Status>>,
    queue_wait: std::time::Duration, within: std::time::Duration)
    -> (Result<(), Box<dyn std::error::Error + Send + Sync>>, std::time::Duration)
{
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let responder = client::connect(start_sequencer().await).await.unwrap();
    let started = std::time::Instant::now();
    let topologies = alice_on_p1(&["default"]);
    let returned = tokio::time::timeout(within, run::apply_stream(
        vec![(dom(), tokio_stream::iter(items))], store, "p1".to_string(),
        run::default_route("mediator".to_string(), responder, altcanton_validation::testing::topology_public(), altcanton_validation::testing::signer("p1")),
        vec![("counter".to_string(), COUNTER_WASM.into())], outcomes,
        queue_wait,
        topologies.clone())).await.expect("the loop must return within the test's bound");
    (returned, started.elapsed())
}

/// **The control: a delivery with no cursor still overruns** (issue #161). The
/// synchronizer's live stream must drain promptly, so a full queue stops the node.
/// The worker hangs on delivery 0, so the queue fills whatever the machine's speed.
/// This is also the first test of the gRPC overrun, which nothing reached before.
#[tokio::test(flavor = "multi_thread")]
async fn a_backlog_without_cursors_overruns_the_queue() {
    let (container, store) = start_store().await;
    let _paused = container.pause();
    let (returned, _) = apply_backlog(store, backlog(false), std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(30)).await;
    assert_eq!(returned.unwrap_err().to_string(), "participant apply queue overrun");
}

/// **A delivery with a cursor waits for room, and every one applies** (issue #161).
/// The store hangs until the queue has certainly filled, then resumes. The queue
/// would have overrun at delivery 1025, so a watermark at the last sequence says
/// every delivery past it waited rather than stopping the node.
#[tokio::test(flavor = "multi_thread")]
async fn a_backlog_with_cursors_waits_for_the_queue_and_applies_every_sequence() {
    let (container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let paused = container.pause();
    let release = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        drop(paused);
    });
    let (returned, took) = apply_backlog(store, backlog(true), std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(600)).await;
    release.await.unwrap();
    ended_cleanly(returned);
    eprintln!("4096 deliveries applied in {took:?}");
    let last = 4 * run::QUEUE as i64 - 1;
    assert_eq!(reader.applied_seq(&dom()).await.unwrap(), last);
    assert_eq!(reader.last_signature(&dom()).await.unwrap(), Some(format!("sig-{last}")));
}

/// **The wait is bounded** (issue #161). A worker that hangs without failing would
/// otherwise stall a node fed by the chain, and nothing would report it. The store
/// never resumes, so the first delivery that finds the queue full waits out the
/// bound, and the node stops.
#[tokio::test(flavor = "multi_thread")]
async fn a_backlog_with_cursors_stops_when_the_worker_makes_no_progress() {
    let (container, store) = start_store().await;
    let _paused = container.pause();
    let wait = std::time::Duration::from_secs(2);
    let (returned, took) = apply_backlog(store, backlog(true), wait, std::time::Duration::from_secs(30)).await;
    assert_eq!(returned.unwrap_err().to_string(),
        format!("participant apply worker made no progress within {wait:?}"));
    assert!(took >= wait, "the node stopped after {took:?}, before the bound of {wait:?}");
}

/// **A worker that fails while a delivery waits still stops the node with its own
/// error** (issue #161). Sequence 1 is missing, so the worker stops on the gap at
/// sequence 2. The failed worker drops the queue's receiver, the pending send
/// fails, and the loop reports the worker's error rather than a clean end.
///
/// **The hold is what makes the send pending.** The store hangs on delivery 0
/// until the queue has certainly filled, so a send is waiting when the worker
/// fails. Without it the worker could fail while the loop is back at its
/// `select!`, and the worker's own arm would report the error instead.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_fails_while_a_cursor_delivery_waits_stops_the_node_with_its_error() {
    let (container, store) = start_store().await;
    let mut items = backlog(true);
    let _missing = items.remove(1);
    let paused = container.pause();
    let release = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        drop(paused);
    });
    let (returned, _) = apply_backlog(store, items, std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(30)).await;
    release.await.unwrap();
    let err = returned.expect_err("a failed worker must stop the node");
    assert!(err.to_string().contains("sequence gap"), "unexpected error: {err}");
}

// ---- Piece 2a: one worker over several domains' streams ---------------------

fn named(d: &str) -> altcanton_model::DomainId { altcanton_model::DomainId::new(d).unwrap() }

type Items = tokio_stream::wrappers::ReceiverStream<Result<Delivery, tonic::Status>>;

/// A stream of either shape, for a test that mixes a subscription with a channel.
type Boxed = std::pin::Pin<Box<dyn tokio_stream::Stream<Item = Result<Delivery, tonic::Status>> + Send>>;

/// Two domains' routes, each through its own in-memory sequencer's client, so a
/// response on one never reaches the other.
async fn two_routes() -> std::collections::BTreeMap<altcanton_model::DomainId,
    run::Route<altcanton_proto::SequencerClient<tonic::transport::Channel>>>
{
    let a = client::connect(start_sequencer().await).await.unwrap();
    let b = client::connect(start_sequencer().await).await.unwrap();
    std::collections::BTreeMap::from([
        (named("domain-a"), run::Route { mediator: "mediator-a".to_string(), orderer: a, topology_key: altcanton_validation::testing::topology_public(), signer: altcanton_validation::testing::signer("p1") }),
        (named("domain-b"), run::Route { mediator: "mediator-b".to_string(), orderer: b, topology_key: altcanton_validation::testing::topology_public(), signer: altcanton_validation::testing::signer("p1") }),
    ])
}

async fn wait_for_watermark(store: &ParticipantStore, domain: &altcanton_model::DomainId, seq: i64) {
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        while store.applied_seq(domain).await.unwrap() < seq {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }).await.expect("the watermark must reach its sequence");
}

/// **One worker applies both domains, each against its own watermark.** Both
/// authorities number from 0 and their deliveries interleave. Before piece 2a
/// the store's one watermark read domain B's sequence 0 as already applied once
/// A's was, and B's sequence 2 after A's 1 as a gap that stops the node.
#[tokio::test(flavor = "multi_thread")]
async fn two_domains_apply_through_one_worker() {
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let (a_tx, a_rx) = tokio::sync::mpsc::channel(16);
    let (b_tx, b_rx) = tokio::sync::mpsc::channel(16);
    let streams: Vec<(altcanton_model::DomainId, Items)> = vec![
        (named("domain-a"), tokio_stream::wrappers::ReceiverStream::new(a_rx)),
        (named("domain-b"), tokio_stream::wrappers::ReceiverStream::new(b_rx)),
    ];
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let topologies = alice_on_p1(&["domain-a", "domain-b"]);
    let apply = tokio::spawn(run::apply_stream(streams, store, "p1".to_string(), two_routes().await,
        vec![("counter".to_string(), COUNTER_WASM.into())], outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone()));

    for seq in 0..3u64 {
        b_tx.send(Ok(delivered_on("domain-b", seq, vec![], &format!("sig-b{seq}")))).await.unwrap();
        if seq < 2 {
            a_tx.send(Ok(delivered_on("domain-a", seq, vec![], &format!("sig-a{seq}")))).await.unwrap();
        }
    }
    wait_for_watermark(&reader, &named("domain-a"), 1).await;
    wait_for_watermark(&reader, &named("domain-b"), 2).await;
    assert_eq!(reader.last_signature(&named("domain-a")).await.unwrap().as_deref(), Some("sig-a1"));
    assert_eq!(reader.last_signature(&named("domain-b")).await.unwrap().as_deref(), Some("sig-b2"));
    assert!(!apply.is_finished(), "the node is still reading both domains");
    drop((a_tx, b_tx));
    let err = tokio::time::timeout(std::time::Duration::from_secs(60), apply).await.unwrap().unwrap().unwrap_err();
    let ended = err.downcast_ref::<run::SubscriptionEnded>().unwrap_or_else(|| panic!("not a clean end: {err}"));
    assert!(["domain-a", "domain-b"].contains(&ended.domain.as_str()), "{err}");
}

/// **One domain's stream ending stops the node, though the other is still
/// live.** Delivery is live-only, so a node that kept applying the other domain
/// would fall silently behind the one it stopped hearing.
#[tokio::test(flavor = "multi_thread")]
async fn one_domain_ending_stops_the_node() {
    let (_container, store) = start_store().await;
    let (a_tx, a_rx) = tokio::sync::mpsc::channel::<Result<Delivery, tonic::Status>>(16);
    let (b_tx, b_rx) = tokio::sync::mpsc::channel(16);
    let streams: Vec<(altcanton_model::DomainId, Items)> = vec![
        (named("domain-a"), tokio_stream::wrappers::ReceiverStream::new(a_rx)),
        (named("domain-b"), tokio_stream::wrappers::ReceiverStream::new(b_rx)),
    ];
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    drop(a_tx);
    let topologies = alice_on_p1(&["domain-a", "domain-b"]);
    let returned = tokio::time::timeout(std::time::Duration::from_secs(60), run::apply_stream(streams, store,
        "p1".to_string(), two_routes().await,
        vec![("counter".to_string(), COUNTER_WASM.into())], outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone())).await;
    let err = returned.expect("domain A ended, so the loop returns").unwrap_err();
    assert_eq!(err.downcast_ref::<run::SubscriptionEnded>(), Some(&run::SubscriptionEnded { domain: named("domain-a") }),
        "the node stops with an error naming the domain it stopped hearing (issue #61): {err}");
    drop(b_tx);
}

/// **A participant the synchronizer reaps for lag stops with an error** (issue #61).
/// Nothing reads p1's subscription at first, so HTTP/2 flow control stalls the
/// server's send, p1's channel at the sequencer fills, and the sequencer drops it
/// on a later submit: a real reap, through the real gRPC service. The stream then
/// ends cleanly once p1 reads what was already in flight. Before #61 the loop
/// returned `Ok(())` there, and the binary exited 0 like an orderly shutdown.
///
/// The watermark below the last sequence is the proof that p1 lost the ledger's
/// tail, so the stream's end was a reap and not the end of what was ordered.
#[tokio::test(flavor = "multi_thread")]
async fn a_participant_reaped_for_lag_stops_with_an_error() {
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    // No mediator, the one exception the harness's rule allows: p1 submits nothing,
    // and a mediator subscribed at a depth of 4 could be reaped by the same junk.
    let (addr, handle) = start_sequencer_holding(dom(), None, 4).await;
    let mut c = client::connect(addr.clone()).await.unwrap();
    let stream = run::subscribe(&mut c, "p1").await.unwrap();
    // 256 broadcasts of 64 KiB, 16 MiB: eight times the 2 MiB receive window hyper
    // gives a client's stream by default, plus the channel's 4. The independent
    // review measured the reap after 14 to 30 deliveries at 64 broadcasts. Without
    // a reap the stream never ends, and the test times out rather than passing.
    // Each is junk to p1, which skips it.
    const SUBMITS: u64 = 256;
    for _ in 0..SUBMITS {
        handle.submit("p2".into(), vec![Envelope::broadcast(vec![0xff; 64 * 1024])]).await.unwrap();
    }
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let responder = client::connect(addr).await.unwrap();
    let returned = tokio::time::timeout(std::time::Duration::from_secs(60), run::apply_stream(
        vec![(dom(), stream)], store, "p1".to_string(),
        run::default_route("mediator".to_string(), responder, altcanton_validation::testing::topology_public(),
            altcanton_validation::testing::signer("p1")),
        vec![("counter".to_string(), COUNTER_WASM.into())], outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        alice_on_p1(&["default"]))).await.expect("a reaped subscription's stream ends, so the loop returns");
    ended_cleanly(returned);
    let applied = reader.applied_seq(&dom()).await.unwrap();
    assert!((0..SUBMITS as i64 - 1).contains(&applied),
        "p1 applied what reached it before the reap, and lost the rest: watermark {applied}");
}

/// A stream on a domain the routes do not name is refused before anything is
/// read. Nothing would say where that domain's responses go, or whose verdicts
/// to honour.
#[tokio::test(flavor = "multi_thread")]
async fn a_stream_on_a_domain_with_no_route_is_refused() {
    let (_container, store) = start_store().await;
    let (_tx, rx) = tokio::sync::mpsc::channel::<Result<Delivery, tonic::Status>>(1);
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let topologies = alice_on_p1(&["domain-a", "domain-b"]);
    let err = run::apply_stream(vec![(named("domain-c"), tokio_stream::wrappers::ReceiverStream::new(rx))],
        store, "p1".to_string(), two_routes().await, vec![], outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone()).await.unwrap_err();
    assert!(err.to_string().contains("domain-c"), "{err}");
}

/// **A verdict is honoured only from the mediator of the domain that delivered
/// it**, and that is a safety check, not a label (`run::Route`). The sender on
/// the synchronizer's wire is whatever a submitter claims, so a forger on domain
/// B can send a verdict under domain A's mediator name. Honoured, it would
/// settle a request pending on B with a verdict B's mediator never reached.
///
/// The request is pending on B; the forged reject arrives on B under A's
/// mediator name, then B's own mediator approves. Only the approve may count.
#[tokio::test(flavor = "multi_thread")]
async fn a_verdict_under_another_domains_mediator_name_is_not_honoured() {
    use altcanton_proto::participant::submission_server::SubmissionServer;
    let (addr, handle) = start_sequencer_on(named("domain-b"), None).await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut inbox = handle.subscribe("mediator".to_string()).await;

    // Domain B is the real sequencer, and its mediator keeps the name the
    // helpers here read; domain A is idle, and exists so that its mediator's
    // name is a configured one.
    let mut b = client::connect(addr.clone()).await.unwrap();
    let b_stream = run::subscribe(&mut b, "p1").await.unwrap()
        .map(|item| item.map(Delivery::from));
    let (_a_tx, a_rx) = tokio::sync::mpsc::channel::<Result<Delivery, tonic::Status>>(1);
    let a_stream = tokio_stream::wrappers::ReceiverStream::new(a_rx);
    let streams: Vec<(altcanton_model::DomainId, Boxed)> = vec![
        (named("domain-a"), Box::pin(a_stream)),
        (named("domain-b"), Box::pin(b_stream)),
    ];
    let routes = std::collections::BTreeMap::from([
        (named("domain-a"), run::Route { mediator: "mediator-a".to_string(), orderer: b.clone(), topology_key: altcanton_validation::testing::topology_public(), signer: altcanton_validation::testing::signer("p1") }),
        (named("domain-b"), run::Route { mediator: "mediator".to_string(), orderer: b.clone(), topology_key: altcanton_validation::testing::topology_public(), signer: altcanton_validation::testing::signer("p1") }),
    ]);
    let (outcomes, _) = tokio::sync::broadcast::channel(altcanton_participant::run::QUEUE);
    let submission_outcomes = outcomes.subscribe();
    let topologies = alice_on_p1(&["domain-a", "domain-b"]);
    let _apply = tokio::spawn(run::apply_stream(streams, store, "p1".to_string(), routes, components.clone(), outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone()));
    let svc = altcanton_participant::submission::SubmissionService::new(
        "p1".to_string(),
        altcanton_participant::submission::one_route(named("domain-b"), "mediator".to_string(), b, altcanton_validation::testing::signer("p1")),
        reader.inner.clone(), components, submission_outcomes,
        topologies.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let svc_addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let mut client = altcanton_proto::participant::submission_client::SubmissionClient::connect(
        format!("http://{svc_addr}")).await.unwrap();

    let mut submitted = tokio::spawn(async move {
        client.submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec!["alice".into()],
            seed: vec![12u8; 32],
            commands: vec![create_counter("alice", 0)],
            user_id: String::new(),
        }).await
    });
    let response = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::select! {
            response = next_confirmation_response(&mut inbox) => response,
            ended = &mut submitted => panic!("the submission ended before it was answered: {ended:?}"),
        }
    }).await.expect("the participant answers its own request");
    assert!(response.views.iter().all(|v| v.approve), "{:?}", response.views);

    // The forgery: a reject carrying a reason, under domain A's mediator name, on B.
    let forged = Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        root_hash: response.root_hash,
        approve: false,
        reason: Some(altcanton_validation::ViewRejection::new(
            altcanton_validation::ReasonCode::Timeout, "forged")),
        counted: vec![],
        reject_view_hash: None,
    };
    // Signed by B's own topology key, so only the mediator name can refuse it.
    let mut forged = forged;
    altcanton_validation::signature::sign_verdict(&altcanton_validation::testing::topology_key(),
        &named("domain-b"), &mut forged);
    handle.submit("mediator-a".to_string(),
        vec![Envelope::to(vec!["p1".to_string()], encode_verdict_bytes(&forged))]).await.unwrap();

    // B's own mediator approves.
    let counted: Vec<CountedResponse> = response.views.iter().flat_map(|v| {
        v.parties.iter().map(move |p| CountedResponse { view_hash: v.view_hash, party: p.clone(),
            participant: "p1".into(), approve: true })
    }).collect();
    let honest = Verdict { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]), root_hash: response.root_hash, approve: true, reason: None, counted,
        reject_view_hash: None };
    let mut honest = honest;
    altcanton_validation::signature::sign_verdict(&altcanton_validation::testing::topology_key(),
        &named("domain-b"), &mut honest);
    handle.submit("mediator".to_string(),
        vec![Envelope::to(vec!["p1".to_string()], encode_verdict_bytes(&honest))]).await.unwrap();

    let resp = tokio::time::timeout(std::time::Duration::from_secs(60), submitted)
        .await.expect("the honest verdict settles it").unwrap().unwrap().into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "only domain B's mediator settles a request pending on B: {}", resp.reason);
}

/// **A stream pointed at another domain's synchronizer stops the node** (piece
/// 2a, Task 4). This participant's domain-B block names domain A's sequencer,
/// which stamps `domain-a` on what it delivers. Applied, A's sequences would move
/// B's watermark.
#[tokio::test(flavor = "multi_thread")]
async fn a_stream_delivering_another_domains_messages_stops_the_node() {
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let (addr, handle) = start_sequencer_on(named("domain-a"), None).await;
    let mut c = client::connect(addr).await.unwrap();
    let stream = run::subscribe(&mut c, "p1").await.unwrap()
        .map(|item| item.map(Delivery::from));
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let routes = std::collections::BTreeMap::from([(named("domain-b"),
        run::Route { mediator: "mediator".to_string(), orderer: c.clone(), topology_key: altcanton_validation::testing::topology_public(), signer: altcanton_validation::testing::signer("p1") })]);
    let topologies = alice_on_p1(&["domain-b"]);
    let apply = tokio::spawn(run::apply_stream(vec![(named("domain-b"), stream)], store,
        "p1".to_string(), routes,
        vec![("counter".to_string(), COUNTER_WASM.into())], outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone()));
    handle.submit("p2".to_string(), vec![]).await.unwrap();
    let err = tokio::time::timeout(std::time::Duration::from_secs(60), apply).await
        .expect("the node must stop").unwrap().unwrap_err().to_string();
    assert!(err.contains("domain-a") && err.contains("domain-b"), "{err}");
    assert_eq!(reader.applied_seq(&named("domain-b")).await.unwrap(), -1,
        "nothing from domain A may move domain B's watermark");
}

/// **Two domains end to end, through one worker and one submission service**
/// (piece 2a, Tasks 3 and 6, and the router). Each domain is its own sequencer
/// and mediator, with its own mediator name. The answer names the domain a
/// request ordered on, and a request naming a domain its input is not on moves
/// the input there first.
#[tokio::test(flavor = "multi_thread")]
async fn two_domains_route_each_request_and_move_its_inputs() {
    use altcanton_participant::submission::{SubmissionService, SubmitRoute};
    use altcanton_proto::participant::submission_server::SubmissionServer;
    use altcanton_proto::participant::{Outcome, SubmitCommandsRequest};
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (addr_a, _) = start_sequencer_on(named("domain-a"), Some("med-a")).await;
    let (addr_b, _) = start_sequencer_on(named("domain-b"), Some("med-b")).await;
    let mut a = client::connect(addr_a).await.unwrap();
    let mut b = client::connect(addr_b).await.unwrap();
    let sa = run::subscribe(&mut a, "p1").await.unwrap().map(|i| i.map(Delivery::from));
    let sb = run::subscribe(&mut b, "p1").await.unwrap().map(|i| i.map(Delivery::from));
    let streams: Vec<(altcanton_model::DomainId, Boxed)> =
        vec![(named("domain-a"), Box::pin(sa)), (named("domain-b"), Box::pin(sb))];
    let routes = std::collections::BTreeMap::from([
        (named("domain-a"), run::Route { mediator: "med-a".to_string(), orderer: a.clone(), topology_key: altcanton_validation::testing::topology_public(), signer: altcanton_validation::testing::signer("p1") }),
        (named("domain-b"), run::Route { mediator: "med-b".to_string(), orderer: b.clone(), topology_key: altcanton_validation::testing::topology_public(), signer: altcanton_validation::testing::signer("p1") }),
    ]);
    let submit_routes = std::collections::BTreeMap::from([
        (named("domain-a"), SubmitRoute { orderer: a, mediator: "med-a".to_string(),
            signer: altcanton_validation::testing::signer("p1") }),
        (named("domain-b"), SubmitRoute { orderer: b, mediator: "med-b".to_string(),
            signer: altcanton_validation::testing::signer("p1") }),
    ]);
    let (outcomes, _) = tokio::sync::broadcast::channel(altcanton_participant::run::QUEUE);
    let submission_outcomes = outcomes.subscribe();
    // bob sits on p1 on domain-b only, so a request acting for him on domain-a
    // passes the node-wide check and meets the per-domain one.
    let topologies = altcanton_participant::topology::Topologies::from_genesis([
        (named("domain-a"), altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(altcanton_model::Topology::parse("alice=p1").unwrap()))),
        (named("domain-b"), altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(altcanton_model::Topology::parse("alice=p1,bob=p1").unwrap()))),
    ]);
    let apply = tokio::spawn(run::apply_stream(streams, store, "p1".to_string(), routes, components.clone(), outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone()));
    // The routed domain's topology, not the node's hosting anywhere, decides
    // whom this node may act for there.
    let svc = SubmissionService::new("p1".to_string(),
        submit_routes, reader.inner.clone(), components, submission_outcomes,
        topologies.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let svc_addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let mut client = altcanton_proto::participant::submission_client::SubmissionClient::connect(
        format!("http://{svc_addr}")).await.unwrap();

    // Refused as the client's error, naming the domain. Without the check, the
    // confirmation request fails instead, as FAILED_PRECONDITION.
    let err = client.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: Some("domain-a".into()),
        act_as: vec!["bob".into()],
        seed: vec![9; 32],
        commands: vec![create_counter("bob", 0)],
        user_id: String::new(),
    }).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument, "{err}");
    assert!(err.message().contains("party bob on domain domain-a"), "{err}");

    let req = |domain: Option<&str>, seed: u8, command| SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: domain.map(String::from),
        act_as: vec!["alice".into()],
        seed: vec![seed; 32],
        commands: vec![command],
        user_id: String::new(),
    };

    // A create names its domain, and the answer names it back.
    let resp = client.submit_commands(req(Some("domain-a"), 1, create_counter("alice", 0)))
        .await.unwrap().into_inner();
    assert_eq!((resp.outcome, resp.domain.as_str()), (Outcome::Applied as i32, "domain-a"));
    assert_eq!(resp.sequence, 0);
    let id = active_contract_id(&reader, "counter", "Counter").await;

    // The router (G3): a request naming B while its input sits on A moves the
    // input to B first, then orders on B, under B's mediator. 2a refused it.
    let resp = client.submit_commands(req(Some("domain-b"), 3, exercise_increment(&id)))
        .await.unwrap().into_inner();
    assert_eq!((resp.outcome, resp.domain.as_str()), (Outcome::Applied as i32, "domain-b"), "{}", resp.reason);
    assert!(resp.sequence > 0, "the assignment was ordered on B before the exercise");
    let state = altcanton_view::reassignment_state(&reader, &altcanton_model::ContractId(id.clone()))
        .await.unwrap();
    assert_eq!((state.domain, state.counter), (Some(named("domain-b")), 1), "the input moved to B");

    // With two domains and no name, a create goes to the best admissible
    // domain (G4): priorities tie, so the domain id decides. 2a refused it.
    let resp = client.submit_commands(req(None, 2, create_counter("alice", 0))).await.unwrap().into_inner();
    assert_eq!((resp.outcome, resp.domain.as_str()), (Outcome::Applied as i32, "domain-a"));

    // A create on B is recorded on B.
    let resp = client.submit_commands(req(Some("domain-b"), 5, create_counter("alice", 7)))
        .await.unwrap().into_inner();
    assert_eq!((resp.outcome, resp.domain.as_str()), (Outcome::Applied as i32, "domain-b"));
    let domains = strings(&reader.inner,
        "SELECT VALUE domain FROM created WHERE array::len(<-consumes) = 0 ORDER BY domain").await;
    assert_eq!(domains, vec!["domain-a".to_string(), "domain-b".to_string(), "domain-b".to_string()]);
    assert!(!apply.is_finished());
}

/// Piece 3: alice on p1 at genesis, on every domain named. The apply loop folds
/// the store's own topology history on top, and here there is none.
fn alice_on_p1(domains: &[&str]) -> altcanton_participant::topology::Topologies {
    altcanton_participant::topology::Topologies::from_genesis(domains.iter().map(|d|
        (named(d), altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(altcanton_model::Topology::parse("alice=p1").unwrap())))))
}

/// Piece 5-2, check 0 (K10), in the apply loop. Two requests fail it, each for
/// one reason: p2 signs its own request and hosts no submitter, and p2 sends a
/// request p1's key signed. Each is refused under `submitter_authentication`,
/// and the third, p1's own, passes check 0 and is judged on what it carries.
///
/// **Every request names a submitter p1 hosts**, so p1 answers all three, and
/// the control is what proves check 0 is what refused the first two. The views
/// name a template no component provides, so the control's answer is some other
/// reject, which is all the control needs.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_failing_check_0_is_refused_before_it_is_interpreted() {
    use altcanton_validation::testing::member_key;
    let (addr, handle) = start_sequencer_without_mediator().await;
    let (_container, store) = start_store().await;
    let mut inbox = handle.subscribe("mediator".to_string()).await;
    let topo = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse("alice=p1,bob=p2").unwrap()));
    let topologies = altcanton_participant::topology::Topologies::from_genesis([(dom(), topo.clone())]);
    let mut c = client::connect(addr.clone()).await.unwrap();
    let stream = run::subscribe(&mut c, "p1").await.unwrap().map(|item| item.map(Delivery::from));
    let (outcomes, _) = tokio::sync::broadcast::channel(altcanton_participant::run::QUEUE);
    let _apply = tokio::spawn(run::apply_stream(vec![(dom(), Box::pin(stream) as Boxed)], store,
        "p1".to_string(),
        run::default_route("mediator".to_string(), c.clone(), altcanton_validation::testing::topology_public(),
            altcanton_validation::testing::signer("p1")),
        vec![], outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies));

    let mut roots = vec![];
    for (n, signer, sender) in [(1u8, "p2", "p2"), (2, "p1", "p2"), (3, "p1", "p1")] {
        let mut tx = a_create(&format!("c{n}"));
        tx.seed = Seed([n; 32]);
        let views = altcanton_validation::decompose(&tx, &altcanton_validation::ContractIndex::new()).unwrap();
        let (root, envelopes) = altcanton_participant::request::confirmation_request(&views, &tx.submitters, altcanton_chain::wall_clock_micros(),
            &topo, u64::MAX, "mediator", &dom(), &member_key(signer)).unwrap();
        handle.submit(sender.to_string(), envelopes).await.unwrap();
        roots.push(root);
    }
    let mut codes = vec![];
    for root in roots {
        let response = tokio::time::timeout(std::time::Duration::from_secs(60),
            next_confirmation_response(&mut inbox)).await.expect("p1 answers every request");
        assert_eq!(response.root_hash, root, "p1 answers in the order the requests were sequenced");
        assert!(response.views.iter().all(|v| !v.approve), "{:?}", response.views);
        codes.push(response.views[0].reason.as_ref().unwrap().code);
    }
    use altcanton_validation::ReasonCode::SubmitterAuthentication as Auth;
    assert_eq!(&codes[..2], &[Auth, Auth], "{codes:?}");
    assert_ne!(codes[2], Auth, "p1's own request passes check 0");
}

/// Piece 5-2 (K10, K11): a verdict or notice whose signature does not verify
/// against the domain's topology key is not the mediator's. A reject and a
/// notice signed by p2's member key, under the mediator's own name, are not
/// applied, and the client goes on waiting until the mediator's own approve
/// settles the request.
#[tokio::test(flavor = "multi_thread")]
async fn a_verdict_or_notice_whose_signature_fails_is_not_applied() {
    let (addr, handle) = start_sequencer_without_mediator().await;
    let (_container, store) = start_store().await;
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut inbox = handle.subscribe("mediator".to_string()).await;
    let (mut client, _apply) = start_participant(&addr, store, components).await;
    let mut submitted = tokio::spawn(async move {
        client.submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None, act_as: vec!["alice".into()], seed: vec![13u8; 32],
            commands: vec![create_counter("alice", 0)],
            user_id: String::new(),
        }).await
    });
    let response = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::select! {
            response = next_confirmation_response(&mut inbox) => response,
            ended = &mut submitted => panic!("the submission ended before it was answered: {ended:?}"),
        }
    }).await.expect("the participant answers its own request");
    assert!(response.views.iter().all(|v| v.approve), "{:?}", response.views);

    let mut forged = Verdict { signature: altcanton_model::Signature::unsigned(), root_hash: response.root_hash, approve: false,
        reason: Some(altcanton_validation::ViewRejection::new(
            altcanton_validation::ReasonCode::Timeout, "forged")),
        counted: vec![], reject_view_hash: None };
    altcanton_validation::signature::sign_verdict(&altcanton_validation::testing::member_key("p2"), &dom(),
        &mut forged);
    handle.submit("mediator".to_string(),
        vec![Envelope::to(vec!["p1".to_string()], encode_verdict_bytes(&forged))]).await.unwrap();
    // And a forged notice, which would answer the pending request `Skipped`.
    let mut notice = SettlementNotice { signature: altcanton_model::Signature::unsigned(), root_hash: response.root_hash, rejected: None };
    altcanton_validation::signature::sign_notice(&altcanton_validation::testing::member_key("p2"), &dom(),
        &mut notice);
    handle.submit("mediator".to_string(),
        vec![Envelope::broadcast(encode_settlement_notice_bytes(&notice))]).await.unwrap();

    let counted: Vec<CountedResponse> = response.views.iter().flat_map(|v| {
        v.parties.iter().map(move |p| CountedResponse { view_hash: v.view_hash, party: p.clone(),
            participant: "p1".into(), approve: true })
    }).collect();
    let mut honest = Verdict { signature: altcanton_model::Signature::unsigned(), root_hash: response.root_hash, approve: true, reason: None,
        counted, reject_view_hash: None };
    altcanton_validation::signature::sign_verdict(&altcanton_validation::testing::topology_key(), &dom(),
        &mut honest);
    handle.submit("mediator".to_string(),
        vec![Envelope::to(vec!["p1".to_string()], encode_verdict_bytes(&honest))]).await.unwrap();

    let resp = tokio::time::timeout(std::time::Duration::from_secs(60), submitted)
        .await.expect("the honest verdict settles it").unwrap().unwrap().into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "only the topology key's verdict settles the request: {}", resp.reason);
}

/// #306 A4a: once a rotation takes effect, a verdict and a notice for a later request are
/// the new topology key's. A reject and a notice under the genesis key are not applied, and
/// the new key's approve settles the request.
#[tokio::test(flavor = "multi_thread")]
async fn a_verdict_for_a_request_after_a_rotation_is_the_new_keys() {
    use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
    use altcanton_validation::testing::{member_key, topology_key};
    let (addr, handle) = start_sequencer_without_mediator().await;
    let (_container, store) = start_store().await;
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut inbox = handle.subscribe("mediator".to_string()).await;
    let (mut client, _apply) = start_participant(&addr, store, components).await;
    // The rotation, ordered before the request: the genesis key signs, the new key co-signs.
    let next = member_key("topology-2");
    let tx = TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::DomainKey { key: altcanton_validation::signature::public_key(&next) } };
    let mut rotation = altcanton_validation::topology::sign(&topology_key(), &dom(), tx.clone());
    rotation.co_signatures.push(altcanton_validation::topology::co_sign(&next, &dom(), &tx));
    handle.submit("synchronizer".to_string(), vec![Envelope::broadcast(
        altcanton_proto::topology::encode_topology_transaction_bytes(&rotation))]).await.unwrap();

    let mut submitted = tokio::spawn(async move {
        client.submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None, act_as: vec!["alice".into()], seed: vec![14u8; 32],
            commands: vec![create_counter("alice", 0)],
            user_id: String::new(),
        }).await
    });
    let response = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::select! {
            response = next_confirmation_response(&mut inbox) => response,
            ended = &mut submitted => panic!("the submission ended before it was answered: {ended:?}"),
        }
    }).await.expect("the participant answers its own request");

    let mut stale = Verdict { signature: altcanton_model::Signature::unsigned(), root_hash: response.root_hash,
        approve: false, reason: Some(altcanton_validation::ViewRejection::new(
            altcanton_validation::ReasonCode::Timeout, "under the retired key")),
        counted: vec![], reject_view_hash: None };
    altcanton_validation::signature::sign_verdict(&topology_key(), &dom(), &mut stale);
    handle.submit("mediator".to_string(),
        vec![Envelope::to(vec!["p1".to_string()], encode_verdict_bytes(&stale))]).await.unwrap();
    let mut notice = SettlementNotice { signature: altcanton_model::Signature::unsigned(),
        root_hash: response.root_hash, rejected: None };
    altcanton_validation::signature::sign_notice(&topology_key(), &dom(), &mut notice);
    handle.submit("mediator".to_string(),
        vec![Envelope::broadcast(encode_settlement_notice_bytes(&notice))]).await.unwrap();

    let counted: Vec<CountedResponse> = response.views.iter().flat_map(|v| {
        v.parties.iter().map(move |p| CountedResponse { view_hash: v.view_hash, party: p.clone(),
            participant: "p1".into(), approve: true })
    }).collect();
    let mut honest = Verdict { signature: altcanton_model::Signature::unsigned(), root_hash: response.root_hash,
        approve: true, reason: None, counted, reject_view_hash: None };
    altcanton_validation::signature::sign_verdict(&next, &dom(), &mut honest);
    handle.submit("mediator".to_string(),
        vec![Envelope::to(vec!["p1".to_string()], encode_verdict_bytes(&honest))]).await.unwrap();

    let resp = tokio::time::timeout(std::time::Duration::from_secs(60), submitted)
        .await.expect("the new key's verdict settles it").unwrap().unwrap().into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32,
        "only the rotated key's verdict settles the request: {}", resp.reason);
}

/// #306 A4a, the other side: a request ordered before a rotation keeps the old key for its
/// verdict, even when the verdict is ordered after the rotation took effect. The mediator
/// signs with the key in force at the request's sequence, so no verdict races a rotation.
#[tokio::test(flavor = "multi_thread")]
async fn a_verdict_for_a_request_before_a_rotation_stays_the_old_keys() {
    use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
    use altcanton_validation::testing::{member_key, topology_key};
    let (addr, handle) = start_sequencer_without_mediator().await;
    let (_container, store) = start_store().await;
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut inbox = handle.subscribe("mediator".to_string()).await;
    let (mut client, _apply) = start_participant(&addr, store, components).await;
    let mut submitted = tokio::spawn(async move {
        client.submit_commands(altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None, act_as: vec!["alice".into()], seed: vec![15u8; 32],
            commands: vec![create_counter("alice", 0)],
            user_id: String::new(),
        }).await
    });
    let response = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::select! {
            response = next_confirmation_response(&mut inbox) => response,
            ended = &mut submitted => panic!("the submission ended before it was answered: {ended:?}"),
        }
    }).await.expect("the participant answers its own request");
    // The rotation, ordered after the request and before its verdict.
    let next = member_key("topology-2");
    let tx = TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::DomainKey { key: altcanton_validation::signature::public_key(&next) } };
    let mut rotation = altcanton_validation::topology::sign(&topology_key(), &dom(), tx.clone());
    rotation.co_signatures.push(altcanton_validation::topology::co_sign(&next, &dom(), &tx));
    handle.submit("synchronizer".to_string(), vec![Envelope::broadcast(
        altcanton_proto::topology::encode_topology_transaction_bytes(&rotation))]).await.unwrap();

    let counted: Vec<CountedResponse> = response.views.iter().flat_map(|v| {
        v.parties.iter().map(move |p| CountedResponse { view_hash: v.view_hash, party: p.clone(),
            participant: "p1".into(), approve: true })
    }).collect();
    let mut honest = Verdict { signature: altcanton_model::Signature::unsigned(), root_hash: response.root_hash,
        approve: true, reason: None, counted, reject_view_hash: None };
    altcanton_validation::signature::sign_verdict(&topology_key(), &dom(), &mut honest);
    handle.submit("mediator".to_string(),
        vec![Envelope::to(vec!["p1".to_string()], encode_verdict_bytes(&honest))]).await.unwrap();

    let resp = tokio::time::timeout(std::time::Duration::from_secs(60), submitted)
        .await.expect("the old key's verdict settles a request ordered before the rotation")
        .unwrap().unwrap().into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32, "{}", resp.reason);
}

/// Code identity through p1's apply loop: p2 sends a request, as bob, creating a counter
/// alice owns under `built_with`, and p1 answers it. p1 loads `p1_components`, and the
/// topology hosts alice on p1 and bob on p2 with the vettings given. Returns p1's code
/// for the request's one view, `None` for an approval.
async fn p1_answers_a_create_vetted_as(built_with: &str, p1_components: &[&str], p1_vets: &[&str],
    p2_vets: &[&str]) -> Option<altcanton_validation::ReasonCode>
{
    use altcanton_execution::interp::Interpreter;
    use altcanton_validation::testing::member_key;
    let fixture = |name: &str| format!("../altcanton-execution/tests/fixtures/{name}.wasm");
    let package = |name: &str| altcanton_model::PackageId::of_bytes(&std::fs::read(fixture(name)).unwrap());
    let (addr, handle) = start_sequencer_without_mediator().await;
    let (_container, store) = start_store().await;
    let mut inbox = handle.subscribe("mediator".to_string()).await;
    let mut topo = altcanton_validation::testing::keyed(Topology::parse("alice=p1,bob=p2").unwrap());
    for (node, builds) in [("p1", p1_vets), ("p2", p2_vets)] {
        for b in builds { topo = topo.with_vetting(node, "counter", package(b), altcanton_execution::testing::fixture_version("counter"), altcanton_execution::testing::fixture_source("counter")); }
    }
    let topologies = altcanton_participant::topology::Topologies::from_genesis([(dom(), topo.clone())]);
    let mut c = client::connect(addr.clone()).await.unwrap();
    let stream = run::subscribe(&mut c, "p1").await.unwrap().map(|item| item.map(Delivery::from));
    let (outcomes, _) = tokio::sync::broadcast::channel(altcanton_participant::run::QUEUE);
    let components: Vec<(String, std::path::PathBuf)> = p1_components.iter().map(|b| ("counter".to_string(), fixture(b).into())).collect();
    let _apply = tokio::spawn(run::apply_stream(vec![(dom(), Box::pin(stream) as Boxed)], store,
        "p1".to_string(),
        run::default_route("mediator".to_string(), c.clone(), altcanton_validation::testing::topology_public(),
            altcanton_validation::testing::signer("p1")),
        components, outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies));

    // p2's submitter, interpreting under its own vetting of `built_with`. The interpreter
    // checks authorization as it goes (design 2026-12-04 A1), so it refuses bob's create of
    // alice's counter. The test builds it under alice and then names bob as the submitter,
    // which is the request a submitter that skips the check would send. No seed or contract
    // id depends on the submitters, so the tree is the one bob's interpreter would build.
    let ledger_time = altcanton_chain::wall_clock_micros();
    let p2 = Interpreter::new(vec![("counter".into(), fixture(built_with).into())]).unwrap()
        .with_packages([("counter".to_string(), package(built_with))].into())
        .with_ledger_time(ledger_time);
    let mut tx = p2.run_create_command(vec![PartyId("alice".into())], Seed([21; 32]), &CodeRef::new("counter", "Counter"),
        fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}).await.unwrap();
    tx.submitters = vec![PartyId("bob".into())];
    let views = altcanton_validation::decompose(&tx, &altcanton_validation::ContractIndex::new()).unwrap();
    let (root, envelopes) = altcanton_participant::request::confirmation_request(&views, &tx.submitters, ledger_time,
        &topo, u64::MAX, "mediator", &dom(), &member_key("p2")).unwrap();
    handle.submit("p2".to_string(), envelopes).await.unwrap();
    let response = tokio::time::timeout(std::time::Duration::from_secs(60),
        next_confirmation_response(&mut inbox)).await.expect("p1 answers the request");
    assert_eq!(response.root_hash, root);
    assert_eq!(response.views.len(), 1, "{:?}", response.views);
    response.views[0].reason.as_ref().map(|r| r.code)
}

/// Code identity C5 in the apply loop: p1 hosts alice, an informee of p2's create, and has
/// not vetted the counter, so it answers `unvetted_package`. With the vetting in place it
/// judges the request on what it carries: bob cannot create alice's counter alone.
#[tokio::test(flavor = "multi_thread")]
async fn the_apply_loop_rejects_a_package_its_own_parties_host_never_vetted() {
    use altcanton_validation::ReasonCode::{RootAuthorization, UnvettedPackage};
    assert_eq!(p1_answers_a_create_vetted_as("counter", &["counter"], &[], &["counter"]).await,
        Some(UnvettedPackage));
    assert_eq!(p1_answers_a_create_vetted_as("counter", &["counter"], &["counter"], &["counter"]).await,
        Some(RootAuthorization));
}

/// Code identity C4(b) in the apply loop: p1 loads both builds of the counter and vets both,
/// the checked one last; p2 vets only the unchecked one and creates under it. p1 re-derives
/// the create under **p2's** vettings, so it conforms. Resolving through p1's own vettings
/// would run the checked build, and resolving through none would leave two builds
/// undecided; either answers `conformance`.
#[tokio::test(flavor = "multi_thread")]
async fn the_apply_loop_resolves_a_create_through_its_senders_vettings() {
    use altcanton_validation::ReasonCode::RootAuthorization;
    assert_eq!(p1_answers_a_create_vetted_as("counter_unchecked", &["counter", "counter_unchecked"],
        &["counter_unchecked", "counter"], &["counter_unchecked"]).await, Some(RootAuthorization));
}

/// A gRPC domain whose clock reads the wall clock plus `offsets[n]` at its `n`th read, and
/// plus the last entry after: a domain's time that jumps between two reads of one request.
#[derive(Clone)]
struct JumpingClock {
    inner: altcanton_proto::SequencerClient<tonic::transport::Channel>,
    offsets: std::sync::Arc<Vec<i64>>,
    reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl altcanton_chain::Orderer for JumpingClock {
    fn order(&self, item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send {
        let inner = self.inner.clone();
        async move { altcanton_chain::Orderer::order(&inner, item).await }
    }
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        let n = self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let offset = *self.offsets.get(n).unwrap_or_else(|| self.offsets.last().expect("an offset"));
        std::future::ready(Ok(altcanton_chain::wall_clock_micros() + offset))
    }
}

/// `probes#Ticker.Stamp` submitted by p1, whose domain clock reads the wall clock plus
/// `offsets[n]` at its `n`th read: the outcome, the `seq` the stored `Ticker` holds, and the
/// wall clock before and after the `Stamp`.
async fn stamp_through(offsets: Vec<i64>) -> (i32, i64, i64, i64) {
    use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, ExerciseCommand,
        Outcome, SubmitCommandsRequest};
    use altcanton_proto::transaction as tx;
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("probes".to_string(), "../altcanton-execution/tests/fixtures/probes.wasm".into())];
    let clock = JumpingClock { inner: client::connect(addr.clone()).await.unwrap(),
        offsets: std::sync::Arc::new(offsets), reads: Default::default() };
    let responder = client::connect(addr.clone()).await.unwrap();
    let (mut client, _apply) = start_participant_with(&addr, store, components, responder, clock, false).await;
    let field = |k: &str, v: altcanton_model::Value| tx::FieldEntry { key: k.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) };
    let submit = |seed: u8, command: Command| SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: None,
        act_as: vec!["alice".into()], seed: vec![seed; 32], commands: vec![command], user_id: String::new() };

    let ticker = Command { kind: Some(Kind::Create(CreateCommand {
        code_ref: Some(tx::CodeRef { module: "probes".into(), name: "Ticker".into() }),
        arguments: Some(Arguments { fields: vec![field("owner", altcanton_model::Value::Party("alice".into())),
            field("seq", altcanton_model::Value::Int64(0))] }) })) };
    let resp = client.submit_commands(submit(1, ticker)).await.unwrap().into_inner();
    assert_eq!(resp.outcome, Outcome::Applied as i32, "{resp:?}");
    let target = active_contract_id(&reader, "probes", "Ticker").await;

    let before = altcanton_chain::wall_clock_micros();
    // `Timestamp::MAX`: a deadline nothing reaches.
    let stamp = Command { kind: Some(Kind::Exercise(ExerciseCommand { target, choice: "Stamp".into(),
        argument: Some(Arguments { fields: vec![field("deadline", altcanton_model::Value::Int64(8_210_266_876_799_999_999))] }),
        code_ref: None, interface: None })) };
    let resp = client.submit_commands(submit(2, stamp)).await.unwrap().into_inner();
    let after = altcanton_chain::wall_clock_micros();
    let seqs = strings(&reader.inner, "SELECT VALUE <string> create_arguments.seq FROM created \
        WHERE template_module = 'probes' AND create_arguments.seq != 0").await;
    let read = seqs.first().map_or(0, |s| s.parse().unwrap());
    (resp.outcome, read, before, after)
}

/// The ledger time design, T2, through the whole loop. `probes#Ticker.Stamp` creates a
/// `Ticker` whose `seq` is the ledger time its body reads. p1 prepares at its domain's time,
/// and its own apply loop re-runs the body at the time the envelope carries, so the request
/// is applied only if both runs read one time, and the stored `seq` is that time.
///
/// **This is what catches a confirmer that re-runs with no ledger time**: the probe traps
/// there, check 3 rejects the view as `conformance`, and the request comes back rejected.
#[tokio::test(flavor = "multi_thread")]
async fn a_contract_reads_the_ledger_time_its_submitter_chose() {
    let (outcome, read, before, after) = stamp_through(vec![0]).await;
    assert_eq!(outcome, altcanton_proto::participant::Outcome::Applied as i32);
    assert!((before..=after).contains(&read), "the ledger time {read} is the domain's time, \
        between {before} and {after}");
}

/// The domain's clock reads 40 s behind for the `Stamp`'s provisional read and on time for
/// its settling read, so p1 interprets it twice. The request it orders must be the second
/// interpretation, under the time it carries: a transaction kept from the first run would
/// hold a `seq` 40 s behind its ledger time, which no confirmer reproduces.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_settled_at_the_domains_time_carries_the_run_at_that_time() {
    // The `Ticker`'s create reads twice; the `Stamp`'s provisional read is the third.
    let (outcome, read, before, after) = stamp_through(vec![0, 0, -40_000_000, 0]).await;
    assert_eq!(outcome, altcanton_proto::participant::Outcome::Applied as i32);
    assert!((before..=after).contains(&read), "the ledger time {read} is the settled one, \
        between {before} and {after}");
}

/// The synchronizer's client for this node's client requests, as the ledger time design's
/// T4b tests need it. Its domain time reads `behind` µs behind the wall clock, so a
/// request's `max_record_time` lies `60 s - behind` from now. Its first `order` fails as a
/// timed-out call does, with nothing to say whether the item landed: after handing the
/// item on when `lands`, without it when not. Every later `order` goes through.
#[derive(Clone)]
struct LostAnswer {
    inner: altcanton_proto::SequencerClient<tonic::transport::Channel>,
    behind: i64,
    lands: bool,
    failed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl altcanton_chain::Orderer for LostAnswer {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros() - self.behind))
    }

    fn order(&self, item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        let this = self.clone();
        async move {
            if this.failed.swap(true, std::sync::atomic::Ordering::SeqCst) {
                return altcanton_chain::Orderer::order(&this.inner, item).await;
            }
            if this.lands {
                altcanton_chain::Orderer::order(&this.inner, item).await?;
            }
            Err(altcanton_chain::OrderError::Rpc(tonic::Status::deadline_exceeded("the order call timed out")))
        }
    }
}

/// p1 against a sequencer with no mediator, its client requests ordered through
/// [`LostAnswer`]. Returns the client, a reader of p1's store, and the sequencer's handle.
async fn start_losing_answers(behind: i64, lands: bool) -> (
    altcanton_proto::participant::submission_client::SubmissionClient<tonic::transport::Channel>,
    ParticipantStore, SequencerHandle, TestServer,
    tokio::task::JoinHandle<Result<(), Box<dyn std::error::Error + Send + Sync>>>,
) {
    let (addr, handle) = start_sequencer_without_mediator().await;
    let (server, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let submitter = LostAnswer { inner: client::connect(addr.clone()).await.unwrap(), behind, lands,
        failed: Default::default() };
    let responder = client::connect(addr.clone()).await.unwrap();
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (client, apply) = start_participant_with(&addr, store, components, responder, submitter, false).await;
    (client, reader, handle, server, apply)
}

/// Waits until p1 has applied through `seq`.
async fn applied_through(reader: &ParticipantStore, seq: i64) {
    for _ in 0..500 {
        if reader.applied_seq(&dom()).await.unwrap() >= seq { return; }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("p1 never applied through {seq}");
}

/// Orders an empty item from another member, which moves p1's watermark, and its
/// record time, to the sequencer's clock now.
async fn advance_the_domain(handle: &SequencerHandle) -> u64 {
    handle.order(altcanton_chain::OrderItem { sender: "rival".into(), envelopes: vec![],
        nullifiers: vec![], release: None, max_record_time: None }).await.unwrap()
}

/// Resends `command_id` until the dropped guard of the last submission has written its
/// record, which it does on a spawned task, and returns the first other answer.
async fn resend_once_settled(
    client: &mut altcanton_proto::participant::submission_client::SubmissionClient<tonic::transport::Channel>,
    command_id: &str,
) -> tonic::Status {
    for _ in 0..200 {
        let e = client.submit_commands(create_request(command_id)).await.unwrap_err();
        if !e.message().contains("already in flight") { return e; }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("command {command_id} stayed in flight");
}

fn create_request(command_id: &str) -> altcanton_proto::participant::SubmitCommandsRequest {
    altcanton_proto::participant::SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: command_id.into(), domain: None, act_as: vec!["alice".into()],
        seed: vec![3u8; 32], commands: vec![create_counter("alice", 0)],
        user_id: String::new(),
    }
}

/// The ledger time design, T4b. An order call times out before its request reaches the
/// sequencer, so the change stays refused: the request may have landed. Once p1 has
/// applied a sequence stamped after the request's `max_record_time`, it cannot have, and
/// the same command goes through to the sequencer again. Its domain time still reads 70 s
/// behind, so the sequencer refuses it as too late, which is the measurement: a change
/// still held would be refused as a duplicate before it was ordered.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_never_landed_frees_its_change_once_the_domain_passes_its_maximum() {
    let (mut client, reader, handle, _server, _apply) = start_losing_answers(70_000_000, false).await;
    // A first sequence, so that the record is written on a domain p1 has applied on.
    applied_through(&reader, advance_the_domain(&handle).await as i64).await;
    let first = client.submit_commands(create_request("lost")).await.unwrap_err();
    assert_eq!(first.code(), tonic::Code::Unavailable, "{}", first.message());
    let held = resend_once_settled(&mut client, "lost").await;
    assert_eq!(held.code(), tonic::Code::AlreadyExists, "{}", held.message());

    let seq = advance_the_domain(&handle).await;
    applied_through(&reader, seq as i64).await;
    let again = client.submit_commands(create_request("lost")).await.unwrap_err();
    assert_eq!(again.code(), tonic::Code::Aborted, "{}", again.message());
    assert!(again.message().contains("not sequenced in time"), "{}", again.message());
}

/// The control. The same lost answer, but the request did land: p1's apply loop saw it
/// sequenced, so however far the domain moves past its `max_record_time` the change stays
/// refused, because only the request's verdict, which no mediator here gives, could say
/// what became of it. Its domain time reads 58 s behind, so the request is in time when
/// ordered and passed two seconds later. One sequence before it, in both tests, puts the
/// record on a domain p1 has applied on, which settlement needs.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_landed_keeps_its_change_however_far_the_domain_moves() {
    let (mut client, reader, handle, _server, _apply) = start_losing_answers(58_000_000, true).await;
    applied_through(&reader, advance_the_domain(&handle).await as i64).await;
    let first = client.submit_commands(create_request("landed")).await.unwrap_err();
    assert_eq!(first.code(), tonic::Code::Unavailable, "{}", first.message());
    applied_through(&reader, 1).await;

    tokio::time::sleep(std::time::Duration::from_millis(2_500)).await;
    let seq = advance_the_domain(&handle).await;
    applied_through(&reader, seq as i64).await;
    // Bounded: a change wrongly freed is ordered in time again, and waits for ever on a
    // verdict no mediator here gives (found by independent review).
    let held = tokio::time::timeout(std::time::Duration::from_secs(30),
        resend_once_settled(&mut client, "landed")).await
        .expect("the resend was ordered: the change was freed");
    assert_eq!(held.code(), tonic::Code::AlreadyExists, "{}", held.message());
}
