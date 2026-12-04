//! §9's check 6, both polarities, and §18.3's set identity.
//!
//! Check 6 follows Canton's one-level authorization rule since 2026-11-30: an
//! exercise's consequences are authorized by its target's signatories and its
//! actors only. The tests marked **Canton's rule** are the ones the old,
//! cumulative check accepted.

use altcanton_model::transaction::{Action, Create, Exercise, Fetch};
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_testkit::FakeStore;
use altcanton_validation::grounding::{check_envelope_grounding, required_authorizers,
    scope_increment};
use altcanton_validation::projection::{index_local_stakeholders, LocalIndex};
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::spine::{check_inclusion, envelope_for};
use altcanton_validation::store::{ContractInfo, LedgerStore, StoreError};
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee,
    InputContract, Role, Subview, View};
use std::collections::BTreeSet;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }
fn set(names: &[&str]) -> BTreeSet<PartyId> { names.iter().map(|n| p(n)).collect() }

/// A store that fails every lookup. Same shape as `view_checks.rs`'s own, and
/// the only way to reach check 6's store-failure arm: `FakeStore` answers a
/// contract it has never heard of rather than erroring.
struct FailingStore;

impl LedgerStore for FailingStore {
    fn contract_info(&self, _id: &ContractId) -> Result<ContractInfo, StoreError> {
        Err(StoreError::Backend("the back was consulted".into()))
    }
}

fn input(id: &str, sig: &str) -> InputContract {
    InputContract { package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: vec![p(sig)], observers: vec![], arguments: fm!{"n" => 1i64},
    }
}

fn ex_kind(target: &str, actor: &str) -> CoreKind {
    CoreKind::Exercise(CoreExercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p(actor)), choice_observers: vec![], argument: fm!{},
        consuming: false,
    })
}

fn create_kind(id: &str, sig: &str) -> CoreKind {
    CoreKind::Create(Create { package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p(sig)), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

/// **Fixture A.** One root view: alice exercises `t`, whose signatory is alice.
/// A create by bob hangs below it as a subview, because bob's role map differs.
/// The exercise's context is {alice}, so bob's create is not authorized. The
/// recipient holds the root view and its subview in full, so it can see that.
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

/// The positive case, and §16 says it is the one that catches a check 6 that is
/// too strict. Bob signs the nested create and bob is not a submitter. Bob
/// signs `t`, so bob is in the context alice's exercise gives its consequences.
///
/// Read `a_nested_create_by_a_non_submitter_is_rejected_when_ungrounded` beside
/// it. The two fixtures differ in one line: who signs `t`.
#[test]
fn a_nested_action_authorized_by_its_parents_target_signatory_is_accepted() {
    let mut roots = nested();
    // Bob signs the target, which puts bob in the consequences' context.
    roots[0].inputs = vec![input("t", "bob")];
    roots[0].informees.push(Informee { party: p("bob"), role: Role::Confirming });
    roots[0].threshold = 2;
    let env = envelope_for(&roots, &[p("alice")], LT, &set(&["alice", "bob"]));
    assert_eq!(check_inclusion(&env), Ok(()));
    assert_eq!(check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new()).expect("the fake store never fails"), Ok(()));
}

/// §16: an action its parent does not authorize. Bob signs the nested create,
/// and bob is neither `t`'s signatory nor the exercise's actor.
#[test]
fn a_nested_create_by_a_non_submitter_is_rejected_when_ungrounded() {
    let env = envelope_for(&nested(), &[p("alice")], LT, &set(&["alice", "bob"]));
    let err = check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// **Canton's rule.** Internal well-authorization is common knowledge, so a
/// recipient checks it for every party, hosted or not. The same fixture, checked
/// by a participant that hosts alice alone, still rejects: it holds the parent
/// and the child, and the edge between them is wrong.
///
/// The old check conceded this, because it asked whether a party was grounded
/// somewhere this participant could see, and a party it did not host was not
/// its business.
#[test]
fn an_unauthorized_edge_is_rejected_even_for_a_party_this_participant_does_not_host() {
    let env = envelope_for(&nested(), &[p("alice")], LT, &set(&["alice"]));
    let err = check_envelope_grounding(&env, &set(&["alice"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// **Canton's rule.** A submitter authorizes the root actions and nothing
/// below them. Bob submits beside alice, and bob's authority still does not
/// reach the create under alice's exercise. The old check grounded a submitter
/// at any depth.
#[test]
fn a_submitters_authority_does_not_reach_a_nested_action() {
    let env = envelope_for(&nested(), &[p("alice"), p("bob")], LT, &set(&["alice", "bob"]));
    let err = check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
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
    let err = check_envelope_grounding(&env, &set(&["bob"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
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
    assert_eq!(check_envelope_grounding(&env, &set(&["carol"]), &FakeStore::new())
        .expect("the fake store never fails"), Ok(()));
}

/// **Fixture B.** One view whose core holds two actions: alice's exercise on
/// `t`, and bob's create folded under it. The fold means bob's grounding witness
/// is inside the same core, which is the intra-core half §6.3's eighth item
/// carries.
fn folded() -> Vec<View> {
    vec![View {
        core: vec![
            CoreAction { node_seed: seed(1), parent: None, kind: ex_kind("t", "bob") },
            CoreAction { node_seed: seed(2), parent: Some(Anchor { core_index: 0, position: 0 }),
                kind: create_kind("c0", "carol") },
        ],
        inputs: vec![input("t", "carol")],
        informees: vec![
            Informee { party: p("bob"), role: Role::Confirming },
            Informee { party: p("carol"), role: Role::Confirming },
        ],
        threshold: 2,
        subviews: vec![],
    }]
}

/// Carol signs the folded create. Carol is not a submitter. Carol confirms the
/// exercise above it, because carol signs its target — and that exercise is a
/// strict action-ancestor **inside the same core**. §9: "An ancestor folded into
/// `v`'s own core counts."
#[test]
fn a_witness_folded_into_the_same_core_grounds_the_action_below_it() {
    let env = envelope_for(&folded(), &[p("bob")], LT, &set(&["bob", "carol"]));
    assert_eq!(check_envelope_grounding(&env, &set(&["bob", "carol"]), &FakeStore::new()).expect("the fake store never fails"), Ok(()));
}

/// The same fixture with the target's signatory changed, so carol is not in
/// the exercise's context. The intra-core witness disappears and the check
/// rejects. Without this test the arm above passes for the wrong reason.
#[test]
fn a_core_whose_ancestor_does_not_confirm_the_party_below_it_is_rejected() {
    let mut roots = folded();
    roots[0].inputs = vec![input("t", "dave")];
    let env = envelope_for(&roots, &[p("bob")], LT, &set(&["bob", "carol"]));
    let err = check_envelope_grounding(&env, &set(&["bob", "carol"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// **Canton's rule, inside one core.** Three folded actions: bob exercises
/// `t` (signed by dave), and inside it exercises `u` (signed by carol), and
/// inside that the create is signed by `signer`. The create's context is `u`'s
/// signatory and the inner actor, {carol, bob}. Dave signed the grandparent's
/// target, so the old check, which grounded against any ancestor, accepted him.
fn three_deep(signer: &str) -> Vec<View> {
    vec![View {
        core: vec![
            CoreAction { node_seed: seed(1), parent: None, kind: ex_kind("t", "bob") },
            CoreAction { node_seed: seed(2), parent: Some(Anchor { core_index: 0, position: 0 }),
                kind: ex_kind("u", "bob") },
            CoreAction { node_seed: seed(3), parent: Some(Anchor { core_index: 1, position: 0 }),
                kind: create_kind("c0", signer) },
        ],
        inputs: vec![input("t", "dave"), input("u", "carol")],
        informees: vec![
            Informee { party: p("bob"), role: Role::Confirming },
            Informee { party: p("carol"), role: Role::Confirming },
            Informee { party: p("dave"), role: Role::Confirming },
        ],
        threshold: 3,
        subviews: vec![],
    }]
}

#[test]
fn a_grandparents_target_signatory_does_not_authorize_a_grandchild() {
    let env = envelope_for(&three_deep("dave"), &[p("bob")], LT, &set(&["bob", "carol", "dave"]));
    let err = check_envelope_grounding(&env, &set(&["bob", "carol", "dave"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
    assert!(err.detail.contains("dave"), "{}", err.detail);
    // The control: the parent's own target signatory authorizes the create.
    let env = envelope_for(&three_deep("carol"), &[p("bob")], LT, &set(&["bob", "carol", "dave"]));
    assert_eq!(check_envelope_grounding(&env, &set(&["bob", "carol", "dave"]), &FakeStore::new())
        .expect("the fake store never fails"), Ok(()));
}

/// §16: a view that is not an ancestor must not ground a party. Two disjoint
/// root views reach this participant as two tops. The first holds bob's
/// ungrounded create in its subview; the second is a bare exercise that
/// confirms bob but is not the first's ancestor.
///
/// **This is the sibling-authority attack.** Each edge is judged against its
/// own parent, so a sibling is never a candidate. The day somebody judges an
/// action against every view the recipient holds, this test is what reddens.
#[test]
fn a_sibling_branch_does_not_ground_a_party() {
    let mut roots = nested();
    roots.push(View {
        core: vec![CoreAction { node_seed: seed(5), parent: None, kind: ex_kind("u", "alice") }],
        inputs: vec![input("u", "alice")],
        informees: vec![
            Informee { party: p("alice"), role: Role::Confirming },
            Informee { party: p("bob"), role: Role::Confirming },
        ],
        threshold: 2,
        subviews: vec![],
    });
    let env = envelope_for(&roots, &[p("alice")], LT, &set(&["alice", "bob"]));
    let err = check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// §16 and §18.3: the identity the whole argument stands on. An exercise's
/// scope increment equals its own view's confirming parties. **The test asserts
/// the two sets and not an outcome**, so it turns red when somebody edits §6.2
/// or `authorize`'s `child_scope` in `authorization.rs`.
#[test]
fn an_exercises_scope_increment_equals_its_views_confirming_parties() {
    let roots = folded();
    let v = &roots[0];
    let mut index = altcanton_validation::view::ContractIndex::new();
    for c in v.inputs_deep() { index.insert(c); }
    let subtree = v.subtree().unwrap();
    let locals = index_local_stakeholders(&altcanton_model::transaction::Transaction {
        seed: Seed::ZERO, submitters: Vec::new(), roots: vec![subtree] });

    let exercise = v.core[0].kind.as_bare_action();
    let increment: BTreeSet<PartyId> =
        scope_increment(&exercise, &index, &locals).unwrap().into_iter().collect();
    let confirming: BTreeSet<PartyId> = v.informees.iter()
        .filter(|i| i.role == Role::Confirming).map(|i| i.party.clone()).collect();
    assert_eq!(increment, confirming);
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
        consuming: false, consequences: vec![] });
    assert_eq!(required_authorizers(&ex), vec![p("bob")]);
}

/// The third of `required_authorizers`' three arms. A create's authority comes
/// from its own signatories — the only field it has to ask from.
#[test]
fn required_authorizers_of_a_create_are_its_signatories() {
    let create = Action::Create(Create { package: altcanton_model::PackageId([7; 32]),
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
    let fetch = Action::Fetch(Fetch { target: ContractId("t".into()), actors: NonEmpty::one(p("bob")) });
    assert_eq!(required_authorizers(&fetch), vec![p("bob")]);
}

/// `scope_increment`'s non-exercise arms. Neither a create nor a fetch
/// descends into consequences — a fetch has none, and a create's own act of
/// creation is not itself entered by descending into anything — so neither
/// widens the authorization scope the way an exercise's target signatories
/// do, and the increment is the empty vector §18.3 gives both.
#[test]
fn a_creates_scope_increment_is_empty() {
    let create = Action::Create(Create { package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("alice")), observers: vec![], arguments: fm!{} });
    let locals: LocalIndex = LocalIndex::new();
    assert_eq!(scope_increment(&create, &FakeStore::new(), &locals).unwrap(), Vec::<PartyId>::new());
}

#[test]
fn a_fetchs_scope_increment_is_empty() {
    let fetch = Action::Fetch(Fetch { target: ContractId("t".into()), actors: NonEmpty::one(p("alice")) });
    let locals: LocalIndex = LocalIndex::new();
    assert_eq!(scope_increment(&fetch, &FakeStore::new(), &locals).unwrap(), Vec::<PartyId>::new());
}

// ---- the two arms nothing above reaches ----

/// Check 6's store-failure arm. Grounding core action 1 needs core action 0's
/// confirmers, and those need the target's signatories. Emptying the view's
/// inputs sends that lookup past the layered front to the participant's own
/// store, and this store fails.
///
/// **The top is the root on purpose.** A root top's own action is check 5's,
/// so the first thing this check reads is core action 0's context, and that
/// is the lookup that fails. The detail assertion guards the reason.
#[test]
fn a_store_failure_while_walking_an_ancestor_is_a_store_error_and_not_a_grounding() {
    let mut roots = folded();
    roots[0].inputs = vec![];
    let env = envelope_for(&roots, &[p("bob")], LT, &set(&["bob", "carol"]));
    let err = check_envelope_grounding(&env, &set(&["bob", "carol"]), &FailingStore)
        .expect_err("a broken store must not be reported as a view rejection");
    assert!(matches!(err, StoreError::Backend(ref m) if m == "the back was consulted"));
}

/// Check 6 reads attacker-influenced data, so a view that does not reassemble
/// must reject rather than panic. §9's check 3 rejects that view first when the
/// eight checks run in order, and nothing enforces the order — this pins what
/// check 6 does when a caller reaches it without check 3.
///
/// The code is §7.2's `Reassembly` row (decision 2), not `Conformance`: a view
/// that fails to reassemble here is a structural fault of its own, not check
/// 3's fault under a borrowed code.
#[test]
fn a_view_that_does_not_reassemble_is_rejected_rather_than_panicking() {
    let mut roots = nested();
    // The only core action now hangs from itself, so nothing is topmost.
    roots[0].core[0].parent = Some(Anchor { core_index: 0, position: 0 });
    let env = envelope_for(&roots, &[p("alice")], LT, &set(&["alice", "bob"]));
    let err = check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Reassembly);
}

/// A ledger time for a request built by hand (the ledger time design, L2).
const LT: i64 = 1_764_000_000_000_000;
