//! The participant's command deduplication table, kept in its own database.
//!
//! A `dedup` record is a document, not a node of the event graph: one per change,
//! keyed `dedup:[command_id, act_as]`, with `act_as` sorted, so the same set of
//! parties in another order names the same record. It holds:
//!
//! | Field | Meaning |
//! |---|---|
//! | `state` | `pending` from just before the request is ordered, `unknown` once it was sequenced and its answer never arrived, `accepted` once it committed |
//! | `domain`, `root_hash` | where the request was ordered, and its root hash, which is how the apply path finds the record |
//! | `sequence` | for `unknown`, the request's sequence; for `accepted`, the offset its transaction was applied at |
//! | `transaction` | for `accepted`, a link to the `transaction` record that committed it |
//! | `at` | microseconds since the Unix epoch, on this node's clock: when the record was written, and for `accepted`, when the acceptance was |
//!
//! **The acceptance is written with the transaction.** `write_projection` marks the
//! record whose `domain` and `root_hash` match `accepted` in the same script that
//! creates the `transaction` record, so a node that stops between applying a
//! request and answering its client still holds the acceptance.
//!
//! **A `pending` record that no running submission holds reads as unknown.** The
//! node that wrote it stopped, or its client hung up, after the request may have
//! been ordered. It stays refused until the window passes, unless the apply path
//! later marks it accepted.

use altcanton_store::script::{self, bytes, int, string, strings, Row, Script};
use altcanton_store::SurrealStore;
use altcanton_validation::StoreError;

/// What the table holds for one change inside the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recorded {
    /// Written before ordering, and no answer recorded since.
    Pending,
    /// Sequenced at `sequence`, and its answer never arrived.
    Unknown { sequence: Option<u64> },
    /// Committed: its transaction was applied at `offset` on `domain`.
    Accepted { domain: String, offset: u64 },
}

fn record(s: &mut Script, command_id: &str, act_as: &[String]) -> String {
    let mut sorted = act_as.to_vec();
    sorted.sort();
    sorted.dedup();
    let c = s.bind(string(command_id));
    let a = s.bind(strings(sorted));
    s.let_var(format!("type::record('dedup', [{c}, {a}])"))
}

/// Microseconds since the Unix epoch, on this node's clock.
pub fn now_micros() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as i64).unwrap_or(0)
}

/// What the table holds for the change, ignoring a record written at or before
/// `cutoff`, microseconds since the epoch. It only reads, so it never conflicts
/// with a concurrent write; [`prune`] deletes what it ignores.
pub async fn lookup(store: &SurrealStore, command_id: &str, act_as: &[String], cutoff: i64)
    -> Result<Option<Recorded>, StoreError>
{
    let mut s = Script::new();
    let r = record(&mut s, command_id, act_as);
    let i = s.stmt(format!(
        "RETURN {{ state: {r}.state, domain: {r}.domain, sequence: {r}.sequence, at: {r}.at }}"));
    let mut resp = store.run(s).await?;
    let v = script::take(&mut resp, i)?;
    let row = Row::of(&v)?;
    if row.opt_i64("at")?.is_some_and(|at| at <= cutoff) {
        return Ok(None);
    }
    let sequence = row.opt_i64("sequence")?.map(|n| n as u64);
    match row.opt_str("state")?.as_deref() {
        None => Ok(None),
        Some("pending") => Ok(Some(Recorded::Pending)),
        Some("unknown") => Ok(Some(Recorded::Unknown { sequence })),
        Some("accepted") => Ok(Some(Recorded::Accepted {
            domain: row.str("domain")?,
            offset: sequence.ok_or_else(|| StoreError::Backend(format!(
                "the accepted dedup record of {command_id} has no sequence")))?,
        })),
        Some(other) => Err(StoreError::Backend(format!(
            "the dedup record of {command_id} has state {other:?}"))),
    }
}

/// Deletes every record written at or before `cutoff`: housekeeping only, since
/// [`lookup`] already ignores them. A failure here refuses nothing.
pub async fn prune(store: &SurrealStore, cutoff: i64) -> Result<(), StoreError> {
    let mut s = Script::new();
    let cut = s.bind(int(cutoff));
    s.stmt(format!("DELETE dedup WHERE at <= {cut} RETURN NONE"));
    store.run(s).await.map(|_| ())
}

/// Writes the change `pending` on `domain` under `root_hash`, just before the
/// request is ordered. It replaces whatever record the change had, which
/// [`lookup`] has just found absent.
pub async fn record_pending(store: &SurrealStore, command_id: &str, act_as: &[String],
    domain: &str, root_hash: &[u8; 32], at: i64) -> Result<(), StoreError>
{
    let mut s = Script::new();
    let r = record(&mut s, command_id, act_as);
    let d = s.bind(string(domain));
    let h = s.bind(bytes(root_hash.to_vec()));
    let at = s.bind(int(at));
    s.stmt(format!(
        "UPSERT {r} CONTENT {{ state: 'pending', domain: {d}, root_hash: {h}, at: {at} }} RETURN NONE"));
    store.run(s).await.map(|_| ())
}

/// Marks the change accepted at `offset`, at `at`, as the apply path already
/// has. It matters only where the apply path wrote nothing for this request.
/// The window runs from the acceptance, as Canton's runs from the completion.
pub async fn record_accepted(store: &SurrealStore, command_id: &str, act_as: &[String],
    offset: u64, at: i64) -> Result<(), StoreError>
{
    let mut s = Script::new();
    let r = record(&mut s, command_id, act_as);
    let off = s.bind(int(offset as i64));
    let at = s.bind(int(at));
    s.stmt(format!("UPDATE {r} SET state = 'accepted', sequence = {off}, at = {at} RETURN NONE"));
    store.run(s).await.map(|_| ())
}

/// The request may have been ordered, and its answer never arrived: the change
/// stays refused as unknown, at `sequence` when one is known. It applies only to
/// a record still `pending`, so an acceptance the apply path wrote meanwhile stays.
pub async fn record_unknown(store: &SurrealStore, command_id: &str, act_as: &[String],
    sequence: Option<u64>) -> Result<(), StoreError>
{
    let mut s = Script::new();
    let r = record(&mut s, command_id, act_as);
    let n = s.bind(sequence.map(|n| int(n as i64)).unwrap_or(surrealdb::types::Value::None));
    s.stmt(format!(
        "UPDATE {r} SET state = 'unknown', sequence = {n} WHERE state = 'pending' RETURN NONE"));
    store.run(s).await.map(|_| ())
}

/// The request was rejected, or was never ordered: the change is free for a retry.
pub async fn record_rejected(store: &SurrealStore, command_id: &str, act_as: &[String])
    -> Result<(), StoreError>
{
    let mut s = Script::new();
    let r = record(&mut s, command_id, act_as);
    s.stmt(format!("DELETE {r} WHERE state = 'pending' RETURN NONE"));
    store.run(s).await.map(|_| ())
}

/// The statement `write_projection` carries: the record this request wrote
/// before ordering becomes `accepted`, linked to its transaction `t`, in the
/// same transaction as everything else the apply writes.
pub(crate) fn accept_in(s: &mut Script, domain: &str, offset: &str, root_hash: &str, t: &str) {
    let at = s.bind(int(now_micros()));
    s.stmt(format!(
        "UPDATE dedup SET state = 'accepted', sequence = {offset}, transaction = {t}, at = {at} \
         WHERE domain = {domain} AND root_hash = {root_hash} RETURN NONE"));
}
