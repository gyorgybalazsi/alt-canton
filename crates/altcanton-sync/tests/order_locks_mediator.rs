//! Piece 4 in the mediator: a verdict releases its request's locks in the same
//! order item (N8), a stale release falls back to a reject (N8), and an item
//! whose locks no verdict will release is released at its deadline (N15).
//!
//! The in-process sequencer holds the lock set, so these drive the real rules.

use altcanton_chain::{OrderError, OrderItem};
use altcanton_model::{fm, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_proto::confirmation::{decode_verdict_bytes, encode_confirmation_response_bytes,
    encode_informee_tree_bytes};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::mediator::{self, ConfirmationResponse, ViewResponse};
use altcanton_sync::order_locks::OrderLocks;
use altcanton_sync::SequencerHandle;
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::view::{CoreAction, CoreExercise, CoreKind, Informee, Role, View};
use altcanton_validation::testing::{keyed, signed_response, signed_tree, topology_key};
use altcanton_validation::Hash;
use altcanton_model::DomainId;
use std::time::Duration;
use tokio::sync::mpsc;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
const X: Hash = Hash([7; 32]);

fn tree(node: u8) -> InformeeTree {
    let view = View {
        core: vec![CoreAction { node_seed: Seed([node; 32]), parent: None,
            kind: CoreKind::Exercise(CoreExercise { target: ContractId("t".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: true, interface: None }) }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![],
    };
    signed_tree(informee_tree(&[view], &[p("alice")], LT), "p1", &DomainId::default_domain())
}

fn config(timeout_ms: u64, backstop_ms: u64) -> MediatorConfig {
    MediatorConfig {
        mediator: "mediator".to_string(),
        parties: keyed(Topology::from_pairs([(p("alice"), "p1".to_string())])).into(),
        confirmation_timeout_ms: timeout_ms,
        deadline_backstop_ms: backstop_ms,
        topology_key: None,
        domain: DomainId::default_domain(),
        signers: topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    }
}

/// A request item: the tree to the mediator, and `X` declared beside it.
fn request(t: &InformeeTree) -> OrderItem {
    OrderItem { sender: "p1".into(),
        envelopes: vec![Envelope::to(vec!["mediator".into()], encode_informee_tree_bytes(t))],
        nullifiers: vec![X], release: None, max_record_time: None }
}

fn take_x() -> OrderItem {
    OrderItem { sender: "p2".into(), envelopes: vec![], nullifiers: vec![X], release: None, max_record_time: None }
}

async fn approve(handle: &SequencerHandle, t: &InformeeTree) {
    let response = signed_response(ConfirmationResponse { signature: altcanton_model::Signature::unsigned(), sender: "p1".into(),
        root_hash: t.root_hash, views: vec![ViewResponse { view_hash: t.views[0].view_hash,
            parties: vec![p("alice")], approve: true, reason: None }] }, &DomainId::default_domain());
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_confirmation_response_bytes(&response))]).await.unwrap();
}

/// The next message the mediator sent, with the verdict it carries if any.
async fn next_from_mediator(rx: &mut mpsc::Receiver<SequencedMessage>) -> SequencedMessage {
    let read = async {
        while let Some(msg) = rx.recv().await {
            if msg.sender == "mediator" { return msg; }
        }
        panic!("the sequencer closed");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("a mediator order within 5s")
}

fn verdict_in(msg: &SequencedMessage) -> Option<altcanton_validation::Verdict> {
    msg.envelopes.iter().find_map(|e| decode_verdict_bytes(&e.payload).ok())
}

async fn start(locks: OrderLocks, cfg: MediatorConfig)
    -> (SequencerHandle, mpsc::Receiver<SequencedMessage>, tokio::task::JoinHandle<Result<(), mediator::VerdictNotOrdered>>)
{
    let handle = SequencerHandle::spawn_with(DomainId::default_domain(), 1024, locks);
    let alice = handle.subscribe("p1".into()).await;
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let running = tokio::spawn(mediator::run(handle.clone(), cfg, inbox));
    (handle, alice, running)
}

/// N8: the request holds `X` until its verdict, and the verdict's own item
/// releases it.
#[tokio::test]
async fn an_approving_verdict_releases_its_requests_locks() {
    let (handle, mut alice, _m) = start(OrderLocks::new("mediator", 1_000), config(30_000, 30_000)).await;
    let t = tree(1);
    let seq = handle.order(request(&t)).await.unwrap();
    assert!(matches!(handle.order(take_x()).await, Err(OrderError::Conflict { .. })),
        "the request holds X while it is in flight");
    approve(&handle, &t).await;
    let msg = next_from_mediator(&mut alice).await;
    assert!(verdict_in(&msg).unwrap().approve);
    assert_eq!(msg.release, Some(seq), "the verdict's own item names the request");
    handle.order(take_x()).await.expect("X is free once the verdict is ordered");
}

/// `check_tree`'s rejection is a verdict too, and it releases.
#[tokio::test]
async fn a_rejected_trees_verdict_releases_its_locks() {
    let (handle, mut alice, _m) = start(OrderLocks::new("mediator", 1_000), config(30_000, 30_000)).await;
    let mut t = tree(2);
    t.views[0].threshold += 1;
    let seq = handle.order(request(&t)).await.unwrap();
    let msg = next_from_mediator(&mut alice).await;
    assert!(!verdict_in(&msg).unwrap().approve);
    assert_eq!(msg.release, Some(seq));
    handle.order(take_x()).await.expect("X is free once the reject is ordered");
}

/// N15. An item takes `X` and carries no tree, so no aggregation starts and no
/// verdict will come. Nothing else is ordered, so `D` never passes; only the
/// mediator's backstop frees `X`.
#[tokio::test]
async fn a_tree_less_item_is_released_on_a_quiet_network() {
    let (handle, mut alice, _m) = start(OrderLocks::new("mediator", 1_000), config(u64::MAX, 50)).await;
    let seq = handle.order(take_x()).await.unwrap();
    let msg = next_from_mediator(&mut alice).await;
    assert!(msg.envelopes.is_empty(), "a release-only item carries nothing to read");
    assert_eq!(msg.release, Some(seq));
    handle.order(take_x()).await.expect("X is free after the release-only item");
}

/// N15 on a network that is still moving (issue #86). The orphan's deadline is
/// the item's own record time plus the confirmation timeout, so the next message
/// stamped past it frees `X`. The backstop is out of reach.
#[tokio::test]
async fn a_tree_less_item_is_released_at_its_record_time_deadline() {
    let (handle, mut alice, _m) = start(OrderLocks::new("mediator", 1_000), config(1, u64::MAX)).await;
    let seq = handle.order(take_x()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    handle.submit("p1".into(), vec![Envelope::broadcast(vec![9u8])]).await.unwrap();
    let msg = next_from_mediator(&mut alice).await;
    assert!(msg.envelopes.is_empty(), "a release-only item carries nothing to read");
    assert_eq!(msg.release, Some(seq));
    handle.order(take_x()).await.expect("X is free after the release-only item");
}

/// N8's safety rule. The request's lock expires (`D` = 1 ms of record time) and
/// another item takes `X` over before the approve. Ordered as it stands, the approve
/// would commit a consume while another request holds the contract, so it goes out
/// as a `timeout` reject with no release, and the new holder keeps `X`. A `D` below
/// the confirmation timeout is what the binary's configuration refuses (issue #310);
/// built by hand here, it is the only way to reach the fallback.
#[tokio::test]
async fn an_approve_whose_locks_expired_goes_out_as_a_timeout_reject() {
    let (handle, mut alice, running) = start(OrderLocks::new("mediator", 1), config(30_000, 30_000)).await;
    let t = tree(3);
    let seq = handle.order(request(&t)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    handle.order(take_x()).await.expect("D = 1 ms lets an order 5 ms later take X over");
    approve(&handle, &t).await;
    let msg = next_from_mediator(&mut alice).await;
    let verdict = verdict_in(&msg).unwrap();
    assert!(!verdict.approve, "{verdict:?}");
    assert_eq!(verdict.reason.unwrap().code, ReasonCode::Timeout);
    assert_eq!(msg.release, None, "the fallback releases nothing");
    assert_ne!(Some(seq), msg.release);
    assert!(!running.is_finished(), "a stale release does not stop the mediator");
}

/// Issue #310. `D` is in record time, so junk traffic cannot expire a live request's
/// locks: two hundred empty items, five times the old `D` of 40 sequences, are ordered
/// while the request waits, and another request's order of `X` is still refused. The
/// approve then goes out as an approve that releases the request's own lock. Under a
/// sequence-counted `D` of 40 the takeover succeeds and the approve becomes a `timeout`
/// reject, which is the liveness attack #86 closed for the deadline.
#[tokio::test]
async fn junk_traffic_does_not_expire_a_live_requests_locks() {
    let (handle, mut alice, _m) = start(
        OrderLocks::new("mediator", altcanton_sync::order_locks::DEFAULT_LOCK_TTL_MS),
        config(30_000, 30_000)).await;
    let t = tree(5);
    let seq = handle.order(request(&t)).await.unwrap();
    for _ in 0..200 {
        handle.order(OrderItem { sender: "p2".into(), envelopes: vec![Envelope::broadcast(vec![0u8])],
            nullifiers: vec![], release: None, max_record_time: None }).await.unwrap();
    }
    assert!(matches!(handle.order(take_x()).await, Err(OrderError::Conflict { .. })),
        "no count of orders expires a lock inside its record-time TTL");
    approve(&handle, &t).await;
    let msg = next_from_mediator(&mut alice).await;
    let verdict = verdict_in(&msg).unwrap();
    assert!(verdict.approve, "{verdict:?}");
    assert_eq!(msg.release, Some(seq), "the approve releases the request's own lock");
    handle.order(take_x()).await.expect("X is free once the verdict is ordered");
}

/// The sequencer behind a log of every item the mediator hands it.
#[derive(Clone)]
struct Recording { handle: SequencerHandle, items: std::sync::Arc<std::sync::Mutex<Vec<OrderItem>>> }

impl altcanton_chain::Orderer for Recording {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros()))
    }

    fn order(&self, item: OrderItem) -> impl Future<Output = Result<u64, OrderError>> + Send {
        self.items.lock().unwrap().push(item.clone());
        let handle = self.handle.clone();
        async move { altcanton_chain::Orderer::order(&handle, item).await }
    }
}

/// **The release names the request's nullifiers, not only its sequence** (4-3). The gRPC
/// sequencer reads the sequence alone, so nothing above can see the list: the chain needs it,
/// because each lock it closes is an account the nullifier's address names. Both of the
/// mediator's releasing items carry it, the verdict's and N15's release-only one.
#[tokio::test]
async fn every_release_the_mediator_orders_names_the_requests_nullifiers() {
    use altcanton_chain::Release;
    let handle = SequencerHandle::spawn_with(DomainId::default_domain(), 1024, OrderLocks::new("mediator", 1_000));
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = config(1_000, 50);
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let recording = Recording { handle: handle.clone(), items: Default::default() };
    let _m = tokio::spawn(mediator::run(recording.clone(), cfg, inbox));
    const Y: Hash = Hash([8; 32]);

    let t = tree(4);
    let mut item = request(&t);
    item.nullifiers = vec![X, Y];
    let seq = handle.order(item).await.unwrap();
    approve(&handle, &t).await;
    next_from_mediator(&mut alice).await;
    let orphan = handle.order(OrderItem { sender: "p2".into(), envelopes: vec![], nullifiers: vec![Y, X],
        release: None, max_record_time: None }).await.unwrap();
    next_from_mediator(&mut alice).await;

    let releases: Vec<Release> = recording.items.lock().unwrap().iter()
        .filter_map(|i| i.release.clone()).collect();
    assert_eq!(releases, vec![Release { holder: seq, nullifiers: vec![X, Y] },
        Release { holder: orphan, nullifiers: vec![Y, X] }]);
}

/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;
