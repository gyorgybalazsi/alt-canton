use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, derive_contract_id, derive_node_seed};
use altcanton_model::fieldmap::{canonical_bytes, FieldMap};
use std::collections::HashMap;

#[derive(Clone)]
pub struct LocalContract {
    pub code_ref: CodeRef,
    pub arguments: FieldMap,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
}

/// The consequences of one node, and the seed that node was given. The root frame's
/// seed is the transaction's own, so a root action derives from it exactly as a
/// nested action derives from its exercise.
struct Frame {
    seed: altcanton_model::Seed,
    actions: Vec<Action>,
    /// The position among the parent's consequences that this frame's seed derived
    /// from, and `None` on the root frame. It travels out through `pop_frame` into
    /// `record_exercise`, which checks the exercise lands there. Holding it on the
    /// child rather than the parent means an abandoned frame takes it away: a
    /// rejected nested exercise leaves the parent no stale reservation to trip over.
    position: Option<u32>,
}

pub struct PartialTx {
    submitters: Vec<PartyId>,
    seed: altcanton_model::Seed,
    frames: Vec<Frame>,
    locals: HashMap<String, LocalContract>,
}

impl PartialTx {
    pub fn new(submitters: Vec<PartyId>, seed: altcanton_model::Seed) -> Self {
        Self { submitters, seed, frames: Vec::new(), locals: HashMap::new() }
    }
    pub fn push_frame(&mut self) {
        let (seed, position) = match self.frames.last() {
            None => (self.seed, None),
            Some(parent) => {
                let position = parent.actions.len() as u32;
                (derive_node_seed(&parent.seed, position), Some(position))
            }
        };
        self.frames.push(Frame { seed, actions: Vec::new(), position });
    }
    /// The consequences, and the position their seeds derived from. `record_exercise`
    /// needs the second: every id inside the first already committed to it.
    pub fn pop_frame(&mut self) -> (Vec<Action>, Option<u32>) {
        let frame = self.frames.pop().expect("frame underflow");
        (frame.actions, frame.position)
    }
    fn top(&mut self) -> &mut Frame { self.frames.last_mut().expect("no active frame") }

    /// Infallible now. It returned a `Result` only because lowering JSON could reject
    /// a float or an oversized integer, and the payload traits reject both at compile
    /// time.
    pub fn record_create(&mut self, code_ref: CodeRef, arguments: FieldMap,
        signatories: NonEmpty<PartyId>, observers: Vec<PartyId>) -> ContractId {
        let frame = self.top();
        let node_seed = derive_node_seed(&frame.seed, frame.actions.len() as u32);
        let canon = canonical_bytes(&arguments);
        let cid = derive_contract_id(&node_seed, &code_ref, &canon, &signatories, &observers);
        self.locals.insert(cid.0.clone(), LocalContract {
            code_ref: code_ref.clone(), arguments: arguments.clone(),
            signatories: signatories.to_vec(), observers: observers.clone(),
        });
        self.top().actions.push(Action::Create(Create {
            contract_id: cid.clone(), code_ref, signatories, observers, arguments }));
        cid
    }
    pub fn record_fetch(&mut self, target: ContractId, actors: NonEmpty<PartyId>) {
        self.top().actions.push(Action::Fetch(Fetch { target, actors }));
    }
    /// `derived_at` is the position `pop_frame` returned beside `consequences`.
    /// `push_frame` fixed it before the body ran, so every id inside `consequences`
    /// already derives from a seed keyed to it. An action recorded on this frame
    /// first shifts the exercise off that position. The assertion below panics
    /// then, instead of minting the exercise under the wrong path.
    // Args mirror the `Exercise` action fields 1:1; grouping them into a struct isn't worth it.
    #[allow(clippy::too_many_arguments)]
    pub fn record_exercise(&mut self, target: ContractId, choice: String, actors: NonEmpty<PartyId>,
        choice_observers: Vec<PartyId>, argument: FieldMap, consuming: bool, consequences: Vec<Action>,
        derived_at: Option<u32>) {
        let position = self.top().actions.len() as u32;
        assert_eq!(derived_at, Some(position),
            "the exercise lands at {position}, and its body derived from {derived_at:?}");
        self.top().actions.push(Action::Exercise(Exercise { target, choice, actors, choice_observers, argument, consuming, consequences }));
    }
    pub fn local(&self, id: &ContractId) -> Option<&LocalContract> { self.locals.get(&id.0) }
    pub fn finish(mut self) -> Transaction {
        assert_eq!(self.frames.len(), 1, "finish requires exactly the root frame");
        Transaction { seed: self.seed, submitters: self.submitters, roots: self.frames.pop().unwrap().actions }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::fm;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    #[test]
    fn root_create_becomes_a_root_action() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed::ZERO);
        b.push_frame();
        let id = b.record_create(CodeRef::new("counter", "Counter"), fm!{"n" => 0i64}, NonEmpty::one(p("alice")), vec![]);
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
        b.record_create(CodeRef::new("counter", "Counter"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let (consequences, at) = b.pop_frame(); // pull the body out
        b.record_exercise(altcanton_model::ContractId("0#0".into()),
            "Increment".into(), NonEmpty::one(p("alice")), vec![], fm!{}, true, consequences, at);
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
        let id = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        // id is the 64-char hex SHA-256, not "local:0" / "0#0"
        assert_eq!(id.0.len(), 64);
        assert!(id.0.chars().all(|c| c.is_ascii_hexdigit()));
        // the in-tx table is keyed by the real id now
        assert!(b.local(&id).is_some());
        // a second identical create at index 1 gets a different id
        let id2 = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        assert_ne!(id, id2);
    }

    #[test]
    fn local_lookup_returns_recorded_contract() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed::ZERO);
        b.push_frame();
        let id = b.record_create(CodeRef::new("counter", "Counter"), fm!{"n" => 5i64}, NonEmpty::one(p("bob")), vec![p("alice")]);
        let lc = b.local(&id).unwrap();
        assert_eq!(lc.signatories, vec![p("bob")]);
        assert_eq!(lc.arguments, fm!{"n" => 5i64});
    }

    /// A create's position counts every sibling, not only the creates. The old
    /// transaction-wide counter ignored the fetch and gave this create index 0.
    #[test]
    fn a_creates_position_counts_every_sibling() {
        let tx = altcanton_model::Seed([3u8; 32]);
        let mut b = PartialTx::new(vec![p("alice")], tx);
        b.push_frame();
        b.record_fetch(ContractId("other".into()), NonEmpty::one(p("alice")));
        let id = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let expected = derive_contract_id(&derive_node_seed(&tx, 1), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }

    /// The nested create's seed walks two links: the exercise's own seed, then the
    /// create's position inside the exercise's consequences.
    #[test]
    fn a_nested_creates_seed_walks_through_its_exercise() {
        let tx = altcanton_model::Seed([3u8; 32]);
        let mut b = PartialTx::new(vec![p("alice")], tx);
        b.push_frame();                       // root
        b.push_frame();                       // the exercise's body
        let id = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let (consequences, at) = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences, at);
        let exercise_seed = derive_node_seed(&tx, 0);
        let expected = derive_contract_id(&derive_node_seed(&exercise_seed, 0), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }

    /// Two identical creates, one under each of two exercises, at the same position
    /// inside their own bodies. Only the path separates them.
    #[test]
    fn identical_creates_under_different_exercises_differ() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed([3u8; 32]));
        b.push_frame();
        let mut ids = Vec::new();
        for _ in 0..2 {
            b.push_frame();
            ids.push(b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64},
                NonEmpty::one(p("alice")), vec![]));
            let (consequences, at) = b.pop_frame();
            b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
                vec![], fm!{}, true, consequences, at);
        }
        assert_ne!(ids[0], ids[1]);
    }

    /// The guard the positional derivation depends on. `push_frame` derives the
    /// child's seed from its position before the body runs. If anything reaches the
    /// parent frame in between, the whole subtree already derived from a number the
    /// exercise no longer sits at.
    #[test]
    #[should_panic(expected = "the exercise lands at")]
    fn an_exercise_that_moves_after_its_body_ran_panics() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed([3u8; 32]));
        b.push_frame();                       // root
        b.push_frame();                       // the exercise's body, reserving root position 0
        let (consequences, at) = b.pop_frame();
        // A create lands in the root frame while the exercise is still unrecorded,
        // so the exercise now falls at position 1 rather than the 0 its body used.
        b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences, at);
    }

    /// The interleaving the parent-side reservation could not see. The first
    /// exercise's body derived from root position 0. A create then takes 0, and a
    /// second exercise's frame opens and closes before the first is recorded. A
    /// reservation held on the parent would by now read 1, and 1 is where the first
    /// exercise lands, so the guard would pass while the subtree derived from 0.
    /// Carrying the position out on the popped frame is what makes this red.
    #[test]
    #[should_panic(expected = "the exercise lands at")]
    fn an_exercise_recorded_after_a_later_frame_opened_panics() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed([3u8; 32]));
        b.push_frame();                       // root
        b.push_frame();                       // the first exercise's body, at root position 0
        let (first, first_at) = b.pop_frame();
        b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        b.push_frame();                       // a second body, at root position 1
        let (_second, _) = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, first, first_at);
    }

    /// An abandoned frame is legal, and reachable: `host.rs` hands a rejected nested
    /// exercise back to the guest as an ordinary error, so a guest can swallow one
    /// and carry on. The abandoned body recorded nothing, so the next action takes
    /// the position it had, and the frame leaves no trace behind for the exercise
    /// that follows to trip over.
    #[test]
    fn a_frame_abandoned_by_a_rejected_exercise_leaves_the_parent_clean() {
        let tx = altcanton_model::Seed([3u8; 32]);
        let mut b = PartialTx::new(vec![p("alice")], tx);
        b.push_frame();                       // root
        b.push_frame();                       // a body whose exercise is then rejected
        let (_abandoned, _) = b.pop_frame();
        let id = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        b.push_frame();                       // the exercise that does get recorded
        let (consequences, at) = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences, at);
        // The create took root position 0, which the abandoned body left free.
        let expected = derive_contract_id(&derive_node_seed(&tx, 0), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
        assert_eq!(at, Some(1), "the recorded exercise sits behind the create");
    }

    /// Depth and position together. Every other test puts its nested create at
    /// position 0, so a builder that ignored position below the root passed the
    /// whole suite. Measured on 2026-08-29: with `record_create` pinned to 0 for
    /// any frame under the root, nothing went red.
    #[test]
    fn a_nested_creates_position_counts_inside_its_body_too() {
        let tx = altcanton_model::Seed([3u8; 32]);
        let mut b = PartialTx::new(vec![p("alice")], tx);
        b.push_frame();                       // root
        b.push_frame();                       // the exercise's body
        b.record_fetch(ContractId("other".into()), NonEmpty::one(p("alice")));
        let id = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let (consequences, at) = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences, at);
        // The exercise sits at root position 0; the create sits at position 1 of
        // its body, behind the fetch.
        let exercise_seed = derive_node_seed(&tx, 0);
        let expected = derive_contract_id(&derive_node_seed(&exercise_seed, 1), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }
}
