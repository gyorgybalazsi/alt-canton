//! The ACS's activation facts (#338): what `reads::active_contracts` reads instead of every
//! contract ever created.
//!
//! **Each activation of a contract on a domain is one record**, written in the same
//! transaction as the update that made it: a witnessed create, or an assignment. Its key is
//! `[contract id, domain, activation offset]`.
//!
//! - **`active` holds the activations still open at the ledger end.** A read at the end walks
//!   exactly these, in key order, so it costs the size of the ACS and nothing more.
//! - **`deactivation` holds the closed ones**, keyed `[deactivation offset, contract id, domain,
//!   activation offset]`. A deactivation (a witnessed consuming exercise, or an unassignment)
//!   moves the open activation of that contract on that domain from `active` to here. A read
//!   at an earlier offset X adds the activations closed after X, a key range that starts at
//!   `[X + 1]`, so its overhead is the updates since X, never the history before it.
//!
//! **A create opens a record only where a hosted witness is a stakeholder.** Only those see
//! the contract in the ACS, and only a stakeholder's participant is told of its archive, so a
//! record opened for a mere witness would never close.
//!
//! **A read is stable while updates apply.** `reads::active_contracts` fixes the ledger end at
//! its first page and reads the records as they stood then (its `AcsCursor` says how).
//!
//! **These records hold R6's rule exactly** (`docs/design/260-read-api.md`): a contract is
//! active on D at X when its latest activation on D at or before X has no later deactivation
//! on D at or before X. A new activation on D closes an open one there at its own offset,
//! so at any X at most one record of a contract on a domain covers X, and it is the latest
//! activation. A deactivation that finds nothing open changes nothing, as R6 ignores a
//! deactivation before the activation it would close. A contract created and archived in
//! one transaction is closed at the offset that opened it, and so covers no offset.
//!
//! Canton keeps the same split: activation and deactivation events with offsets, and an
//! "Active Contracts Head Snapshot" (ACHS) its ACS reader uses when it can
//! (`ACSReader.scala`, `fetchActiveIds`; `AchsMaintenancePipe.scala`; read 2026-12-08 at
//! digital-asset/canton 3694e3f). Canton maintains its head snapshot behind the indexer and
//! falls back to the full activation filter tables for an offset older than the snapshot.
//! Here the head is maintained in the write itself, since one worker applies every update,
//! and an older offset reads the deactivations after it instead of falling back.

use altcanton_store::script::{strings, Script};

/// Opens an activation at `lo` on `d` for each contract in `cids`, all created by the update
/// being written. A created contract is new, so nothing of it is open to close.
pub(crate) fn created(sc: &mut Script, d: &str, lo: &str, cids: Vec<String>) {
    if cids.is_empty() { return; }
    let cs = sc.bind(strings(cids));
    sc.stmt(format!(
        "INSERT INTO active array::map({cs}, |$c| {{ id: type::record('active', [$c, {d}, {lo}]), \
         contract_id: $c, domain: {d}, activated: {lo}, counter: 0, assigned: false }}) RETURN NONE"));
}

/// Opens an activation of `cid` on `d` at `lo`, an assignment at reassignment counter `n`,
/// closing any open one there first.
pub(crate) fn assigned(sc: &mut Script, d: &str, lo: &str, cid: &str, n: &str) {
    close(sc, d, lo, &format!("[{cid}]"));
    sc.stmt(format!(
        "INSERT INTO active {{ id: type::record('active', [{cid}, {d}, {lo}]), \
         contract_id: {cid}, domain: {d}, activated: {lo}, counter: {n}, assigned: true }} RETURN NONE"));
}

/// Closes, at `lo`, the open activations on `d` of the contracts in `cids`.
pub(crate) fn deactivated(sc: &mut Script, d: &str, lo: &str, cids: Vec<String>) {
    if cids.is_empty() { return; }
    let cs = sc.bind(strings(cids));
    close(sc, d, lo, &cs);
}

/// `cids` is a SurrealQL expression for an array of contract ids. Two statements for any
/// number of contracts: SurrealDB's cost is per statement (#291).
fn close(sc: &mut Script, d: &str, lo: &str, cids: &str) {
    let gone = sc.let_var(format!("(DELETE active WHERE contract_id IN {cids} AND domain = {d} RETURN BEFORE)"));
    sc.stmt(format!(
        "INSERT INTO deactivation array::map({gone}, |$a| {{ \
         id: type::record('deactivation', [{lo}, $a.contract_id, $a.domain, $a.activated]), \
         contract_id: $a.contract_id, domain: $a.domain, activated: $a.activated, counter: $a.counter, \
         assigned: $a.assigned, deactivated: {lo} }}) RETURN NONE"));
}
