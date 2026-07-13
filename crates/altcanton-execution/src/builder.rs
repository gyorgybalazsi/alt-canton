use altcanton_model::transaction::{Action, Create, Exercise, Fetch, ContractRef, Transaction};
use altcanton_model::{CodeRef, LocalId, PartyId};
use std::collections::HashMap;

#[derive(Clone)]
pub struct LocalContract {
    pub code_ref: CodeRef,
    pub arguments: serde_json::Value,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
}

pub struct PartialTx {
    submitters: Vec<PartyId>,
    seed: altcanton_model::Seed,
    frames: Vec<Vec<Action>>,
    next_local: u32,
    locals: HashMap<u32, LocalContract>,
}

impl PartialTx {
    pub fn new(submitters: Vec<PartyId>, seed: altcanton_model::Seed) -> Self {
        Self { submitters, seed, frames: Vec::new(), next_local: 0, locals: HashMap::new() }
    }
    pub fn push_frame(&mut self) { self.frames.push(Vec::new()); }
    pub fn pop_frame(&mut self) -> Vec<Action> { self.frames.pop().expect("frame underflow") }
    fn top(&mut self) -> &mut Vec<Action> { self.frames.last_mut().expect("no active frame") }

    pub fn record_create(&mut self, code_ref: CodeRef, arguments: serde_json::Value,
        signatories: Vec<PartyId>, observers: Vec<PartyId>) -> LocalId {
        let id = LocalId(self.next_local);
        self.next_local += 1;
        self.locals.insert(id.0, LocalContract {
            code_ref: code_ref.clone(), arguments: arguments.clone(),
            signatories: signatories.clone(), observers: observers.clone(),
        });
        self.top().push(Action::Create(Create { local_id: id, code_ref, signatories, observers, arguments }));
        id
    }
    pub fn record_fetch(&mut self, target: ContractRef, actors: Vec<PartyId>) {
        self.top().push(Action::Fetch(Fetch { target, actors }));
    }
    // Args mirror the `Exercise` action fields 1:1; grouping them into a struct isn't worth it.
    #[allow(clippy::too_many_arguments)]
    pub fn record_exercise(&mut self, target: ContractRef, choice: String, actors: Vec<PartyId>,
        choice_observers: Vec<PartyId>, argument: serde_json::Value, consuming: bool, consequences: Vec<Action>) {
        self.top().push(Action::Exercise(Exercise { target, choice, actors, choice_observers, argument, consuming, consequences }));
    }
    pub fn local(&self, id: LocalId) -> Option<&LocalContract> { self.locals.get(&id.0) }
    pub fn finish(mut self) -> Transaction {
        assert_eq!(self.frames.len(), 1, "finish requires exactly the root frame");
        Transaction { seed: self.seed, submitters: self.submitters, roots: self.frames.pop().unwrap() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    #[test]
    fn root_create_becomes_a_root_action() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed::ZERO);
        b.push_frame();
        let id = b.record_create(CodeRef("counter#Counter".into()), json!({"n":0}), vec![p("alice")], vec![]);
        assert_eq!(id, LocalId(0));
        let tx = b.finish();
        assert_eq!(tx.roots.len(), 1);
        assert!(matches!(tx.roots[0], Action::Create(_)));
    }

    #[test]
    fn nested_frame_nests_consequences() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed::ZERO);
        b.push_frame();                       // root
        b.push_frame();                       // exercise body
        b.record_create(CodeRef("counter#Counter".into()), json!({"n":1}), vec![p("alice")], vec![]);
        let consequences = b.pop_frame();     // pull the body out
        b.record_exercise(ContractRef::Existing(altcanton_model::ContractId("0#0".into())),
            "Increment".into(), vec![p("alice")], vec![], json!({}), true, consequences);
        let tx = b.finish();
        assert_eq!(tx.roots.len(), 1);
        match &tx.roots[0] {
            Action::Exercise(ex) => { assert_eq!(ex.consequences.len(), 1); }
            _ => panic!("expected exercise root"),
        }
    }

    #[test]
    fn local_lookup_returns_recorded_contract() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed::ZERO);
        b.push_frame();
        let id = b.record_create(CodeRef("counter#Counter".into()), json!({"n":5}), vec![p("bob")], vec![p("alice")]);
        let lc = b.local(id).unwrap();
        assert_eq!(lc.signatories, vec![p("bob")]);
        assert_eq!(lc.arguments, json!({"n":5}));
    }
}
