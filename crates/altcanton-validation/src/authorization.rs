use crate::error::{Rejection, RejectionReason};
use crate::store::LedgerStore;
use altcanton_model::transaction::{Action, ContractRef, Transaction};
use altcanton_model::{LocalId, PartyId};
use std::collections::{HashMap, HashSet};

fn reject(msg: impl Into<String>) -> Rejection {
    Rejection { reason: RejectionReason::Unauthorized(msg.into()) }
}

/// Authorization (§7.2). The authorization scope starts as the submitters;
/// descending into an exercise's consequences adds the target's signatories and
/// the exercise's actors. Each action's required authorizers must be a subset of
/// the scope in force at that node.
pub fn check_authorization(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection> {
    // Signatories of Locals created in this transaction, for scope resolution.
    let mut local_sigs: HashMap<u32, Vec<PartyId>> = HashMap::new();
    index_local_signatories(&tx.roots, &mut local_sigs);

    let root_scope: HashSet<PartyId> = tx.submitters.iter().cloned().collect();
    for action in &tx.roots {
        authorize(action, &root_scope, store, &local_sigs)?;
    }
    Ok(())
}

fn index_local_signatories(actions: &[Action], out: &mut HashMap<u32, Vec<PartyId>>) {
    for a in actions {
        match a {
            Action::Create(c) => { out.insert(c.local_id.0, c.signatories.clone()); }
            Action::Exercise(ex) => index_local_signatories(&ex.consequences, out),
            Action::Fetch(_) => {}
        }
    }
}

fn authorize(
    action: &Action,
    scope: &HashSet<PartyId>,
    store: &dyn LedgerStore,
    local_sigs: &HashMap<u32, Vec<PartyId>>,
) -> Result<(), Rejection> {
    match action {
        Action::Create(c) => require_subset(&c.signatories, scope, "create signatories"),
        Action::Fetch(f) => require_subset(&f.actors, scope, "fetch actors"),
        Action::Exercise(ex) => {
            require_subset(&ex.actors, scope, "exercise actors")?;
            let target_sigs = target_signatories(&ex.target, store, local_sigs)?;
            let mut child_scope = scope.clone();
            child_scope.extend(target_sigs);
            child_scope.extend(ex.actors.iter().cloned());
            for child in &ex.consequences {
                authorize(child, &child_scope, store, local_sigs)?;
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
    target: &ContractRef,
    store: &dyn LedgerStore,
    local_sigs: &HashMap<u32, Vec<PartyId>>,
) -> Result<Vec<PartyId>, Rejection> {
    match target {
        ContractRef::Local(LocalId(n)) => Ok(local_sigs.get(n).cloned().unwrap_or_default()),
        ContractRef::Existing(cid) => store
            .contract_info(cid)
            .map(|i| i.signatories)
            .map_err(|e| reject(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
    use altcanton_model::{CodeRef, ContractId};
    use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Fetch, Transaction};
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
            Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
                signatories: vec![p("alice")], observers: vec![], arguments: json!({}) })
        ] };
        assert!(check_authorization(&tx, &SigStore(HashMap::new())).is_ok());
    }

    #[test]
    fn rejects_create_whose_signatory_did_not_authorize() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
                signatories: vec![p("bob")], observers: vec![], arguments: json!({}) })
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
                target: ContractRef::Existing(ContractId("c1".into())), choice: "Do".into(),
                actors: vec![p("alice")], choice_observers: vec![], argument: json!({}),
                consuming: false,
                consequences: vec![Action::Create(Create { local_id: LocalId(1),
                    code_ref: CodeRef("m#T".into()), signatories: vec![p("bob")],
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
                target: ContractRef::Existing(ContractId("c1".into())), choice: "Do".into(),
                actors: vec![p("carol")], choice_observers: vec![], argument: json!({}),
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
            Action::Fetch(Fetch { target: ContractRef::Existing(ContractId("c1".into())),
                actors: vec![p("alice")] })
        ] };
        assert!(check_authorization(&tx, &store).is_ok());
    }

    #[test]
    fn rejects_fetch_whose_actor_did_not_authorize() {
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Fetch(Fetch { target: ContractRef::Existing(ContractId("c1".into())),
                actors: vec![p("carol")] })
        ] };
        assert!(check_authorization(&tx, &store).is_err());
    }
}
