use altcanton_model::{ContractId, PartyId};
use thiserror::Error;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ContractStatus {
    Unknown,
    Active,
    Archived,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ContractInfo {
    pub status: ContractStatus,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
}

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("store backend error: {0}")]
    Backend(String),
}

/// The graph facts the rule engine needs about *committed* contracts.
/// Implemented by the Neo4j adapter (Cypher) and by the in-memory fake.
pub trait LedgerStore {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError>;
}
