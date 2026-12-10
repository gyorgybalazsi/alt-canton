//! #316 stage 2, explicit disclosure on the submit side (the design's D3 to D8, D14), end to end:
//! two participants on two in-process synchronizers, as `read_api.rs` runs them. alice, the
//! organizer, is hosted on `alice-node` and bob, the buyer, on `bob-node`, on both domains. alice's
//! `TicketRules` and `TicketVoucher` name no observer, so bob-node never stores them; bob uses them
//! with the blob alice read from her own active contracts. Needs the `surreal` program and the
//! WASM fixtures; run with `-- --test-threads=1`.

use altcanton_chain::Delivery;
use altcanton_contract::{ContractId, Int};
use altcanton_model::{DomainId, Topology};
use altcanton_participant::client;
use altcanton_participant::ledger_api::LedgerApi;
use altcanton_participant::ledger_client::{self as lc, ledger_effects_for, template_for};
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::Topologies;
use altcanton_proto::confirmation::{decode_contract_blob, encode_contract_blob};
use altcanton_proto::ledger::{self as pb, event::Event, state_service_client::StateServiceClient,
    state_service_server::StateServiceServer, update_service_client::UpdateServiceClient,
    update_service_server::UpdateServiceServer};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{Command, DisclosedContract, ExecuteRequest, Outcome, ReassignRequest,
    SubmitAndWaitForTransactionRequest, SubmitCommandsRequest, SubmitCommandsResponse};
use altcanton_proto::SequencerServer;
use altcanton_store::testing::TestServer;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use ticket_lib::{Cash, Decimal, Purchase, Redeem, TicketAgreement, TicketRules, TicketVoucher};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::{Channel, Server};

const TICKET_WASM: &str = "../altcanton-execution/tests/fixtures/ticket.wasm";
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

/// carol, an external party on bob-node: her wallet holds the only copy of her key (D12).
fn carol_key() -> altcanton_validation::topology::SigningKey {
    altcanton_validation::testing::member_key("carol's wallet")
}

fn carol() -> altcanton_model::PartyId {
    altcanton_model::PartyId::with_fingerprint("carol", &altcanton_validation::signature::public_key(&carol_key()))
}

/// The map, keyed and vetted, with carol's key and her hosting on bob-node folded at 0, so they
/// take effect from 1: a test that uses carol orders something on her domain first.
fn keyed(t: Topology) -> Topology {
    use altcanton_model::topology::{Mapping, Op, PartyKeys, TopologyTransaction};
    let mut t = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(t));
    for mapping in [Mapping::PartyKey { party: carol(),
            keys: PartyKeys::single(altcanton_validation::signature::public_key(&carol_key())) },
        Mapping::single_host(carol(), "bob-node")]
    {
        t.fold(0, TopologyTransaction { op: Op::Replace, serial: 1, mapping }).unwrap();
    }
    t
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
    start_full(nodes, map_b, hook, None).await
}

/// Holds one node's mediator messages on domain `a` back, once armed, until the node has
/// been delivered `release_after` assignments from `bob-node` on domain `b` since arming
/// (issue #419). The first assignment may reach the node before the unassignment's verdict
/// does; either way the verdict is held from its arrival. A held message holds every later one on `a` behind it, as the stream is
/// read in order. Only an envelope that decodes as an assignment counts, so neither a
/// transaction nor a commitment from `bob-node` can open the gate.
#[derive(Clone)]
struct Gate {
    armed: Arc<std::sync::atomic::AtomicBool>,
    holding: Arc<std::sync::atomic::AtomicBool>,
    assignments_since_armed: Arc<std::sync::atomic::AtomicUsize>,
    open: tokio::sync::watch::Sender<bool>,
    release_after: usize,
}

impl Gate {
    fn new(release_after: usize) -> Gate {
        Gate { armed: Arc::default(), holding: Arc::default(), assignments_since_armed: Arc::default(),
            open: tokio::sync::watch::channel(false).0, release_after }
    }
    fn arm(&self) { self.armed.store(true, std::sync::atomic::Ordering::SeqCst); }
    fn armed(&self) -> bool { self.armed.load(std::sync::atomic::Ordering::SeqCst) }
    fn held(&self) -> bool { self.holding.load(std::sync::atomic::Ordering::SeqCst) }
    fn assignments_since_armed(&self) -> usize {
        self.assignments_since_armed.load(std::sync::atomic::Ordering::SeqCst)
    }
}

fn is_assignment(d: &Delivery) -> bool {
    d.message.envelopes.iter().any(|e| altcanton_proto::confirmation::decode_reassignment_envelope_bytes(&e.payload)
        .is_ok_and(|r| !r.view.is_unassign()))
}

type Deliveries = std::pin::Pin<Box<dyn tokio_stream::Stream<Item = Result<Delivery, tonic::Status>> + Send>>;

/// `stream`, the gated node's stream for domain `name`, under `gate`.
fn gated(name: &str, stream: Deliveries, gate: Gate) -> Deliveries {
    use std::sync::atomic::Ordering::SeqCst;
    let on_a = name == "a";
    Box::pin(stream.then(move |item| {
        let gate = gate.clone();
        async move {
            if let Ok(d) = &item && gate.armed() {
                if on_a && d.message.sender == "med-a" && !*gate.open.borrow() {
                    gate.holding.store(true, SeqCst);
                    let mut open = gate.open.subscribe();
                    let _ = open.wait_for(|o| *o).await;
                } else if !on_a && d.message.sender == "bob-node" && !*gate.open.borrow() && is_assignment(d)
                    && gate.assignments_since_armed.fetch_add(1, SeqCst) + 1 >= gate.release_after
                {
                    gate.open.send_replace(true);
                }
            }
            item
        }
    }))
}

/// [`start_hooked`], with `gate` on the node it names.
async fn start_full(nodes: &[&str], map_b: &str, hook: Option<altcanton_participant::ledger_api::AfterRead>,
    gate: Option<(&str, Gate)>) -> (TestServer, Vec<Node>)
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
            let stream: Deliveries = Box::pin(run::subscribe(&mut c, node).await.unwrap()
                .map(|i| i.map(Delivery::from)));
            let stream = match &gate {
                Some((n, g)) if n == node => gated(name, stream, g.clone()),
                _ => stream,
            };
            streams.push((named(name), stream));
            routes.insert(named(name), Route { mediator: mediator.to_string(), orderer: c.clone(),
                topology_key: altcanton_validation::testing::topology_public(),
                signer: altcanton_validation::testing::signer(node) });
            genesis.push((named(name), map.clone()));
            submit_routes.insert(named(name), SubmitRoute { orderer: c, mediator: mediator.to_string(),
                signer: altcanton_validation::testing::signer(node) });
        }
        let topologies = Topologies::from_genesis(genesis);
        let components = vec![("ticket".to_string(), TICKET_WASM.into())];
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
    SubmitCommandsRequest { disclosed_contracts: vec![], user_id: String::new(), command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: domain.map(String::from), act_as: vec![party.into()], seed: vec![seed; 32], commands }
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

async fn ledger_end(n: &mut Node) -> i64 {
    n.state.get_ledger_end(pb::GetLedgerEndRequest {}).await.unwrap().into_inner().offset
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

fn dec(n: i64) -> Decimal { Decimal::from_int(Int::new(n)) }

/// Submits `commands` with `disclosed` attached, and waits for the outcome.
async fn submit_with(n: &mut Node, party: &str, domain: Option<&str>, seed: u8, commands: Vec<Command>,
    disclosed: Vec<DisclosedContract>) -> Result<(SubmitCommandsResponse, Option<pb::Transaction>), tonic::Status>
{
    let mut req = request(party, domain, seed, commands);
    req.disclosed_contracts = disclosed;
    let r = n.submit.submit_and_wait_for_transaction(SubmitAndWaitForTransactionRequest {
        commands: Some(req), transaction_format: Some(ledger_effects_for([party])),
    }).await?.into_inner();
    Ok((r.result.expect("a result"), r.transaction))
}

fn outcome(r: &SubmitCommandsResponse) -> Outcome { Outcome::try_from(r.outcome).unwrap() }

/// alice's active contracts of template `T`, read with their blobs.
async fn alice_acs<T: altcanton_contract::Template>(alice: &mut Node) -> Vec<pb::ActiveContract> {
    let end = ledger_end(alice).await;
    acs(alice, end, lc::with_blobs(template_for::<T>(["alice"]))).await
}

fn entry<'a>(acs: &'a [pb::ActiveContract], id: &str) -> &'a pb::ActiveContract {
    acs.iter().find(|c| c.created_event.as_ref().unwrap().contract_id == id)
        .unwrap_or_else(|| panic!("{id} is not in the ACS"))
}

/// alice creates rules on `domain` at `price`, and cash she issues to bob there; bob-node holds
/// the cash and not the rules. Returns the rules' id and the cash's.
async fn rules_and_cash(alice: &mut Node, bob: &mut Node, domain: &str, price: i64, seed: u8)
    -> (ContractId<TicketRules>, ContractId<Cash>)
{
    let (_, t) = submit_tx(alice, "alice", Some(domain), seed, lc::create_command(&TicketRules {
        organizer: "alice".into(), bank: "alice".into(), price: dec(price) }), Some(ledger_effects_for(["alice"]))).await;
    let rules = lc::created::<TicketRules>(&t.unwrap()).unwrap()[0].0.clone();
    let (r, t) = submit_tx(alice, "alice", Some(domain), seed.wrapping_add(100), lc::create_command(&Cash {
        issuer: "alice".into(), owner: "bob".into(), amount: dec(price) }), Some(ledger_effects_for(["alice"]))).await;
    let cash = lc::created::<Cash>(&t.unwrap()).unwrap()[0].0.clone();
    wait_update(bob, &r.update_id).await;
    (rules, cash)
}

/// Waits until `n` has applied the update `id` names.
async fn wait_update(n: &mut Node, id: &str) {
    let any = pb::UpdateFormat { include_transactions: Some(pb::TransactionFormat {
        event_format: Some(pb::EventFormat { filters_by_party: Default::default(),
            filters_for_any_party: Some(pb::Filters::default()), verbose: false }),
        transaction_shape: pb::TransactionShape::LedgerEffects as i32 }), include_reassignments: None };
    for _ in 0..200 {
        match n.updates.get_update_by_id(pb::GetUpdateByIdRequest { update_id: id.to_string(),
            update_format: Some(any.clone()) }).await
        {
            Ok(_) => return,
            Err(s) if s.code() == tonic::Code::NotFound => tokio::time::sleep(Duration::from_millis(50)).await,
            Err(s) => panic!("{s}"),
        }
    }
    panic!("{id} was never applied");
}

async fn reassign(n: &mut Node, party: &str, id: &str, target: &str, seed: u8) {
    let r = n.submit.reassign(ReassignRequest { user_id: String::new(), submitter: party.into(), contract_id: id.into(),
        target: target.into(), seed: vec![seed; 32] }).await.unwrap().into_inner();
    let (un, assign) = (r.unassign.unwrap(), r.assign.unwrap());
    assert_eq!((Outcome::try_from(un.outcome).unwrap(), Outcome::try_from(assign.outcome).unwrap()),
        (Outcome::Applied, Outcome::Applied), "{} {}", un.reason, assign.reason);
}

fn purchase(rules: &ContractId<TicketRules>, cash: &ContractId<Cash>) -> Command {
    lc::exercise_command(rules, &Purchase { buyer: "bob".into(), cash_id: cash.clone() })
}

/// The rules bob's participant lists as active.
async fn bobs_rules(bob: &mut Node) -> Vec<pb::ActiveContract> {
    let end = ledger_end(bob).await;
    acs(bob, end, template_for::<TicketRules>(["bob"])).await
}

/// The tickets bob's participant lists as active.
async fn bobs_tickets(bob: &mut Node) -> usize {
    let end = ledger_end(bob).await;
    acs(bob, end, template_for::<TicketAgreement>(["bob"])).await.len()
}

/// The round trip (§7's first test; acceptance criteria 2 and 3). alice reads her rules with
/// their blob; read without the flag, the blob is empty. bob-node, which holds no copy of the
/// rules, buys a ticket under them with the blob attached, and the request commits. bob reads
/// the exercise under `LEDGER_EFFECTS`, and nothing about the rules enters his active
/// contracts (D10). The rules stay active for the next buyer.
#[tokio::test(flavor = "multi_thread")]
async fn a_participant_that_holds_no_copy_exercises_a_disclosed_contract() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (rules, cash) = rules_and_cash(alice, bob, "a", 10, 1).await;

    let end = ledger_end(alice).await;
    let plain = acs(alice, end, template_for::<TicketRules>(["alice"])).await;
    assert!(entry(&plain, rules.as_str()).created_event.as_ref().unwrap().created_event_blob.is_empty(),
        "read without the flag, the blob is empty");
    let with = alice_acs::<TicketRules>(alice).await;
    let disclosed = lc::disclose(entry(&with, rules.as_str())).unwrap();
    assert_eq!((disclosed.domain.as_deref(), disclosed.reassignment_counter), (Some("a"), Some(0)));
    assert!(bobs_rules(bob).await.is_empty(),
        "bob-node holds no copy of the rules");

    let (r, t) = submit_with(bob, "bob", None, 2, vec![purchase(&rules, &cash)], vec![disclosed]).await.unwrap();
    assert_eq!(outcome(&r), Outcome::Applied, "{}", r.reason);
    assert_eq!(r.domain, "a", "the disclosed contract's domain routes the request");
    let t = t.expect("the applied transaction");
    let Some(Event::Exercised(x)) = &t.events[0].event else { panic!("the root is the exercise: {t:?}") };
    assert_eq!((x.contract_id.as_str(), x.choice.as_str(), x.consuming), (rules.as_str(), "Purchase", false));
    let tickets = lc::exercise_results::<ContractId<TicketAgreement>>(&t, "Purchase").unwrap();
    assert_eq!(tickets.len(), 1);
    assert_eq!(bobs_tickets(bob).await, 1);
    assert!(bobs_rules(bob).await.is_empty(),
        "D10: the submitter stores nothing of the disclosed contract");
    // The organizer, a confirmer through the rules' signatory, applied the same transaction.
    wait_update(alice, &r.update_id).await;
    assert!(alice_acs::<TicketRules>(alice).await.iter()
        .any(|c| c.created_event.as_ref().unwrap().contract_id == rules.as_str()), "Purchase is nonconsuming");
}

/// §7: the same request without the blob fails before ordering, naming the contract, as today.
/// And a disclosed contract the commands never read changes nothing (D6): a forged one, which
/// would fail authentication if it were read (Q2), rides along unused and the request commits.
#[tokio::test(flavor = "multi_thread")]
async fn without_the_blob_the_request_fails_and_an_unused_disclosure_changes_nothing() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (rules, cash) = rules_and_cash(alice, bob, "a", 10, 1).await;
    let err = submit_with(bob, "bob", None, 2, vec![purchase(&rules, &cash)], vec![]).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::NotFound, "{err}");
    assert!(err.message().contains(rules.as_str()), "{err}");
    assert_eq!(ledger_end(alice).await, 2, "nothing was ordered");

    // A voucher bob does not use, its blob forged.
    let (_, t) = submit_tx(alice, "alice", Some("a"), 3, lc::create_command(&TicketVoucher {
        organizer: "alice".into() }), None).await;
    let _ = t;
    let vouchers = alice_acs::<TicketVoucher>(alice).await;
    let mut unused = lc::disclose(&vouchers[0]).unwrap();
    let mut forged = decode_contract_blob(&unused.created_event_blob).unwrap();
    forged.salt = altcanton_model::Salt([7; 32]);
    unused.created_event_blob = encode_contract_blob(&forged);
    let rules_blob = lc::disclose(entry(&alice_acs::<TicketRules>(alice).await, rules.as_str())).unwrap();
    let (r, _) = submit_with(bob, "bob", None, 4, vec![purchase(&rules, &cash)], vec![unused, rules_blob])
        .await.unwrap();
    assert_eq!(outcome(&r), Outcome::Applied, "{}", r.reason);
}

/// §7, a forged blob: one argument changed, the id kept. The submitter recomputes the id of
/// every disclosed contract interpretation reads (Q2) and refuses the request before ordering,
/// as `INVALID_ARGUMENT` naming it. Sabotage row (PR body): with the check off, the request is
/// ordered and alice's host rejects it as `contract_id`, the recipients' own authentication.
#[tokio::test(flavor = "multi_thread")]
async fn a_forged_blob_is_refused_before_ordering() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (rules, _) = rules_and_cash(alice, bob, "a", 10, 1).await;
    // The rules at a price of 1, under the real rules' id, and cash of 1 to pay with, so the
    // forged copy interprets cleanly and only its id gives it away.
    let mut d = lc::disclose(entry(&alice_acs::<TicketRules>(alice).await, rules.as_str())).unwrap();
    let (_, t) = submit_tx(alice, "alice", Some("a"), 9, lc::create_command(&TicketRules {
        organizer: "alice".into(), bank: "alice".into(), price: dec(1) }), Some(ledger_effects_for(["alice"]))).await;
    let cheap = lc::created::<TicketRules>(&t.unwrap()).unwrap()[0].0.clone();
    let cheap = lc::disclose(entry(&alice_acs::<TicketRules>(alice).await, cheap.as_str())).unwrap();
    let mut forged = decode_contract_blob(&d.created_event_blob).unwrap();
    forged.arguments = decode_contract_blob(&cheap.created_event_blob).unwrap().arguments;
    assert_ne!(forged.derived_id(), forged.contract_id);
    d.created_event_blob = encode_contract_blob(&forged);
    let (r, t) = submit_tx(alice, "alice", Some("a"), 10, lc::create_command(&Cash {
        issuer: "alice".into(), owner: "bob".into(), amount: dec(1) }), Some(ledger_effects_for(["alice"]))).await;
    let cash = lc::created::<Cash>(&t.unwrap()).unwrap()[0].0.clone();
    wait_update(bob, &r.update_id).await;
    let before = ledger_end(alice).await;
    let err = submit_with(bob, "bob", None, 2, vec![purchase(&rules, &cash)], vec![d]).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument, "{err}");
    assert!(err.message().contains(rules.as_str()) && err.message().contains("does not authenticate"), "{err}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(ledger_end(alice).await, before, "nothing was ordered");
}

/// §7, a fabricated contract: a fresh salt, alice as signatory, never created, and its id
/// derives correctly, so it passes the submitter's authentication. It is ordered, and alice's
/// host, which hosts a confirming stakeholder of it and never stored it, rejects it as
/// `consistency` (D9): integrity is not existence. Nothing commits. Sabotage row (PR body):
/// with D9's check passing unknown inputs, the request commits.
#[tokio::test(flavor = "multi_thread")]
async fn a_fabricated_contract_is_rejected_by_its_signatorys_host() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (rules, cash) = rules_and_cash(alice, bob, "a", 10, 1).await;
    let mut d = lc::disclose(entry(&alice_acs::<TicketRules>(alice).await, rules.as_str())).unwrap();
    let mut minted = decode_contract_blob(&d.created_event_blob).unwrap();
    minted.salt = altcanton_model::Salt([42; 32]);
    let minted = altcanton_validation::testing::authentic(minted);
    d.created_event_blob = encode_contract_blob(&minted);
    d.contract_id = minted.contract_id.0.clone();
    let fake: ContractId<TicketRules> = ContractId::new(minted.contract_id.0.clone());
    let (r, _) = submit_with(bob, "bob", None, 2, vec![purchase(&fake, &cash)], vec![d]).await.unwrap();
    assert_eq!(outcome(&r), Outcome::Rejected, "{}", r.reason);
    assert!(r.reason.contains("consistency"), "{}", r.reason);
    assert_eq!(bobs_tickets(bob).await, 0, "nothing commits");
}

/// §7, an archived contract's blob: alice redeems her own voucher, and bob then redeems it with
/// the blob read before. The request is ordered (the nullifier was released with the first
/// verdict), and alice's host, which holds the voucher archived, rejects it as `consistency`.
#[tokio::test(flavor = "multi_thread")]
async fn an_archived_contracts_blob_is_rejected_by_its_signatorys_host() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (_, t) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&TicketVoucher {
        organizer: "alice".into() }), Some(ledger_effects_for(["alice"]))).await;
    let voucher = lc::created::<TicketVoucher>(&t.unwrap()).unwrap()[0].0.clone();
    let d = lc::disclose(entry(&alice_acs::<TicketVoucher>(alice).await, voucher.as_str())).unwrap();
    submit_tx(alice, "alice", Some("a"), 2, lc::exercise_command(&voucher, &Redeem { holder: "alice".into() }),
        None).await;
    let (r, _) = submit_with(bob, "bob", None, 3,
        vec![lc::exercise_command(&voucher, &Redeem { holder: "bob".into() })], vec![d]).await.unwrap();
    assert_eq!(outcome(&r), Outcome::Rejected, "{}", r.reason);
    assert!(r.reason.contains("consistency"), "{}", r.reason);
    assert_eq!(bobs_tickets(bob).await, 0);
}

/// §7 and D8: a consuming choice on a disclosed contract reassigned once. The voucher moves from
/// `a` to `b`, so its counter is 1; bob's participant, which does not hold it, declares the
/// nullifier from the disclosed counter. First with the counter sent as 0: every holder recomputes
/// the nullifier from its own counter and rejects the request as `undeclared_consumption` (the
/// sabotage the design names, asserted here as a test). Then with the counter from
/// `ActiveContract`, through `Prepare` and `Execute`, which keeps it in the prepared request
/// for order time: it commits, on `b`, which the disclosure names.
#[tokio::test(flavor = "multi_thread")]
async fn a_consumed_disclosed_contract_declares_the_disclosed_counter() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (_, t) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&TicketVoucher {
        organizer: "alice".into() }), Some(ledger_effects_for(["alice"]))).await;
    let voucher = lc::created::<TicketVoucher>(&t.unwrap()).unwrap()[0].0.clone();
    reassign(alice, "alice", voucher.as_str(), "b", 2).await;
    let d = lc::disclose(entry(&alice_acs::<TicketVoucher>(alice).await, voucher.as_str())).unwrap();
    assert_eq!((d.domain.as_deref(), d.reassignment_counter), (Some("b"), Some(1)),
        "a non-zero counter, so a dropped field cannot read as correct");
    let redeem = || lc::exercise_command(&voucher, &Redeem { holder: "bob".into() });

    let mut wrong = d.clone();
    wrong.reassignment_counter = Some(0);
    let (r, _) = submit_with(bob, "bob", None, 3, vec![redeem()], vec![wrong]).await.unwrap();
    assert_eq!(outcome(&r), Outcome::Rejected, "{}", r.reason);
    assert!(r.reason.contains("undeclared_consumption"), "{}", r.reason);

    let mut req = request("bob", None, 4, vec![redeem()]);
    req.disclosed_contracts = vec![d];
    let prepared = bob.submit.prepare(req).await.unwrap().into_inner();
    assert_eq!(prepared.domain, "b");
    let r = bob.submit.execute(ExecuteRequest { user_id: String::new(), domain: prepared.domain, root_hash: prepared.root_hash,
        party_signatures: vec![] }).await.unwrap().into_inner();
    assert_eq!(outcome(&r), Outcome::Applied, "{}", r.reason);
    assert_eq!(bobs_tickets(bob).await, 1);
}

/// §7, routing (D7). Two used disclosed contracts naming different domains are refused, and so
/// is one naming a domain other than the request's; both as `INVALID_ARGUMENT`, before anything
/// is ordered. Then rules disclosed on `b` pull bob's cash, held on `a`, to `b`: the router moves
/// it there first, and the purchase commits on `b`.
#[tokio::test(flavor = "multi_thread")]
async fn a_disclosed_domain_prescribes_the_request_and_pulls_held_inputs_to_it() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (rules, cash) = rules_and_cash(alice, bob, "a", 10, 1).await;
    let (_, t) = submit_tx(alice, "alice", Some("b"), 3, lc::create_command(&TicketVoucher {
        organizer: "alice".into() }), Some(ledger_effects_for(["alice"]))).await;
    let voucher = lc::created::<TicketVoucher>(&t.unwrap()).unwrap()[0].0.clone();
    let on_a = lc::disclose(entry(&alice_acs::<TicketRules>(alice).await, rules.as_str())).unwrap();
    let on_b = lc::disclose(entry(&alice_acs::<TicketVoucher>(alice).await, voucher.as_str())).unwrap();

    let both = vec![purchase(&rules, &cash), lc::exercise_command(&voucher, &Redeem { holder: "bob".into() })];
    let err = submit_with(bob, "bob", None, 4, both, vec![on_a.clone(), on_b]).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument, "{err}");
    assert!(err.message().contains("name two domains"), "{err}");
    let err = submit_with(bob, "bob", Some("b"), 5, vec![purchase(&rules, &cash)], vec![on_a]).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument, "{err}");
    assert!(err.message().contains("the request names domain b"), "{err}");

    // Rules on `b`; bob's cash sits on `a`, and alice-node co-holds it as its issuer's host, so
    // the move can reach alice-node on `b` before alice-node has applied the unassignment on
    // `a`. Issue #419's race; `a_router_move_waits_out_a_co_holder_that_applies_the_unassignment_late`
    // forces that order.
    let (_, t) = submit_tx(alice, "alice", Some("b"), 6, lc::create_command(&TicketRules {
        organizer: "alice".into(), bank: "alice".into(), price: dec(10) }), Some(ledger_effects_for(["alice"]))).await;
    let rules_b = lc::created::<TicketRules>(&t.unwrap()).unwrap()[0].0.clone();
    let d = lc::disclose(entry(&alice_acs::<TicketRules>(alice).await, rules_b.as_str())).unwrap();
    let (r, _) = submit_with(bob, "bob", None, 7, vec![purchase(&rules_b, &cash)], vec![d]).await.unwrap();
    assert_eq!(outcome(&r), Outcome::Applied, "{}", r.reason);
    assert_eq!(r.domain, "b");
}

/// Issue #419: a router move of a contract another participant co-holds succeeds when that
/// participant applies the unassignment late. alice issues cash to bob on `a`, so alice-node and
/// bob-node both hold it. bob fetches it on `b`, so the router moves it there. alice-node's
/// mediator messages on `a` are held back from just before the move until bob-node's second
/// assignment reaches it on `b`, so alice-node answers the first assignment still holding the
/// unassignment's lock on `a` and the contract active there. Before the fix it rejected that
/// assignment as `conflict`, which the router does not retry, and the call failed `ABORTED`.
#[tokio::test(flavor = "multi_thread")]
async fn a_router_move_waits_out_a_co_holder_that_applies_the_unassignment_late() {
    let gate = Gate::new(2);
    let (_s, mut nodes) = start_full(&["alice-node", "bob-node"], MAP, None,
        Some(("alice-node", gate.clone()))).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (_rules, cash) = rules_and_cash(alice, bob, "a", 10, 1).await;
    gate.arm();
    let fetch = Command { kind: Some(altcanton_proto::participant::command::Kind::Fetch(
        altcanton_proto::participant::FetchCommand { target: cash.as_str().into() })) };
    let (r, _) = submit_with(bob, "bob", Some("b"), 2, vec![fetch], vec![])
        .await.unwrap_or_else(|s| panic!("the move failed: {s}"));
    assert_eq!(outcome(&r), Outcome::Applied, "{}", r.reason);
    assert_eq!(r.domain, "b");
    // The race was forced: a mediator message on `a` was held back from alice-node until it had
    // been delivered two assignments, so it judged the first without having applied the
    // unassignment, and a second attempt followed.
    assert!(gate.held(), "nothing on `a` was held back from alice-node");
    assert_eq!(gate.assignments_since_armed(), 2, "alice-node judged no assignment ahead of the unassignment");
}

/// §7, a stale disclosure (D7): a disclosed contract this participant holds, whose disclosure
/// names another domain than the one it holds it on, is refused as `FAILED_PRECONDITION`,
/// telling the client to read it again. bob discloses his own cash, which sits on `a`, as on `b`.
#[tokio::test(flavor = "multi_thread")]
async fn a_stale_disclosure_of_a_held_contract_is_refused() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (_rules, cash) = rules_and_cash(alice, bob, "a", 10, 1).await;
    let end = ledger_end(bob).await;
    let held = acs(bob, end, lc::with_blobs(template_for::<Cash>(["bob"]))).await;
    let mut d = lc::disclose(entry(&held, cash.as_str())).unwrap();
    d.domain = Some("b".into());
    let fetch = Command { kind: Some(altcanton_proto::participant::command::Kind::Fetch(
        altcanton_proto::participant::FetchCommand { target: cash.as_str().into() })) };
    let err = submit_with(bob, "bob", None, 2, vec![fetch], vec![d]).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition, "{err}");
    assert!(err.message().contains("read it again"), "{err}");
}

/// D4, the arrival checks, through the service: an empty blob, an undecodable one, a mismatched
/// `contract_id` or `template_id`, and two different blobs under one id are each refused as
/// `INVALID_ARGUMENT` before anything runs; two identical entries are kept once.
#[tokio::test(flavor = "multi_thread")]
async fn disclosures_are_checked_on_arrival() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (rules, cash) = rules_and_cash(alice, bob, "a", 10, 1).await;
    let d = lc::disclose(entry(&alice_acs::<TicketRules>(alice).await, rules.as_str())).unwrap();
    let mut other = decode_contract_blob(&d.created_event_blob).unwrap();
    other.salt = altcanton_model::Salt([3; 32]);
    let other_blob = encode_contract_blob(&other);
    let cases: Vec<(&str, Vec<DisclosedContract>)> = vec![
        ("created_event_blob is empty", vec![DisclosedContract { created_event_blob: vec![], ..d.clone() }]),
        ("does not decode", vec![DisclosedContract { created_event_blob: vec![1, 2, 3], ..d.clone() }]),
        ("is not the blob's", vec![DisclosedContract { contract_id: "someone-else".into(), ..d.clone() }]),
        ("template_id ticket#Cash is not the blob's", vec![DisclosedContract {
            template_id: Some(altcanton_proto::transaction::CodeRef { module: "ticket".into(), name: "Cash".into() }),
            ..d.clone() }]),
        ("disclosed twice with different contents", vec![d.clone(),
            DisclosedContract { created_event_blob: other_blob, ..d.clone() }]),
    ];
    for (why, list) in cases {
        let err = submit_with(bob, "bob", None, 2, vec![purchase(&rules, &cash)], list).await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::InvalidArgument, "{why}: {err}");
        assert!(err.message().contains(why), "{why}: {err}");
    }
    let (r, _) = submit_with(bob, "bob", None, 3, vec![purchase(&rules, &cash)], vec![d.clone(), d]).await.unwrap();
    assert_eq!(outcome(&r), Outcome::Applied, "{}", r.reason);
}

/// The contract ids every view of a prepared request carries as an input, subviews included.
fn prepared_inputs(p: &altcanton_proto::participant::PrepareResponse) -> Vec<String> {
    p.views.iter().flat_map(|v| altcanton_proto::confirmation::decode_full_view(v).unwrap().inputs_deep())
        .map(|c| c.contract_id.0).collect()
}

/// §7 and D6/D7: an unused disclosure changes nothing. An authentic voucher disclosed on `b`,
/// which the commands never read, neither steers the request (it routes to `a`, where the rules
/// and the cash sit) nor reaches any view; the used rules do reach them.
#[tokio::test(flavor = "multi_thread")]
async fn an_unused_disclosure_steers_nothing_and_reaches_no_view() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (rules, cash) = rules_and_cash(alice, bob, "a", 10, 1).await;
    let (_, t) = submit_tx(alice, "alice", Some("b"), 3, lc::create_command(&TicketVoucher {
        organizer: "alice".into() }), Some(ledger_effects_for(["alice"]))).await;
    let voucher = lc::created::<TicketVoucher>(&t.unwrap()).unwrap()[0].0.clone();
    let unused = lc::disclose(entry(&alice_acs::<TicketVoucher>(alice).await, voucher.as_str())).unwrap();
    assert_eq!(unused.domain.as_deref(), Some("b"));
    let used = lc::disclose(entry(&alice_acs::<TicketRules>(alice).await, rules.as_str())).unwrap();
    let mut req = request("bob", None, 4, vec![purchase(&rules, &cash)]);
    req.disclosed_contracts = vec![unused, used];
    let prepared = bob.submit.prepare(req).await.unwrap().into_inner();
    assert_eq!(prepared.domain, "a", "the unused disclosure on b does not steer");
    let inputs = prepared_inputs(&prepared);
    assert!(inputs.contains(&rules.as_str().to_string()), "the used disclosure is in a view: {inputs:?}");
    assert!(!inputs.contains(&voucher.as_str().to_string()), "the unused one is in none: {inputs:?}");
}

/// §7, the ledger-time floor (D6): a disclosed contract created after the domain's current time
/// raises the request's ledger time to its creation, as a held input does, so no recipient would
/// refuse it as `InputFromTheFuture`. The rules are minted 10 s ahead of now, within the 60 s
/// tolerance's half, and only prepared, never executed (they were never created, so the
/// signatory's host would reject them). Sabotage row (PR body): the floor over held inputs alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_disclosed_contract_created_ahead_raises_the_ledger_time() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (rules, cash) = rules_and_cash(alice, bob, "a", 10, 1).await;
    let d = lc::disclose(entry(&alice_acs::<TicketRules>(alice).await, rules.as_str())).unwrap();
    let mut ahead = decode_contract_blob(&d.created_event_blob).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as i64;
    ahead.created_at = now + 10_000_000;
    let ahead = altcanton_validation::testing::authentic(ahead);
    let fake: ContractId<TicketRules> = ContractId::new(ahead.contract_id.0.clone());
    let disclosed = DisclosedContract { created_event_blob: encode_contract_blob(&ahead),
        contract_id: ahead.contract_id.0.clone(), ..d };
    let mut req = request("bob", None, 2, vec![purchase(&fake, &cash)]);
    req.disclosed_contracts = vec![disclosed];
    let prepared = bob.submit.prepare(req).await.unwrap().into_inner();
    assert!(prepared.ledger_time.unwrap() >= ahead.created_at,
        "ledger time {:?} below the disclosed creation {}", prepared.ledger_time, ahead.created_at);
}

/// D7 and D4, the refusals the other tests do not reach: a used disclosure naming a domain this
/// participant does not order on, and one contract disclosed twice with identical blobs but a
/// different reassignment counter (ours: Canton compares payloads only). Both `INVALID_ARGUMENT`.
/// An empty domain reads as unset, as Canton reads an empty `synchronizer_id`.
#[tokio::test(flavor = "multi_thread")]
async fn an_unordered_domain_and_a_conflicting_repeat_are_refused() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (rules, cash) = rules_and_cash(alice, bob, "a", 10, 1).await;
    let d = lc::disclose(entry(&alice_acs::<TicketRules>(alice).await, rules.as_str())).unwrap();
    let elsewhere = DisclosedContract { domain: Some("c".into()), ..d.clone() };
    let err = submit_with(bob, "bob", None, 2, vec![purchase(&rules, &cash)], vec![elsewhere]).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument, "{err}");
    assert!(err.message().contains("does not order on it"), "{err}");
    let recounted = DisclosedContract { reassignment_counter: Some(5), ..d.clone() };
    let err = submit_with(bob, "bob", None, 3, vec![purchase(&rules, &cash)], vec![d.clone(), recounted])
        .await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument, "{err}");
    assert!(err.message().contains("different domain or reassignment counter"), "{err}");
    let unset = DisclosedContract { domain: Some(String::new()), ..d };
    let (r, _) = submit_with(bob, "bob", None, 4, vec![purchase(&rules, &cash)], vec![unset]).await.unwrap();
    assert_eq!(outcome(&r), Outcome::Applied, "{}", r.reason);
}

/// Concurrency: alice and bob redeem one voucher at once, bob through its disclosure. Both
/// declare the same nullifier (domain `a`, counter 0), so exactly one commits, and the voucher
/// yields one ticket.
#[tokio::test(flavor = "multi_thread")]
async fn two_redeemers_of_one_disclosed_voucher_commit_once() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (_, t) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&TicketVoucher {
        organizer: "alice".into() }), Some(ledger_effects_for(["alice"]))).await;
    let voucher = lc::created::<TicketVoucher>(&t.unwrap()).unwrap()[0].0.clone();
    let d = lc::disclose(entry(&alice_acs::<TicketVoucher>(alice).await, voucher.as_str())).unwrap();
    let (a, b) = tokio::join!(
        submit_with(alice, "alice", Some("a"), 2,
            vec![lc::exercise_command(&voucher, &Redeem { holder: "alice".into() })], vec![]),
        submit_with(bob, "bob", None, 3,
            vec![lc::exercise_command(&voucher, &Redeem { holder: "bob".into() })], vec![d]));
    let applied = [a, b].into_iter().filter(|r| matches!(r, Ok((r, _)) if outcome(r) == Outcome::Applied)).count();
    assert_eq!(applied, 1, "one voucher, one redemption");
}

/// D12: an external party submits with a disclosure through `Prepare` and `Execute`. carol, whose
/// key only her wallet holds, redeems alice's voucher, which bob-node, her host, does not store.
/// The prepared views carry the disclosed copy, the wallet recomputes the root hash over them
/// and signs, and the request commits.
#[tokio::test(flavor = "multi_thread")]
async fn an_external_party_uses_a_disclosed_contract_through_prepare_and_execute() {
    let (_s, mut nodes) = start(&["alice-node", "bob-node"]).await;
    let (alice, rest) = nodes.split_first_mut().unwrap();
    let bob = &mut rest[0];
    let (_, t) = submit_tx(alice, "alice", Some("a"), 1, lc::create_command(&TicketVoucher {
        organizer: "alice".into() }), Some(ledger_effects_for(["alice"]))).await;
    let voucher = lc::created::<TicketVoucher>(&t.unwrap()).unwrap()[0].0.clone();
    let d = lc::disclose(entry(&alice_acs::<TicketVoucher>(alice).await, voucher.as_str())).unwrap();
    let mut req = request(&carol().0, None, 2,
        vec![lc::exercise_command(&voucher, &Redeem { holder: carol().0.as_str().into() })]);
    req.disclosed_contracts = vec![d];
    let prepared = bob.submit.prepare(req).await.unwrap().into_inner();
    assert!(prepared_inputs(&prepared).contains(&voucher.as_str().to_string()));
    let reviewed = altcanton_participant::wallet::review(&prepared).unwrap();
    let execute = altcanton_participant::wallet::execute_request(&reviewed, &carol(), &[&carol_key()]).unwrap();
    let r = bob.submit.execute(execute).await.unwrap().into_inner();
    assert_eq!(outcome(&r), Outcome::Applied, "{}", r.reason);
}
