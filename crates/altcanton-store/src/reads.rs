use crate::Neo4jStore;
use altcanton_model::{ContractId, PartyId};
use altcanton_validation::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use neo4rs::query;
use std::collections::HashMap;

/// A read-only snapshot of the contracts a transaction references, prefetched so
/// the sync rule engine can run without touching the DB.
pub struct SnapshotStore {
    map: HashMap<String, ContractInfo>,
}

impl LedgerStore for SnapshotStore {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        Ok(self.map.get(&id.0).cloned().unwrap_or(ContractInfo {
            status: ContractStatus::Unknown, signatories: vec![], observers: vec![],
        }))
    }
}

impl Neo4jStore {
    pub async fn contract_info_async(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        // status: active unless a CONSUMES edge points at it; Unknown if the node is absent.
        let mut rows = self.graph.execute(query(
            "OPTIONAL MATCH (c:Created {contract_id: $cid}) \
             WITH c, c IS NOT NULL AS exists, \
                  EXISTS { (c)<-[:CONSUMES]-() } AS archived \
             OPTIONAL MATCH (c)-[:SIGNATORY]->(s:Party) \
             OPTIONAL MATCH (c)-[:OBSERVER]->(o:Party) \
             RETURN exists, archived, collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs"
        ).param("cid", id.0.clone()))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;

        let row = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))?;
        let Some(row) = row else {
            return Ok(ContractInfo { status: ContractStatus::Unknown, signatories: vec![], observers: vec![] });
        };
        let exists: bool = row.get("exists").unwrap_or(false);
        if !exists {
            return Ok(ContractInfo { status: ContractStatus::Unknown, signatories: vec![], observers: vec![] });
        }
        let archived: bool = row.get("archived").unwrap_or(false);
        let sigs: Vec<String> = row.get("sigs").unwrap_or_default();
        let obs: Vec<String> = row.get("obs").unwrap_or_default();
        Ok(ContractInfo {
            status: if archived { ContractStatus::Archived } else { ContractStatus::Active },
            signatories: sigs.into_iter().map(PartyId).collect(),
            observers: obs.into_iter().map(PartyId).collect(),
        })
    }

    pub async fn snapshot_for(&self, ids: &[ContractId]) -> Result<SnapshotStore, StoreError> {
        let mut map = HashMap::new();
        for id in ids {
            map.insert(id.0.clone(), self.contract_info_async(id).await?);
        }
        Ok(SnapshotStore { map })
    }

    /// Read-only resolution of a committed contract's code reference, create
    /// arguments, signatories/observers, and active status. Returns `None` if
    /// no `Created` node with this `contract_id` exists. Additive — does not
    /// alter any existing method.
    pub async fn resolve_contract(&self, id: &ContractId) -> Result<Option<ContractRow>, StoreError> {
        let mut rows = self.graph.execute(query(
            "MATCH (c:Created {contract_id: $cid}) \
             OPTIONAL MATCH (c)-[:SIGNATORY]->(s:Party) \
             OPTIONAL MATCH (c)-[:OBSERVER]->(o:Party) \
             RETURN c.template_name AS code_ref, c.create_arguments AS args, \
                    NOT EXISTS { (c)<-[:CONSUMES]-() } AS active, \
                    collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs"
        ).param("cid", id.0.clone()))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;

        let Some(row) = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))? else {
            return Ok(None);
        };
        let code_ref: String = row.get("code_ref").map_err(|e| StoreError::Backend(e.to_string()))?;
        let args_str: String = row.get("args").map_err(|e| StoreError::Backend(e.to_string()))?;
        let active: bool = row.get("active").map_err(|e| StoreError::Backend(e.to_string()))?;
        let signatories: Vec<String> = row.get("sigs").map_err(|e| StoreError::Backend(e.to_string()))?;
        let observers: Vec<String> = row.get("obs").map_err(|e| StoreError::Backend(e.to_string()))?;
        let arguments = serde_json::from_str(&args_str).map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(Some(ContractRow { code_ref, arguments, signatories, observers, active }))
    }
}

/// Read-only projection of a committed contract, returned by `Neo4jStore::resolve_contract`.
#[derive(Debug, Clone)]
pub struct ContractRow {
    pub code_ref: String,
    pub arguments: serde_json::Value,
    pub signatories: Vec<String>,
    pub observers: Vec<String>,
    pub active: bool,
}
