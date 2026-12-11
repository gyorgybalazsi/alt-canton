//! #254 end to end (design section 10): two participants on one in-process gRPC
//! synchronizer exchange ACS commitments every second, and alice-node prunes. Its genesis
//! sets a 1 s reconciliation interval and a 2 s ledger time tolerance, so an update becomes
//! safe once 4 s of record time pass it. A third participant, carol-node, is in the
//! topology and never runs: alice shares a token with carol, so alice-node owes carol-node
//! commitments that are never answered, and the prune waits for carol-node until it is put
//! on the no-wait list. Needs the `surreal` program and the WASM fixtures; run with
//! `-- --test-threads=1`. The deduplication window is 1 s, so a submitted command stops
//! bounding the prune 1 s after it.

use altcanton_chain::Delivery;
use altcanton_model::{DomainId, Topology};
use altcanton_participant::client;
use altcanton_participant::pruning::PruningApi;
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::Topologies;
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, ExerciseCommand, Outcome,
    SubmitCommandsRequest};
use altcanton_proto::pruning::get_safe_pruning_offset_response::Response as Safe;
use altcanton_proto::pruning::pruning_service_client::PruningServiceClient;
use altcanton_proto::pruning::pruning_service_server::PruningServiceServer;
use altcanton_proto::pruning as pb;
use altcanton_proto::transaction as tx;
use altcanton_proto::SequencerServer;
use altcanton_store::testing::{count, TestServer};
use altcanton_store::StoreConfig;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_validation::commitment::PeriodState;
use altcanton_view::commitment::load_commitments;
use altcanton_view::reads::{self, EventFormat};
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::{Channel, Server};

const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";
const TOKEN_WASM: &str = "../altcanton-execution/tests/fixtures/token.wasm";
const MEDIATOR: &str = "med";
const SEC: i64 = 1_000_000;

fn dom() -> DomainId { DomainId::default_domain() }

fn genesis() -> Topology {
    altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(
        Topology::parse("alice=alice-node,bob=bob-node,carol=carol-node").unwrap()))
        .with_domain_parameters(2 * SEC, 1)
}

async fn start_domain(map: &Topology) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn_on(dom(), MEDIATOR, 1024);
    let cfg = MediatorConfig {
        mediator: MEDIATOR.to_string(),
        parties: map.clone().into(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: None,
        domain: dom(),
        signers: altcanton_validation::testing::topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe(MEDIATOR.to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    tokio::spawn(Server::builder().add_service(SequencerServer::new(SequencerService::new(handle)))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    format!("http://{addr}")
}

struct Node {
    store: ParticipantStore,
    submit: SubmissionClient<Channel>,
    /// Its pruning service, served with the apply worker's commitment step.
    pruning: PruningServiceClient<Channel>,
}

async fn start_node(node: &str, addr: &str, store_cfg: &StoreConfig, map: &Topology) -> Node {
    let store = ParticipantStore::connect(node, store_cfg).await.unwrap();
    store.bootstrap().await.unwrap();
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let mut c = client::connect(addr.to_string()).await.unwrap();
    let stream = run::subscribe(&mut c, node).await.unwrap().map(|i| i.map(Delivery::from));
    let routes = BTreeMap::from([(dom(), Route { mediator: MEDIATOR.to_string(), orderer: c.clone(),
        topology_key: altcanton_validation::testing::topology_public(),
        signer: altcanton_validation::testing::signer(node) })]);
    let submit_routes = BTreeMap::from([(dom(), SubmitRoute { orderer: c, mediator: MEDIATOR.to_string(),
        signer: altcanton_validation::testing::signer(node) })]);
    let topologies = Topologies::from_genesis([(dom(), map.clone())]);
    let components: Vec<(String, std::path::PathBuf)> = [("counter", COUNTER_WASM), ("token", TOKEN_WASM)]
        .iter().map(|(m, p)| (m.to_string(), p.into())).collect();
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let submission_outcomes = outcomes.subscribe();
    let (control, steps) = tokio::sync::mpsc::channel(1);
    tokio::spawn(run::apply_stream_controlled(vec![(dom(), stream)], store, node.to_string(), routes,
        components.clone(), outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies.clone(), None,
        Some(steps)));
    let pruning = PruningApi::new(ParticipantStore { inner: reader.inner.clone(), node: node.to_string() },
        topologies.clone()).with_control(control).with_batch_size(3).with_dedup_window(Duration::from_secs(1));
    let svc = SubmissionService::new(node.to_string(), submit_routes, reader.inner.clone(), components,
        submission_outcomes, topologies);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let svc_addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .add_service(PruningServiceServer::new(pruning))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let url = format!("http://{svc_addr}");
    Node { store: reader, submit: SubmissionClient::connect(url.clone()).await.unwrap(),
        pruning: PruningServiceClient::connect(url).await.unwrap() }
}

fn party(p: &str) -> altcanton_model::Value { altcanton_model::Value::Party(p.into()) }

fn entry(key: &str, v: altcanton_model::Value) -> tx::FieldEntry {
    tx::FieldEntry { key: key.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) }
}

async fn submit(client: &mut SubmissionClient<Channel>, seed: u8, command: Kind)
    -> altcanton_proto::participant::SubmitCommandsResponse
{
    let r = client.submit_commands(SubmitCommandsRequest {
        command_id: altcanton_participant::dedup::fresh_command_id(),
        user_id: String::new(),
        disclosed_contracts: vec![],
        domain: None,
        act_as: vec!["alice".into()],
        seed: vec![seed; 32],
        commands: vec![Command { kind: Some(command) }],
    }).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    r
}

fn create(module: &str, name: &str, fields: Vec<tx::FieldEntry>) -> Kind {
    Kind::Create(CreateCommand { code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
        arguments: Some(Arguments { fields }) })
}

/// alice-node's counter created at `offset`.
async fn counter_at(store: &ParticipantStore, offset: i64) -> String {
    altcanton_store::testing::strings(&store.inner, &format!(
        "SELECT VALUE contract_id FROM created WHERE template_name = 'Counter' AND ledger_offset = {offset}")).await
        .pop().expect("a counter at that offset")
}

/// alice's counter, incremented every 300 ms: each increment archives one counter and
/// creates the next, so the history fills with trees a prune can remove, and the grid ticks.
fn drive(mut client: SubmissionClient<Channel>, store: ParticipantStore, rounds: u8) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let r = submit(&mut client, 200, create("counter", "Counter",
            vec![entry("owner", party("alice")), entry("count", altcanton_model::Value::Int64(0))])).await;
        let mut cid = counter_at(&store, r.ledger_offset).await;
        for i in 0..rounds {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let r = submit(&mut client, i, Kind::Exercise(ExerciseCommand { target: cid.clone(),
                choice: "Increment".into(), argument: Some(Arguments { fields: vec![] }), code_ref: None, interface: None })).await;
            cid = counter_at(&store, r.ledger_offset).await;
        }
    })
}

async fn periods(store: &ParticipantStore, peer: &str) -> Vec<(i64, PeriodState)> {
    load_commitments(&store.inner, &dom()).await.unwrap().periods.get(peer)
        .map(|ps| ps.iter().map(|p| (p.to_inclusive, p.state)).collect()).unwrap_or_default()
}

async fn acs(store: &ParticipantStore, at: i64) -> Vec<String> {
    let format = EventFormat::wildcard_for([altcanton_model::PartyId("alice".into())]);
    let (mut v, mut after) = (Vec::new(), None);
    loop {
        let (page, next) = reads::active_contracts(store, at, &format, after.as_ref(), 100).await.unwrap();
        v.extend(page.into_iter().map(|c| c.created_event.contract_id.0));
        match next { Some(n) => after = Some(n), None => break }
    }
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn a_participant_prunes_after_its_peers_commitments_match() {
    let server = TestServer::start().await;
    let map = genesis();
    let addr = start_domain(&map).await;
    let mut alice = start_node("alice-node", &addr, &server.database("alice").await, &map).await;
    let bob = start_node("bob-node", &addr, &server.database("bob").await, &map).await;
    // A token for bob and one for carol: alice-node owes both nodes commitments.
    for (seed, owner) in [(1, "bob"), (2, "carol")] {
        submit(&mut alice.submit, seed, create("token", "Token", vec![entry("issuer", party("alice")),
            entry("owner", party(owner)), entry("amount", altcanton_model::Value::Int64(5))])).await;
    }
    drive(alice.submit.clone(), ParticipantStore { inner: alice.store.inner.clone(), node: "alice-node".into() }, 30)
        .await.unwrap();
    // Let the record time pass the ledger time bound, with ticks for the commitments.
    let ticker = drive(alice.submit.clone(), ParticipantStore { inner: alice.store.inner.clone(),
        node: "alice-node".into() }, 40);
    let mut matched = Vec::new();
    for _ in 0..100 {
        matched = periods(&alice.store, "bob-node").await;
        if matched.iter().any(|(_, s)| *s == PeriodState::Matched) { break; }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(matched.iter().any(|(_, s)| *s == PeriodState::Matched), "{matched:?}");

    // carol-node never answers, so the gate waits for it from the token's period on.
    let end = alice.store.ledger_end().await.unwrap();
    let safe = |before: i64| pb::GetSafePruningOffsetRequest { before_or_at: i64::MAX, ledger_end: before,
        counter_participants_commitments_state: None };
    // Only bob's token, at offset 1, precedes carol-node's first period.
    let blocked = alice.pruning.get_safe_pruning_offset(safe(end)).await.unwrap().into_inner().response;
    assert!(matches!(blocked, Some(Safe::SafePruningOffset(1)) | Some(Safe::NoSafePruningOffset(_))), "{blocked:?}");
    let refused = alice.pruning.prune(pb::PruneRequest { prune_up_to: 3, counter_participants_commitments_state: None })
        .await.unwrap_err();
    assert_eq!(refused.metadata().get("bound").unwrap().to_str().unwrap(), "acs_commitments", "{refused:?}");
    alice.pruning.set_no_wait_commitments_from(pb::SetNoWaitCommitmentsFromRequest {
        counter_participant_ids: vec!["carol-node".into()], synchronizer_ids: vec![dom().to_string()] }).await.unwrap();

    // Now bob-node's matched periods allow a prune.
    let mut offset = None;
    for _ in 0..100 {
        let end = alice.store.ledger_end().await.unwrap();
        if let Some(Safe::SafePruningOffset(o)) = alice.pruning.get_safe_pruning_offset(safe(end)).await.unwrap()
            .into_inner().response && o >= 10
        {
            offset = Some(o);
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let offset = offset.expect("no safe offset past 10 within 20 s");
    let before = acs(&alice.store, offset).await;
    let trees_before = count(&alice.store.inner, &format!("SELECT id FROM transaction WHERE ledger_offset <= {offset}")).await;
    // T_d(offset), read before the prune deletes the update that carries it.
    let t_d = altcanton_store::testing::query(&alice.store.inner, &format!(
        "RETURN (SELECT VALUE record_time FROM transaction WHERE ledger_offset <= {offset} \
         ORDER BY ledger_offset DESC LIMIT 1)[0]")).await;
    let surrealdb::types::Value::Number(surrealdb::types::Number::Int(t_d)) = t_d else { panic!("{t_d:?}") };
    let ends = |ps: &[(i64, PeriodState)]| ps.iter().map(|(to, _)| *to).min();
    assert!(ends(&periods(&alice.store, "carol-node").await).is_some_and(|e| e <= t_d), "nothing to drop");
    alice.pruning.prune(pb::PruneRequest { prune_up_to: offset, counter_participants_commitments_state: None })
        .await.unwrap();
    let marks = altcanton_view::prune::marks(&alice.store).await.unwrap();
    assert_eq!((marks.started, marks.done), (offset, offset));
    let trees_after = count(&alice.store.inner, &format!("SELECT id FROM transaction WHERE ledger_offset <= {offset}")).await;
    // The two token trees and the live counter's tree stay; every increment before it goes.
    assert!(trees_after < trees_before && trees_after <= 3, "{trees_before} -> {trees_after}");
    assert_eq!(acs(&alice.store, offset).await, before, "the prune changed the ACS at its own offset");

    // The commitment step: no period and no received commitment ends at or before T_d, the
    // outstanding ones for carol-node included, and the worker's later saves, a few
    // checkpoints on, do not bring one back.
    tokio::time::sleep(Duration::from_secs(3)).await;
    for peer in ["bob-node", "carol-node"] {
        let ps = periods(&alice.store, peer).await;
        assert!(ends(&ps).is_none_or(|e| e > t_d), "{peer}: {ps:?} after pruning to {t_d}");
    }
    let received = altcanton_view::commitment::received(&alice.store.inner, &dom()).await.unwrap();
    assert!(received.iter().all(|(_, _, to, _)| *to > t_d), "{received:?}");
    let first_received = received.iter().map(|(_, _, to, _)| *to).min();
    // Later commitments keep matching: the prune changed nothing either node shares.
    for _ in 0..50 {
        let now = periods(&alice.store, "bob-node").await;
        if now.iter().any(|(to, s)| *s == PeriodState::Matched && Some(*to) > first_received) { break; }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    ticker.abort();
    let now = periods(&alice.store, "bob-node").await;
    assert!(!now.iter().any(|(_, s)| *s == PeriodState::Mismatched), "{now:?}");
    let bob_view = periods(&bob.store, "alice-node").await;
    assert!(!bob_view.iter().any(|(_, s)| *s == PeriodState::Mismatched), "{bob_view:?}");
}
