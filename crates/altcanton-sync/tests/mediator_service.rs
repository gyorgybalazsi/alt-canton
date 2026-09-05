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

/// The first verdict this subscriber sees. No helper like this exists: every
/// other mediator test reads `Aggregator::verdict()` directly, and none of them
/// puts a message on the wire.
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
}
