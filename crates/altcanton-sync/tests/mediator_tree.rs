//! §10's shape and answerability checks, which run before the mediator waits.

use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_sync::mediator::check_tree;
use altcanton_validation::hash::{informee_hash, root_hash_from_parts, view_hash_from_parts,
    FieldHashes, Hash};
use altcanton_validation::informee::informee_tree;
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee, Role,
    Subview, View};

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

/// The fixtures' two parties, each hosted somewhere. §10 reads topology as of
/// the request's sequence, so every call below passes one.
fn topo() -> Topology {
    Topology::from_pairs([
        (p("alice"), "participant-a".to_string()),
        (p("bob"), "participant-b".to_string()),
    ])
}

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

/// One root view for alice, with one subview for bob.
fn tree_views() -> Vec<View> {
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

#[test]
fn a_well_formed_tree_passes_every_check() {
    assert_eq!(check_tree(&informee_tree(&tree_views(), &[p("alice")], LT), &topo(), 7), Ok(()));
}

/// §16's test for §18.2's unanimity. The tree declares a smaller confirming set
/// than the matching view declares, so the informee hash the mediator computes
/// no longer produces the view hash beside it.
///
/// **This test fails without §6.6's field-wise hash**, so it is the one that
/// proves the redesign did something.
#[test]
fn a_tree_declaring_a_smaller_confirming_set_than_its_view_is_rejected() {
    let mut tree = informee_tree(&tree_views(), &[p("alice")], LT);
    tree.views[0].informees[0].role = Role::Plain;
    let err = check_tree(&tree, &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
}

/// §16: a tree whose parent hash does not commit to its children's hashes.
/// §10's first check, and it gates every later one.
#[test]
fn a_parent_that_does_not_commit_to_its_child_is_rejected() {
    let mut tree = informee_tree(&tree_views(), &[p("alice")], LT);
    tree.views[0].subview_hashes = vec![Hash([9u8; 32])];
    // Rebuild this view's own hash from its six fields, the bogus
    // subview_hashes included. Without this, check 1's per-view recomputation
    // catches the inconsistency first, and check 2's subview-membership guard
    // — the one this test names — is never reached.
    tree.views[0].view_hash = view_hash_from_parts(
        &FieldHashes {
            core: tree.views[0].core_hash,
            inputs: tree.views[0].inputs_hash,
            informees: informee_hash(&tree.views[0].informees, tree.views[0].threshold),
            anchors: tree.views[0].anchors_hash,
        },
        &tree.views[0].subview_hashes,
    );
    let err = check_tree(&tree, &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
    assert!(err.detail.contains("names subview"), "got: {}", err.detail);
}

/// §16: a tree whose declared `root_hash` does not match the hashes below it.
#[test]
fn a_declared_root_hash_that_does_not_match_its_tree_is_rejected() {
    let mut tree = informee_tree(&tree_views(), &[p("alice")], LT);
    tree.root_hash = Hash([9u8; 32]);
    let err = check_tree(&tree, &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
}

/// A declared root that some parent already claims is not a root. Without this
/// the tree could name a subview as a root and every response about it would
/// name a view the mediator placed twice.
#[test]
fn a_declared_root_that_a_parent_claims_is_rejected() {
    let mut tree = informee_tree(&tree_views(), &[p("alice")], LT);
    let child = tree.views[1].view_hash;
    tree.root_view_hashes.push(child);
    // Recompute the declared root hash from the amended list. Without this,
    // check 3b's root-hash comparison catches the tampering first, and check
    // 3a's set-equality guard — the one this test names — is never reached.
    tree.root_hash = root_hash_from_parts(&tree.root_view_hashes, tree.submitters_hash, LT);
    let err = check_tree(&tree, &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
    assert!(err.detail.contains("the declared root views are not the views nobody claims"),
        "got: {}", err.detail);
}

/// Two parents claiming one child. Reaching this guard needs care, and the
/// care is the point: the tree must list the child **once** while two views
/// name its hash.
#[test]
fn a_view_claimed_by_two_parents_is_rejected() {
    let mut views = tree_views();
    // A second root view differing from the first only in its core, so the two
    // hash differently, holding the same subview.
    let mut second = views[0].clone();
    second.core[0].node_seed = seed(7);
    views.push(second);
    let mut tree = informee_tree(&views, &[p("alice")], LT);
    // The builder walks each parent and so emits the shared child twice. Remove
    // the later entry: a repeated entry is a different fault with its own guard,
    // and it fires first.
    let child = tree.views[1].view_hash;
    let dup = tree.views.iter().rposition(|v| v.view_hash == child).unwrap();
    tree.views.remove(dup);
    let err = check_tree(&tree, &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
    // Both faults raise MalformedTree, so the code alone does not say which
    // guard fired. Without this line the test goes green on the wrong one.
    assert!(err.detail.contains("two parents"), "got: {}", err.detail);
}

/// The guard the test above has to step around. Nothing else reaches it, and a
/// `return Err` no test reaches is the defect branch one met five times.
#[test]
fn a_tree_listing_one_view_twice_is_rejected() {
    let mut tree = informee_tree(&tree_views(), &[p("alice")], LT);
    let child = tree.views[1].clone();
    tree.views.push(child);
    let err = check_tree(&tree, &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
    assert!(err.detail.contains("repeats"), "got: {}", err.detail);
}

/// §16: a declared view with no confirming party, rejected before any
/// participant interprets it.
#[test]
fn a_view_with_no_confirming_party_is_rejected() {
    let mut views = tree_views();
    views[0].informees[0].role = Role::Plain;
    views[0].threshold = 0;
    let err = check_tree(&informee_tree(&views, &[p("alice")], LT), &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::UnanswerableView);
}

/// §16: a declared view whose threshold is not the count of its confirming
/// parties, rejected the same way. §6.2 gives 3d no weights and no lower
/// threshold.
#[test]
fn a_threshold_that_is_not_the_confirmer_count_is_rejected() {
    let mut views = tree_views();
    views[0].threshold = 2;
    let err = check_tree(&informee_tree(&views, &[p("alice")], LT), &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::UnanswerableView);
}

/// The two codes must stay apart. §7.2 keys the mediator's aggregation on them,
/// and a shape fault and an unanswerable view call for different operator
/// responses.
#[test]
fn a_malformed_tree_and_an_unanswerable_view_report_different_codes() {
    let mut shape = informee_tree(&tree_views(), &[p("alice")], LT);
    shape.root_hash = Hash([9u8; 32]);
    let mut views = tree_views();
    views[0].threshold = 2;
    assert_ne!(check_tree(&shape, &topo(), 7).unwrap_err().code,
               check_tree(&informee_tree(&views, &[p("alice")], LT), &topo(), 7).unwrap_err().code);
}

/// A tree with no views has nothing to confirm. Without this guard, `declared`
/// and `unclaimed` are both empty and equal, the empty root hash verifies, and
/// `Aggregator::start` would build an `awaited` map that is empty rather than
/// merely satisfied — the first response naming the right root hash would then
/// settle an approve with zero confirmations. `mediator_aggregation.rs` pins
/// `Aggregator`'s own copy of this defense; this pins `check_tree`'s.
#[test]
fn a_tree_with_no_views_is_rejected() {
    let tree = informee_tree(&[], &[p("alice")], LT);
    let err = check_tree(&tree, &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
    assert!(err.detail.contains("nothing to confirm"), "got: {}", err.detail);
}

/// Check 4 counts a view's confirming parties, and the count alone does not say
/// that anyone can answer. A party topology does not resolve leaves `awaited`
/// holding a name `on_response` can never match, because that method requires
/// `hosts(p, seq)` to equal the sender. The root then stays live until §13's
/// wall-clock backstop fires, and the verdict blames silence rather than the
/// tree that caused it.
///
/// The mediator holds the party map, so the check costs nothing it does not
/// already have. §10 fixes topology as of the request's own sequence, which is
/// the sequence passed here.
#[test]
fn a_confirming_party_no_participant_hosts_is_rejected() {
    let mut views = tree_views();
    views[0].subviews[0].view.informees =
        vec![Informee { party: p("carol"), role: Role::Confirming }];
    let tree = informee_tree(&views, &[p("alice")], LT);
    let err = check_tree(&tree, &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::UnanswerableView);
    assert!(err.detail.contains("view 1"), "got: {}", err.detail);
    assert!(!err.detail.contains("carol"), "the detail broadcasts; got: {}", err.detail);
}

/// **No rejection `check_tree` returns may name a party.** `handle_payload`
/// puts the rejection in a `Verdict`, and §7.1 delivers a verdict to every
/// subscriber, not only to the transaction's informees.
///
/// A detail naming the party makes the mediator an oracle for topology. Send a
/// tree naming party P and read the broadcast: a rejection saying P is unhosted
/// answers "does anyone host P", and silence answers it the other way. §5 makes
/// the party map the mediator's own, and nothing gives a subscriber a right to
/// read it one probe at a time.
///
/// The view index and the sequence stay, because both are already in the
/// envelope the subscriber received.
///
/// **This covers every arm of check 4 together**, because a single arm's test
/// pins only the arm it names. `grounding.rs` raises the same class of detail
/// on the recipient side, and issue #74 carries it.
#[test]
fn no_check_tree_rejection_names_a_party() {
    let unhosted = {
        let mut views = tree_views();
        views[0].subviews[0].view.informees =
            vec![Informee { party: p("carol"), role: Role::Confirming }];
        informee_tree(&views, &[p("alice")], LT)
    };
    let duplicated = {
        let mut views = tree_views();
        views[0].informees = vec![
            Informee { party: p("alice"), role: Role::Confirming },
            Informee { party: p("alice"), role: Role::Confirming },
        ];
        views[0].threshold = 2;
        informee_tree(&views, &[p("alice")], LT)
    };
    let no_confirmer = {
        let mut views = tree_views();
        views[0].informees = vec![Informee { party: p("alice"), role: Role::Plain }];
        views[0].threshold = 0;
        informee_tree(&views, &[p("alice")], LT)
    };
    let bad_threshold = {
        let mut views = tree_views();
        views[0].threshold = 2;
        informee_tree(&views, &[p("alice")], LT)
    };

    for (name, tree) in [("unhosted", unhosted), ("duplicated", duplicated),
        ("no_confirmer", no_confirmer), ("bad_threshold", bad_threshold)]
    {
        let err = check_tree(&tree, &topo(), 7).unwrap_err();
        for party in ["alice", "bob", "carol"] {
            assert!(!err.detail.contains(party),
                "{name} names {party}; the detail broadcasts. got: {}", err.detail);
        }
    }
}

/// The check takes the request's own sequence, and reports the one it was
/// given. A later versioned topology must be asked the same question at that
/// sequence, and a test that passed none would not notice.
///
/// **The two `Ok`s alone prove nothing**, so read them as a control rather than
/// the assertion. They hold for a check that reads no topology at all. The
/// rejection below is what fails in that case, and its detail is what fails for
/// a check that reports a constant instead of its argument.
///
/// **What no test here can pin is which sequence reaches `hosts`.**
/// `Topology::hosts` ignores the argument, so nothing outside `check_tree` can
/// observe it. A versioned topology makes the call observable, and that is the
/// test to write then.
#[test]
fn a_hosted_confirming_party_passes_at_the_requests_own_sequence() {
    let tree = informee_tree(&tree_views(), &[p("alice")], LT);
    assert_eq!(check_tree(&tree, &topo(), 7), Ok(()));
    assert_eq!(check_tree(&tree, &topo(), 9_001), Ok(()));

    let mut views = tree_views();
    views[0].subviews[0].view.informees =
        vec![Informee { party: p("carol"), role: Role::Confirming }];
    let unhosted = informee_tree(&views, &[p("alice")], LT);
    let err = check_tree(&unhosted, &topo(), 9_001).unwrap_err();
    assert!(err.detail.contains("sequence 9001"), "got: {}", err.detail);
}

/// **`check_tree` and `Aggregator::start` must count one party once.**
///
/// A view naming alice twice as `Confirming` used to satisfy a threshold of 2,
/// because check 4 counted a `Vec`. `Aggregator::start` builds its awaited set
/// with a `BTreeSet`, so it awaits alice alone, and alice's single approve then
/// settles a view that declared it needed two parties.
///
/// Check 7 rejects a duplicated informee list recipient-side
/// (`checks.rs:186`), so no honest tree reaches here with one. That is what
/// kept this off the approve path; it is not a reason for the mediator's own
/// count to disagree with the set it is about to await.
#[test]
fn a_view_naming_one_confirming_party_twice_is_rejected() {
    let mut views = tree_views();
    views[0].informees = vec![
        Informee { party: p("alice"), role: Role::Confirming },
        Informee { party: p("alice"), role: Role::Confirming },
    ];
    views[0].threshold = 2;
    let err = check_tree(&informee_tree(&views, &[p("alice")], LT), &topo(), 7).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree, "got: {}", err.detail);
    assert!(err.detail.contains("twice"), "got: {}", err.detail);
}

/// A ledger time for a request built by hand (the ledger time design, L2). The mediator
/// checks no time, and a test that runs the recipient tolerance check says so.
const LT: i64 = 1_764_000_000_000_000;

/// The ledger time design, L2. A transaction tree's root hash covers its ledger time, so
/// a tree that changes the time, or drops it and so asks for the reassignment form,
/// computes another root and is malformed. The control: a reassignment-form root under
/// a tree with no time passes the root check.
#[test]
fn a_tree_whose_ledger_time_is_not_the_one_its_root_covers_is_rejected() {
    let tree = informee_tree(&tree_views(), &[p("alice")], LT);
    for ledger_time in [Some(LT + 1), None] {
        let changed = altcanton_validation::informee::InformeeTree { ledger_time, ..tree.clone() };
        let err = check_tree(&changed, &topo(), 7).unwrap_err();
        assert_eq!(err.code, ReasonCode::MalformedTree, "{ledger_time:?}");
        assert!(err.detail.contains("computes"), "{ledger_time:?}: {}", err.detail);
    }
    let reassignment = altcanton_validation::informee::InformeeTree {
        ledger_time: None,
        root_hash: altcanton_validation::reassignment_root_hash_from_parts(
            &tree.root_view_hashes, tree.submitters_hash),
        ..tree
    };
    assert_eq!(check_tree(&reassignment, &topo(), 7), Ok(()));
}
