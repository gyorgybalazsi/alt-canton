//! §9's check 1: the spine as an inclusion proof.

use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_validation::hash::{view_hash, Hash};
use altcanton_validation::spine::{check_inclusion, envelope_for, InclusionError};
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee,
    Role, Subview, View};
use std::collections::BTreeSet;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }
fn parties(names: &[&str]) -> BTreeSet<PartyId> { names.iter().map(|n| p(n)).collect() }

fn create(id: &str) -> CoreKind {
    CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("alice")), observers: vec![], arguments: fm!{"n" => 1i64},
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

fn leaf(s: u8, id: &str, informee: &str) -> View {
    View {
        core: vec![CoreAction { node_seed: seed(s), parent: None, kind: create(id) }],
        inputs: vec![],
        informees: vec![Informee { party: p(informee), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![],
    }
}

/// One root view for alice, holding two subviews: bob's and carol's. Two
/// branches under one parent is the shape §16's sibling-authority test needs.
fn root_view() -> View {
    View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![
            Subview { anchor: Anchor { core_index: 0, position: 0 },
                      view: leaf(2, "c0", "bob") },
            Subview { anchor: Anchor { core_index: 0, position: 1 },
                      view: leaf(3, "c1", "bob") },
        ],
    }
}

/// A three-level chain: alice's root holds a middle view carol is the sole
/// informee of, which holds bob's leaf. `envelope_for` on this with parties
/// {bob} gives bob's leaf a spine of length two — the root step first, the
/// middle step second (§6.5's root-first order) — which is the shortest chain
/// that can catch a walk running in the wrong direction.
fn middle_view() -> View {
    View {
        core: vec![CoreAction { node_seed: seed(4), parent: None, kind: exercise("m") }],
        inputs: vec![],
        informees: vec![Informee { party: p("carol"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![
            Subview { anchor: Anchor { core_index: 0, position: 0 },
                      view: leaf(5, "c2", "bob") },
        ],
    }
}

fn deep_root_view() -> View {
    View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![
            Subview { anchor: Anchor { core_index: 0, position: 0 }, view: middle_view() },
        ],
    }
}

fn subs() -> Vec<PartyId> { vec![p("alice")] }

#[test]
fn an_envelope_of_one_root_view_verifies() {
    let env = envelope_for(&[root_view()], &subs(), LT, &parties(&["alice"]));
    assert_eq!(env.tops.len(), 1);
    assert_eq!(check_inclusion(&env), Ok(()));
}

/// A recipient whose party is an informee of the root view receives it whole,
/// so its spine is empty and its own hash is a root view hash.
#[test]
fn a_top_view_that_is_a_root_view_carries_an_empty_spine() {
    let env = envelope_for(&[root_view()], &subs(), LT, &parties(&["alice"]));
    assert!(env.tops[0].spine.is_empty());
    assert_eq!(env.root_view_hashes, vec![view_hash(&root_view())]);
}

/// §16: an envelope holding two maximal views on different branches carries a
/// spine each, and both verify.
#[test]
fn two_maximal_views_on_different_branches_each_verify() {
    let env = envelope_for(&[root_view()], &subs(), LT, &parties(&["bob"]));
    assert_eq!(env.tops.len(), 2);
    assert_eq!(env.tops[0].spine.len(), 1);
    assert_eq!(env.tops[1].spine.len(), 1);
    assert_eq!(check_inclusion(&env), Ok(()));
}

/// §16: a view whose hash is absent from its parent step's subview hashes.
#[test]
fn a_view_absent_from_its_parents_subview_hashes_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), LT, &parties(&["bob"]));
    env.tops[0].view.core[0].node_seed = seed(9);
    assert_eq!(check_inclusion(&env), Err(InclusionError::NotInParent { top: 0, step: 0 }));
}

/// §16: an ancestor step whose field hashes do not recompute to the hash the
/// step below expects. Editing the step's informee hash changes what the step
/// recomputes to, so the walk lands nowhere.
#[test]
fn an_ancestor_step_that_does_not_recompute_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), LT, &parties(&["bob"]));
    env.tops[0].spine[0].fields.informees = Hash([0u8; 32]);
    assert_eq!(check_inclusion(&env), Err(InclusionError::RootViewNotListed { top: 0 }));
}

#[test]
fn a_root_view_hash_missing_from_the_list_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), LT, &parties(&["alice"]));
    env.root_view_hashes = vec![Hash([0u8; 32])];
    // The list drives the root hash too, so recompute it to isolate this fault.
    env.root_hash = altcanton_validation::hash::root_hash(&env.root_view_hashes, &env.submitters, LT);
    assert_eq!(check_inclusion(&env), Err(InclusionError::RootViewNotListed { top: 0 }));
}

#[test]
fn a_declared_root_hash_that_does_not_match_its_list_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), LT, &parties(&["alice"]));
    env.root_hash = Hash([0u8; 32]);
    assert!(matches!(check_inclusion(&env), Err(InclusionError::RootHashMismatch { .. })));
}

/// Finding 1's guard, from the recipient's side. A submitter that tells this
/// recipient a different submitter list fails the root hash, which is what makes
/// §9's checks 5 and 6 safe to run against it.
///
/// This test owns "`check_inclusion` consults the root hash comparison at all"
/// (its sabotage 3 twin, `a_declared_root_hash_that_does_not_match_its_list_is_rejected`,
/// proves that on its own). It borrows "`root_hash` actually depends on its
/// submitters argument" from `hash.rs`'s `the_root_hash_covers_the_submitters` —
/// that is a lower-layer property this test builds on, not a sibling test's
/// field, so it is not the coupling Task 3's lesson warned against.
#[test]
fn an_edited_submitter_list_fails_the_root_hash() {
    let mut env = envelope_for(&[root_view()], &subs(), LT, &parties(&["alice"]));
    env.submitters = vec![p("mallory")];
    assert!(matches!(check_inclusion(&env), Err(InclusionError::RootHashMismatch { .. })));
}

/// §6.5's addressing: a participant receives the maximal views its parties are
/// informees of, and no view above them.
#[test]
fn a_recipient_receives_the_maximal_views_its_parties_are_informees_of() {
    let env = envelope_for(&[root_view()], &subs(), LT, &parties(&["carol"]));
    assert!(env.tops.is_empty());
    // The root hash still describes the whole transaction, so a recipient that
    // received nothing can still say which transaction it received nothing of.
    assert_eq!(env.root_view_hashes.len(), 1);
}

/// A subview travels inside its top view, so it is never a top of its own.
#[test]
fn a_view_selected_as_a_top_does_not_repeat_its_subviews_as_tops() {
    let env = envelope_for(&[root_view()], &subs(), LT, &parties(&["alice", "bob"]));
    assert_eq!(env.tops.len(), 1);
    assert_eq!(env.tops[0].view.subviews.len(), 2);
}

/// Ruling 10: a one-step spine cannot catch a walk that runs in the wrong
/// direction, because reversing a list of length one leaves it unchanged. This
/// pins the spine's length explicitly, so the fixture can't silently degrade to
/// one step if an informee set is edited later.
#[test]
fn a_view_two_levels_below_the_root_verifies_through_a_two_step_spine() {
    let env = envelope_for(&[deep_root_view()], &subs(), LT, &parties(&["bob"]));
    assert_eq!(env.tops.len(), 1);
    assert_eq!(env.tops[0].spine.len(), 2);
    assert_eq!(check_inclusion(&env), Ok(()));
}

/// Ruling 10: tampering the outer (root) step of a two-step spine. Its
/// recompute is checked last, straight against the root view hashes, with no
/// further step above it — so a bad recompute here surfaces as
/// `RootViewNotListed`, the same variant the one-step case
/// (`an_ancestor_step_that_does_not_recompute_is_rejected`) already reaches.
#[test]
fn tampering_the_outer_step_of_a_two_step_spine_is_rejected() {
    let mut env = envelope_for(&[deep_root_view()], &subs(), LT, &parties(&["bob"]));
    env.tops[0].spine[0].fields.informees = Hash([0u8; 32]);
    assert_eq!(check_inclusion(&env), Err(InclusionError::RootViewNotListed { top: 0 }));
}

/// Ruling 10: tampering the inner (middle) step of a two-step spine. Its
/// recompute is checked against the *outer* step's subview hashes, one level
/// out — not against the root view hashes — so a bad recompute here surfaces as
/// `NotInParent` at the outer step, not `RootViewNotListed`. This is the
/// discriminator that only a spine of length two can exercise: the outer and
/// inner tampers reach different variants, which is what a wrong-direction walk
/// would confuse.
///
/// This test is not itself sabotage 5's canary for a reversed walk. Under a
/// reversed walk it fails too, at the outer step, landing on `RootViewNotListed`
/// by coincidence with the wrong error site — the positive
/// `a_view_two_levels_below_the_root_verifies_through_a_two_step_spine` carries
/// that role.
#[test]
fn tampering_the_inner_step_of_a_two_step_spine_is_rejected() {
    let mut env = envelope_for(&[deep_root_view()], &subs(), LT, &parties(&["bob"]));
    env.tops[0].spine[1].fields.informees = Hash([0u8; 32]);
    assert_eq!(check_inclusion(&env), Err(InclusionError::NotInParent { top: 0, step: 0 }));
}

/// A ledger time for a request built by hand (the ledger time design, L2).
const LT: i64 = 1_764_000_000_000_000;
