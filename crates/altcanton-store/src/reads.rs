use crate::Neo4jStore;
use altcanton_model::{CodeRef, ContractId, DomainId, PartyId};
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
            status: ContractStatus::Unknown, signatories: vec![], observers: vec![], domain: None,
            counter: 0,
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
             RETURN exists, archived, c.domain AS domain, c.reassigned_to AS reassigned_to, \
                    coalesce(c.reassignment_counter, 0) AS counter, \
                    collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs"
        ).param("cid", id.0.clone()))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;

        let row = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))?;
        let Some(row) = row else {
            return Ok(ContractInfo { status: ContractStatus::Unknown, signatories: vec![], observers: vec![], domain: None, counter: 0 });
        };
        let exists: bool = row.get("exists").unwrap_or(false);
        if !exists {
            return Ok(ContractInfo { status: ContractStatus::Unknown, signatories: vec![], observers: vec![], domain: None, counter: 0 });
        }
        let archived: bool = row.get("archived").unwrap_or(false);
        let sigs: Vec<String> = row.get("sigs").unwrap_or_default();
        let obs: Vec<String> = row.get("obs").unwrap_or_default();
        // **Absent is `None`, and a malformed name is an error.** A node written
        // before piece 2a has no `domain` property; `check_view_domain` then
        // refuses it closed. A name `DomainId::new` refuses was never written by
        // this code, so it is reported rather than read as absent.
        let domain = match row.get::<Option<String>>("domain")
            .map_err(|e| StoreError::Backend(format!("domain: {e}")))?
        {
            None => None,
            Some(d) => Some(DomainId::new(d).map_err(|e| StoreError::Backend(e.to_string()))?),
        };
        // Piece 2c. A contract with `reassigned_to` set is in transit, which is
        // neither active nor archived. Archived wins: a consumed contract is never
        // reassigned, and one that somehow carried both is not usable either way.
        let reassigned_to = row.get::<Option<String>>("reassigned_to")
            .map_err(|e| StoreError::Backend(format!("reassigned_to: {e}")))?;
        let counter: i64 = row.get("counter")
            .map_err(|e| StoreError::Backend(format!("reassignment_counter: {e}")))?;
        let status = match (archived, reassigned_to) {
            (true, _) => ContractStatus::Archived,
            (false, Some(t)) => ContractStatus::ReassignedAway {
                target: DomainId::new(t).map_err(|e| StoreError::Backend(e.to_string()))?,
                counter: counter as u64,
            },
            (false, None) => ContractStatus::Active,
        };
        Ok(ContractInfo {
            status,
            signatories: sigs.into_iter().map(PartyId).collect(),
            observers: obs.into_iter().map(PartyId).collect(),
            domain,
            counter: counter as u64,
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
             RETURN c.template_module AS module, c.template_name AS name, properties(c) AS props, \
                    NOT EXISTS { (c)<-[:CONSUMES]-() } AND c.reassigned_to IS NULL AS active, \
                    collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs"
        ).param("cid", id.0.clone()))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;

        let Some(row) = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))? else {
            return Ok(None);
        };
        // Two typed columns rather than two lookups in `props`: an absent property
        // then fails loudly. neo4rs deserializes a null column into unit and
        // `String` rejects it, so a node written before the split reports a
        // Backend error instead of yielding an empty module.
        // Name the property in the error. neo4rs reports only "Invalid type: unit
        // value, expected a string", which does not say which column was null.
        let module: String = row.get("module")
            .map_err(|e| StoreError::Backend(format!("template_module: {e}")))?;
        let name: String = row.get("name")
            .map_err(|e| StoreError::Backend(format!("template_name: {e}")))?;
        let code_ref = CodeRef::new(module, name);
        let props: HashMap<String, neo4rs::BoltType> =
            row.get("props").map_err(|e| StoreError::Backend(e.to_string()))?;
        let active: bool = row.get("active").map_err(|e| StoreError::Backend(e.to_string()))?;
        let signatories: Vec<String> = row.get("sigs").map_err(|e| StoreError::Backend(e.to_string()))?;
        let observers: Vec<String> = row.get("obs").map_err(|e| StoreError::Backend(e.to_string()))?;

        let mut fm = std::collections::BTreeMap::new();
        for (k, v) in props {
            // skip structural properties that are not payload leaves
            if crate::commit::RESERVED_CREATED.contains(&k.as_str()) {
                continue;
            }
            if let Some(sc) = bolt_to_scalar(&v) { fm.insert(k, sc); }
        }
        let arguments = altcanton_model::fieldmap::FieldMap(fm);
        Ok(Some(ContractRow { code_ref, arguments, signatories, observers, active }))
    }
}

/// Reconstruct a payload `Scalar` leaf from a raw Bolt value. Returns `None` for
/// Bolt types that never appear as payload leaves (e.g. `Null`), so callers can
/// filter them out of the reconstructed field map. `altcanton-view`'s `browse` reads every
/// payload through it too, so a listing and `resolve_contract` agree on what a leaf is.
pub fn bolt_to_scalar(v: &neo4rs::BoltType) -> Option<altcanton_model::fieldmap::Scalar> {
    use altcanton_model::fieldmap::Scalar;
    use neo4rs::BoltType as B;
    match v {
        B::Integer(i) => Some(Scalar::Int(i.value)),
        B::Boolean(b) => Some(Scalar::Bool(b.value)),
        B::String(s) => Some(Scalar::Str(s.value.clone())),
        B::List(l) => {
            let items: Option<Vec<Scalar>> = l.value.iter().map(bolt_to_scalar).collect();
            items.map(Scalar::List)
        }
        // The write side stores a `Timestamp` as a Neo4j temporal value, so without
        // this arm a timestamp field would read back as absent: the leaf would vanish
        // from the reconstructed map, and any id re-derived from it would differ.
        B::DateTime(dt) => {
            let fixed: chrono::DateTime<chrono::FixedOffset> = dt.try_into().ok()?;
            Some(Scalar::Timestamp(fixed.timestamp_micros()))
        }
        _ => None, // Null / other -> not a payload leaf
    }
}

/// Read-only projection of a committed contract, returned by `Neo4jStore::resolve_contract`.
#[derive(Debug, Clone)]
pub struct ContractRow {
    pub code_ref: CodeRef,
    pub arguments: altcanton_model::FieldMap,
    pub signatories: Vec<String>,
    pub observers: Vec<String>,
    pub active: bool,
}
