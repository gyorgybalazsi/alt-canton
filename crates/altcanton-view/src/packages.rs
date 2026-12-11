//! The packages a participant has taken, kept in its own database (issue #315, the runtime party
//! allocation design, R10), as Canton keeps uploaded DARs in its participant's store.
//!
//! One table, of documents outside the event graph:
//!
//! | Record | Fields |
//! |---|---|
//! | `package:⟨package id, hex⟩` | `package_id`, `module`, `version`, `source` (the 32-byte source id, or empty when unknown), `component` (the wasm bytes), `size`, `known_since` (microseconds since the epoch) |
//!
//! **The record id is the package id, the SHA-256 of the bytes**, so storing a package twice is
//! a no-op that keeps the first `known_since`, and the bytes a row holds always hash to its id.
//! **A source, once known, never changes**: a package imported from a `--component` file has
//! none, and [`set_source`] fills it in once, from an upload that names its bundle. **A package is
//! removed only by [`remove`]** (issue #443), so a restart loads every package stored and not removed. The bytes are checked by the caller before they are written here, and
//! read back strictly: a row whose bytes do not hash to its id is a store error, not a package.

use altcanton_model::{PackageId, SourceId};
use altcanton_store::script::{self, bytes, int, rows, string, Row, Script};
use altcanton_store::SurrealStore;
use altcanton_validation::StoreError;

/// One stored package, without its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredPackage {
    pub package: PackageId,
    pub module: String,
    pub version: String,
    /// The source bundle's id, or `None` for a package imported from a `--component` file.
    pub source: Option<SourceId>,
    pub size: u64,
    pub known_since: i64,
}

fn backend(m: String) -> StoreError { StoreError::Backend(m) }

fn record_of(s: &mut Script, package: &PackageId) -> String {
    let i = s.bind(string(package.to_hex()));
    s.let_var(format!("type::record('package', {i})"))
}

/// Store `component` as `package`, unless a package of that id is stored already. True when this
/// call stored it. `package` must be the hash of `component`; it is checked here, so no row
/// names bytes it does not hold.
pub async fn insert(store: &SurrealStore, meta: &StoredPackage, component: &[u8]) -> Result<bool, StoreError> {
    if PackageId::of_bytes(component) != meta.package {
        return Err(backend(format!("package {}: the bytes given hash to another id", meta.package)));
    }
    let mut s = Script::transaction();
    let r = record_of(&mut s, &meta.package);
    let (p, m, v) = (s.bind(string(meta.package.to_hex())), s.bind(string(meta.module.clone())),
        s.bind(string(meta.version.clone())));
    let (src, c) = (s.bind(bytes(meta.source.map(|x| x.0.to_vec()).unwrap_or_default())), s.bind(bytes(component.to_vec())));
    let (n, k) = (s.bind(int(meta.size as i64)), s.bind(int(meta.known_since)));
    let fresh = s.let_var(format!("{r}.package_id = NONE"));
    s.stmt(format!("IF {fresh} {{ CREATE {r} CONTENT {{ package_id: {p}, module: {m}, version: {v}, source: {src}, \
        component: {c}, size: {n}, known_since: {k} }} RETURN NONE }}"));
    let i = s.stmt(format!("RETURN {fresh}"));
    let mut resp = store.run(s).await?;
    Ok(matches!(script::take(&mut resp, i)?, surrealdb::types::Value::Bool(true)))
}

fn meta_of(row: &Row) -> Result<StoredPackage, StoreError> {
    let id = row.str("package_id")?;
    let package = PackageId::from_hex(&id).ok_or_else(|| backend(format!("package_id {id}: not a package id")))?;
    let source = match row.bytes("source")? {
        b if b.is_empty() => None,
        b => Some(SourceId(b.try_into().map_err(|_| backend(format!("package {id}: its source is not 32 bytes")))?)),
    };
    Ok(StoredPackage { package, module: row.str("module")?, version: row.str("version")?, source,
        size: u64::try_from(row.i64("size")?).map_err(|_| backend(format!("package {id}: a negative size")))?,
        known_since: row.i64("known_since")? })
}

/// Give a stored package whose source is unknown the source `source`, and answer the source the
/// row holds afterwards: `source` when it was unknown or already that, another one when the row
/// named another first, and `None` when no package of that id is stored.
pub async fn set_source(store: &SurrealStore, package: &PackageId, source: &SourceId)
    -> Result<Option<SourceId>, StoreError>
{
    let mut s = Script::transaction();
    let r = record_of(&mut s, package);
    let (src, none) = (s.bind(bytes(source.0.to_vec())), s.bind(bytes(Vec::new())));
    s.stmt(format!("IF {r}.package_id != NONE AND {r}.source = {none} {{ UPDATE {r} SET source = {src} RETURN NONE }}"));
    let i = s.stmt(format!("SELECT package_id, module, version, source, size, known_since FROM {r}"));
    let mut resp = store.run(s).await?;
    let v = script::take(&mut resp, i)?;
    Ok(rows(&v)?.first().map(meta_of).transpose()?.and_then(|m| m.source))
}

/// Whether any contract created under `package` is active here: an open record in the `active`
/// table (the ACS's head, #338), as Canton's `packageUsage` reads its active contract store. A
/// contract archived, or reassigned away, is not; one reassigned away and back is again. The scan
/// walks the ACS and reads each contract's `created` record, and a removal is a rare
/// administrator's call.
pub async fn in_use(store: &SurrealStore, package: &PackageId) -> Result<bool, StoreError> {
    let mut s = Script::new();
    let p = s.bind(string(package.to_hex()));
    let i = s.stmt(format!("RETURN array::len(SELECT VALUE id FROM active \
        WHERE type::record('created', contract_id).package = {p} LIMIT 1) > 0"));
    let mut resp = store.run(s).await?;
    Ok(matches!(script::take(&mut resp, i)?, surrealdb::types::Value::Bool(true)))
}

/// Delete the stored package, and answer whether a row was there.
pub async fn remove(store: &SurrealStore, package: &PackageId) -> Result<bool, StoreError> {
    let mut s = Script::transaction();
    let r = record_of(&mut s, package);
    let held = s.let_var(format!("{r}.package_id != NONE"));
    s.stmt(format!("DELETE {r} RETURN NONE"));
    let i = s.stmt(format!("RETURN {held}"));
    let mut resp = store.run(s).await?;
    Ok(matches!(script::take(&mut resp, i)?, surrealdb::types::Value::Bool(true)))
}

/// Every stored package, without its bytes, in the order they became known (ties by id).
pub async fn list(store: &SurrealStore) -> Result<Vec<StoredPackage>, StoreError> {
    let mut s = Script::new();
    let i = s.stmt("SELECT package_id, module, version, source, size, known_since FROM package \
        ORDER BY known_since, package_id");
    let mut resp = store.run(s).await?;
    let v = script::take(&mut resp, i)?;
    rows(&v)?.iter().map(meta_of).collect()
}

/// One stored package, without its bytes, or `None`.
pub async fn get(store: &SurrealStore, package: &PackageId) -> Result<Option<StoredPackage>, StoreError> {
    let mut s = Script::new();
    let r = record_of(&mut s, package);
    let i = s.stmt(format!("SELECT package_id, module, version, source, size, known_since FROM {r}"));
    let mut resp = store.run(s).await?;
    let v = script::take(&mut resp, i)?;
    rows(&v)?.first().map(meta_of).transpose()
}

/// Every stored package with its bytes, in the order they became known, as a participant loads
/// them at start. **Each row's bytes must hash to its id**, or the read fails.
pub async fn load_all(store: &SurrealStore) -> Result<Vec<(StoredPackage, Vec<u8>)>, StoreError> {
    let mut s = Script::new();
    let i = s.stmt("SELECT * FROM package ORDER BY known_since, package_id");
    let mut resp = store.run(s).await?;
    let v = script::take(&mut resp, i)?;
    rows(&v)?.iter().map(|row| {
        let meta = meta_of(row)?;
        let component = row.bytes("component")?;
        if PackageId::of_bytes(&component) != meta.package {
            return Err(backend(format!("package {}: its stored bytes hash to another id", meta.package)));
        }
        Ok((meta, component))
    }).collect()
}
