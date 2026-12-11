//! Issue #315, stage P2: a participant allocates its own parties while it runs (the runtime party
//! allocation design, R2 to R6, R8). Two participants, p1 and p2, each with its own apply loop on
//! one in-process sequencer; no synchronizer admin call is on the path.
//!
//! Needs the `surreal` program, for each participant's store. Run with `-- --test-threads=1`, as
//! the rest of this crate.

use altcanton_chain::{Delivery, Orderer};
use altcanton_model::topology::{Mapping, MappingKey, Op, Permission, TopologyTransaction};
use altcanton_model::{DomainId, PartyId, Topology};
use altcanton_participant::admin::{AdminError, PartyAdmin};
use altcanton_participant::run;
use altcanton_participant::topology::{Topologies, LATEST};
use altcanton_proto::admin::party_management_service_client::PartyManagementServiceClient;
use altcanton_proto::admin::party_management_service_server::PartyManagementServiceServer;
use altcanton_proto::admin::{AllocatePartyRequest, GetPartiesRequest, ListKnownPartiesRequest};
use altcanton_proto::topology::encode_topology_transaction_bytes;
use altcanton_proto::Envelope;
use altcanton_store::testing::TestServer;
use altcanton_sync::SequencerHandle;
use altcanton_validation::signature::public_key;
use altcanton_validation::testing::{member_key, signer, topology_public};
use altcanton_validation::topology::{co_sign, unsigned};
use altcanton_view::{stored_topology, ParticipantStore};
use futures_util::StreamExt;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::{ReceiverStream, TcpListenerStream};
use tonic::Code;

fn dom() -> DomainId { DomainId::default_domain() }

/// `name` allocated on `node`: `name::fingerprint` of the node's member key (R2).
fn local(name: &str, node: &str) -> PartyId { PartyId::with_fingerprint(name, &public_key(&member_key(node))) }

/// p1 and p2 admitted with their member keys, and nothing hosted.
fn genesis() -> Topology {
    Topology::genesis_with_members(["p1", "p2"].map(|id| (id.to_string(), Some(public_key(&member_key(id))))))
}

/// One participant's apply loop on `handle`, reading each delivery `delay` late, over `genesis`.
/// Its topologies come back, and its store's config, for a reader.
async fn node(server: &TestServer, handle: &SequencerHandle, id: &str, genesis: Topology, delay: Duration)
    -> (Topologies, altcanton_store::StoreConfig)
{
    let uri = server.database(id).await;
    let store = ParticipantStore::connect(id, &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    let inbox = handle.subscribe(id.to_string()).await;
    let stream = Box::pin(ReceiverStream::new(inbox).then(move |m| async move {
        tokio::time::sleep(delay).await;
        Ok::<Delivery, tonic::Status>(Delivery::from(m))
    }));
    let topologies = Topologies::from_genesis([(dom(), genesis)]);
    let routes = run::default_route("mediator".into(), handle.clone(), topology_public(), signer(id));
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    tokio::spawn(run::apply_stream(vec![(dom(), stream)], store, id.to_string(), routes, vec![], outcomes,
        Duration::from_secs(30), topologies.clone()));
    (topologies, uri)
}

/// `id`'s admin service over `topologies`, ordering on `handle`.
fn admin(id: &str, handle: &SequencerHandle, topologies: &Topologies) -> PartyAdmin {
    PartyAdmin::new(id.to_string(), BTreeMap::from([(dom(), (handle.clone(), signer(id)))]), topologies.clone())
}

/// `admin` served over gRPC on a free loopback port, and a client to it.
async fn serve(admin: PartyAdmin) -> PartyManagementServiceClient<tonic::transport::Channel> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(tonic::transport::Server::builder().add_service(PartyManagementServiceServer::new(admin))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    PartyManagementServiceClient::connect(format!("http://{addr}")).await.unwrap()
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..600 {
        if done() { return; }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting until {what}");
}

/// **R3: the call answers once p1 has folded the hosting, not when it is ordered.** p1 reads
/// every delivery 300 ms late, so an answer on the order's return would come before the fold; at
/// the answer p1 may already submit for the party. p2 sees it from its own stream, the hosting is
/// stored, and no synchronizer admin call took part.
#[tokio::test(flavor = "multi_thread")]
async fn a_participant_allocates_a_party_that_is_usable_when_the_call_answers() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, p1_store) = node(&server, &handle, "p1", genesis(), Duration::from_millis(300)).await;
    let (p2, _) = node(&server, &handle, "p2", genesis(), Duration::ZERO).await;
    let mut client = serve(admin("p1", &handle, &p1)).await;

    let id = client.get_participant_id(altcanton_proto::admin::GetParticipantIdRequest {}).await.unwrap().into_inner();
    assert_eq!(id.participant_id, "p1");

    let answer = client.allocate_party(AllocatePartyRequest { party_id_hint: "alice".into(), domain: String::new() })
        .await.unwrap().into_inner();
    let details = answer.party_details.unwrap();
    let alice = local("alice", "p1");
    assert_eq!(details.party, alice.0);
    assert!(details.is_local);
    assert_eq!(details.domains, vec!["default".to_string()]);
    assert!(p1.may_submit(&dom(), &alice, "p1", LATEST), "at the answer p1 may submit for alice");
    assert!(p1.may_submit(&dom(), &alice, "p1", answer.sequence + 1), "usable from the next sequence (T2)");
    assert!(!p1.may_submit(&dom(), &alice, "p1", answer.sequence), "not at its own sequence");
    wait_until("p2 folds alice's hosting", || p2.hosts(&dom(), &alice, LATEST).as_deref() == Some("p1")).await;

    let reader = ParticipantStore::connect("p1", &p1_store).await.unwrap();
    let stored = stored_topology(&reader, &dom()).await.unwrap();
    assert_eq!(stored.len(), 1, "{stored:?}");
    assert_eq!(stored[0].1.signature, None, "the topology key signs no hosting since P1");
}

/// R2: an empty hint draws `party-<32 hex>`, and a bad one is refused before anything is ordered.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_hint_draws_a_name_and_a_bad_one_is_refused() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, _) = node(&server, &handle, "p1", genesis(), Duration::ZERO).await;
    let mut client = serve(admin("p1", &handle, &p1)).await;
    let drawn = client.allocate_party(AllocatePartyRequest::default()).await.unwrap().into_inner()
        .party_details.unwrap().party;
    let (name, _) = PartyId(drawn.clone()).split().map(|(n, f)| (n.to_string(), f.to_string())).unwrap();
    assert!(name.starts_with("party-") && name.len() == 38, "{drawn}");
    assert_eq!(PartyId(drawn), local(&name, "p1"));
    for bad in ["a::b", "a/b"] {
        let e = client.allocate_party(AllocatePartyRequest { party_id_hint: bad.into(), domain: String::new() })
            .await.unwrap_err();
        assert_eq!(e.code(), Code::InvalidArgument, "{bad}: {e:?}");
    }
}

/// An orderer that records how many envelopes each message it orders holds, over the sequencer.
#[derive(Clone)]
struct Recording {
    inner: SequencerHandle,
    sizes: Arc<std::sync::Mutex<Vec<usize>>>,
}

impl Orderer for Recording {
    fn order(&self, item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        self.sizes.lock().unwrap().push(item.envelopes.len());
        Orderer::order(&self.inner, item)
    }
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        Orderer::domain_time(&self.inner)
    }
}

/// An orderer that counts the envelopes it orders, over the sequencer.
#[derive(Clone)]
struct Counting {
    inner: SequencerHandle,
    envelopes: Arc<std::sync::atomic::AtomicUsize>,
}

impl Orderer for Counting {
    fn order(&self, item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        self.envelopes.fetch_add(item.envelopes.len(), std::sync::atomic::Ordering::SeqCst);
        Orderer::order(&self.inner, item)
    }
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        Orderer::domain_time(&self.inner)
    }
}

/// R5: two concurrent allocations of one party order one hosting between them. One folds, and
/// the other answers `ALREADY_EXISTS`, naming p1's permission, without ordering a second
/// transaction for the same serial; so does a third, later.
#[tokio::test(flavor = "multi_thread")]
async fn two_concurrent_allocations_of_one_party_allocate_it_once() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, _) = node(&server, &handle, "p1", genesis(), Duration::from_millis(50)).await;
    let counting = Counting { inner: handle.clone(), envelopes: Arc::default() };
    let admin = Arc::new(PartyAdmin::new("p1".into(), BTreeMap::from([(dom(), (counting.clone(), signer("p1")))]),
        p1.clone()));
    let (a, b) = tokio::join!(admin.allocate_party("bob", ""), admin.allocate_party("bob", ""));
    let bob = local("bob", "p1");
    let exists = AdminError::AlreadyExists { party: bob.clone(), permission: Permission::Submission };
    match (&a, &b) {
        (Ok(_), Err(e)) | (Err(e), Ok(_)) => assert_eq!(e, &exists),
        other => panic!("expected one allocation and one ALREADY_EXISTS, got {other:?}"),
    }
    assert_eq!(admin.allocate_party("bob", "").await, Err(exists));
    assert_eq!(p1.read()[&dom()].last_serial(&MappingKey::Hosting(bob)), Some(1));
    assert_eq!(counting.envelopes.load(std::sync::atomic::Ordering::SeqCst), 1, "one hosting was ordered");
}

/// R6: allocations that arrive together share one ordered message, and a batch holds at most
/// its size.
#[tokio::test(flavor = "multi_thread")]
async fn allocations_arriving_together_are_ordered_in_batches() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, _) = node(&server, &handle, "p1", genesis(), Duration::ZERO).await;
    for (batch, parties, at_most, at_least) in [(100, 30, 1, 1), (10, 30, 30, 3)] {
        let admin = Arc::new(PartyAdmin::with_batching("p1".into(),
            BTreeMap::from([(dom(), (handle.clone(), signer("p1")))]), p1.clone(), batch, Duration::from_millis(200)));
        let calls: Vec<_> = (0..parties).map(|i| {
            let admin = admin.clone();
            tokio::spawn(async move { admin.allocate_party(&format!("b{batch}-{i}"), "").await })
        }).collect();
        let mut sequences = BTreeSet::new();
        for call in calls { sequences.insert(call.await.unwrap().expect("every allocation folds").sequence); }
        assert!(sequences.len() <= at_most && sequences.len() >= at_least,
            "batch {batch}: {parties} parties in {} messages", sequences.len());
    }
}

/// R5: a party p1 removed is re-created at the next serial, which p1 signs as its owner (H7).
#[tokio::test(flavor = "multi_thread")]
async fn a_removed_party_is_allocated_again_at_the_next_serial() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, _) = node(&server, &handle, "p1", genesis(), Duration::ZERO).await;
    let admin = admin("p1", &handle, &p1);
    let carol = admin.allocate_party("carol", "").await.unwrap().party;
    let remove = TopologyTransaction { op: Op::Remove, serial: 2, mapping: Mapping::single_host(carol.clone(), "p1") };
    let mut signed = unsigned(remove.clone());
    signed.co_signatures.push(co_sign(&member_key("p1"), &dom(), &remove));
    Orderer::submit(&handle, "p1".into(), vec![Envelope::broadcast(encode_topology_transaction_bytes(&signed))])
        .await.unwrap();
    wait_until("p1 folds the removal", || p1.hosts_of(&dom(), &carol, LATEST).is_none()).await;
    let again = admin.allocate_party("carol", "").await.expect("re-created");
    assert_eq!(again.party, carol);
    assert_eq!(p1.read()[&dom()].last_serial(&MappingKey::Hosting(carol.clone())), Some(3));
    assert!(p1.may_submit(&dom(), &carol, "p1", LATEST));
}

/// R3: a hosting the fold refuses answers `FAILED_PRECONDITION` with the fold's reason. Here p1
/// is no member of the domain, so it cannot host.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_allocation_reports_the_folds_reason() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let only_p2 = Topology::genesis_with_members([("p2".to_string(), Some(public_key(&member_key("p2"))))]);
    let (p1, _) = node(&server, &handle, "p1", only_p2, Duration::ZERO).await;
    let mut client = serve(admin("p1", &handle, &p1)).await;
    let e = client.allocate_party(AllocatePartyRequest { party_id_hint: "dave".into(), domain: String::new() })
        .await.unwrap_err();
    assert_eq!(e.code(), Code::FailedPrecondition, "{e:?}");
    assert!(e.message().contains("refused at sequence") && e.message().contains("p1"), "{}", e.message());
    assert!(p1.hosts_of(&dom(), &local("dave", "p1"), LATEST).is_none());
}

/// R3's bound: a hosting this node never reads answers `DEADLINE_EXCEEDED`.
#[tokio::test(flavor = "multi_thread")]
async fn an_allocation_whose_hosting_is_never_read_meets_its_bound() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    // p1 reads each delivery an hour late: the order returns, and the fold never comes.
    let (p1, _) = node(&server, &handle, "p1", genesis(), Duration::from_secs(3600)).await;
    let admin = admin("p1", &handle, &p1).with_wait(Duration::from_millis(500));
    let e = admin.allocate_party("erin", "").await.unwrap_err();
    assert!(matches!(&e, AdminError::Deadline(m) if m.contains("not folded")), "{e:?}");
}

/// R4: no domain named picks the one domain; with several the call is refused, as is a domain
/// this participant does not know.
#[tokio::test(flavor = "multi_thread")]
async fn the_domain_is_named_or_inferred() {
    let (a, b) = (DomainId::new("domain-a").unwrap(), DomainId::new("domain-b").unwrap());
    let topologies = Topologies::from_genesis([(a.clone(), genesis()), (b.clone(), genesis())]);
    let admin = PartyAdmin::new("p1".into(), BTreeMap::from([
        (a, (SequencerHandle::spawn(4), signer("p1"))), (b, (SequencerHandle::spawn(4), signer("p1")))]), topologies);
    let e = admin.allocate_party("x", "").await.unwrap_err();
    assert!(matches!(&e, AdminError::Invalid(m) if m.contains("cannot determine the domain")), "{e:?}");
    let e = admin.allocate_party("x", "domain-c").await.unwrap_err();
    assert!(matches!(&e, AdminError::Invalid(m) if m.contains("domain-c")), "{e:?}");
}

/// R8: `ListKnownParties` pages in id order, every page reading the state the first page read;
/// a party allocated between two pages appears only on a fresh listing. Each entry says whether
/// p1 hosts it, `filter_party` keeps a prefix, and `GetParties` reads named parties.
#[tokio::test(flavor = "multi_thread")]
async fn known_parties_are_listed_from_one_snapshot() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, _) = node(&server, &handle, "p1", genesis(), Duration::ZERO).await;
    let (p2, _) = node(&server, &handle, "p2", genesis(), Duration::ZERO).await;
    let admin1 = admin("p1", &handle, &p1);
    let admin2 = admin("p2", &handle, &p2);
    for name in ["a1", "a2", "a3", "a4"] { admin1.allocate_party(name, "").await.unwrap(); }
    let theirs = admin2.allocate_party("b1", "").await.unwrap().party;
    wait_until("p1 folds p2's party", || p1.hosts_of(&dom(), &theirs, LATEST).is_some()).await;
    let mut client = serve(admin1).await;

    let page = |token: String, size: i32, prefix: &str| ListKnownPartiesRequest {
        page_token: token, page_size: size, filter_party: prefix.into() };
    let first = client.list_known_parties(page(String::new(), 2, "")).await.unwrap().into_inner();
    let names = |p: &[altcanton_proto::admin::PartyDetails]| -> Vec<String> {
        p.iter().map(|d| PartyId(d.party.clone()).name().to_string()).collect() };
    assert_eq!(names(&first.party_details), ["a1", "a2"]);
    assert!(!first.next_page_token.is_empty());
    // Allocated after the first page: it sorts last, and no later page of this listing holds it.
    let mut admin_late = serve(admin("p1", &handle, &p1)).await;
    admin_late.allocate_party(AllocatePartyRequest { party_id_hint: "z9".into(), domain: String::new() }).await.unwrap();
    let mut seen = names(&first.party_details);
    let mut token = first.next_page_token;
    let mut locals = BTreeMap::new();
    while !token.is_empty() {
        let next = client.list_known_parties(page(token, 2, "")).await.unwrap().into_inner();
        for d in &next.party_details { locals.insert(PartyId(d.party.clone()).name().to_string(), d.is_local); }
        seen.extend(names(&next.party_details));
        token = next.next_page_token;
    }
    assert_eq!(seen, ["a1", "a2", "a3", "a4", "b1"], "z9 came after the first page's snapshot");
    assert!(!locals["b1"], "p2 hosts b1");
    assert!(locals["a4"]);

    let fresh = client.list_known_parties(page(String::new(), 0, "")).await.unwrap().into_inner();
    assert_eq!(names(&fresh.party_details), ["a1", "a2", "a3", "a4", "b1", "z9"]);
    assert!(fresh.next_page_token.is_empty());
    let filtered = client.list_known_parties(page(String::new(), 0, "a")).await.unwrap().into_inner();
    assert_eq!(names(&filtered.party_details), ["a1", "a2", "a3", "a4"]);
    let bad = client.list_known_parties(page("zz".into(), 0, "")).await.unwrap_err();
    assert_eq!(bad.code(), Code::InvalidArgument);

    let got = client.get_parties(GetPartiesRequest {
        parties: vec![theirs.0.clone(), "nobody".into(), theirs.0.clone()] })
        .await.unwrap().into_inner().party_details;
    assert_eq!(got.len(), 1, "an unknown party is left out, and one named twice is answered once");
    assert_eq!((got[0].party.as_str(), got[0].is_local), (theirs.0.as_str(), false));
}

/// **The issue's first criterion end to end, on gRPC**: a synchronizer with its mediator, and two
/// participants that host nobody at start. Each allocates a party through its own admin service,
/// with no synchronizer admin call; then alice's participant creates a contract bob watches, the
/// mediator (which folds the same hostings) settles it, and bob's participant holds it.
#[tokio::test(flavor = "multi_thread")]
async fn parties_allocated_at_runtime_transact_across_participants() {
    use altcanton_participant::ledger_api::LedgerApi;
    use altcanton_participant::ledger_client as lc;
    use altcanton_participant::submission::{SubmissionService, SubmitRoute};
    use altcanton_proto::ledger::{self as pb, state_service_client::StateServiceClient,
        state_service_server::StateServiceServer};
    use altcanton_proto::participant::submission_server::SubmissionServer;
    use altcanton_proto::participant::{Outcome, SubmitAndWaitForTransactionRequest, SubmitCommandsRequest};

    let server = TestServer::start().await;
    let genesis = altcanton_execution::testing::vet_fixtures(genesis());
    // The synchronizer: a sequencer, and a mediator that folds topology under the domain's key.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sync_addr = format!("http://{}", listener.local_addr().unwrap());
    let handle = SequencerHandle::spawn_on(dom(), "mediator", 1024);
    let cfg = altcanton_sync::config::MediatorConfig {
        mediator: "mediator".into(),
        parties: altcanton_sync::SharedTopology::new(genesis.clone()),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: Some(altcanton_sync::TopologyKey { domain: dom(), key: topology_public() }),
        domain: dom(),
        signers: altcanton_validation::testing::topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe("mediator".into()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    tokio::spawn(tonic::transport::Server::builder()
        .add_service(altcanton_proto::SequencerServer::new(altcanton_sync::SequencerService::new(handle)))
        .serve_with_incoming(TcpListenerStream::new(listener)));

    let components = vec![("disclosure".to_string(), std::path::PathBuf::from(
        altcanton_execution::testing::fixture_path("disclosure")))];
    let mut nodes = Vec::new();
    for id in ["p1", "p2"] {
        let uri = server.database(id).await;
        let store = ParticipantStore::connect(id, &uri).await.unwrap();
        store.bootstrap().await.unwrap();
        let mut c = altcanton_participant::client::connect(sync_addr.clone()).await.unwrap();
        let stream = run::subscribe(&mut c, id).await.unwrap().map(|i| i.map(Delivery::from));
        let topologies = Topologies::from_genesis([(dom(), genesis.clone())]);
        let routes = run::default_route("mediator".into(), c.clone(), topology_public(), signer(id));
        let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
        let api = Arc::new(LedgerApi::new(ParticipantStore { inner: store.inner.clone(), node: id.into() },
            outcomes.subscribe()));
        let svc = SubmissionService::new(id.into(), BTreeMap::from([(dom(), SubmitRoute { orderer: c.clone(),
            mediator: "mediator".into(), signer: signer(id) })]), store.inner.clone(), components.clone(),
            outcomes.subscribe(), topologies.clone());
        tokio::spawn(run::apply_stream(vec![(dom(), stream)], store, id.into(), routes, components.clone(),
            outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies.clone()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(tonic::transport::Server::builder().add_service(SubmissionServer::new(svc))
            .add_service(StateServiceServer::from_arc(api))
            .add_service(PartyManagementServiceServer::new(admin_on(id, c, &topologies)))
            .serve_with_incoming(TcpListenerStream::new(listener)));
        let channel = tonic::transport::Channel::from_shared(addr).unwrap().connect().await.unwrap();
        nodes.push(channel);
    }
    let allocate = |channel: tonic::transport::Channel, hint: &'static str| async move {
        PartyManagementServiceClient::new(channel)
            .allocate_party(AllocatePartyRequest { party_id_hint: hint.into(), domain: String::new() })
            .await.unwrap().into_inner().party_details.unwrap().party
    };
    let alice = allocate(nodes[0].clone(), "alice").await;
    let bob = allocate(nodes[1].clone(), "bob").await;
    // bob's hosting is p2's; p1 learns it from its own stream before it can address bob.
    for _ in 0..300 {
        let known = PartyManagementServiceClient::new(nodes[0].clone())
            .get_parties(GetPartiesRequest { parties: vec![bob.clone()] }).await.unwrap().into_inner();
        if !known.party_details.is_empty() { break; }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let shared = disclosure_lib::Shared { owner: alice.clone().into(), watcher: bob.clone().into(),
        amount: altcanton_contract::Int::new(5) };
    let r = altcanton_proto::participant::submission_client::SubmissionClient::new(nodes[0].clone())
        .submit_and_wait_for_transaction(SubmitAndWaitForTransactionRequest {
            commands: Some(SubmitCommandsRequest { disclosed_contracts: vec![], user_id: String::new(), command_id: altcanton_participant::dedup::fresh_command_id(),
                domain: None, act_as: vec![alice.clone()], seed: vec![9; 32],
                commands: vec![lc::create_command(&shared)] }),
            transaction_format: None,
        }).await.unwrap().into_inner();
    let result = r.result.unwrap();
    assert_eq!(Outcome::try_from(result.outcome).unwrap(), Outcome::Applied, "{}", result.reason);

    let mut state = StateServiceClient::new(nodes[1].clone());
    let mut held = Vec::new();
    for _ in 0..300 {
        let end = state.get_ledger_end(pb::GetLedgerEndRequest {}).await.unwrap().into_inner().offset;
        if end > 0 {
            let mut s = state.get_active_contracts(pb::GetActiveContractsRequest { active_at_offset: end,
                event_format: Some(lc::wildcard_for([bob.as_str()])), include_incomplete_reassignments: false })
                .await.unwrap().into_inner();
            while let Some(m) = s.next().await { held.push(m.unwrap()); }
            if !held.is_empty() { break; }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(held.len(), 1, "bob's participant holds the contract bob watches");
}

/// `id`'s admin service, ordering on `orderer`.
fn admin_on<O: Orderer + Clone + Send + Sync + 'static>(id: &str, orderer: O, topologies: &Topologies) -> PartyAdmin {
    PartyAdmin::new(id.to_string(), BTreeMap::from([(dom(), (orderer, signer(id)))]), topologies.clone())
}

/// Review finding (R5): a caller that gives up does not free the party. Its allocation keeps the
/// key until the hosting's outcome is known, so a retry waits for it and answers
/// `ALREADY_EXISTS`, and only one hosting is ever ordered.
#[tokio::test(flavor = "multi_thread")]
async fn a_deadline_keeps_the_partys_slot_until_its_outcome_is_known() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    // p1 reads each delivery 1 s late; the caller waits 0.6 s, its allocation up to 1.2 s.
    let (p1, _) = node(&server, &handle, "p1", genesis(), Duration::from_secs(1)).await;
    let counting = Counting { inner: handle.clone(), envelopes: Arc::default() };
    let admin = admin_on("p1", counting.clone(), &p1).with_wait(Duration::from_millis(600));
    let e = admin.allocate_party("gina", "").await.unwrap_err();
    assert!(matches!(&e, AdminError::Deadline(m) if m.contains("GetParties")), "{e:?}");
    let retry = admin.allocate_party("gina", "").await;
    assert_eq!(retry, Err(AdminError::AlreadyExists { party: local("gina", "p1"), permission: Permission::Submission }));
    assert_eq!(counting.envelopes.load(std::sync::atomic::Ordering::SeqCst), 1, "one hosting was ordered");
}

/// R5's other answers, read off the state before anything is ordered: a party another
/// participant hosts is refused, and one this participant hosts answers `ALREADY_EXISTS` with
/// the permission it holds, whatever that is.
#[tokio::test(flavor = "multi_thread")]
async fn an_existing_hosting_answers_before_anything_is_ordered() {
    let (carol, dave) = (local("carol", "p1"), local("dave", "p1"));
    let hosting = |party: &PartyId, host: &str, permission| Mapping::Hosting { party: party.clone(), threshold: 1,
        hosts: BTreeMap::from([(host.to_string(), permission)]) };
    let topologies = Topologies::from_genesis([(dom(), Topology::from_hostings([
        hosting(&carol, "p2", Permission::Submission), hosting(&dave, "p1", Permission::Confirmation)]))]);
    let counting = Counting { inner: SequencerHandle::spawn(4), envelopes: Arc::default() };
    let admin = admin_on("p1", counting.clone(), &topologies);
    let e = admin.allocate_party("carol", "").await.unwrap_err();
    assert!(matches!(&e, AdminError::Refused(m) if m.contains("p2")), "{e:?}");
    assert_eq!(admin.allocate_party("dave", "").await,
        Err(AdminError::AlreadyExists { party: dave, permission: Permission::Confirmation }));
    assert_eq!(counting.envelopes.load(std::sync::atomic::Ordering::SeqCst), 0);
}

/// A restarted participant still knows the parties it allocated: the apply loop rebuilds the
/// topology from its store before it reads a delivery.
#[tokio::test(flavor = "multi_thread")]
async fn allocated_parties_survive_a_restart() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, uri) = node(&server, &handle, "p1", genesis(), Duration::ZERO).await;
    let hana = admin("p1", &handle, &p1).allocate_party("hana", "").await.unwrap().party;

    let store = ParticipantStore::connect("p1", &uri).await.unwrap();
    let restarted = Topologies::from_genesis([(dom(), genesis())]);
    let routes = run::default_route("mediator".into(), handle.clone(), topology_public(), signer("p1"));
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let silent = Box::pin(futures_util::stream::pending::<Result<Delivery, tonic::Status>>());
    tokio::spawn(run::apply_stream(vec![(dom(), silent)], store, "p1".into(), routes, vec![], outcomes,
        Duration::from_secs(30), restarted.clone()));
    // The rebuild lands before the watermark is read back and marked seen, and a listing's
    // snapshot is the seen sequence, so wait for both.
    wait_until("the restarted node rebuilds hana's hosting and marks its watermark seen",
        || restarted.hosts_of(&dom(), &hana, LATEST).is_some() && restarted.seen(&dom()).is_some()).await;
    let (page, _) = admin("p1", &handle, &restarted).list_known_parties("", 0, "").unwrap();
    assert_eq!(page.iter().map(|k| (&k.party, k.is_local)).collect::<Vec<_>>(), [(&hana, true)]);
    assert_eq!(admin("p1", &handle, &restarted).allocate_party("hana", "").await,
        Err(AdminError::AlreadyExists { party: hana, permission: Permission::Submission }));
}

/// R8 over two domains: a party hosted on both is one entry naming both, pages page through the
/// merge, and `page_size` follows Canton's rule.
#[tokio::test(flavor = "multi_thread")]
async fn known_parties_merge_every_domain() {
    let (a, b) = (DomainId::new("domain-a").unwrap(), DomainId::new("domain-b").unwrap());
    let p = |n: &str| PartyId(format!("{n}::f"));
    let topologies = Topologies::from_genesis([
        (a.clone(), Topology::from_pairs([(p("both"), "p1".into()), (p("only-a"), "p2".into())])),
        (b.clone(), Topology::from_pairs([(p("both"), "p1".into()), (p("only-b"), "p1".into())]))]);
    let admin = PartyAdmin::new("p1".into(), BTreeMap::from([
        (a.clone(), (SequencerHandle::spawn(4), signer("p1"))), (b.clone(), (SequencerHandle::spawn(4), signer("p1")))]),
        topologies);
    let mut all = Vec::new();
    let mut token = String::new();
    loop {
        let (page, next) = admin.list_known_parties(&token, 1, "").unwrap();
        assert_eq!(page.len(), 1);
        all.extend(page);
        if next.is_empty() { break }
        token = next;
    }
    let got: Vec<(String, bool, Vec<DomainId>)> = all.into_iter()
        .map(|k| (k.party.0, k.is_local, k.domains)).collect();
    assert_eq!(got, [
        ("both::f".to_string(), true, vec![a.clone(), b.clone()]),
        ("only-a::f".to_string(), false, vec![a.clone()]),
        ("only-b::f".to_string(), true, vec![b.clone()]),
    ]);
    for bad in [-1, 10_001] {
        assert!(matches!(admin.list_known_parties("", bad, ""), Err(AdminError::Invalid(_))), "{bad}");
    }
    assert_eq!(admin.list_known_parties("", 10_000, "").unwrap().0.len(), 3);
}

// ---- Stage P4 (R14): external parties ----

use altcanton_model::topology::PartyKeys;
use altcanton_participant::admin::Onboarding;
use altcanton_validation::topology::SigningKey;

/// An external party's own key, held by its wallet alone.
fn wallet_key(name: &str) -> SigningKey { member_key(&format!("{name}'s wallet")) }

/// `name` named by its own key (K12).
fn external(name: &str) -> PartyId { PartyId::with_fingerprint(name, &public_key(&wallet_key(name))) }

/// What a wallet sends for `txs`: each signed by every one of `keys`.
fn signed_by(txs: &[TopologyTransaction], keys: &[&SigningKey]) -> Vec<Onboarding> {
    txs.iter().map(|tx| Onboarding { tx: tx.clone(),
        signatures: keys.iter().map(|k| co_sign(k, &dom(), tx)).collect() }).collect()
}

/// `name`'s onboarding as p1's admin generates it, signed by its wallet.
fn onboarding(admin: &PartyAdmin, name: &str) -> Vec<Onboarding> {
    let t = admin.generate_external_party_topology("", name, &public_key(&wallet_key(name))).unwrap();
    signed_by(&t.transactions, &[&wallet_key(name)])
}

/// **R14 and R3: an external party is onboarded through p1 and usable when the call answers.**
/// The wallet checks and signs what p1 generated over gRPC; p1 reads every delivery 300 ms late,
/// so an answer on the order's return would come before the fold. The key set and the hosting
/// are ordered in one message, the key first, and p1 hosts the party with `Confirmation`, which
/// lets it submit for a party that signs for itself. p2 sees both, and the stored hosting carries
/// the party's signature and p1's, and no topology key's.
#[tokio::test(flavor = "multi_thread")]
async fn a_wallet_onboards_an_external_party_that_is_usable_when_the_call_answers() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, p1_store) = node(&server, &handle, "p1", genesis(), Duration::from_millis(300)).await;
    let (p2, _) = node(&server, &handle, "p2", genesis(), Duration::ZERO).await;
    let mut client = serve(admin("p1", &handle, &p1)).await;

    let (reviewed, answer) = altcanton_participant::wallet::allocate(&mut client, "", "carol", &wallet_key("carol"), None)
        .await.unwrap();
    let carol = external("carol");
    assert_eq!(answer.party_id, carol.0);
    assert_eq!((reviewed.host.as_str(), &reviewed.domain), ("p1", &dom()));
    {
        let t = &p1.read()[&dom()];
        assert_eq!(t.hosts_of(&carol, LATEST), Some(&BTreeMap::from([("p1".to_string(), Permission::Confirmation)])));
        assert_eq!(t.party_keys(&carol, LATEST), Some(PartyKeys::single(public_key(&wallet_key("carol")))));
        for key in [MappingKey::PartyKey(carol.clone()), MappingKey::Hosting(carol.clone())] {
            assert_eq!(t.last_entry(&key).map(|(from, _)| from), Some(answer.sequence + 1),
                "{key:?}: both were ordered in the answered message");
        }
    }
    assert!(p1.may_submit(&dom(), &carol, "p1", answer.sequence + 1), "usable from the next sequence");
    assert!(!p1.may_submit(&dom(), &carol, "p1", answer.sequence));
    wait_until("p2 folds carol's hosting", || p2.hosts_of(&dom(), &carol, LATEST).is_some_and(|h| h.contains_key("p1"))).await;

    let reader = ParticipantStore::connect("p1", &p1_store).await.unwrap();
    let stored = stored_topology(&reader, &dom()).await.unwrap();
    let hosting = stored.iter().map(|(_, s)| s).find(|s| matches!(s.tx.mapping, Mapping::Hosting { .. })).unwrap();
    assert_eq!(hosting.signature, None);
    let signers: BTreeSet<_> = hosting.co_signatures.iter().map(|s| s.signed_by()).collect();
    assert_eq!(signers, BTreeSet::from([public_key(&wallet_key("carol")).fingerprint(),
        public_key(&member_key("p1")).fingerprint()]));
}

/// **R14: an onboarding this participant would not build is refused before anything is
/// ordered**, with `INVALID_ARGUMENT`: Canton's `ExternalPartyOnboardingDetails` rules (no
/// `Submission`, this participant the one host, a `Confirmation` host), one key set and one
/// hosting for one party, and the party's signatures, every key on the key set and the threshold
/// on the hosting, each verifying over the transaction's hash on this domain.
#[tokio::test(flavor = "multi_thread")]
async fn an_onboarding_this_participant_would_not_build_is_refused_before_anything_is_ordered() {
    let topologies = Topologies::from_genesis([(dom(), genesis())]);
    let counting = Counting { inner: SequencerHandle::spawn(4), envelopes: Arc::default() };
    let admin = admin_on("p1", counting.clone(), &topologies);
    let (carol, key) = (external("carol"), wallet_key("carol"));
    let keys = TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::PartyKey { party: carol.clone(), keys: PartyKeys::single(public_key(&key)) } };
    let hosting = |hosts: &[(&str, Permission)], threshold| TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::Hosting { party: carol.clone(), threshold,
            hosts: hosts.iter().map(|(h, p)| (h.to_string(), *p)).collect() } };
    let good = hosting(&[("p1", Permission::Confirmation)], 1);
    let other = wallet_key("someone else");
    let two_keys = TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::PartyKey { party: carol.clone(),
        keys: PartyKeys { threshold: 1, keys: BTreeSet::from([public_key(&key), public_key(&other)]) } } };
    let mut wrong_domain = signed_by(&[keys.clone(), good.clone()], &[&key]);
    wrong_domain[1].signatures = vec![co_sign(&key, &DomainId::new("elsewhere").unwrap(), &good)];
    let mut hosting_unsigned = signed_by(&[keys.clone(), good.clone()], &[&key]);
    hosting_unsigned[1].signatures.clear();
    let member = TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::Member { id: "p9".into(), key: Some(public_key(&other)) } };
    let cases: Vec<(&str, Vec<Onboarding>, &str)> = vec![
        ("submission", signed_by(&[keys.clone(), hosting(&[("p1", Permission::Submission)], 1)], &[&key]), "Submission"),
        ("another host", signed_by(&[keys.clone(), hosting(&[("p2", Permission::Confirmation)], 1)], &[&key]), "submit the allocation on p2"),
        ("two hosts", signed_by(&[keys.clone(), hosting(&[("p1", Permission::Confirmation), ("p2", Permission::Confirmation)], 1)], &[&key]), "just topology"),
        ("observation", signed_by(&[keys.clone(), hosting(&[("p1", Permission::Observation)], 1)], &[&key]), "Confirmation"),
        ("threshold", signed_by(&[keys.clone(), hosting(&[("p1", Permission::Confirmation)], 2)], &[&key]), "threshold 1"),
        ("no hosting", signed_by(std::slice::from_ref(&keys), &[&key]), "lacks one"),
        ("two key sets", signed_by(&[keys.clone(), keys.clone(), good.clone()], &[&key]), "repeats"),
        ("a member", signed_by(&[keys.clone(), good.clone(), member], &[&key]), "unsupported"),
        ("a remove", signed_by(&[keys.clone(), TopologyTransaction { op: Op::Remove, ..good.clone() }], &[&key]), "Remove"),
        ("another party's hosting", signed_by(&[keys.clone(), TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::single_host(external("dave"), "p1") }], &[&key]), "the hosting for"),
        ("a stranger's signature", signed_by(&[keys.clone(), good.clone()], &[&key, &other]), "not a key of the party"),
        ("another domain's signature", wrong_domain, "does not verify"),
        ("a key that proves nothing", signed_by(&[two_keys, good.clone()], &[&key]), "needs every one"),
        ("an unsigned hosting", hosting_unsigned, "needs 1"),
        ("a key set at threshold 0", signed_by(&[TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::PartyKey { party: carol.clone(), keys: PartyKeys { threshold: 0,
                keys: BTreeSet::from([public_key(&key)]) } } }, good.clone()], &[&key]), "threshold must be"),
        // Review finding: a key set the fold refuses would let its hosting fold alone, as a
        // local party's of p1, whose member key names it.
        ("a party its key set does not name", {
            let squat = local("squat", "p1");
            signed_by(&[TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::PartyKey {
                party: squat.clone(), keys: PartyKeys::single(public_key(&other)) } },
                TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::Hosting { party: squat,
                    threshold: 1, hosts: BTreeMap::from([("p1".to_string(), Permission::Confirmation)]) } }], &[&other])
        }, "not named by a key"),
    ];
    for (what, onboarding, says) in cases {
        let e = admin.allocate_external_party("", onboarding).await.unwrap_err();
        assert!(matches!(&e, AdminError::Invalid(m) if m.contains(says)), "{what}: {e:?}");
    }
    assert_eq!(counting.envelopes.load(std::sync::atomic::Ordering::SeqCst), 0, "nothing was ordered");
    assert!(matches!(admin.generate_external_party_topology("", "", &public_key(&key)), Err(AdminError::Invalid(_))),
        "a hint is required, as Canton's is");
}

/// **A transaction that carries its own signature is refused at the wire**: the party's
/// signatures travel beside it, so it is not one `GenerateExternalPartyTopology` built.
#[tokio::test(flavor = "multi_thread")]
async fn an_onboarding_transaction_carrying_its_own_signature_is_refused() {
    use altcanton_proto::admin::{allocate_external_party_request::SignedTransaction, AllocateExternalPartyRequest};
    let topologies = Topologies::from_genesis([(dom(), genesis())]);
    let admin = admin_on("p1", SequencerHandle::spawn(4), &topologies);
    let t = admin.generate_external_party_topology("", "carol", &public_key(&wallet_key("carol"))).unwrap();
    let mut client = serve(admin).await;
    let transactions = t.transactions.iter().map(|tx| {
        let mut s = unsigned(tx.clone());
        s.co_signatures.push(co_sign(&wallet_key("carol"), &dom(), tx));
        SignedTransaction { transaction: encode_topology_transaction_bytes(&s), signatures: vec![] }
    }).collect();
    let e = client.allocate_external_party(AllocateExternalPartyRequest { domain: String::new(),
        onboarding_transactions: transactions }).await.unwrap_err();
    assert_eq!(e.code(), Code::InvalidArgument, "{e:?}");
    assert!(e.message().contains("carries no signature itself"), "{}", e.message());
}

/// R5 for external parties: a hosted party is refused at generation and at allocation, and an
/// onboarding generated before another key set took its serial is refused as stale, all without
/// ordering anything; a party whose hosting was removed is onboarded again at the next serials.
#[tokio::test(flavor = "multi_thread")]
async fn an_existing_party_and_a_stale_onboarding_are_refused_and_a_removed_one_returns() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, _) = node(&server, &handle, "p1", genesis(), Duration::ZERO).await;
    let counting = Counting { inner: handle.clone(), envelopes: Arc::default() };
    let admin = admin_on("p1", counting.clone(), &p1);
    let envelopes = || counting.envelopes.load(std::sync::atomic::Ordering::SeqCst);

    let carol = external("carol");
    let mut first = onboarding(&admin, "carol");
    // Review finding: a signer named twice keeps one signature, as Canton deduplicates; the fold
    // would refuse a repeated co-signer and leave the key set without its host.
    let repeated = first[1].signatures[0].clone();
    first[1].signatures.push(repeated);
    admin.allocate_external_party("", first.clone()).await.unwrap();
    assert_eq!(envelopes(), 2);
    let exists = AdminError::AlreadyExists { party: carol.clone(), permission: Permission::Confirmation };
    assert_eq!(admin.generate_external_party_topology("", "carol", &public_key(&wallet_key("carol"))), Err(exists.clone()));
    assert_eq!(admin.allocate_external_party("", first).await.unwrap_err(), exists);

    // dave's onboarding is generated; then a key set for dave is ordered by other means.
    let dave = external("dave");
    let stale = onboarding(&admin, "dave");
    let keys = stale[0].tx.clone();
    let mut signed = unsigned(keys.clone());
    signed.co_signatures.push(co_sign(&wallet_key("dave"), &dom(), &keys));
    Orderer::submit(&handle, "p1".into(), vec![Envelope::broadcast(encode_topology_transaction_bytes(&signed))])
        .await.unwrap();
    wait_until("p1 folds dave's key set", || p1.read()[&dom()].party_keys(&dave, LATEST).is_some()).await;
    let e = admin.allocate_external_party("", stale).await.unwrap_err();
    assert!(matches!(&e, AdminError::Refused(m) if m.contains("generate the topology again")), "{e:?}");
    assert_eq!(envelopes(), 2, "a refused onboarding orders nothing");
    // A key on a scheme the domain does not accept: the dry run of the key set's fold refuses it
    // before anything is ordered.
    let ml_dsa = SigningKey::generate_ml_dsa_65().unwrap();
    let t = admin.generate_external_party_topology("", "erin", &public_key(&ml_dsa)).unwrap();
    let e = admin.allocate_external_party("", signed_by(&t.transactions, &[&ml_dsa])).await.unwrap_err();
    assert!(matches!(&e, AdminError::Refused(m) if m.contains("key set would be refused")), "{e:?}");
    assert_eq!(envelopes(), 2, "the dry run orders nothing");
    // Generated again, it rotates the key set to itself and hosts dave.
    admin.allocate_external_party("", onboarding(&admin, "dave")).await.unwrap();
    assert_eq!(p1.read()[&dom()].last_serial(&MappingKey::PartyKey(dave.clone())), Some(2));

    // carol's hosting removed by p1, her sole host; her wallet onboards her again.
    let remove = TopologyTransaction { op: Op::Remove, serial: 2, mapping: Mapping::Hosting { party: carol.clone(),
        threshold: 1, hosts: BTreeMap::from([("p1".to_string(), Permission::Confirmation)]) } };
    let mut signed = unsigned(remove.clone());
    signed.co_signatures.push(co_sign(&member_key("p1"), &dom(), &remove));
    Orderer::submit(&handle, "p1".into(), vec![Envelope::broadcast(encode_topology_transaction_bytes(&signed))])
        .await.unwrap();
    wait_until("p1 folds the removal", || p1.hosts_of(&dom(), &carol, LATEST).is_none()).await;
    admin.allocate_external_party("", onboarding(&admin, "carol")).await.expect("onboarded again");
    let t = &p1.read()[&dom()];
    assert_eq!(t.last_serial(&MappingKey::Hosting(carol.clone())), Some(3));
    assert_eq!(t.last_serial(&MappingKey::PartyKey(carol.clone())), Some(2));
    assert!(p1.may_submit(&dom(), &carol, "p1", LATEST));
}

/// **R6 and R14: a key set and its hosting always share one message, whatever the batch.** At a
/// batch of 2, a local allocation already waiting leaves no room for both, so the onboarding
/// opens the next batch, and no message holds three; at a batch of 1 it travels whole, alone.
#[tokio::test(flavor = "multi_thread")]
async fn an_onboarding_is_never_split_across_messages() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, _) = node(&server, &handle, "p1", genesis(), Duration::ZERO).await;
    for (batch, name) in [(2, "erin"), (1, "frank")] {
        let recording = Recording { inner: handle.clone(), sizes: Arc::default() };
        let admin = Arc::new(PartyAdmin::with_batching("p1".into(),
            BTreeMap::from([(dom(), (recording.clone(), signer("p1")))]), p1.clone(), batch, Duration::from_millis(300)));
        let local_call = { let admin = admin.clone(); tokio::spawn(async move { admin.allocate_party(&format!("l{batch}"), "").await }) };
        tokio::time::sleep(Duration::from_millis(20)).await;
        let o = onboarding(&admin, name);
        let allocated = admin.allocate_external_party("", o).await.expect("onboarded");
        let local_seq = local_call.await.unwrap().expect("the local party is allocated too").sequence;
        assert_ne!(local_seq, allocated.sequence, "batch {batch}: the onboarding opened a batch of its own");
        // Review finding: the carry is what keeps a batch at its size; a pending larger than a
        // batch travels alone.
        let mut sizes = recording.sizes.lock().unwrap().clone();
        sizes.sort_unstable();
        assert_eq!(sizes, vec![1, 2], "batch {batch}: envelopes per message, in any order (batches are pipelined)");
        let party = external(name);
        let t = &p1.read()[&dom()];
        for key in [MappingKey::PartyKey(party.clone()), MappingKey::Hosting(party.clone())] {
            assert_eq!(t.last_entry(&key).map(|(from, _)| from), Some(allocated.sequence + 1), "batch {batch}: {key:?}");
        }
    }
}

/// **Review finding: a hosting the fold refuses after its key set folded is reported as such.**
/// p1 is no member of the domain, which no check before ordering reads, so the key set folds and
/// the hosting is refused: the answer names both outcomes, and the key set is left without a host.
#[tokio::test(flavor = "multi_thread")]
async fn a_hosting_refused_after_its_key_set_folded_is_reported() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let only_p2 = Topology::genesis_with_members([("p2".to_string(), Some(public_key(&member_key("p2"))))]);
    let (p1, _) = node(&server, &handle, "p1", only_p2, Duration::ZERO).await;
    let admin = admin("p1", &handle, &p1);
    let e = admin.allocate_external_party("", onboarding(&admin, "carol")).await.unwrap_err();
    assert!(matches!(&e, AdminError::Refused(m) if m.contains("its key set folded, and its hosting was refused")
        && m.contains("p1")), "{e:?}");
    let carol = external("carol");
    assert!(p1.read()[&dom()].party_keys(&carol, LATEST).is_some());
    assert!(p1.hosts_of(&dom(), &carol, LATEST).is_none());
}

/// R5 for external parties: two concurrent onboardings of one party order it once. One folds;
/// the other waits on the party's lock and answers `ALREADY_EXISTS`.
#[tokio::test(flavor = "multi_thread")]
async fn two_concurrent_onboardings_of_one_party_order_it_once() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let (p1, _) = node(&server, &handle, "p1", genesis(), Duration::from_millis(50)).await;
    let counting = Counting { inner: handle.clone(), envelopes: Arc::default() };
    let admin = admin_on("p1", counting.clone(), &p1);
    let o = onboarding(&admin, "carol");
    let (a, b) = tokio::join!(admin.allocate_external_party("", o.clone()), admin.allocate_external_party("", o));
    let exists = AdminError::AlreadyExists { party: external("carol"), permission: Permission::Confirmation };
    match (&a, &b) {
        (Ok(_), Err(e)) | (Err(e), Ok(_)) => assert_eq!(e, &exists),
        other => panic!("expected one onboarding and one ALREADY_EXISTS, got {other:?}"),
    }
    assert_eq!(counting.envelopes.load(std::sync::atomic::Ordering::SeqCst), 2, "one onboarding was ordered");
}
