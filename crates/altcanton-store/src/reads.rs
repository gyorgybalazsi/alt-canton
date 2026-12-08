use crate::script::{self, fieldmap_from_canon, string, Row, Script};
use crate::SurrealStore;
use altcanton_model::{CodeRef, ContractId, DomainId, PartyId};
use altcanton_validation::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use std::collections::HashMap;

fn backend(e: impl std::fmt::Display) -> StoreError { StoreError::Backend(e.to_string()) }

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

/// What every read asks of one contract, the record `c` names: whether it exists, whether a
/// CONSUMES edge points at it, its parties, and the fields piece 2a and 2c keep on it.
fn contract_fields(c: &str) -> String {
    format!(
        "{{ exists: record::exists({c}), archived: array::len({c}<-consumes) > 0, \
         domain: {c}.domain, reassigned_to: {c}.reassigned_to, \
         counter: {c}.reassignment_counter ?? 0, \
         package: {c}.package, module: {c}.template_module, name: {c}.template_name, create_arguments_canon: {c}.create_arguments_canon, \
         salt: {c}.salt, created_at_micros: {c}.created_at_micros, \
         sigs: array::distinct({c}->signatory->party.party_id), \
         obs: array::distinct({c}->observer->party.party_id) }}")
}

/// [`contract_fields`] of one contract, as one statement.
fn contract_query(s: &mut Script, id: &ContractId) -> usize {
    let cid = s.bind(string(id.0.clone()));
    let c = s.let_var(format!("type::record('created', {cid})"));
    s.stmt(format!("RETURN {}", contract_fields(&c)))
}

/// Reads one [`contract_query`] row as the validator's [`ContractInfo`].
fn info_from(v: &surrealdb::types::Value) -> Result<ContractInfo, StoreError> {
    let row = Row::of(v)?;
    // status: active unless a CONSUMES edge points at it; Unknown if the record is absent.
    if !row.bool("exists")? {
        return Ok(ContractInfo { status: ContractStatus::Unknown, signatories: vec![],
            observers: vec![], domain: None, counter: 0 });
    }
    let archived = row.bool("archived")?;
    // **Absent is `None`, and a malformed name is an error.** A record without a
    // `domain` makes `check_view_domain` refuse it closed. A name `DomainId::new`
    // refuses was never written by this code, so it is reported rather than read as
    // absent.
    let domain = match row.opt_str("domain")? {
        None => None,
        Some(d) => Some(DomainId::new(d).map_err(backend)?),
    };
    // Piece 2c. A contract with `reassigned_to` set is in transit, which is
    // neither active nor archived. Archived wins: a consumed contract is never
    // reassigned, and one that somehow carried both is not usable either way.
    let reassigned_to = row.opt_str("reassigned_to")?;
    let counter = row.i64("counter").map_err(|e| backend(format!("reassignment_counter: {e}")))?;
    let status = match (archived, reassigned_to) {
        (true, _) => ContractStatus::Archived,
        (false, Some(t)) => ContractStatus::ReassignedAway {
            target: DomainId::new(t).map_err(backend)?,
            counter: counter as u64,
        },
        (false, None) => ContractStatus::Active,
    };
    Ok(ContractInfo {
        status,
        signatories: row.strs("sigs")?.into_iter().map(PartyId).collect(),
        observers: row.strs("obs")?.into_iter().map(PartyId).collect(),
        domain,
        counter: counter as u64,
    })
}

impl SurrealStore {
    pub async fn contract_info_async(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        let mut s = Script::new();
        let i = contract_query(&mut s, id);
        let mut response = self.run(s).await?;
        info_from(&script::take(&mut response, i)?)
    }

    /// Every id's [`ContractInfo`] in one statement, so one round trip however many ids
    /// (issue #291). The statement maps [`contract_fields`], the fields
    /// [`contract_info_async`](Self::contract_info_async) reads, over the bound ids, and
    /// answers one row per id in the ids' order, so the two reads cannot disagree.
    pub async fn snapshot_for(&self, ids: &[ContractId]) -> Result<SnapshotStore, StoreError> {
        let mut map = HashMap::new();
        if ids.is_empty() {
            return Ok(SnapshotStore { map });
        }
        let mut s = Script::new();
        let bound = s.bind(script::strings(ids.iter().map(|id| id.0.clone())));
        let i = s.stmt(format!("RETURN array::map({bound}, |$id| {{ LET $c = type::record('created', $id); \
            RETURN {} }})", contract_fields("$c")));
        let mut response = self.run(s).await?;
        let rows = match script::take(&mut response, i)? {
            surrealdb::types::Value::Array(a) => a,
            other => return Err(backend(format!("snapshot: expected one row per id, got {other:?}"))),
        };
        // `array::map` keeps the input's length and order. A count that differs is a read
        // this code cannot pair with its ids, so it is reported rather than guessed at.
        if rows.len() != ids.len() {
            return Err(backend(format!("snapshot: {} rows for {} ids", rows.len(), ids.len())));
        }
        for (id, row) in ids.iter().zip(rows.iter()) {
            map.insert(id.0.clone(), info_from(row)?);
        }
        Ok(SnapshotStore { map })
    }

    /// Read-only resolution of a committed contract's code reference, create
    /// arguments, signatories/observers, and active status. Returns `None` if
    /// no `created` record with this `contract_id` exists.
    pub async fn resolve_contract(&self, id: &ContractId) -> Result<Option<ContractRow>, StoreError> {
        let mut s = Script::new();
        let i = contract_query(&mut s, id);
        let mut response = self.run(s).await?;
        let v = script::take(&mut response, i)?;
        let row = Row::of(&v)?;
        if !row.bool("exists")? {
            return Ok(None);
        }
        // An absent module or name fails loudly, naming the field, rather than yielding
        // an empty code reference.
        let module = row.str("module").map_err(|e| backend(format!("template_module: {e}")))?;
        let name = row.str("name").map_err(|e| backend(format!("template_name: {e}")))?;
        let code_ref = CodeRef::new(module, name);
        let package = row.str("package").ok().as_deref().and_then(altcanton_model::PackageId::from_hex)
            .ok_or_else(|| backend("package: a created record holds no 64-hex-digit package id"))?;
        let active = !row.bool("archived")? && row.get("reassigned_to").is_none();
        let arguments = fieldmap_from_canon("create_arguments_canon", row.get("create_arguments_canon"))?;
        // Strict, as the package is: a record without them cannot authenticate the contract
        // to a recipient, so it fails here rather than as a recipient's `contract_id`.
        let salt = row.bytes("salt")?.try_into().map(altcanton_model::Salt)
            .map_err(|b: Vec<u8>| backend(format!("salt: {} bytes, not 32", b.len())))?;
        let created_at = row.i64("created_at_micros")?;
        Ok(Some(ContractRow {
            package,
            salt,
            created_at,
            code_ref,
            arguments,
            signatories: row.strs("sigs")?,
            observers: row.strs("obs")?,
            active,
        }))
    }
}

/// Read-only projection of a committed contract, returned by `SurrealStore::resolve_contract`.
#[derive(Debug, Clone)]
pub struct ContractRow {
    /// The package the contract was created under.
    pub package: altcanton_model::PackageId,
    /// The salt and the creation time its id commits to (the ledger time design, L3, L4).
    pub salt: altcanton_model::Salt,
    pub created_at: i64,
    pub code_ref: CodeRef,
    pub arguments: altcanton_model::FieldMap,
    pub signatories: Vec<String>,
    pub observers: Vec<String>,
    pub active: bool,
}
