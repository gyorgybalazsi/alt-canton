use crate::error::{Rejection, RejectionReason};
use crate::store::{ContractStatus, LedgerStore};
use altcanton_model::transaction::{Action, ContractRef, Transaction};
use altcanton_model::LocalId;
use std::collections::HashSet;

fn reject(msg: impl Into<String>) -> Rejection {
    Rejection { reason: RejectionReason::Inconsistent(msg.into()) }
}

/// Consistency against a given committed state (§7.1). Walks the transaction in
/// preorder, tracking contracts created and consumed *within* this transaction,
/// and consulting the store for pre-existing contracts.
pub fn check_consistency(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection> {
    // Locals created so far in preorder, and everything consumed so far.
    let mut created_local: HashSet<u32> = HashSet::new();
    let mut consumed_local: HashSet<u32> = HashSet::new();
    let mut consumed_existing: HashSet<String> = HashSet::new();

    for (_idx, action) in tx.preorder() {
        match action {
            Action::Create(c) => {
                if !created_local.insert(c.local_id.0) {
                    return Err(reject(format!("duplicate local id {:?}", c.local_id)));
                }
            }
            Action::Exercise(ex) => {
                check_target_active(&ex.target, store, &created_local, &consumed_local, &consumed_existing)?;
                if ex.consuming {
                    mark_consumed(&ex.target, &mut consumed_local, &mut consumed_existing);
                }
            }
            Action::Fetch(f) => {
                check_target_active(&f.target, store, &created_local, &consumed_local, &consumed_existing)?;
            }
        }
    }
    Ok(())
}

fn check_target_active(
    target: &ContractRef,
    store: &dyn LedgerStore,
    created_local: &HashSet<u32>,
    consumed_local: &HashSet<u32>,
    consumed_existing: &HashSet<String>,
) -> Result<(), Rejection> {
    match target {
        ContractRef::Local(LocalId(n)) => {
            if !created_local.contains(n) {
                return Err(reject(format!("local contract {n} used before it is created")));
            }
            if consumed_local.contains(n) {
                return Err(reject(format!("local contract {n} used after being consumed")));
            }
            Ok(())
        }
        ContractRef::Existing(cid) => {
            if consumed_existing.contains(&cid.0) {
                return Err(reject(format!("contract {} consumed earlier in this transaction", cid.0)));
            }
            let info = store.contract_info(cid).map_err(|e| reject(e.to_string()))?;
            match info.status {
                ContractStatus::Active => Ok(()),
                ContractStatus::Archived => Err(reject(format!("contract {} is archived", cid.0))),
                ContractStatus::Unknown => Err(reject(format!("contract {} does not exist", cid.0))),
            }
        }
    }
}

fn mark_consumed(
    target: &ContractRef,
    consumed_local: &mut HashSet<u32>,
    consumed_existing: &mut HashSet<String>,
) {
    match target {
        ContractRef::Local(LocalId(n)) => { consumed_local.insert(*n); }
        ContractRef::Existing(cid) => { consumed_existing.insert(cid.0.clone()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
    use altcanton_model::{ContractId, LocalId, PartyId};
    use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Fetch, Transaction};
    use serde_json::json;
    use std::collections::HashMap;

    struct MapStore(HashMap<String, ContractStatus>);
    impl LedgerStore for MapStore {
        fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
            let status = self.0.get(&id.0).cloned().unwrap_or(ContractStatus::Unknown);
            Ok(ContractInfo { status, signatories: vec![], observers: vec![] })
        }
    }

    fn ex_consuming(target: ContractRef) -> Action {
        Action::Exercise(Exercise {
            target, choice: "Archive".into(), actors: vec![PartyId("a".into())],
            choice_observers: vec![], argument: json!({}), consuming: true, consequences: vec![],
        })
    }
    fn create(local: u32) -> Action {
        Action::Create(Create {
            local_id: LocalId(local), code_ref: altcanton_model::CodeRef("m#T".into()),
            signatories: vec![PartyId("a".into())], observers: vec![], arguments: json!({}),
        })
    }
    fn fetch(target: ContractRef) -> Action {
        Action::Fetch(Fetch { target, actors: vec![PartyId("a".into())] })
    }

    #[test]
    fn accepts_consuming_exercise_on_active_existing_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Active)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![ex_consuming(ContractRef::Existing(ContractId("c1".into())))] };
        assert!(check_consistency(&tx, &store).is_ok());
    }

    #[test]
    fn rejects_exercise_on_unknown_contract() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![ex_consuming(ContractRef::Existing(ContractId("missing".into())))] };
        assert!(matches!(check_consistency(&tx, &store),
            Err(Rejection { reason: RejectionReason::Inconsistent(_) })));
    }

    #[test]
    fn rejects_exercise_on_archived_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Archived)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![ex_consuming(ContractRef::Existing(ContractId("c1".into())))] };
        assert!(check_consistency(&tx, &store).is_err());
    }

    #[test]
    fn rejects_double_consume_within_transaction() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Active)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())], roots: vec![
            ex_consuming(ContractRef::Existing(ContractId("c1".into()))),
            ex_consuming(ContractRef::Existing(ContractId("c1".into()))),
        ] };
        assert!(check_consistency(&tx, &store).is_err());
    }

    #[test]
    fn accepts_create_then_exercise_within_transaction() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())], roots: vec![
            create(0),
            ex_consuming(ContractRef::Local(LocalId(0))),
        ] };
        assert!(check_consistency(&tx, &store).is_ok());
    }

    #[test]
    fn rejects_exercise_before_local_create_in_preorder() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())], roots: vec![
            ex_consuming(ContractRef::Local(LocalId(5))), // references a create that does not precede it
            create(5),
        ] };
        assert!(check_consistency(&tx, &store).is_err());
    }

    // A fetch targets a contract via a TARGET edge (§5), so like an exercise it
    // requires an active target (§7.1) — but it never consumes.
    #[test]
    fn accepts_fetch_on_active_existing_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Active)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![fetch(ContractRef::Existing(ContractId("c1".into())))] };
        assert!(check_consistency(&tx, &store).is_ok());
    }

    #[test]
    fn rejects_fetch_on_archived_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Archived)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![fetch(ContractRef::Existing(ContractId("c1".into())))] };
        assert!(check_consistency(&tx, &store).is_err());
    }

    #[test]
    fn rejects_fetch_on_unknown_contract() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())],
            roots: vec![fetch(ContractRef::Existing(ContractId("missing".into())))] };
        assert!(check_consistency(&tx, &store).is_err());
    }

    // A fetch does not consume, so a fetch followed by a consuming exercise on the
    // same contract is consistent (both see it active).
    #[test]
    fn accepts_fetch_then_consume_of_same_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Active)]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("a".into())], roots: vec![
            fetch(ContractRef::Existing(ContractId("c1".into()))),
            ex_consuming(ContractRef::Existing(ContractId("c1".into()))),
        ] };
        assert!(check_consistency(&tx, &store).is_ok());
    }
}
