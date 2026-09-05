//! §9's check 6, both polarities, and §18.3's set identity.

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
    InputContract {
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
    CoreKind::Create(Create {
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p(sig)), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

/// **Fixture A.** One root view: alice exercises `t`, whose signatory is alice.
/// A create by bob hangs below it as a subview, because bob's role map differs.
/// Bob is a confirming informee of the subview and of nothing above it, so bob
/// is grounded only by the ancestor view — which the recipient holds in full.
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
/// too strict. Bob signs the nested create and bob is not a submitter. Bob is
/// grounded because the ancestor view confirms bob, and this recipient holds
/// that view in full.
///
/// Read `a_nested_create_by_a_non_submitter_is_rejected_when_ungrounded` beside
/// it. The two fixtures differ in one line: whether the ancestor view lists bob
/// as a confirming informee.
#[test]
fn a_nested_action_grounded_by_its_ancestor_view_is_accepted() {
    let mut roots = nested();
    // Alice's exercise confirms alice and bob, which is what grounds bob below.
    roots[0].informees.push(Informee { party: p("bob"), role: Role::Confirming });
    roots[0].threshold = 2;
    let env = envelope_for(&roots, &[p("alice")], &set(&["alice", "bob"]));
    assert_eq!(check_inclusion(&env), Ok(()));
    assert_eq!(check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new()).expect("the fake store never fails"), Ok(()));
}

/// §16: a party ungrounded at the view it is asked to confirm. Bob signs the
/// nested create, bob is not a submitter, and no ancestor this participant holds
/// confirms bob.
#[test]
fn a_nested_create_by_a_non_submitter_is_rejected_when_ungrounded() {
    let env = envelope_for(&nested(), &[p("alice")], &set(&["alice", "bob"]));
    let err = check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// The concession Finding 3 names, in the direction that must pass. The same
/// ungrounded fixture, checked by a participant that does not host bob. Nothing
/// here can see bob's grounding view and nothing here votes for bob.
#[test]
fn an_ungrounded_party_this_participant_does_not_host_is_conceded() {
    let env = envelope_for(&nested(), &[p("alice")], &set(&["alice"]));
    assert_eq!(check_envelope_grounding(&env, &set(&["alice"]), &FakeStore::new()).expect("the fake store never fails"), Ok(()));
}

/// A submitter needs no ancestor at all. This is check 5's base case, seen from
/// check 6's side.
#[test]
fn a_required_authorizer_that_is_a_submitter_is_grounded() {
    let env = envelope_for(&nested(), &[p("alice"), p("bob")], &set(&["alice", "bob"]));
    assert_eq!(check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new()).expect("the fake store never fails"), Ok(()));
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
    let env = envelope_for(&folded(), &[p("bob")], &set(&["bob", "carol"]));
    assert_eq!(check_envelope_grounding(&env, &set(&["bob", "carol"]), &FakeStore::new()).expect("the fake store never fails"), Ok(()));
}

/// The same fixture with the target's signatory changed, so carol confirms
/// nothing above the create. The intra-core witness disappears and the check
/// rejects. Without this test the arm above passes for the wrong reason.
#[test]
fn a_core_whose_ancestor_does_not_confirm_the_party_below_it_is_rejected() {
    let mut roots = folded();
    roots[0].inputs = vec![input("t", "dave")];
    let env = envelope_for(&roots, &[p("bob")], &set(&["bob", "carol"]));
    let err = check_envelope_grounding(&env, &set(&["bob", "carol"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// §16: a view that is not an ancestor must not ground a party. Two disjoint
/// root views reach this participant as two tops. The first holds bob's
/// ungrounded create in its subview; the second is a bare exercise that
/// confirms bob but is not the first's ancestor.
///
/// **This is the sibling-authority attack.** The implementation carries a held
/// ancestor chain rather than searching every view the recipient holds, so a
/// sibling is never a candidate. The day somebody replaces the chain with a
/// search, this test is what reddens.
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
    let env = envelope_for(&roots, &[p("alice")], &set(&["alice", "bob"]));
    let err = check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// §16 and §18.3: the identity the whole argument stands on. An exercise's
/// scope increment equals its own view's confirming parties. **The test asserts
/// the two sets and not an outcome**, so it turns red when somebody edits §6.2
/// or `authorization.rs:50`.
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
    let create = Action::Create(Create {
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
    let create = Action::Create(Create {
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
/// **Bob is the submitter here on purpose.** The loop judges core action 0
/// before it ever walks core action 1's parents, so an ungrounded bob would
/// return `Grounding` from the wrong line and the test would pass for the wrong
/// reason. The detail assertion is the second guard on that.
#[test]
fn a_store_failure_while_walking_an_ancestor_is_a_store_error_and_not_a_grounding() {
    let mut roots = folded();
    roots[0].inputs = vec![];
    let env = envelope_for(&roots, &[p("bob")], &set(&["bob", "carol"]));
    let err = check_envelope_grounding(&env, &set(&["bob", "carol"]), &FailingStore)
        .expect_err("a broken store must not be reported as a view rejection");
    assert!(matches!(err, StoreError::Backend(ref m) if m == "the back was consulted"));
}

/// Check 6 reads attacker-influenced data, so a view that does not reassemble
/// must reject rather than panic. §9's check 3 rejects that view first when the
/// eight checks run in order, and nothing enforces the order — this pins what
/// check 6 does when a caller reaches it without check 3.
///
/// The code is `Conformance`, which is check 3's, and not one of check 6's own:
/// a view that fails to reassemble is check 3's fault whoever notices it, and
/// §7.2 has no other row for a structural fault.
#[test]
fn a_view_that_does_not_reassemble_is_rejected_rather_than_panicking() {
    let mut roots = nested();
    // The only core action now hangs from itself, so nothing is topmost.
    roots[0].core[0].parent = Some(Anchor { core_index: 0, position: 0 });
    let env = envelope_for(&roots, &[p("alice")], &set(&["alice", "bob"]));
    let err = check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new())
        .expect("the fake store never fails")
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Conformance);
}
