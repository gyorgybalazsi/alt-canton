//! #260 end to end: two participants on two in-process synchronizers, each serving the read
//! API (`StateService`, `UpdateService`) beside its submission service, read the way a
//! Canton Ledger API v2 client reads them. alice is hosted on `alice-node` and bob on
//! `bob-node`, on both domains. Needs the `surreal` program and the WASM fixtures; run
//! with `-- --test-threads=1`.

use altcanton_chain::Delivery;
use altcanton_contract::PayloadRecord;
use altcanton_model::{DomainId, Topology};
use altcanton_participant::client;
use altcanton_participant::ledger_api::LedgerApi;
use altcanton_participant::ledger_client::{self as lc, acs_delta_for, ledger_effects_for, wildcard_for};
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::Topologies;
use altcanton_proto::ledger::{self as pb, event::Event, state_service_client::StateServiceClient,
    state_service_server::StateServiceServer, update_service_client::UpdateServiceClient,
    update_service_server::UpdateServiceServer};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{Command, Outcome, ReassignRequest, SubmitAndWaitForTransactionRequest,
    SubmitCommandsRequest, SubmitCommandsResponse};
use altcanton_proto::SequencerServer;
use altcanton_store::testing::TestServer;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use disclosure_lib::{Joint, Nudge, Private, Reveal, Revealed, Shared};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::{Channel, Server};

const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";
const DISCLOSURE_WASM: &str = "../altcanton-execution/tests/fixtures/disclosure.wasm";
const MAP: &str = "alice=alice-node,bob=bob-node";

fn named(d: &str) -> DomainId { DomainId::new(d).unwrap() }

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

fn keyed(t: Topology) -> Topology {
    altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(t))
}

/// One participant's three clients.
struct Node {
    submit: SubmissionClient<Channel>,
    state: StateServiceClient<Channel>,
    updates: UpdateServiceClient<Channel>,
}

/// The sequencer delivers live only, so every node subscribes before anything submits:
/// `start` connects every node's streams first, then serves.
async fn start(nodes: &[&str]) -> (TestServer, Vec<Node>) {
    start_with(nodes, MAP).await
}

/// [`start`], with domain `b`'s party map given.
async fn start_with(nodes: &[&str], map_b: &str) -> (TestServer, Vec<Node>) {
    start_hooked(nodes, map_b, None).await
}

/// [`start_with`], with every node's live `GetUpdates` running `hook` between its read
/// and its wait.
async fn start_hooked(nodes: &[&str], map_b: &str, hook: Option<altcanton_participant::ledger_api::AfterRead>)
    -> (TestServer, Vec<Node>)
{
    let server = TestServer::start().await;
    let map = keyed(Topology::parse(MAP).unwrap());
    let map_b = keyed(Topology::parse(map_b).unwrap());
    let domains = [("a", "med-a", start_domain("a", "med-a", &map).await, map.clone()),
        ("b", "med-b", start_domain("b", "med-b", &map_b).await, map_b)];
    let mut out = Vec::new();
    for node in nodes {
        let uri = server.database(&node.replace('-', "_")).await;
        let store = ParticipantStore::connect(node, &uri).await.unwrap();
        store.bootstrap().await.unwrap();
        let reader = || ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
        let (api_store, svc_store) = (reader(), reader());
        let mut streams = Vec::new();
        let mut routes = BTreeMap::new();
        let mut submit_routes = BTreeMap::new();
        let mut genesis = Vec::new();
        for (name, mediator, addr, map) in &domains {
            let mut c = client::connect(addr.clone()).await.unwrap();
            let stream = run::subscribe(&mut c, node).await.unwrap().map(|i| i.map(Delivery::from));
            streams.push((named(name), stream));
            routes.insert(named(name), Route { mediator: mediator.to_string(), orderer: c.clone(),
                topology_key: altcanton_validation::testing::topology_public(),
                signer: altcanton_validation::testing::signer(node) });
            genesis.push((named(name), map.clone()));
            submit_routes.insert(named(name), SubmitRoute { orderer: c, mediator: mediator.to_string(),
                signer: altcanton_validation::testing::signer(node) });
        }
        let topologies = Topologies::from_genesis(genesis);
        let components = vec![("counter".to_string(), COUNTER_WASM.into()),
            ("disclosure".to_string(), DISCLOSURE_WASM.into())];
        let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
        let api = LedgerApi::new(api_store, outcomes.subscribe());
        let api = Arc::new(match &hook { Some(h) => api.with_after_read(h.clone()), None => api });
        let svc = SubmissionService::new(node.to_string(), submit_routes, svc_store.inner.clone(),
            components.clone(), outcomes.subscribe(), topologies.clone());
        tokio::spawn(run::apply_stream(streams, store, node.to_string(), routes, components, outcomes,
            altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
            .add_service(StateServiceServer::from_arc(api.clone()))
            .add_service(UpdateServiceServer::from_arc(api))
            .serve_with_incoming(TcpListenerStream::new(listener)));
        let channel = Channel::from_shared(addr).unwrap().connect().await.unwrap();
        out.push(Node { submit: SubmissionClient::new(channel.clone()),
            state: StateServiceClient::new(channel.clone()), updates: UpdateServiceClient::new(channel) });
    }
    (server, out)
}

fn request(party: &str, domain: Option<&str>, seed: u8, commands: Vec<Command>) -> SubmitCommandsRequest {
    SubmitCommandsRequest { disclosed_contracts: vec![], command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: domain.map(String::from), act_as: vec![party.into()], seed: vec![seed; 32], commands, user_id: String::new() }
}

/// Submits and waits for the transaction, under `format`.
async fn submit_tx(n: &mut Node, party: &str, domain: Option<&str>, seed: u8, command: Command,
    format: Option<pb::TransactionFormat>) -> (SubmitCommandsResponse, Option<pb::Transaction>)
{
    let r = n.submit.submit_and_wait_for_transaction(SubmitAndWaitForTransactionRequest {
        commands: Some(request(party, domain, seed, vec![command])), transaction_format: format,
    }).await.unwrap().into_inner();
    let result = r.result.expect("a result");
    assert_eq!(Outcome::try_from(result.outcome).unwrap(), Outcome::Applied, "{}", result.reason);
    (result, r.transaction)
}

fn txs_of(f: pb::TransactionFormat) -> pb::UpdateFormat {
    pb::UpdateFormat { include_transactions: Some(f), include_reassignments: None }
}

fn all_of(parties: &[&str]) -> pb::UpdateFormat {
    pb::UpdateFormat { include_transactions: Some(acs_delta_for(parties.iter().copied())),
        include_reassignments: Some(wildcard_for(parties.iter().copied())) }
}

async fn ledger_end(n: &mut Node) -> i64 {
    n.state.get_ledger_end(pb::GetLedgerEndRequest {}).await.unwrap().into_inner().offset
}

/// Waits until the node's ledger end reaches `offset`: the other node applies on its own.
async fn wait_end(n: &mut Node, offset: i64) {
    for _ in 0..200 {
        if ledger_end(n).await >= offset { return; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the ledger end never reached {offset}");
}

async fn updates(n: &mut Node, after: i64, until: i64, format: pb::UpdateFormat) -> Vec<pb::get_updates_response::Update> {
    let mut s = n.updates.get_updates(pb::GetUpdatesRequest { begin_exclusive: after,
        end_inclusive: Some(until), update_format: Some(format) }).await.unwrap().into_inner();
    let mut out = Vec::new();
    while let Some(m) = s.next().await {
        out.push(m.unwrap().update.unwrap());
    }
    out
}

async fn acs(n: &mut Node, at: i64, format: pb::EventFormat) -> Vec<pb::ActiveContract> {
    let mut s = n.state.get_active_contracts(pb::GetActiveContractsRequest { active_at_offset: at,
        event_format: Some(format), include_incomplete_reassignments: false }).await.unwrap().into_inner();
    let mut out = Vec::new();
    while let Some(m) = s.next().await {
        let pb::get_active_contracts_response::ContractEntry::ActiveContract(c) = m.unwrap().contract_entry.unwrap();
        out.push(c);
    }
    out
}

fn offset_of(u: &pb::get_updates_response::Update) -> i64 {
    use pb::get_updates_response::Update as U;
    match u { U::Transaction(t) => t.offset, U::Reassignment(r) => r.offset }
}

fn transaction(u: &pb::get_updates_response::Update) -> &pb::Transaction {
    match u { pb::get_updates_response::Update::Transaction(t) => t, other => panic!("not a transaction: {other:?}") }
}

/// R3, R5, R10 and R11 in one story. alice reveals her `Private` to bob, and gets the
/// exercise's result back typed, from the submission itself. bob-node, which only
/// re-interpreted the exercise as a confirmer of nothing and a witness of it, returns the
/// same result under `LEDGER_EFFECTS`, and nothing at all under `ACS_DELTA`, because bob is
/// a stakeholder of neither contract.
#[tokio::test(flavor = "multi_thread")]
async fn a_witness_reads_the_exercise_result_the_submitter_got_back() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];

    let private = Private { owner: "alice".into(), amount: altcanton_contract::Int::new(7) };
    let (r, t) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&private),
        Some(ledger_effects_for(["alice"]))).await;
    let t = t.expect("the applied transaction");
    assert_eq!((t.update_id.as_str(), t.offset), (r.update_id.as_str(), r.ledger_offset));
    assert_eq!(t.update_id, format!("a:{}", r.verdict_sequence));
    assert!(!t.command_id.is_empty(), "the submitter gets its command id back");
    let created = lc::created::<Private>(&t).unwrap();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].1.to_fields(), private.to_fields());
    let private_id = created[0].0.clone();

    let (r, t) = submit_tx(alice, "alice", Some("a"), 2,
        lc::exercise_command(&private_id, &Reveal { to: "bob".into() }), Some(ledger_effects_for(["alice"]))).await;
    let t = t.unwrap();
    let results = lc::exercise_results::<altcanton_contract::ContractId<Revealed>>(&t, "Reveal").unwrap();
    let revealed = lc::created::<Revealed>(&t).unwrap();
    assert_eq!(results, vec![revealed[0].0.clone()], "the result names the contract the exercise created");

    // bob-node: one transaction, the reveal, at its own offset 1.
    wait_end(bob, 1).await;
    let end = ledger_end(bob).await;
    assert_eq!(end, 1, "bob-node applied only the transaction bob witnesses");
    let seen = updates(bob, 0, end, txs_of(ledger_effects_for(["bob"]))).await;
    assert_eq!(seen.len(), 1);
    let bt = transaction(&seen[0]);
    assert_eq!(bt.update_id, r.update_id, "one update id names the transaction on every participant");
    assert!(bt.command_id.is_empty(), "bob did not submit it");
    let bob_results = lc::exercise_results::<altcanton_contract::ContractId<Revealed>>(bt, "Reveal").unwrap();
    assert_eq!(bob_results, results, "the witness re-interpreted the same result");
    let Some(Event::Exercised(x)) = &bt.events[0].event else { panic!("the root is the exercise: {bt:?}") };
    assert_eq!((x.node_id, x.last_descendant_node_id, x.consuming), (0, 1, true));
    assert_eq!(x.witness_parties, vec!["bob".to_string()]);
    assert_eq!(x.contract_id, private_id.as_str());
    assert_eq!(x.template_id.as_ref().map(|c| c.name.as_str()), Some("Private"));

    // ACS_DELTA: bob is a stakeholder of neither contract, so no event, and so no update.
    assert!(updates(bob, 0, end, txs_of(acs_delta_for(["bob"]))).await.is_empty());
    assert!(acs(bob, end, wildcard_for(["bob"])).await.is_empty());
    // alice's ACS holds the Revealed contract alone.
    let a_end = ledger_end(alice).await;
    let alice_acs = acs(alice, a_end, wildcard_for(["alice"])).await;
    assert_eq!(alice_acs.len(), 1);
    assert_eq!(lc::created_event::<Revealed>(alice_acs[0].created_event.as_ref().unwrap()).unwrap().0, revealed[0].0);
}

/// R2 and R6: offsets run from 1 with no holes across two domains and a reassignment, each
/// update has its own, and the ACS at an earlier offset is the earlier state.
#[tokio::test(flavor = "multi_thread")]
async fn offsets_have_no_holes_across_domains_and_the_acs_reads_back_in_time() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let shared = |amount| Shared { owner: "alice".into(), watcher: "bob".into(),
        amount: altcanton_contract::Int::new(amount) };

    let (r1, _) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&shared(1)), None).await;
    let (r2, _) = submit_tx(alice, "alice", Some("b"), 2, lc::create_command(&shared(2)), None).await;
    let (r3, t3) = submit_tx(alice, "alice", Some("a"), 3, lc::create_command(&shared(3)), None).await;
    assert_eq!((r1.ledger_offset, r2.ledger_offset, r3.ledger_offset), (1, 2, 3));
    // The default format is ACS_DELTA for the submitters: the create, and no exercise.
    assert_eq!(lc::created::<Shared>(&t3.unwrap()).unwrap()[0].1.to_fields(), shared(3).to_fields());

    let first = acs(alice, 1, wildcard_for(["alice"])).await;
    assert_eq!(first.len(), 1);
    let moved = first[0].created_event.as_ref().unwrap().contract_id.clone();
    let r = alice.submit.reassign(ReassignRequest { submitter: "alice".into(), contract_id: moved.clone(),
        target: "b".into(), seed: vec![4; 32], user_id: String::new() }).await.unwrap().into_inner();
    let (un, assign) = (r.unassign.unwrap(), r.assign.unwrap());
    assert_eq!((Outcome::try_from(un.outcome).unwrap(), Outcome::try_from(assign.outcome).unwrap()),
        (Outcome::Applied, Outcome::Applied), "{} {}", un.reason, assign.reason);
    // Each half names the update it became here and the offset it took.
    assert_eq!((un.update_id.as_str(), un.ledger_offset), (format!("a:{}", un.verdict_sequence).as_str(), 4));
    assert_eq!((assign.update_id.as_str(), assign.ledger_offset), (format!("b:{}", assign.verdict_sequence).as_str(), 5));

    for n in [&mut *alice, &mut *bob] {
        wait_end(n, 5).await;
        assert_eq!(ledger_end(n).await, 5, "three creates, an unassignment and an assignment");
        let all = updates(n, 0, 5, all_of(&["alice", "bob"])).await;
        assert_eq!(all.iter().map(offset_of).collect::<Vec<_>>(), vec![1, 2, 3, 4, 5]);
        // A page boundary: from 2 to 4 is exactly 3 and 4.
        let mid = updates(n, 2, 4, all_of(&["alice", "bob"])).await;
        assert_eq!(mid.iter().map(offset_of).collect::<Vec<_>>(), vec![3, 4]);

        // At 1, one contract on `a`. At 4 it is in transit, so not active anywhere. At 5, on `b`.
        let at = |c: &[pb::ActiveContract]| c.iter()
            .filter(|c| c.created_event.as_ref().unwrap().contract_id == moved)
            .map(|c| (c.domain.clone(), c.reassignment_counter)).collect::<Vec<_>>();
        let watch = wildcard_for(["alice", "bob"]);
        assert!(acs(n, 0, watch.clone()).await.is_empty(), "nothing is active before the first update");
        assert_eq!(at(&acs(n, 1, watch.clone()).await), vec![("a".to_string(), 0)]);
        assert_eq!(acs(n, 2, watch.clone()).await.len(), 2);
        assert_eq!(acs(n, 3, watch.clone()).await.len(), 3);
        assert_eq!(at(&acs(n, 4, watch.clone()).await), vec![]);
        assert_eq!(at(&acs(n, 5, watch.clone()).await), vec![("b".to_string(), 1)]);
        assert_eq!(acs(n, 5, watch).await.len(), 3);
    }

    // The same update read by offset and by id.
    let by_offset = alice.updates.get_update_by_offset(pb::GetUpdateByOffsetRequest { offset: 2,
        update_format: Some(all_of(&["alice"])) }).await.unwrap().into_inner();
    let by_id = alice.updates.get_update_by_id(pb::GetUpdateByIdRequest { update_id: r2.update_id.clone(),
        update_format: Some(all_of(&["alice"])) }).await.unwrap().into_inner();
    assert_eq!(by_offset, by_id);
    // An offset past the end is out of range, not empty.
    let err = alice.state.get_active_contracts(pb::GetActiveContractsRequest { active_at_offset: 6,
        event_format: Some(wildcard_for(["alice"])), include_incomplete_reassignments: false }).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::OutOfRange);
}

/// R7: a stream with no end delivers an update applied after it opened, and a party the
/// node does not host sees nothing, though the node applied the transaction.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_stream_delivers_later_updates_to_hosted_parties_only() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let mut live = bob.updates.get_updates(pb::GetUpdatesRequest { begin_exclusive: 0, end_inclusive: None,
        update_format: Some(all_of(&["bob"])) }).await.unwrap().into_inner();
    // alice-node does not host bob: its stream for bob carries nothing.
    let mut elsewhere = alice.updates.get_updates(pb::GetUpdatesRequest { begin_exclusive: 0, end_inclusive: None,
        update_format: Some(all_of(&["bob"])) }).await.unwrap().into_inner();

    let shared = Shared { owner: "alice".into(), watcher: "bob".into(), amount: altcanton_contract::Int::new(5) };
    let (r, _) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&shared), None).await;
    let got = tokio::time::timeout(Duration::from_secs(10), live.next()).await
        .expect("the open stream delivers the update").unwrap().unwrap().update.unwrap();
    let t = transaction(&got);
    assert_eq!((t.update_id.as_str(), t.offset), (r.update_id.as_str(), 1));
    assert_eq!(lc::created::<Shared>(t).unwrap()[0].1.to_fields(), shared.to_fields());
    assert!(tokio::time::timeout(Duration::from_millis(500), elsewhere.next()).await.is_err(),
        "alice-node shows bob nothing");
}

fn counter_ref() -> Option<altcanton_proto::transaction::CodeRef> {
    Some(altcanton_proto::transaction::CodeRef { module: "counter".into(), name: "Counter".into() })
}

fn exercise(target: &str, choice: &str, fields: Vec<(&str, altcanton_model::Value)>) -> Command {
    use altcanton_proto::participant::{command::Kind, Arguments, ExerciseCommand};
    Command { kind: Some(Kind::Exercise(ExerciseCommand { target: target.into(), choice: choice.into(),
        argument: Some(Arguments { fields: fields.into_iter().map(|(k, v)| altcanton_proto::transaction::FieldEntry {
            key: k.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) }).collect() }),
        code_ref: counter_ref(), interface: None })) }
}

fn counter(count: i64) -> Command {
    use altcanton_proto::participant::{command::Kind, Arguments, CreateCommand};
    let fields = [("owner", altcanton_model::Value::Party("alice".into())), ("count", altcanton_model::Value::Int64(count))];
    Command { kind: Some(Kind::Create(CreateCommand { code_ref: counter_ref(), arguments: Some(Arguments {
        fields: fields.into_iter().map(|(k, v)| altcanton_proto::transaction::FieldEntry {
            key: k.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) }).collect() }) })) }
}

/// R3's indexing: two tops in one transaction, the first holding a nested exercise. Each
/// exercise's result lands on its own node, in preorder across the tops: IncrementOther on
/// c1 (node 0) returns what the nested Increment on c2 (node 1) created (node 2), and the
/// second top's Increment on c1 (node 3) returns node 4.
#[tokio::test(flavor = "multi_thread")]
async fn each_exercise_keeps_its_own_result_across_tops_and_nesting() {
    let (_s, mut nodes) = start(&["alice-node"]).await;
    let alice = &mut nodes[0];
    let r = alice.submit.submit_and_wait_for_transaction(SubmitAndWaitForTransactionRequest {
        commands: Some(request("alice", Some("a"), 1, vec![counter(0), counter(10)])),
        transaction_format: None }).await.unwrap().into_inner();
    let t = r.transaction.unwrap();
    let ids: Vec<String> = t.events.iter().map(|e| match &e.event {
        Some(Event::Created(c)) => c.contract_id.clone(), other => panic!("{other:?}") }).collect();
    let (c1, c2) = (&ids[0], &ids[1]);

    let r = alice.submit.submit_and_wait_for_transaction(SubmitAndWaitForTransactionRequest {
        commands: Some(request("alice", Some("a"), 2, vec![
            exercise(c1, "IncrementOther", vec![("other", altcanton_model::Value::ContractId(c2.clone()))]),
            exercise(c1, "Increment", vec![])])),
        transaction_format: Some(ledger_effects_for(["alice"])) }).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.result.as_ref().unwrap().outcome).unwrap(), Outcome::Applied,
        "{}", r.result.unwrap().reason);
    let t = r.transaction.unwrap();
    let shape: Vec<(i32, String, Option<String>)> = t.events.iter().map(|e| match &e.event {
        Some(Event::Exercised(x)) => (x.node_id, x.choice.clone(),
            Some(match lc::guest_value(x.exercise_result.as_ref().unwrap()).unwrap() {
                altcanton_contract::Value::ContractId(id) => id, v => panic!("{v:?}") })),
        Some(Event::Created(c)) => (c.node_id, c.contract_id.clone(), None),
        other => panic!("{other:?}"),
    }).collect();
    let created = |n: i32| shape.iter().find(|s| s.0 == n).unwrap().1.clone();
    assert_eq!(shape.iter().map(|s| s.0).collect::<Vec<_>>(), vec![0, 1, 2, 3, 4]);
    assert_eq!(shape[0], (0, "IncrementOther".into(), Some(created(2))));
    assert_eq!(shape[1], (1, "Increment".into(), Some(created(2))));
    assert_eq!(shape[3], (3, "Increment".into(), Some(created(4))));
}

/// Q5: no migration. A store holding a transaction written without a participant offset
/// is refused at startup, rather than given an order across domains it never recorded.
#[tokio::test(flavor = "multi_thread")]
async fn a_store_written_before_offsets_is_refused_at_startup() {
    let server = TestServer::start().await;
    let uri = server.database("old").await;
    let store = ParticipantStore::connect("alice-node", &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    altcanton_store::testing::query(&store.inner, "CREATE transaction:['a', 7] SET domain = 'a'").await;
    let err = store.bootstrap().await.unwrap_err();
    assert!(err.to_string().contains("before participant offsets"), "{err}");
}

/// R2: a request ordered and rejected takes no offset. bob has no participant on `b`, so
/// alice-node abstains on the unassignment and the mediator rejects it; the next update
/// still takes offset 2.
#[tokio::test(flavor = "multi_thread")]
async fn a_rejected_request_takes_no_offset() {
    let (_s, mut nodes) = start_with(&["alice-node"], "alice=alice-node").await;
    let alice = &mut nodes[0];
    let shared = |amount| Shared { owner: "alice".into(), watcher: "bob".into(),
        amount: altcanton_contract::Int::new(amount) };
    let (_, t) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&shared(1)), None).await;
    let id = lc::created::<Shared>(&t.unwrap()).unwrap()[0].0.clone();
    let r = alice.submit.reassign(ReassignRequest { submitter: "alice".into(), contract_id: id.as_str().into(),
        target: "b".into(), seed: vec![2; 32], user_id: String::new() }).await.unwrap().into_inner();
    let un = r.unassign.unwrap();
    assert_eq!(Outcome::try_from(un.outcome).unwrap(), Outcome::Rejected, "{}", un.reason);
    assert_eq!(ledger_end(alice).await, 1);
    let (r, _) = submit_tx(alice, "alice", Some("a"), 3, lc::create_command(&shared(2)), None).await;
    assert_eq!(r.ledger_offset, 2);
}

/// R6's paging: more active contracts than one page holds come back once each.
#[tokio::test(flavor = "multi_thread")]
async fn the_acs_pages_past_its_page_size() {
    let (_s, mut nodes) = start(&["alice-node"]).await;
    let alice = &mut nodes[0];
    let creates = (0..130).map(|i| lc::create_command(&Private { owner: "alice".into(),
        amount: altcanton_contract::Int::new(i) })).collect();
    let r = alice.submit.submit_commands(request("alice", Some("a"), 1, creates)).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let all = acs(alice, r.ledger_offset, wildcard_for(["alice"])).await;
    let ids: std::collections::BTreeSet<_> = all.iter()
        .map(|c| c.created_event.as_ref().unwrap().contract_id.clone()).collect();
    assert_eq!((all.len(), ids.len()), (130, 130));
}

/// R7's race: an update applied after a live stream's read and before it waits is still
/// delivered, because the stream took its receiver before the first read. The hook holds
/// the stream in exactly that gap while a submission applies.
#[tokio::test(flavor = "multi_thread")]
async fn an_update_applied_between_the_read_and_the_wait_is_delivered() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (read_done, mut read_done_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let go = Arc::new(tokio::sync::Notify::new());
    let first = Arc::new(AtomicBool::new(true));
    let hook: altcanton_participant::ledger_api::AfterRead = {
        let go = go.clone();
        Arc::new(move || {
            let (go, first, read_done) = (go.clone(), first.clone(), read_done.clone());
            Box::pin(async move {
                if first.swap(false, Ordering::SeqCst) {
                    let _ = read_done.send(());
                    go.notified().await;
                }
            })
        })
    };
    let (_s, mut nodes) = start_hooked(&["alice-node"], MAP, Some(hook)).await;
    let alice = &mut nodes[0];
    let mut live = alice.updates.get_updates(pb::GetUpdatesRequest { begin_exclusive: 0, end_inclusive: None,
        update_format: Some(all_of(&["alice"])) }).await.unwrap().into_inner();
    read_done_rx.recv().await.expect("the stream read the empty ledger");

    let shared = Shared { owner: "alice".into(), watcher: "bob".into(), amount: altcanton_contract::Int::new(5) };
    let (r, _) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&shared), None).await;
    go.notify_one();
    let got = tokio::time::timeout(Duration::from_secs(10), live.next()).await
        .expect("the update applied in the gap is delivered").unwrap().unwrap().update.unwrap();
    assert_eq!(offset_of(&got), r.ledger_offset);
}

/// A format for `parties`, each with one template filter per entry, each asking for the blob
/// as its flag says.
fn templates_for(parties: &[&str], filters: &[(&str, bool)]) -> pb::EventFormat {
    let f = pb::Filters { cumulative: filters.iter().map(|(name, blob)| pb::CumulativeFilter { identifier_filter: Some(
        pb::cumulative_filter::IdentifierFilter::TemplateFilter(pb::TemplateFilter {
            template_id: Some(altcanton_proto::transaction::CodeRef { module: "disclosure".into(), name: (*name).into() }),
            include_created_event_blob: *blob })) }).collect() };
    pb::EventFormat { filters_by_party: parties.iter().map(|p| (p.to_string(), f.clone())).collect(),
        filters_for_any_party: None, verbose: false }
}

/// The blob on the created event of contract `id` in `t`.
fn blob_in(t: &pb::Transaction, id: &str) -> Vec<u8> {
    t.events.iter().find_map(|e| match &e.event {
        Some(Event::Created(c)) if c.contract_id == id => Some(c.created_event_blob.clone()),
        _ => None,
    }).unwrap_or_else(|| panic!("{id} is not created in {t:?}"))
}

fn blob_of<'a>(acs: &'a [pb::ActiveContract], id: &str) -> &'a [u8] {
    &acs.iter().find(|c| c.created_event.as_ref().unwrap().contract_id == id)
        .unwrap_or_else(|| panic!("{id} is not in the ACS")).created_event.as_ref().unwrap().created_event_blob
}

/// #316 (D1, D2, D14's read half). A created event carries the contract's disclosable form
/// exactly when a matching filter asks for it, on `GetActiveContracts`, `GetUpdates` under
/// either shape, the by-offset and by-id reads and an assignment's event. The blob is the
/// contract as created: it decodes, its id recomputes, and both stakeholders' participants
/// hand out the same bytes. A reassignment, which rewrites the stored row, leaves it
/// authentic.
#[tokio::test(flavor = "multi_thread")]
async fn a_created_event_carries_its_blob_only_when_a_filter_asks() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let shared = Shared { owner: "alice".into(), watcher: "bob".into(), amount: altcanton_contract::Int::new(41) };
    let private = Private { owner: "alice".into(), amount: altcanton_contract::Int::new(9) };
    let (r1, t1) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&shared),
        Some(pb::TransactionFormat { event_format: Some(lc::with_blobs(wildcard_for(["alice"]))),
            transaction_shape: pb::TransactionShape::AcsDelta as i32 })).await;
    let (r2, _) = submit_tx(alice, "alice", Some("a"), 2, lc::create_command(&private), None).await;
    let shared_id = lc::created::<Shared>(t1.as_ref().unwrap()).unwrap()[0].0.as_str().to_string();
    // The submission's own read-back carries it when its format asks.
    let from_submit = blob_in(t1.as_ref().unwrap(), &shared_id);

    // Without the flag, no blob anywhere.
    let plain = acs(alice, 2, wildcard_for(["alice"])).await;
    assert_eq!(plain.len(), 2);
    assert!(plain.iter().all(|c| c.created_event.as_ref().unwrap().created_event_blob.is_empty()));
    let err = lc::blob_contract(plain[0].created_event.as_ref().unwrap()).unwrap_err();
    assert!(err.contains("without its blob"), "{err}");

    // With it, the blob is the contract as created.
    let asked = acs(alice, 2, lc::with_blobs(wildcard_for(["alice"]))).await;
    let ev = asked.iter().map(|c| c.created_event.as_ref().unwrap())
        .find(|e| e.contract_id == shared_id).unwrap();
    let c = lc::blob_contract(ev).unwrap();
    assert_eq!(c.contract_id.0, shared_id);
    assert_eq!((c.code_ref.module.as_str(), c.code_ref.name.as_str()), ("disclosure", "Shared"));
    assert_eq!(c.signatories, vec![altcanton_model::PartyId("alice".into())]);
    assert_eq!(c.observers, vec![altcanton_model::PartyId("bob".into())]);
    assert_eq!(c.created_at, t1.as_ref().unwrap().effective_at, "created at the creating transaction's ledger time");
    assert_eq!(c.package.0.to_vec(), ev.package);
    assert_eq!(c.arguments.0.get("amount"), Some(&altcanton_model::Value::Int64(41)));
    assert_eq!(from_submit, ev.created_event_blob, "the read-back and the ACS give one blob");
    let private_id = r2_private_id(alice, &r2).await;
    assert!(!blob_of(&asked, &private_id).is_empty());

    // bob-node, the observer's participant, hands out the same bytes.
    wait_end(bob, 1).await;
    let bob_acs = acs(bob, 1, lc::with_blobs(wildcard_for(["bob"]))).await;
    assert_eq!(blob_of(&bob_acs, &shared_id), ev.created_event_blob.as_slice());

    // Per template filter: only the filter that asks gets it. Shared asks, Private does not.
    let mixed = acs(alice, 2, templates_for(&["alice"], &[("Shared", true), ("Private", false)])).await;
    assert_eq!(mixed.len(), 2);
    assert_eq!(blob_of(&mixed, &shared_id), ev.created_event_blob.as_slice());
    assert!(blob_of(&mixed, &private_id).is_empty(), "the Private filter did not ask");

    // Two filters matching one event are ORed: a wildcard without the flag beside a
    // template filter with it.
    let mut ored = templates_for(&["alice"], &[("Shared", true)]);
    ored.filters_by_party.get_mut("alice").unwrap().cumulative.push(pb::CumulativeFilter { identifier_filter: Some(
        pb::cumulative_filter::IdentifierFilter::WildcardFilter(pb::WildcardFilter { include_created_event_blob: false })) });
    let ored = acs(alice, 2, ored).await;
    assert_eq!(blob_of(&ored, &shared_id), ev.created_event_blob.as_slice());
    assert!(blob_of(&ored, &private_id).is_empty());

    // Across parties too: on bob-node alice is not hosted, so only bob's flag can count.
    let mut by_two = wildcard_for(["alice", "bob"]);
    by_two.filters_by_party.insert("bob".into(), lc::with_blobs(wildcard_for(["bob"])).filters_by_party["bob"].clone());
    assert_eq!(blob_of(&acs(bob, 1, by_two).await, &shared_id), ev.created_event_blob.as_slice());
    // Only the parties that see the event count: bob asks, but bob does not see Private.
    let mut unseen = wildcard_for(["alice", "bob"]);
    unseen.filters_by_party.insert("bob".into(), lc::with_blobs(wildcard_for(["bob"])).filters_by_party["bob"].clone());
    let unseen = acs(alice, 2, unseen).await;
    assert!(blob_of(&unseen, &private_id).is_empty(), "bob's flag does not reach a contract bob does not see");
    // And through filters_for_any_party.
    let any = pb::EventFormat { filters_by_party: Default::default(),
        filters_for_any_party: Some(lc::with_blobs(wildcard_for(["x"])).filters_by_party["x"].clone()), verbose: false };
    assert_eq!(blob_of(&acs(alice, 2, any).await, &shared_id), ev.created_event_blob.as_slice());

    // GetUpdates, both shapes, and the point reads.
    for shape in [pb::TransactionShape::AcsDelta, pb::TransactionShape::LedgerEffects] {
        let f = |blobs: bool| txs_of(pb::TransactionFormat { event_format: Some(if blobs {
            lc::with_blobs(wildcard_for(["alice"])) } else { wildcard_for(["alice"]) }), transaction_shape: shape as i32 });
        let with = updates(alice, 0, 1, f(true)).await;
        assert_eq!(blob_in(transaction(&with[0]), &shared_id), ev.created_event_blob, "{shape:?}");
        let without = updates(alice, 0, 1, f(false)).await;
        assert!(blob_in(transaction(&without[0]), &shared_id).is_empty(), "{shape:?}");
        let by_id = alice.updates.get_update_by_id(pb::GetUpdateByIdRequest { update_id: r1.update_id.clone(),
            update_format: Some(f(true)) }).await.unwrap().into_inner();
        let Some(pb::get_update_response::Update::Transaction(t)) = by_id.update else { panic!("a transaction") };
        assert_eq!(blob_in(&t, &shared_id), ev.created_event_blob, "{shape:?}");
        let by_offset = alice.updates.get_update_by_offset(pb::GetUpdateByOffsetRequest { offset: 1,
            update_format: Some(f(true)) }).await.unwrap().into_inner();
        assert_eq!(by_offset, pb::GetUpdateResponse { update: Some(pb::get_update_response::Update::Transaction(t)) });
    }

    // Reassigned to `b`: the ACS entry there, and the assignment's created event, carry the
    // same blob, still authentic, because a contract's id never changes when it moves.
    let r = alice.submit.reassign(ReassignRequest { submitter: "alice".into(), contract_id: shared_id.clone(),
        target: "b".into(), seed: vec![4; 32], user_id: String::new() }).await.unwrap().into_inner();
    let assign = r.assign.unwrap();
    assert_eq!(Outcome::try_from(assign.outcome).unwrap(), Outcome::Applied, "{}", assign.reason);
    let moved = acs(alice, assign.ledger_offset, lc::with_blobs(wildcard_for(["alice"]))).await;
    let entry = moved.iter().find(|c| c.created_event.as_ref().unwrap().contract_id == shared_id).unwrap();
    assert_eq!((entry.domain.as_str(), entry.reassignment_counter), ("b", 1));
    assert_eq!(entry.created_event.as_ref().unwrap().created_event_blob, ev.created_event_blob);
    lc::blob_contract(entry.created_event.as_ref().unwrap()).unwrap();
    let reassignments = |blobs: bool| pb::UpdateFormat { include_transactions: None,
        include_reassignments: Some(if blobs { lc::with_blobs(wildcard_for(["alice"])) } else { wildcard_for(["alice"]) }) };
    for (blobs, want) in [(true, ev.created_event_blob.clone()), (false, Vec::new())] {
        let ups = updates(alice, assign.ledger_offset - 1, assign.ledger_offset, reassignments(blobs)).await;
        let Some(pb::get_updates_response::Update::Reassignment(re)) = ups.last() else { panic!("{ups:?}") };
        let Some(pb::reassignment::Event::Assigned(a)) = &re.event else { panic!("the assignment: {re:?}") };
        assert_eq!(a.created_event.as_ref().unwrap().created_event_blob, want, "blobs {blobs}");
    }
}

/// #382: a contract whose stakeholder lists name a party twice is exercised from another
/// participant, and its blob authenticates. `Joint`'s issuer is also its owner (alice) and its
/// watcher list names bob twice. Each store writes one edge per party, so every copy read back
/// carries `[alice]` and `[bob]`; before the fix the id was derived over the lists as the guest
/// returned them, and alice's participant refused bob's exercise because its input did not
/// derive its id (`contract_id`).
#[tokio::test(flavor = "multi_thread")]
async fn a_party_named_twice_is_one_stakeholder_across_participants() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let joint = Joint { issuer: "alice".into(), owner: "alice".into(), watchers: vec!["bob".into(), "bob".into()],
        amount: altcanton_contract::Int::new(1) };
    let (_, t) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&joint), Some(pb::TransactionFormat {
        event_format: Some(wildcard_for(["alice"])), transaction_shape: pb::TransactionShape::AcsDelta as i32 })).await;
    let cid = lc::created::<Joint>(t.as_ref().unwrap()).unwrap().remove(0).0;
    wait_end(bob, 1).await;

    // bob's participant reads the input from its own store; alice's, a signatory's host,
    // confirms it only if the copy's id recomputes.
    let (r, _) = submit_tx(bob, "bob", Some("a"), 2, lc::exercise_command(&cid, &Nudge), None).await;
    wait_end(alice, 2).await;

    // The successor's blob authenticates on both participants, and names each party once.
    for (n, party, at) in [(&mut *alice, "alice", 2), (&mut *bob, "bob", r.ledger_offset)] {
        let held = acs(n, at, lc::with_blobs(wildcard_for([party]))).await;
        assert_eq!(held.len(), 1, "{party}: the nudged contract replaced the first one");
        let c = lc::blob_contract(held[0].created_event.as_ref().unwrap()).unwrap();
        assert_eq!((c.signatories, c.observers), (vec![altcanton_model::PartyId("alice".into())],
            vec![altcanton_model::PartyId("bob".into())]), "{party}");
        assert_eq!(c.arguments.0.get("amount"), Some(&altcanton_model::Value::Int64(2)), "{party}");
    }
}

/// The id of the `Private` contract the second submission created, read back from alice's ACS.
async fn r2_private_id(alice: &mut Node, r2: &SubmitCommandsResponse) -> String {
    let at = r2.ledger_offset;
    acs(alice, at, lc::template_for::<Private>(["alice"])).await[0].created_event.as_ref().unwrap().contract_id.clone()
}

/// `blob_contract`'s two refusals beyond a missing blob: a blob whose fields do not derive
/// its id, and an authentic blob of another contract under this event's id.
#[test]
fn blob_contract_refuses_a_forged_blob_and_another_contracts_blob() {
    use altcanton_proto::confirmation::encode_contract_blob;
    let mut c = altcanton_validation::InputContract {
        contract_id: altcanton_model::ContractId(String::new()),
        salt: altcanton_model::Salt([5; 32]), created_at: 1_764_000_000_000_001,
        package: altcanton_model::PackageId([9; 32]), code_ref: altcanton_model::CodeRef::new("disclosure", "Shared"),
        signatories: vec![altcanton_model::PartyId("alice".into())],
        observers: vec![altcanton_model::PartyId("bob".into())],
        arguments: altcanton_model::fm!{"amount" => 3i64},
    };
    c.contract_id = c.derived_id();
    let event = |id: &str, blob: Vec<u8>| pb::CreatedEvent { contract_id: id.into(), created_event_blob: blob,
        ..Default::default() };
    assert_eq!(lc::blob_contract(&event(&c.contract_id.0, encode_contract_blob(&c))).unwrap(), c);
    let mut forged = c.clone();
    forged.arguments = altcanton_model::fm!{"amount" => 300i64};
    let err = lc::blob_contract(&event(&c.contract_id.0, encode_contract_blob(&forged))).unwrap_err();
    assert!(err.contains("do not derive its id"), "{err}");
    let err = lc::blob_contract(&event("someone-else", encode_contract_blob(&c))).unwrap_err();
    assert!(err.contains("the blob is of contract"), "{err}");
}
