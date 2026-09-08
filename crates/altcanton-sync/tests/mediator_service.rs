//! §10's mediator as a running service. Every other mediator test drives the
//! `Aggregator` by hand; these drive the loop, so a tree and a response arrive
//! through the sequencer and the verdict comes back out over it.

use altcanton_model::{fm, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_proto::confirmation::{decode_verdict_bytes, encode_confirmation_response_bytes,
    encode_informee_tree_bytes};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::mediator::{self, ConfirmationResponse, Verdict, ViewResponse};
use altcanton_sync::SequencerHandle;
use altcanton_validation::informee::informee_tree;
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::view::{CoreAction, CoreExercise, CoreKind, Informee, Role, View};
use std::time::Duration;
use tokio::sync::mpsc;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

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
        parties: Topology::from_pairs([(p("alice"), "p1".to_string())]),
        deadline_offset: 1_000,
        deadline_backstop_ms: 30_000,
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

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await;

    let response = ConfirmationResponse {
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
        encode_confirmation_response_bytes(&response))]).await;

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

    let mut tree = informee_tree(&[one_party_view()], &[p("alice")]);
    // §6.6 folds the threshold into the informee hash, so raising it leaves the
    // view's declared hash disagreeing with its own fields: check 1, before the
    // answerability check the same edit would otherwise reach.
    tree.views[0].threshold += 1;
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await;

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

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await;

    // mallory's tree, naming alice's root. `check_tree` rejects an empty view
    // list, so this is the cheapest shape that reaches the reject arm.
    let mut forged = informee_tree(&[one_party_view()], &[p("alice")]);
    forged.views.clear();
    forged.root_view_hashes.clear();
    forged.root_hash = tree.root_hash;
    handle.submit("mallory".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&forged))]).await;

    let response = ConfirmationResponse {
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
        encode_confirmation_response_bytes(&response))]).await;

    let verdict = read_verdict(&mut alice).await;
    assert!(verdict.approve, "the forged tree settled a live root: {verdict:?}");
    assert_eq!(verdict.root_hash, tree.root_hash);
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

    let mut tree = informee_tree(&[one_party_view()], &[p("alice")]);
    tree.views[0].threshold += 1;
    let payload = encode_informee_tree_bytes(&tree);

    handle.submit("p1".into(), vec![Envelope::broadcast(payload.clone())]).await;
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()], payload)]).await;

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
    let unknown = informee_tree(&[other], &[p("bob")]);
    let orphan = ConfirmationResponse {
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
        encode_confirmation_response_bytes(&orphan))]).await;

    // Bytes that decode as neither. One byte is enough: a tree needs a 32-byte
    // root hash and a response needs one too.
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()], vec![0xff])]).await;

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await;
    let response = ConfirmationResponse {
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
        encode_confirmation_response_bytes(&response))]).await;

    let verdict = read_verdict(&mut alice).await;
    assert!(verdict.approve, "{verdict:?}");
    assert_eq!(verdict.root_hash, tree.root_hash);
    // The orphan response named a different root, so it must not have counted.
    assert_eq!(verdict.counted.len(), 1);
}

/// §13's wall-clock backstop, which is the only deadline that can fire on a
/// network with no further traffic. A test that advanced the sequence instead
/// would prove `on_sequence`, which the first test already exercises, and would
/// leave `deadline_backstop_ms` a setting nothing reads.
#[tokio::test]
async fn a_silent_network_times_out_on_the_wall_clock() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let mut cfg = test_config();
    // Low enough that the test does not wait out the 30s default, and the
    // sequence deadline is put beyond reach so only the clock can settle this.
    cfg.deadline_backstop_ms = 50;
    cfg.deadline_offset = u64::MAX;
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await;

    // No response and no further traffic from here on.
    let verdict = read_verdict(&mut alice).await;
    assert!(!verdict.approve, "{verdict:?}");
    assert_eq!(verdict.reason.as_ref().unwrap().code, ReasonCode::Timeout);
    assert_eq!(verdict.root_hash, tree.root_hash);
    // `on_clock` is the third path into `settle`, and it names no view: a
    // deadline is the mediator's own rejection, not a participant's.
    assert_eq!(verdict.reject_view_hash, None);
}

/// §16, and the gap §20 carries. A tree addressed to a name the mediator does
/// not subscribe under **stalls**. It does not draw a timeout reject: no
/// aggregation starts, so neither §13's sequence deadline nor its wall-clock
/// backstop exists to fire, and nobody times out the mediator.
///
/// **No sleep, and the order is what makes that possible.** A verdict for this
/// root could only be sequenced after the tree, so the marker below is a
/// sequence every verdict that was ever going to exist precedes. Reading up to
/// the marker and finding no verdict is a proof rather than a wait.
#[tokio::test]
async fn a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting() {
    let handle = SequencerHandle::spawn(1024);
    let mut cfg = test_config();
    // Low, so the sequences below carry the request past its deadline. The point
    // is that even then nothing fires, because nothing is aggregating.
    cfg.deadline_offset = 2;
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let mut watcher = handle.subscribe("watcher".to_string()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    // Addressed to a name nothing subscribes under. `handle_payload` runs only
    // for an envelope naming the mediator, so this tree reaches no aggregation.
    handle
        .submit("p1".to_string(), vec![Envelope::to(vec!["not-the-mediator".to_string()],
            encode_informee_tree_bytes(&tree))])
        .await;
    // Four further sequences, which is past `deadline_offset`. Every live
    // aggregation sees every sequence; there is no live aggregation.
    for _ in 0..4 {
        handle.submit("p1".to_string(), vec![Envelope::broadcast(vec![9u8])]).await;
    }
    // The marker. Every verdict this run could ever emit precedes it.
    handle.submit("p1".to_string(), vec![Envelope::broadcast(b"marker".to_vec())]).await;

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
}
