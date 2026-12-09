use altcanton_model::{ContractId, DomainId, NonEmpty, PartyId};
use altcanton_validation::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use std::collections::HashMap;

#[derive(Default)]
pub struct FakeStore {
    contracts: HashMap<String, ContractInfo>,
}

impl FakeStore {
    pub fn new() -> Self { Self::default() }

    /// An active contract on [`DomainId::DEFAULT`], the domain a node runs when
    /// its configuration names none. A fake holding a contract with no domain
    /// would fail `check_view_domain` closed, which is not what a test inserting
    /// an ordinary contract means.
    pub fn insert_active(&mut self, id: &str, sigs: &[&str], obs: &[&str]) {
        self.insert_active_on(id, sigs, obs, DomainId::default_domain());
    }

    /// An active contract on a named domain.
    pub fn insert_active_on(&mut self, id: &str, sigs: &[&str], obs: &[&str], domain: DomainId) {
        self.contracts.insert(id.to_string(), ContractInfo {
            status: ContractStatus::Active,
            signatories: sigs.iter().map(|s| PartyId(s.to_string())).collect(),
            observers: obs.iter().map(|s| PartyId(s.to_string())).collect(),
            domain: Some(domain),
            counter: 0,
        });
    }

    /// Piece 4. Set a held contract's reassignment counter, which its nullifier binds.
    pub fn set_counter(&mut self, id: &str, counter: u64) {
        if let Some(info) = self.contracts.get_mut(id) {
            info.counter = counter;
        }
    }

    pub fn archive(&mut self, id: &str) {
        if let Some(info) = self.contracts.get_mut(id) {
            info.status = ContractStatus::Archived;
        }
    }
}

impl LedgerStore for FakeStore {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        Ok(self.contracts.get(&id.0).cloned().unwrap_or(ContractInfo {
            status: ContractStatus::Unknown,
            signatories: vec![],
            observers: vec![],
            domain: None,
            counter: 0,
        }))
    }
}

/// Large valid transactions for the benchmarks.
pub mod scale;

/// Proptest strategies producing well-formed ledger transactions (§11 #1).
pub mod generators {
    use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
    use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
    use proptest::prelude::*;
    use altcanton_model::fm;
    use std::sync::atomic::{AtomicU64, Ordering};

    // Synthetic contract ids must be unique across *every* generated transaction, not
    // just within one: `real_store_generated_transactions_commit` commits many draws to
    // a store that enforces `contract_id IS UNIQUE` on Created nodes, and every draw's
    // local counter restarts at 0. A process-global serial namespaces each build() so no
    // two generated Creates ever share an id. Ids don't affect validity (only their
    // relative references within a tx do), so shrinking is unaffected.
    static BUILD_SERIAL: AtomicU64 = AtomicU64::new(0);

    /// Shape of one root-level step. `build` turns it into concrete actions, allocating
    /// local ids and only referencing contracts it has already created and not consumed
    /// — so every generated transaction is consistent (§7.1); and every signatory/actor
    /// is the single submitter, so every transaction is well-authorized (§7.2). Both by
    /// construction, which is what lets the property tests assert "valid tx validates".
    #[derive(Clone, Debug)]
    enum Step {
        /// A plain create signed by the submitter.
        Create,
        /// A create, then a consuming exercise (by the submitter) that archives it.
        CreateThenConsume,
        /// A create, then a non-consuming exercise (by the submitter) whose single
        /// consequence creates a child signed by the submitter — a nested tree.
        CreateThenExerciseWithChild,
    }

    fn arb_step() -> impl Strategy<Value = Step> {
        prop_oneof![
            Just(Step::Create),
            Just(Step::CreateThenConsume),
            Just(Step::CreateThenExerciseWithChild),
        ]
    }

    fn gid(serial: u64, local: u32) -> ContractId { ContractId(format!("g{serial}_{local}")) }

    fn create(serial: u64, local: u32, party: &PartyId) -> Action {
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: gid(serial, local),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(party.clone()),
            observers: vec![],
            arguments: fm!{},
        })
    }

    fn build(party: PartyId, steps: Vec<Step>) -> Transaction {
        let serial = BUILD_SERIAL.fetch_add(1, Ordering::Relaxed);
        let mut roots = Vec::new();
        let mut next: u32 = 0;
        for step in steps {
            match step {
                Step::Create => {
                    roots.push(create(serial, next, &party));
                    next += 1;
                }
                Step::CreateThenConsume => {
                    let l = next;
                    next += 1;
                    roots.push(create(serial, l, &party));
                    roots.push(Action::Exercise(Exercise {
                        target: gid(serial, l),
                        choice: "Archive".into(),
                        actors: NonEmpty::one(party.clone()),
                        choice_observers: vec![],
                        argument: fm!{},
                        consuming: true,
                        consequences: vec![],
                        interface: None,
                    }));
                }
                Step::CreateThenExerciseWithChild => {
                    let parent = next;
                    let child = next + 1;
                    next += 2;
                    roots.push(create(serial, parent, &party));
                    roots.push(Action::Exercise(Exercise {
                        target: gid(serial, parent),
                        choice: "Do".into(),
                        actors: NonEmpty::one(party.clone()),
                        choice_observers: vec![],
                        argument: fm!{},
                        consuming: false,
                        consequences: vec![create(serial, child, &party)],
                        interface: None,
                    }));
                }
            }
        }
        Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![party], roots }
    }

    /// A `Strategy` yielding well-formed `Transaction`s over a small party set:
    /// create-only or create-then-exercise trees, all signed/acted by a single
    /// submitter, hence consistent and well-authorized by construction (§7).
    pub fn arb_valid_transaction() -> impl Strategy<Value = Transaction> {
        let party = prop::sample::select(vec!["alice", "bob", "carol"])
            .prop_map(|s| PartyId(s.to_string()));
        let steps = prop::collection::vec(arb_step(), 1..5);
        (party, steps).prop_map(|(p, s)| build(p, s))
    }
}

#[cfg(test)]
mod props {
    use super::*;
    use crate::generators::arb_valid_transaction;
    use altcanton_model::transaction::{Action, Create, Transaction};
    use altcanton_model::{CodeRef, ContractId};
    use proptest::prelude::*;
    use altcanton_model::fm;

    proptest! {
        #[test]
        fn create_only_tx_by_single_signatory_is_valid(party in "[a-z]{1,6}") {
            let store = FakeStore::new();
            let tx = Transaction {
                seed: altcanton_model::Seed::ZERO,
                submitters: vec![PartyId(party.clone())],
                roots: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                    contract_id: ContractId("g0".into()),
                    code_ref: CodeRef::new("m", "T"),
                    signatories: NonEmpty::one(PartyId(party)),
                    observers: vec![],
                    arguments: fm!{},
                })],
            };
            prop_assert!(altcanton_validation::validate(&tx, &store)
                .expect("FakeStore never fails").is_ok());
        }

        // §11 #1: a generated well-formed transaction satisfies both ledger-model
        // validity checks and therefore validates against the in-memory fake.
        #[test]
        fn generated_transactions_preserve_validity_invariants(tx in arb_valid_transaction()) {
            let store = FakeStore::new();
            // `.expect` unwraps the store layer, so `is_ok` still asks about the
            // verdict. Asserting on the outer `Result` would pass for a rejected
            // transaction, because `FakeStore` never fails.
            prop_assert!(altcanton_validation::consistency::check_consistency(&tx, &store)
                .expect("FakeStore never fails").is_ok());
            prop_assert!(altcanton_validation::authorization::check_authorization(&tx, &store)
                .expect("FakeStore never fails").is_ok());
            prop_assert!(altcanton_validation::validate(&tx, &store)
                .expect("FakeStore never fails").is_ok());
        }
    }

    mod fixture_tests {
        use super::super::fixtures::{self, RejectionKind};
        use altcanton_validation::{validate, RejectionReason};

        #[test]
        fn valid_examples_are_accepted() {
            for (name, tx, store) in fixtures::valid_examples() {
                assert!(validate(&tx, &store).expect("the fixture store never fails").is_ok(),
                    "{name} should be valid");
            }
        }

        #[test]
        fn invalid_examples_are_rejected_with_expected_reason() {
            for (name, tx, store, kind) in fixtures::invalid_examples() {
                let err = validate(&tx, &store)
                    .expect("the fixture store never fails")
                    .expect_err(&format!("{name} should be rejected"));
                let got = match err.reason {
                    RejectionReason::Inconsistent(_) => RejectionKind::Inconsistent,
                    RejectionReason::Unauthorized(_) => RejectionKind::Unauthorized,
                };
                assert_eq!(got, kind, "{name} rejection kind");
            }
        }
    }
}

pub mod fixtures {
    use super::*;
    use altcanton_model::CodeRef;
    use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
    use altcanton_model::fm;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum RejectionKind { Inconsistent, Unauthorized }

    fn p(s: &str) -> PartyId { PartyId(s.into()) }
    fn create(local: u32, sigs: &[&str]) -> Action {
        Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]), contract_id: ContractId(format!("c{local}")), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::new(sigs.iter().map(|s| p(s)).collect()).unwrap(), observers: vec![], arguments: fm!{} })
    }
    fn consume(target: ContractId, actor: &str) -> Action {
        Action::Exercise(Exercise { target, choice: "Archive".into(), actors: NonEmpty::one(p(actor)),
            choice_observers: vec![], argument: fm!{}, consuming: true, consequences: vec![], interface: None })
    }

    /// (name, transaction, store) — each must be accepted by validate().
    pub fn valid_examples() -> Vec<(&'static str, Transaction, FakeStore)> {
        let mut v = Vec::new();
        // 1. Simple create by its signatory.
        v.push(("create", Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![create(0, &["alice"])] }, FakeStore::new()));
        // 2. Archive an existing active contract by its signatory.
        let mut s = FakeStore::new();
        s.insert_active("c1", &["alice"], &[]);
        v.push(("archive-existing", Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")],
            roots: vec![consume(ContractId("c1".into()), "alice")] }, s));
        // 3. Create then consume within the same transaction.
        v.push(("create-then-consume", Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")],
            roots: vec![create(0, &["alice"]), consume(ContractId("c0".into()), "alice")] }, FakeStore::new()));
        v
    }

    /// (name, transaction, store, expected rejection kind) — each must be rejected.
    pub fn invalid_examples() -> Vec<(&'static str, Transaction, FakeStore, RejectionKind)> {
        let mut v = Vec::new();
        // 1. Exercise on a non-existent contract -> inconsistent.
        v.push(("exercise-missing", Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")],
            roots: vec![consume(ContractId("nope".into()), "alice")] },
            FakeStore::new(), RejectionKind::Inconsistent));
        // 2. Create whose signatory did not authorize -> unauthorized.
        v.push(("create-unauthorized", Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")],
            roots: vec![create(0, &["bob"])] }, FakeStore::new(), RejectionKind::Unauthorized));
        // 3. Double consume within a transaction -> inconsistent.
        let mut s = FakeStore::new();
        s.insert_active("c1", &["alice"], &[]);
        v.push(("double-consume", Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![
            consume(ContractId("c1".into()), "alice"),
            consume(ContractId("c1".into()), "alice"),
        ] }, s, RejectionKind::Inconsistent));
        v
    }
}
