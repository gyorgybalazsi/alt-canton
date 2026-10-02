use crate::error::{Rejection, RejectionReason};
use crate::store::{LedgerStore, StoreError};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, PartyId};
use std::collections::{HashMap, HashSet};

fn reject(msg: impl Into<String>) -> Rejection {
    Rejection { reason: RejectionReason::Unauthorized(msg.into()) }
}

/// Authorization (§7.2). The authorization scope starts as the submitters;
/// descending into an exercise's consequences adds the target's signatories and
/// the exercise's actors. Each action's required authorizers must be a subset of
/// the scope in force at that node.
///
/// **A store failure is not a rejection**, per §19's eighth point. It leaves as a
/// `StoreError` and stops the node: nobody exceeded their authority, and a
/// participant whose store is broken cannot resolve a target's signatories.
pub fn check_authorization(tx: &Transaction, store: &dyn LedgerStore)
    -> Result<Result<(), Rejection>, StoreError>
{
    // Signatories of contracts created in this transaction, keyed by contract id,
    // for scope resolution.
    let mut intx_sigs: HashMap<String, Vec<PartyId>> = HashMap::new();
    index_local_signatories(&tx.roots, &mut intx_sigs);

    let root_scope: HashSet<PartyId> = tx.submitters.iter().cloned().collect();
    for action in &tx.roots {
        if let Err(r) = authorize(action, &root_scope, store, &intx_sigs)? {
            return Ok(Err(r));
        }
    }
    Ok(Ok(()))
}

fn index_local_signatories(actions: &[Action], out: &mut HashMap<String, Vec<PartyId>>) {
    for a in actions {
        match a {
            Action::Create(c) => { out.insert(c.contract_id.0.clone(), c.signatories.to_vec()); }
            Action::Exercise(ex) => index_local_signatories(&ex.consequences, out),
            Action::Fetch(_) => {}
        }
    }
}

fn authorize(
    action: &Action,
    scope: &HashSet<PartyId>,
    store: &dyn LedgerStore,
    intx_sigs: &HashMap<String, Vec<PartyId>>,
) -> Result<Result<(), Rejection>, StoreError> {
    match action {
        Action::Create(c) => Ok(require_subset(&c.signatories, scope, "create signatories")),
        Action::Fetch(f) => Ok(require_subset(&f.actors, scope, "fetch actors")),
        Action::Exercise(ex) => {
            if let Err(r) = require_subset(&ex.actors, scope, "exercise actors") {
                return Ok(Err(r));
            }
            let target_sigs = target_signatories(&ex.target, store, intx_sigs)?;
            let mut child_scope = scope.clone();
            child_scope.extend(target_sigs);
            child_scope.extend(ex.actors.iter().cloned());
            for child in &ex.consequences {
                if let Err(r) = authorize(child, &child_scope, store, intx_sigs)? {
                    return Ok(Err(r));
                }
            }
            Ok(Ok(()))
        }
    }
}

fn require_subset(required: &[PartyId], scope: &HashSet<PartyId>, what: &str) -> Result<(), Rejection> {
    for party in required {
        if !scope.contains(party) {
            return Err(reject(format!("{what}: {:?} not authorized", party)));
        }
    }
    Ok(())
}

fn target_signatories(
    target: &ContractId,
    store: &dyn LedgerStore,
    intx_sigs: &HashMap<String, Vec<PartyId>>,
) -> Result<Vec<PartyId>, StoreError> {
    if let Some(sigs) = intx_sigs.get(&target.0) {
        return Ok(sigs.clone());
    }
    // Issue #78's other half. A store failure leaves as a `StoreError` rather
    // than becoming an `Unauthorized` rejection.
    store.contract_info(target).map(|i| i.signatories)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
    use altcanton_model::{CodeRef, ContractId, NonEmpty};
    use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
    use altcanton_model::fm;
    use std::collections::HashMap;

    struct SigStore(HashMap<String, Vec<&'static str>>);
    impl LedgerStore for SigStore {
        fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
            let sigs = self.0.get(&id.0).cloned().unwrap_or_default();
            Ok(ContractInfo {
                status: ContractStatus::Active,
                signatories: sigs.into_iter().map(|s| PartyId(s.into())).collect(),
                observers: vec![],
                domain: None,
                counter: 0,
            })
        }
    }
    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    #[test]
    fn accepts_create_authorized_by_submitter_signatory() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("alice")), observers: vec![], arguments: fm!{} })
        ] };
        assert!(check_authorization(&tx, &SigStore(HashMap::new()))
            .expect("the fake store never fails").is_ok());
    }

    #[test]
    fn rejects_create_whose_signatory_did_not_authorize() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("bob")), observers: vec![], arguments: fm!{} })
        ] };
        assert!(matches!(check_authorization(&tx, &SigStore(HashMap::new())),
            Ok(Err(Rejection { reason: RejectionReason::Unauthorized(_) }))));
    }

    #[test]
    fn consequence_authorized_by_target_signatory_plus_actor() {
        // Exercise on existing c1 (signatory bob) by actor alice; consequence creates a
        // contract whose signatory is bob — authorized because scope now includes bob.
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractId("c1".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
                consequences: vec![Action::Create(Create { contract_id: ContractId("c1".into()),
                    code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p("bob")),
                    observers: vec![], arguments: fm!{} })],
            })
        ] };
        assert!(check_authorization(&tx, &store).expect("the fake store never fails").is_ok());
    }

    #[test]
    fn rejects_exercise_whose_actor_did_not_authorize() {
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractId("c1".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("carol")), choice_observers: vec![], argument: fm!{},
                consuming: false, consequences: vec![],
            })
        ] };
        assert!(check_authorization(&tx, &store).expect("the fake store never fails").is_err());
    }

    // A Fetch's required authorizers are its actors (§7.2) — same rule as Exercise.
    #[test]
    fn accepts_fetch_whose_actor_is_a_requester() {
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Fetch(Fetch { target: ContractId("c1".into()),
                actors: NonEmpty::one(p("alice")) })
        ] };
        assert!(check_authorization(&tx, &store).expect("the fake store never fails").is_ok());
    }

    #[test]
    fn rejects_fetch_whose_actor_did_not_authorize() {
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Fetch(Fetch { target: ContractId("c1".into()),
                actors: NonEmpty::one(p("carol")) })
        ] };
        assert!(check_authorization(&tx, &store).expect("the fake store never fails").is_err());
    }

    /// A store that fails every lookup. Same shape as `locks.rs`'s own, and the
    /// only way to reach the store-failure arm: `SigStore` answers for a
    /// contract it has never heard of rather than erroring.
    struct FailingStore;
    impl LedgerStore for FailingStore {
        fn contract_info(&self, _id: &ContractId) -> Result<ContractInfo, StoreError> {
            Err(StoreError::Backend("the store is broken".into()))
        }
    }

    /// §19's eighth point, on the authorization half. Resolving an exercise
    /// target's signatories is the only store read this check makes, and a
    /// failure there is not an authorization fault: nobody exceeded their
    /// authority, the node could not tell who held it.
    ///
    /// **Nothing else covers this arm.** Reverting `target_signatories` to the
    /// `map_err(|e| reject(e.to_string()))` it carried before issue #78 reddens
    /// no other test in `altcanton-validation`, `altcanton-testkit` or
    /// `altcanton-participant`, because every other store those suites pass
    /// answers rather than failing.
    #[test]
    fn a_broken_store_stops_the_node_rather_than_reading_as_unauthorized() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise { target: ContractId("c1".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false, consequences: vec![],
            })
        ] };
        let err = check_authorization(&tx, &FailingStore)
            .expect_err("a broken store stops the node");
        assert!(matches!(err, StoreError::Backend(ref m) if m == "the store is broken"), "got {err:?}");
    }
}
