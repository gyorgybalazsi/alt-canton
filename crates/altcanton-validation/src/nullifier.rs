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
}
