use altcanton_model::{ContractId, DomainId, PartyId};
use thiserror::Error;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ContractStatus {
    Unknown,
    Active,
    Archived,
    /// Piece 2c. The contract was unassigned from the domain it sat on and
    /// is in transit to `target`, at reassignment counter `counter`. **It is
    /// not active anywhere** until its assignment applies. `ContractInfo.domain`
    /// still names the source.
    ReassignedAway { target: DomainId, counter: u64 },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ContractInfo {
    pub status: ContractStatus,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
    /// The domain the contract was created on, as this store recorded it.
    ///
    /// **`None` means the store recorded none**, and a store that holds the
    /// contract is expected to have recorded one. `check_view_domain` refuses a
    /// held contract whose domain is `None`, so a store or a fake that forgets
    /// the field fails closed rather than passing every request. An `Unknown`
    /// contract carries `None` because there is nothing to record.
    pub domain: Option<DomainId>,
    /// Piece 4. The contract's reassignment counter on `domain` (2c's R3), 0 for a
    /// contract never reassigned and for an `Unknown` one. A nullifier binds it
    /// (N1), so a contract's return to a domain does not repeat an earlier
    /// residence's nullifier there.
    pub counter: u64,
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
