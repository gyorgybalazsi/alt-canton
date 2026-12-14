pub mod authorization;
pub mod batch;
pub mod checks;
pub mod commitment;
pub mod confirmation;
pub mod consistency;
pub mod decompose;
pub mod error;
pub mod grounding;
pub mod hash;
pub mod informee;
pub mod locks;
pub mod nullifier;
pub mod partial;
pub mod projection;
#[cfg(kani)]
mod proofs;
pub mod reason;
pub mod reassignment;
pub mod seeds;
pub mod signature;
pub mod spine;
pub mod store;
#[cfg(feature = "testing")]
pub mod testing;
pub mod topology;
pub mod view;

pub use checks::{check_envelope_consistency, check_envelope_inputs_held, check_input_contracts, check_ledger_time, check_submitters, check_view_consistency, check_view_domain, check_view_informees,
    check_view_root_authorization, check_view_vetting,
    LayeredStore};
pub use confirmation::{ConfirmationResponse, CountedResponse, SettlementNotice, Verdict,
    ViewResponse};
pub use consistency::{check_consistency, check_consistency_tolerant};
pub use decompose::{decompose, DecomposeError};
pub use error::{Rejection, RejectionReason};
pub use grounding::{check_envelope_grounding, check_top_grounding, required_authorizers};
pub use hash::{field_hashes, informee_hash, reassignment_root_hash, reassignment_root_hash_from_parts, root_hash,
    root_hash_from_parts, submitters_hash,
    subview_hashes, view_hash, view_hash_from_parts, FieldHashes, Hash};
pub use informee::{informee_tree, InformeeTree, InformeeView};
pub use locks::{check_view_conflict, consumed_and_held, LockRegistry};
pub use nullifier::{check_reassignment_coverage, check_view_coverage, nullifier,
    reassignment_nullifier};
pub use partial::check_root_authorization;
pub use reason::{ReasonCode, ViewRejection};
pub use seeds::{check_seeds_and_ids, SeedError};
pub use spine::{check_inclusion, envelope_for, AncestorStep, InclusionError, TopView, ViewEnvelope};
pub use store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
pub use view::{Anchor, ContractIndex, CoreAction, CoreExercise, CoreKind, Informee,
    InputContract, ReassemblyError, Role, Subview, View};

use altcanton_model::transaction::Transaction;

/// The Layer 1 validity checks: consistency + authorization (§7).
/// Projection is computed separately (projection module) and is NOT a gate.
///
/// **A store failure is not a rejection**, per §19's eighth point, so it leaves
/// as a `StoreError` rather than as an `Inconsistent` or `Unauthorized` verdict.
pub fn validate(tx: &Transaction, store: &dyn LedgerStore)
    -> Result<Result<(), Rejection>, StoreError>
{
    if let Err(r) = consistency::check_consistency(tx, store)? { return Ok(Err(r)); }
    if let Err(r) = authorization::check_authorization(tx, store)? { return Ok(Err(r)); }
    Ok(Ok(()))
}
