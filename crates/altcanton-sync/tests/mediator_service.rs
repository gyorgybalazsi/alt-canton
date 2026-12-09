//! §10's mediator as a running service. Every other mediator test drives the
//! `Aggregator` by hand; these drive the loop, so a tree and a response arrive
//! through the sequencer and the verdict comes back out over it.

use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_proto::confirmation::{decode_settlement_notice_bytes, decode_verdict_bytes};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::mediator::{self, ConfirmationResponse, Verdict, ViewResponse};
use altcanton_sync::SequencerHandle;
use altcanton_model::DomainId;
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::testing::{keyed, signed_response, signed_tree, topology_key};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee, Role,
    Subview, View};
use std::time::Duration;
use tokio::sync::mpsc;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }
fn dom() -> DomainId { DomainId::default_domain() }

/// Piece 5-2: every tree here is p1's, signed with p1's member key, because the
/// mediator verifies a tree's signature before anything else. A tree another
/// sender submits fails that check, which is what every such test wants.
fn encode_informee_tree_bytes(t: &InformeeTree) -> Vec<u8> {
    altcanton_proto::confirmation::encode_informee_tree_bytes(&signed_tree(t.clone(), "p1", &dom()))
}

/// Piece 5-2: every response here is signed by its own sender's member key.
fn encode_confirmation_response_bytes(r: &ConfirmationResponse) -> Vec<u8> {
    altcanton_proto::confirmation::encode_confirmation_response_bytes(&signed_response(r.clone(), &dom()))
}

/// One root view alice confirms, and nothing below it. The loop is what this
/// file tests, so the tree is the smallest shape `check_tree` accepts —
/// `mediator_tree.rs` and `mediator_aggregation.rs` already carry the two-view
/// shapes the checks and the aggregation need.
fn one_party_view() -> View {
    View {
        core: vec![CoreAction {
            node_seed: seed(1),
            parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("t".into()), choice: "Do".into(),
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

/// alice on p1, so p1 is the one participant that may answer for her.
fn test_config() -> MediatorConfig {
    MediatorConfig {
        mediator: "mediator".to_string(),
        parties: keyed(Topology::from_pairs([(p("alice"), "p1".to_string())])).into(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: None,
        domain: dom(),
        signers: topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    }
}

/// The next verdict this subscriber sees. It consumes from `rx`, so a second
/// call reads the one after, which is what lets a test count verdicts. No helper
/// like this exists: every other mediator test reads `Aggregator::verdict()`
/// directly, and none of them puts a message on the wire.
///
/// **The timeout is not decoration.** A loop that stops answering must fail this
/// test rather than stall the whole suite behind a `recv` that never returns.
async fn read_verdict(rx: &mut mpsc::Receiver<SequencedMessage>) -> Verdict {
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

#[tokio::test]
async fn an_informee_tree_reaching_the_mediator_produces_a_verdict() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    // Subscribe, then spawn. `run.rs:27` says why: delivery is live-only, so a
    // tree submitted before the mediator is on the list is a tree it never sees.
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();

    let response = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "p1".into(),
        root_hash: tree.root_hash,
        views: vec![ViewResponse {
            view_hash: tree.views[0].view_hash,
            parties: vec![p("alice")],
            approve: true,
            reason: None,
        }],
    };
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_confirmation_response_bytes(&response))]).await.unwrap();

    let verdict = read_verdict(&mut alice).await;
    assert!(verdict.approve, "{verdict:?}");
    assert_eq!(verdict.root_hash, tree.root_hash);
    // The counted list is what §11's audit reads, so an approve carrying none
    // would settle the right way for no recorded reason.
    assert_eq!(verdict.counted.len(), 1);
    assert_eq!(verdict.counted[0].party, p("alice"));
}

#[tokio::test]
async fn a_malformed_tree_is_rejected_without_waiting_for_a_response() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let mut tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    // §6.6 folds the threshold into the informee hash, so raising it leaves the
    // view's declared hash disagreeing with its own fields: check 1, before the
    // answerability check the same edit would otherwise reach.
    tree.views[0].threshold += 1;
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();

    // No response is ever sent. The verdict below is the whole point: a
    // malformed tree costs no participant any interpretation work.
    let verdict = read_verdict(&mut alice).await;
    assert!(!verdict.approve, "{verdict:?}");
    assert_eq!(verdict.reason.as_ref().unwrap().code, ReasonCode::MalformedTree);
    assert_eq!(verdict.root_hash, tree.root_hash);
}

/// **A malformed tree may not settle a root already aggregating.** The live
/// check runs before `check_tree`, so the second submit below is dropped with a
/// warning rather than broadcast as a reject.
///
/// Without the ordering, any sender ends a live transaction negatively for
/// everyone: a tree naming the live root with an empty view list fails
/// `check_tree`'s first guard, and the mediator broadcasts `approve = false` for
/// a transaction still waiting on its own confirmations.
///
/// The control is the response and the approve verdict at the end. They say the
/// aggregation survived the attempt, which a test that only checked the first
/// verdict's code could not distinguish from a mediator that ignored both trees.
#[tokio::test]
async fn a_malformed_tree_naming_a_live_root_does_not_settle_it() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();

    // mallory's tree, naming alice's root. `check_tree` rejects an empty view
    // list, so this is the cheapest shape that reaches the reject arm.
    let mut forged = informee_tree(&[one_party_view()], &[p("alice")], LT);
    forged.views.clear();
    forged.root_view_hashes.clear();
    forged.root_hash = tree.root_hash;
    handle.submit("mallory".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&forged))]).await.unwrap();

    let response = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "p1".into(),
        root_hash: tree.root_hash,
        views: vec![ViewResponse {
            view_hash: tree.views[0].view_hash,
            parties: vec![p("alice")],
            approve: true,
            reason: None,
        }],
    };
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_confirmation_response_bytes(&response))]).await.unwrap();

    let verdict = read_verdict(&mut alice).await;
    assert!(verdict.approve, "the forged tree settled a live root: {verdict:?}");
    assert_eq!(verdict.root_hash, tree.root_hash);
}

/// **A malformed tree that arrives first settles the root, and a valid tree after
/// it draws the same verdict again** (issue #84). The forged tree is the one
/// `a_malformed_tree_naming_a_live_root_does_not_settle_it` sends, here arriving
/// before alice's instead of after.
///
/// **The response is what makes this a test.** Without the settled check alice's
/// tree aggregates, the response settles it, and the second verdict approves. The
/// last read says no third verdict follows, so the reject is the root's only
/// outcome.
#[tokio::test]
async fn a_valid_tree_after_a_malformed_one_for_its_root_draws_the_same_verdict() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    let mut forged = informee_tree(&[one_party_view()], &[p("alice")], LT);
    forged.views.clear();
    forged.root_view_hashes.clear();
    forged.root_hash = tree.root_hash;
    // From p1, because piece 5-2 checks a tree's signature before its shape, and
    // a sender that is no member never reaches the shape check this test is about.
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&forged))]).await.unwrap();
    let first = read_verdict(&mut alice).await;
    assert!(!first.approve, "{first:?}");
    assert_eq!(first.reason.as_ref().unwrap().code, ReasonCode::MalformedTree);

    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    let response = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "p1".into(),
        root_hash: tree.root_hash,
        views: vec![ViewResponse {
            view_hash: tree.views[0].view_hash,
            parties: vec![p("alice")],
            approve: true,
            reason: None,
        }],
    };
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_confirmation_response_bytes(&response))]).await.unwrap();

    let second = read_verdict(&mut alice).await;
    assert_eq!(second, first, "the root drew a second, different verdict");
    let third = tokio::time::timeout(Duration::from_millis(300), read_verdict(&mut alice)).await;
    assert!(third.is_err(), "the root drew a third verdict: {third:?}");
}

/// The next batch the mediator sends, whole, as this subscriber receives it.
async fn next_from_mediator(rx: &mut mpsc::Receiver<SequencedMessage>) -> SequencedMessage {
    let read = async {
        while let Some(msg) = rx.recv().await {
            if msg.sender == "mediator" { return msg; }
        }
        panic!("the sequencer closed before the mediator sent anything");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("a batch within 5s")
}

/// One response for `tree`'s single view, from p1 answering for alice. `reject`
/// makes it a rejection under `Conflict`, a code only a participant sends.
fn answer(tree: &altcanton_validation::informee::InformeeTree, reject: bool) -> Vec<Envelope> {
    let response = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "p1".into(),
        root_hash: tree.root_hash,
        views: vec![ViewResponse {
            view_hash: tree.views[0].view_hash,
            parties: vec![p("alice")],
            approve: !reject,
            reason: reject.then(|| ViewRejection::new(ReasonCode::Conflict, "an input is locked")),
        }],
    };
    vec![Envelope::to(vec!["mediator".into()], encode_confirmation_response_bytes(&response))]
}

/// **A tree replayed after an aggregation rejected its root orders the same batch
/// again** (issue #84). Its view envelopes reach their recipients again, and each
/// one records a request and locks its inputs until a verdict arrives. The first
/// batch, ordered again, settles them with the root's one outcome.
///
/// **The whole batch is compared, not the verdict alone.** A settled root's batch
/// carries the addressed verdict and the settlement notice, so a mediator that
/// re-sent a verdict it rebuilt, or dropped the notice, fails here. The sequences
/// differ, which says the second batch was ordered again rather than read twice.
/// This reject leaves through `submit_addressed_verdict`, which
/// `a_valid_tree_after_a_malformed_one_for_its_root_draws_the_same_verdict` never
/// reaches.
#[tokio::test]
async fn a_tree_replayed_after_its_root_was_rejected_orders_the_same_batch_again() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    let tree_batch = vec![Envelope::to(vec!["mediator".into()], encode_informee_tree_bytes(&tree))];
    handle.submit("p1".into(), tree_batch.clone()).await.unwrap();
    handle.submit("p1".into(), answer(&tree, true)).await.unwrap();
    let first = next_from_mediator(&mut alice).await;
    assert_eq!(first.envelopes.len(), 2, "an addressed verdict and its notice: {first:?}");
    let verdict = decode_verdict_bytes(&first.envelopes[0].payload).unwrap();
    assert_eq!(verdict.reason.as_ref().map(|r| r.code), Some(ReasonCode::Conflict), "{verdict:?}");

    handle.submit("p1".into(), tree_batch).await.unwrap();
    let again = next_from_mediator(&mut alice).await;
    assert_eq!(again.envelopes, first.envelopes);
    assert!(again.sequence > first.sequence, "{} after {}", again.sequence, first.sequence);
}

/// #306 A4a: a replay is a new request at a new sequence, so after a rotation its remembered
/// batch goes out signed by the new topology key. The rotation is folded at 2, after the
/// first tree (0), its answer (1) and its verdict (2), so the replay at 3 is the new key's.
/// The bodies and recipients are the first batch's; only the signatures move.
#[tokio::test]
async fn a_tree_replayed_after_a_rotation_is_answered_under_the_new_key() {
    use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
    use altcanton_validation::signature::{notice_hash, verdict_hash, verify};
    let next = altcanton_validation::testing::member_key("topology-2");
    let rotated = altcanton_validation::signature::public_key(&next);
    let mut topology = keyed(Topology::from_pairs([(p("alice"), "p1".to_string())]));
    topology.fold(2, TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::DomainKey { key: rotated.clone() } }).unwrap();
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = MediatorConfig { parties: topology.into(),
        signers: altcanton_sync::TopologySigners::new(topology_key(), [next]), ..test_config() };
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    let tree_batch = vec![Envelope::to(vec!["mediator".into()], encode_informee_tree_bytes(&tree))];
    handle.submit("p1".into(), tree_batch.clone()).await.unwrap();
    handle.submit("p1".into(), answer(&tree, true)).await.unwrap();
    let first = next_from_mediator(&mut alice).await;
    assert_eq!(first.sequence, 2, "the rotation takes effect right after the first verdict");
    let genesis = altcanton_validation::signature::public_key(&topology_key());
    let v = decode_verdict_bytes(&first.envelopes[0].payload).unwrap();
    assert!(verify(&genesis, &verdict_hash(&dom(), &v), &v.signature));

    handle.submit("p1".into(), tree_batch).await.unwrap();
    let again = next_from_mediator(&mut alice).await;
    assert_eq!(again.envelopes.len(), first.envelopes.len());
    let w = decode_verdict_bytes(&again.envelopes[0].payload).unwrap();
    assert!(verify(&rotated, &verdict_hash(&dom(), &w), &w.signature), "the replay is the new key's");
    assert_eq!(Verdict { signature: v.signature.clone(), ..w }, v, "the same verdict, signed again");
    assert_eq!(again.envelopes[0].recipients, first.envelopes[0].recipients);
    let n = decode_settlement_notice_bytes(&again.envelopes[1].payload).unwrap();
    assert!(verify(&rotated, &notice_hash(&dom(), &n), &n.signature));
}

/// **A tree replayed after its root was approved draws that root's settlement
/// notice, and no verdict** (issue #84). A replayed request re-validates against a
/// store that already holds its effects, so a recipient answers reject. §11's check
/// 3 would then read a re-sent approve as a verdict without that answer. The notice
/// carries no answer to audit, and it is what releases the replay's pending request
/// and its locks.
///
/// **The batch is checked field by field.** One broadcast envelope, which decodes
/// as a notice of an approved root. A mediator that re-sent the whole batch would
/// carry the addressed verdict too, and one that dropped the tree would send
/// nothing.
#[tokio::test]
async fn a_tree_replayed_after_its_root_was_approved_orders_its_notice_again() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    let tree_batch = vec![Envelope::to(vec!["mediator".into()], encode_informee_tree_bytes(&tree))];
    handle.submit("p1".into(), tree_batch.clone()).await.unwrap();
    handle.submit("p1".into(), answer(&tree, false)).await.unwrap();
    let first = next_from_mediator(&mut alice).await;
    assert!(decode_verdict_bytes(&first.envelopes[0].payload).unwrap().approve, "{first:?}");

    handle.submit("p1".into(), tree_batch).await.unwrap();
    let again = next_from_mediator(&mut alice).await;
    assert_eq!(again.envelopes.len(), 1, "the notice alone: {again:?}");
    assert!(again.envelopes[0].recipients.is_empty(), "a notice broadcasts: {again:?}");
    let notice = decode_settlement_notice_bytes(&again.envelopes[0].payload).unwrap();
    assert_eq!(notice.root_hash, tree.root_hash);
    assert_eq!(notice.rejected, None, "the root was approved");
}

/// **The mediator acts on an envelope addressed to it, and ignores a
/// broadcast.** §7.1 delivers an empty recipient list to every subscriber, and
/// B1's submission path broadcasts every transaction, so a mediator reading
/// broadcasts reads a whole transaction per submission and warns about each.
///
/// **The count is the assertion, not a silence.** The same malformed tree goes
/// out twice, broadcast first and addressed second, and each one the mediator
/// reads produces its own reject verdict. So a mediator that filters answers
/// once and one that does not answers twice. Counting beats waiting: the second
/// window opens only after the first verdict has already arrived, which is what
/// says the loop is alive rather than merely slow.
#[tokio::test]
async fn a_broadcast_envelope_is_ignored_and_an_addressed_one_is_not() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let mut tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    tree.views[0].threshold += 1;
    let payload = encode_informee_tree_bytes(&tree);

    handle.submit("p1".into(), vec![Envelope::broadcast(payload.clone())]).await.unwrap();
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()], payload)]).await.unwrap();

    let verdict = read_verdict(&mut alice).await;
    assert!(!verdict.approve, "{verdict:?}");
    assert_eq!(verdict.reason.as_ref().unwrap().code, ReasonCode::MalformedTree);

    let second = tokio::time::timeout(Duration::from_millis(300), read_verdict(&mut alice)).await;
    assert!(second.is_err(), "the broadcast produced a verdict of its own: {second:?}");
}

/// **`handle_payload`'s two warn-only arms, and that neither wedges the loop.**
/// A response naming no live aggregation and a payload that decodes as neither a
/// tree nor a response both end in a warning and nothing else. The risk is not
/// the warning: it is that either arm leaves the loop unable to serve the next
/// real tree.
///
/// So the assertion is the verdict at the end. Both junk messages go first, a
/// real tree and its response follow, and the approve verdict says the loop
/// survived both. A test that only checked "no verdict yet" would pass for a
/// mediator that had stopped reading its inbox altogether.
#[tokio::test]
async fn junk_addressed_to_the_mediator_does_not_stop_it_serving_the_next_tree() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    // A response for a root no aggregation knows. `informee_tree` over a
    // different view gives a root hash this mediator has never seen.
    let mut other = one_party_view();
    other.threshold = 1;
    other.informees = vec![Informee { party: p("bob"), role: Role::Confirming }];
    let unknown = informee_tree(&[other], &[p("bob")], LT);
    let orphan = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "p1".into(),
        root_hash: unknown.root_hash,
        views: vec![ViewResponse {
            view_hash: unknown.views[0].view_hash,
            parties: vec![p("alice")],
            approve: true,
            reason: None,
        }],
    };
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_confirmation_response_bytes(&orphan))]).await.unwrap();

    // Bytes that decode as neither. One byte is enough: a tree needs a 32-byte
    // root hash and a response needs one too.
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()], vec![0xff])]).await.unwrap();

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    let response = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "p1".into(),
        root_hash: tree.root_hash,
        views: vec![ViewResponse {
            view_hash: tree.views[0].view_hash,
            parties: vec![p("alice")],
            approve: true,
            reason: None,
        }],
    };
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_confirmation_response_bytes(&response))]).await.unwrap();

    let verdict = read_verdict(&mut alice).await;
    assert!(verdict.approve, "{verdict:?}");
    assert_eq!(verdict.root_hash, tree.root_hash);
    // The orphan response named a different root, so it must not have counted.
    assert_eq!(verdict.counted.len(), 1);
}

/// §13's wall-clock backstop, which is the only deadline that can fire on a
/// network with no further traffic. A test that advanced the record time instead
/// would prove `on_record_time`, which
/// `a_moving_network_times_out_on_record_time` exercises, and would leave
/// `deadline_backstop_ms` a setting nothing reads.
#[tokio::test]
async fn a_silent_network_times_out_on_the_wall_clock() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let mut cfg = test_config();
    // Low enough that the test does not wait out the 30s default, and the
    // record-time deadline is put beyond reach so only the clock can settle this.
    cfg.deadline_backstop_ms = 50;
    cfg.confirmation_timeout_ms = u64::MAX;
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();

    // No response and no further traffic from here on.
    let verdict = read_verdict(&mut alice).await;
    assert!(!verdict.approve, "{verdict:?}");
    assert_eq!(verdict.reason.as_ref().unwrap().code, ReasonCode::Timeout);
    assert_eq!(verdict.root_hash, tree.root_hash);
    // `on_clock` is the third path into `settle`, and it names no view: a
    // deadline is the mediator's own rejection, not a participant's.
    assert_eq!(verdict.reject_view_hash, None);
    // `narrow`'s third arm. A mediator-authored rejection names no view, so its
    // detail travels to every recipient whole. §10 is what makes that safe.
    assert!(!verdict.reason.as_ref().unwrap().detail.is_empty(),
        "a mediator-authored detail reaches every recipient");
}

/// §13's deadline in record time (issue #86), on a network that is still moving.
/// The backstop is out of reach, so only a later message's record time can settle
/// this: the tree's timeout is 1 ms, and one message stamped after it times the
/// request out.
#[tokio::test]
async fn a_moving_network_times_out_on_record_time() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let mut cfg = test_config();
    cfg.confirmation_timeout_ms = 1;
    cfg.deadline_backstop_ms = u64::MAX;
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    // Any message carries the record time, whatever it says and whoever it names.
    handle.submit("p1".into(), vec![Envelope::broadcast(vec![9u8])]).await.unwrap();

    let verdict = read_verdict(&mut alice).await;
    assert!(!verdict.approve, "{verdict:?}");
    assert_eq!(verdict.root_hash, tree.root_hash);
    let reason = verdict.reason.as_ref().unwrap();
    assert_eq!(reason.code, ReasonCode::Timeout);
    assert!(reason.detail.contains("record time"), "{}", reason.detail);
}

/// **Junk traffic does not burn the deadline** (issue #86). Under the old
/// sequence-count deadline of 20, the 50 one-byte messages below, every one
/// addressed to the mediator, timed out every live aggregation. Record time
/// advances only at the ordering authority's clock, so the request is still live
/// when its response arrives, and it is approved.
#[tokio::test]
async fn junk_traffic_does_not_time_out_a_live_request() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    for _ in 0..50 {
        handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()], vec![9u8])])
            .await.unwrap();
    }
    handle.submit("p1".into(), answer(&tree, false)).await.unwrap();

    let verdict = read_verdict(&mut alice).await;
    assert!(verdict.approve, "{verdict:?}");
    assert_eq!(verdict.root_hash, tree.root_hash);
}

/// §16, and the gap §20 carries. A tree addressed to a name the mediator does
/// not subscribe under **stalls**. It does not draw a timeout reject: no
/// aggregation starts, so neither §13's record-time deadline nor its wall-clock
/// backstop exists to fire, and nobody times out the mediator.
///
/// **The order is what makes the absence a proof rather than a wait.** A verdict
/// for this root could only be sequenced after the tree, so the marker below is a
/// sequence every verdict that was ever going to exist precedes. Reading up to
/// the marker and finding no verdict is a proof. The one sleep below only carries
/// the record time past the 1 ms timeout.
#[tokio::test]
async fn a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting() {
    let handle = SequencerHandle::spawn(1024);
    let mut cfg = test_config();
    // Low, so the record times below carry the request past its deadline. The
    // point is that even then nothing fires, because nothing is aggregating.
    cfg.confirmation_timeout_ms = 1;
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    // **`p1`, not a bystander.** A verdict is addressed now, so a subscriber
    // hosting no party would see none whether the mediator produced one or not,
    // and this test would assert an absence it could not have observed. alice is
    // on p1, so p1 is where a verdict for this tree would arrive.
    let mut watcher = handle.subscribe("p1".to_string()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")], LT);
    // Addressed to a name nothing subscribes under. `handle_payload` runs only
    // for an envelope naming the mediator, so this tree reaches no aggregation.
    handle
        .submit("p1".to_string(), vec![Envelope::to(vec!["not-the-mediator".to_string()],
            encode_informee_tree_bytes(&tree))])
        .await.unwrap();
    // Four further sequences, stamped past `confirmation_timeout_ms`. Every live
    // aggregation sees every record time; there is no live aggregation.
    tokio::time::sleep(Duration::from_millis(5)).await;
    for _ in 0..4 {
        handle.submit("p1".to_string(), vec![Envelope::broadcast(vec![9u8])]).await.unwrap();
    }
    // The marker. Every verdict this run could ever emit precedes it.
    handle.submit("p1".to_string(), vec![Envelope::broadcast(b"marker".to_vec())]).await.unwrap();

    loop {
        let msg = watcher.recv().await.expect("the sequencer is alive");
        for env in &msg.envelopes {
            assert!(
                decode_verdict_bytes(&env.payload).is_err(),
                "a tree the mediator never received drew a verdict at seq {}",
                msg.sequence
            );
        }
        if msg.envelopes.iter().any(|e| e.payload == b"marker") {
            break;
        }
    }

    // **The positive control, and the subscriber name is what it proves.** The
    // absence above is only evidence if this watcher could have seen a verdict
    // at all. Resubmit the same tree addressed to the mediator: it aggregates,
    // times out on `confirmation_timeout_ms`, and addresses its verdict to p1, which
    // hosts alice. A watcher hosting no party would read nothing here.
    handle.submit("p1".to_string(), vec![Envelope::to(vec!["mediator".to_string()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    for _ in 0..3 {
        handle.submit("p1".to_string(), vec![Envelope::broadcast(vec![9u8])]).await.unwrap();
    }
    let verdict = read_verdict(&mut watcher).await;
    assert_eq!(verdict.root_hash, tree.root_hash);
}

/// Two root views, one alice's and one bob's. Neither contains the other, so
/// p1 receives alice's and p2 receives bob's, and each holds a view the other
/// does not. That is the shape the narrowing is about.
fn two_root_views() -> Vec<View> {
    vec![
        View {
            core: vec![CoreAction {
                node_seed: seed(1), parent: None,
                kind: CoreKind::Exercise(CoreExercise {
                    target: ContractId("t".into()), choice: "Do".into(),
                    actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                    consuming: false,
                    interface: None,
                }),
            }],
            inputs: vec![],
            informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
            threshold: 1,
            subviews: vec![],
        },
        View {
            core: vec![CoreAction {
                node_seed: seed(2), parent: None,
                kind: CoreKind::Exercise(CoreExercise {
                    target: ContractId("u".into()), choice: "Do".into(),
                    actors: NonEmpty::one(p("bob")), choice_observers: vec![], argument: fm!{},
                    consuming: false,
                    interface: None,
                }),
            }],
            inputs: vec![],
            informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
            threshold: 1,
            subviews: vec![],
        },
    ]
}

/// One root alice confirms, with one subview bob confirms. p1 receives both,
/// because `collect_tops` addresses a maximal view with its whole subtree, and
/// p2 receives the subview alone.
fn nested_views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction {
            node_seed: seed(1), parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("t".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
                interface: None,
            }),
        }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction {
                    node_seed: seed(2), parent: None,
                    kind: CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                        contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                        signatories: NonEmpty::one(p("bob")), observers: vec![],
                        arguments: fm!{"n" => 1i64},
                    }),
                }],
                inputs: vec![],
                informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                threshold: 1,
                subviews: vec![],
            },
        }],
    }]
}

/// alice on p1 and bob on p2, so each has exactly one participant to answer for
/// it. `test_config` hosts alice alone and is what the single-party tests use.
fn two_party_config() -> MediatorConfig {
    MediatorConfig {
        mediator: "mediator".to_string(),
        parties: keyed(Topology::from_pairs([
            (p("alice"), "p1".to_string()),
            (p("bob"), "p2".to_string()),
        ])).into(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: None,
        domain: dom(),
        signers: topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    }
}

/// The next verdict this subscriber sees, and the sequence that carried it.
/// `read_verdict` is this with the sequence dropped.
async fn read_verdict_at(rx: &mut mpsc::Receiver<SequencedMessage>) -> (u64, Verdict) {
    let read = async {
        while let Some(msg) = rx.recv().await {
            for env in &msg.envelopes {
                if let Ok(v) = decode_verdict_bytes(&env.payload) { return (msg.sequence, v); }
            }
        }
        panic!("the sequencer closed before a verdict arrived");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("a verdict within 5s")
}

/// Every verdict this subscriber sees up to and including `sequence`.
///
/// **This terminates rather than waits.** §7.1 delivers every sequence to every
/// subscriber, carrying only that subscriber's envelopes, so a subscriber with
/// nothing addressed to it still receives the message and the loop still ends.
async fn verdicts_through(rx: &mut mpsc::Receiver<SequencedMessage>, sequence: u64)
    -> Vec<Verdict>
{
    let read = async {
        let mut out = Vec::new();
        while let Some(msg) = rx.recv().await {
            for env in &msg.envelopes {
                if let Ok(v) = decode_verdict_bytes(&env.payload) { out.push(v); }
            }
            if msg.sequence >= sequence { return out; }
        }
        panic!("the sequencer closed before sequence {sequence}");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("within 5s")
}

/// The tree, then one answer per view from the participant that hosts its
/// confirming party. Every view approves except `rejecting`'s, if any.
///
/// **`rejecting` names a party rather than a flag, and the reason is §10.** The
/// mediator settles on the first rejection it counts and stops reading, so a
/// run where everyone rejects settles on whichever view `tree.views` lists
/// first — alice's. A test about the recipient that did *not* receive the
/// rejecting view has to choose which view that is.
async fn run_transaction(handle: &SequencerHandle, views: &[View], rejecting: Option<PartyId>)
    -> altcanton_validation::informee::InformeeTree
{
    let tree = informee_tree(views, &[p("alice")], LT);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    for v in &tree.views {
        let party = v.informees.iter()
            .find(|i| i.role == Role::Confirming).expect("every view here has one").party.clone();
        let sender = if party == p("alice") { "p1" } else { "p2" };
        let approve = rejecting.as_ref() != Some(&party);
        let response = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
            sender: sender.into(),
            root_hash: tree.root_hash,
            views: vec![ViewResponse {
                view_hash: v.view_hash,
                parties: vec![party],
                approve,
                reason: if approve { None } else {
                    Some(ViewRejection::new(ReasonCode::ContractId,
                        "contract c0 does not re-derive"))
                },
            }],
        };
        handle.submit(sender.into(), vec![Envelope::to(vec!["mediator".into()],
            encode_confirmation_response_bytes(&response))]).await.unwrap();
    }
    tree
}

/// Issue #105. A verdict used to broadcast, so every subscriber read which
/// parties confirmed which views of every transaction — including subscribers
/// with no part in it. p3 hosts nobody here, so it must receive the sequence
/// and no verdict inside it.
#[tokio::test]
async fn a_participant_with_no_part_in_the_transaction_receives_no_verdict() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let mut p3 = handle.subscribe("p3".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    run_transaction(&handle, &two_root_views(), None).await;

    let (seq, verdict) = read_verdict_at(&mut p1).await;
    assert!(verdict.approve, "{verdict:?}");
    assert!(verdicts_through(&mut p3, seq).await.is_empty(),
        "p3 hosts no party of this transaction, so no verdict is addressed to it");
}

/// §6.5 withholds a view from a participant that is no informee of it, and a
/// broadcast verdict handed the same participant that view's confirming parties
/// anyway. p2 holds bob's root and never alice's.
#[tokio::test]
async fn a_recipient_reads_no_counted_entry_for_a_view_it_did_not_receive() {
    let handle = SequencerHandle::spawn(1024);
    let mut p2 = handle.subscribe("p2".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = run_transaction(&handle, &two_root_views(), None).await;
    let bobs_view = tree.views.iter()
        .find(|v| v.informees[0].party == p("bob")).expect("bob confirms one root").view_hash;

    let (_, verdict) = read_verdict_at(&mut p2).await;
    assert!(verdict.approve, "{verdict:?}");
    assert_eq!(verdict.counted.len(), 1,
        "p2 received one view, so it is told about one view");
    assert_eq!(verdict.counted[0].view_hash, bobs_view);
    assert!(verdict.counted.iter().all(|c| c.party != p("alice")),
        "p2 must not learn that alice confirmed a view it never received");
}

/// **The case a flat "views it is an informee of" would have got wrong.** p1 is
/// no informee of bob's subview, and it still receives that subview inside
/// alice's maximal view. §11's audit check 2 quantifies over every view p1
/// received, so the verdict owes p1 bob's entry for it.
#[tokio::test]
async fn a_recipient_is_told_about_a_subview_it_holds_and_is_no_informee_of() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = run_transaction(&handle, &nested_views(), None).await;
    let subview = tree.views.iter()
        .find(|v| v.informees[0].party == p("bob")).expect("bob confirms the subview").view_hash;

    let (_, verdict) = read_verdict_at(&mut p1).await;
    assert!(verdict.approve, "{verdict:?}");
    assert!(verdict.counted.iter().any(|c| c.view_hash == subview && c.party == p("bob")),
        "p1 holds the subview, so its verdict must carry bob's answer for it");
    assert_eq!(verdict.counted.len(), 2, "p1 holds both views of this transaction");
}

/// §10's rule that a rejection detail names no party, extended to a
/// participant's own detail. bob rejects his own root; p1 never received it, so
/// p1 reads the reason code with an empty detail while p2 reads it in full.
#[tokio::test]
async fn a_reject_detail_reaches_only_a_recipient_that_received_the_rejecting_view() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let mut p2 = handle.subscribe("p2".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    // **bob rejects, not alice.** The rejecting view is then the root p2
    // received and p1 did not, which is the asymmetry this test is about.
    run_transaction(&handle, &two_root_views(), Some(p("bob"))).await;

    let (_, for_p1) = read_verdict_at(&mut p1).await;
    let (_, for_p2) = read_verdict_at(&mut p2).await;
    assert!(!for_p1.approve && !for_p2.approve);

    let r2 = for_p2.reason.as_ref().expect("a reject verdict carries a reason");
    // Without this the test would pass on a `narrow` that emptied every detail.
    assert!(!r2.detail.is_empty(),
        "the recipient that received the rejecting view reads the detail in full");

    let r1 = for_p1.reason.as_ref().expect("a reject verdict carries a reason");
    assert_eq!(r1.code, r2.code, "the reason code is closed, so it travels to everyone");
    assert!(r1.detail.is_empty(),
        "p1 did not receive the rejecting view, so it reads no detail about it");
}

/// `narrow` gates the rejecting view's hash by the same test as the detail.
/// **The hash is not opaque to a recipient:** `AncestorStep` carries every child
/// of an ancestor (`spine.rs:23`), so an ungated field names which withheld
/// sibling failed. Nothing downstream reads it, so nothing else would notice.
#[tokio::test]
async fn a_recipient_that_did_not_receive_the_rejecting_view_reads_no_view_hash() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let mut p2 = handle.subscribe("p2".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = run_transaction(&handle, &two_root_views(), Some(p("bob"))).await;
    let bobs_view = tree.views.iter()
        .find(|v| v.informees[0].party == p("bob")).expect("bob confirms one root").view_hash;

    let (seq1, for_p1) = read_verdict_at(&mut p1).await;
    let (seq2, for_p2) = read_verdict_at(&mut p2).await;
    // Without this, a `narrow` that dropped the field entirely would pass the
    // p1 assertion below on a type default.
    assert_eq!(for_p2.reject_view_hash, Some(bobs_view),
        "p2 received the rejecting view, so its verdict names it");
    assert_eq!(for_p1.reject_view_hash, None,
        "p1 never received that view, so the hash must not travel to it");
    // **One verdict is one sequenced batch**, per the Global Constraints. A loop
    // of one `submit` per recipient satisfies every other test in this file.
    assert_eq!(seq1, seq2, "both recipients read the verdict at one sequence");
}

/// Design section 2 keeps the `check_tree` rejection broadcasting, because its
/// recipients would be an informee list the submitter authored and `check_tree`
/// refused. **The two tests that read a malformed-tree verdict today both
/// subscribe as `p1` and submit as `p1`**, so addressing that verdict to its
/// submitter would leave both green. p3 hosts nobody, and that is the point.
#[tokio::test]
async fn a_malformed_tree_verdict_reaches_a_participant_hosting_nobody() {
    let handle = SequencerHandle::spawn(1024);
    let mut p3 = handle.subscribe("p3".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    // A tree with no views: `check_tree`'s guard 0 refuses it before any
    // aggregation starts, so this is the broadcast path.
    let mut tree = informee_tree(&two_root_views(), &[p("alice")], LT);
    tree.views.clear();
    tree.root_view_hashes.clear();
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();

    let (_, verdict) = read_verdict_at(&mut p3).await;
    assert!(!verdict.approve, "{verdict:?}");
    assert_eq!(verdict.reason.as_ref().unwrap().code, ReasonCode::MalformedTree);
    assert!(verdict.counted.is_empty(), "a refused tree counts nothing");
}

/// **Issue #117.** A verdict is addressed now, so a participant the mediator
/// does not place has no way to learn its request settled — and it may be
/// holding contract locks for it, because `consumed_and_held` reads its store
/// rather than its hosted parties. The notice broadcasts so that node releases.
///
/// p3 hosts nobody here, which is the same shape a `--party-map` skew produces
/// on a node the submitter addressed and the mediator did not.
#[tokio::test]
async fn a_settlement_notice_broadcasts_to_a_participant_the_verdict_skips() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let mut p3 = handle.subscribe("p3".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = run_transaction(&handle, &two_root_views(), None).await;

    let (seq, verdict) = read_verdict_at(&mut p1).await;
    assert!(verdict.approve, "{verdict:?}");

    // p3 reads the sequence that carried the verdict and finds a notice for the
    // root, and no verdict.
    let read = async {
        while let Some(msg) = p3.recv().await {
            let mut notice = None;
            for env in &msg.envelopes {
                assert!(decode_verdict_bytes(&env.payload).is_err(),
                    "p3 hosts no party of this transaction, so no verdict is addressed to it");
                if let Ok(h) = decode_settlement_notice_bytes(&env.payload) { notice = Some(h); }
            }
            if msg.sequence >= seq { return notice; }
        }
        panic!("the sequencer closed before sequence {seq}");
    };
    let notice = tokio::time::timeout(Duration::from_secs(5), read).await.expect("within 5s");
    assert_eq!(notice.as_ref().map(|n| n.root_hash), Some(tree.root_hash),
        "the notice names the root, which is what lets p3 release its locks for it");
    assert_eq!(notice.and_then(|n| n.rejected), None,
        "this transaction approved, so the notice carries no reason code");
}

/// The notice rides in the **same batch** as the addressed verdicts, so no
/// recipient sees the two at different sequences. A loop of separate submits
/// would satisfy the test above and break §11's watermark.
#[tokio::test]
async fn the_notice_and_the_verdict_share_one_sequence() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = run_transaction(&handle, &two_root_views(), None).await;

    let read = async {
        while let Some(msg) = p1.recv().await {
            let mut v = None;
            let mut n = None;
            for env in &msg.envelopes {
                if let Ok(x) = decode_verdict_bytes(&env.payload) { v = Some(x); }
                if let Ok(x) = decode_settlement_notice_bytes(&env.payload) { n = Some(x); }
            }
            if v.is_some() || n.is_some() { return (v, n); }
        }
        panic!("the sequencer closed before the verdict arrived");
    };
    let (v, n) = tokio::time::timeout(Duration::from_secs(5), read).await.expect("within 5s");
    assert!(v.is_some(), "p1 is addressed a verdict");
    assert_eq!(n.map(|n| n.root_hash), Some(tree.root_hash),
        "and the notice is in that same delivery, not a later one");
}

/// **A rejected transaction's notice carries §7.2's code, and an approve's does
/// not.** A node the verdict skipped answers its own client off these two
/// fields — `wait_for_outcome` has no timeout, so with nothing to report it
/// hangs the RPC for ever. The code names no party, which is why it travels to
/// every subscriber while the detail never does.
#[tokio::test]
async fn a_rejected_transactions_notice_carries_its_reason_code() {
    let handle = SequencerHandle::spawn(1024);
    let mut p3 = handle.subscribe("p3".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = run_transaction(&handle, &two_root_views(), Some(p("bob"))).await;

    let read = async {
        while let Some(msg) = p3.recv().await {
            for env in &msg.envelopes {
                if let Ok(n) = decode_settlement_notice_bytes(&env.payload) { return n; }
            }
        }
        panic!("the sequencer closed before a notice arrived");
    };
    let notice = tokio::time::timeout(Duration::from_secs(5), read).await.expect("within 5s");
    assert_eq!(notice.root_hash, tree.root_hash);
    // bob rejected with `contract_id`, and that is the code the notice carries.
    assert_eq!(notice.rejected, Some(ReasonCode::ContractId),
        "the notice must say the transaction was rejected, and under which code");
}

/// A tree `check_tree` rejects, with a root of its own. `node` varies the core's
/// seed, which the view hash and so the root hash cover. The threshold edit is the
/// one `a_malformed_tree_is_rejected_without_waiting_for_a_response` makes.
fn malformed_tree(node: u8) -> altcanton_validation::informee::InformeeTree {
    let mut view = one_party_view();
    view.core[0].node_seed = seed(node);
    let mut tree = informee_tree(&[view], &[p("alice")], LT);
    tree.views[0].threshold += 1;
    tree
}

/// A tree `check_tree` accepts, with a root of its own. With no response and the
/// record-time deadline out of reach, only the wall clock settles it, and its verdict
/// leaves through `submit_addressed_verdict`.
fn settling_tree(node: u8) -> altcanton_validation::informee::InformeeTree {
    let mut view = one_party_view();
    view.core[0].node_seed = seed(node);
    informee_tree(&[view], &[p("alice")], LT)
}

/// The source error every refusing orderer here returns. `Rpc` with a code no other
/// path produces, so a mediator that replaced the source with a constant of its own
/// fails the assertion that reads it.
fn chain_refusal() -> altcanton_chain::OrderError {
    altcanton_chain::OrderError::Rpc(tonic::Status::aborted("the chain refused this order"))
}

/// The refusal reached the caller whole.
fn assert_is_chain_refusal(error: &altcanton_chain::OrderError) {
    match error {
        altcanton_chain::OrderError::Rpc(status) =>
            assert_eq!(status.code(), tonic::Code::Aborted, "{status}"),
        other => panic!("the orderer's own error must travel, got {other:?}"),
    }
}

/// Refuses every batch, the way an orderer does whose chain rejected the transaction.
#[derive(Clone)]
struct Refusing;

impl altcanton_chain::Orderer for Refusing {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros()))
    }

    fn order(&self, _item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        std::future::ready(Err(chain_refusal()))
    }
}

/// Records every batch once something polls its order, and never answers, the way
/// a finality wait looks from a caller that awaits it. **Recorded on the first poll,
/// not at the call**, so an order that is built and never awaited records nothing.
#[derive(Clone)]
struct NeverFinal {
    handed: mpsc::UnboundedSender<Vec<Envelope>>,
}

impl altcanton_chain::Orderer for NeverFinal {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros()))
    }

    fn order(&self, item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        let envelopes = item.envelopes;
        let handed = self.handed.clone();
        async move {
            let _ = handed.send(envelopes);
            std::future::pending::<Result<u64, altcanton_chain::OrderError>>().await
        }
    }
}

/// **The Solana ordering design's error table: a verdict that fails to order stops
/// the mediator.** That verdict may never have reached the order, which strands every
/// recipient's locks, so a mediator that carried on would hide the fault behind
/// ordinary traffic.
///
/// **The handle stays alive for the whole test**, so the inbox never closes. A
/// mediator that returned for that reason would return `Ok`, and the assertion
/// below reads the error it returns.
#[tokio::test]
async fn a_verdict_that_fails_to_order_stops_the_mediator() {
    let handle = SequencerHandle::spawn(1024);
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let mediator = tokio::spawn(mediator::run(Refusing, cfg, inbox));

    let tree = malformed_tree(1);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();

    let stopped = tokio::time::timeout(Duration::from_secs(5), mediator)
        .await
        .expect("the mediator must stop once a verdict fails to order")
        .unwrap();
    let err = stopped.expect_err("a stop over a failed verdict is an error");
    assert_eq!(err.root_hash, Some(tree.root_hash), "the error names the root");
    assert_is_chain_refusal(&err.error);
}

/// **Decision 9: ordering moves off the mediator's loop.** The first verdict's order
/// never finishes, and the loop must still reach the second tree and hand its
/// verdict over. Awaited inline, the first wait holds the loop, and the second
/// batch never arrives.
#[tokio::test]
async fn the_mediator_keeps_its_loop_while_a_verdict_is_ordering() {
    let handle = SequencerHandle::spawn(1024);
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let (handed, mut batches) = mpsc::unbounded_channel();
    tokio::spawn(mediator::run(NeverFinal { handed }, cfg, inbox));

    let (first, second) = (malformed_tree(1), malformed_tree(2));
    assert_ne!(first.root_hash, second.root_hash, "two transactions, not one twice");
    for tree in [&first, &second] {
        handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
            encode_informee_tree_bytes(tree))]).await.unwrap();
    }

    let mut roots = Vec::new();
    for _ in 0..2 {
        let batch = tokio::time::timeout(Duration::from_secs(5), batches.recv())
            .await
            .expect("both verdicts are handed over while the first is still ordering")
            .unwrap();
        roots.push(decode_verdict_bytes(&batch[0].payload).unwrap().root_hash);
    }
    roots.sort();
    let mut expected = vec![first.root_hash, second.root_hash];
    expected.sort();
    assert_eq!(roots, expected);
}

/// Panics inside the ordering task, the way an orderer with a bug does.
#[derive(Clone)]
struct Panicking;

impl altcanton_chain::Orderer for Panicking {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros()))
    }

    // An `async fn` in the impl satisfies the trait's `impl Future + Send`, because
    // this future holds nothing that is not `Send`. Clippy's `manual_async_fn`
    // asks for this form over a body that is only an `async` block.
    async fn order(&self, _item: altcanton_chain::OrderItem)
        -> Result<u64, altcanton_chain::OrderError>
    {
        panic!("an orderer with a bug")
    }
}

/// Holds every batch until the test adds a permit. The batches released before
/// `refuse_from` are ordered, and every later one is refused.
#[derive(Clone)]
struct Gated {
    permits: std::sync::Arc<tokio::sync::Semaphore>,
    released: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    refuse_from: usize,
}

impl altcanton_chain::Orderer for Gated {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros()))
    }

    fn order(&self, _item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        let (permits, released) = (self.permits.clone(), self.released.clone());
        let refuse_from = self.refuse_from;
        async move {
            permits.acquire().await.expect("the test never closes the semaphore").forget();
            if released.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < refuse_from {
                Ok(0)
            } else {
                Err(chain_refusal())
            }
        }
    }
}

/// **The same stop, on the path every settled transaction takes.** The tree is well
/// formed, so it aggregates, and the wall clock settles it as
/// `a_silent_network_times_out_on_the_wall_clock` does. Its verdict then leaves
/// through `submit_addressed_verdict`, not `submit_verdict`.
#[tokio::test]
async fn a_settled_verdict_that_fails_to_order_stops_the_mediator() {
    let handle = SequencerHandle::spawn(1024);
    let mut cfg = test_config();
    cfg.deadline_backstop_ms = 50;
    cfg.confirmation_timeout_ms = u64::MAX;
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let mediator = tokio::spawn(mediator::run(Refusing, cfg, inbox));

    let tree = settling_tree(1);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();

    let stopped = tokio::time::timeout(Duration::from_secs(5), mediator)
        .await
        .expect("the mediator must stop once a settled verdict fails to order")
        .unwrap();
    let err = stopped.expect_err("a stop over a failed verdict is an error");
    assert_eq!(err.root_hash, Some(tree.root_hash), "the error names the root");
    assert_is_chain_refusal(&err.error);
}

/// **Decision 9 on the settled path.** A settled transaction's verdict never
/// finishes ordering, and the loop must still settle a second transaction and hand
/// its verdict over. Both leave through `submit_addressed_verdict`, which
/// `the_mediator_keeps_its_loop_while_a_verdict_is_ordering` never reaches.
///
/// **Each batch is checked for two envelopes**: the addressed verdict and the
/// settlement notice. `submit_verdict` sends one, so a fixture change that routed
/// these trees through `check_tree`'s rejection would fail here rather than pass
/// on the other path.
#[tokio::test]
async fn the_mediator_keeps_its_loop_while_a_settled_verdict_is_ordering() {
    let handle = SequencerHandle::spawn(1024);
    let mut cfg = test_config();
    cfg.deadline_backstop_ms = 50;
    cfg.confirmation_timeout_ms = u64::MAX;
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let (handed, mut batches) = mpsc::unbounded_channel();
    tokio::spawn(mediator::run(NeverFinal { handed }, cfg, inbox));

    for tree in [settling_tree(1), settling_tree(2)] {
        handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
            encode_informee_tree_bytes(&tree))]).await.unwrap();
        let batch = tokio::time::timeout(Duration::from_secs(5), batches.recv())
            .await
            .expect("the clock settles each transaction while an earlier verdict is ordering")
            .unwrap();
        assert_eq!(batch.len(), 2, "an addressed verdict and its settlement notice: {batch:?}");
        assert_eq!(decode_verdict_bytes(&batch[0].payload).unwrap().root_hash, tree.root_hash);
    }
}

/// **A panic in an ordering task is raised in the mediator's own task, never read as
/// a refusal or ignored.** It is a bug, and a mediator that carried on would hide a
/// verdict that never reached the order.
#[tokio::test]
async fn a_panic_while_ordering_a_verdict_is_raised_in_the_mediator() {
    let handle = SequencerHandle::spawn(1024);
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let mediator = tokio::spawn(mediator::run(Panicking, cfg, inbox));

    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&malformed_tree(1)))]).await.unwrap();

    let joined = tokio::time::timeout(Duration::from_secs(5), mediator)
        .await
        .expect("the panic must end the mediator's task");
    let err = joined.expect_err("the mediator's task panicked");
    assert!(err.is_panic(), "{err:?}");
}

/// **A verdict that orders keeps the mediator running, and every verdict still
/// ordering when the inbox closes is waited for.** Dropping the handle stops the
/// sequencer, which closes the inbox.
///
/// **Three verdicts, released one at a time: two are ordered and the third is
/// refused.** The first finishes while the inbox is open, so it joins in the loop's
/// own arm, and a mediator that stopped on a verdict that ordered fails the first
/// check. A mediator that returned at the close fails the second. One that waited
/// for a single task at the close fails the third, because that task was ordered.
///
/// **The clock is paused**, so each 200 ms wait elapses only once every task is idle.
/// A mediator that is going to return has returned by then, whatever the machine's
/// load.
#[tokio::test(start_paused = true)]
async fn verdicts_still_ordering_when_the_inbox_closes_are_all_waited_for() {
    let handle = SequencerHandle::spawn(1024);
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let gated = Gated {
        permits: std::sync::Arc::new(tokio::sync::Semaphore::new(0)),
        released: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        refuse_from: 2,
    };
    let mut mediator = tokio::spawn(mediator::run(gated.clone(), cfg, inbox));

    let trees = [malformed_tree(1), malformed_tree(2), malformed_tree(3)];
    for tree in &trees {
        handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
            encode_informee_tree_bytes(tree))]).await.unwrap();
    }

    gated.permits.add_permits(1);
    let after_an_ordered_verdict =
        tokio::time::timeout(Duration::from_millis(200), &mut mediator).await;
    assert!(after_an_ordered_verdict.is_err(),
        "the mediator stopped after a verdict that ordered: {after_an_ordered_verdict:?}");

    // The last handle, so the actor's loop ends and the mediator's inbox closes
    // with two verdicts still waiting for a permit.
    drop(handle);
    let at_the_close = tokio::time::timeout(Duration::from_millis(200), &mut mediator).await;
    assert!(at_the_close.is_err(),
        "the mediator returned while two verdicts were ordering: {at_the_close:?}");

    gated.permits.add_permits(1);
    let after_one = tokio::time::timeout(Duration::from_millis(200), &mut mediator).await;
    assert!(after_one.is_err(),
        "the mediator returned with a verdict still ordering: {after_one:?}");

    gated.permits.add_permits(1);
    let stopped = tokio::time::timeout(Duration::from_secs(5), mediator)
        .await
        .expect("the mediator must finish once every verdict has answered")
        .unwrap();
    let err = stopped.expect_err("the third verdict was refused, so the stop is an error");
    assert!(trees.iter().any(|t| Some(t.root_hash) == err.root_hash), "{err:?}");
    assert_is_chain_refusal(&err.error);
}

/// **A failed verdict stops the mediator at once, whatever else is still ordering.**
/// Decision 2: the mediator returns the first failure, and dropping its task set
/// aborts the rest. One verdict is refused while the other never answers, so a
/// mediator that waited for the rest before returning would wait for ever.
///
/// **The inbox stays open**, so the refusal joins in the loop's own arm. The clock is
/// paused, so the 5 s bound elapses only once every task is idle.
#[tokio::test(start_paused = true)]
async fn a_failed_verdict_stops_the_mediator_without_waiting_for_the_rest() {
    let handle = SequencerHandle::spawn(1024);
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let gated = Gated {
        permits: std::sync::Arc::new(tokio::sync::Semaphore::new(0)),
        released: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        refuse_from: 0,
    };
    let mediator = tokio::spawn(mediator::run(gated.clone(), cfg, inbox));

    let trees = [malformed_tree(1), malformed_tree(2)];
    for tree in &trees {
        handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
            encode_informee_tree_bytes(tree))]).await.unwrap();
    }
    gated.permits.add_permits(1);

    let stopped = tokio::time::timeout(Duration::from_secs(5), mediator)
        .await
        .expect("the mediator must stop on the refusal, not wait for the verdict still ordering")
        .unwrap();
    let err = stopped.expect_err("a refused verdict stops the mediator with an error");
    assert!(trees.iter().any(|t| Some(t.root_hash) == err.root_hash), "{err:?}");
    assert_is_chain_refusal(&err.error);
}

/// **The same rule after the inbox closes.** The close comes first, so the refusal
/// joins in the drain after the loop, and a drain that collected every result
/// before returning would wait for ever on the verdict that never answers.
#[tokio::test(start_paused = true)]
async fn a_failed_verdict_after_the_close_stops_the_mediator_without_waiting_for_the_rest() {
    let handle = SequencerHandle::spawn(1024);
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let gated = Gated {
        permits: std::sync::Arc::new(tokio::sync::Semaphore::new(0)),
        released: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        refuse_from: 0,
    };
    let mut mediator = tokio::spawn(mediator::run(gated.clone(), cfg, inbox));

    let trees = [malformed_tree(1), malformed_tree(2)];
    for tree in &trees {
        handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
            encode_informee_tree_bytes(tree))]).await.unwrap();
    }
    // The last handle, so the inbox closes with both verdicts waiting for a permit.
    drop(handle);
    let at_the_close = tokio::time::timeout(Duration::from_millis(200), &mut mediator).await;
    assert!(at_the_close.is_err(),
        "the mediator returned while two verdicts were ordering: {at_the_close:?}");
    gated.permits.add_permits(1);

    let stopped = tokio::time::timeout(Duration::from_secs(5), mediator)
        .await
        .expect("the mediator must stop on the refusal, not wait for the verdict still ordering")
        .unwrap();
    let err = stopped.expect_err("a refused verdict stops the mediator with an error");
    assert!(trees.iter().any(|t| Some(t.root_hash) == err.root_hash), "{err:?}");
    assert_is_chain_refusal(&err.error);
}

/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;
