use crate::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{ContractId, PartyId};
use altcanton_store::SurrealStore;
use std::sync::Arc;

pub struct StoreReader {
    store: Arc<SurrealStore>,
}

impl StoreReader {
    pub fn new(store: Arc<SurrealStore>) -> Self { Self { store } }
}

#[async_trait::async_trait]
impl ContractReader for StoreReader {
    async fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError> {
        // Awaits the store, so a guest's `fetch` frees its worker while the store answers.
        let row = self.store.resolve_contract(id).await
            .map_err(|e| ReadError::Backend(format!("{e:?}")))?;
        match row {
            None => Err(ReadError::NotFound),
            Some(r) => Ok(ResolvedContract { package: r.package,
                code_ref: r.code_ref,
                arguments: r.arguments,
                signatories: r.signatories.into_iter().map(PartyId).collect(),
                observers: r.observers.into_iter().map(PartyId).collect(),
                salt: r.salt, created_at: r.created_at,
                active: r.active,
            }),
        }
    }
}
