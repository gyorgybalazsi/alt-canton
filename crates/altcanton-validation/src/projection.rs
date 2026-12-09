use crate::store::{LedgerStore, StoreError};
use crate::view::Role;
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, PartyId};
use std::collections::{BTreeMap, HashMap};

pub struct ProjectedAction {
    pub preorder_index: usize,
    pub informees: Vec<PartyId>,
}

/// Informee set per action (§7.3): create -> stakeholders; exercise ->
/// signatories(target) ∪ actors ∪ choice_observers, and for a **consuming**
/// exercise also observers(target); fetch -> signatories(target) ∪ actors.
///
/// A consuming exercise ends the contract's life, so every stakeholder sees it.
/// Without that an observer would hold the contract active for ever, and the
/// union of the participants' projections would contain one contract both
/// active and archived — which is not a ledger.
pub fn informees(tx: &Transaction, store: &dyn LedgerStore) -> Result<Vec<ProjectedAction>, StoreError> {
    let local_sigs = index_local_stakeholders(tx);
    let mut out = Vec::new();
    for (idx, action) in tx.preorder() {
        out.push(ProjectedAction {
            preorder_index: idx,
            informees: action_informees(action, store, &local_sigs)?,
        });
    }
    Ok(out)
}

/// The preorder indices a party witnesses: it is an informee of the action or of
/// an ancestor in the tree. Divulgence arises here (§7.3). Uses the *same* preorder
/// indexing as `informees` (an explicit shared counter over the depth-first walk).
pub fn projection_for(party: &PartyId, tx: &Transaction, store: &dyn LedgerStore) -> Result<Vec<usize>, StoreError> {
    let local_sigs = index_local_stakeholders(tx);
    let mut counter = 0usize;
    let mut out = Vec::new();
    for root in &tx.roots {
        walk_indexed(root, party, false, store, &local_sigs, &mut counter, &mut out)?;
    }
    Ok(out)
}

fn walk_indexed(
    action: &Action,
    party: &PartyId,
    ancestor_witnessed: bool,
    store: &dyn LedgerStore,
    local_sigs: &LocalIndex,
    counter: &mut usize,
    out: &mut Vec<usize>,
) -> Result<(), StoreError> {
    let idx = *counter;
    *counter += 1;
    let set = action_informees(action, store, local_sigs)?;
    let witnessed = ancestor_witnessed || set.contains(party);
    if witnessed {
        out.push(idx);
    }
    if let Action::Exercise(ex) = action {
        for child in &ex.consequences {
            walk_indexed(child, party, witnessed, store, local_sigs, counter, out)?;
        }
    }
    Ok(())
}

pub(crate) fn action_informees(
    action: &Action,
    store: &dyn LedgerStore,
    local_sigs: &LocalIndex,
) -> Result<Vec<PartyId>, StoreError> {
    Ok(match action {
        Action::Create(c) => dedup([c.signatories.to_vec(), c.observers.clone()].concat()),
        Action::Fetch(f) => dedup([target_signatories(&f.target, store, local_sigs)?, f.actors.to_vec()].concat()),
        Action::Exercise(ex) => {
            let mut parties = target_signatories(&ex.target, store, local_sigs)?;
            if ex.consuming {
                parties.extend(target_observers(&ex.target, store, local_sigs)?);
            }
            parties.extend(ex.actors.clone());
            parties.extend(ex.choice_observers.clone());
            dedup(parties)
        }
    })
}

/// The parties with authority over an action (§6.2 of the 3d design): a
/// create's signatories, and an exercise's or fetch's target signatories
/// together with its actors. `action_informees` says who *sees* an action and
/// this says who *confirms* it; §6.1's fold predicate compares both at once,
/// which is why they sit together.
pub(crate) fn action_confirmers(
    action: &Action,
    store: &dyn LedgerStore,
    local_sigs: &LocalIndex,
) -> Result<Vec<PartyId>, StoreError> {
    Ok(match action {
        Action::Create(c) => dedup(c.signatories.to_vec()),
        Action::Exercise(ex) => exercise_authority(&target_signatories(&ex.target, store, local_sigs)?, &ex.actors),
        Action::Fetch(f) =>
            dedup([target_signatories(&f.target, store, local_sigs)?, f.actors.to_vec()].concat()),
    })
}

/// The authority an exercise carries: its target's signatories and its actors,
/// in that order, without repeats. It is an exercise's confirmers here, and the
/// interpreter gives a choice body exactly this as its context. One function,
/// because check 6's gap rule rests on their agreement: a hosted authorizer of
/// a child sits in its parent's context, so it confirms the parent. A party
/// added to one and not the other would break that premise with no test red.
pub fn exercise_authority(signatories: &[PartyId], actors: &[PartyId]) -> Vec<PartyId> {
    dedup([signatories, actors].concat())
}

/// One action's informees, each with its role (§6.2). `BTreeMap` so two actions'
/// maps compare as maps rather than as orders: §6.1's fold predicate is equality.
///
/// `decompose` builds a view's declared map with this, and §9's check 7
/// recomputes it with this. One function, so a recomputation cannot disagree
/// with the construction by reading the rule differently.
pub(crate) fn action_roles(
    action: &Action,
    store: &dyn LedgerStore,
    local_sigs: &LocalIndex,
) -> Result<BTreeMap<PartyId, Role>, StoreError> {
    let informees = action_informees(action, store, local_sigs)?;
    let confirmers = action_confirmers(action, store, local_sigs)?;
    let mut roles: BTreeMap<PartyId, Role> =
        informees.into_iter().map(|p| (p, Role::Plain)).collect();
    // Every confirmer is an informee by construction, for all three kinds. The
    // insert covers it either way rather than asserting a fact this function
    // does not own.
    for p in confirmers { roles.insert(p, Role::Confirming); }
    Ok(roles)
}

/// Stakeholders of a contract, as recorded on its create.
pub struct LocalStakeholders {
    pub(crate) signatories: Vec<PartyId>,
    pub(crate) observers: Vec<PartyId>,
}

/// Contracts this transaction creates, so an action targeting one resolves its
/// stakeholders without asking the store — the store has never heard of it.
pub type LocalIndex = HashMap<String, LocalStakeholders>;

pub fn index_local_stakeholders(tx: &Transaction) -> LocalIndex {
    fn rec(actions: &[Action], out: &mut LocalIndex) {
        for a in actions {
            match a {
                Action::Create(c) => {
                    out.insert(c.contract_id.0.clone(), LocalStakeholders {
                        signatories: c.signatories.to_vec(),
                        observers: c.observers.clone(),
                    });
                }
                Action::Exercise(ex) => rec(&ex.consequences, out),
                Action::Fetch(_) => {}
            }
        }
    }
    let mut m = HashMap::new();
    rec(&tx.roots, &mut m);
    m
}

fn target_signatories(
    target: &ContractId,
    store: &dyn LedgerStore,
    local: &LocalIndex,
) -> Result<Vec<PartyId>, StoreError> {
    if let Some(s) = local.get(&target.0) {
        return Ok(s.signatories.clone());
    }
    store.contract_info(target).map(|i| i.signatories)
}

fn target_observers(
    target: &ContractId,
    store: &dyn LedgerStore,
    local: &LocalIndex,
) -> Result<Vec<PartyId>, StoreError> {
    if let Some(s) = local.get(&target.0) {
        return Ok(s.observers.clone());
    }
    store.contract_info(target).map(|i| i.observers)
}

fn dedup(mut v: Vec<PartyId>) -> Vec<PartyId> {
    let mut seen = std::collections::HashSet::new();
    v.retain(|p| seen.insert(p.clone()));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
    use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
    use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
    use altcanton_model::fm;

    struct EmptyStore;
    impl LedgerStore for EmptyStore {
        fn contract_info(&self, _: &ContractId) -> Result<ContractInfo, StoreError> {
            Ok(ContractInfo { status: ContractStatus::Active, signatories: vec![PartyId("bob".into())], observers: vec![], domain: None, counter: 0 })
        }
    }
    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    #[test]
    fn create_informees_are_its_stakeholders() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("alice")), observers: vec![p("carol")], arguments: fm!{} })
        ] };
        let inf = informees(&tx, &EmptyStore).unwrap();
        assert_eq!(inf.len(), 1);
        let mut got = inf[0].informees.clone();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got, vec![p("alice"), p("carol")]);
    }

    // A consuming exercise ends the contract's life, so every stakeholder must
    // see it — signatories and observers alike (§7.3). Otherwise an observer
    // holds the contract active for ever and the union of the participants'
    // projections contains it both active and archived.
    #[test]
    fn consuming_exercise_informs_the_targets_observers() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("alice")), observers: vec![p("bob")], arguments: fm!{} }),
            Action::Exercise(Exercise {
                target: ContractId("c0".into()), choice: "Archive".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: true, consequences: vec![],
                interface: None,
            }),
        ] };
        let inf = informees(&tx, &EmptyStore).unwrap();
        let mut got = inf[1].informees.clone();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got, vec![p("alice"), p("bob")]);
        // And so the observer witnesses the archival.
        assert_eq!(projection_for(&p("bob"), &tx, &EmptyStore).unwrap(), vec![0, 1]);
    }

    // A non-consuming exercise leaves the contract alive, so an observer learns
    // nothing from it and is not an informee.
    #[test]
    fn non_consuming_exercise_does_not_inform_the_targets_observers() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("alice")), observers: vec![p("bob")], arguments: fm!{} }),
            Action::Exercise(Exercise {
                target: ContractId("c0".into()), choice: "Touch".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false, consequences: vec![],
                interface: None,
            }),
        ] };
        let inf = informees(&tx, &EmptyStore).unwrap();
        assert_eq!(inf[1].informees, vec![p("alice")]);
        // bob witnesses the create only.
        assert_eq!(projection_for(&p("bob"), &tx, &EmptyStore).unwrap(), vec![0]);
    }

    #[test]
    fn witness_of_ancestor_sees_descendant_via_divulgence() {
        // Root exercise on c1 (EmptyStore reports its signatory as bob) by actor alice;
        // its consequence create has signatory CAROL, who is NOT an informee of the root.
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractId("c1".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
                consequences: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c2".into()),
                    code_ref: CodeRef::new("m", "T"), signatories: NonEmpty::one(p("carol")),
                    observers: vec![], arguments: fm!{} })],
                    interface: None,
            })
        ] };
        // alice (root actor) witnesses index 0 and, by divulgence, its descendant index 1.
        assert_eq!(projection_for(&p("alice"), &tx, &EmptyStore).unwrap(), vec![0, 1]);
        // carol is a stakeholder only of the consequence, so she witnesses index 1 alone.
        assert_eq!(projection_for(&p("carol"), &tx, &EmptyStore).unwrap(), vec![1]);
    }

    // Fetch informees are SIGNATORY(target) ∪ ACTED (§7.3). Like an exercise, the
    // target's signatories count; unlike an exercise, a fetch has no choice observers.
    #[test]
    fn fetch_informees_are_target_signatories_and_actors() {
        // create local0 (signatory bob), then fetch it with actor alice.
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("bob")), observers: vec![], arguments: fm!{} }),
            Action::Fetch(Fetch { target: ContractId("c0".into()), actors: NonEmpty::one(p("alice")), interface: None }),
        ] };
        let inf = informees(&tx, &EmptyStore).unwrap();
        // index 1 is the fetch; its informees are {bob (target sig), alice (actor)}.
        let mut got = inf[1].informees.clone();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got, vec![p("alice"), p("bob")]);
    }

    // A fetch is a primary divulgence source: an ancestor-witness of the fetch sees
    // the fetched contract even when it is not one of the fetch's own informees.
    #[test]
    fn witness_of_ancestor_sees_fetch_via_divulgence() {
        // create local0 (signatory bob); exercise it (actor alice, non-consuming) with a
        // consequence that fetches local0 with actor bob. alice is an informee of the
        // exercise but NOT of the fetch (fetch informees = {bob}), yet witnesses it.
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("bob")), observers: vec![], arguments: fm!{} }),
            Action::Exercise(Exercise { target: ContractId("c0".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
                consequences: vec![Action::Fetch(Fetch {
                    target: ContractId("c0".into()), actors: NonEmpty::one(p("bob")), interface: None })], interface: None }),
        ] };
        // Preorder: 0 = create, 1 = exercise, 2 = fetch (consequence of 1).
        // alice: not a stakeholder of create(0); informee of exercise(1); witnesses
        // fetch(2) by divulgence from its ancestor exercise.
        assert_eq!(projection_for(&p("alice"), &tx, &EmptyStore).unwrap(), vec![1, 2]);
    }
}
