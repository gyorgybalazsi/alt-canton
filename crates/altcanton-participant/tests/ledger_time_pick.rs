//! The ledger time design, L2, at the submitter: `Prepare` interprets at a provisional
//! time, and the routed domain's time settles it. Within half the tolerance it stands;
//! otherwise the request runs again at the domain's time, up to three interpretations.
//!
//! The domain's clock here is an orderer whose `domain_time` the test scripts, because a
//! real one never jumps between two reads of one `Prepare`. Needs the `surreal` program
//! for the store the submission service reads. Run with `-- --test-threads=1`, as the rest
//! of this crate.

use altcanton_chain::{OrderError, OrderItem, Orderer};
use altcanton_execution::testing::{fixture_path, vet_fixtures};
use altcanton_model::{DomainId, Topology};
use altcanton_participant::submission::{one_route, SubmissionService};
use altcanton_participant::topology::Topologies;
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, SubmitCommandsRequest};
use altcanton_proto::transaction as tx;
use altcanton_store::testing::TestServer;
use altcanton_sync::SequencerHandle;
use altcanton_validation::testing::{keyed, signer};
use altcanton_view::ParticipantStore;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Channel, Server};
use tonic::Code;

/// A domain time of no zero byte, far from the epoch.
const BASE: i64 = 1_764_000_123_456_789;
/// Forty seconds: past half the default 60 s tolerance, inside the whole of it.
const STEP: i64 = 40_000_000;

/// A domain whose clock reads `times[n]` at its `n`th read, and the last entry after. With
/// no times at all, every read fails, as an unreachable RPC endpoint's does.
#[derive(Clone)]
struct ScriptedClock { inner: SequencerHandle, times: Arc<Vec<i64>>, reads: Arc<AtomicUsize> }

impl Orderer for ScriptedClock {
    fn order(&self, item: OrderItem) -> impl std::future::Future<Output = Result<u64, OrderError>> + Send {
        self.inner.order(item)
    }
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, OrderError>> + Send {
        let n = self.reads.fetch_add(1, Ordering::SeqCst);
        std::future::ready(match self.times.last() {
            None => Err(OrderError::Rpc(tonic::Status::unavailable("the domain's clock is unreachable"))),
            Some(last) => Ok(*self.times.get(n).unwrap_or(last)),
        })
    }
}

async fn p1(server: &TestServer, times: Vec<i64>) -> (SubmissionClient<Channel>, Arc<AtomicUsize>) {
    let (client, mut reads, _) = p1_on(server, vec![(DomainId::default_domain(), times)]).await;
    (client, reads.remove(0))
}

/// [`p1`], ordering on each domain under its own scripted clock, with one topology on each.
async fn p1_on(server: &TestServer, clocks: Vec<(DomainId, Vec<i64>)>)
    -> (SubmissionClient<Channel>, Vec<Arc<AtomicUsize>>, ParticipantStore)
{
    let t = vet_fixtures(keyed(Topology::parse("alice=p1").unwrap()));
    let store = ParticipantStore::connect("p1", &server.database("p1").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let mut reads = Vec::new();
    let mut routes = std::collections::BTreeMap::new();
    for (dom, times) in &clocks {
        let r = Arc::new(AtomicUsize::new(0));
        reads.push(r.clone());
        let clock = ScriptedClock { inner: SequencerHandle::spawn(16), times: Arc::new(times.clone()), reads: r };
        routes.append(&mut one_route(dom.clone(), "mediator".into(), clock, signer("p1")));
    }
    let (_outcomes, received) = tokio::sync::broadcast::channel(16);
    let svc = SubmissionService::new("p1".into(), routes,
        store.inner.clone(), vec![("counter".into(), fixture_path("counter").into())], received,
        Topologies::from_genesis(clocks.into_iter().map(|(d, _)| (d, t.clone()))));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    (SubmissionClient::connect(format!("http://{addr}")).await.unwrap(), reads, store)
}

fn counter() -> SubmitCommandsRequest {
    let field = |k: &str, v: altcanton_model::Value| tx::FieldEntry { key: k.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) };
    SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: None,
        act_as: vec!["alice".into()], seed: vec![5; 32],
        commands: vec![Command { kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
            arguments: Some(Arguments { fields: vec![field("owner", altcanton_model::Value::Party("alice".into())),
                field("count", altcanton_model::Value::Int64(0))] }) })) }],
        user_id: String::new(),
    }
}

/// A clock that holds still: the provisional time stands, after one interpretation and
/// two reads, the provisional one and the settling one.
#[tokio::test]
async fn a_provisional_time_within_half_the_tolerance_stands() {
    let server = TestServer::start().await;
    let (mut client, reads) = p1(&server, vec![BASE]).await;
    let prepared = client.prepare(counter()).await.unwrap().into_inner();
    assert_eq!(prepared.ledger_time, Some(BASE));
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

/// The domain's clock moves 40 s between the provisional read and the settling one, so the
/// provisional time is more than half the tolerance behind it. The request runs again at
/// the domain's time, and that one stands.
#[tokio::test]
async fn a_provisional_time_the_domain_has_left_behind_is_replaced_by_the_domains() {
    let server = TestServer::start().await;
    let (mut client, reads) = p1(&server, vec![BASE, BASE + STEP]).await;
    let prepared = client.prepare(counter()).await.unwrap().into_inner();
    assert_eq!(prepared.ledger_time, Some(BASE + STEP));
    assert_eq!(reads.load(Ordering::SeqCst), 3);
}

/// A clock that keeps running away is given three interpretations, then refused as
/// `unavailable`, which a client retries.
#[tokio::test]
async fn a_domain_time_that_never_settles_is_refused_after_three_interpretations() {
    let server = TestServer::start().await;
    let (mut client, reads) = p1(&server, (0..8).map(|n| BASE + n * STEP).collect()).await;
    let refused = client.prepare(counter()).await.unwrap_err();
    assert_eq!(refused.code(), Code::Unavailable, "{refused:?}");
    assert!(refused.message().contains("3 settling interpretations"), "{}", refused.message());
    // The provisional read, and one settling read after each of the three interpretations.
    assert_eq!(reads.load(Ordering::SeqCst), 4);
}

/// A wallet that prepares, stalls past half the tolerance, and prepares the same change
/// again gets a fresh ledger time and a fresh root, not the stale one every confirmer would
/// reject. The control: with the clock still, the second `Prepare` answers the first's.
#[tokio::test]
async fn a_repeated_prepare_of_a_stale_request_prepares_it_again() {
    let server = TestServer::start().await;
    let request = counter();
    let (mut client, _) = p1(&server, vec![BASE]).await;
    let first = client.prepare(request.clone()).await.unwrap().into_inner();
    let again = client.prepare(request.clone()).await.unwrap().into_inner();
    assert_eq!((again.ledger_time, &again.root_hash), (first.ledger_time, &first.root_hash));

    let server = TestServer::start().await;
    let (mut client, _) = p1(&server, vec![BASE, BASE, BASE + STEP]).await;
    let first = client.prepare(request.clone()).await.unwrap().into_inner();
    assert_eq!(first.ledger_time, Some(BASE));
    let again = client.prepare(request).await.unwrap().into_inner();
    assert_eq!(again.ledger_time, Some(BASE + STEP));
    assert_ne!(again.root_hash, first.root_hash, "the root covers the ledger time");
}

/// Several domains and none named: one whose time cannot be read is skipped like one whose
/// interpretation fails, so the request is judged on the
/// other. The router drops the dead clock's domain, although it ranks first by id, so a
/// create that names no domain prepares on `domain-b` (found by the router's independent
/// review: before, `domain-a`'s clock refused it).
#[tokio::test]
async fn an_unreadable_domain_time_does_not_refuse_a_request_another_domain_judges() {
    let server = TestServer::start().await;
    let (mut client, _, _) = p1_on(&server, vec![(DomainId::new("domain-a").unwrap(), vec![]),
        (DomainId::new("domain-b").unwrap(), vec![BASE])]).await;
    let prepared = client.prepare(counter()).await.expect("domain-b carries it").into_inner();
    assert_eq!(prepared.domain, "domain-b");
}

/// alice's counter, created at `created_at` and applied to p1's store on the default
/// domain, as if a transaction ordered there had made it. Returns its id.
async fn a_counter_created_at(store: &ParticipantStore, created_at: i64) -> String {
    let tx = altcanton_execution::interp::Interpreter::new(vec![("counter".into(), fixture_path("counter").into())])
        .unwrap()
        .with_ledger_time(created_at)
        .run_create_command(vec![altcanton_model::PartyId("alice".into())], altcanton_model::Seed([4; 32]),
            &altcanton_model::CodeRef::new("counter", "Counter"),
            altcanton_model::fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64})
        .await.unwrap();
    altcanton_view::apply_sequenced(store, &DomainId::default_domain(), 0, &tx,
        &[altcanton_model::PartyId("alice".into())]).await.unwrap();
    let altcanton_model::transaction::Action::Create(c) = &tx.roots[0] else { panic!("one create") };
    assert_eq!(c.created_at, created_at);
    c.contract_id.0.clone()
}

fn increment(target: &str) -> SubmitCommandsRequest {
    use altcanton_proto::participant::ExerciseCommand;
    SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: None,
        act_as: vec!["alice".into()], seed: vec![5; 32],
        commands: vec![Command { kind: Some(Kind::Exercise(ExerciseCommand {
            target: target.into(), choice: "Increment".into(),
            argument: Some(Arguments { fields: vec![] }), code_ref: None, interface: None })) }],
        user_id: String::new(),
    }
}

/// L2: an input created ahead of the domain's time. The first interpretation runs at the
/// domain's time, earlier than the input, so the request runs again at the input's
/// creation time and waits until the domain's time is within half the tolerance of it.
/// Four reads: the provisional one, two settling ones, and one after the wait.
#[tokio::test]
async fn an_input_created_ahead_of_the_domain_raises_the_ledger_time_and_waits() {
    let server = TestServer::start().await;
    let ahead = BASE + STEP;
    let (mut client, mut reads, store) = p1_on(&server,
        vec![(DomainId::default_domain(), vec![BASE, BASE, BASE, ahead])]).await;
    let target = a_counter_created_at(&store, ahead).await;
    let started = std::time::Instant::now();
    let prepared = client.prepare(increment(&target)).await.unwrap().into_inner();
    assert_eq!(prepared.ledger_time, Some(ahead), "no earlier than the input's creation");
    assert_eq!(reads.remove(0).load(Ordering::SeqCst), 4);
    // 40 s ahead and a 30 s margin leave 10 s to wait, slept a second at a time.
    assert!(started.elapsed() >= std::time::Duration::from_millis(900), "{:?}", started.elapsed());
}

/// The control: an input created at the domain's time raises nothing and waits for
/// nothing, so the test above measures the input's time and not the exercise.
#[tokio::test]
async fn an_input_created_at_the_domains_time_does_not_move_the_ledger_time() {
    let server = TestServer::start().await;
    let (mut client, mut reads, store) = p1_on(&server, vec![(DomainId::default_domain(), vec![BASE])]).await;
    let target = a_counter_created_at(&store, BASE).await;
    let prepared = client.prepare(increment(&target)).await.unwrap().into_inner();
    assert_eq!(prepared.ledger_time, Some(BASE));
    assert_eq!(reads.remove(0).load(Ordering::SeqCst), 2);
}

/// An input created further ahead of the domain than the whole tolerance is not waited
/// for. The request is refused as `unavailable`, which a client retries once the gap
/// has closed, rather than held open for minutes.
#[tokio::test]
async fn an_input_further_ahead_than_the_tolerance_is_refused_not_waited_for() {
    let server = TestServer::start().await;
    let far = BASE + 3 * STEP;
    let (mut client, _, store) = p1_on(&server, vec![(DomainId::default_domain(), vec![BASE])]).await;
    let target = a_counter_created_at(&store, far).await;
    let started = std::time::Instant::now();
    let refused = client.prepare(increment(&target)).await.unwrap_err();
    assert_eq!(refused.code(), Code::Unavailable, "{refused:?}");
    assert!(refused.message().contains("more than its tolerance"), "{}", refused.message());
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
}

/// The refusal's boundary: an input exactly the whole tolerance past what the domain's
/// time allows is still waited for, not refused. Ninety seconds ahead, less the 30 s
/// margin, leaves 60 s to wait, the default tolerance itself. The clock reaches the input
/// after the first one-second sleep, so the wait is short.
#[tokio::test]
async fn an_input_exactly_the_tolerance_ahead_is_waited_for() {
    let server = TestServer::start().await;
    let edge = BASE + 90_000_000;
    let (mut client, _, store) = p1_on(&server,
        vec![(DomainId::default_domain(), vec![BASE, BASE, BASE, edge])]).await;
    let target = a_counter_created_at(&store, edge).await;
    let prepared = client.prepare(increment(&target)).await.unwrap().into_inner();
    assert_eq!(prepared.ledger_time, Some(edge));
}

/// The ledger time design, L8, at the submitter. A domain whose clock reads a year and more
/// behind the sequencer's gives a ledger time whose `max_record_time`, the ledger time plus
/// the tolerance, the sequencer's stamp has long passed, so the sequencer refuses the order.
/// The client reads `ABORTED`, and the change is free: the same command again is refused for
/// the same reason, not as a duplicate or as one in flight.
#[tokio::test]
async fn a_request_ordered_after_its_max_record_time_is_aborted_and_frees_its_change() {
    let server = TestServer::start().await;
    let (mut client, _) = p1(&server, vec![BASE]).await;
    let request = counter();
    for attempt in ["first", "second"] {
        let refused = client.submit_commands(request.clone()).await.unwrap_err();
        assert_eq!(refused.code(), Code::Aborted, "{attempt}: {refused:?}");
        assert!(refused.message().contains("not sequenced in time"), "{attempt}: {}", refused.message());
        // The maximum is the ledger time, the domain's, plus the default 60 s tolerance.
        assert!(refused.message().contains(&format!("max_record_time of {} µs", BASE + 60_000_000)),
            "{attempt}: {}", refused.message());
    }
}
