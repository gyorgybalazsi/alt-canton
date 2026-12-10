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

/// A SurrealQL expression for the reassignment half that decides where the contract `c`
/// names stands now (issue #401): `{ kind, counter, source, target, ledger_offset }`, or
/// `NONE` when no half is linked to it, which leaves it on the domain it entered this store
/// on, `created.domain`, at counter 0.
///
/// **A `created` record never changes after it is written**, so a contract's moves are read
/// from the `reassignment` records linked to it by `unassigns` and `assigns`, as Canton reads
/// a contract's state off its newest `ActiveContractStore` change
/// (`participant/store/ActiveContractStore.scala`, read 2026-12-09 at 3694e3f).
///
/// **The rule replays the write path piece 2c had**, which kept the state on `created` and
/// changed it only for a half above the stored counter, or for an assignment at the stored
/// counter to the domain the contract was in transit to. Over the halves at the highest
/// counter `n` (in a valid history one linked unassignment at most, since each unassignment
/// takes a fresh counter; of several, the first applied counts, as 2c's write did):
///
/// - an assignment at `n` decides when no unassignment at `n` is linked, when it was applied
///   before that unassignment (its `ledger_offset` is lower), or when it assigns to that
///   unassignment's target. Of several, the first applied decides: piece 2c ignored the rest.
/// - otherwise the unassignment at `n` decides, and the contract is in transit.
///
/// A half below `n` never decided anything, so the order halves arrive in still does not
/// change where the contract ends up. An in-transit contract's domain is its deciding
/// unassignment's `source`, which is what 2c's unchanged `domain` held whenever check 4 ran,
/// since that check requires the stored domain to be the source.
///
/// **Departures from Canton.** Canton writes an indexed change log per synchronizer and reads
/// a contract's latest change there; this decides at read time, from the graph edges, one
/// placement per participant. Canton reports a second assignment at one counter as an
/// irregularity; this keeps 2c's rule, under which the first applied silently wins. `$mv_*` names are local to the block, which ends
/// in its value rather than a `RETURN`: a `RETURN` would leave the enclosing closure.
pub fn latest_move(c: &str) -> String {
    format!(
        "{{ LET $mv_ids = array::concat({c}<-unassigns<-reassignment, {c}<-assigns<-reassignment); \
          IF array::len($mv_ids) = 0 {{ NONE }} ELSE {{ \
          LET $mv_rs = (SELECT kind, counter, source, target, ledger_offset FROM $mv_ids); \
          LET $mv_n = math::max($mv_rs.counter); \
          LET $mv_u = (SELECT * FROM $mv_rs WHERE counter = $mv_n AND kind = 'unassign' \
            ORDER BY ledger_offset LIMIT 1)[0]; \
          LET $mv_a = (SELECT * FROM $mv_rs WHERE counter = $mv_n AND kind = 'assign' \
            AND ($mv_u = NONE OR ledger_offset < $mv_u.ledger_offset OR target = $mv_u.target) \
            ORDER BY ledger_offset LIMIT 1)[0]; \
          $mv_a ?? $mv_u }} }}")
}

/// Where a contract stands, from its creation domain and its [`latest_move`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    /// The domain it sits on: the target of the deciding assignment, the source of the
    /// deciding unassignment, or the domain it entered this store on.
    pub domain: Option<String>,
    /// Set while it is in transit: the deciding half is an unassignment.
    pub reassigned_to: Option<String>,
    pub counter: u64,
}

impl Placement {
    /// Reads `created_domain` and the `move` field [`latest_move`] answered in `row`.
    pub fn of(row: &Row, created_domain: Option<String>, field: &str) -> Result<Placement, StoreError> {
        let Some(m) = row.get(field) else {
            return Ok(Placement { domain: created_domain, reassigned_to: None, counter: 0 });
        };
        let m = Row::of(m)?;
        let counter = u64::try_from(m.i64("counter")?)
            .map_err(|_| backend("a stored reassignment counter is negative"))?;
        match m.str("kind")?.as_str() {
            "assign" => Ok(Placement { domain: Some(m.str("target")?), reassigned_to: None, counter }),
            "unassign" => Ok(Placement { domain: Some(m.str("source")?),
                reassigned_to: Some(m.str("target")?), counter }),
            k => Err(backend(format!("a stored reassignment has kind {k:?}"))),
        }
    }
}

/// What every read asks of one contract, the record `c` names: whether it exists, whether a
/// CONSUMES edge points at it, its parties, the domain it entered this store on, and the
/// reassignment half that places it now ([`latest_move`]).
fn contract_fields(c: &str) -> String {
    format!(
        "{{ exists: record::exists({c}), archived: array::len({c}<-consumes) > 0, \
         domain: {c}.domain, move: {mv}, \
         package: {c}.package, module: {c}.template_module, name: {c}.template_name, create_arguments_canon: {c}.create_arguments_canon, \
         salt: {c}.salt, created_at_micros: {c}.created_at_micros, \
         sigs: array::distinct({c}->signatory->party.party_id), \
         obs: array::distinct({c}->observer->party.party_id) }}", mv = latest_move(c))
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
    let place = Placement::of(&row, row.opt_str("domain")?, "move")?;
    let domain = match place.domain {
        None => None,
        Some(d) => Some(DomainId::new(d).map_err(backend)?),
    };
    // Piece 2c. A contract whose deciding half is an unassignment is in transit, which is
    // neither active nor archived. Archived wins: a consumed contract is never
    // reassigned, and one that somehow carried both is not usable either way.
    let status = match (archived, place.reassigned_to) {
        (true, _) => ContractStatus::Archived,
        (false, Some(t)) => ContractStatus::ReassignedAway {
            target: DomainId::new(t).map_err(backend)?,
            counter: place.counter,
        },
        (false, None) => ContractStatus::Active,
    };
    Ok(ContractInfo {
        status,
        signatories: row.strs("sigs")?.into_iter().map(PartyId).collect(),
        observers: row.strs("obs")?.into_iter().map(PartyId).collect(),
        domain,
        counter: place.counter,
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
        let active = !row.bool("archived")?
            && Placement::of(&row, None, "move")?.reassigned_to.is_none();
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
