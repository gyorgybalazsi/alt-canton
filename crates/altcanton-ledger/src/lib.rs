use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::ContractId;
use altcanton_store::{Committed, Neo4jStore};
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

pub async fn validate_and_commit(store: &Neo4jStore, tx: &Transaction) -> Result<Committed, LedgerError> {
    let ids = referenced_existing(tx);
    let snapshot = store.snapshot_for(&ids).await.map_err(LedgerError::Store)?;
    validate(tx, &snapshot).map_err(LedgerError::Rejected)?;
    store.commit(tx).await.map_err(LedgerError::Store)
}
