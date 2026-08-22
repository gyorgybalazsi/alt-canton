use altcanton_model::fieldmap::FieldMap;
use altcanton_model::{CodeRef, ContractId, PartyId};
use altcanton_validation::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use std::collections::HashMap;

#[derive(Clone)]
pub struct ResolvedContract {
    pub code_ref: CodeRef,
    pub arguments: FieldMap,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
    pub active: bool,
}

#[derive(Debug)]
pub enum ReadError { NotFound, Backend(String) }

pub trait ContractReader {
    fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError>;
}

#[derive(Default)]
pub struct InMemoryContracts {
    map: HashMap<String, ResolvedContract>,
}

impl InMemoryContracts {
    pub fn new() -> Self { Self::default() }
    /// Insert an active contract. `args` is the create arguments.
    pub fn insert(&mut self, id: &str, code_ref: CodeRef, args: FieldMap,
        signatories: &[&str], observers: &[&str]) {
        self.map.insert(id.to_string(), ResolvedContract {
            code_ref,
            arguments: args,
            signatories: signatories.iter().map(|s| PartyId(s.to_string())).collect(),
            observers: observers.iter().map(|s| PartyId(s.to_string())).collect(),
            active: true,
        });
    }
}

impl ContractReader for InMemoryContracts {
    fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError> {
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
            },
            None => ContractInfo { status: ContractStatus::Unknown, signatories: vec![], observers: vec![] },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::fm;
    #[test]
    fn resolve_and_contract_info_agree() {
        let mut c = InMemoryContracts::new();
        c.insert("0#0", CodeRef::new("counter", "Counter"), fm!{"n" => 3i64}, &["alice"], &[]);
        let r = c.resolve(&ContractId("0#0".into())).unwrap();
        assert_eq!(r.code_ref, CodeRef::new("counter", "Counter"));
        assert!(r.active);
        let info = c.contract_info(&ContractId("0#0".into())).unwrap();
        assert_eq!(info.status, ContractStatus::Active);
        assert!(matches!(c.resolve(&ContractId("nope".into())), Err(ReadError::NotFound)));
    }
}
