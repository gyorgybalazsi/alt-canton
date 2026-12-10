//! Piece 5-2's two checks in the mediator (K10) and its signature on what it
//! sends (K11): a tree's request signature before its shape, every response's
//! signature before its entries, and the topology key on every verdict and
//! settlement notice.

use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::{fm, ContractId, DomainId, NonEmpty, PartyId, Seed, Topology};
use altcanton_proto::confirmation::{decode_settlement_notice_bytes, decode_verdict_bytes,
    encode_informee_tree_bytes};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::mediator::{self, Aggregator, ConfirmationResponse, Ignored, ViewResponse};
use altcanton_sync::SequencerHandle;
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::signature::{notice_hash, sign_response, verdict_hash, verify};
use altcanton_validation::testing::{keyed, member_key, signed_response, signed_tree, topology_key};
use altcanton_validation::topology::SigningKey;
use altcanton_validation::view::{CoreAction, CoreExercise, CoreKind, Informee, Role, View};
use std::time::Duration;
use tokio::sync::mpsc;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn dom() -> DomainId { DomainId::default_domain() }

/// A tree alice confirms. `seed` gives each its own root, because the mediator
/// draws one verdict per root (issue #84).
fn tree_of(seed: u8) -> InformeeTree {
    let view = View {
        core: vec![CoreAction { node_seed: Seed([seed; 32]), parent: None,
            kind: CoreKind::Exercise(CoreExercise { target: ContractId("t".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false, interface: None }) }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![],
    };
    informee_tree(&[view], &[p("alice")], LT)
}

fn tree() -> InformeeTree { tree_of(1) }

fn topo() -> Topology { keyed(Topology::from_pairs([(p("alice"), "p1".to_string())])) }

fn answer(t: &InformeeTree) -> ConfirmationResponse {
    ConfirmationResponse { sender: "p1".into(), root_hash: t.root_hash, signature: altcanton_model::Signature::unsigned(),
        views: vec![ViewResponse { view_hash: t.views[0].view_hash, parties: vec![p("alice")],
            approve: true, reason: None }] }
}

fn agg(t: &InformeeTree, topo: &Topology, seq: u64) -> Aggregator {
    Aggregator::start("mediator", &dom(), t, topo, seq, 0, 5, 0, 500)
}

/// Section 10: a response signed by another member's key counts for nothing,
/// and the transaction ends at its deadline.
#[test]
fn a_response_signed_by_another_members_key_is_ignored_and_the_request_times_out() {
    let t = tree();
    let mut a = agg(&t, &topo(), 10);
    let mut r = answer(&t);
    sign_response(&member_key("p2"), &dom(), &mut r);
    assert_eq!(a.on_response(&r, &topo()), vec![Ignored::BadSignature { sender: "p1".into() }]);
    assert!(a.verdict().is_none(), "the forged approve counted");
    a.on_record_time(5_001);
    assert_eq!(a.verdict().unwrap().reason.as_ref().unwrap().code, ReasonCode::Timeout);
}

/// The domain is signed, so p1's own response made for another domain fails here.
#[test]
fn a_response_signed_for_another_domain_is_ignored() {
    let t = tree();
    let mut a = agg(&t, &topo(), 10);
    let r = signed_response(answer(&t), &DomainId::new("domain-b").unwrap());
    assert_eq!(a.on_response(&r, &topo()), vec![Ignored::BadSignature { sender: "p1".into() }]);
    // The control: the same answer signed for this domain settles it.
    a.on_response(&signed_response(answer(&t), &dom()), &topo());
    assert!(a.verdict().unwrap().approve);
}

/// Section 7: a response is judged at the request's sequence, so a member that
/// rotates its key mid-request still answers under the key it held then, and
/// its new key does not count for that request.
#[test]
fn a_rotation_mid_request_leaves_the_old_key_counting() {
    let old = SigningKey::from_bytes(&[3; 32]);
    let new = SigningKey::from_bytes(&[4; 32]);
    let member = |serial, key: &SigningKey| TopologyTransaction { op: Op::Replace, serial,
        mapping: Mapping::Member { id: "p1".into(), key: Some(altcanton_validation::signature::public_key(key)) } };
    // Alice on p1 from genesis, and p1 keyed at 0.
    let mut topo = Topology::from_pairs([(p("alice"), "p1".to_string())]);
    topo.fold(0, member(2, &old)).unwrap();
    // The request is ordered at 10 and the rotation at 10 too, so the rotation
    // takes effect from 11.
    topo.fold(10, member(3, &new)).unwrap();
    let t = tree();

    let mut under_new = answer(&t);
    sign_response(&new, &dom(), &mut under_new);
    let mut a = agg(&t, &topo, 10);
    assert_eq!(a.on_response(&under_new, &topo), vec![Ignored::BadSignature { sender: "p1".into() }]);

    let mut under_old = answer(&t);
    sign_response(&old, &dom(), &mut under_old);
    assert!(a.on_response(&under_old, &topo).is_empty());
    assert!(a.verdict().unwrap().approve, "the old key's answer counted");
}

fn config() -> MediatorConfig {
    MediatorConfig { mediator: "mediator".into(), parties: topo().into(), confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000, topology_key: None, domain: dom(), signers: topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default() }
}

async fn next_from_mediator(rx: &mut mpsc::Receiver<SequencedMessage>) -> SequencedMessage {
    let read = async {
        while let Some(msg) = rx.recv().await {
            if msg.sender == "mediator" { return msg; }
        }
        panic!("the sequencer closed");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("a mediator order within 5s")
}

async fn start() -> (SequencerHandle, mpsc::Receiver<SequencedMessage>) {
    let handle = SequencerHandle::spawn(1024);
    let p1 = handle.subscribe("p1".into()).await;
    let cfg = config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));
    (handle, p1)
}

async fn send_tree(handle: &SequencerHandle, t: &InformeeTree) {
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()], encode_informee_tree_bytes(t))])
        .await.unwrap();
}

/// K10: the request signature runs before the shape checks. A malformed tree
/// under another member's key is rejected for its signature, not its shape, and
/// the same for one p1 signed for another domain. The detail names no party.
#[tokio::test]
async fn a_tree_whose_signature_fails_is_rejected_before_its_shape_is_read() {
    let (handle, mut p1) = start().await;
    let malformed = |seed| { let mut t = tree_of(seed); t.views[0].threshold += 1; t };
    for t in [signed_tree(malformed(1), "p2", &dom()),
              signed_tree(tree_of(2), "p1", &DomainId::new("domain-b").unwrap())] {
        send_tree(&handle, &t).await;
        let msg = next_from_mediator(&mut p1).await;
        let v = msg.envelopes.iter().find_map(|e| decode_verdict_bytes(&e.payload).ok()).unwrap();
        let reason = v.reason.unwrap();
        assert_eq!(reason.code, ReasonCode::SubmitterAuthentication, "{reason}");
        assert!(!reason.detail.contains("alice"), "{reason}");
    }
    // The control: p1's own signature reaches the shape check.
    send_tree(&handle, &signed_tree(malformed(3), "p1", &dom())).await;
    let msg = next_from_mediator(&mut p1).await;
    let v = msg.envelopes.iter().find_map(|e| decode_verdict_bytes(&e.payload).ok()).unwrap();
    assert_eq!(v.reason.unwrap().code, ReasonCode::MalformedTree);
}

/// K11: every verdict and every settlement notice the mediator sends verifies
/// against the domain's topology key, a broadcast reject and an addressed
/// approve alike.
#[tokio::test]
async fn every_verdict_and_notice_is_signed_by_the_topology_key() {
    let (handle, mut p1) = start().await;
    let key = altcanton_validation::signature::public_key(&topology_key());
    // A broadcast reject, from the shape check.
    let mut malformed = tree_of(2);
    malformed.views[0].threshold += 1;
    send_tree(&handle, &signed_tree(malformed, "p1", &dom())).await;
    let msg = next_from_mediator(&mut p1).await;
    let v = msg.envelopes.iter().find_map(|e| decode_verdict_bytes(&e.payload).ok()).unwrap();
    assert!(verify(&key, &verdict_hash(&dom(), &v), &v.signature));

    // An addressed approve and its notice.
    let t = tree();
    send_tree(&handle, &signed_tree(t.clone(), "p1", &dom())).await;
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        altcanton_proto::confirmation::encode_confirmation_response_bytes(
            &signed_response(answer(&t), &dom())))]).await.unwrap();
    let msg = next_from_mediator(&mut p1).await;
    let v = msg.envelopes.iter().find_map(|e| decode_verdict_bytes(&e.payload).ok()).unwrap();
    assert!(v.approve);
    assert!(verify(&key, &verdict_hash(&dom(), &v), &v.signature));
    let n = msg.envelopes.iter().find_map(|e| decode_settlement_notice_bytes(&e.payload).ok()).unwrap();
    assert!(verify(&key, &notice_hash(&dom(), &n), &n.signature));
    // Another domain's hash does not verify, so the signature binds this one.
    assert!(!verify(&key, &verdict_hash(&DomainId::new("domain-b").unwrap(), &v), &v.signature));
}

/// #306 A4a: the mediator signs each verdict and notice with the topology key in force at
/// its request's sequence. The rotation is folded at 0, so it takes effect from 1: the first
/// tree, ordered at 0, is settled under the genesis key, and a tree ordered after it under
/// the new key, whatever key the domain holds by the time the verdict goes out.
#[tokio::test]
async fn a_verdict_is_signed_by_the_topology_key_in_force_at_its_request() {
    let next = member_key("topology-2");
    let mut topology = topo();
    topology.fold(0, TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::DomainKey { key: altcanton_validation::signature::public_key(&next) } }).unwrap();
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let cfg = MediatorConfig { parties: topology.into(),
        signers: altcanton_sync::TopologySigners::new(topology_key(), [next.clone()]), ..config() };
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));
    let genesis = altcanton_validation::signature::public_key(&topology_key());
    let rotated = altcanton_validation::signature::public_key(&next);

    let malformed = |seed| { let mut t = tree_of(seed); t.views[0].threshold += 1; t };
    send_tree(&handle, &signed_tree(malformed(2), "p1", &dom())).await;
    let msg = next_from_mediator(&mut p1).await;
    let v = msg.envelopes.iter().find_map(|e| decode_verdict_bytes(&e.payload).ok()).unwrap();
    assert!(verify(&genesis, &verdict_hash(&dom(), &v), &v.signature), "a request at 0 is the genesis key's");
    assert!(!verify(&rotated, &verdict_hash(&dom(), &v), &v.signature));

    // A rejected tree and an approved one, both ordered after the rotation took effect.
    send_tree(&handle, &signed_tree(malformed(3), "p1", &dom())).await;
    let msg = next_from_mediator(&mut p1).await;
    let v = msg.envelopes.iter().find_map(|e| decode_verdict_bytes(&e.payload).ok()).unwrap();
    assert!(verify(&rotated, &verdict_hash(&dom(), &v), &v.signature));
    let t = tree();
    send_tree(&handle, &signed_tree(t.clone(), "p1", &dom())).await;
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        altcanton_proto::confirmation::encode_confirmation_response_bytes(
            &signed_response(answer(&t), &dom())))]).await.unwrap();
    let msg = next_from_mediator(&mut p1).await;
    let v = msg.envelopes.iter().find_map(|e| decode_verdict_bytes(&e.payload).ok()).unwrap();
    assert!(v.approve);
    assert!(verify(&rotated, &verdict_hash(&dom(), &v), &v.signature));
    assert!(!verify(&genesis, &verdict_hash(&dom(), &v), &v.signature));
    let n = msg.envelopes.iter().find_map(|e| decode_settlement_notice_bytes(&e.payload).ok()).unwrap();
    assert!(verify(&rotated, &notice_hash(&dom(), &n), &n.signature));
}

/// A4a, the aggregation path: a tree ordered at 0, before the rotation takes effect at 1,
/// is answered at 1 and settled after it, and its approve and notice are still the genesis
/// key's, because the mediator signs at the request's sequence, not the verdict's.
#[tokio::test]
async fn an_aggregation_that_spans_a_rotation_is_settled_under_the_old_key() {
    let next = member_key("topology-2");
    let mut topology = topo();
    topology.fold(0, TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::DomainKey { key: altcanton_validation::signature::public_key(&next) } }).unwrap();
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let cfg = MediatorConfig { parties: topology.into(),
        signers: altcanton_sync::TopologySigners::new(topology_key(), [next.clone()]), ..config() };
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));
    let genesis = altcanton_validation::signature::public_key(&topology_key());

    let t = tree();
    send_tree(&handle, &signed_tree(t.clone(), "p1", &dom())).await;
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        altcanton_proto::confirmation::encode_confirmation_response_bytes(
            &signed_response(answer(&t), &dom())))]).await.unwrap();
    let msg = next_from_mediator(&mut p1).await;
    assert!(msg.sequence >= 1, "the verdict is ordered after the rotation took effect");
    let v = msg.envelopes.iter().find_map(|e| decode_verdict_bytes(&e.payload).ok()).unwrap();
    assert!(v.approve);
    assert!(verify(&genesis, &verdict_hash(&dom(), &v), &v.signature), "the request at 0 is the genesis key's");
    let n = msg.envelopes.iter().find_map(|e| decode_settlement_notice_bytes(&e.payload).ok()).unwrap();
    assert!(verify(&genesis, &notice_hash(&dom(), &n), &n.signature));
}

/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;
