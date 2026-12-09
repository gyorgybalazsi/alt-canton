//! Piece 2a's domain check, `check_view_domain`.
//!
//! An integration test rather than a `--lib` one, because it uses
//! `altcanton-testkit`'s fake store, and a crate's own unit tests cannot (see
//! `CLAUDE.md`).

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Exercise, Fetch};
use altcanton_model::{CodeRef, ContractId, DomainId, NonEmpty, PartyId};
use altcanton_testkit::FakeStore;
use altcanton_validation::{check_view_consistency, check_view_domain, ContractInfo, ContractStatus,
    LedgerStore, ReasonCode, StoreError};

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn d(s: &str) -> DomainId { DomainId::new(s).unwrap() }

fn fetch(target: &str) -> Action {
    Action::Fetch(Fetch { target: ContractId(target.into()), actors: NonEmpty::one(p("alice")), interface: None })
}

fn exercise(target: &str, consuming: bool, consequences: Vec<Action>) -> Action {
    Action::Exercise(Exercise {
        target: ContractId(target.into()),
        choice: "Go".into(),
        actors: NonEmpty::one(p("alice")),
        choice_observers: vec![],
        argument: fm! {},
        consuming,
        consequences,
        interface: None,
    })
}

fn create(cid: &str) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("alice")),
        observers: vec![],
        arguments: fm! {"n" => 1i64},
    })
}

/// A store holding `on_a` on domain A and `on_b` on domain B.
fn two_domains() -> FakeStore {
    let mut s = FakeStore::new();
    s.insert_active_on("on_a", &["alice"], &[], d("domain-a"));
    s.insert_active_on("on_b", &["alice"], &[], d("domain-b"));
    s
}

fn code(r: Result<Result<(), altcanton_validation::ViewRejection>, StoreError>) -> Option<ReasonCode> {
    r.unwrap().err().map(|e| e.code)
}

#[test]
fn a_contract_on_the_delivering_domain_passes() {
    let store = two_domains();
    assert_eq!(code(check_view_domain(&exercise("on_a", false, vec![]), &store, &d("domain-a"))), None);
}

#[test]
fn an_input_created_on_a_is_refused_on_b() {
    let store = two_domains();
    let err = check_view_domain(&exercise("on_a", false, vec![]), &store, &d("domain-b"))
        .unwrap().unwrap_err();
    assert_eq!(err.code, ReasonCode::WrongDomain);
    assert!(err.detail.contains("domain-a") && err.detail.contains("domain-b"), "{}", err.detail);
}

/// **The case this check exists for.** A request holding only a fetch changes
/// nothing, so check 4 passes it on any domain, and it creates nothing, so the
/// duplicate-contract gate never sees it. Replayed on B, only this refuses it.
#[test]
fn a_fetch_only_replay_on_another_domain_is_refused() {
    let store = two_domains();
    let action = fetch("on_a");
    assert!(check_view_consistency(&action, &store).unwrap().is_ok(),
        "check 4 passes a fetch, which is why this check is needed");
    assert_eq!(code(check_view_domain(&action, &store, &d("domain-b"))), Some(ReasonCode::WrongDomain));
}

/// The walk covers the whole subtree, not the root alone. The root's own target
/// is on B, and a consequence fetches a contract on A.
#[test]
fn a_target_below_the_root_is_checked() {
    let store = two_domains();
    let action = exercise("on_b", false, vec![fetch("on_a")]);
    assert_eq!(code(check_view_domain(&action, &store, &d("domain-b"))), Some(ReasonCode::WrongDomain));
}

/// A contract this participant does not hold is conceded, exactly as check 4
/// concedes it. This pins the accept rather than hiding it.
#[test]
fn a_contract_this_store_does_not_hold_is_conceded() {
    let store = two_domains();
    assert_eq!(code(check_view_domain(&fetch("elsewhere"), &store, &d("domain-b"))), None);
}

/// Archived still counts as held, so a request on B naming a contract A has
/// archived is refused here, whatever check 4 would say about it.
#[test]
fn an_archived_contract_on_another_domain_is_refused() {
    let mut store = two_domains();
    store.archive("on_a");
    assert_eq!(code(check_view_domain(&fetch("on_a"), &store, &d("domain-b"))), Some(ReasonCode::WrongDomain));
}

/// A store answering `Active` with no domain.
struct NoDomainStore;

impl LedgerStore for NoDomainStore {
    fn contract_info(&self, _id: &ContractId) -> Result<ContractInfo, StoreError> {
        Ok(ContractInfo { status: ContractStatus::Active, signatories: vec![p("alice")], observers: vec![],
            domain: None, counter: 0 })
    }
}

/// A held contract with no recorded domain fails closed. A store that forgot the
/// field would otherwise pass every request on every domain.
#[test]
fn a_held_contract_with_no_domain_is_refused() {
    assert_eq!(code(check_view_domain(&fetch("x"), &NoDomainStore, &d("domain-a"))),
        Some(ReasonCode::WrongDomain));
}

/// A store that fails every lookup.
struct FailingStore;

impl LedgerStore for FailingStore {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        Err(StoreError::Backend(format!("looked up {}", id.0)))
    }
}

/// A contract the subtree itself creates is not read from the store: it is on
/// the delivering domain by construction, and the store does not hold it yet.
#[test]
fn a_contract_the_subtree_creates_is_not_looked_up() {
    let action = exercise("parent", false, vec![create("fresh"), fetch("fresh")]);
    let err = check_view_domain(&action, &FailingStore, &d("domain-a")).unwrap_err();
    assert!(format!("{err:?}").contains("looked up parent"), "only the parent is read: {err:?}");
}

/// A store failure is not a rejection. It leaves as itself and stops the node,
/// per §19's eighth point, as check 4's does.
#[test]
fn a_store_failure_leaves_as_an_error() {
    assert!(check_view_domain(&fetch("x"), &FailingStore, &d("domain-a")).is_err());
}
