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
    let (client, mut reads) = p1_on(server, vec![(DomainId::default_domain(), times)]).await;
    (client, reads.remove(0))
}

/// [`p1`], ordering on each domain under its own scripted clock, with one topology on each.
async fn p1_on(server: &TestServer, clocks: Vec<(DomainId, Vec<i64>)>)
    -> (SubmissionClient<Channel>, Vec<Arc<AtomicUsize>>)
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
    (SubmissionClient::connect(format!("http://{addr}")).await.unwrap(), reads)
}

fn counter() -> SubmitCommandsRequest {
    let field = |k: &str, v: altcanton_model::Value| tx::FieldEntry { key: k.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) };
    SubmitCommandsRequest {
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: None,
        act_as: vec!["alice".into()], seed: vec![5; 32],
        commands: vec![Command { kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
            arguments: Some(Arguments { fields: vec![field("owner", altcanton_model::Value::Party("alice".into())),
                field("count", altcanton_model::Value::Int64(0))] }) })) }],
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
    let (mut client, _) = p1_on(&server, vec![(DomainId::new("domain-a").unwrap(), vec![]),
        (DomainId::new("domain-b").unwrap(), vec![BASE])]).await;
    let prepared = client.prepare(counter()).await.expect("domain-b carries it").into_inner();
    assert_eq!(prepared.domain, "domain-b");
}
