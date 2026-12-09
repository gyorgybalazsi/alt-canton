use crate::error::{Rejection, RejectionReason};
use crate::store::{ContractStatus, LedgerStore, StoreError};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::ContractId;
use std::collections::HashSet;

fn reject(msg: impl Into<String>) -> Rejection {
    Rejection { reason: RejectionReason::Inconsistent(msg.into()) }
}

/// Consistency against a given committed state (§7.1). Walks the transaction in
/// preorder, tracking contracts created and consumed *within* this transaction,
/// and consulting the store for pre-existing contracts.
///
/// **A store failure is not a rejection**, per §19's eighth point. It leaves as a
/// `StoreError` and stops the node: nothing about the transaction is
/// inconsistent, and a participant whose store is broken cannot judge it at all.
pub fn check_consistency(tx: &Transaction, store: &dyn LedgerStore)
    -> Result<Result<(), Rejection>, StoreError>
{
    check_consistency_inner(tx, store, false)
}

/// Consistency over a *partial* view (Layer 3, 3b). A target the store does not
/// hold (`Unknown`) is tolerated rather than rejected: a participant legitimately
/// witnesses divulged actions on contracts it is not a stakeholder of. `Active`
/// and `Archived` keep their strict meaning, so a contract the participant does
/// hold is still enforced.
pub fn check_consistency_tolerant(tx: &Transaction, store: &dyn LedgerStore)
    -> Result<Result<(), Rejection>, StoreError>
{
    check_consistency_inner(tx, store, true)
}

fn check_consistency_inner(
    tx: &Transaction,
    store: &dyn LedgerStore,
    tolerate_unknown: bool,
) -> Result<Result<(), Rejection>, StoreError> {
    // Contract ids created so far in preorder, and everything consumed so far. Ids
    // are global (content-addressed), so one consumed set covers in-tx and existing.
    let mut created_in_tx: HashSet<String> = HashSet::new();
    let mut consumed_in_tx: HashSet<String> = HashSet::new();

    for (_idx, action) in tx.preorder() {
        match action {
            Action::Create(c) => {
                if !created_in_tx.insert(c.contract_id.0.clone()) {
                    return Ok(Err(reject(format!("duplicate contract id {}", c.contract_id.0))));
                }
            }
            Action::Exercise(ex) => {
                if let Err(r) = check_target_active(
                    &ex.target, store, &created_in_tx, &consumed_in_tx, tolerate_unknown)?
                {
                    return Ok(Err(r));
                }
                if ex.consuming {
                    consumed_in_tx.insert(ex.target.0.clone());
                }
            }
            Action::Fetch(f) => {
                if let Err(r) = check_target_active(
                    &f.target, store, &created_in_tx, &consumed_in_tx, tolerate_unknown)?
                {
                    return Ok(Err(r));
                }
            }
        }
    }
    Ok(Ok(()))
}

fn check_target_active(
    target: &ContractId,
    store: &dyn LedgerStore,
    created_in_tx: &HashSet<String>,
    consumed_in_tx: &HashSet<String>,
    tolerate_unknown: bool,
) -> Result<Result<(), Rejection>, StoreError> {
    if consumed_in_tx.contains(&target.0) {
        return Ok(Err(reject(
            format!("contract {} consumed earlier in this transaction", target.0))));
    }
    // An in-tx create at an earlier preorder position is active (it's in the set
    // precisely because it was created before this point).
    if created_in_tx.contains(&target.0) {
        return Ok(Ok(()));
    }
    // The `?` is the whole point of issue #78: a broken store leaves here as a
    // `StoreError` rather than becoming an `Inconsistent` rejection.
    let info = store.contract_info(target)?;
    Ok(match info.status {
        ContractStatus::Active => Ok(()),
        ContractStatus::Archived => Err(reject(format!("contract {} is archived", target.0))),
        // Piece 2c. Held, and not usable: it is on its way to another domain.
        ContractStatus::ReassignedAway { target: to, .. } => Err(reject(format!(
            "contract {} is being reassigned to domain {to}", target.0))),
        ContractStatus::Unknown => {
            if tolerate_unknown { Ok(()) } else { Err(reject(format!("contract {} does not exist", target.0))) }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
    use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
    use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
    use altcanton_model::fm;
    use std::collections::HashMap;

    struct MapStore(HashMap<String, ContractStatus>);
    impl LedgerStore for MapStore {
        fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
            let status = self.0.get(&id.0).cloned().unwrap_or(ContractStatus::Unknown);
            Ok(ContractInfo { status, signatories: vec![], observers: vec![], domain: None, counter: 0 })
        }
    }

    fn ex_consuming(target: ContractId) -> Action {
        Action::Exercise(Exercise {
            target, choice: "Archive".into(), actors: NonEmpty::one(PartyId("a".into())),
            choice_observers: vec![], argument: fm!{}, consuming: true, consequences: vec![],
            interface: None,
        })
    }
    fn create(n: u32) -> Action {
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId(format!("c{n}")), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("a".into())), observers: vec![], arguments: fm!{},
        })
    }
    fn fetch(target: ContractId) -> Action {
        Action::Fetch(Fetch { target, actors: NonEmpty::one(PartyId("a".into())), interface: None })
    }

    #[test]
    fn create_then_consume_same_tx_by_contract_id() {
        let cid = ContractId("c-new".into());
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![], roots: vec![
            Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: cid.clone(), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(PartyId("a".into())), observers: vec![], arguments: altcanton_model::fm!{} }),
            ex_consuming(cid.clone()),
        ] };
        // created earlier in preorder, so consuming it is consistent against an empty store
        assert!(check_consistency(&tx, &MapStore(Default::default()))
            .expect("the fake store never fails").is_ok());
    }

    #[test]
    fn accepts_consuming_exercise_on_active_existing_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Active)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![ex_consuming(ContractId("c1".into()))] };
        assert!(check_consistency(&tx, &store).expect("the fake store never fails").is_ok());
    }

    #[test]
    fn rejects_exercise_on_unknown_contract() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![ex_consuming(ContractId("missing".into()))] };
        assert!(matches!(check_consistency(&tx, &store),
            Ok(Err(Rejection { reason: RejectionReason::Inconsistent(_) }))));
    }

    #[test]
    fn rejects_exercise_on_archived_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Archived)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![ex_consuming(ContractId("c1".into()))] };
        assert!(check_consistency(&tx, &store).expect("the fake store never fails").is_err());
    }

    #[test]
    fn rejects_double_consume_within_transaction() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Active)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())], roots: vec![
            ex_consuming(ContractId("c1".into())),
            ex_consuming(ContractId("c1".into())),
        ] };
        assert!(check_consistency(&tx, &store).expect("the fake store never fails").is_err());
    }

    #[test]
    fn accepts_create_then_exercise_within_transaction() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())], roots: vec![
            create(0),
            ex_consuming(ContractId("c0".into())),
        ] };
        assert!(check_consistency(&tx, &store).expect("the fake store never fails").is_ok());
    }

    #[test]
    fn rejects_exercise_before_local_create_in_preorder() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())], roots: vec![
            ex_consuming(ContractId("c5".into())), // references a create that does not precede it
            create(5),
        ] };
        assert!(check_consistency(&tx, &store).expect("the fake store never fails").is_err());
    }

    // A fetch targets a contract via a TARGET edge (§5), so like an exercise it
    // requires an active target (§7.1) — but it never consumes.
    #[test]
    fn accepts_fetch_on_active_existing_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Active)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![fetch(ContractId("c1".into()))] };
        assert!(check_consistency(&tx, &store).expect("the fake store never fails").is_ok());
    }

    #[test]
    fn rejects_fetch_on_archived_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Archived)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![fetch(ContractId("c1".into()))] };
        assert!(check_consistency(&tx, &store).expect("the fake store never fails").is_err());
    }

    #[test]
    fn rejects_fetch_on_unknown_contract() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![fetch(ContractId("missing".into()))] };
        assert!(check_consistency(&tx, &store).expect("the fake store never fails").is_err());
    }

    // A fetch does not consume, so a fetch followed by a consuming exercise on the
    // same contract is consistent (both see it active).
    #[test]
    fn accepts_fetch_then_consume_of_same_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Active)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())], roots: vec![
            fetch(ContractId("c1".into())),
            ex_consuming(ContractId("c1".into())),
        ] };
        assert!(check_consistency(&tx, &store).expect("the fake store never fails").is_ok());
    }
}
