//! The participant's command deduplication table, kept in its own database.
//!
//! A `dedup` record is a document, not a node of the event graph: one per change,
//! keyed `dedup:[user_id, command_id, act_as]`, with `act_as` sorted, so the same set of
//! parties in another order names the same record. The user id joined the key with issue
//! #317's A2 (D7), as Canton's `ChangeId` holds it; under `--auth none` it is the empty
//! string, so every client shares one change space as before. It holds:
//!
//! | Field | Meaning |
//! |---|---|
//! | `state` | `pending` from just before the request is ordered, `unknown` once it was sequenced and its answer never arrived, `accepted` once it committed |
//! | `domain`, `root_hash` | where the request was ordered, and its root hash, which is how the apply path finds the record |
//! | `sequence` | for `unknown`, the request's sequence; for `accepted`, the offset its transaction was applied at |
//! | `transaction` | for `accepted`, a link to the `transaction` record that committed it |
//! | `at` | microseconds since the Unix epoch, on this node's clock: when the record was written, and for `accepted`, when the acceptance was |
//! | `max_record_time` | the request's `max_record_time` (the ledger time design, L8): no orderer stamps it later |
//! | `seen` | the sequence this node's apply loop saw its own request at, whatever became of it |
//! | `watermark` | the domain's watermark when `pending` was written: the next sequence this node expected, or none on a domain it had applied nothing on |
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
//!
//! **Unless the domain shows it never was** (the ledger time design, T4b). Once this
//! node has applied a sequence on the record's domain stamped after the request's
//! `max_record_time`, every request stamped in time precedes it, because a domain's
//! record times never decrease, and the apply loop marks its own request `seen` before
//! the watermark passes it. A `pending` or `unknown` record that no sequence was ever
//! seen for, nor any came back to the submitter, then names a request no orderer
//! will ever sequence, and [`lookup`] lets the change through.
//!
//! **Only if the watermark has moved past where it stood when the record was written.**
//! The watermark's gap check makes every sequence after the first one this node applied
//! on a domain pass through the apply loop, so a request ordered after the record was
//! written was seen, unless the store had applied nothing on the domain yet: a fresh
//! store may start part-way through, and a node that stopped before its first apply could
//! then resume past its own request unseen. A record written then never settles (found
//! by independent review). Requiring the watermark to have moved also keeps a
//! renumbered sequencer, whose sequences the watermark reads as already applied, from
//! settling anything on a record time the watermark kept from before. Canton does the same:
//! `InFlightSubmissionTracker` schedules `pullTimelyRejectEvent` for the record time of
//! a submission's sequencing timeout, and `observeSequencedRootHash` takes the
//! submission out of the unsequenced map, by root hash as here, once its request is
//! seen sequenced (participant `protocol/submission/InFlightSubmissionTracker.scala`,
//! at 3694e3f, read 2026-12-04). A record written before T4b has no
//! `max_record_time`, and stays refused.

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

fn record(s: &mut Script, user_id: &str, command_id: &str, act_as: &[String]) -> String {
    let mut sorted = act_as.to_vec();
    sorted.sort();
    sorted.dedup();
    let u = s.bind(string(user_id));
    let c = s.bind(string(command_id));
    let a = s.bind(strings(sorted));
    s.let_var(format!("type::record('dedup', [{u}, {c}, {a}])"))
}

/// Microseconds since the Unix epoch, on this node's clock.
pub fn now_micros() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as i64).unwrap_or(0)
}

/// What the table holds for the change, ignoring a record written at or before
/// `cutoff`, microseconds since the epoch. It only reads, so it never conflicts
/// with a concurrent write; [`prune`] deletes what it ignores.
pub async fn lookup(store: &SurrealStore, user_id: &str, command_id: &str, act_as: &[String], cutoff: i64)
    -> Result<Option<Recorded>, StoreError>
{
    let mut s = Script::new();
    let r = record(&mut s, user_id, command_id, act_as);
    let w = s.let_var(format!("type::record('counter', ['applied_seq', {r}.domain])"));
    let i = s.stmt(format!(
        "RETURN {{ state: {r}.state, domain: {r}.domain, sequence: {r}.sequence, at: {r}.at, \
         max_record_time: {r}.max_record_time, seen: {r}.seen, watermark: {r}.watermark, \
         applied_record_time: {w}.record_time, applied: {w}.value }}"));
    let mut resp = store.run(s).await?;
    let v = script::take(&mut resp, i)?;
    let row = Row::of(&v)?;
    if row.opt_i64("at")?.is_some_and(|at| at <= cutoff) {
        return Ok(None);
    }
    let sequence = row.opt_i64("sequence")?.map(|n| n as u64);
    let state = row.opt_str("state")?;
    if matches!(state.as_deref(), Some("pending" | "unknown")) && sequence.is_none()
        && row.opt_i64("seen")?.is_none()
        && passed(row.opt_i64("max_record_time")?, row.opt_i64("applied_record_time")?)
        && moved(row.opt_i64("watermark")?, row.opt_i64("applied")?)
    {
        return Ok(None);
    }
    match state.as_deref() {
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

/// Whether this node has applied a sequence stamped after `max_record_time`: never for a
/// record without one, or a domain whose watermark carries no record time.
fn passed(max_record_time: Option<i64>, applied_record_time: Option<i64>) -> bool {
    matches!((max_record_time, applied_record_time), (Some(max), Some(applied)) if applied > max)
}

/// Whether the watermark has moved past where it stood when the record was written: never
/// for a record written before this node applied anything on the domain.
fn moved(at_write: Option<i64>, now: Option<i64>) -> bool {
    matches!((at_write, now), (Some(then), Some(now)) if now > then)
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
/// request is ordered, with the request's `max_record_time` if it carries one. It
/// replaces whatever record the change had, which [`lookup`] has just found absent
/// or settled.
#[allow(clippy::too_many_arguments)]
pub async fn record_pending(store: &SurrealStore, user_id: &str, command_id: &str, act_as: &[String],
    domain: &str, root_hash: &[u8; 32], max_record_time: Option<i64>, at: i64) -> Result<(), StoreError>
{
    let mut s = Script::new();
    let r = record(&mut s, user_id, command_id, act_as);
    let u = s.bind(string(user_id));
    let c = s.bind(string(command_id));
    let d = s.bind(string(domain));
    let h = s.bind(bytes(root_hash.to_vec()));
    let m = s.bind(max_record_time.map(int).unwrap_or(surrealdb::types::Value::None));
    let at = s.bind(int(at));
    s.stmt(format!(
        "UPSERT {r} CONTENT {{ state: 'pending', user_id: {u}, command_id: {c}, domain: {d}, root_hash: {h}, max_record_time: {m}, \
         watermark: type::record('counter', ['applied_seq', {d}]).value, at: {at} }} RETURN NONE"));
    store.run(s).await.map(|_| ())
}

/// Marks the change accepted at `offset`, at `at`, as the apply path already
/// has. It matters only where the apply path wrote nothing for this request.
/// The window runs from the acceptance, as Canton's runs from the completion.
pub async fn record_accepted(store: &SurrealStore, user_id: &str, command_id: &str, act_as: &[String],
    offset: u64, at: i64) -> Result<(), StoreError>
{
    let mut s = Script::new();
    let r = record(&mut s, user_id, command_id, act_as);
    let off = s.bind(int(offset as i64));
    let at = s.bind(int(at));
    s.stmt(format!("UPDATE {r} SET state = 'accepted', sequence = {off}, at = {at} RETURN NONE"));
    store.run(s).await.map(|_| ())
}

/// The request may have been ordered, and its answer never arrived: the change
/// stays refused as unknown, at `sequence` when one is known. It applies only to
/// a record still `pending`, so an acceptance the apply path wrote meanwhile stays.
pub async fn record_unknown(store: &SurrealStore, user_id: &str, command_id: &str, act_as: &[String],
    sequence: Option<u64>) -> Result<(), StoreError>
{
    let mut s = Script::new();
    let r = record(&mut s, user_id, command_id, act_as);
    let n = s.bind(sequence.map(|n| int(n as i64)).unwrap_or(surrealdb::types::Value::None));
    s.stmt(format!(
        "UPDATE {r} SET state = 'unknown', sequence = {n} WHERE state = 'pending' RETURN NONE"));
    store.run(s).await.map(|_| ())
}

/// The request was rejected, or was never ordered: the change is free for a retry.
pub async fn record_rejected(store: &SurrealStore, user_id: &str, command_id: &str, act_as: &[String])
    -> Result<(), StoreError>
{
    let mut s = Script::new();
    let r = record(&mut s, user_id, command_id, act_as);
    s.stmt(format!("DELETE {r} WHERE state = 'pending' RETURN NONE"));
    store.run(s).await.map(|_| ())
}

/// This node's apply loop saw its own request, under `root_hash` on `domain`, sequenced
/// at `sequence`. It runs before the watermark passes that sequence, so a record the
/// request wrote can never be settled as unsequenced (see the module docs). A record
/// already answered is left alone.
pub async fn record_seen(store: &SurrealStore, domain: &str, root_hash: &[u8; 32], sequence: u64)
    -> Result<(), StoreError>
{
    let mut s = Script::new();
    let d = s.bind(string(domain));
    let h = s.bind(bytes(root_hash.to_vec()));
    let n = s.bind(int(sequence as i64));
    s.stmt(format!(
        "UPDATE dedup SET seen = {n} WHERE domain = {d} AND root_hash = {h} \
         AND state IN ['pending', 'unknown'] RETURN NONE"));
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
