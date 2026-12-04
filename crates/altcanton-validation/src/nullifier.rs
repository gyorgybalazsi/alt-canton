//! Piece 4's nullifier (N1) and the recipient's coverage check (N7).
//!
//! A request declares one nullifier per contract it consumes, beside its batch,
//! and the ordering authority refuses the order while another request in flight
//! holds any of them. The authority compares hashes and reads nothing else, so
//! the value is a hash of the contract rather than its id (rule 3).
//!
//! **The coverage check is what makes the declaration binding.** Without it a
//! submitter omits a nullifier and the order-time set never sees the consume.
//! It runs where check 4 runs, at a participant holding the consumed contract.

use crate::hash::{hash_with, Hash, NULLIFIER_DS};
use crate::locks::consumed_and_held;
use crate::reassignment::ReassignmentView;
use crate::reason::{ReasonCode, ViewRejection};
use crate::store::{LedgerStore, StoreError};
use crate::view::View;
use altcanton_model::canon::{put_str, put_u64};
use altcanton_model::{ContractId, DomainId};

/// `H(altcanton-nullifier-v1 ‖ domain ‖ contract id ‖ reassignment counter)`, N1.
///
/// **The domain** keeps two domains' sets from holding one value for one
/// contract, which would link a reassignment across them. **The counter** keeps a
/// contract's return to a domain from repeating its earlier nullifier there.
pub fn nullifier(domain: &DomainId, id: &ContractId, counter: u64) -> Hash {
    let mut body = Vec::new();
    put_str(&mut body, domain.as_str());
    put_str(&mut body, &id.0);
    put_u64(&mut body, counter);
    hash_with(NULLIFIER_DS, &body)
}

/// N7. Reject a view whose subtree consumes a contract this participant holds
/// when the ordered item declared no nullifier for it, under its own code.
///
/// `domain` is the domain that ordered the request, and the counter is the one
/// the store holds for the contract. A contract the store does not hold is not
/// checked, as §11's locks do not lock it: nothing here knows its counter.
///
/// **A store failure is not a rejection**, per §19's eighth point.
pub fn check_view_coverage(v: &View, store: &dyn LedgerStore, domain: &DomainId,
    declared: &[Hash]) -> Result<Result<(), ViewRejection>, StoreError>
{
    for id in consumed_and_held(v, store)? {
        let counter = store.contract_info(&id)?.counter;
        if !declared.contains(&nullifier(domain, &id, counter)) {
            return Ok(Err(ViewRejection::new(ReasonCode::UndeclaredConsumption,
                format!("contract {} is consumed with no nullifier declared", id.0))));
        }
    }
    Ok(Ok(()))
}

/// N13. The nullifier a reassignment half declares. An unassignment consumes the
/// contract on the source at the counter it holds there, `n − 1`; an assignment
/// locks it on the target at `n`, until its verdict.
pub fn reassignment_nullifier(v: &ReassignmentView) -> Hash {
    if v.is_unassign() {
        nullifier(&v.source, &v.contract.contract_id, v.counter.saturating_sub(1))
    } else {
        nullifier(&v.target, &v.contract.contract_id, v.counter)
    }
}

/// N7 for a reassignment half. Its nullifier recomputes from the view alone, so
/// every recipient checks it, holder or not.
pub fn check_reassignment_coverage(v: &ReassignmentView, declared: &[Hash])
    -> Result<(), ViewRejection>
{
    if declared.contains(&reassignment_nullifier(v)) { return Ok(()); }
    Err(ViewRejection::new(ReasonCode::UndeclaredConsumption,
        format!("the reassignment of contract {} declares no nullifier for it",
            v.contract.contract_id.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> DomainId { DomainId::new(s).unwrap() }
    fn c(s: &str) -> ContractId { ContractId(s.into()) }

    /// A pinned vector. A change to the separator, the field order or the
    /// length prefixes moves it, and every node computing the old value would
    /// then refuse nothing.
    #[test]
    fn the_nullifier_is_pinned() {
        assert_eq!(nullifier(&d("default"), &c("c1"), 0).to_string(),
            "de5eb2f762ecb7d0f6ed1ca5af149b990ba4df865c27227392eca2ced5284320");
    }

    #[test]
    fn the_domain_the_contract_and_the_counter_each_change_it() {
        let base = nullifier(&d("a"), &c("c1"), 0);
        assert_ne!(base, nullifier(&d("b"), &c("c1"), 0));
        assert_ne!(base, nullifier(&d("a"), &c("c2"), 0));
        assert_ne!(base, nullifier(&d("a"), &c("c1"), 1));
    }

    /// The length prefixes are what keep a domain's tail from becoming the
    /// contract id's head.
    #[test]
    fn a_boundary_moved_between_domain_and_id_changes_it() {
        assert_ne!(nullifier(&d("ab"), &c("c"), 0), nullifier(&d("a"), &c("bc"), 0));
    }

    /// N13. An unassignment names the source at the counter the contract holds
    /// there, and an assignment the target at the new one, so the two halves of
    /// one reassignment declare different values.
    #[test]
    fn the_two_halves_of_a_reassignment_declare_their_own_domains() {
        use crate::reassignment::{ReassignmentKind, ReassignmentView};
        use crate::view::InputContract;
        use altcanton_model::{fm, CodeRef, Seed};
        let contract = InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: c("c1"), code_ref: CodeRef::new("m", "T"),
            signatories: vec![], observers: vec![], arguments: fm!{} };
        let half = |kind| ReassignmentView { seed: Seed::ZERO, kind, contract: contract.clone(),
            counter: 3, source: d("a"), target: d("b"), informees: vec![], threshold: 0 };
        let un = half(ReassignmentKind::Unassign { target_topology_seq: 0 });
        let as_ = half(ReassignmentKind::Assign { unassignment_seq: 1, reassignment_id: Hash([0; 32]) });
        assert_eq!(reassignment_nullifier(&un), nullifier(&d("a"), &c("c1"), 2));
        assert_eq!(reassignment_nullifier(&as_), nullifier(&d("b"), &c("c1"), 3));
    }
}
