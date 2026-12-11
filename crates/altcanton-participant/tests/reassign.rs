//! Piece 2c end to end: one participant on two in-process synchronizers moves a
//! contract from one to the other through the `Reassign` call, and a contract
//! whose observer has no participant on the target stays where it is. Needs
//! Docker, so run with `-- --test-threads=1`.

use altcanton_chain::Delivery;
use altcanton_model::{DomainId, Topology};
use altcanton_participant::client;
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::Topologies;
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, ExerciseCommand,
    Outcome, ReassignRequest, SubmitCommandsRequest};
use altcanton_proto::transaction as tx;
use altcanton_proto::SequencerServer;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_validation::ContractStatus;
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use altcanton_store::testing::{strings, TestServer};
use altcanton_store::StoreConfig;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::{Channel, Server};

const NODE: &str = "alice-node";
const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";
const DISCLOSURE_WASM: &str = "../altcanton-execution/tests/fixtures/disclosure.wasm";

fn named(d: &str) -> DomainId { DomainId::new(d).unwrap() }

/// One domain: a sequencer stamping `domain`, and a mediator behind it that
/// reads `map`.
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

/// alice-node on domains `a` and `b`, whose party maps are the two given, with
/// its submission service. Returns the store and a client of the service.
async fn start_node(uri: &StoreConfig, map_a: &str, map_b: &str)
    -> (ParticipantStore, SubmissionClient<Channel>)
{
    let keyed = |m: &str| altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse(m).unwrap()));
    start_node_with(uri, altcanton_execution::testing::vet_fixtures(keyed(map_a)), altcanton_execution::testing::vet_fixtures(keyed(map_b))).await
}

/// [`start_node`], with each domain's map given whole.
async fn start_node_with(uri: &StoreConfig, map_a: Topology, map_b: Topology)
    -> (ParticipantStore, SubmissionClient<Channel>)
{
    start_node_ranked(uri, map_a, map_b, &[]).await
}

/// [`start_node_with`], with the router's priority for each domain named (G2).
async fn start_node_ranked(uri: &StoreConfig, map_a: Topology, map_b: Topology, priorities: &[(&str, i32)])
    -> (ParticipantStore, SubmissionClient<Channel>)
{
    let store = ParticipantStore::connect(NODE, uri).await.unwrap();
    store.bootstrap().await.unwrap();
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let mut streams = Vec::new();
    let mut routes = BTreeMap::new();
    let mut submit_routes = BTreeMap::new();
    let mut genesis = Vec::new();
    for (name, mediator, map) in [("a", "med-a", map_a), ("b", "med-b", map_b)] {
        let addr = start_domain(name, mediator, &map).await;
        let mut c = client::connect(addr).await.unwrap();
        // Subscribe before anything submits: delivery is live-only.
        let stream = run::subscribe(&mut c, NODE).await.unwrap()
            .map(|i| i.map(Delivery::from));
        streams.push((named(name), stream));
        routes.insert(named(name), Route { mediator: mediator.to_string(), orderer: c.clone(),
            topology_key: altcanton_validation::testing::topology_public(), signer: altcanton_validation::testing::signer(NODE) });
        genesis.push((named(name), map));
        submit_routes.insert(named(name), SubmitRoute {
            orderer: c, mediator: mediator.to_string(), signer: altcanton_validation::testing::signer(NODE) });
    }
    let topologies = Topologies::from_genesis(genesis);
    let components = vec![("counter".to_string(), COUNTER_WASM.into()),
        ("disclosure".to_string(), DISCLOSURE_WASM.into())];
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let submission_outcomes = outcomes.subscribe();
    tokio::spawn(run::apply_stream(streams, store, NODE.to_string(),
        routes, components.clone(), outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone()));
    let priorities: BTreeMap<DomainId, i32> = priorities.iter().map(|(d, p)| (named(d), *p)).collect();
    let svc = SubmissionService::new(NODE.to_string(), submit_routes,
        reader.inner.clone(), components, submission_outcomes,
        topologies.clone()).with_priorities(&priorities);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let svc_addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let client = SubmissionClient::connect(format!("http://{svc_addr}")).await.unwrap();
    (reader, client)
}

fn entry(key: &str, v: altcanton_model::Value) -> tx::FieldEntry {
    tx::FieldEntry { key: key.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) }
}

fn create(module: &str, name: &str, fields: Vec<tx::FieldEntry>) -> Command {
    Command { kind: Some(Kind::Create(CreateCommand {
        code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
        arguments: Some(Arguments { fields }),
    })) }
}

async fn submit(client: &mut SubmissionClient<Channel>, domain: Option<&str>, seed: u8,
    command: Command) -> altcanton_proto::participant::SubmitCommandsResponse
{
    client.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: domain.map(String::from),
        act_as: vec!["alice".into()],
        seed: vec![seed; 32],
        commands: vec![command],
        user_id: String::new(),
    }).await.unwrap().into_inner()
}

/// The one contract this node's store holds.
async fn only_contract(store: &ParticipantStore) -> altcanton_model::ContractId {
    let ids = strings(&store.inner, "SELECT VALUE contract_id FROM created").await;
    assert_eq!(ids.len(), 1, "the store holds one contract: {ids:?}");
    let id = ids[0].clone();
    altcanton_model::ContractId(id)
}

async fn surreal() -> (TestServer, StoreConfig) {
    let server = TestServer::start().await;
    let uri = server.database("store").await;
    (server, uri)
}

/// Create on `a`, reassign to `b`, then exercise with no domain named: the
/// router sends it to `b`, where the contract now sits, and `b` applies it.
#[tokio::test(flavor = "multi_thread")]
async fn a_contract_created_on_one_domain_is_exercised_on_the_other() {
    let (_c, uri) = surreal().await;
    let (store, mut client) = start_node(&uri, "alice=alice-node", "alice=alice-node").await;

    let r = submit(&mut client, Some("a"), 1, create("counter", "Counter", vec![
        entry("owner", altcanton_model::Value::Party("alice".into())), entry("count", altcanton_model::Value::Int64(0))])).await;
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let cid = only_contract(&store).await;

    let r = client.reassign(ReassignRequest { submitter: "alice".into(),
        contract_id: cid.0.clone(), target: "b".into(), seed: vec![2; 32], user_id: String::new() }).await.unwrap().into_inner();
    let un = r.unassign.expect("an unassignment outcome");
    assert_eq!((Outcome::try_from(un.outcome).unwrap(), un.domain.as_str()), (Outcome::Applied, "a"),
        "{}", un.reason);
    let assign = r.assign.expect("an assignment outcome");
    assert_eq!((Outcome::try_from(assign.outcome).unwrap(), assign.domain.as_str()),
        (Outcome::Applied, "b"), "{}", assign.reason);

    let state = altcanton_view::reassignment_state(&store, &cid).await.unwrap();
    assert_eq!((state.status, state.domain, state.counter),
        (ContractStatus::Active, Some(named("b")), 1));

    let r = submit(&mut client, None, 3, Command { kind: Some(Kind::Exercise(ExerciseCommand {
        target: cid.0.clone(), choice: "Increment".into(),
        argument: Some(Arguments { fields: vec![] }), code_ref: None, interface: None })) }).await;
    assert_eq!((Outcome::try_from(r.outcome).unwrap(), r.domain.as_str()), (Outcome::Applied, "b"),
        "{}", r.reason);
    // The exercise consumed the reassigned contract on `b`.
    let state = altcanton_view::reassignment_state(&store, &cid).await.unwrap();
    assert_eq!(state.status, ContractStatus::Archived);
}

/// bob, the observer, is hosted on `a` only. alice-node hosts alice on both,
/// but bob has no participant on `b`, so alice-node abstains for alice and the
/// unanimous view fails with `not_reassigning`. The contract stays on `a`, and
/// no assignment is sent.
#[tokio::test(flavor = "multi_thread")]
async fn an_observer_with_no_participant_on_the_target_makes_the_signatory_abstain() {
    let (_c, uri) = surreal().await;
    let (store, mut client) = start_node(&uri,
        "alice=alice-node,bob=bob-node", "alice=alice-node").await;

    let r = submit(&mut client, Some("a"), 1, create("disclosure", "Shared", vec![
        entry("owner", altcanton_model::Value::Party("alice".into())),
        entry("watcher", altcanton_model::Value::Party("bob".into())),
        entry("amount", altcanton_model::Value::Int64(5))])).await;
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let cid = only_contract(&store).await;

    let r = client.reassign(ReassignRequest { submitter: "alice".into(),
        contract_id: cid.0.clone(), target: "b".into(), seed: vec![2; 32], user_id: String::new() }).await.unwrap().into_inner();
    let un = r.unassign.expect("an unassignment outcome");
    assert_eq!(Outcome::try_from(un.outcome).unwrap(), Outcome::Rejected);
    assert!(un.reason.contains("not_reassigning"), "{}", un.reason);
    assert!(r.assign.is_none());
    assert_eq!(r.assign_attempts, 0);

    let state = altcanton_view::reassignment_state(&store, &cid).await.unwrap();
    assert_eq!((state.status, state.domain, state.counter),
        (ContractStatus::Active, Some(named("a")), 0));
}

/// Carol's own key, which only her wallet holds.
fn carol_key() -> altcanton_validation::topology::SigningKey {
    altcanton_validation::testing::member_key("carol's wallet")
}

/// Carol, `name::fingerprint` of her own key (K12).
fn carol() -> altcanton_model::PartyId {
    altcanton_model::PartyId::with_fingerprint("carol", &altcanton_validation::signature::public_key(&carol_key()))
}

/// alice local on alice-node, and carol external, with her key, on both domains. Carol's
/// mappings fold at 0, so they take effect from 1 (T2).
fn with_carol() -> Topology {
    use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
    let mut t = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse("alice=alice-node").unwrap()));
    for mapping in [Mapping::PartyKey { party: carol(), keys: altcanton_model::topology::PartyKeys::single(altcanton_validation::signature::public_key(&carol_key())) },
        Mapping::single_host(carol(), NODE)]
    {
        t.fold(0, TopologyTransaction { op: Op::Replace, serial: 1, mapping }).unwrap();
    }
    t
}

/// **Piece 5-3, K13: an external party reassigns through its wallet.** `Reassign` refuses it,
/// `ExecuteReassign` refuses any signature but its own, and with its own the contract moves.
#[tokio::test(flavor = "multi_thread")]
async fn an_external_party_reassigns_through_its_wallet() {
    use altcanton_participant::wallet;
    let (_c, uri) = surreal().await;
    let (store, mut client) = start_node_with(&uri, with_carol(), with_carol()).await;
    // alice orders first on each domain, so carol is hosted on both.
    for (d, seed) in [("a", 10), ("b", 11)] {
        let r = submit(&mut client, Some(d), seed, create("counter", "Counter", vec![
            entry("owner", altcanton_model::Value::Party("alice".into())), entry("count", altcanton_model::Value::Int64(0))])).await;
        assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    }
    let request = SubmitCommandsRequest { disclosed_contracts: vec![], command_id: altcanton_participant::dedup::fresh_command_id(), domain: Some("a".into()), act_as: vec![carol().0], seed: vec![1; 32],
        commands: vec![create("counter", "Counter", vec![entry("owner", altcanton_model::Value::Party(carol().0)),
            entry("count", altcanton_model::Value::Int64(0))])], user_id: String::new() };
    let (reviewed, r) = wallet::submit(&mut client, request, &carol(), &[&carol_key()]).await.unwrap();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let altcanton_validation::CoreKind::Create(created) = &reviewed.views[0].core[0].kind else {
        panic!("carol's request creates");
    };
    let cid = created.contract_id.clone();
    let request = |seed: u8| ReassignRequest { submitter: carol().0, contract_id: cid.0.clone(),
        target: "b".into(), seed: vec![seed; 32], user_id: String::new() };

    let refused = client.reassign(request(2)).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition, "{}", refused.message());
    assert!(refused.message().contains("PrepareReassign"), "{}", refused.message());

    let prepared = client.prepare_reassign(request(3)).await.unwrap().into_inner();
    let reviewed = wallet::review_reassign(&prepared).unwrap();
    let forged = wallet::execute_reassign_request(&reviewed,
        &carol(), &[&altcanton_validation::testing::member_key(NODE)]).unwrap();
    let mut unsigned = forged.clone();
    unsigned.party_signatures.clear();
    for (what, req) in [("the node's key", forged), ("no signature", unsigned)] {
        let refused = client.execute_reassign(req).await.unwrap_err();
        assert_eq!(refused.code(), tonic::Code::InvalidArgument, "{what}: {}", refused.message());
    }
    let r = client.execute_reassign(wallet::execute_reassign_request(&reviewed, &carol(), &[&carol_key()]).unwrap())
        .await.unwrap().into_inner();
    let un = r.unassign.expect("an unassignment outcome");
    assert_eq!((Outcome::try_from(un.outcome).unwrap(), un.domain.as_str()), (Outcome::Applied, "a"),
        "{}", un.reason);
    let assign = r.assign.expect("an assignment outcome");
    assert_eq!((Outcome::try_from(assign.outcome).unwrap(), assign.domain.as_str()), (Outcome::Applied, "b"),
        "{}", assign.reason);
    let state = altcanton_view::reassignment_state(&store, &cid).await.unwrap();
    assert_eq!((state.status, state.domain, state.counter), (ContractStatus::Active, Some(named("b")), 1));
}

/// **Piece 6, H11: a signatory short of its threshold in hosts on both domains
/// is refused before submission.** alice is alice-node's alone on `a`, and
/// 2-of-2 over alice-node and p2 on `b`, so one host on both domains confirms
/// for her where two must. bob, the observer, submits: a local party at
/// threshold 2 has no submitting host (H5). Nothing is ordered, so the contract
/// stays on `a`.
#[tokio::test(flavor = "multi_thread")]
async fn a_signatory_with_too_few_hosts_on_both_domains_is_refused_before_submission() {
    use altcanton_model::topology::{Mapping, Permission};
    let (_c, uri) = surreal().await;
    let p = |s: &str| altcanton_model::PartyId(s.into());
    let bob = || Mapping::single_host(p("bob"), NODE);
    let a = Topology::from_hostings([Mapping::single_host(p("alice"), NODE), bob()]);
    let b = Topology::from_hostings([Mapping::Hosting { party: p("alice"), threshold: 2,
        hosts: [(NODE.to_string(), Permission::Confirmation), ("p2".to_string(), Permission::Confirmation)].into() },
        bob()]);
    let keyed = |t| altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(t));
    let (store, mut client) = start_node_with(&uri, keyed(a), keyed(b)).await;

    let r = submit(&mut client, Some("a"), 1, create("disclosure", "Shared", vec![
        entry("owner", altcanton_model::Value::Party("alice".into())),
        entry("watcher", altcanton_model::Value::Party("bob".into())),
        entry("amount", altcanton_model::Value::Int64(5))])).await;
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let cid = only_contract(&store).await;

    let err = client.reassign(ReassignRequest { submitter: "bob".into(),
        contract_id: cid.0.clone(), target: "b".into(), seed: vec![2; 32], user_id: String::new() }).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition, "{err:?}");
    assert!(err.message().contains("fewer confirming participants"), "{}", err.message());
    let state = altcanton_view::reassignment_state(&store, &cid).await.unwrap();
    assert_eq!((state.status, state.domain, state.counter),
        (ContractStatus::Active, Some(named("a")), 0));
}

/// **Issue #256: the submitter refuses a move to a domain where a stakeholder's host has
/// not vetted the contract's package**, before anything is ordered, as Canton's
/// `UnassignmentRequest` does. alice-node vets every fixture on `a` and nothing on `b`. The
/// contract stays on `a` at counter 0.
#[tokio::test(flavor = "multi_thread")]
async fn a_move_to_a_domain_that_never_vetted_the_package_is_refused_before_submission() {
    let (_c, uri) = surreal().await;
    let keyed = |m: &str| altcanton_validation::testing::keyed(Topology::parse(m).unwrap());
    let (store, mut client) = start_node_with(&uri,
        altcanton_execution::testing::vet_fixtures(keyed("alice=alice-node")), keyed("alice=alice-node")).await;
    let cid = counter_on(&store, &mut client, "a", 1).await;

    let err = client.reassign(ReassignRequest { submitter: "alice".into(),
        contract_id: cid.0.clone(), target: "b".into(), seed: vec![2; 32], user_id: String::new() }).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition, "{err:?}");
    assert!(err.message().contains("on domain b has not vetted package"), "{}", err.message());
    let state = altcanton_view::reassignment_state(&store, &cid).await.unwrap();
    assert_eq!((state.status, state.domain, state.counter),
        (ContractStatus::Active, Some(named("a")), 0));
}

/// A counter of alice's on `domain`, and its id.
async fn counter_on(store: &ParticipantStore, client: &mut SubmissionClient<Channel>, domain: &str, seed: u8)
    -> altcanton_model::ContractId
{
    let before: std::collections::BTreeSet<String> =
        strings(&store.inner, "SELECT VALUE contract_id FROM created").await.into_iter().collect();
    let r = submit(client, Some(domain), seed, create("counter", "Counter", vec![
        entry("owner", altcanton_model::Value::Party("alice".into())), entry("count", altcanton_model::Value::Int64(0))])).await;
    assert_eq!((Outcome::try_from(r.outcome).unwrap(), r.domain.as_str()), (Outcome::Applied, domain),
        "{}", r.reason);
    let after = strings(&store.inner, "SELECT VALUE contract_id FROM created").await;
    let new: Vec<String> = after.into_iter().filter(|c| !before.contains(c)).collect();
    assert_eq!(new.len(), 1, "{new:?}");
    altcanton_model::ContractId(new[0].clone())
}

/// `IncrementOther` on `on`, which increments `other` in a nested exercise.
fn increment_other(on: &altcanton_model::ContractId, other: &altcanton_model::ContractId) -> Command {
    Command { kind: Some(Kind::Exercise(ExerciseCommand { target: on.0.clone(), choice: "IncrementOther".into(),
        argument: Some(Arguments { fields: vec![entry("other", altcanton_model::Value::ContractId(other.0.clone()))] }),
        code_ref: None, interface: None })) }
}

/// **The router: one command whose inputs sit on two domains** orders on one
/// of them after moving the other input there. x sits on `a` and y on `b`;
/// either target needs one move, so the priority decides (G2), and with `b`
/// ranked higher the command orders on `b`. The move is a separate, earlier
/// commit: y keeps the counter it moved under, and x's move to `b` shows.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_with_inputs_on_two_domains_orders_on_one_after_moving_the_other() {
    let (_c, uri) = surreal().await;
    let keyed = |m: &str| altcanton_execution::testing::vet_fixtures(
        altcanton_validation::testing::keyed(Topology::parse(m).unwrap()));
    let (store, mut client) = start_node_ranked(&uri, keyed("alice=alice-node"), keyed("alice=alice-node"),
        &[("b", 1)]).await;
    let x = counter_on(&store, &mut client, "a", 1).await;
    let y = counter_on(&store, &mut client, "b", 2).await;

    let r = submit(&mut client, None, 3, increment_other(&x, &y)).await;
    assert_eq!((Outcome::try_from(r.outcome).unwrap(), r.domain.as_str()), (Outcome::Applied, "b"),
        "{}", r.reason);
    let x_state = altcanton_view::reassignment_state(&store, &x).await.unwrap();
    assert_eq!((x_state.status, x_state.domain, x_state.counter),
        (ContractStatus::Active, Some(named("b")), 1), "x moved to b, and IncrementOther does not consume it");
    let y_state = altcanton_view::reassignment_state(&store, &y).await.unwrap();
    assert_eq!((y_state.status, y_state.domain, y_state.counter),
        (ContractStatus::Archived, Some(named("b")), 0), "y never moved, and Increment consumed it");
}

/// **Priorities tied, the domain id breaks the tie** after the move count:
/// the same command, from a node that ranks both domains alike, orders on `a`.
#[tokio::test(flavor = "multi_thread")]
async fn with_priorities_tied_the_domain_id_breaks_the_tie() {
    let (_c, uri) = surreal().await;
    let (store, mut client) = start_node(&uri, "alice=alice-node", "alice=alice-node").await;
    let x = counter_on(&store, &mut client, "a", 1).await;
    let y = counter_on(&store, &mut client, "b", 2).await;
    let r = submit(&mut client, None, 3, increment_other(&x, &y)).await;
    assert_eq!((Outcome::try_from(r.outcome).unwrap(), r.domain.as_str()), (Outcome::Applied, "a"),
        "{}", r.reason);
    let y_state = altcanton_view::reassignment_state(&store, &y).await.unwrap();
    assert_eq!((y_state.status, y_state.domain, y_state.counter),
        (ContractStatus::Archived, Some(named("a")), 1), "y moved to a, then Increment consumed it there");
}

/// **G8: a move that fails leaves the transaction unordered.** bob, the
/// watcher, is hosted by bob-node on `a` and by another node on `b`, so he has
/// no reassigning participant. The router's precheck covers signatories only,
/// as `Reassign`'s does, so the unassignment is ordered and rejected
/// (`not_reassigning`). The command fails with `ABORTED`, naming the contract,
/// and the contract stays on `a`. Nothing is ordered on `b`.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_move_leaves_the_transaction_unordered() {
    let (_c, uri) = surreal().await;
    let (store, mut client) = start_node(&uri,
        "alice=alice-node,bob=bob-node", "alice=alice-node,bob=bob-node-b").await;
    let r = submit(&mut client, Some("a"), 1, create("disclosure", "Shared", vec![
        entry("owner", altcanton_model::Value::Party("alice".into())),
        entry("watcher", altcanton_model::Value::Party("bob".into())),
        entry("amount", altcanton_model::Value::Int64(5))])).await;
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let cid = only_contract(&store).await;

    let err = client.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: Some("b".into()),
        act_as: vec!["alice".into()],
        seed: vec![2; 32],
        commands: vec![Command { kind: Some(Kind::Fetch(altcanton_proto::participant::FetchCommand {
            target: cid.0.clone(), interface: None })) }],
        user_id: String::new(),
    }).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::Aborted, "{err:?}");
    assert!(err.message().contains(&cid.0) && err.message().contains("not ordered"), "{}", err.message());
    let state = altcanton_view::reassignment_state(&store, &cid).await.unwrap();
    assert_eq!((state.status, state.domain, state.counter),
        (ContractStatus::Active, Some(named("a")), 0));
    let on_b = strings(&store.inner, "SELECT VALUE domain FROM transaction WHERE domain = 'b'").await;
    assert!(on_b.is_empty(), "nothing was ordered on b: {on_b:?}");
}

/// **Issue #256 at the router: a domain an input cannot move to is dropped before any move
/// commits.** x, a counter, and y, a `Shared` that bob watches, sit on `a`; a command
/// fetching both names `b`. On `b`, bob has a second host, bob-node-b, which vetted
/// nothing. bob is no informee of alice's fetch, so the view check passes `b`, but y's move
/// would be refused. Without the router's check x moved to `b` before y's unassignment was
/// refused, and stayed there (found by independent review). Now nothing moves.
#[tokio::test(flavor = "multi_thread")]
async fn an_input_that_cannot_move_keeps_every_other_input_in_place() {
    use altcanton_model::topology::{Mapping, Permission};
    let (_c, uri) = surreal().await;
    let p = |s: &str| altcanton_model::PartyId(s.into());
    let keyed = altcanton_validation::testing::keyed;
    let a = altcanton_execution::testing::vet_fixtures(keyed(Topology::parse("alice=alice-node,bob=alice-node").unwrap()));
    let b = keyed(Topology::from_hostings([Mapping::single_host(p("alice"), NODE),
        Mapping::Hosting { party: p("bob"), threshold: 1, hosts: [(NODE.to_string(), Permission::Confirmation),
            ("bob-node-b".to_string(), Permission::Observation)].into() }]));
    let b = altcanton_execution::testing::FIXTURE_MODULES.iter().fold(b, |t, m| t.with_vetting(NODE, m,
        altcanton_execution::testing::fixture_package(m), altcanton_execution::testing::fixture_version(m),
        altcanton_execution::testing::fixture_source(m)));
    let (store, mut client) = start_node_with(&uri, a, b).await;
    let x = counter_on(&store, &mut client, "a", 1).await;
    let r = submit(&mut client, Some("a"), 2, create("disclosure", "Shared", vec![
        entry("owner", altcanton_model::Value::Party("alice".into())),
        entry("watcher", altcanton_model::Value::Party("bob".into())),
        entry("amount", altcanton_model::Value::Int64(5))])).await;
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let ids = strings(&store.inner, "SELECT VALUE contract_id FROM created").await;
    let y = altcanton_model::ContractId(ids.into_iter().find(|c| *c != x.0).expect("y"));

    let fetch = |c: &altcanton_model::ContractId| Command { kind: Some(Kind::Fetch(
        altcanton_proto::participant::FetchCommand { target: c.0.clone(), interface: None })) };
    let res = client.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: Some("b".into()), act_as: vec!["alice".into()], seed: vec![3; 32],
        commands: vec![fetch(&x), fetch(&y)],
        user_id: String::new(),
    }).await;
    assert!(res.as_ref().map_or(true, |r| r.get_ref().outcome != Outcome::Applied as i32), "{res:?}");
    for c in [&x, &y] {
        let state = altcanton_view::reassignment_state(&store, c).await.unwrap();
        assert_eq!((state.status, state.domain, state.counter),
            (ContractStatus::Active, Some(named("a")), 0), "{} stays on a", c.0);
    }
}

/// **G6: an external submitter is never the party that moves a contract.**
/// carol is external on both domains, and her contract sits on `a`; a command
/// naming `b` is refused before anything is ordered, pointing at her wallet.
#[tokio::test(flavor = "multi_thread")]
async fn an_external_submitters_input_is_not_moved_by_the_router() {
    use altcanton_participant::wallet;
    let (_c, uri) = surreal().await;
    let (store, mut client) = start_node_with(&uri, with_carol(), with_carol()).await;
    for (d, seed) in [("a", 10), ("b", 11)] {
        let r = submit(&mut client, Some(d), seed, create("counter", "Counter", vec![
            entry("owner", altcanton_model::Value::Party("alice".into())), entry("count", altcanton_model::Value::Int64(0))])).await;
        assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    }
    let request = SubmitCommandsRequest { disclosed_contracts: vec![], command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: Some("a".into()), act_as: vec![carol().0], seed: vec![1; 32],
        commands: vec![create("counter", "Counter", vec![entry("owner", altcanton_model::Value::Party(carol().0)),
            entry("count", altcanton_model::Value::Int64(0))])], user_id: String::new() };
    let (reviewed, r) = wallet::submit(&mut client, request, &carol(), &[&carol_key()]).await.unwrap();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let altcanton_validation::CoreKind::Create(created) = &reviewed.views[0].core[0].kind else {
        panic!("carol's request creates");
    };
    let cid = created.contract_id.clone();
    let err = client.prepare(SubmitCommandsRequest { disclosed_contracts: vec![], command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: Some("b".into()), act_as: vec![carol().0], seed: vec![2; 32],
        commands: vec![Command { kind: Some(Kind::Exercise(ExerciseCommand { target: cid.0.clone(),
            choice: "Increment".into(), argument: Some(Arguments { fields: vec![] }), code_ref: None, interface: None })) }], user_id: String::new() })
        .await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition, "{err:?}");
    assert!(err.message().contains("wallet"), "{}", err.message());
    let state = altcanton_view::reassignment_state(&store, &cid).await.unwrap();
    assert_eq!((state.status, state.domain), (ContractStatus::Active, Some(named("a"))));
}


/// A Fetch of `cid` by alice, submitted by alice and carol on `domain`: carol is
/// external, so the request goes through Prepare and Execute, and alice, local,
/// is the party that can move the input (G6).
fn alice_and_carol_fetch(cid: &altcanton_model::ContractId, domain: &str, seed: u8) -> SubmitCommandsRequest {
    SubmitCommandsRequest { disclosed_contracts: vec![], command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: Some(domain.into()), act_as: vec!["alice".into(), carol().0], seed: vec![seed; 32],
        commands: vec![Command { kind: Some(Kind::Fetch(altcanton_proto::participant::FetchCommand {
            target: cid.0.clone(), interface: None })) }], user_id: String::new() }
}

/// **G7: Prepare routes, Execute moves.** The input sits on `a` and the request
/// names `b`; the move runs only once the wallet has signed, and the request
/// then applies on `b`. Found by independent review: no test reached Execute's
/// moves.
#[tokio::test(flavor = "multi_thread")]
async fn execute_moves_the_inputs_after_the_wallet_signs() {
    use altcanton_participant::wallet;
    let (_c, uri) = surreal().await;
    let (store, mut client) = start_node_with(&uri, with_carol(), with_carol()).await;
    let x = counter_on(&store, &mut client, "a", 10).await;
    let _ = counter_on(&store, &mut client, "b", 11).await;
    let prepared = client.prepare(alice_and_carol_fetch(&x, "b", 1)).await.unwrap().into_inner();
    let state = altcanton_view::reassignment_state(&store, &x).await.unwrap();
    assert_eq!(state.domain, Some(named("a")), "Prepare moves nothing");
    let reviewed = wallet::review(&prepared).unwrap();
    let r = client.execute(wallet::execute_request(&reviewed, &carol(), &[&carol_key()]).unwrap())
        .await.unwrap().into_inner();
    assert_eq!((Outcome::try_from(r.outcome).unwrap(), r.domain.as_str()), (Outcome::Applied, "b"),
        "{}", r.reason);
    let state = altcanton_view::reassignment_state(&store, &x).await.unwrap();
    assert_eq!((state.status, state.domain, state.counter), (ContractStatus::Active, Some(named("b")), 1));
}

/// **A move already made is skipped.** Between Prepare and Execute, alice moves
/// the input to `b` herself; Execute finds it there, moves nothing, and orders.
#[tokio::test(flavor = "multi_thread")]
async fn execute_skips_an_input_already_on_the_target() {
    use altcanton_participant::wallet;
    let (_c, uri) = surreal().await;
    let (store, mut client) = start_node_with(&uri, with_carol(), with_carol()).await;
    let x = counter_on(&store, &mut client, "a", 10).await;
    let _ = counter_on(&store, &mut client, "b", 11).await;
    let prepared = client.prepare(alice_and_carol_fetch(&x, "b", 1)).await.unwrap().into_inner();
    let moved = client.reassign(ReassignRequest { submitter: "alice".into(), contract_id: x.0.clone(),
        target: "b".into(), seed: vec![2; 32], user_id: String::new() }).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(moved.assign.expect("assigned").outcome).unwrap(), Outcome::Applied);
    let reviewed = wallet::review(&prepared).unwrap();
    let r = client.execute(wallet::execute_request(&reviewed, &carol(), &[&carol_key()]).unwrap())
        .await.unwrap().into_inner();
    assert_eq!((Outcome::try_from(r.outcome).unwrap(), r.domain.as_str()), (Outcome::Applied, "b"),
        "{}", r.reason);
    let state = altcanton_view::reassignment_state(&store, &x).await.unwrap();
    assert_eq!((state.status, state.domain, state.counter), (ContractStatus::Active, Some(named("b")), 1),
        "moved once");
}

/// **An input moved away since routing refuses the request before it is
/// ordered.** Prepared on `a`, where the input sits, with no move; alice then
/// moves it to `b`, and Execute refuses with `FAILED_PRECONDITION` rather than
/// spend an order every recipient would reject. Found by independent review.
#[tokio::test(flavor = "multi_thread")]
async fn an_input_moved_since_routing_is_refused_before_ordering() {
    use altcanton_participant::wallet;
    let (_c, uri) = surreal().await;
    let (store, mut client) = start_node_with(&uri, with_carol(), with_carol()).await;
    let x = counter_on(&store, &mut client, "a", 10).await;
    let _ = counter_on(&store, &mut client, "b", 11).await;
    let prepared = client.prepare(alice_and_carol_fetch(&x, "a", 1)).await.unwrap().into_inner();
    let moved = client.reassign(ReassignRequest { submitter: "alice".into(), contract_id: x.0.clone(),
        target: "b".into(), seed: vec![2; 32], user_id: String::new() }).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(moved.assign.expect("assigned").outcome).unwrap(), Outcome::Applied);
    let reviewed = wallet::review(&prepared).unwrap();
    let err = client.execute(wallet::execute_request(&reviewed, &carol(), &[&carol_key()]).unwrap())
        .await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition, "{err:?}");
    assert!(err.message().contains("no longer sits on domain a"), "{}", err.message());
}

/// **A request whose ledger time went stale moves nothing.** The tolerance is 2 s, so a
/// wallet that signs 1.5 s after Prepare holds a ledger time more than half the tolerance
/// from the domain's: Execute refuses with `ABORTED` before the move, and the input stays
/// on `a`. Without the check the move commits, and the request, still within the whole
/// tolerance, applies. Found by independent review: a moved contract stays moved.
#[tokio::test(flavor = "multi_thread")]
async fn a_stale_ledger_time_moves_nothing() {
    use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
    use altcanton_participant::wallet;
    let tight = || {
        let mut t = with_carol();
        t.fold(0, TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::DomainParameters { ledger_time_tolerance_micros: 2_000_000, reconciliation_interval_secs: altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS,
            signing_schemes: altcanton_model::topology::default_signing_schemes() } }).unwrap();
        t
    };
    let (_c, uri) = surreal().await;
    let (store, mut client) = start_node_with(&uri, tight(), tight()).await;
    let x = counter_on(&store, &mut client, "a", 10).await;
    let _ = counter_on(&store, &mut client, "b", 11).await;
    let prepared = client.prepare(alice_and_carol_fetch(&x, "b", 1)).await.unwrap().into_inner();
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let reviewed = wallet::review(&prepared).unwrap();
    let err = client.execute(wallet::execute_request(&reviewed, &carol(), &[&carol_key()]).unwrap())
        .await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::Aborted, "{err:?}");
    assert!(err.message().contains("nothing moved") && err.message().contains("Prepare the request again"),
        "{}", err.message());
    let state = altcanton_view::reassignment_state(&store, &x).await.unwrap();
    assert_eq!((state.status, state.domain), (ContractStatus::Active, Some(named("a"))));
}
