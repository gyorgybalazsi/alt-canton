use altcanton_model::fieldmap::FieldMap;
use altcanton_model::{CodeRef, ContractId, PartyId};
use altcanton_validation::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use std::collections::HashMap;

#[derive(Clone)]
pub struct ResolvedContract {
    /// The package the contract was created under, as the ledger records it.
    pub package: altcanton_model::PackageId,
    pub code_ref: CodeRef,
    pub arguments: FieldMap,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
    /// The salt and creation time the contract's id commits to (the ledger time design, L3).
    pub salt: altcanton_model::Salt,
    pub created_at: i64,
    pub active: bool,
}

#[derive(Debug)]
pub enum ReadError { NotFound, Backend(String) }

/// Where the interpreter reads a committed contract. Async, so a store-backed reader awaits its
/// backend instead of blocking a runtime worker while a guest's `fetch` waits.
#[async_trait::async_trait]
pub trait ContractReader: Send + Sync {
    async fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError>;
}

#[derive(Default)]
pub struct InMemoryContracts {
    map: HashMap<String, ResolvedContract>,
}

impl InMemoryContracts {
    pub fn new() -> Self { Self::default() }
    /// Insert an active contract, created by the build `package`. `args` is the create
    /// arguments. An exercise of it runs that build, so it must be one the registry holds.
    pub fn insert(&mut self, package: altcanton_model::PackageId, id: &str, code_ref: CodeRef,
        args: FieldMap, signatories: &[&str], observers: &[&str]) {
        self.map.insert(id.to_string(), ResolvedContract {
            package,
            code_ref,
            arguments: args,
            signatories: signatories.iter().map(|s| PartyId(s.to_string())).collect(),
            observers: observers.iter().map(|s| PartyId(s.to_string())).collect(),
            salt: altcanton_model::Salt([0; 32]), created_at: 0,
            active: true,
        });
    }
    /// Records the salt and creation time of a contract [`insert`](Self::insert) added,
    /// which `insert` leaves at zero.
    pub fn set_creation(&mut self, id: &str, salt: altcanton_model::Salt, created_at: i64) {
        let c = self.map.get_mut(id).expect("set_creation names a contract insert added");
        c.salt = salt;
        c.created_at = created_at;
    }
    /// The contracts a view carries for its core (§6.3 item 3). They are
    /// `active`: a view carries a contract its core consumes or reads, and
    /// §9's check 4 is what judges activeness, against the participant's own
    /// store rather than against this.
    pub fn from_inputs(inputs: &[altcanton_validation::view::InputContract]) -> Self {
        let mut map = HashMap::new();
        for c in inputs {
            map.insert(c.contract_id.0.clone(), ResolvedContract { package: c.package,
                code_ref: c.code_ref.clone(),
                arguments: c.arguments.clone(),
                signatories: c.signatories.clone(),
                observers: c.observers.clone(),
                salt: c.salt, created_at: c.created_at,
                active: true,
            });
        }
        Self { map }
    }
}

#[async_trait::async_trait]
impl ContractReader for InMemoryContracts {
    async fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError> {
        self.map.get(&id.0).cloned().ok_or(ReadError::NotFound)
    }
}

impl LedgerStore for InMemoryContracts {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        Ok(match self.map.get(&id.0) {
            Some(rc) => ContractInfo {
                status: if rc.active { ContractStatus::Active } else { ContractStatus::Archived },
                signatories: rc.signatories.clone(),
                observers: rc.observers.clone(),
                // The interpreter's reads never ask which domain a contract is on,
                // and `ContractRow` does not carry it. Nor its counter, which only a
                // nullifier reads.
                domain: None,
                counter: 0,
            },
            None => ContractInfo { status: ContractStatus::Unknown, signatories: vec![], observers: vec![], domain: None, counter: 0 },
        })
    }
}

/// Resolves through `front` first, then `back`. A view's input contracts stand
/// in front of the participant's own store, because a recipient is often an
/// informee through `actors` alone and has never stored the target (§6.3
/// item 3).
///
/// Only `NotFound` falls through. A backend error means the front reader failed
/// to answer a question it could answer, and hiding that behind the back reader
/// would turn a fault into a wrong answer.
pub struct Layered {
    pub front: std::sync::Arc<dyn ContractReader>,
    pub back: std::sync::Arc<dyn ContractReader>,
}

#[async_trait::async_trait]
impl ContractReader for Layered {
    async fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError> {
        match self.front.resolve(id).await {
            Err(ReadError::NotFound) => self.back.resolve(id).await,
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::fm;
    #[test]
    fn resolve_and_contract_info_agree() { pollster::block_on(resolve_and_contract_info_agree_body()) }
    async fn resolve_and_contract_info_agree_body() {
        let mut c = InMemoryContracts::new();
        c.insert(altcanton_model::PackageId([0; 32]), "0#0", CodeRef::new("counter", "Counter"), fm!{"n" => 3i64}, &["alice"], &[]);
        let r = c.resolve(&ContractId("0#0".into())).await.unwrap();
        assert_eq!(r.code_ref, CodeRef::new("counter", "Counter"));
        assert!(r.active);
        let info = c.contract_info(&ContractId("0#0".into())).unwrap();
        assert_eq!(info.status, ContractStatus::Active);
        assert!(matches!(c.resolve(&ContractId("nope".into())).await, Err(ReadError::NotFound)));
    }

    struct FailingReader;
    #[async_trait::async_trait]
    impl ContractReader for FailingReader {
        async fn resolve(&self, _: &ContractId) -> Result<ResolvedContract, ReadError> {
            Err(ReadError::Backend("boom".into()))
        }
    }

    /// A fault in the front reader must not be answered by the back one. Falling
    /// back here would turn "I could not tell you" into "no such contract", which
    /// is a wrong answer rather than a reported failure.
    #[test]
    fn layered_propagates_a_backend_error_without_falling_back() { pollster::block_on(layered_body()) }
    async fn layered_body() {
        let mut back = InMemoryContracts::new();
        back.insert(altcanton_model::PackageId([0; 32]), "0#0", CodeRef::new("counter", "Counter"), fm!{"n" => 1i64}, &["alice"], &[]);
        let layered = Layered {
            front: std::sync::Arc::new(FailingReader),
            back: std::sync::Arc::new(back),
        };
        match layered.resolve(&ContractId("0#0".into())).await {
            Err(ReadError::Backend(msg)) => assert_eq!(msg, "boom"),
            Ok(_) => panic!("expected the backend error to propagate, got Ok"),
            Err(ReadError::NotFound) => panic!("expected the backend error to propagate, got NotFound"),
        }
    }
}
