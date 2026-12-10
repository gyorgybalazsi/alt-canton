use crate::error::{Rejection, RejectionReason};
use crate::store::{LedgerStore, StoreError};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, PartyId};
use std::collections::{HashMap, HashSet};

fn reject(msg: impl Into<String>) -> Rejection {
    Rejection { reason: RejectionReason::Unauthorized(msg.into()) }
}

/// Authorization (§7.2), by Canton's rule. The submitters authorize every root
/// action. An exercise's consequences are authorized by the target's signatories
/// and the exercise's actors **and by no one else**: authority goes down one
/// level and is not inherited from further up. Each action's required
/// authorizers must be a subset of the authorization context in force at that
/// node.
///
/// Canton's own wording, from its ledger model's integrity page
/// (<https://docs.canton.network/overview/reference/ledger-model/integrity>,
/// "Authorization context", read 2026-11-30): "The requesters of a commit
/// authorize every top-level action of the commit. For an Exercise action, the
/// signatories of the input contract and the actors of the action jointly
/// authorize every consequence of the action." Its worked example gives node ⑥
/// the parent's input-contract signatory and the parent's actor, and nothing
/// from above them.
///
/// Canton's engine sets the same context in
/// `community/daml-lf/interpreter/src/main/scala/com/digitalasset/daml/lf/speedy/PartialTransaction.scala`,
/// `ExercisesContextInfo.authorizers` (`actingParties union signatories`), and
/// checks each node against it in `AuthorizationChecker.scala`, read on
/// 2026-11-30 at canton `3694e3f`. Its other arm, a choice's explicit
/// `choiceAuthorizers`, has no counterpart here: this language has no such
/// declaration.
///
/// Until 2026-11-30 the scope here was cumulative: a consequence also carried
/// every ancestor's context and the submitters. That let a template's code two
/// levels down act with authority its own signatories never delegated to it.
///
/// **A store failure is not a rejection**, per §19's eighth point. It leaves as a
/// `StoreError` and stops the node: nobody exceeded their authority, and a
/// participant whose store is broken cannot resolve a target's signatories.
pub fn check_authorization(tx: &Transaction, store: &dyn LedgerStore)
    -> Result<Result<(), Rejection>, StoreError>
{
    // Signatories of contracts created in this transaction, keyed by contract id,
    // for scope resolution.
    let mut intx_sigs: HashMap<String, (Vec<PartyId>, Vec<PartyId>)> = HashMap::new();
    index_local_signatories(&tx.roots, &mut intx_sigs);

    let root_scope: HashSet<PartyId> = tx.submitters.iter().cloned().collect();
    for action in &tx.roots {
        if let Err(r) = authorize(action, &root_scope, store, &intx_sigs)? {
            return Ok(Err(r));
        }
    }
    Ok(Ok(()))
}

fn index_local_signatories(actions: &[Action], out: &mut HashMap<String, (Vec<PartyId>, Vec<PartyId>)>) {
    for a in actions {
        match a {
            Action::Create(c) => { out.insert(c.contract_id.0.clone(), (c.signatories.to_vec(), c.observers.clone())); }
            Action::Exercise(ex) => index_local_signatories(&ex.consequences, out),
            Action::Fetch(_) => {}
        }
    }
}

fn authorize(
    action: &Action,
    scope: &HashSet<PartyId>,
    store: &dyn LedgerStore,
    intx_sigs: &HashMap<String, (Vec<PartyId>, Vec<PartyId>)>,
) -> Result<Result<(), Rejection>, StoreError> {
    match action {
        Action::Create(c) => Ok(require_subset(&c.signatories, scope, "create signatories")),
        Action::Fetch(f) => {
            if let Err(r) = require_subset(&f.actors, scope, "fetch actors") {
                return Ok(Err(r));
            }
            // A fetch's actors are the authorizers who are stakeholders of its target, so
            // an actor who is not one claims an authority the fetch never needed (design
            // 2026-12-04 A2, after Canton's `insertFetch`). `NonEmpty` keeps one at least.
            let (sigs, obs) = target_stakeholders(&f.target, store, intx_sigs)?;
            let stakeholders: HashSet<PartyId> = sigs.into_iter().chain(obs).collect();
            Ok(require_subset(&f.actors, &stakeholders, "fetch actors as stakeholders of the target"))
        }
        Action::Exercise(ex) => {
            if let Err(r) = require_subset(&ex.actors, scope, "exercise actors") {
                return Ok(Err(r));
            }
            // The consequences' context is exactly this exercise's target
            // signatories and actors. `scope` is deliberately not carried down.
            let child_scope: HashSet<PartyId> = target_signatories(&ex.target, store, intx_sigs)?
                .into_iter()
                .chain(ex.actors.iter().cloned())
                .collect();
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
    intx_sigs: &HashMap<String, (Vec<PartyId>, Vec<PartyId>)>,
) -> Result<Vec<PartyId>, StoreError> {
    target_stakeholders(target, store, intx_sigs).map(|(sigs, _)| sigs)
}

/// The target's signatories and observers, from this transaction's creates first.
fn target_stakeholders(
    target: &ContractId,
    store: &dyn LedgerStore,
    intx_sigs: &HashMap<String, (Vec<PartyId>, Vec<PartyId>)>,
) -> Result<(Vec<PartyId>, Vec<PartyId>), StoreError> {
    if let Some(parties) = intx_sigs.get(&target.0) {
        return Ok(parties.clone());
    }
    // Issue #78's other half. A store failure leaves as a `StoreError` rather
    // than becoming an `Unauthorized` rejection.
    store.contract_info(target).map(|i| (i.signatories, i.observers))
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
            Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("alice")), observers: vec![], arguments: fm!{} })
        ] };
        assert!(check_authorization(&tx, &SigStore(HashMap::new()))
            .expect("the fake store never fails").is_ok());
    }

    #[test]
    fn rejects_create_whose_signatory_did_not_authorize() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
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
                consequences: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c1".into()),
                    code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p("bob")),
                    observers: vec![], arguments: fm!{} })],
                    interface: None,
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
                interface: None,
            })
        ] };
        assert!(check_authorization(&tx, &store).expect("the fake store never fails").is_err());
    }

    // A Fetch's required authorizers are its actors (§7.2) — same rule as Exercise.
    #[test]
    fn accepts_fetch_whose_actor_is_a_requester() {
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["alice"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Fetch(Fetch { target: ContractId("c1".into()),
                actors: NonEmpty::one(p("alice")), interface: None })
        ] };
        assert!(check_authorization(&tx, &store).expect("the fake store never fails").is_ok());
    }

    #[test]
    fn rejects_fetch_whose_actor_did_not_authorize() {
        // carol is a stakeholder, so only the requester rule can reject this.
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["carol"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Fetch(Fetch { target: ContractId("c1".into()),
                actors: NonEmpty::one(p("carol")), interface: None })
        ] };
        assert!(check_authorization(&tx, &store).expect("the fake store never fails").is_err());
    }

    /// A fetch's actors are stakeholders of its target (design 2026-12-04 A2, after
    /// Canton's `insertFetch`). Alice is the requester, so only the stakeholder rule can
    /// reject this: c1's only stakeholder is bob.
    #[test]
    fn rejects_fetch_whose_actor_is_not_a_stakeholder_of_the_target() {
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Fetch(Fetch { target: ContractId("c1".into()),
                actors: NonEmpty::one(p("alice")), interface: None })
        ] };
        let r = check_authorization(&tx, &store).expect("the fake store never fails");
        assert!(matches!(r, Err(Rejection { reason: RejectionReason::Unauthorized(ref m) })
            if m.contains("stakeholders")), "got {r:?}");
    }

    /// A contract this transaction creates answers from the create, observers included:
    /// alice observes the new c0, so she may fetch it.
    #[test]
    fn accepts_fetch_by_an_observer_of_a_contract_created_in_the_transaction() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice"), p("bob")], roots: vec![
            Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()),
                code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p("bob")),
                observers: vec![p("alice")], arguments: fm!{} }),
            Action::Fetch(Fetch { target: ContractId("c0".into()), actors: NonEmpty::one(p("alice")), interface: None }),
        ] };
        assert!(check_authorization(&tx, &SigStore(HashMap::new())).expect("the fake store never fails").is_ok());
    }

    /// The rule that changed on 2026-11-30. Alice submits and exercises `Do` on c1,
    /// whose only signatory is alice. Inside it she exercises `Do` on c2, whose
    /// signatory is carol. c2's body then creates a contract signed by bob. Bob is
    /// a second submitter, so under the old cumulative scope bob's authority reached
    /// the inner create. Under Canton's rule the inner create's context is c2's
    /// signatories and the inner actors, {carol, alice}, so bob is missing.
    #[test]
    fn a_submitters_authority_does_not_reach_below_the_first_level() {
        let store = SigStore(HashMap::from([
            ("c1".to_string(), vec!["alice"]),
            ("c2".to_string(), vec!["carol"]),
        ]));
        let inner_create = |sig: &str| Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c9".into()),
            code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p(sig)),
            observers: vec![], arguments: fm!{} });
        let tx = |sig: &str| Transaction { seed: altcanton_model::Seed::ZERO,
            submitters: vec![p("alice"), p("bob")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractId("c1".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
                consequences: vec![Action::Exercise(Exercise {
                    target: ContractId("c2".into()), choice: "Do".into(),
                    actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                    consuming: false, consequences: vec![inner_create(sig)],
                    interface: None,
                })],
                interface: None,
            })
        ] };
        assert!(matches!(check_authorization(&tx("bob"), &store).expect("the fake store never fails"),
            Err(Rejection { reason: RejectionReason::Unauthorized(_) })),
            "bob's authority as a submitter must not reach a consequence two levels down");
        // The control: the same tree, with the inner create signed by c2's own
        // signatory, is accepted. So the rejection above is about bob alone.
        assert!(check_authorization(&tx("carol"), &store).expect("the fake store never fails").is_ok());
    }

    /// The same rule one level further in. The outer exercise's target signatory
    /// (dave, on c1) authorizes c1's consequences, but not the consequences of an
    /// exercise nested inside them.
    #[test]
    fn a_grandparent_targets_signatory_does_not_reach_a_grandchild() {
        let store = SigStore(HashMap::from([
            ("c1".to_string(), vec!["dave"]),
            ("c2".to_string(), vec!["carol"]),
        ]));
        let tx = |sig: &str| Transaction { seed: altcanton_model::Seed::ZERO,
            submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractId("c1".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
                consequences: vec![Action::Exercise(Exercise {
                    target: ContractId("c2".into()), choice: "Do".into(),
                    actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                    consuming: false,
                    consequences: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c9".into()),
                        code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p(sig)),
                        observers: vec![], arguments: fm!{} })],
                        interface: None,
                })],
                interface: None,
            })
        ] };
        assert!(check_authorization(&tx("dave"), &store).expect("the fake store never fails").is_err(),
            "dave signed c1, not c2, so his authority stops at c1's consequences");
        assert!(check_authorization(&tx("carol"), &store).expect("the fake store never fails").is_ok());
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
                interface: None,
            })
        ] };
        let err = check_authorization(&tx, &FailingStore)
            .expect_err("a broken store stops the node");
        assert!(matches!(err, StoreError::Backend(ref m) if m == "the store is broken"), "got {err:?}");
    }
}
