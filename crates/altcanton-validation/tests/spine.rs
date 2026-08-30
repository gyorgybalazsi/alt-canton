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
    CoreKind::Create(Create {
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("alice")), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

fn exercise(target: &str) -> CoreKind {
    CoreKind::Exercise(CoreExercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
        consuming: false,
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

fn subs() -> Vec<PartyId> { vec![p("alice")] }

#[test]
fn an_envelope_of_one_root_view_verifies() {
    let env = envelope_for(&[root_view()], &subs(), &parties(&["alice"]));
    assert_eq!(env.tops.len(), 1);
    assert_eq!(check_inclusion(&env), Ok(()));
}

/// A recipient whose party is an informee of the root view receives it whole,
/// so its spine is empty and its own hash is a root view hash.
#[test]
fn a_top_view_that_is_a_root_view_carries_an_empty_spine() {
    let env = envelope_for(&[root_view()], &subs(), &parties(&["alice"]));
    assert!(env.tops[0].spine.is_empty());
    assert_eq!(env.root_view_hashes, vec![view_hash(&root_view())]);
}

/// §16: an envelope holding two maximal views on different branches carries a
/// spine each, and both verify.
#[test]
fn two_maximal_views_on_different_branches_each_verify() {
    let env = envelope_for(&[root_view()], &subs(), &parties(&["bob"]));
    assert_eq!(env.tops.len(), 2);
    assert_eq!(env.tops[0].spine.len(), 1);
    assert_eq!(env.tops[1].spine.len(), 1);
    assert_eq!(check_inclusion(&env), Ok(()));
}

/// §16: a view whose hash is absent from its parent step's subview hashes.
#[test]
fn a_view_absent_from_its_parents_subview_hashes_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), &parties(&["bob"]));
    env.tops[0].view.core[0].node_seed = seed(9);
    assert_eq!(check_inclusion(&env), Err(InclusionError::NotInParent { top: 0, step: 0 }));
}

/// §16: an ancestor step whose field hashes do not recompute to the hash the
/// step below expects. Editing the step's informee hash changes what the step
/// recomputes to, so the walk lands nowhere.
#[test]
fn an_ancestor_step_that_does_not_recompute_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), &parties(&["bob"]));
    env.tops[0].spine[0].fields.informees = Hash([0u8; 32]);
    assert_eq!(check_inclusion(&env), Err(InclusionError::RootViewNotListed { top: 0 }));
}

#[test]
fn a_root_view_hash_missing_from_the_list_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), &parties(&["alice"]));
    env.root_view_hashes = vec![Hash([0u8; 32])];
    // The list drives the root hash too, so recompute it to isolate this fault.
    env.root_hash = altcanton_validation::hash::root_hash(&env.root_view_hashes, &env.submitters);
    assert_eq!(check_inclusion(&env), Err(InclusionError::RootViewNotListed { top: 0 }));
}

#[test]
fn a_declared_root_hash_that_does_not_match_its_list_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), &parties(&["alice"]));
    env.root_hash = Hash([0u8; 32]);
    assert!(matches!(check_inclusion(&env), Err(InclusionError::RootHashMismatch { .. })));
}

/// Finding 1's guard, from the recipient's side. A submitter that tells this
/// recipient a different submitter list fails the root hash, which is what makes
/// §9's checks 5 and 6 safe to run against it.
#[test]
fn an_edited_submitter_list_fails_the_root_hash() {
    let mut env = envelope_for(&[root_view()], &subs(), &parties(&["alice"]));
    env.submitters = vec![p("mallory")];
    assert!(matches!(check_inclusion(&env), Err(InclusionError::RootHashMismatch { .. })));
}

/// §6.5's addressing: a participant receives the maximal views its parties are
/// informees of, and no view above them.
#[test]
fn a_recipient_receives_the_maximal_views_its_parties_are_informees_of() {
    let env = envelope_for(&[root_view()], &subs(), &parties(&["carol"]));
    assert!(env.tops.is_empty());
    // The root hash still describes the whole transaction, so a recipient that
    // received nothing can still say which transaction it received nothing of.
    assert_eq!(env.root_view_hashes.len(), 1);
}

/// A subview travels inside its top view, so it is never a top of its own.
#[test]
fn a_view_selected_as_a_top_does_not_repeat_its_subviews_as_tops() {
    let env = envelope_for(&[root_view()], &subs(), &parties(&["alice", "bob"]));
    assert_eq!(env.tops.len(), 1);
    assert_eq!(env.tops[0].view.subviews.len(), 2);
}
