//! §11's in-flight locks, and §9's check 8, which reads them.
//!
//! Pending state and locks live in memory, keyed by root hash. Delivery is
//! live-only, so a restart already loses everything in flight, and persisting
//! this buys nothing until durable catch-up exists.
//!
//! A lock covers each contract the transaction consumes **and this participant
//! holds**. Locking is what makes a verdict mean something: without it two
//! conflicting requests both confirm, and the conflict appears only after the
//! mediator has approved one.

use crate::hash::Hash;
use crate::reason::{ReasonCode, ViewRejection};
use crate::store::{ContractStatus, LedgerStore, StoreError};
use crate::view::{CoreKind, View};
use altcanton_model::ContractId;
use std::collections::BTreeMap;

#[derive(Default, Debug)]
pub struct LockRegistry {
    /// Contract id to the root hash holding it.
    held: BTreeMap<ContractId, Hash>,
    /// Every root hash with state in flight, including one that locked nothing.
    pending: BTreeMap<Hash, Vec<ContractId>>,
}

impl LockRegistry {
    pub fn new() -> LockRegistry { LockRegistry::default() }

    pub fn holder(&self, id: &ContractId) -> Option<Hash> { self.held.get(id).copied() }

    pub fn is_pending(&self, root: Hash) -> bool { self.pending.contains_key(&root) }

    /// Take the locks for one request. **A root hash already pending is
    /// rejected rather than overwritten**, per §11: two in-flight requests can
    /// share a root hash, because §6.6 makes it content-addressed and a
    /// submitter that reuses its seed on the same commands produces it twice.
    /// Issue #54 holds the command id that would give a submitter a better
    /// answer than a rejection.
    ///
    /// A failure takes nothing. The first request's state is untouched.
    pub fn take(&mut self, root: Hash, contracts: Vec<ContractId>) -> Result<(), ViewRejection> {
        if self.pending.contains_key(&root) {
            return Err(ViewRejection::new(ReasonCode::DuplicateRequest,
                format!("root {root} is already in flight on this participant")));
        }
        for id in &contracts {
            if let Some(other) = self.held.get(id) {
                return Err(ViewRejection::new(ReasonCode::Conflict,
                    format!("contract {} is locked by root {other}", id.0)));
            }
        }
        for id in &contracts { self.held.insert(id.clone(), root); }
        self.pending.insert(root, contracts);
        Ok(())
    }

    /// Release one request's locks, whichever way its verdict went.
    pub fn release(&mut self, root: Hash) {
        if let Some(contracts) = self.pending.remove(&root) {
            for id in contracts { self.held.remove(&id); }
        }
    }
}

/// The contracts this view's subtree consumes and this participant holds. §11
/// draws the second half: a contract the store does not hold cannot be locked,
/// because nothing here can tell whether another request already consumed it.
pub fn consumed_and_held(v: &View, store: &dyn LedgerStore)
    -> Result<Vec<ContractId>, StoreError>
{
    let mut out = Vec::new();
    collect_consumed(v, &mut out);
    let mut kept = Vec::new();
    for id in out {
        if store.contract_info(&id)?.status != ContractStatus::Unknown { kept.push(id); }
    }
    Ok(kept)
}

fn collect_consumed(v: &View, out: &mut Vec<ContractId>) {
    for a in &v.core {
        if let CoreKind::Exercise(ex) = &a.kind
            && ex.consuming { out.push(ex.target.clone()); }
    }
    for s in &v.subviews { collect_consumed(&s.view, out); }
}

/// §9's check 8. Reject a view consuming a contract this participant has already
/// locked for another request in flight, under its own reason code.
pub fn check_view_conflict(v: &View, locks: &LockRegistry, root: Hash, store: &dyn LedgerStore)
    -> Result<(), ViewRejection>
{
    // §7.2's closed set has no row for "the store failed" — `Conflict` is the
    // nearest one available, and it is imprecise here: the request did not
    // conflict with anything, the store broke while this check was reading it.
    // Adding a code for it is a §7.2 table edit, a design change, not a fix to
    // make locally in this function.
    for id in consumed_and_held(v, store)
        .map_err(|e| ViewRejection::new(ReasonCode::Conflict, e.to_string()))?
    {
        match locks.holder(&id) {
            Some(other) if other != root => return Err(ViewRejection::new(ReasonCode::Conflict,
                format!("contract {} is locked by root {other}", id.0))),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ContractInfo;
    use crate::view::{Anchor, CoreAction, CoreExercise, Informee, Role, Subview};
    use altcanton_model::transaction::Create;
    use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
    use std::collections::HashMap;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }
    fn h(b: u8) -> Hash { Hash([b; 32]) }
    fn cid(s: &str) -> ContractId { ContractId(s.into()) }

    // A local fake rather than `altcanton_testkit::FakeStore`: that crate is a
    // dev-dependency that itself depends on this one, and pulling it into this
    // crate's own unit tests (as opposed to `tests/`, a separate compilation
    // unit) makes cargo build two distinct copies of `altcanton-validation` —
    // the one under test and the one `altcanton-testkit` links against — so a
    // `FakeStore` from one does not satisfy `LedgerStore` from the other.
    // `consistency.rs`'s `mod tests` hits the same constraint and takes the
    // same way out with its own `MapStore`.
    struct FakeStore(HashMap<String, ContractStatus>);
    impl FakeStore {
        fn new() -> Self { FakeStore(HashMap::new()) }
        fn insert_active(&mut self, id: &str, _sigs: &[&str], _obs: &[&str]) {
            self.0.insert(id.to_string(), ContractStatus::Active);
        }
    }
    impl LedgerStore for FakeStore {
        fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
            let status = self.0.get(&id.0).cloned().unwrap_or(ContractStatus::Unknown);
            Ok(ContractInfo { status, signatories: vec![], observers: vec![] })
        }
    }

    /// Ruling 17's third test needs a store that fails outright. Same shape as
    /// `tests/view_checks.rs`'s own `FailingStore`.
    struct FailingStore;
    impl LedgerStore for FailingStore {
        fn contract_info(&self, _id: &ContractId) -> Result<ContractInfo, StoreError> {
            Err(StoreError::Backend("the back was consulted".into()))
        }
    }

    fn consuming(target: &str) -> CoreKind {
        CoreKind::Exercise(CoreExercise {
            target: cid(target), choice: "Do".into(), actors: NonEmpty::one(p("alice")),
            choice_observers: vec![], argument: fm!{}, consuming: true,
        })
    }

    fn view_consuming(target: &str) -> View {
        View {
            core: vec![CoreAction { node_seed: Seed::ZERO, parent: None, kind: consuming(target) }],
            inputs: vec![],
            informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
            threshold: 1,
            subviews: vec![],
        }
    }

    fn store_with(ids: &[&str]) -> FakeStore {
        let mut s = FakeStore::new();
        for id in ids { s.insert_active(id, &["alice"], &[]); }
        s
    }

    /// §16: a second request consuming a contract locked by a first, rejected by
    /// check 8 under its own reason code.
    #[test]
    fn a_second_request_consuming_a_locked_contract_is_rejected() {
        let store = store_with(&["t"]);
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        let err = check_view_conflict(&view_consuming("t"), &locks, h(2), &store).unwrap_err();
        assert_eq!(err.code, ReasonCode::Conflict);
    }

    /// §16 asks for this explicitly: the rejection comes from check 8 and not
    /// from check 4. Check 4 sees an active contract and passes, so a single
    /// "it was rejected" assertion would not tell the two apart.
    #[test]
    fn check_four_passes_the_view_that_check_eight_rejects() {
        use crate::checks::check_view_consistency;
        let store = store_with(&["t"]);
        let v = view_consuming("t");
        let subtree = v.subtree().unwrap();
        assert_eq!(check_view_consistency(&subtree, &store), Ok(()));
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        assert!(check_view_conflict(&v, &locks, h(2), &store).is_err());
    }

    /// A request does not conflict with its own locks. Without this the check
    /// would reject every view of the request that took them.
    #[test]
    fn a_request_does_not_conflict_with_the_locks_it_holds_itself() {
        let store = store_with(&["t"]);
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        assert_eq!(check_view_conflict(&view_consuming("t"), &locks, h(1), &store), Ok(()));
    }

    /// §16: a contract locked only by a view this participant rejected is free
    /// for a second request. §11 locks for the views it would apply, so the
    /// discarded view's contract never enters the registry.
    #[test]
    fn a_contract_a_rejected_view_would_have_locked_stays_free() {
        let store = store_with(&["t", "u"]);
        let mut locks = LockRegistry::new();
        // The first request kept only the view consuming `t`.
        locks.take(h(1), vec![cid("t")]).unwrap();
        assert_eq!(check_view_conflict(&view_consuming("u"), &locks, h(2), &store), Ok(()));
    }

    #[test]
    fn releasing_a_root_frees_every_contract_it_held() {
        let store = store_with(&["t"]);
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        locks.release(h(1));
        assert_eq!(locks.holder(&cid("t")), None);
        assert!(!locks.is_pending(h(1)));
        assert_eq!(check_view_conflict(&view_consuming("t"), &locks, h(2), &store), Ok(()));
    }

    /// §11's pending-key collision, under its own reason code.
    #[test]
    fn a_second_request_under_a_pending_root_hash_is_rejected() {
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        let err = locks.take(h(1), vec![cid("u")]).unwrap_err();
        assert_eq!(err.code, ReasonCode::DuplicateRequest);
    }

    /// §16: the duplicate must not disturb the first request's pending state.
    #[test]
    fn a_rejected_duplicate_leaves_the_first_requests_state_alone() {
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        let _ = locks.take(h(1), vec![cid("u")]);
        assert_eq!(locks.holder(&cid("t")), Some(h(1)));
        assert_eq!(locks.holder(&cid("u")), None);
    }

    /// A conflicting `take` must leave nothing behind either, or a rejected
    /// request would hold the locks it never got.
    #[test]
    fn a_conflicting_take_locks_nothing_at_all() {
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        let err = locks.take(h(2), vec![cid("u"), cid("t")]).unwrap_err();
        assert_eq!(err.code, ReasonCode::Conflict);
        assert_eq!(locks.holder(&cid("u")), None);
        assert!(!locks.is_pending(h(2)));
    }

    /// §11: a lock covers a consumed contract this participant holds. One it
    /// does not hold is not lockable, because nothing here can tell whether
    /// another request already consumed it.
    #[test]
    fn a_contract_this_participant_does_not_hold_is_not_locked() {
        let store = FakeStore::new();
        assert_eq!(consumed_and_held(&view_consuming("t"), &store).unwrap(), Vec::new());
    }

    #[test]
    fn a_non_consuming_exercise_locks_nothing() {
        let store = store_with(&["t"]);
        let mut v = view_consuming("t");
        v.core[0].kind = CoreKind::Exercise(CoreExercise {
            target: cid("t"), choice: "Do".into(), actors: NonEmpty::one(p("alice")),
            choice_observers: vec![], argument: fm!{}, consuming: false });
        assert_eq!(consumed_and_held(&v, &store).unwrap(), Vec::new());
    }

    /// A subview's consuming exercise locks too. The recipient applies the whole
    /// subtree, so a lock that stopped at the core would miss what it applies.
    #[test]
    fn a_subviews_consuming_exercise_is_locked_with_its_parents() {
        let store = store_with(&["t", "u"]);
        let mut v = view_consuming("t");
        v.subviews.push(Subview {
            anchor: Anchor { core_index: 0, position: 0 }, view: view_consuming("u") });
        let mut held = consumed_and_held(&v, &store).unwrap();
        held.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(held, vec![cid("t"), cid("u")]);
    }

    /// Ruling 17: `release` on a root that was never taken (or already
    /// released) is a no-op — no panic, and no other root's state moves.
    #[test]
    fn releasing_a_root_that_was_never_taken_does_nothing() {
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        locks.release(h(2));
        assert_eq!(locks.holder(&cid("t")), Some(h(1)));
        assert!(locks.is_pending(h(1)));
        assert!(!locks.is_pending(h(2)));
    }

    /// Ruling 17: a create consumes nothing, so `collect_consumed`'s
    /// non-`Exercise` arm locks nothing. No fixture above ever built one.
    #[test]
    fn a_create_locks_nothing() {
        let store = store_with(&["t"]);
        let v = View {
            core: vec![CoreAction { node_seed: Seed::ZERO, parent: None, kind: CoreKind::Create(Create {
                contract_id: cid("t"), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("alice")), observers: vec![], arguments: fm!{} }) }],
            inputs: vec![],
            informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
            threshold: 1,
            subviews: vec![],
        };
        assert_eq!(consumed_and_held(&v, &store).unwrap(), Vec::new());
    }

    /// Ruling 17: a failing store's error reaches the caller through check 8,
    /// rather than being swallowed into a false "no conflict".
    ///
    /// §7.2's closed set has no row for "the store failed" — `Conflict` is the
    /// nearest one the plan gives this path, and it is imprecise: an operator
    /// reading `conflict` here is told the request conflicted with another,
    /// when what actually happened is that the store broke. Known and accepted
    /// for this task (a new code is a §7.2 table edit, out of scope here);
    /// recorded for the branch's final review.
    #[test]
    fn a_store_failure_reaches_the_caller_through_check_eight() {
        let err = check_view_conflict(&view_consuming("t"), &LockRegistry::new(), h(1), &FailingStore)
            .unwrap_err();
        assert_eq!(err.code, ReasonCode::Conflict);
        assert!(err.detail.contains("the back was consulted"));
    }
}
