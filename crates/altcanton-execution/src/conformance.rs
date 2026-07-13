use crate::interp::{ExErr, Interpreter};
use altcanton_model::transaction::Transaction;

#[derive(Debug)]
pub enum ConformanceError {
    /// Re-interpretation succeeded but produced a different transaction.
    Nonconformant { recorded: Box<Transaction>, produced: Box<Transaction> },
    /// Re-interpretation itself rejected (a precond / choice-body error) — the code
    /// would not have produced this transaction.
    NonconformantReject(String),
    /// A referenced code_ref's module is not registered — conformance cannot be decided.
    MissingCode(String),
    /// An operational failure during re-interpretation (unresolvable target, trap, backend).
    Interp(String),
    /// Downstream Layer 1 validation rejection (produced only by `conformance_and_commit`).
    Rejected(altcanton_validation::Rejection),
    /// Backend/commit error (produced only by `conformance_and_commit`).
    Store(altcanton_validation::StoreError),
}

/// Conformance verdict (spec §4/§5): re-run `tx`'s roots and require the produced
/// transaction to equal `tx`. Pure Layer-2 — no Layer-1 dependency.
pub fn check_conformance(interp: &Interpreter, tx: &Transaction) -> Result<(), ConformanceError> {
    match interp.reinterpret(tx) {
        Ok(produced) => {
            if produced == *tx {
                Ok(())
            } else {
                Err(ConformanceError::Nonconformant {
                    recorded: Box::new(tx.clone()),
                    produced: Box::new(produced),
                })
            }
        }
        Err(ExErr::MissingModule(m)) => Err(ConformanceError::MissingCode(m)),
        Err(ExErr::NotFound(m)) => Err(ConformanceError::Interp(format!("unresolvable target: {m}"))),
        Err(ExErr::Reject(m)) => Err(ConformanceError::NonconformantReject(m)),
        Err(ExErr::Trap(e)) => Err(ConformanceError::Interp(format!("{e:#}"))),
    }
}
