use altcanton_model::{ContractId, PartyId};
use altcanton_validation::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use std::collections::HashMap;

#[derive(Default)]
pub struct FakeStore {
    contracts: HashMap<String, ContractInfo>,
}

impl FakeStore {
    pub fn new() -> Self { Self::default() }

    pub fn insert_active(&mut self, id: &str, sigs: &[&str], obs: &[&str]) {
        self.contracts.insert(id.to_string(), ContractInfo {
            status: ContractStatus::Active,
            signatories: sigs.iter().map(|s| PartyId(s.to_string())).collect(),
            observers: obs.iter().map(|s| PartyId(s.to_string())).collect(),
        });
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
        }))
    }
}

#[cfg(test)]
mod props {
    use super::*;
    use altcanton_model::{CodeRef, LocalId};
    use altcanton_model::transaction::{Action, Create, Transaction};
    use proptest::prelude::*;
    use serde_json::json;

    proptest! {
        #[test]
        fn create_only_tx_by_single_signatory_is_valid(party in "[a-z]{1,6}") {
            let store = FakeStore::new();
            let tx = Transaction {
                submitters: vec![PartyId(party.clone())],
                roots: vec![Action::Create(Create {
                    local_id: LocalId(0),
                    code_ref: CodeRef("m#T".into()),
                    signatories: vec![PartyId(party)],
                    observers: vec![],
                    arguments: json!({}),
                })],
            };
            prop_assert!(altcanton_validation::validate(&tx, &store).is_ok());
        }
    }

    #[cfg(test)]
    mod fixture_tests {
        use super::super::fixtures::{self, RejectionKind};
        use altcanton_validation::{validate, RejectionReason};

        #[test]
        fn valid_examples_are_accepted() {
            for (name, tx, store) in fixtures::valid_examples() {
                assert!(validate(&tx, &store).is_ok(), "{name} should be valid");
            }
        }

        #[test]
        fn invalid_examples_are_rejected_with_expected_reason() {
            for (name, tx, store, kind) in fixtures::invalid_examples() {
                let err = validate(&tx, &store).expect_err(&format!("{name} should be rejected"));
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
    use altcanton_model::{CodeRef, LocalId};
    use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Transaction};
    use serde_json::json;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum RejectionKind { Inconsistent, Unauthorized }

    fn p(s: &str) -> PartyId { PartyId(s.into()) }
    fn create(local: u32, sigs: &[&str]) -> Action {
        Action::Create(Create { local_id: LocalId(local), code_ref: CodeRef("m#T".into()),
            signatories: sigs.iter().map(|s| p(s)).collect(), observers: vec![], arguments: json!({}) })
    }
    fn consume(target: ContractRef, actor: &str) -> Action {
        Action::Exercise(Exercise { target, choice: "Archive".into(), actors: vec![p(actor)],
            choice_observers: vec![], argument: json!({}), consuming: true, consequences: vec![] })
    }

    /// (name, transaction, store) — each must be accepted by validate().
    pub fn valid_examples() -> Vec<(&'static str, Transaction, FakeStore)> {
        let mut v = Vec::new();
        // 1. Simple create by its signatory.
        v.push(("create", Transaction { submitters: vec![p("alice")], roots: vec![create(0, &["alice"])] }, FakeStore::new()));
        // 2. Archive an existing active contract by its signatory.
        let mut s = FakeStore::new();
        s.insert_active("c1", &["alice"], &[]);
        v.push(("archive-existing", Transaction { submitters: vec![p("alice")],
            roots: vec![consume(ContractRef::Existing(ContractId("c1".into())), "alice")] }, s));
        // 3. Create then consume within the same transaction.
        v.push(("create-then-consume", Transaction { submitters: vec![p("alice")],
            roots: vec![create(0, &["alice"]), consume(ContractRef::Local(LocalId(0)), "alice")] }, FakeStore::new()));
        v
    }

    /// (name, transaction, store, expected rejection kind) — each must be rejected.
    pub fn invalid_examples() -> Vec<(&'static str, Transaction, FakeStore, RejectionKind)> {
        let mut v = Vec::new();
        // 1. Exercise on a non-existent contract -> inconsistent.
        v.push(("exercise-missing", Transaction { submitters: vec![p("alice")],
            roots: vec![consume(ContractRef::Existing(ContractId("nope".into())), "alice")] },
            FakeStore::new(), RejectionKind::Inconsistent));
        // 2. Create whose signatory did not authorize -> unauthorized.
        v.push(("create-unauthorized", Transaction { submitters: vec![p("alice")],
            roots: vec![create(0, &["bob"])] }, FakeStore::new(), RejectionKind::Unauthorized));
        // 3. Double consume within a transaction -> inconsistent.
        let mut s = FakeStore::new();
        s.insert_active("c1", &["alice"], &[]);
        v.push(("double-consume", Transaction { submitters: vec![p("alice")], roots: vec![
            consume(ContractRef::Existing(ContractId("c1".into())), "alice"),
            consume(ContractRef::Existing(ContractId("c1".into())), "alice"),
        ] }, s, RejectionKind::Inconsistent));
        v
    }
}
