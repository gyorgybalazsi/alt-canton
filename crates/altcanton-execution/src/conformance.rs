use crate::interp::{ExErr, Interpreter};
use altcanton_ledger::{validate_and_commit, LedgerError};
use altcanton_model::transaction::Transaction;
use altcanton_store::{Committed, Neo4jStore};

#[derive(Debug)]
pub enum ConformanceError {
    /// Re-interpretation succeeded but produced a different transaction.
    Nonconformant { recorded: Box<Transaction>, produced: Box<Transaction> },
    /// Re-interpretation itself rejected (a precond / choice-body error) — the code
    /// would not have produced this transaction.
    NonconformantReject(String),
    /// A root-level command's code_ref module is not registered — conformance cannot be
    /// decided. A module missing *nested inside* a choice body instead surfaces as a trap
    /// (`Interp`), since re-interpretation only resolves root modules up front.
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

/// Conformance check (§5) composed above Layer 1: on a conformant transaction,
/// commit it via Layer 1 `validate_and_commit`. Commits the input `tx` (which,
/// conformance having passed, equals the re-interpreted transaction).
///
/// **Invariant:** `interp`'s `ContractReader` and `store` must be the **same backend**.
/// Conformance resolves already-committed contracts through `interp`'s reader (via
/// `Interpreter::reinterpret`), while `validate_and_commit` reads through `store`. If `interp`
/// was built without a reader (the default `EmptyReader`, see `Interpreter::new`), any
/// transaction that exercises or fetches an already-committed contract fails re-interpretation
/// with `ConformanceError::Interp` (unresolvable target) — not a real verdict. Callers
/// committing to a `Neo4jStore` must construct the interpreter with a `Neo4jReader` over that
/// same store (`Interpreter::with_reader`).
pub async fn conformance_and_commit(interp: &Interpreter, store: &Neo4jStore, tx: &Transaction) -> Result<Committed, ConformanceError> {
    check_conformance(interp, tx)?;
    validate_and_commit(store, tx).await.map_err(|e| match e {
        LedgerError::Rejected(r) => ConformanceError::Rejected(r),
        LedgerError::Store(s) => ConformanceError::Store(s),
    })
}
