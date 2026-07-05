use altcanton_model::transaction::{Action, ContractRef, Transaction};
use altcanton_model::ContractId;
use altcanton_store::{Committed, Neo4jStore};
use altcanton_validation::{validate, Rejection, StoreError};

#[derive(Debug)]
pub enum LedgerError {
    Rejected(Rejection),
    Store(StoreError),
}

/// Collect the ContractIds of *existing* contracts referenced by TARGET/CONSUMES.
fn referenced_existing(tx: &Transaction) -> Vec<ContractId> {
    let mut ids = Vec::new();
    for (_idx, action) in tx.preorder() {
        let target = match action {
            Action::Exercise(ex) => Some(&ex.target),
            Action::Fetch(f) => Some(&f.target),
            Action::Create(_) => None,
        };
        if let Some(ContractRef::Existing(cid)) = target {
            ids.push(cid.clone());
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
