pub mod authorization;
pub mod consistency;
pub mod error;
pub mod partial;
pub mod projection;
pub mod store;

pub use consistency::{check_consistency, check_consistency_tolerant};
pub use error::{Rejection, RejectionReason};
pub use partial::check_root_authorization;
pub use store::{ContractInfo, ContractStatus, LedgerStore, StoreError};

use altcanton_model::transaction::Transaction;

/// The Layer 1 validity checks: consistency + authorization (§7).
/// Projection is computed separately (projection module) and is NOT a gate.
pub fn validate(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection> {
    consistency::check_consistency(tx, store)?;
    authorization::check_authorization(tx, store)?;
    Ok(())
}
