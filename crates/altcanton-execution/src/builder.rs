use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PackageId, PartyId, derive_contract_id, derive_node_seed, derive_salt};
use altcanton_model::fieldmap::{canonical_bytes, FieldMap};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone)]
pub struct LocalContract {
    pub package: PackageId,
    pub code_ref: CodeRef,
    pub arguments: FieldMap,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
}

/// Where a frame's actions get their node seeds. `Derived` is a transaction's
/// root frame and every exercise body: the action at position `p` takes
/// `derive_node_seed(seed, p)`. `Given` is a view core's root frame, which
/// holds exactly one action whose seed the view carries — a recipient cannot
/// derive it, because the parent it came from sits in a view the recipient does
/// not hold (§6.3 item 1).
#[derive(Clone, Copy)]
enum FrameSeed { Derived(altcanton_model::Seed), Given(altcanton_model::Seed) }

/// The consequences of one node, and where that node's children get their seeds.
struct Frame {
    seed: FrameSeed,
    actions: Vec<Action>,
    /// The position among the parent's consequences that this frame's seed derived
    /// from, and `None` on the root frame. It travels out through `pop_frame` into
    /// `record_exercise`, which checks the exercise lands there. Holding it on the
    /// child rather than the parent means an abandoned frame takes it away: a
    /// rejected nested exercise leaves the parent no stale reservation to trip over.
    position: Option<u32>,
}

impl Frame {
    /// The node seed for the action at `position` in this frame.
    fn seed_for(&self, position: u32) -> altcanton_model::Seed {
        match self.seed {
            FrameSeed::Derived(parent) => derive_node_seed(&parent, position),
            FrameSeed::Given(seed) => {
                assert_eq!(position, 0,
                    "a core's root frame holds one action; a second landed at {position}");
                seed
            }
        }
    }
}

pub struct PartialTx {
    submitters: Vec<PartyId>,
    root: FrameSeed,
    frames: Vec<Frame>,
    locals: HashMap<String, LocalContract>,
    /// The creation time of every contract this run creates (the ledger time design,
    /// L3): the transaction's ledger time. 0 until [`PartialTx::at`] sets it, which only
    /// Layer 2's own tests leave unset. Both participant paths set it, and check 2
    /// refuses a create stamped with any time but the envelope's.
    created_at: i64,
    /// Each recorded exercise's result (#260, R3), keyed by its path: the positions of the
    /// frames above it, then its own. A rejected exercise records none, and an abandoned
    /// frame leaves no key behind, so no result can land on another node.
    results: BTreeMap<Vec<u32>, altcanton_model::Value>,
}

impl PartialTx {
    pub fn new(submitters: Vec<PartyId>, seed: altcanton_model::Seed) -> Self {
        Self { submitters, root: FrameSeed::Derived(seed), frames: Vec::new(), locals: HashMap::new(),
            created_at: 0, results: BTreeMap::new() }
    }
    /// Every create this run records is stamped `created_at`, and its id commits to it.
    pub fn at(mut self, created_at: i64) -> Self { self.created_at = created_at; self }
    /// A view core's builder. Its topmost action's node seed is the given one,
    /// and submitters reach only `finish`, which a core run never calls.
    pub fn for_core(node_seed: altcanton_model::Seed) -> Self {
        Self { submitters: Vec::new(), root: FrameSeed::Given(node_seed),
            frames: Vec::new(), locals: HashMap::new(), created_at: 0, results: BTreeMap::new() }
    }
    pub fn push_frame(&mut self) {
        let (seed, position) = match self.frames.last() {
            None => (self.root, None),
            Some(parent) => {
                let position = parent.actions.len() as u32;
                (FrameSeed::Derived(parent.seed_for(position)), Some(position))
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
    pub fn record_create(&mut self, package: PackageId, code_ref: CodeRef, arguments: FieldMap,
        signatories: NonEmpty<PartyId>, observers: Vec<PartyId>) -> ContractId {
        let position = self.top().actions.len() as u32;
        let node_seed = self.top().seed_for(position);
        let canon = canonical_bytes(&arguments);
        let salt = derive_salt(&node_seed);
        let created_at = self.created_at;
        let cid = derive_contract_id(&salt, created_at, &package, &code_ref, &canon, &signatories, &observers);
        self.locals.insert(cid.0.clone(), LocalContract { package,
            code_ref: code_ref.clone(), arguments: arguments.clone(),
            signatories: signatories.to_vec(), observers: observers.clone(),
        });
        self.top().actions.push(Action::Create(Create {
            contract_id: cid.clone(), salt, created_at, package, code_ref,
            signatories, observers, arguments }));
        cid
    }
    pub fn record_fetch(&mut self, target: ContractId, actors: NonEmpty<PartyId>) {
        self.top().actions.push(Action::Fetch(Fetch { target, actors, interface: None }));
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
        self.top().actions.push(Action::Exercise(Exercise { target, choice, actors, choice_observers, argument, consuming, consequences, interface: None }));
    }
    /// Records the interface the exercise or fetch just recorded on the top frame went through,
    /// and the interface build that ran (#264, I6).
    pub fn mark_interface(&mut self, interface: altcanton_model::transaction::InterfaceRef) {
        match self.top().actions.last_mut() {
            Some(Action::Exercise(e)) => e.interface = Some(interface),
            Some(Action::Fetch(f)) => f.interface = Some(interface),
            _ => panic!("an interface follows the exercise or fetch it belongs to"),
        }
    }
    /// The result of the exercise `record_exercise` just recorded on the top frame.
    pub fn record_result(&mut self, result: altcanton_model::Value) {
        let mut path: Vec<u32> = self.frames.iter().filter_map(|f| f.position).collect();
        let last = self.frames.last().expect("no active frame").actions.len();
        assert!(matches!(self.frames.last().and_then(|f| f.actions.last()), Some(Action::Exercise(_))),
            "a result follows the exercise it belongs to");
        path.push(last as u32 - 1);
        self.results.insert(path, result);
    }
    pub fn local(&self, id: &ContractId) -> Option<&LocalContract> { self.locals.get(&id.0) }
    /// [`PartialTx::finish_actions`], and each action's result in preorder: `Some` for
    /// every exercise that recorded one, `None` for a create, a fetch, and an exercise
    /// that recorded none.
    pub fn finish_actions_with_results(mut self) -> (Vec<Action>, Vec<Option<altcanton_model::Value>>) {
        let mut results = std::mem::take(&mut self.results);
        let actions = self.finish_actions();
        fn walk(actions: &[Action], path: &mut Vec<u32>,
            results: &mut BTreeMap<Vec<u32>, altcanton_model::Value>, out: &mut Vec<Option<altcanton_model::Value>>) {
            for (i, a) in actions.iter().enumerate() {
                path.push(i as u32);
                match a {
                    Action::Exercise(ex) => {
                        out.push(results.remove(path.as_slice()));
                        walk(&ex.consequences, path, results, out);
                    }
                    _ => out.push(None),
                }
                path.pop();
            }
        }
        let mut out = Vec::new();
        walk(&actions, &mut Vec::new(), &mut results, &mut out);
        (actions, out)
    }
    /// The root frame's actions. A view core's run ends here: it has no
    /// transaction seed and no submitters to record.
    pub fn finish_actions(mut self) -> Vec<Action> {
        assert_eq!(self.frames.len(), 1, "finish requires exactly the root frame");
        self.frames.pop().unwrap().actions
    }
    pub fn finish(mut self) -> Transaction {
        let FrameSeed::Derived(seed) = self.root else {
            panic!("finish is for a transaction; a core run uses finish_actions")
        };
        let submitters = std::mem::take(&mut self.submitters);
        Transaction { seed, submitters, roots: self.finish_actions() }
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
        let id = b.record_create(PackageId([7; 32]), CodeRef::new("counter", "Counter"), fm!{"n" => 0i64}, NonEmpty::one(p("alice")), vec![]);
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
        b.record_create(PackageId([7; 32]), CodeRef::new("counter", "Counter"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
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
        let id = b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        // id is the 64-char hex SHA-256, not "local:0" / "0#0"
        assert_eq!(id.0.len(), 64);
        assert!(id.0.chars().all(|c| c.is_ascii_hexdigit()));
        // the in-tx table is keyed by the real id now
        assert!(b.local(&id).is_some());
        // a second identical create at index 1 gets a different id
        let id2 = b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        assert_ne!(id, id2);
    }

    #[test]
    fn local_lookup_returns_recorded_contract() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed::ZERO);
        b.push_frame();
        let id = b.record_create(PackageId([7; 32]), CodeRef::new("counter", "Counter"), fm!{"n" => 5i64}, NonEmpty::one(p("bob")), vec![p("alice")]);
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
        let id = b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let expected = derive_contract_id(&altcanton_model::derive_salt(&derive_node_seed(&tx, 1)), 0, &PackageId([7; 32]), &CodeRef::new("m", "T"),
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
        let id = b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let (consequences, at) = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences, at);
        let exercise_seed = derive_node_seed(&tx, 0);
        let expected = derive_contract_id(&altcanton_model::derive_salt(&derive_node_seed(&exercise_seed, 0)), 0, &PackageId([7; 32]), &CodeRef::new("m", "T"),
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
            ids.push(b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64},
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
        b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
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
        b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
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
        let id = b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        b.push_frame();                       // the exercise that does get recorded
        let (consequences, at) = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences, at);
        // The create took root position 0, which the abandoned body left free.
        let expected = derive_contract_id(&altcanton_model::derive_salt(&derive_node_seed(&tx, 0)), 0, &PackageId([7; 32]), &CodeRef::new("m", "T"),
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
        let id = b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let (consequences, at) = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences, at);
        // The exercise sits at root position 0; the create sits at position 1 of
        // its body, behind the fetch.
        let exercise_seed = derive_node_seed(&tx, 0);
        let expected = derive_contract_id(&altcanton_model::derive_salt(&derive_node_seed(&exercise_seed, 1)), 0, &PackageId([7; 32]), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }

    /// A view's topmost action sits at a position under a parent the recipient
    /// may not hold, so its seed arrives as a given rather than deriving from
    /// anything the builder knows. A create at the top of a core takes that
    /// seed verbatim.
    #[test]
    fn a_cores_topmost_create_takes_the_given_seed() {
        let given = altcanton_model::Seed([9u8; 32]);
        let mut b = PartialTx::for_core(given);
        b.push_frame();
        let id = b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let expected = derive_contract_id(&altcanton_model::derive_salt(&given), 0, &PackageId([7; 32]), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }

    /// The exercise at the top of a core takes the given seed too, so a create
    /// inside its body derives from that seed and its own position.
    #[test]
    fn a_cores_topmost_exercise_hands_the_given_seed_to_its_body() {
        let given = altcanton_model::Seed([9u8; 32]);
        let mut b = PartialTx::for_core(given);
        b.push_frame();
        b.push_frame();
        let id = b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let (consequences, at) = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences, at);
        let expected = derive_contract_id(&altcanton_model::derive_salt(&derive_node_seed(&given, 0)), 0, &PackageId([7; 32]), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }

    /// Results land on their own exercise in preorder, whatever the nesting: a root
    /// exercise, a create, and a nested exercise inside a second root exercise.
    #[test]
    fn results_are_indexed_in_preorder() {
        use altcanton_model::Value;
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed([3u8; 32]));
        b.push_frame();                                   // root
        b.push_frame();                                   // body of root 0
        let (c, at) = b.pop_frame();
        b.record_exercise(ContractId("a".into()), "A".into(), NonEmpty::one(p("alice")), vec![], fm!{}, true, c, at);
        b.record_result(Value::Int64(1));
        b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        b.push_frame();                                   // body of root 2
        b.record_fetch(ContractId("f".into()), NonEmpty::one(p("alice")));
        b.push_frame();                                   // body of the nested exercise
        let (c, at) = b.pop_frame();
        b.record_exercise(ContractId("n".into()), "N".into(), NonEmpty::one(p("alice")), vec![], fm!{}, false, c, at);
        b.record_result(Value::Int64(3));
        let (c, at) = b.pop_frame();
        b.record_exercise(ContractId("b".into()), "B".into(), NonEmpty::one(p("alice")), vec![], fm!{}, true, c, at);
        b.record_result(Value::Int64(2));
        let (actions, results) = b.finish_actions_with_results();
        assert_eq!(actions.len(), 3);
        assert_eq!(results, vec![Some(Value::Int64(1)), None, Some(Value::Int64(2)), None, Some(Value::Int64(3))]);
    }

    /// A core holds one topmost action. A second one has no seed to take, and
    /// minting it under the first's would give two nodes one identity.
    #[test]
    #[should_panic(expected = "a core's root frame holds one action")]
    fn a_second_action_at_the_top_of_a_core_panics() {
        let mut b = PartialTx::for_core(altcanton_model::Seed([9u8; 32]));
        b.push_frame();
        b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        b.record_create(PackageId([7; 32]), CodeRef::new("m", "T"), fm!{"n" => 2i64}, NonEmpty::one(p("alice")), vec![]);
    }

    /// A core run has no transaction seed and no submitters, so it has no
    /// transaction to finish.
    #[test]
    #[should_panic(expected = "a core run uses finish_actions")]
    fn finishing_a_core_builder_as_a_transaction_panics() {
        let mut b = PartialTx::for_core(altcanton_model::Seed([9u8; 32]));
        b.push_frame();
        let _ = b.finish();
    }
}
