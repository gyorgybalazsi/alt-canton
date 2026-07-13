use crate::store::{LedgerStore, StoreError};
use altcanton_model::transaction::{Action, ContractRef, Transaction};
use altcanton_model::{LocalId, PartyId};
use std::collections::HashMap;

pub struct ProjectedAction {
    pub preorder_index: usize,
    pub informees: Vec<PartyId>,
}

/// Informee set per action (§7.3): create -> stakeholders; exercise ->
/// signatories(target) ∪ actors ∪ choice_observers; fetch -> signatories(target) ∪ actors.
pub fn informees(tx: &Transaction, store: &dyn LedgerStore) -> Result<Vec<ProjectedAction>, StoreError> {
    let local_sigs = index_local_signatories(tx);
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
    let local_sigs = index_local_signatories(tx);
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
    local_sigs: &HashMap<u32, Vec<PartyId>>,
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

fn action_informees(
    action: &Action,
    store: &dyn LedgerStore,
    local_sigs: &HashMap<u32, Vec<PartyId>>,
) -> Result<Vec<PartyId>, StoreError> {
    Ok(match action {
        Action::Create(c) => dedup([c.signatories.clone(), c.observers.clone()].concat()),
        Action::Fetch(f) => dedup([target_signatories(&f.target, store, local_sigs)?, f.actors.clone()].concat()),
        Action::Exercise(ex) => dedup([
            target_signatories(&ex.target, store, local_sigs)?,
            ex.actors.clone(),
            ex.choice_observers.clone(),
        ].concat()),
    })
}

fn index_local_signatories(tx: &Transaction) -> HashMap<u32, Vec<PartyId>> {
    fn rec(actions: &[Action], out: &mut HashMap<u32, Vec<PartyId>>) {
        for a in actions {
            match a {
                Action::Create(c) => { out.insert(c.local_id.0, c.signatories.clone()); }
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
    target: &ContractRef,
    store: &dyn LedgerStore,
    local_sigs: &HashMap<u32, Vec<PartyId>>,
) -> Result<Vec<PartyId>, StoreError> {
    match target {
        ContractRef::Local(LocalId(n)) => Ok(local_sigs.get(n).cloned().unwrap_or_default()),
        ContractRef::Existing(cid) => store.contract_info(cid).map(|i| i.signatories),
    }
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
    use altcanton_model::{CodeRef, ContractId, LocalId, PartyId};
    use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Fetch, Transaction};
    use serde_json::json;

    struct EmptyStore;
    impl LedgerStore for EmptyStore {
        fn contract_info(&self, _: &ContractId) -> Result<ContractInfo, StoreError> {
            Ok(ContractInfo { status: ContractStatus::Active, signatories: vec![PartyId("bob".into())], observers: vec![] })
        }
    }
    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    #[test]
    fn create_informees_are_its_stakeholders() {
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
                signatories: vec![p("alice")], observers: vec![p("carol")], arguments: json!({}) })
        ] };
        let inf = informees(&tx, &EmptyStore).unwrap();
        assert_eq!(inf.len(), 1);
        let mut got = inf[0].informees.clone();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got, vec![p("alice"), p("carol")]);
    }

    #[test]
    fn witness_of_ancestor_sees_descendant_via_divulgence() {
        // Root exercise on c1 (EmptyStore reports its signatory as bob) by actor alice;
        // its consequence create has signatory CAROL, who is NOT an informee of the root.
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractRef::Existing(ContractId("c1".into())), choice: "Do".into(),
                actors: vec![p("alice")], choice_observers: vec![], argument: json!({}),
                consuming: false,
                consequences: vec![Action::Create(Create { local_id: LocalId(1),
                    code_ref: CodeRef("m#T".into()), signatories: vec![p("carol")],
                    observers: vec![], arguments: json!({}) })],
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
            Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
                signatories: vec![p("bob")], observers: vec![], arguments: json!({}) }),
            Action::Fetch(Fetch { target: ContractRef::Local(LocalId(0)), actors: vec![p("alice")] }),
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
            Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
                signatories: vec![p("bob")], observers: vec![], arguments: json!({}) }),
            Action::Exercise(Exercise { target: ContractRef::Local(LocalId(0)), choice: "Do".into(),
                actors: vec![p("alice")], choice_observers: vec![], argument: json!({}),
                consuming: false,
                consequences: vec![Action::Fetch(Fetch {
                    target: ContractRef::Local(LocalId(0)), actors: vec![p("bob")] })] }),
        ] };
        // Preorder: 0 = create, 1 = exercise, 2 = fetch (consequence of 1).
        // alice: not a stakeholder of create(0); informee of exercise(1); witnesses
        // fetch(2) by divulgence from its ancestor exercise.
        assert_eq!(projection_for(&p("alice"), &tx, &EmptyStore).unwrap(), vec![1, 2]);
    }
}
