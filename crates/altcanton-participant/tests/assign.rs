//! Issue #245 end to end: a contract left in transit is finished by `Assign`, and by the
//! automatic assignment, on participants that host a stakeholder on the target. Each test
//! leaves the contract in transit deterministically, with the `testing` feature's
//! `unassign_only`. Needs the `surreal` program; run with `-- --test-threads=1`.

use altcanton_chain::Delivery;
use altcanton_model::topology::{Mapping, Permission};
use altcanton_model::{ContractId, DomainId, PartyId, Topology};
use altcanton_participant::auth::Guard;
use altcanton_participant::auto_assign::{self, Policy};
use altcanton_participant::client;
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute, Transit};
use altcanton_participant::topology::Topologies;
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, AssignRequest, Command, CreateCommand,
    ExerciseCommand, Outcome, ReassignRequest, SubmitCommandsRequest};
use altcanton_proto::transaction as tx;
use altcanton_proto::{SequencerClient, SequencerServer};
use altcanton_store::testing::{strings, TestServer};
use altcanton_store::StoreConfig;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_validation::ContractStatus;
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::{Channel, Server};

const NODE: &str = "alice-node";
const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";
const DISCLOSURE_WASM: &str = "../altcanton-execution/tests/fixtures/disclosure.wasm";

type Svc = SubmissionService<SequencerClient<Channel>>;

fn named(d: &str) -> DomainId { DomainId::new(d).unwrap() }
fn p(s: &str) -> PartyId { PartyId(s.into()) }

/// One domain: a sequencer stamping `domain`, and a mediator behind it that reads `map`.
async fn start_domain(domain: &str, mediator: &str, map: &Topology) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn_on(named(domain), mediator, 1024);
    let cfg = MediatorConfig {
        mediator: mediator.to_string(),
        parties: map.clone().into(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: None,
        domain: named(domain),
        signers: altcanton_validation::testing::topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe(mediator.to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    let svc = SequencerService::new(handle);
    tokio::spawn(Server::builder().add_service(SequencerServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    format!("http://{addr}")
}

/// Domains `a` and `b`, reading `map_a` and `map_b`.
struct Domains { a: (String, Topology), b: (String, Topology) }

async fn start_domains(map_a: Topology, map_b: Topology) -> Domains {
    let a = start_domain("a", "med-a", &map_a).await;
    let b = start_domain("b", "med-b", &map_b).await;
    Domains { a: (a, map_a), b: (b, map_b) }
}

/// One participant on both domains, with its service and, under `auto`, its assigner.
struct Node {
    store: ParticipantStore,
    client: SubmissionClient<Channel>,
    svc: Arc<Svc>,
    tasks: Vec<JoinHandle<()>>,
}

impl Node {
    /// Stop the node: its apply loop, its server and, through the dropped feed, its
    /// assigner's queue.
    fn stop(self) -> ParticipantStore {
        for t in &self.tasks {
            t.abort();
        }
        self.store
    }
}

async fn start_node(node: &str, uri: &StoreConfig, domains: &Domains, auto: Option<Policy>) -> Node {
    start_guarded(node, uri, domains, auto, None).await
}

/// The secret of [`start_guarded`]'s test verifier.
const SECRET: &[u8] = b"a test secret for #317";

/// A token `start_guarded`'s verifier accepts, for `user`.
fn token(user: &str) -> altcanton_auth::layer::Bearer {
    altcanton_auth::layer::Bearer::new(&altcanton_auth::jwt::Verifier::hmac_token_for_tests(SECRET, user,
        &altcanton_auth::jwt::participant_audience(NODE), None)).unwrap()
}

/// [`start_node`]; with `auth`, behind issue #317's auth layer over [`SECRET`], its users and
/// rights read from the node's store.
async fn start_guarded(node: &str, uri: &StoreConfig, domains: &Domains, auto: Option<Policy>,
    auth: Option<()>) -> Node
{
    let verifier = auth.map(|()| Arc::new(altcanton_auth::jwt::Verifier::hmac_for_tests(SECRET,
        &altcanton_auth::jwt::participant_audience(node))));
    let store = ParticipantStore::connect(node, uri).await.unwrap();
    store.bootstrap().await.unwrap();
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let mut streams = Vec::new();
    let mut routes = BTreeMap::new();
    let mut submit_routes = BTreeMap::new();
    let mut genesis = Vec::new();
    for (name, mediator, (addr, map)) in [("a", "med-a", &domains.a), ("b", "med-b", &domains.b)] {
        let mut c = client::connect(addr.clone()).await.unwrap();
        let stream = run::subscribe(&mut c, node).await.unwrap().map(|i| i.map(Delivery::from));
        streams.push((named(name), stream));
        routes.insert(named(name), Route { mediator: mediator.to_string(), orderer: c.clone(),
            topology_key: altcanton_validation::testing::topology_public(),
            signer: altcanton_validation::testing::signer(node) });
        genesis.push((named(name), map.clone()));
        submit_routes.insert(named(name), SubmitRoute {
            orderer: c, mediator: mediator.to_string(), signer: altcanton_validation::testing::signer(node) });
    }
    let topologies = Topologies::from_genesis(genesis);
    let components = vec![("counter".to_string(), COUNTER_WASM.into()),
        ("disclosure".to_string(), DISCLOSURE_WASM.into())];
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let svc = Arc::new(SubmissionService::new(node.to_string(), submit_routes, reader.inner.clone(),
        components.clone(), outcomes.subscribe(), topologies.clone()).with_guard(Arc::new(match &verifier {
            Some(_) => Guard::users(reader.inner.clone(), 0),
            None => Guard::wildcard(),
        })));
    let feed = auto.map(|policy| auto_assign::spawn(svc.clone(), policy));
    let id = node.to_string();
    let apply = tokio::spawn(async move {
        let _ = run::apply_stream_feeding(streams, store, id, routes, components, outcomes,
            altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies, feed).await;
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let svc_addr = listener.local_addr().unwrap();
    let server = tokio::spawn({
        let svc = svc.clone();
        async move {
            let _ = Server::builder().layer(altcanton_auth::layer::AuthLayer::new(verifier))
                .add_service(SubmissionServer::from_arc(svc))
                .serve_with_incoming(TcpListenerStream::new(listener)).await;
        }
    });
    let client = SubmissionClient::connect(format!("http://{svc_addr}")).await.unwrap();
    Node { store: reader, client, svc, tasks: vec![apply, server] }
}

fn keyed(t: Topology) -> Topology {
    altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(t))
}

/// alice on alice-node alone, the same on both domains.
fn alice_alone() -> Topology { keyed(Topology::parse("alice=alice-node,bob=alice-node").unwrap()) }

fn entry(key: &str, v: altcanton_model::Value) -> tx::FieldEntry {
    tx::FieldEntry { key: key.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) }
}

fn create(module: &str, name: &str, fields: Vec<tx::FieldEntry>) -> Command {
    Command { kind: Some(Kind::Create(CreateCommand {
        code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
        arguments: Some(Arguments { fields }),
    })) }
}

fn counter_of(owner: &str) -> Command {
    create("counter", "Counter", vec![entry("owner", altcanton_model::Value::Party(owner.into())),
        entry("count", altcanton_model::Value::Int64(0))])
}

async fn submit(client: &mut SubmissionClient<Channel>, act_as: &str, seed: u8, command: Command)
    -> altcanton_proto::participant::SubmitCommandsResponse
{
    client.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: Some("a".into()),
        act_as: vec![act_as.into()],
        seed: vec![seed; 32],
        commands: vec![command],
        user_id: String::new(),
    }).await.unwrap().into_inner()
}

/// Create alice's counter on `a` through `node`, and return its id.
async fn alices_counter(node: &mut Node) -> ContractId {
    let r = submit(&mut node.client, "alice", 1, counter_of("alice")).await;
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let ids = strings(&node.store.inner, "SELECT VALUE contract_id FROM created").await;
    assert_eq!(ids.len(), 1, "{ids:?}");
    ContractId(ids[0].clone())
}

/// Order `cid`'s unassignment to `b` as `submitter`, and nothing more.
async fn leave_in_transit(node: &Node, submitter: &str, cid: &ContractId) {
    let half = node.svc.unassign_only(ReassignRequest { submitter: submitter.into(),
        contract_id: cid.0.clone(), target: "b".into(), seed: vec![2; 32], user_id: String::new() }).await.unwrap();
    assert_eq!(Outcome::try_from(half.outcome).unwrap(), Outcome::Applied, "{}", half.reason);
}

async fn state(store: &ParticipantStore, cid: &ContractId) -> (ContractStatus, Option<DomainId>, u64) {
    let s = altcanton_view::reassignment_state(store, cid).await.unwrap();
    (s.status, s.domain, s.counter)
}

fn in_transit() -> (ContractStatus, Option<DomainId>, u64) {
    (ContractStatus::ReassignedAway { target: named("b"), counter: 1 }, Some(named("a")), 1)
}

fn arrived() -> (ContractStatus, Option<DomainId>, u64) { (ContractStatus::Active, Some(named("b")), 1) }

/// Wait up to `bound` for `cid` to arrive on `b` in `store`.
async fn arrives(store: &ParticipantStore, cid: &ContractId, bound: Duration) -> bool {
    let until = Instant::now() + bound;
    while Instant::now() < until {
        if state(store, cid).await == arrived() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// The approved assignments this store recorded.
async fn assignments(store: &ParticipantStore) -> usize {
    strings(&store.inner, "SELECT VALUE <string> id FROM reassignment WHERE kind = 'assign'").await.len()
}

async fn surreal() -> (TestServer, StoreConfig) {
    let server = TestServer::start().await;
    let uri = server.database("store").await;
    (server, uri)
}

/// Acceptance criteria 1 and 4's `--no-auto-assign`: with no assigner the contract stays in
/// transit, and `Assign` finishes it on every host of a stakeholder on the target. alice is
/// on alice-node and bob, the observer, on bob-node.
#[tokio::test(flavor = "multi_thread")]
async fn assign_finishes_a_contract_left_in_transit_on_every_host() {
    let server = TestServer::start().await;
    let (uri_a, uri_b) = (server.database("alice").await, server.database("bob").await);
    let map = || keyed(Topology::parse("alice=alice-node,bob=bob-node").unwrap());
    let domains = start_domains(map(), map()).await;
    let mut alice = start_node(NODE, &uri_a, &domains, None).await;
    let bob = start_node("bob-node", &uri_b, &domains, None).await;
    let r = submit(&mut alice.client, "alice", 1, create("disclosure", "Shared", vec![
        entry("owner", altcanton_model::Value::Party("alice".into())),
        entry("watcher", altcanton_model::Value::Party("bob".into())),
        entry("amount", altcanton_model::Value::Int64(5))])).await;
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let cid = ContractId(strings(&alice.store.inner, "SELECT VALUE contract_id FROM created").await[0].clone());

    leave_in_transit(&alice, "alice", &cid).await;
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    for store in [&alice.store, &bob.store] {
        assert_eq!(state(store, &cid).await, in_transit(), "{}", store.node);
    }

    let r = alice.client.assign(AssignRequest { contract_id: cid.0.clone(), submitter: String::new(), user_id: String::new() })
        .await.unwrap().into_inner();
    assert!(r.unassign.is_none());
    let assign = r.assign.expect("an assignment outcome");
    assert_eq!((Outcome::try_from(assign.outcome).unwrap(), assign.domain.as_str()), (Outcome::Applied, "b"),
        "{}", assign.reason);
    assert_eq!(r.assign_attempts, 1);
    for store in [&alice.store, &bob.store] {
        assert!(arrives(store, &cid, Duration::from_secs(5)).await, "{}", store.node);
    }
    // Usable where it arrived: alice exercises it on `b`.
    let r = alice.client.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: None,
        act_as: vec!["alice".into()], seed: vec![9; 32],
        commands: vec![Command { kind: Some(Kind::Exercise(ExerciseCommand {
            target: cid.0.clone(), choice: "Archive".into(),
            argument: Some(Arguments { fields: vec![] }), code_ref: None, interface: None })) }],
        user_id: String::new(),
    }).await.unwrap().into_inner();
    assert_eq!((Outcome::try_from(r.outcome).unwrap(), r.domain.as_str()), (Outcome::Applied, "b"),
        "{}", r.reason);
}

/// Acceptance criterion 2: `Assign`'s refusals, and OK with nothing ordered for a contract
/// that has arrived. Two assignments built for one contract in transit have different roots.
#[tokio::test(flavor = "multi_thread")]
async fn assign_refuses_what_is_not_in_transit_and_answers_ok_once_arrived() {
    let (_c, uri) = surreal().await;
    let domains = start_domains(alice_alone(), alice_alone()).await;
    let mut node = start_node(NODE, &uri, &domains, None).await;
    let assign = |cid: &str| AssignRequest { contract_id: cid.into(), submitter: String::new(), user_id: String::new() };

    let unknown = node.client.assign(assign("nope")).await.unwrap_err();
    assert_eq!(unknown.code(), tonic::Code::NotFound, "{}", unknown.message());

    let cid = alices_counter(&mut node).await;
    let never = node.client.assign(assign(&cid.0)).await.unwrap_err();
    assert_eq!(never.code(), tonic::Code::FailedPrecondition, "{}", never.message());
    assert!(never.message().contains("not in transit"), "{}", never.message());

    leave_in_transit(&node, "alice", &cid).await;
    let Transit::InTransit(u, contract) = node.svc.transit(&cid).await.unwrap() else {
        panic!("in transit");
    };
    let one = node.svc.assignment(&u, (*contract).clone(), None).await.unwrap();
    let two = node.svc.assignment(&u, *contract, None).await.unwrap();
    assert_ne!(altcanton_validation::reassignment::root_hash_of(&one),
        altcanton_validation::reassignment::root_hash_of(&two));
    // A submitter that is no stakeholder is the client's error.
    let stranger = node.client.assign(AssignRequest { contract_id: cid.0.clone(), submitter: "bob".into(), user_id: String::new() })
        .await.unwrap_err();
    assert_eq!(stranger.code(), tonic::Code::InvalidArgument, "{}", stranger.message());

    let r = node.client.assign(assign(&cid.0)).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.assign.unwrap().outcome).unwrap(), Outcome::Applied);
    assert_eq!(state(&node.store, &cid).await, arrived());
    let again = node.client.assign(assign(&cid.0)).await.unwrap().into_inner();
    assert!(again.unassign.is_none() && again.assign.is_none(), "{again:?}");
    assert_eq!(again.assign_attempts, 0);
    assert_eq!(assignments(&node.store).await, 1, "the second Assign ordered nothing");

    // Archived.
    let r = node.client.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: None,
        act_as: vec!["alice".into()], seed: vec![9; 32],
        commands: vec![Command { kind: Some(Kind::Exercise(ExerciseCommand {
            target: cid.0.clone(), choice: "Increment".into(),
            argument: Some(Arguments { fields: vec![] }), code_ref: None, interface: None })) }],
        user_id: String::new(),
    }).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let archived = node.client.assign(assign(&cid.0)).await.unwrap_err();
    assert_eq!(archived.code(), tonic::Code::FailedPrecondition, "{}", archived.message());
    assert!(archived.message().contains("archived"), "{}", archived.message());
}

/// Carol's own key, which only her wallet holds.
fn carol_key() -> altcanton_validation::topology::SigningKey {
    altcanton_validation::testing::member_key("carol's wallet")
}

fn carol() -> PartyId { PartyId::with_fingerprint("carol", &altcanton_validation::signature::public_key(&carol_key())) }

/// alice local on alice-node, and carol external, with her key. Her mappings fold at 0.
fn with_carol() -> Topology {
    use altcanton_model::topology::{Op, TopologyTransaction};
    let mut t = alice_alone();
    for mapping in [Mapping::PartyKey { party: carol(), keys: altcanton_model::topology::PartyKeys::single(altcanton_validation::signature::public_key(&carol_key())) },
        Mapping::single_host(carol(), NODE)]
    {
        t.fold(0, TopologyTransaction { op: Op::Replace, serial: 1, mapping }).unwrap();
    }
    t
}

/// Acceptance criterion 3: carol, external, signs her unassignment, and `Assign` finishes
/// the move as carol with no wallet involved: an assignment carries no party signature.
#[tokio::test(flavor = "multi_thread")]
async fn an_external_stakeholders_contract_is_assigned_with_no_wallet() {
    use altcanton_participant::wallet;
    let (_c, uri) = surreal().await;
    let domains = start_domains(with_carol(), with_carol()).await;
    let mut node = start_node(NODE, &uri, &domains, None).await;
    // alice orders first on each domain, so carol's mappings are in effect on both.
    for (d, seed) in [("a", 10), ("b", 11)] {
        let r = node.client.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(), domain: Some(d.into()),
            act_as: vec!["alice".into()], seed: vec![seed; 32], commands: vec![counter_of("alice")],
            user_id: String::new(),
        }).await.unwrap().into_inner();
        assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    }
    let request = SubmitCommandsRequest { disclosed_contracts: vec![], command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: Some("a".into()), act_as: vec![carol().0], seed: vec![1; 32],
        commands: vec![counter_of(&carol().0)], user_id: String::new() };
    let (reviewed, r) = wallet::submit(&mut node.client, request, &carol(), &[&carol_key()]).await.unwrap();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let altcanton_validation::CoreKind::Create(created) = &reviewed.views[0].core[0].kind else {
        panic!("carol's request creates");
    };
    let cid = created.contract_id.clone();
    let prepared = node.client.prepare_reassign(ReassignRequest { submitter: carol().0,
        contract_id: cid.0.clone(), target: "b".into(), seed: vec![3; 32], user_id: String::new() }).await.unwrap().into_inner();
    let reviewed = wallet::review_reassign(&prepared).unwrap();
    let half = node.svc.execute_unassign_only(
        wallet::execute_reassign_request(&reviewed, &carol(), &[&carol_key()]).unwrap()).await.unwrap();
    assert_eq!(Outcome::try_from(half.outcome).unwrap(), Outcome::Applied, "{}", half.reason);
    assert_eq!(state(&node.store, &cid).await, in_transit());

    let r = node.client.assign(AssignRequest { contract_id: cid.0.clone(), submitter: carol().0, user_id: String::new() })
        .await.unwrap().into_inner();
    let assign = r.assign.expect("an assignment outcome");
    assert_eq!(Outcome::try_from(assign.outcome).unwrap(), Outcome::Applied, "{}", assign.reason);
    assert_eq!(state(&node.store, &cid).await, arrived());
}

/// Acceptance criteria 4 and 5: the participant that started the unassignment assigns its own
/// stuck transit with no client call, after the delay and not before it.
#[tokio::test(flavor = "multi_thread")]
async fn the_initiator_assigns_automatically_after_the_delay() {
    let (_c, uri) = surreal().await;
    let domains = start_domains(alice_alone(), alice_alone()).await;
    let policy = Policy { delay: Duration::from_secs(2), ..Policy::new(Duration::ZERO) };
    let mut node = start_node(NODE, &uri, &domains, Some(policy)).await;
    let cid = alices_counter(&mut node).await;
    leave_in_transit(&node, "alice", &cid).await;
    // The delay runs from the verdict's record time, which is before this point.
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(state(&node.store, &cid).await, in_transit(), "not before the delay");
    assert!(arrives(&node.store, &cid, Duration::from_secs(10)).await);
    assert_eq!(assignments(&node.store).await, 1);
}

/// Acceptance criterion 6: a participant restarted with a contract in transit assigns it.
#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_participant_assigns_what_it_holds_in_transit() {
    let (_c, uri) = surreal().await;
    let domains = start_domains(alice_alone(), alice_alone()).await;
    let mut node = start_node(NODE, &uri, &domains, None).await;
    let cid = alices_counter(&mut node).await;
    leave_in_transit(&node, "alice", &cid).await;
    let store = node.stop();
    assert_eq!(state(&store, &cid).await, in_transit());

    let policy = Policy { delay: Duration::from_millis(500), ..Policy::new(Duration::ZERO) };
    let node = start_node(NODE, &uri, &domains, Some(policy)).await;
    assert!(arrives(&node.store, &cid, Duration::from_secs(10)).await);
}

/// Acceptance criterion 7: alice is hosted by alice-node and p2, each able to submit, so both
/// assign automatically, at once. Exactly one assignment applies, on both stores. The
/// loser's quiet end is `a_lost_race_ends_quietly_whatever_the_reject_said`'s, in
/// `auto_assign`'s unit tests.
#[tokio::test(flavor = "multi_thread")]
async fn two_participants_assigning_one_contract_apply_one_assignment() {
    let server = TestServer::start().await;
    let (uri_1, uri_2) = (server.database("one").await, server.database("two").await);
    let both = || keyed(Topology::from_hostings([Mapping::Hosting { party: p("alice"), threshold: 1,
        hosts: [(NODE.to_string(), Permission::Submission), ("p2".to_string(), Permission::Submission)].into() }]));
    let domains = start_domains(both(), both()).await;
    // A delay of 0 fires both at once, so the two orders race.
    let policy = Policy::new(Duration::ZERO);
    let mut one = start_node(NODE, &uri_1, &domains, Some(policy)).await;
    let two = start_node("p2", &uri_2, &domains, Some(policy)).await;
    let cid = alices_counter(&mut one).await;
    leave_in_transit(&one, "alice", &cid).await;
    for node in [&one, &two] {
        assert!(arrives(&node.store, &cid, Duration::from_secs(15)).await, "{}", node.store.node);
    }
    // Let a losing attempt settle before counting.
    tokio::time::sleep(Duration::from_secs(2)).await;
    for node in [&one, &two] {
        assert_eq!(assignments(&node.store).await, 1, "{}", node.store.node);
        assert_eq!(state(&node.store, &cid).await, arrived(), "{}", node.store.node);
    }
}

/// Order, on `domain`, the removal of alice-node's vetting of `counter`, signed by the
/// topology key and co-signed by alice-node, and wait until `node` has folded it.
async fn unvet_counter(node: &Node, domain: &str, addr: &str) {
    use altcanton_model::topology::{Op, TopologyTransaction};
    use altcanton_validation::topology::{co_sign, sign};
    let tx = TopologyTransaction { op: Op::Remove, serial: 2, mapping: Mapping::VettedPackage {
        participant: NODE.into(), module: "counter".into(),
        package: altcanton_execution::testing::fixture_package("counter"),
        version: altcanton_execution::testing::fixture_version("counter"),
        source: altcanton_execution::testing::fixture_source("counter") } };
    let d = named(domain);
    let mut signed = sign(&altcanton_validation::testing::topology_key(), &d, tx.clone());
    signed.co_signatures.push(co_sign(&altcanton_validation::testing::member_key(NODE), &d, &tx));
    let client = client::connect(addr.to_string()).await.unwrap();
    let seq = altcanton_chain::Orderer::submit(&client, "synchronizer".to_string(),
        vec![altcanton_proto::Envelope::broadcast(
            altcanton_proto::topology::encode_topology_transaction_bytes(&signed))]).await.unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while node.svc.topologies().seen(&d).is_none_or(|s| s < seq) {
        assert!(Instant::now() < until, "{} never read sequence {seq} on {domain}", node.store.node);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let package = altcanton_execution::testing::fixture_package("counter");
    assert!(!node.svc.topologies().snapshot(&d).vets(NODE, "counter", &package, u64::MAX),
        "the removal folded");
}

/// **Issue #286: a vetting removed on the target between the two halves stops the
/// assignment at the submitter**, before ordering, as every assignment's confirmers
/// would reject it (Canton's `AssignmentValidation.checkTargetPackagesVetted`). The
/// contract stays in transit, and nothing is ordered on `b`.
#[tokio::test(flavor = "multi_thread")]
async fn assign_refuses_a_target_that_no_longer_vets_the_package() {
    let (_c, uri) = surreal().await;
    let domains = start_domains(alice_alone(), alice_alone()).await;
    let mut node = start_node(NODE, &uri, &domains, None).await;
    let cid = alices_counter(&mut node).await;
    leave_in_transit(&node, "alice", &cid).await;
    unvet_counter(&node, "b", &domains.b.0).await;

    let refused = node.client.assign(AssignRequest { contract_id: cid.0.clone(), submitter: String::new(), user_id: String::new() })
        .await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition, "{}", refused.message());
    assert!(refused.message().contains("has not vetted"), "{}", refused.message());
    assert_eq!(state(&node.store, &cid).await, in_transit());
    assert_eq!(assignments(&node.store).await, 0);
}

/// **Issue #286 through `Reassign`: a target that no longer vets the package moves
/// nothing.** The removal folds at the head `b` has applied and takes effect from the next
/// sequence, so the unassignment's own check, which reads `b` at that head as its
/// confirmers do, would pass it, and its assignment would then be refused with the contract
/// in transit. The submitter also reads the newest map, and refuses before the unassignment.
#[tokio::test(flavor = "multi_thread")]
async fn reassign_to_a_target_that_no_longer_vets_the_package_moves_nothing() {
    let (_c, uri) = surreal().await;
    let domains = start_domains(alice_alone(), alice_alone()).await;
    let mut node = start_node(NODE, &uri, &domains, None).await;
    let cid = alices_counter(&mut node).await;
    unvet_counter(&node, "b", &domains.b.0).await;
    let refused = node.client.reassign(ReassignRequest { submitter: "alice".into(),
        contract_id: cid.0.clone(), target: "b".into(), seed: vec![2; 32], user_id: String::new() }).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition, "{}", refused.message());
    assert!(refused.message().contains("has not vetted"), "{}", refused.message());
    assert_eq!(state(&node.store, &cid).await, (ContractStatus::Active, Some(named("a")), 0));
}

/// **Issue #280: the submitter refuses to move a contract off a source that no longer vets
/// its package**, before ordering anything, as Canton's `UnassignmentRequest` checks the
/// source too. The contract stays on `a`.
#[tokio::test(flavor = "multi_thread")]
async fn reassign_off_a_source_that_no_longer_vets_the_package_moves_nothing() {
    let (_c, uri) = surreal().await;
    let domains = start_domains(alice_alone(), alice_alone()).await;
    let mut node = start_node(NODE, &uri, &domains, None).await;
    let cid = alices_counter(&mut node).await;
    unvet_counter(&node, "a", &domains.a.0).await;
    let refused = node.client.reassign(ReassignRequest { submitter: "alice".into(),
        contract_id: cid.0.clone(), target: "b".into(), seed: vec![2; 32], user_id: String::new() }).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition, "{}", refused.message());
    assert!(refused.message().contains("on domain a has not vetted"), "{}", refused.message());
    assert_eq!(state(&node.store, &cid).await, (ContractStatus::Active, Some(named("a")), 0));
}

/// Issue #317's Q5: under a token, `Assign` with no submitter picks the first stakeholder, in
/// party-id order, that this node submits for on the target and the caller holds `CanActAs`
/// for. alice and bob are both on alice-node; bob's user acts as bob only, so bob assigns,
/// although alice sorts first. A user acting as neither is refused, and the contract stays
/// in transit.
#[tokio::test(flavor = "multi_thread")]
async fn assign_under_a_token_picks_a_stakeholder_the_user_acts_as() {
    use altcanton_auth::jwt::Claims;
    use altcanton_auth::layer::Authenticated;
    use altcanton_proto::participant::submission_server::Submission;
    let (_server, uri) = surreal().await;
    let domains = start_domains(alice_alone(), alice_alone()).await;
    let node = start_guarded(NODE, &uri, &domains, None, Some(())).await;
    for (id, party) in [("alice-user", "alice"), ("bob-user", "bob"), ("carol-user", "carol")] {
        altcanton_view::users::create(&node.store.inner, &altcanton_view::users::User {
            id: id.into(), primary_party: String::new(), is_deactivated: false },
            &[("can_act_as".into(), party.into())]).await.unwrap();
    }
    fn as_user<T>(user: &str, mut r: tonic::Request<T>) -> tonic::Request<T> {
        r.extensions_mut().insert(Authenticated::Token(Claims { user: user.into(), exp: None }));
        r
    }
    let r = node.svc.submit_commands(as_user("alice-user", tonic::Request::new(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: Some("a".into()),
        act_as: vec!["alice".into()], seed: vec![1; 32], user_id: String::new(),
        commands: vec![create("disclosure", "Shared", vec![
            entry("owner", altcanton_model::Value::Party("alice".into())),
            entry("watcher", altcanton_model::Value::Party("bob".into())),
            entry("amount", altcanton_model::Value::Int64(5))])] }))).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let cid = ContractId(strings(&node.store.inner, "SELECT VALUE contract_id FROM created").await[0].clone());
    leave_in_transit(&node, "alice", &cid).await;
    let assign = |user: &str| as_user(user, tonic::Request::new(AssignRequest { contract_id: cid.0.clone(),
        submitter: String::new(), user_id: String::new() }));

    let refused = node.svc.assign(assign("carol-user")).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::PermissionDenied, "{refused}");
    assert_eq!(state(&node.store, &cid).await, in_transit());

    let r = node.svc.assign(assign("bob-user")).await.unwrap().into_inner();
    let done = r.assign.expect("an assignment outcome");
    assert_eq!(Outcome::try_from(done.outcome).unwrap(), Outcome::Applied, "{}", done.reason);
    assert!(arrives(&node.store, &cid, Duration::from_secs(5)).await);
    let submitter = strings(&node.store.inner,
        "SELECT VALUE submitter FROM reassignment WHERE kind = 'assign'").await;
    assert_eq!(submitter, vec!["bob".to_string()], "bob assigned, not alice");
}

/// Issue #317's D6 for an external party and for reassignment. carol is external: a user with
/// `CanReadAs` and `CanExecuteAs` for her, and no `CanActAs`, prepares and executes her create
/// with her wallet's signature (design section 8). `Reassign` needs `CanActAs`, so that user
/// cannot reassign directly; `ExecuteReassign` needs `CanExecuteAs`, so a user that may only
/// read her cannot execute; and the reader's preparation stays the reader's.
#[tokio::test(flavor = "multi_thread")]
async fn an_external_party_runs_under_execute_as_and_reassignment_checks_its_rights() {
    use altcanton_auth::layer::Bearer;
    use altcanton_participant::wallet;
    let (_c, uri) = surreal().await;
    let domains = start_domains(with_carol(), with_carol()).await;
    let mut node = start_guarded(NODE, &uri, &domains, None, Some(())).await;
    let rights = |kinds: &[&str]| kinds.iter().map(|k| (k.to_string(), carol().0)).collect::<Vec<_>>();
    for (id, r) in [("alice-user", vec![("can_act_as".to_string(), "alice".to_string())]),
        ("carol-wallet", rights(&["can_read_as", "can_execute_as"])), ("carol-viewer", rights(&["can_read_as"]))]
    {
        altcanton_view::users::create(&node.store.inner, &altcanton_view::users::User {
            id: id.into(), primary_party: String::new(), is_deactivated: false }, &r).await.unwrap();
    }
    for (d, seed) in [("a", 10), ("b", 11)] {
        let r = node.client.submit_commands(Bearer::request(Some(&token("alice-user")), SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(), domain: Some(d.into()),
            act_as: vec!["alice".into()], seed: vec![seed; 32], commands: vec![counter_of("alice")],
            user_id: String::new() })).await.unwrap().into_inner();
        assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    }
    let request = SubmitCommandsRequest { disclosed_contracts: vec![], command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: Some("a".into()), act_as: vec![carol().0], seed: vec![1; 32],
        commands: vec![counter_of(&carol().0)], user_id: String::new() };
    let refused = wallet::submit_with(&mut node.client, request.clone(), &carol(), &[&carol_key()],
        Some(&token("carol-viewer"))).await.unwrap_err();
    assert!(format!("{refused:?}").contains("PermissionDenied"), "{refused:?}");
    let (reviewed, r) = wallet::submit_with(&mut node.client, request, &carol(), &[&carol_key()],
        Some(&token("carol-wallet"))).await.unwrap();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let altcanton_validation::CoreKind::Create(created) = &reviewed.views[0].core[0].kind else {
        panic!("carol's request creates");
    };
    let cid = created.contract_id.clone();
    let move_it = |seed: u8| ReassignRequest { submitter: carol().0, contract_id: cid.0.clone(), target: "b".into(),
        seed: vec![seed; 32], user_id: String::new() };

    let e = node.client.reassign(Bearer::request(Some(&token("carol-wallet")), move_it(3))).await.unwrap_err();
    assert_eq!(e.code(), tonic::Code::PermissionDenied, "Reassign needs CanActAs: {e}");
    let prepared = node.client.prepare_reassign(Bearer::request(Some(&token("carol-viewer")), move_it(3)))
        .await.unwrap().into_inner();
    let execute = wallet::execute_reassign_request(&wallet::review_reassign(&prepared).unwrap(), &carol(),
        &[&carol_key()]).unwrap();
    let e = node.client.execute_reassign(Bearer::request(Some(&token("carol-viewer")), execute.clone()))
        .await.unwrap_err();
    assert_eq!(e.code(), tonic::Code::PermissionDenied, "{e}");
    assert!(e.message().contains("CanExecuteAs"), "{e}");
    let e = node.client.execute_reassign(Bearer::request(Some(&token("carol-wallet")), execute)).await.unwrap_err();
    assert!(e.message().contains("prepared by another user"), "{e}");
    let e = node.client.prepare_reassign(Bearer::request(Some(&token("carol-wallet")), move_it(3)))
        .await.unwrap_err();
    assert_eq!(e.code(), tonic::Code::AlreadyExists, "the viewer's preparation stays the viewer's: {e}");
    assert_eq!(state(&node.store, &cid).await.0, altcanton_validation::ContractStatus::Active);

    let (_, r) = wallet::reassign_with(&mut node.client, move_it(4), &carol(), &[&carol_key()],
        Some(&token("carol-wallet"))).await.unwrap();
    let assign = r.assign.expect("an assignment outcome");
    assert_eq!(Outcome::try_from(assign.outcome).unwrap(), Outcome::Applied, "{}", assign.reason);
    assert_eq!(state(&node.store, &cid).await, arrived());
}
