//! §10's mediator as a running service. Every other mediator test drives the
//! `Aggregator` by hand; these drive the loop, so a tree and a response arrive
//! through the sequencer and the verdict comes back out over it.

use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_proto::confirmation::{decode_settlement_notice_bytes, decode_verdict_bytes,
    encode_confirmation_response_bytes, encode_informee_tree_bytes};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::mediator::{self, ConfirmationResponse, Verdict, ViewResponse};
use altcanton_sync::SequencerHandle;
use altcanton_validation::informee::informee_tree;
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee, Role,
    Subview, View};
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
        encode_informee_tree_bytes(&tree))]).await.unwrap();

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

    let mut tree = informee_tree(&[one_party_view()], &[p("alice")]);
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

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();

    // mallory's tree, naming alice's root. `check_tree` rejects an empty view
    // list, so this is the cheapest shape that reaches the reject arm.
    let mut forged = informee_tree(&[one_party_view()], &[p("alice")]);
    forged.views.clear();
    forged.root_view_hashes.clear();
    forged.root_hash = tree.root_hash;
    handle.submit("mallory".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&forged))]).await.unwrap();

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
        encode_confirmation_response_bytes(&response))]).await.unwrap();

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
        encode_confirmation_response_bytes(&orphan))]).await.unwrap();

    // Bytes that decode as neither. One byte is enough: a tree needs a 32-byte
    // root hash and a response needs one too.
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()], vec![0xff])]).await.unwrap();

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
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
        encode_confirmation_response_bytes(&response))]).await.unwrap();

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
    // **`p1`, not a bystander.** A verdict is addressed now, so a subscriber
    // hosting no party would see none whether the mediator produced one or not,
    // and this test would assert an absence it could not have observed. alice is
    // on p1, so p1 is where a verdict for this tree would arrive.
    let mut watcher = handle.subscribe("p1".to_string()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    // Addressed to a name nothing subscribes under. `handle_payload` runs only
    // for an envelope naming the mediator, so this tree reaches no aggregation.
    handle
        .submit("p1".to_string(), vec![Envelope::to(vec!["not-the-mediator".to_string()],
            encode_informee_tree_bytes(&tree))])
        .await.unwrap();
    // Four further sequences, which is past `deadline_offset`. Every live
    // aggregation sees every sequence; there is no live aggregation.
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
    // times out on `deadline_offset`, and addresses its verdict to p1, which
    // hosts alice. A watcher hosting no party would read nothing here.
    handle.submit("p1".to_string(), vec![Envelope::to(vec!["mediator".to_string()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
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
                    kind: CoreKind::Create(Create {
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
        parties: Topology::from_pairs([
            (p("alice"), "p1".to_string()),
            (p("bob"), "p2".to_string()),
        ]),
        deadline_offset: 1_000,
        deadline_backstop_ms: 30_000,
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
    let tree = informee_tree(views, &[p("alice")]);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    for v in &tree.views {
        let party = v.informees.iter()
            .find(|i| i.role == Role::Confirming).expect("every view here has one").party.clone();
        let sender = if party == p("alice") { "p1" } else { "p2" };
        let approve = rejecting.as_ref() != Some(&party);
        let response = ConfirmationResponse {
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
    let mut tree = informee_tree(&two_root_views(), &[p("alice")]);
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
