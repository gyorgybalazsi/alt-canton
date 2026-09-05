//! §9's checks 4, 5 and 7, for one view.
//!
//! Each takes the reassembled subtree rather than the view alone, because
//! `View::subtree` is fallible and §9's check 3 already runs it. Repeating it
//! here would need a reason code for a failure check 3 owns.

use crate::projection::{action_roles, index_local_stakeholders};
use crate::reason::{ReasonCode, ViewRejection};
use crate::store::{ContractInfo, LedgerStore, StoreError};
use crate::view::{ContractIndex, Role, View};
use crate::{check_consistency_tolerant, check_root_authorization};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, PartyId, Seed};
use std::collections::BTreeMap;

/// A store that answers from a view's input contracts first, then from the
/// participant's own store. §9: a recipient recomputing a view's informee set is
/// often not a stakeholder of the target, and the view's inputs are what make
/// the recomputation possible.
///
/// The status it reports for a front hit is whatever `ContractIndex` reports,
/// which is always `Unknown`. That is why **check 4 must not read this store**:
/// tolerance would swallow the archived contract check 4 exists to find.
///
/// **A front hit is a submitter's assertion, and nothing here checks it.** The
/// front answers alone, so a view declaring false signatories for an input
/// contract shadows the participant's own record of that contract. Issue #71
/// carries the check that would close it, and §18's third accept now states the
/// narrower guarantee that follows.
pub struct LayeredStore<'a> {
    pub inputs: &'a ContractIndex,
    pub store: &'a dyn LedgerStore,
}

impl LedgerStore for LayeredStore<'_> {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        match self.inputs.get(id) {
            // A front hit answers alone. The back is not consulted, so a broken
            // back does not fail a lookup the front already answered.
            Some(_) => self.inputs.contract_info(id),
            None => self.store.contract_info(id),
        }
    }
}

/// A transaction shell around one subtree, for the two Layer 1 checks that take
/// a `Transaction`. `pub(crate)` because `grounding.rs`'s check 6 needs the
/// same shell and must not keep its own diverging copy.
///
/// **The seed is `ZERO` and the submitters are what the caller passes.** Neither
/// `check_consistency_tolerant` nor `check_root_authorization` reads `tx.seed`
/// today, and `tests/view_checks.rs` pins that with a test each. The transaction
/// seed must never travel to a recipient — §6.4 makes it the master key to the
/// whole seed tree — so there is nothing truthful to put here.
pub(crate) fn shell(subtree: &Action, submitters: &[PartyId]) -> Transaction {
    Transaction { seed: Seed::ZERO, submitters: submitters.to_vec(), roots: vec![subtree.clone()] }
}

/// §9's check 4. Against this participant's own store, and never against the
/// view's inputs.
///
/// **This check is vacuous for a recipient that holds none of the core's
/// contracts.** `check_consistency_tolerant` passes a contract the store does
/// not hold, so a non-stakeholder actor's consistency check always succeeds.
/// A passing check 4 does not mean this recipient covered consistency.
pub fn check_view_consistency(subtree: &Action, store: &dyn LedgerStore)
    -> Result<(), ViewRejection>
{
    check_consistency_tolerant(&shell(subtree, &[]), store)
        .map_err(|e| ViewRejection::new(ReasonCode::Consistency, e.to_string()))
}

/// §9's check 5, for a root view. A caller runs it only where the view's spine
/// is empty, because a nested action's authority comes from its ancestors and
/// check 6 is what judges that.
pub fn check_view_root_authorization(subtree: &Action, submitters: &[PartyId])
    -> Result<(), ViewRejection>
{
    check_root_authorization(&shell(subtree, submitters))
        .map_err(|e| ViewRejection::new(ReasonCode::RootAuthorization, e.to_string()))
}

/// §9's check 7. Recompute the view's informee set and each informee's role from
/// the core and the view's input contracts, then compare against what the view
/// declares.
///
/// §6.6 puts the declared set inside the view hash, so a submitter cannot tell
/// two recipients different stories about it. This check is what makes §18's
/// third accept mean anything, because a condition on a check nobody runs is not
/// a condition.
pub fn check_view_informees(v: &View, subtree: &Action, store: &dyn LedgerStore)
    -> Result<Result<(), ViewRejection>, StoreError>
{
    let mut index = ContractIndex::new();
    for c in v.inputs_deep() { index.insert(c); }
    let layered = LayeredStore { inputs: &index, store };
    // `locals` is built from the whole reassembled subtree, not from one core
    // action, because a target this loop resolves may be a contract created
    // anywhere below the core — in a fold or in a subview — and only the full
    // subtree makes that create visible. The per-action loop below still reads
    // each core action through `as_bare_action()`: a role is a property of one
    // action's own target and actors, and evaluating it against the bare
    // action rather than the whole subtree is what keeps this check per-action
    // as §9 states it, with `locals` supplying only the lookups a bare action
    // cannot answer on its own.
    let locals = index_local_stakeholders(&shell(subtree, &[]));

    let mut computed: Option<BTreeMap<PartyId, Role>> = None;
    for (i, a) in v.core.iter().enumerate() {
        let roles = action_roles(&a.kind.as_bare_action(), &layered, &locals)?;
        match &computed {
            None => computed = Some(roles),
            // §6.1 folds a child into its parent's core only when the two role
            // maps are equal. A core whose actions disagree was never a legal
            // fold, and no informee list describes it.
            Some(first) if *first != roles => return Ok(Err(ViewRejection::new(
                ReasonCode::Informees,
                format!("core action {i} has a different informee role map from the core's first"),
            ))),
            Some(_) => {}
        }
    }
    let computed = match computed {
        Some(c) => c,
        None => return Ok(Err(ViewRejection::new(
            ReasonCode::Informees, "a view with an empty core has no informee set".to_string()))),
    };

    let declared: BTreeMap<PartyId, Role> =
        v.informees.iter().map(|i| (i.party.clone(), i.role)).collect();
    if declared.len() != v.informees.len() {
        return Ok(Err(ViewRejection::new(
            ReasonCode::Informees, "the declared informee list names one party twice".to_string())));
    }
    if declared != computed {
        return Ok(Err(ViewRejection::new(ReasonCode::Informees,
            format!("declared {declared:?}, recomputed {computed:?}"))));
    }
    let confirmers = computed.values().filter(|r| **r == Role::Confirming).count();
    if v.threshold != confirmers {
        return Ok(Err(ViewRejection::new(ReasonCode::Informees,
            format!("threshold {} is not the confirmer count {confirmers}", v.threshold))));
    }
    Ok(Ok(()))
}
