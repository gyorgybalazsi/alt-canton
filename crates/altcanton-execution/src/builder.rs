use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, LoweringError, derive_contract_id};
use altcanton_model::fieldmap::{canonical_bytes, lower};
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
    locals: HashMap<String, LocalContract>,
}

impl PartialTx {
    pub fn new(submitters: Vec<PartyId>, seed: altcanton_model::Seed) -> Self {
        Self { submitters, seed, frames: Vec::new(), next_local: 0, locals: HashMap::new() }
    }
    pub fn push_frame(&mut self) { self.frames.push(Vec::new()); }
    pub fn pop_frame(&mut self) -> Vec<Action> { self.frames.pop().expect("frame underflow") }
    fn top(&mut self) -> &mut Vec<Action> { self.frames.last_mut().expect("no active frame") }

    pub fn record_create(&mut self, code_ref: CodeRef, arguments: serde_json::Value,
        signatories: NonEmpty<PartyId>, observers: Vec<PartyId>) -> Result<ContractId, LoweringError> {
        let create_index = self.next_local;
        self.next_local += 1;
        let canon = canonical_bytes(&lower(&arguments)?);
        let cid = derive_contract_id(&self.seed, create_index, &code_ref, &canon, &signatories, &observers);
        self.locals.insert(cid.0.clone(), LocalContract {
            code_ref: code_ref.clone(), arguments: arguments.clone(),
            signatories: signatories.to_vec(), observers: observers.clone(),
        });
        self.top().push(Action::Create(Create {
            contract_id: cid.clone(), code_ref, signatories, observers, arguments }));
        Ok(cid)
    }
    pub fn record_fetch(&mut self, target: ContractId, actors: NonEmpty<PartyId>) {
        self.top().push(Action::Fetch(Fetch { target, actors }));
    }
    // Args mirror the `Exercise` action fields 1:1; grouping them into a struct isn't worth it.
    #[allow(clippy::too_many_arguments)]
    pub fn record_exercise(&mut self, target: ContractId, choice: String, actors: NonEmpty<PartyId>,
        choice_observers: Vec<PartyId>, argument: serde_json::Value, consuming: bool, consequences: Vec<Action>) {
        self.top().push(Action::Exercise(Exercise { target, choice, actors, choice_observers, argument, consuming, consequences }));
    }
    pub fn local(&self, id: &ContractId) -> Option<&LocalContract> { self.locals.get(&id.0) }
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
        let id = b.record_create(CodeRef::new("counter", "Counter"), json!({"n":0}), NonEmpty::one(p("alice")), vec![]).unwrap();
        assert_eq!(id.0.len(), 64);
        let tx = b.finish();
        assert_eq!(tx.roots.len(), 1);
        assert!(matches!(tx.roots[0], Action::Create(_)));
    }

    #[test]
    fn nested_frame_nests_consequences() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed::ZERO);
        b.push_frame();                       // root
        b.push_frame();                       // exercise body
        b.record_create(CodeRef::new("counter", "Counter"), json!({"n":1}), NonEmpty::one(p("alice")), vec![]).unwrap();
        let consequences = b.pop_frame();     // pull the body out
        b.record_exercise(altcanton_model::ContractId("0#0".into()),
            "Increment".into(), NonEmpty::one(p("alice")), vec![], json!({}), true, consequences);
        let tx = b.finish();
        assert_eq!(tx.roots.len(), 1);
        match &tx.roots[0] {
            Action::Exercise(ex) => { assert_eq!(ex.consequences.len(), 1); }
            _ => panic!("expected exercise root"),
        }
    }

    #[test]
    fn record_create_mints_content_addressed_id_and_is_referenceable() {
        use altcanton_model::Seed;
        let mut b = PartialTx::new(vec![p("alice")], Seed([3u8; 32]));
        b.push_frame();
        let id = b.record_create(CodeRef::new("m", "T"), json!({"n": 1}), NonEmpty::one(p("alice")), vec![]).unwrap();
        // id is the 64-char hex SHA-256, not "local:0" / "0#0"
        assert_eq!(id.0.len(), 64);
        assert!(id.0.chars().all(|c| c.is_ascii_hexdigit()));
        // the in-tx table is keyed by the real id now
        assert!(b.local(&id).is_some());
        // a second identical create at index 1 gets a different id
        let id2 = b.record_create(CodeRef::new("m", "T"), json!({"n": 1}), NonEmpty::one(p("alice")), vec![]).unwrap();
        assert_ne!(id, id2);
    }

    #[test]
    fn local_lookup_returns_recorded_contract() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed::ZERO);
        b.push_frame();
        let id = b.record_create(CodeRef::new("counter", "Counter"), json!({"n":5}), NonEmpty::one(p("bob")), vec![p("alice")]).unwrap();
        let lc = b.local(&id).unwrap();
        assert_eq!(lc.signatories, vec![p("bob")]);
        assert_eq!(lc.arguments, json!({"n":5}));
    }
}
