//! The ACS commitments design, ACS-2, end to end: two participants on one
//! in-process gRPC synchronizer whose genesis sets a 1 s reconciliation
//! interval, so the grid ticks fast. A driver orders a contract only alice
//! holds every 300 ms, so ticks arrive on an otherwise quiet domain, and it
//! enters no digest the two share. Needs the `surreal` program and the WASM
//! fixtures; run with `-- --test-threads=1`.
//!
//! The tests read the outcome from each store's periods, not from the log,
//! so they need no global subscriber.

use altcanton_chain::Delivery;
use altcanton_model::{DomainId, Topology};
use altcanton_participant::client;
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::Topologies;
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, Outcome,
    SubmitCommandsRequest};
use altcanton_proto::transaction as tx;
use altcanton_proto::SequencerServer;
use altcanton_store::testing::TestServer;
use altcanton_store::StoreConfig;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_validation::commitment::PeriodState;
use altcanton_view::commitment::load_commitments;
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::{Channel, Server};

const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";
const DISCLOSURE_WASM: &str = "../altcanton-execution/tests/fixtures/disclosure.wasm";
const TOKEN_WASM: &str = "../altcanton-execution/tests/fixtures/token.wasm";
const MEDIATOR: &str = "med";

fn dom() -> DomainId { DomainId::default_domain() }

fn genesis() -> Topology {
    altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(
        Topology::parse("alice=alice-node,bob=bob-node").unwrap()))
        .with_reconciliation_interval(1)
}

/// The domain: a sequencer and its mediator. Returns its address.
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

/// One participant on the domain, loading `modules`. Returns a reader of its
/// store and a client of its submission service.
async fn start_node(node: &str, addr: &str, store_cfg: &StoreConfig, map: &Topology, modules: &[(&str, &str)])
    -> (ParticipantStore, SubmissionClient<Channel>)
{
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
    let components: Vec<(String, std::path::PathBuf)> = modules.iter()
        .map(|(m, p)| (m.to_string(), p.into())).collect();
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let submission_outcomes = outcomes.subscribe();
    tokio::spawn(run::apply_stream(vec![(dom(), stream)], store, node.to_string(), routes,
        components.clone(), outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies.clone()));
    let svc = SubmissionService::new(node.to_string(), submit_routes, reader.inner.clone(), components,
        submission_outcomes, topologies);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let svc_addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    (reader, SubmissionClient::connect(format!("http://{svc_addr}")).await.unwrap())
}

fn party(p: &str) -> altcanton_model::Value { altcanton_model::Value::Party(p.into()) }

fn entry(key: &str, v: altcanton_model::Value) -> tx::FieldEntry {
    tx::FieldEntry { key: key.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) }
}

async fn create(client: &mut SubmissionClient<Channel>, seed: u8, module: &str, name: &str,
    fields: Vec<tx::FieldEntry>) -> altcanton_proto::participant::SubmitCommandsResponse
{
    client.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: None,
        act_as: vec!["alice".into()],
        seed: vec![seed; 32],
        commands: vec![Command { kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
            arguments: Some(Arguments { fields }),
        })) }],
        user_id: String::new(),
    }).await.unwrap().into_inner()
}

/// A token alice issues to bob: both hold it, and both nodes load `token`.
async fn shared_token(client: &mut SubmissionClient<Channel>) {
    let r = create(client, 1, "token", "Token", vec![entry("issuer", party("alice")),
        entry("owner", party("bob")), entry("amount", altcanton_model::Value::Int64(5))]).await;
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
}

/// Order a contract only alice holds every 300 ms, so the grid keeps ticking.
fn drive(mut client: SubmissionClient<Channel>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        for i in 0u8..=u8::MAX {
            let _ = create(&mut client, 100u8.wrapping_add(i), "counter", "Counter",
                vec![entry("owner", party("alice")), entry("count", altcanton_model::Value::Int64(i as i64))]).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    })
}

/// The states of `node`'s periods for `peer`, polled until `done` holds them
/// or 20 s pass.
async fn wait_for(store: &ParticipantStore, peer: &str, done: impl Fn(&[PeriodState]) -> bool)
    -> Vec<PeriodState>
{
    let mut last = Vec::new();
    for _ in 0..100 {
        let stored = load_commitments(&store.inner, &dom()).await.unwrap();
        last = stored.periods.get(peer).map(|ps| ps.iter().map(|p| p.state).collect()).unwrap_or_default();
        if done(&last) { return last; }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    last
}

/// Section 7's first test: two participants sharing a contract each report
/// the other's commitment matched, and neither reports a mismatch.
#[tokio::test(flavor = "multi_thread")]
async fn two_participants_sharing_a_contract_match() {
    let server = TestServer::start().await;
    let map = genesis();
    let addr = start_domain(&map).await;
    let all = [("counter", COUNTER_WASM), ("token", TOKEN_WASM)];
    let (alice, mut client) = start_node("alice-node", &addr, &server.database("alice").await, &map, &all).await;
    let (bob, _) = start_node("bob-node", &addr, &server.database("bob").await, &map, &all).await;
    shared_token(&mut client).await;
    let driver = drive(client);
    let matched = |s: &[PeriodState]| s.contains(&PeriodState::Matched);
    let a = wait_for(&alice, "bob-node", matched).await;
    let b = wait_for(&bob, "alice-node", matched).await;
    driver.abort();
    assert!(a.contains(&PeriodState::Matched), "alice-node's periods for bob-node: {a:?}");
    assert!(b.contains(&PeriodState::Matched), "bob-node's periods for alice-node: {b:?}");
    assert!(!a.contains(&PeriodState::Mismatched) && !b.contains(&PeriodState::Mismatched), "{a:?} {b:?}");
    // The commitments that matched are kept as evidence.
    assert!(!altcanton_view::commitment::received(&alice.inner, &dom()).await.unwrap().is_empty());
    // S2 on a live store: a restart now finds the stored digests to be the
    // ones the active contracts produce, with a shared contract among them.
    // The nodes still run, so let the driver's last command settle first.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let topologies = Topologies::from_genesis([(dom(), map.clone())]);
    let domains = std::collections::BTreeSet::from([dom()]);
    for (store, node) in [(&alice, "alice-node"), (&bob, "bob-node")] {
        let stored = load_commitments(&store.inner, &dom()).await.unwrap();
        assert!(!stored.parties.is_empty() && stored.pending_seq.is_none(), "{node}: {stored:?}");
        let again = altcanton_participant::commitment::Commitments::load(store, node, &domains, &topologies)
            .await.unwrap();
        assert!(again.inconsistent.is_empty(), "{node}'s stored digests differ from its contracts");
    }
}

/// Section 7's detection test, and the one that must fail if detection
/// breaks: bob-node loads no `disclosure`, so it discards a view alice-node
/// commits (the design's "a host that discards a view"). Both still share the
/// token, so both digests are non-empty and differ, and each side reports the
/// mismatch.
#[tokio::test(flavor = "multi_thread")]
async fn a_contract_one_side_discarded_is_a_mismatch_on_both_sides() {
    let server = TestServer::start().await;
    let map = genesis();
    let addr = start_domain(&map).await;
    let (alice, mut client) = start_node("alice-node", &addr, &server.database("alice").await, &map,
        &[("counter", COUNTER_WASM), ("token", TOKEN_WASM), ("disclosure", DISCLOSURE_WASM)]).await;
    let (bob, _) = start_node("bob-node", &addr, &server.database("bob").await, &map,
        &[("counter", COUNTER_WASM), ("token", TOKEN_WASM)]).await;
    shared_token(&mut client).await;
    let r = create(&mut client, 2, "disclosure", "Shared", vec![entry("owner", party("alice")),
        entry("watcher", party("bob")), entry("amount", altcanton_model::Value::Int64(5))]).await;
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let driver = drive(client);
    let mismatched = |s: &[PeriodState]| s.contains(&PeriodState::Mismatched);
    let a = wait_for(&alice, "bob-node", mismatched).await;
    let b = wait_for(&bob, "alice-node", mismatched).await;
    driver.abort();
    assert!(a.contains(&PeriodState::Mismatched), "alice-node's periods for bob-node: {a:?}");
    assert!(b.contains(&PeriodState::Mismatched), "bob-node's periods for alice-node: {b:?}");
}

/// S2: a stored digest the active contracts do not produce, as a store edited
/// by hand leaves, is reported at the next start and kept, and a consistent
/// one is not reported. Only a mark whose apply landed lets the contracts
/// replace the stored digests; a mark whose apply never landed does not.
#[tokio::test(flavor = "multi_thread")]
async fn a_stored_digest_the_contracts_do_not_produce_is_reported_at_start() {
    use altcanton_participant::commitment::Commitments;
    use altcanton_validation::commitment::{LtHash, Tracked};
    use altcanton_view::commitment::{mark_pending, save_commitments, CommitmentWrite};
    let server = TestServer::start().await;
    let store = ParticipantStore::connect("alice-node", &server.database("alice").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let topologies = Topologies::from_genesis([(dom(), genesis())]);
    let domains = std::collections::BTreeSet::from([dom()]);
    let fresh = Commitments::load(&store, "alice-node", &domains, &topologies).await.unwrap();
    assert!(fresh.inconsistent.is_empty(), "an empty store is consistent");
    // A digest for bob with no contract behind it, stored as covering a
    // sequence, with no mark: the stored state is authoritative.
    let bob = altcanton_model::PartyId("bob".into());
    let forged = Tracked { digest: LtHash::of_element(b"a contract nobody holds"), changed_at: 1 };
    save_commitments(&store.inner, &dom(), &CommitmentWrite {
        through_seq: 0,
        parties: vec![(bob.clone(), Some(&forged))],
        ..Default::default()
    }).await.unwrap();
    let edited = Commitments::load(&store, "alice-node", &domains, &topologies).await.unwrap();
    assert!(edited.inconsistent.contains(&dom()));
    assert!(load_commitments(&store.inner, &dom()).await.unwrap().parties.contains_key(&bob),
        "the stored digest is reported, not replaced");
    // A mark past the watermark: its apply never landed, so the delivery comes
    // again, the stored digests stay, and the mark is cleared.
    mark_pending(&store.inner, &dom(), 0).await.unwrap();
    let unlanded = Commitments::load(&store, "alice-node", &domains, &topologies).await.unwrap();
    assert!(unlanded.inconsistent.contains(&dom()));
    let stored = load_commitments(&store.inner, &dom()).await.unwrap();
    assert!(stored.parties.contains_key(&bob) && stored.pending_seq.is_none(), "{stored:?}");
    // A mark at the watermark: the apply landed and its save did not, so the
    // contracts replace the stored digests, and the replacement is stored.
    mark_pending(&store.inner, &dom(), 0).await.unwrap();
    altcanton_view::record_skipped(&store, &dom(), 0, None, None).await.unwrap();
    let landed = Commitments::load(&store, "alice-node", &domains, &topologies).await.unwrap();
    assert!(landed.inconsistent.is_empty());
    let stored = load_commitments(&store.inner, &dom()).await.unwrap();
    assert!(stored.parties.is_empty() && stored.pending_seq.is_none(), "{stored:?}");
}
