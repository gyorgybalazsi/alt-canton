use crate::error::{Rejection, RejectionReason};
use crate::store::LedgerStore;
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
pub fn check_authorization(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection> {
    // Signatories of contracts created in this transaction, keyed by contract id,
    // for scope resolution.
    let mut intx_sigs: HashMap<String, Vec<PartyId>> = HashMap::new();
    index_local_signatories(&tx.roots, &mut intx_sigs);

    let root_scope: HashSet<PartyId> = tx.submitters.iter().cloned().collect();
    for action in &tx.roots {
        authorize(action, &root_scope, store, &intx_sigs)?;
    }
    Ok(())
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
) -> Result<(), Rejection> {
    match action {
        Action::Create(c) => require_subset(&c.signatories, scope, "create signatories"),
        Action::Fetch(f) => require_subset(&f.actors, scope, "fetch actors"),
        Action::Exercise(ex) => {
            require_subset(&ex.actors, scope, "exercise actors")?;
            let target_sigs = target_signatories(&ex.target, store, intx_sigs)?;
            let mut child_scope = scope.clone();
            child_scope.extend(target_sigs);
            child_scope.extend(ex.actors.iter().cloned());
            for child in &ex.consequences {
                authorize(child, &child_scope, store, intx_sigs)?;
            }
            Ok(())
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
) -> Result<Vec<PartyId>, Rejection> {
    if let Some(sigs) = intx_sigs.get(&target.0) {
        return Ok(sigs.clone());
    }
    store
        .contract_info(target)
        .map(|i| i.signatories)
        .map_err(|e| reject(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
    use altcanton_model::{CodeRef, ContractId, NonEmpty};
    use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
    use serde_json::json;
    use std::collections::HashMap;

    struct SigStore(HashMap<String, Vec<&'static str>>);
    impl LedgerStore for SigStore {
        fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
            let sigs = self.0.get(&id.0).cloned().unwrap_or_default();
            Ok(ContractInfo {
                status: ContractStatus::Active,
                signatories: sigs.into_iter().map(|s| PartyId(s.into())).collect(),
                observers: vec![],
            })
        }
    }
    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    #[test]
    fn accepts_create_authorized_by_submitter_signatory() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("alice")), observers: vec![], arguments: json!({}) })
        ] };
        assert!(check_authorization(&tx, &SigStore(HashMap::new())).is_ok());
    }

    #[test]
    fn rejects_create_whose_signatory_did_not_authorize() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("bob")), observers: vec![], arguments: json!({}) })
        ] };
        assert!(matches!(check_authorization(&tx, &SigStore(HashMap::new())),
            Err(Rejection { reason: RejectionReason::Unauthorized(_) })));
    }

    #[test]
    fn consequence_authorized_by_target_signatory_plus_actor() {
        // Exercise on existing c1 (signatory bob) by actor alice; consequence creates a
        // contract whose signatory is bob — authorized because scope now includes bob.
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractId("c1".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: json!({}),
                consuming: false,
                consequences: vec![Action::Create(Create { contract_id: ContractId("c1".into()),
                    code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p("bob")),
                    observers: vec![], arguments: json!({}) })],
            })
        ] };
        assert!(check_authorization(&tx, &store).is_ok());
    }

    #[test]
    fn rejects_exercise_whose_actor_did_not_authorize() {
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractId("c1".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("carol")), choice_observers: vec![], argument: json!({}),
                consuming: false, consequences: vec![],
            })
        ] };
        assert!(check_authorization(&tx, &store).is_err());
    }

    // A Fetch's required authorizers are its actors (§7.2) — same rule as Exercise.
    #[test]
    fn accepts_fetch_whose_actor_is_a_requester() {
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Fetch(Fetch { target: ContractId("c1".into()),
                actors: NonEmpty::one(p("alice")) })
        ] };
        assert!(check_authorization(&tx, &store).is_ok());
    }

    #[test]
    fn rejects_fetch_whose_actor_did_not_authorize() {
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Fetch(Fetch { target: ContractId("c1".into()),
                actors: NonEmpty::one(p("carol")) })
        ] };
        assert!(check_authorization(&tx, &store).is_err());
    }
}
