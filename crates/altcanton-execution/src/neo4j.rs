use crate::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{CodeRef, ContractId, PartyId};
use altcanton_store::Neo4jStore;
use std::rc::Rc;

pub struct Neo4jReader {
    store: Rc<Neo4jStore>,
    handle: tokio::runtime::Handle,
}

impl Neo4jReader {
    pub fn new(store: Rc<Neo4jStore>, handle: tokio::runtime::Handle) -> Self { Self { store, handle } }
}

impl ContractReader for Neo4jReader {
    fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError> {
        // Sync import path bridging to the async store: requires a multi-thread runtime.
        let row = tokio::task::block_in_place(|| self.handle.block_on(self.store.resolve_contract(id)))
            .map_err(|e| ReadError::Backend(format!("{e:?}")))?;
        match row {
            None => Err(ReadError::NotFound),
            Some(r) => Ok(ResolvedContract {
                code_ref: CodeRef(r.code_ref),
                arguments: r.arguments,
                signatories: r.signatories.into_iter().map(PartyId).collect(),
                observers: r.observers.into_iter().map(PartyId).collect(),
                active: r.active,
            }),
        }
    }
}
