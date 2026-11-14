use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::ContractId;
use altcanton_store::{Committed, SurrealStore};
use altcanton_validation::{validate, Rejection, StoreError};
use std::collections::HashSet;

#[derive(Debug)]
pub enum LedgerError {
    Rejected(Rejection),
    Store(StoreError),
}

/// Collect the ContractIds of *existing* contracts referenced by TARGET/CONSUMES.
/// Ids created within this same transaction are filtered out — `snapshot_for`
/// returns `Unknown` for them and consistency resolves in-tx creates itself.
fn referenced_existing(tx: &Transaction) -> Vec<ContractId> {
    let created: HashSet<String> = tx.preorder().iter().filter_map(|(_, a)| match a {
        Action::Create(c) => Some(c.contract_id.0.clone()),
        _ => None,
    }).collect();
    let mut ids = Vec::new();
    for (_idx, action) in tx.preorder() {
        let target = match action {
            Action::Exercise(ex) => Some(&ex.target),
            Action::Fetch(f) => Some(&f.target),
            Action::Create(_) => None,
        };
        if let Some(cid) = target {
            if !created.contains(&cid.0) {
                ids.push(cid.clone());
            }
        }
    }
    ids
}

pub async fn validate_and_commit(store: &SurrealStore, tx: &Transaction) -> Result<Committed, LedgerError> {
    let ids = referenced_existing(tx);
    let snapshot = store.snapshot_for(&ids).await.map_err(LedgerError::Store)?;
    // `validate` reports a broken store as a `StoreError` rather than as a
    // rejection (§19's eighth point, issue #78). `SnapshotStore` reads an
    // in-memory map and never fails, so this arm is unreachable today — the real
    // store error is the `snapshot_for` line above. It is wired anyway, because
    // the day this stops taking a snapshot the wrong answer would be silent.
    validate(tx, &snapshot).map_err(LedgerError::Store)?.map_err(LedgerError::Rejected)?;
    store.commit(tx).await.map_err(LedgerError::Store)
}
