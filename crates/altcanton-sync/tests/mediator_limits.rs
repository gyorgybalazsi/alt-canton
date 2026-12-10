//! Issue #95: what the mediator holds at most. A tree past `max_tree_views` is
//! malformed, and a tree arriving while the live map is full, by count or by bytes,
//! draws `mediator_overloaded` at once rather than an aggregation.
//!
//! Each loop test drives the mediator through a real sequencer, because the live map
//! is the loop's own state and no other test can reach it.

use altcanton_model::{fm, ContractId, DomainId, NonEmpty, PartyId, Seed, Topology};
use altcanton_proto::confirmation::{decode_verdict_bytes, encode_confirmation_response_bytes,
    encode_informee_tree_bytes};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::mediator::{self, ConfirmationResponse, Verdict, ViewResponse};
use altcanton_sync::{check_tree_size, MediatorLimits, SequencerHandle};
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::testing::{keyed, signed_response, signed_tree, topology_key};
use altcanton_validation::view::{CoreAction, CoreExercise, CoreKind, Informee, Role, View};
use std::time::Duration;
use tokio::sync::mpsc;

const LT: i64 = 1_764_000_000_000_000;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn dom() -> DomainId { DomainId::default_domain() }

/// One view alice confirms. `n` sets its seed and target, so each `n` is a distinct
/// transaction with a root of its own.
fn view(n: u8) -> View {
    View {
        core: vec![CoreAction {
            node_seed: Seed([n; 32]),
            parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId(format!("t{n}")), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
                interface: None,
            }),
        }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![],
    }
}

fn tree(views: &[View]) -> InformeeTree { informee_tree(views, &[p("alice")], LT) }

/// The bytes the mediator receives, and counts against `max_live_bytes`.
fn bytes(t: &InformeeTree) -> Vec<u8> { encode_informee_tree_bytes(&signed_tree(t.clone(), "p1", &dom())) }

fn config(limits: MediatorLimits) -> MediatorConfig {
    MediatorConfig {
        mediator: "mediator".to_string(),
        parties: keyed(Topology::from_pairs([(p("alice"), "p1".to_string())])).into(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: None,
        domain: dom(),
        signers: topology_key().into(),
        limits,
    }
}

async fn start(limits: MediatorLimits) -> (SequencerHandle, mpsc::Receiver<SequencedMessage>) {
    let handle = SequencerHandle::spawn(1024);
    let p1 = handle.subscribe("p1".into()).await;
    let cfg = config(limits);
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));
    (handle, p1)
}

async fn submit(handle: &SequencerHandle, payload: Vec<u8>) {
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()], payload)]).await.unwrap();
}

/// p1 approves every view of `t` for alice.
async fn approve(handle: &SequencerHandle, t: &InformeeTree) {
    let response = ConfirmationResponse {
        signature: altcanton_model::Signature::unsigned(),
        sender: "p1".into(),
        root_hash: t.root_hash,
        views: t.views.iter().map(|v| ViewResponse {
            view_hash: v.view_hash, parties: vec![p("alice")], approve: true, reason: None,
        }).collect(),
    };
    submit(handle, encode_confirmation_response_bytes(&signed_response(response, &dom()))).await;
}

/// The next verdict p1 sees, within 5 s.
async fn next_verdict(rx: &mut mpsc::Receiver<SequencedMessage>) -> Verdict {
    let read = async {
        while let Some(msg) = rx.recv().await {
            for env in &msg.envelopes {
                if let Ok(v) = decode_verdict_bytes(&env.payload) { return v; }
            }
        }
        panic!("the sequencer closed before a verdict arrived");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("a verdict within 5s")
}

fn limits(max_live: usize, max_live_bytes: usize, max_tree_views: usize) -> MediatorLimits {
    MediatorLimits { max_live, max_live_bytes, max_tree_views, ..MediatorLimits::default() }
}

/// The boundary in both directions: as many views as the limit pass, one more is
/// malformed, and the detail names counts and no party.
#[test]
fn a_tree_past_the_view_limit_is_malformed() {
    let t = tree(&[view(1), view(2)]);
    assert!(check_tree_size(&t, &limits(1, 1, 2)).is_ok());
    let r = check_tree_size(&t, &limits(1, 1, 1)).unwrap_err();
    assert_eq!(r.code, ReasonCode::MalformedTree);
    assert!(!r.detail.contains("alice"), "{r}");
}

/// The loop runs the view check: a two-view tree under a limit of one is rejected
/// at once, with no response sent.
#[tokio::test]
async fn the_loop_rejects_a_tree_past_the_view_limit() {
    let (handle, mut p1) = start(limits(10, usize::MAX, 1)).await;
    let t = tree(&[view(1), view(2)]);
    submit(&handle, bytes(&t)).await;
    let v = next_verdict(&mut p1).await;
    assert_eq!((v.root_hash, v.approve), (t.root_hash, false));
    assert_eq!(v.reason.unwrap().code, ReasonCode::MalformedTree);
}

/// **A full map rejects the next tree, and a settled one makes room again.** With
/// one live aggregation allowed, a second tree is rejected as overloaded while the
/// first waits; once the first is approved, a third aggregates and settles.
///
/// The third tree is the control: it shows the rejection came from the count and
/// not from the tree, and that settling frees the slot.
#[tokio::test]
async fn a_tree_past_the_live_count_is_rejected_until_one_settles() {
    let (handle, mut p1) = start(limits(1, usize::MAX, 10)).await;
    let (a, b, c) = (tree(&[view(1)]), tree(&[view(2)]), tree(&[view(3)]));
    submit(&handle, bytes(&a)).await;
    submit(&handle, bytes(&b)).await;
    let v = next_verdict(&mut p1).await;
    assert_eq!((v.root_hash, v.approve), (b.root_hash, false), "{v:?}");
    let reason = v.reason.unwrap();
    assert_eq!(reason.code, ReasonCode::MediatorOverloaded);
    assert!(!reason.detail.contains("alice"), "{reason}");

    approve(&handle, &a).await;
    let v = next_verdict(&mut p1).await;
    assert_eq!((v.root_hash, v.approve), (a.root_hash, true), "{v:?}");

    submit(&handle, bytes(&c)).await;
    approve(&handle, &c).await;
    let v = next_verdict(&mut p1).await;
    assert_eq!((v.root_hash, v.approve), (c.root_hash, true), "{v:?}");
}

/// **A full mediator still ignores a replay of a live root.** The live check runs
/// before the room check, so a sender replaying a live transaction's tree while the
/// map is full cannot settle it negatively for everyone. The first verdict is the
/// approve the response draws.
#[tokio::test]
async fn a_live_root_replayed_while_full_is_not_rejected() {
    let (handle, mut p1) = start(limits(1, usize::MAX, 10)).await;
    let a = tree(&[view(1)]);
    submit(&handle, bytes(&a)).await;
    submit(&handle, bytes(&a)).await;
    approve(&handle, &a).await;
    let v = next_verdict(&mut p1).await;
    assert_eq!((v.root_hash, v.approve), (a.root_hash, true), "{v:?}");
}

/// **The byte limit is inclusive: a tree that brings the sum exactly to it fits.**
/// The limit is set to the first tree's own size, so the first aggregates, and the
/// second, of the same shape, would pass it and is rejected. Approving the first
/// shows it was live and not rejected in silence, and a third tree of the same size
/// aggregating after it shows a settled aggregation gives its bytes back.
#[tokio::test]
async fn a_tree_past_the_live_bytes_is_rejected_until_one_settles() {
    let (a, b, c) = (tree(&[view(1)]), tree(&[view(2)]), tree(&[view(3)]));
    assert_eq!(bytes(&a).len(), bytes(&c).len(), "the control needs two trees of one size");
    let (handle, mut p1) = start(limits(10, bytes(&a).len(), 10)).await;
    submit(&handle, bytes(&a)).await;
    submit(&handle, bytes(&b)).await;
    let v = next_verdict(&mut p1).await;
    assert_eq!((v.root_hash, v.approve), (b.root_hash, false), "{v:?}");
    assert_eq!(v.reason.unwrap().code, ReasonCode::MediatorOverloaded);

    approve(&handle, &a).await;
    let v = next_verdict(&mut p1).await;
    assert_eq!((v.root_hash, v.approve), (a.root_hash, true), "{v:?}");

    submit(&handle, bytes(&c)).await;
    approve(&handle, &c).await;
    let v = next_verdict(&mut p1).await;
    assert_eq!((v.root_hash, v.approve), (c.root_hash, true), "{v:?}");
}

/// The other side of the same boundary: one byte under a tree's size refuses it,
/// with nothing live at all.
#[tokio::test]
async fn a_tree_larger_than_the_whole_byte_limit_is_rejected() {
    let a = tree(&[view(1)]);
    let (handle, mut p1) = start(limits(10, bytes(&a).len() - 1, 10)).await;
    submit(&handle, bytes(&a)).await;
    let v = next_verdict(&mut p1).await;
    assert_eq!((v.root_hash, v.approve), (a.root_hash, false), "{v:?}");
    assert_eq!(v.reason.unwrap().code, ReasonCode::MediatorOverloaded);
}

/// **A malformed tree is malformed whether or not the mediator is full.** The
/// shape checks run before the room check, so a client reads why its tree failed
/// rather than a load that has nothing to do with it.
#[tokio::test]
async fn a_full_mediator_still_reports_a_malformed_tree_as_malformed() {
    let (handle, mut p1) = start(limits(1, usize::MAX, 10)).await;
    let a = tree(&[view(1)]);
    let mut bad = tree(&[view(2)]);
    bad.views[0].threshold += 1;
    submit(&handle, bytes(&a)).await;
    submit(&handle, bytes(&bad)).await;
    let v = next_verdict(&mut p1).await;
    assert_eq!(v.root_hash, bad.root_hash);
    assert_eq!(v.reason.unwrap().code, ReasonCode::MalformedTree);
}

/// No honest transaction is refused by the default view limit: every view is rooted
/// at an action, and a guest transaction records at most `MAX_NODES` of them.
#[test]
fn the_default_view_limit_admits_every_transaction_a_guest_can_build() {
    assert!(MediatorLimits::default().max_tree_views
        >= altcanton_execution::limits::MAX_NODES as usize);
}
