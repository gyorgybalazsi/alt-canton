//! §9's check 6, Canton's gap rule, both polarities.
//!
//! Until 2026-12-04 this file also drove check 6's internal half: every
//! parent-child edge of a top's subtree judged by Canton's one-level rule. That
//! half is gone, because conformance re-runs the subtree with the interpreter's
//! own authorization checks and rejects the same edges first. Its cases are
//! now `altcanton-execution/tests/authorization_as_it_goes.rs`'s and
//! `altcanton-participant/tests/confirm.rs`'s: a nested create or exercise
//! without its parent's authority, a submitter's authority not reaching a
//! nested action, a grandparent's context not reaching a grandchild, and a
//! party this participant does not host. The positive case, a nested action
//! authorized by its parent's target signatory who is no actor, is
//! `altcanton-execution/tests/cross_package.rs`'s
//! `a_package_exercises_another_packages_choice`: acme signs the target, alice
//! controls `Transfer`, and its body creates a contract acme signs.

use altcanton_model::transaction::{Action, Create, Exercise, Fetch};
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_validation::grounding::{check_envelope_grounding, required_authorizers};
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::spine::envelope_for;
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee,
    InputContract, Role, Subview, View};
use std::collections::BTreeSet;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }
fn set(names: &[&str]) -> BTreeSet<PartyId> { names.iter().map(|n| p(n)).collect() }

fn input(id: &str, sig: &str) -> InputContract {
    InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: vec![p(sig)], observers: vec![], arguments: fm!{"n" => 1i64},
    }
}

fn ex_kind(target: &str, actor: &str) -> CoreKind {
    CoreKind::Exercise(CoreExercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p(actor)), choice_observers: vec![], argument: fm!{},
        consuming: false,
        interface: None,
    })
}

fn create_kind(id: &str, sig: &str) -> CoreKind {
    CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p(sig)), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

/// One root view: alice exercises `t`, whose signatory is alice. A create by
/// bob hangs below it as a subview, because bob's role map differs. A
/// participant sent the subview without its parent holds a top below the root.
fn nested() -> Vec<View> {
    vec![View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: ex_kind("t", "alice") }],
        inputs: vec![input("t", "alice")],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction { node_seed: seed(2), parent: None,
                    kind: create_kind("c0", "bob") }],
                inputs: vec![],
                informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                threshold: 1,
                subviews: vec![],
            },
        }],
    }]
}

/// **Canton's gap rule.** A participant that hosts bob, and was sent the
/// subview but not its parent, rejects bob's create. Had bob been in the
/// parent's context, bob would confirm the parent and this participant would
/// hold it. Canton's `checkAuthorizersAreNotHosted` is the same rule.
#[test]
fn a_top_below_the_root_whose_authorizer_is_hosted_here_is_rejected() {
    let env = envelope_for(&nested(), &[p("alice")], LT, &set(&["bob"]));
    assert_eq!(env.tops.len(), 1);
    assert!(!env.tops[0].spine.is_empty(), "the fixture's top must sit below the root");
    let err = check_envelope_grounding(&env, &set(&["bob"])).unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// The control for the gap rule. Carol observes bob's create and is sent the
/// same subview without its parent. Carol is not a required authorizer, and
/// bob is not hosted here, so this participant has nothing to judge: bob's
/// own participant runs the rule above for bob.
#[test]
fn a_top_below_the_root_whose_authorizers_are_hosted_elsewhere_is_conceded() {
    let mut roots = nested();
    let sub = &mut roots[0].subviews[0].view;
    if let CoreKind::Create(c) = &mut sub.core[0].kind { c.observers = vec![p("carol")]; }
    sub.informees.push(Informee { party: p("carol"), role: Role::Plain });
    let env = envelope_for(&roots, &[p("alice")], LT, &set(&["carol"]));
    assert_eq!(env.tops.len(), 1);
    assert!(!env.tops[0].spine.is_empty(), "the fixture's top must sit below the root");
    assert_eq!(check_envelope_grounding(&env, &set(&["carol"])), Ok(()));
}

/// §9: check 6 quantifies over required authorizers and not over confirming
/// parties. An exercise requires its actors, and its target's signatories
/// confirm without being required. A check over confirming parties would demand
/// authority the model never asks for.
#[test]
fn required_authorizers_are_the_actors_and_not_the_target_signatories() {
    let ex = Action::Exercise(Exercise {
        target: ContractId("t".into()), choice: "Do".into(),
        actors: NonEmpty::one(p("bob")), choice_observers: vec![], argument: fm!{},
        consuming: false, consequences: vec![], interface: None });
    assert_eq!(required_authorizers(&ex), vec![p("bob")]);
}

/// The third of `required_authorizers`' three arms. A create's authority comes
/// from its own signatories — the only field it has to ask from.
#[test]
fn required_authorizers_of_a_create_are_its_signatories() {
    let create = Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("alice")), observers: vec![], arguments: fm!{} });
    assert_eq!(required_authorizers(&create), vec![p("alice")]);
}

/// The last of `required_authorizers`' three arms, alongside the exercise case
/// above: a fetch's authority is its actors, and (like an exercise) never the
/// target's signatories — a check over confirming parties would ask for
/// authority the model never requires here either.
#[test]
fn required_authorizers_of_a_fetch_are_its_actors() {
    let fetch = Action::Fetch(Fetch { target: ContractId("t".into()), actors: NonEmpty::one(p("bob")), interface: None });
    assert_eq!(required_authorizers(&fetch), vec![p("bob")]);
}

// ---- the arm nothing above reaches ----

/// Check 6 reads attacker-influenced data, so a top below the root that does not
/// reassemble must reject rather than panic. §9's check 3 rejects that view first
/// when the eight checks run in order, and nothing enforces the order — this pins
/// what check 6 does when a caller reaches it without check 3.
///
/// The code is §7.2's `Reassembly` row (decision 2), not `Conformance`: a view
/// that fails to reassemble here is a structural fault of its own, not check
/// 3's fault under a borrowed code.
#[test]
fn a_view_that_does_not_reassemble_is_rejected_rather_than_panicking() {
    let mut roots = nested();
    // The subview's only core action now hangs from itself, so nothing is topmost.
    roots[0].subviews[0].view.core[0].parent = Some(Anchor { core_index: 0, position: 0 });
    let env = envelope_for(&roots, &[p("alice")], LT, &set(&["bob"]));
    assert!(!env.tops[0].spine.is_empty(), "the fixture's top must sit below the root");
    let err = check_envelope_grounding(&env, &set(&["bob"])).unwrap_err();
    assert_eq!(err.code, ReasonCode::Reassembly);
}

/// A root top passes: its own action is check 5's, against the submitters.
/// Bob's create below alice's exercise is unauthorized, and this check does not
/// say so: conformance does.
#[test]
fn a_root_top_is_check_fives_and_passes_here() {
    let env = envelope_for(&nested(), &[p("alice")], LT, &set(&["alice", "bob"]));
    assert!(env.tops[0].spine.is_empty());
    assert_eq!(check_envelope_grounding(&env, &set(&["alice", "bob"])), Ok(()));
}

/// A ledger time of no zero byte, which the root hash covers.
const LT: i64 = 1_764_000_000_000_000;
