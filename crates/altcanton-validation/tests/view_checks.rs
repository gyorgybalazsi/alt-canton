//! §9's checks 4, 5 and 7, and the layered store check 7 reads.

use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_testkit::FakeStore;
use altcanton_validation::checks::{check_view_consistency, check_view_informees,
    check_view_root_authorization, LayeredStore};
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::store::{ContractInfo, LedgerStore, StoreError};
use altcanton_validation::view::{Anchor, ContractIndex, CoreAction, CoreExercise, CoreKind,
    Informee, InputContract, Role, View};
use altcanton_validation::{check_consistency_tolerant, check_root_authorization};

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

fn exercise_action(target: &str, actor: &str) -> Action {
    Action::Exercise(Exercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p(actor)), choice_observers: vec![], argument: fm!{},
        consuming: true, consequences: vec![],
        interface: None,
    })
}

fn create_action(id: &str, sig: &str) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p(sig)), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

fn store_with(id: &str, sigs: &[&str]) -> FakeStore {
    let mut s = FakeStore::new();
    s.insert_active(id, sigs, &[]);
    s
}

// ---- check 4 ----

/// §16: a view consuming a contract this participant holds and knows archived.
#[test]
fn a_view_consuming_an_archived_contract_is_rejected_by_check_four() {
    let mut store = store_with("t", &["alice"]);
    store.archive("t");
    let err = check_view_consistency(&exercise_action("t", "alice"), &store)
        .expect("the store answers").unwrap_err();
    assert_eq!(err.code, ReasonCode::Consistency);
}

/// §16: a view consuming a contract this participant does not hold passes by
/// tolerance. This is the vacuous case §9 names, and the test exists so the
/// vacuity is deliberate rather than discovered.
#[test]
fn a_view_consuming_a_contract_this_participant_does_not_hold_passes_check_four() {
    let store = FakeStore::new();
    assert_eq!(check_view_consistency(&exercise_action("t", "alice"), &store)
        .expect("the store answers"), Ok(()));
}

/// The shell transaction carries `Seed::ZERO`, and this is what says the callee
/// never reads it. Without this test the shell is an unexamined assumption.
#[test]
fn check_consistency_tolerant_gives_one_answer_for_two_seeds() {
    let store = store_with("t", &["alice"]);
    let mk = |s: Seed| Transaction {
        seed: s, submitters: vec![p("alice")], roots: vec![exercise_action("t", "alice")] };
    assert_eq!(check_consistency_tolerant(&mk(Seed::ZERO), &store).expect("the store answers"),
               check_consistency_tolerant(&mk(seed(9)), &store).expect("the store answers"));
}

/// The shell hands check 4 an empty submitter list, and this says that is safe.
#[test]
fn check_consistency_tolerant_gives_one_answer_for_two_submitter_lists() {
    let store = store_with("t", &["alice"]);
    let mk = |subs: Vec<PartyId>| Transaction {
        seed: Seed::ZERO, submitters: subs, roots: vec![exercise_action("t", "alice")] };
    assert_eq!(check_consistency_tolerant(&mk(vec![]), &store).expect("the store answers"),
               check_consistency_tolerant(&mk(vec![p("bob")]), &store).expect("the store answers"));
}

// ---- check 5 ----

#[test]
fn a_root_action_whose_actor_is_a_submitter_passes_check_five() {
    assert_eq!(check_view_root_authorization(&exercise_action("t", "alice"), &[p("alice")]), Ok(()));
}

#[test]
fn a_root_action_whose_actor_is_not_a_submitter_is_rejected_by_check_five() {
    let err = check_view_root_authorization(&exercise_action("t", "mallory"), &[p("alice")])
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::RootAuthorization);
}

#[test]
fn check_root_authorization_gives_one_answer_for_two_seeds() {
    let mk = |s: Seed| Transaction {
        seed: s, submitters: vec![p("alice")], roots: vec![exercise_action("t", "alice")] };
    assert_eq!(check_root_authorization(&mk(Seed::ZERO)), check_root_authorization(&mk(seed(9))));
}

// ---- the layered store ----

struct FailingStore;

impl LedgerStore for FailingStore {
    fn contract_info(&self, _id: &ContractId) -> Result<ContractInfo, StoreError> {
        Err(StoreError::Backend("the back was consulted".into()))
    }
}

/// A front hit answers alone. Without this the layering could consult the back
/// on every lookup and nothing would notice while the back happened to work.
#[test]
fn a_front_hit_does_not_consult_the_back() {
    let mut index = ContractIndex::new();
    index.insert(InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId("t".into()), code_ref: CodeRef::new("m", "T"),
        signatories: vec![p("alice")], observers: vec![], arguments: fm!{"n" => 1i64} });
    let layered = LayeredStore { inputs: &index, store: &FailingStore };
    let info = layered.contract_info(&ContractId("t".into())).unwrap();
    assert_eq!(info.signatories, vec![p("alice")]);
}

/// A front miss reports the back's error rather than answering `Unknown`. A
/// fallback here would turn a reported fault into a wrong informee set.
#[test]
fn a_front_miss_propagates_the_backs_error() {
    let index = ContractIndex::new();
    let layered = LayeredStore { inputs: &index, store: &FailingStore };
    assert!(layered.contract_info(&ContractId("t".into())).is_err());
}

// ---- check 7 ----

/// One consuming exercise on `t`, whose signatory is alice and whose actor is
/// bob, with carol as a choice observer. So alice and bob both confirm, and
/// carol is a plain informee — a third party whose *declared role* (not just
/// presence) can be perturbed independently of the confirmer count, which the
/// threshold check reads from the *computed* side alone.
fn one_exercise_view() -> View {
    View {
        core: vec![CoreAction { node_seed: seed(1), parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("t".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("bob")), choice_observers: vec![p("carol")], argument: fm!{},
                consuming: true, interface: None }) }],
        inputs: vec![InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("t".into()), code_ref: CodeRef::new("m", "T"),
            signatories: vec![p("alice")], observers: vec![], arguments: fm!{"n" => 1i64} }],
        informees: vec![
            Informee { party: p("alice"), role: Role::Confirming },
            Informee { party: p("bob"), role: Role::Confirming },
            Informee { party: p("carol"), role: Role::Plain },
        ],
        threshold: 2,
        subviews: vec![],
    }
}

/// §16: the recipient holds no copy of `t`, and the view's inputs are what make
/// the recomputation possible.
#[test]
fn check_seven_resolves_a_target_from_the_views_inputs() {
    let v = one_exercise_view();
    let subtree = v.subtree().unwrap();
    assert_eq!(check_view_informees(&v, &subtree, &FakeStore::new()).expect("the fake store never fails"), Ok(()));
}

/// §16: a view whose declared informee set omits a party the core implies.
/// Dropping the *plain* informee carol, rather than a confirmer, leaves the
/// confirmer count at 2 either way — so the threshold check cannot mask this,
/// and only the `declared != computed` comparison can fire.
#[test]
fn a_declared_informee_set_missing_a_party_is_rejected_by_check_seven() {
    let mut v = one_exercise_view();
    v.informees.retain(|i| i.party != p("carol"));
    let subtree = v.subtree().unwrap();
    let err = check_view_informees(&v, &subtree, &FakeStore::new())
        .expect("the fake store never fails").unwrap_err();
    assert_eq!(err.code, ReasonCode::Informees);
    // The recomputed set still names carol (as `Plain`, from her choice-observer
    // role); the declared set this test built no longer names her at all. Only
    // the `declared != computed` guard produces this shape.
    assert!(err.detail.contains(r#"PartyId("carol"): Plain"#), "got: {}", err.detail);
}

/// §16: a view whose declared roles differ from the recomputed ones. Declaring
/// carol as confirming (recomputed: plain) does not move the *computed*
/// confirmer count, which is what the threshold check reads — it stays 2, still
/// matching the unchanged `threshold`. So the threshold check independently
/// passes, and only the `declared != computed` comparison can fire.
#[test]
fn a_declared_role_that_differs_from_the_recomputed_one_is_rejected_by_check_seven() {
    let mut v = one_exercise_view();
    v.informees[2].role = Role::Confirming;
    let subtree = v.subtree().unwrap();
    let err = check_view_informees(&v, &subtree, &FakeStore::new())
        .expect("the fake store never fails").unwrap_err();
    assert_eq!(err.code, ReasonCode::Informees);
    // Carol appears on both sides of the message, with two different roles —
    // unlike the missing-party test above, where she is absent from the
    // declared side entirely. That distinguishes this test's fault from that
    // one, even though both fire the same `declared != computed` guard.
    assert!(err.detail.contains(r#"PartyId("carol"): Confirming"#), "got: {}", err.detail);
    assert!(err.detail.contains(r#"PartyId("carol"): Plain"#), "got: {}", err.detail);
}

/// The threshold is the confirmer count, per §6.2. §10 rejects a tree that says
/// otherwise, and this is the recipient's half of the same rule.
#[test]
fn a_threshold_that_is_not_the_confirmer_count_is_rejected_by_check_seven() {
    let mut v = one_exercise_view();
    v.threshold = 1;
    let subtree = v.subtree().unwrap();
    let err = check_view_informees(&v, &subtree, &FakeStore::new())
        .expect("the fake store never fails").unwrap_err();
    assert_eq!(err.code, ReasonCode::Informees);
    assert!(err.detail.contains("threshold 1 is not the confirmer count 2"), "got: {}", err.detail);
}

/// §6.1 folds a child into its parent's core only when the role maps are equal.
/// A core holding two actions with different maps was never a legal fold, and no
/// single informee list describes it.
#[test]
fn a_core_whose_actions_disagree_about_their_roles_is_rejected_by_check_seven() {
    let mut v = one_exercise_view();
    v.core.push(CoreAction {
        node_seed: seed(2), parent: Some(Anchor { core_index: 0, position: 0 }),
        kind: match create_action("c0", "carol") {
            Action::Create(c) => CoreKind::Create(c), _ => unreachable!() } });
    let subtree = v.subtree().unwrap();
    let err = check_view_informees(&v, &subtree, &FakeStore::new())
        .expect("the fake store never fails").unwrap_err();
    assert_eq!(err.code, ReasonCode::Informees);
    assert!(err.detail.contains("core action 1 has a different informee role map from the core's first"),
        "got: {}", err.detail);
}

/// A store failure while recomputing roles must surface as `Informees`, not
/// panic or pass silently. The core targets `u`, which this view's own
/// `inputs` do not carry, so the layered store misses at the front and the
/// back — here a `FailingStore` — is consulted and errors.
#[test]
fn a_store_error_while_recomputing_roles_is_a_store_error_and_not_an_informees() {
    let v = View {
        core: vec![CoreAction { node_seed: seed(1), parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("u".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("bob")), choice_observers: vec![], argument: fm!{},
                consuming: true, interface: None }) }],
        inputs: vec![],
        informees: vec![],
        threshold: 0,
        subviews: vec![],
    };
    let subtree = v.subtree().unwrap();
    let err = check_view_informees(&v, &subtree, &FailingStore)
        .expect_err("a broken store must not be reported as a view rejection");
    assert!(matches!(err, StoreError::Backend(ref m) if m == "the back was consulted"));
}

/// §16: a view whose core is empty has no informee set to recompute, and is
/// rejected rather than treated as vacuously agreeing with anything declared.
/// `check_view_informees` takes the subtree as its own argument, so this is
/// constructible without going through `View::subtree`'s reassembly.
#[test]
fn a_view_with_an_empty_core_is_rejected_by_check_seven() {
    let v = View { core: vec![], inputs: vec![], informees: vec![], threshold: 0, subviews: vec![] };
    let subtree = exercise_action("t", "alice");
    let err = check_view_informees(&v, &subtree, &FakeStore::new())
        .expect("the fake store never fails").unwrap_err();
    assert_eq!(err.code, ReasonCode::Informees);
    assert!(err.detail.contains("a view with an empty core has no informee set"), "got: {}", err.detail);
}

/// §16: a view that declares the same party twice. Without this guard, the
/// `BTreeMap` conversion of `v.informees` would silently collapse the
/// duplicate, and the comparison against the recomputed map could pass by
/// accident rather than by an honest match.
#[test]
fn a_declared_informee_list_naming_one_party_twice_is_rejected_by_check_seven() {
    let mut v = one_exercise_view();
    v.informees.push(Informee { party: p("alice"), role: Role::Confirming });
    let subtree = v.subtree().unwrap();
    let err = check_view_informees(&v, &subtree, &FakeStore::new())
        .expect("the fake store never fails").unwrap_err();
    assert_eq!(err.code, ReasonCode::Informees);
    assert!(err.detail.contains("the declared informee list names one party twice"),
        "got: {}", err.detail);
}
