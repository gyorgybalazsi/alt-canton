//! §10's aggregation, its two deadlines, and the three entries it ignores.

use altcanton_validation::testing::{keyed, signed_response};
use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_sync::mediator::{Aggregator, ConfirmationResponse, Ignored, ViewResponse};
use altcanton_validation::hash::Hash;
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::envelope_for;
use altcanton_validation::hash::view_hash;
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee, Role,
    Subview, View};
use altcanton_participant::confirm::views_in_order;
use std::collections::BTreeSet;


/// Piece 5-2: `a.on_response(r, t)` with `r` signed by its sender's member key
/// and `t` keyed, so a test of the aggregation reaches the aggregation. The
/// signature check itself has tests of its own.
fn respond(a: &mut Aggregator, r: &ConfirmationResponse, t: &Topology) -> Vec<Ignored> {
    a.on_response(&signed_response(r.clone(), &altcanton_model::DomainId::default_domain()),
        &keyed(t.clone()))
}
fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

fn create(id: &str) -> CoreKind {
    CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("bob")), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

fn exercise(target: &str) -> CoreKind {
    CoreKind::Exercise(CoreExercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
        consuming: false,
        interface: None,
    })
}

/// One root view alice confirms, with one subview bob confirms. Two views and
/// two participants, which is the smallest shape where "every view approves"
/// differs from "one view approves".
fn views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction { node_seed: seed(2), parent: None, kind: create("c0") }],
                inputs: vec![],
                informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                threshold: 1,
                subviews: vec![],
            },
        }],
    }]
}

fn tree() -> InformeeTree { informee_tree(&views(), &[p("alice")], LT) }

fn topo() -> Topology {
    Topology::from_pairs([
        (p("alice"), "participant-a".to_string()),
        (p("bob"), "participant-b".to_string()),
    ])
}

/// The request's record time in `agg`, in microseconds. Its timeout is 5 ms, so
/// the deadline is `RT + 5_000` and fires only past it.
const RT: i64 = 10_000_000;
const DEADLINE: i64 = RT + 5_000;

fn agg(t: &InformeeTree) -> Aggregator {
    Aggregator::start("mediator", &altcanton_model::DomainId::default_domain(), t, &topo(), 10, RT, 5, 1_000, 500)
}

fn answer(sender: &str, root: Hash, view: Hash, party: &str, approve: bool)
    -> ConfirmationResponse
{
    ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: sender.to_string(), root_hash: root,
        views: vec![ViewResponse {
            view_hash: view, parties: vec![p(party)], approve,
            reason: if approve { None } else {
                Some(ViewRejection::new(ReasonCode::Conformance, "tampered core")) },
        }],
    }
}

#[test]
fn a_transaction_approves_when_every_confirming_party_has_approved() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &answer("participant-a", root, v0, "alice", true), &topo());
    assert!(a.verdict().is_none(), "one view of two is not a verdict");
    respond(&mut a, &answer("participant-b", root, v1, "bob", true), &topo());
    let v = a.verdict().expect("both views answered");
    assert!(v.approve);
    assert_eq!(v.counted.len(), 2);
}

/// §16: the verdict names every response the aggregation used, which is what a
/// participant recomputes §10's rule over.
#[test]
fn the_verdict_names_every_response_it_counted() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &answer("participant-a", root, v0, "alice", true), &topo());
    respond(&mut a, &answer("participant-b", root, v1, "bob", true), &topo());
    let counted = &a.verdict().unwrap().counted;
    assert!(counted.iter().any(|c| c.view_hash == v0 && c.party == p("alice") && c.approve));
    assert!(counted.iter().any(|c| c.view_hash == v1 && c.party == p("bob") && c.approve));
}

#[test]
fn one_rejection_settles_the_verdict_at_once() {
    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &answer("participant-a", root, v0, "alice", false), &topo());
    let v = a.verdict().expect("a rejection settles it");
    assert!(!v.approve);
    assert_eq!(v.reason.as_ref().unwrap().code, ReasonCode::Conformance);
}

/// Ruling 23: `on_response` returns as soon as a rejecting entry settles the
/// verdict, so a *later* entry in the same batch is never counted — the
/// aggregation never used it. The rejecting entry itself **is** counted (it is
/// pushed to `counted` before the approve check runs). This is deliberate, not
/// a bug: `counted` names what the aggregation actually used, and §11's later
/// verdict audit must expect a participant's own later entries in a rejected
/// batch to be legitimately absent, not read their absence as a dropped or
/// altered response (see the comment on the early return in `on_response`).
#[test]
fn a_batch_that_rejects_then_approves_counts_only_the_rejection() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    // One participant hosting both confirming parties, so a single sender's
    // batch can legitimately carry both views.
    let one_host = Topology::from_pairs([
        (p("alice"), "participant-a".to_string()),
        (p("bob"), "participant-a".to_string()),
    ]);
    // Started under the same map: piece 6 fixes each party's confirming hosts
    // at the request's sequence, when the aggregation starts.
    let mut a = Aggregator::start("mediator", &altcanton_model::DomainId::default_domain(), &t,
        &one_host, 10, RT, 5, 1_000, 500);
    let batch = ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "participant-a".into(), root_hash: root,
        views: vec![
            ViewResponse { view_hash: v1, parties: vec![p("bob")], approve: false,
                reason: Some(ViewRejection::new(ReasonCode::Conformance, "tampered core")) },
            ViewResponse { view_hash: v0, parties: vec![p("alice")], approve: true, reason: None },
        ],
    };
    respond(&mut a, &batch, &one_host);
    let v = a.verdict().expect("the rejecting entry settled it");
    assert!(!v.approve);
    assert_eq!(v.counted.len(), 1, "the approving entry after the rejection was never used");
    assert_eq!(v.counted[0].view_hash, v1);
    assert_eq!(v.counted[0].party, p("bob"));
    assert!(!v.counted[0].approve);
}

/// A settled verdict does not move. Without this the mediator could reverse
/// itself on a late response, and two participants would read two verdicts.
#[test]
fn a_settled_verdict_does_not_change() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &answer("participant-a", root, v0, "alice", false), &topo());
    respond(&mut a, &answer("participant-b", root, v1, "bob", true), &topo());
    assert!(!a.verdict().unwrap().approve);
}

#[test]
fn a_record_time_deadline_produces_a_timeout_reject() {
    let t = tree();
    let mut a = agg(&t);
    a.on_record_time(DEADLINE);
    assert!(a.verdict().is_none(),
        "a record time at the deadline is still in time, as Canton's `ts <= deadline`");
    a.on_record_time(DEADLINE + 1);
    assert_eq!(a.verdict().unwrap().reason.as_ref().unwrap().code, ReasonCode::Timeout);
}

/// A timeout too large to add saturates at the end of time rather than wrapping
/// into the past, where every later message would time the request out at once.
#[test]
fn a_timeout_too_large_to_add_puts_the_deadline_out_of_reach() {
    let t = tree();
    let mut a = Aggregator::start("mediator", &altcanton_model::DomainId::default_domain(), &t,
        &topo(), 10, RT, u64::MAX, 1_000, 500);
    a.on_record_time(i64::MAX);
    assert!(a.verdict().is_none(), "{:?}", a.verdict());
}

/// §10: a record-time deadline never fires on a network with no further traffic, so
/// the timer exists for that case alone.
#[test]
fn a_clock_deadline_produces_a_timeout_reject() {
    let t = tree();
    let mut a = agg(&t);
    a.on_clock(1_499);
    assert!(a.verdict().is_none());
    a.on_clock(1_500);
    assert_eq!(a.verdict().unwrap().reason.as_ref().unwrap().code, ReasonCode::Timeout);
}

#[test]
fn a_deadline_after_an_approve_does_not_overwrite_the_verdict() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &answer("participant-a", root, v0, "alice", true), &topo());
    respond(&mut a, &answer("participant-b", root, v1, "bob", true), &topo());
    a.on_record_time(DEADLINE + 1);
    assert!(a.verdict().unwrap().approve);
}

/// The twin of the record-time deadline test above, for `on_clock`'s own
/// `verdict.is_none()` guard rather than `on_record_time`'s.
#[test]
fn a_clock_deadline_after_an_approve_does_not_overwrite_the_verdict() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &answer("participant-a", root, v0, "alice", true), &topo());
    respond(&mut a, &answer("participant-b", root, v1, "bob", true), &topo());
    a.on_clock(999_999);
    let v = a.verdict().unwrap();
    assert!(v.approve);
    assert_eq!(v.counted.len(), 2, "the settled counted list must not be disturbed");
}

/// Ruling 21: `a_settled_verdict_does_not_change` cannot catch a dropped
/// `verdict.is_some()` guard, because the reject branch never removes its own
/// party from `awaited`, so no later approve can make every view empty. A
/// **second rejection**, naming a different reason code, is what an override
/// would actually be observable through: without the guard, this second
/// response's `settle` call would replace the first response's reason and
/// counted list.
#[test]
fn a_second_rejection_does_not_overwrite_the_first() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &answer("participant-a", root, v0, "alice", false), &topo());
    let mut second = answer("participant-b", root, v1, "bob", false);
    second.views[0].reason = Some(ViewRejection::new(ReasonCode::Consistency, "also bad"));
    respond(&mut a, &second, &topo());
    let v = a.verdict().expect("the first rejection settled it");
    assert_eq!(v.reason.as_ref().unwrap().code, ReasonCode::Conformance,
        "the first response's reason must survive the second");
    assert_eq!(v.counted.len(), 1, "the second response must not be aggregated at all");
}

// ---- the three entries it ignores ----

#[test]
fn a_duplicate_entry_is_ignored_and_leaves_the_verdict_alone() {
    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &answer("participant-a", root, v0, "alice", true), &topo());
    let ignored = respond(&mut a, &answer("participant-a", root, v0, "alice", true), &topo());
    assert!(matches!(ignored.as_slice(), [Ignored::Duplicate { .. }]));
    assert!(a.verdict().is_none(), "the second view is still unanswered");
}

#[test]
fn an_entry_naming_a_view_the_mediator_does_not_know_is_ignored() {
    let t = tree();
    let mut a = agg(&t);
    let ignored = respond(&mut a, 
        &answer("participant-a", t.root_hash, Hash([9u8; 32]), "alice", true), &topo());
    assert!(matches!(ignored.as_slice(), [Ignored::UnknownView { .. }]));
    assert!(a.verdict().is_none());
}

#[test]
fn an_entry_from_a_participant_hosting_none_of_the_confirming_parties_is_ignored() {
    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = agg(&t);
    // participant-b sends an answer about alice's view, and topology says
    // participant-a hosts alice.
    let ignored = respond(&mut a, &answer("participant-b", root, v0, "alice", true), &topo());
    assert!(matches!(ignored.as_slice(), [Ignored::NotHosted { .. }]));
    assert!(a.verdict().is_none());
}

/// A sender naming one confirming party it hosts and one it does not. The entry
/// still counts the party it hosts, **and the party it does not still produces a
/// signal**. Without the second half a stale topology drops a vote silently, and
/// the transaction times out with nothing saying why.
///
/// `an_entry_from_a_participant_hosting_none_of_the_confirming_parties_is_ignored`
/// covers the all-or-nothing case beside it. Only a mixed entry separates "the
/// entry was ignored" from "part of the entry was ignored".
#[test]
fn a_party_the_sender_does_not_host_is_reported_even_when_the_entry_counts() {
    let mut roots = views();
    // Both parties confirm the root view, so one sender can name both on it.
    roots[0].informees.push(Informee { party: p("bob"), role: Role::Confirming });
    roots[0].threshold = 2;
    let t = informee_tree(&roots, &[p("alice")], LT);
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);

    let ignored = respond(&mut a, &ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "participant-a".into(), root_hash: root,
        views: vec![ViewResponse { view_hash: v0, parties: vec![p("alice"), p("bob")],
            approve: true, reason: None }],
    }, &topo());
    assert!(matches!(ignored.as_slice(), [Ignored::NotHosted { .. }]),
        "the party participant-a does not host must be reported");
    assert!(a.verdict().is_none(), "bob has not answered for either view");

    // Alice's vote counted despite the report beside it, so bob alone finishes
    // the root view.
    respond(&mut a, &answer("participant-b", root, v0, "bob", true), &topo());
    respond(&mut a, &answer("participant-b", root, v1, "bob", true), &topo());
    let v = a.verdict().expect("every confirming party of every view has answered");
    assert!(v.approve);
    assert_eq!(v.counted.len(), 3);
}

#[test]
fn a_response_naming_another_transaction_is_ignored() {
    let t = tree();
    let (v0,) = (t.views[0].view_hash,);
    let mut a = agg(&t);
    let ignored = respond(&mut a, 
        &answer("participant-a", Hash([9u8; 32]), v0, "alice", true), &topo());
    assert!(matches!(ignored.as_slice(), [Ignored::WrongRoot { .. }]));
}

/// §16: a batch carrying one ignorable entry beside valid ones keeps the valid
/// ones. §7.2 batches a participant's answers, so one bad entry must not discard
/// the good ones beside it.
#[test]
fn a_batch_with_one_ignorable_entry_keeps_the_valid_ones() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "participant-a".into(), root_hash: root,
        views: vec![
            ViewResponse { view_hash: Hash([9u8; 32]), parties: vec![p("alice")],
                approve: true, reason: None },
            ViewResponse { view_hash: v0, parties: vec![p("alice")],
                approve: true, reason: None },
        ],
    }, &topo());
    respond(&mut a, &answer("participant-b", root, v1, "bob", true), &topo());
    assert!(a.verdict().unwrap().approve, "the valid entry beside the bad one still counted");
}

/// §16: a rejection whose free text carries a reason code from the closed set,
/// asserted not to change how the mediator aggregates. §7.2 says the free text is
/// never parsed, and it is attacker-influenced.
#[test]
fn free_text_naming_a_reason_code_does_not_change_the_aggregation() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut plain = agg(&t);
    let mut loaded = agg(&t);
    let mut entry = answer("participant-a", root, v0, "alice", true);
    entry.views[0].reason = Some(ViewRejection::new(ReasonCode::Conformance, "timeout conflict"));
    respond(&mut plain, &answer("participant-a", root, v0, "alice", true), &topo());
    respond(&mut loaded, &entry, &topo());
    respond(&mut plain, &answer("participant-b", root, v1, "bob", true), &topo());
    respond(&mut loaded, &answer("participant-b", root, v1, "bob", true), &topo());
    assert_eq!(plain.verdict().unwrap().approve, loaded.verdict().unwrap().approve);
}

/// §10 reads topology as of the request's own sequence, and never a later one.
/// `hosts` ignores the argument today, so nothing observable moves — this asserts
/// the aggregator keeps the request's sequence rather than adopting a response's.
/// **The behavioural test arrives with the topology ledger**, and §20 records
/// that this is a named accept until then.
#[test]
fn the_aggregator_keeps_the_requests_own_sequence() {
    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &answer("participant-a", root, v0, "alice", true), &topo());
    a.on_record_time(RT + 2_000);
    assert_eq!(a.request_sequence(), 10);
}

// ---- the zero-views hole ----

/// `check_tree` rejects a tree with no views before an aggregation is ever
/// started from it (`mediator_tree.rs` pins that). This test builds one
/// anyway, bypassing `check_tree`, to prove `Aggregator` does not also depend
/// on the caller having run it: an empty `awaited` map satisfies
/// `.values().all(|s| s.is_empty())` vacuously, and without its own guard the
/// aggregator would settle an approve on the first response naming the right
/// root hash, with zero confirmations behind it.
#[test]
fn an_aggregator_with_no_views_never_approves_and_times_out() {
    let t = informee_tree(&[], &[p("alice")], LT);
    let mut a = agg(&t);
    let ignored = respond(&mut a, &ConfirmationResponse { signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "participant-a".into(), root_hash: t.root_hash, views: vec![],
    }, &topo());
    assert!(ignored.is_empty());
    assert!(a.verdict().is_none(),
        "an aggregator with no views must not settle an approve");
    a.on_record_time(DEADLINE + 1);
    assert_eq!(a.verdict().unwrap().reason.as_ref().unwrap().code, ReasonCode::Timeout,
        "the safe failure for a tree with nothing to await is a timeout reject");
}

/// §7.1's per-recipient narrowing gates a participant's reject detail on this
/// field. A verdict that did not carry it would hand the detail to every
/// recipient, because `narrow` would have nothing to compare against.
#[test]
fn a_rejecting_answer_names_its_view_in_the_verdict() {
    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = agg(&t);
    respond(&mut a, &answer("participant-a", root, v0, "alice", false), &topo());
    let v = a.verdict().expect("one rejection settles the verdict");
    assert!(!v.approve, "{v:?}");
    assert_eq!(v.reject_view_hash, Some(v0));
}

/// A deadline is the mediator's own rejection and it names no view. `narrow`
/// then keeps the detail for every recipient, which is safe because §10 forbids
/// a mediator-authored detail from naming a party.
#[test]
fn a_timeout_verdict_names_no_view() {
    let t = tree();
    let mut a = agg(&t);
    // `agg` starts at record time `RT` with a timeout of 5 ms.
    a.on_record_time(DEADLINE + 1);
    let v = a.verdict().expect("the record-time deadline settles the verdict");
    assert!(!v.approve, "{v:?}");
    assert_eq!(v.reject_view_hash, None);
}

/// Three levels, and each is a different participant's. alice confirms the
/// root, carol the middle view, bob the leaf, and dave watches the middle view
/// as a plain informee. So bob's participant is reached only by descending past
/// two views that name none of its parties — what `collect_tops` does and what a
/// flat "the views it is an informee of" does not — and dave's is reached only
/// if step one keeps plain informees.
fn three_level_views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction { node_seed: seed(2), parent: None, kind: exercise("u") }],
                inputs: vec![],
                // **dave is plain, and he is what makes step one testable here.**
                // `meets` (`spine.rs:66`) tests every informee regardless of
                // role, so without a plain informee both sides of the agreement
                // agree whether or not step one filters by role, and the test
                // cannot catch a confirming-only step one.
                informees: vec![
                    Informee { party: p("carol"), role: Role::Confirming },
                    Informee { party: p("dave"), role: Role::Plain },
                ],
                threshold: 1,
                subviews: vec![Subview {
                    anchor: Anchor { core_index: 0, position: 0 },
                    view: View {
                        core: vec![CoreAction {
                            node_seed: seed(3), parent: None, kind: create("c1") }],
                        inputs: vec![],
                        informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                        threshold: 1,
                        subviews: vec![],
                    },
                }],
            },
        }],
    }]
}

fn three_party_topo() -> Topology {
    Topology::from_pairs([
        (p("alice"), "participant-a".to_string()),
        (p("bob"), "participant-b".to_string()),
        (p("carol"), "participant-c".to_string()),
        (p("dave"), "participant-d".to_string()),
    ])
}

/// **The disposition for the duplicated selection.** `envelope_for` decides what
/// a recipient receives and the aggregator decides what its verdict tells it
/// about. A mediator that selected fewer views would drop counted entries §11's
/// audit check 2 requires, and every transaction would then reject with
/// `verdict_evidence`. The two cannot share a function — `envelope_for` takes
/// `&[View]` and the mediator holds an `InformeeTree` — so this equality is the
/// only thing holding them together.
#[test]
fn the_mediators_recipient_map_is_the_submitters_own_addressing() {
    let views = three_level_views();
    let submitters = [p("alice")];
    let t = informee_tree(&views, &submitters, LT);
    let topo = three_party_topo();
    let a = Aggregator::start("mediator", &altcanton_model::DomainId::default_domain(), &t, &topo, 10, RT, 5, 1_000, 500);

    assert_eq!(a.recipients().len(), 4, "each of the four parties is on its own participant");

    for participant in ["participant-a", "participant-b", "participant-c", "participant-d"] {
        // The party set the submitter builds for this participant: the informee
        // parties this transaction names that topology hosts on it. This is
        // `request.rs:143-150`'s grouping, and deliberately not
        // `Topology::parties_of`, which returns parties this transaction never
        // names.
        let mut parties = BTreeSet::new();
        for v in &t.views {
            for inf in &v.informees {
                if topo.hosts(&inf.party, 10) == Some(participant) {
                    parties.insert(inf.party.clone());
                }
            }
        }
        let env = envelope_for(&views, &submitters, LT, &parties);
        let mut expected = BTreeSet::new();
        for top in &env.tops {
            for v in views_in_order(&top.view) {
                expected.insert(view_hash(v));
            }
        }
        // A fixture that addressed a participant nothing would satisfy the
        // equality below with two empty sets and pin nothing at all.
        assert!(!expected.is_empty(), "the fixture must address {participant} something");
        assert_eq!(a.recipients().get(participant), Some(&expected),
            "{participant}'s verdict views must be the views it was addressed");
    }

    // The shape the flat reading would have got wrong, named so a reader of a
    // failure knows which half moved.
    let a_views = a.recipients().get("participant-a").expect("alice is hosted");
    assert_eq!(a_views.len(), 3,
        "participant-a holds the whole subtree, including two views it is no informee of");
    assert_eq!(a.recipients().get("participant-b").map(|s| s.len()), Some(1),
        "participant-b is addressed the leaf alone");
}

/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;
