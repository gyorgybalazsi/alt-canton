//! Piece 4's coverage check, `check_view_coverage` (N7).
//!
//! An integration test rather than a `--lib` one, because it uses
//! `altcanton-testkit`'s fake store, and a crate's own unit tests cannot (see
//! `CLAUDE.md`).

use altcanton_model::fm;
use altcanton_model::{ContractId, DomainId, NonEmpty, PartyId, Seed};
use altcanton_testkit::FakeStore;
use altcanton_validation::{check_view_coverage, nullifier, Anchor, CoreAction, CoreExercise,
    CoreKind, Hash, Informee, ReasonCode, Role, StoreError, Subview, View, ViewRejection};

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn d() -> DomainId { DomainId::default_domain() }
fn cid(s: &str) -> ContractId { ContractId(s.into()) }
fn n(s: &str, counter: u64) -> Hash { nullifier(&d(), &cid(s), counter) }

fn exercising(target: &str, consuming: bool) -> View {
    View {
        core: vec![CoreAction { node_seed: Seed::ZERO, parent: None, kind: CoreKind::Exercise(
            CoreExercise { target: cid(target), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming, interface: None }) }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![],
    }
}

fn holding(ids: &[&str]) -> FakeStore {
    let mut s = FakeStore::new();
    for id in ids { s.insert_active(id, &["alice"], &[]); }
    s
}

fn code(r: Result<Result<(), ViewRejection>, StoreError>) -> Option<ReasonCode> {
    r.unwrap().err().map(|e| e.code)
}

#[test]
fn a_declared_consume_passes() {
    let store = holding(&["t"]);
    assert_eq!(code(check_view_coverage(&exercising("t", true), &store, &d(), &[n("t", 0)])), None);
}

/// **The case the check exists for.** A submitter that leaves a nullifier out
/// escapes the order-time set, and only the holder notices.
#[test]
fn an_omitted_nullifier_is_rejected_under_its_own_code() {
    let store = holding(&["t"]);
    let err = check_view_coverage(&exercising("t", true), &store, &d(), &[n("other", 0)])
        .unwrap().unwrap_err();
    assert_eq!(err.code, ReasonCode::UndeclaredConsumption);
    assert!(err.detail.contains('t'), "{}", err.detail);
}

/// The counter comes from the store. A nullifier declared at another counter
/// names another residence, and the ordering authority would lock the wrong value.
#[test]
fn a_nullifier_at_another_counter_does_not_cover() {
    let mut store = holding(&["t"]);
    store.set_counter("t", 2);
    assert_eq!(code(check_view_coverage(&exercising("t", true), &store, &d(), &[n("t", 0)])),
        Some(ReasonCode::UndeclaredConsumption));
    assert_eq!(code(check_view_coverage(&exercising("t", true), &store, &d(), &[n("t", 2)])), None);
}

/// The domain comes from the caller, which is the domain that ordered it.
#[test]
fn a_nullifier_for_another_domain_does_not_cover() {
    let store = holding(&["t"]);
    let elsewhere = nullifier(&DomainId::new("domain-b").unwrap(), &cid("t"), 0);
    assert_eq!(code(check_view_coverage(&exercising("t", true), &store, &d(), &[elsewhere])),
        Some(ReasonCode::UndeclaredConsumption));
}

/// A non-consuming exercise locks nothing, so it declares nothing.
#[test]
fn a_non_consuming_exercise_needs_no_nullifier() {
    let store = holding(&["t"]);
    assert_eq!(code(check_view_coverage(&exercising("t", false), &store, &d(), &[])), None);
}

/// A contract this store does not hold is conceded, as §11's locks concede it.
#[test]
fn a_contract_this_store_does_not_hold_is_conceded() {
    let store = holding(&[]);
    assert_eq!(code(check_view_coverage(&exercising("t", true), &store, &d(), &[])), None);
}

/// The walk covers the subtree. A recipient applies the whole subtree, so a check
/// stopping at the core would pass a consume the recipient then applies.
#[test]
fn a_consume_in_a_subview_is_checked() {
    let store = holding(&["t", "u"]);
    let mut v = exercising("t", true);
    v.subviews.push(Subview { anchor: Anchor { core_index: 0, position: 0 },
        view: exercising("u", true) });
    assert_eq!(code(check_view_coverage(&v, &store, &d(), &[n("t", 0)])),
        Some(ReasonCode::UndeclaredConsumption));
    assert_eq!(code(check_view_coverage(&v, &store, &d(), &[n("t", 0), n("u", 0)])), None);
}
