//! #254's pruning (`docs/design/254-pruning.md`): the gate (stage P1), which participant
//! offsets a prune may reach and the no-wait list it honours, and the prune itself (stage
//! P2, [`prune`]), which deletes whole transaction trees in batches between two marks.
//!
//! **A prune at offset `o` is safe only if, on every domain the store has used, `o` lies
//! below that domain's first unsafe offset** (design section 4), the least of:
//!
//! 1. **Commitments.** The first update on the domain whose record time is at or after the
//!    latest clean time, [`commitment_bound`] over the stored periods of every peer not on
//!    the domain's no-wait list, at or before the last checkpoint closed (`e_prev`). A domain
//!    with no checkpoint closed yet has nothing safe.
//! 2. **Deduplication.** The least offset of a transaction that an `accepted` deduplication
//!    record inside the window links: a resubmitted command is answered with it.
//! 3. **Ledger time.** The first update whose record time is at or after the domain's latest
//!    record time less twice its ledger time tolerance, so a pruned contract's id can never be
//!    created again (the design's Q9, an exception to the reimplement-only rule: Canton has
//!    no such bound).
//!
//! and `o` must be at most the ledger end. "Every domain the store has used" is every
//! domain with a watermark, whether or not the node still names it with `--domain`, as
//! Canton counts every synchronizer that is not wholly inactive.
//!
//! **The gate's own state is read in one transaction** (section 4.3): `e_prev` and the
//! periods come from one save of `save_commitments`, so a stale read can only refuse an
//! offset that is already safe, never pass an unsafe one. Reading `e_prev` and the periods
//! in two transactions could see a newer checkpoint without the outstanding period that
//! came with it. The ledger end is read in that same transaction, and every answer is
//! capped by it; the second script only finds the first update at or after each threshold,
//! and an update applied between the two scripts lies past that ledger end.
//!
//! **Derived from Canton** (Apache-2.0, `3694e3f`, read 2026-12-09):
//! `participant/pruning/FirstUnsafeOffsetComputation.scala` (the first unsafe offset as
//! the least of several bounds, every synchronizer counted, the ledger end check),
//! `participant/store/db/DbAcsCommitmentStore.scala`, `noOutstandingCommitments` (the
//! commitment bound and the no-wait filter), and `admin/participant/v30/pruning_service.proto`
//! (`GetSafePruningOffset`, `SetNoWaitCommitmentsFrom` and their siblings).

use crate::store::ParticipantStore;
use altcanton_model::DomainId;
use altcanton_store::script::{self, int, rows, string, strings, Script};
use altcanton_validation::commitment::{commitment_bound, Period, SafeToPrune};
use altcanton_validation::StoreError;
use std::collections::{BTreeMap, BTreeSet};

fn backend(e: impl std::fmt::Display) -> StoreError { StoreError::Backend(e.to_string()) }

/// Which bound makes an offset unsafe, named as `Prune`'s error names it (design section 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bound {
    AcsCommitments,
    Deduplication,
    LedgerTime,
    AfterLedgerEnd,
}

impl Bound {
    pub fn name(self) -> &'static str {
        match self {
            Bound::AcsCommitments => "acs_commitments",
            Bound::Deduplication => "deduplication",
            Bound::LedgerTime => "ledger_time",
            Bound::AfterLedgerEnd => "after_ledger_end",
        }
    }
}

/// One domain's first unsafe offset and the bound that sets it; `None` when every update
/// on the domain up to the ledger end is safe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainGate {
    pub domain: DomainId,
    pub first_unsafe: Option<(i64, Bound)>,
}

/// What the gate read: the ledger end, and each domain's first unsafe offset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gate {
    pub ledger_end: i64,
    pub domains: Vec<DomainGate>,
}

/// Why a prune at an offset is refused: the domain (none for the ledger end), the bound,
/// and the largest offset the gate allows, `0` when it allows none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub domain: Option<DomainId>,
    pub bound: Bound,
    pub largest_safe: i64,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unsafe to prune: ")?;
        if let Some(d) = &self.domain { write!(f, "domain {d}, ")?; }
        write!(f, "bound {}, largest safe offset {}", self.bound.name(), self.largest_safe)
    }
}

impl std::error::Error for Refusal {}

impl Gate {
    /// The largest offset a prune may reach, `0` when it may reach none: below every
    /// domain's first unsafe offset, and at most the ledger end.
    pub fn largest_safe(&self) -> i64 {
        self.domains.iter().filter_map(|d| d.first_unsafe.map(|(u, _)| u - 1))
            .fold(self.ledger_end, i64::min).max(0)
    }

    /// Whether a prune at `offset` is safe; if not, the bound that refuses it, on the domain
    /// whose first unsafe offset is lowest.
    pub fn check(&self, offset: i64) -> Result<(), Refusal> {
        let largest_safe = self.largest_safe();
        if offset > self.ledger_end {
            return Err(Refusal { domain: None, bound: Bound::AfterLedgerEnd, largest_safe });
        }
        let worst = self.domains.iter()
            .filter_map(|d| d.first_unsafe.map(|(u, b)| (u, b, &d.domain)))
            .filter(|(u, _, _)| offset >= *u)
            .min();
        match worst {
            None => Ok(()),
            Some((_, bound, domain)) => Err(Refusal { domain: Some(domain.clone()), bound, largest_safe }),
        }
    }
}

/// What a gate read needs besides the store.
#[derive(Clone, Debug, Default)]
pub struct GateParams {
    /// Which period states count as clean (Canton's `SafeToPruneCommitmentState`).
    pub accepted: SafeToPrune,
    /// The deduplication window's start, microseconds since the Unix epoch on this node's
    /// clock: an accepted record written after it still answers a resubmission.
    pub dedup_cutoff: i64,
    /// Each domain's ledger time tolerance, in microseconds: the greatest the domain has ever
    /// held (issue #407), so a lowered tolerance never loosens the gate. A domain with a record
    /// time missing here leaves no update on any domain safe, because its clock cannot be
    /// placed (`ledger_time_thresholds`).
    pub tolerances: BTreeMap<DomainId, i64>,
}

/// The domains the store has used: every one with a watermark.
pub async fn known_domains(store: &ParticipantStore) -> Result<Vec<DomainId>, StoreError> {
    let mut s = Script::new();
    let i = s.stmt("SELECT VALUE domain FROM counter WHERE name = 'applied_seq' AND domain != NONE ORDER BY domain");
    let mut r = store.inner.run(s).await?;
    let v = script::take(&mut r, i)?;
    match v {
        surrealdb::types::Value::Array(a) => a.iter().map(|x| match x {
            surrealdb::types::Value::String(d) => DomainId::new(d).map_err(backend),
            other => Err(backend(format!("a watermark's domain is {other:?}"))),
        }).collect(),
        other => Err(backend(format!("expected the watermarks' domains, found {other:?}"))),
    }
}

/// One domain's inputs, from the first script.
#[derive(Default)]
struct Inputs {
    record_time: Option<i64>,
    e_prev: Option<i64>,
    periods: BTreeMap<String, Vec<Period>>,
    no_wait: BTreeSet<String>,
    dedup: Option<i64>,
}

/// The gate as the store stands: section 4's bounds on every domain the store has used.
pub async fn gate(store: &ParticipantStore, params: &GateParams) -> Result<Gate, StoreError> {
    let (ledger_end, inputs) = read_inputs(store, params).await?;
    let mut domains = Vec::with_capacity(inputs.len());
    // Each domain's thresholds: the record time at or after which an update is unsafe, and
    // why. `i64::MIN` makes every update unsafe.
    let mut thresholds = Vec::new();
    let clocks: Vec<_> = inputs.iter().map(|(d, i)| (d.clone(), i.record_time)).collect();
    let ledger_time = ledger_time_thresholds(&clocks, &params.tolerances);
    for (domain, i) in &inputs {
        let acs = match i.e_prev {
            Some(e) => commitment_bound(e, &i.periods, &i.no_wait, params.accepted),
            None => i64::MIN,
        };
        thresholds.push((domain.clone(), acs, ledger_time[domain]));
    }
    let firsts = first_updates(store, &thresholds, None).await?;
    for ((domain, i), (acs, lt, _)) in inputs.iter().zip(firsts) {
        let bounds = [acs.map(|u| (u, Bound::AcsCommitments)), i.dedup.map(|u| (u, Bound::Deduplication)),
            lt.map(|u| (u, Bound::LedgerTime))];
        domains.push(DomainGate { domain: domain.clone(), first_unsafe: bounds.into_iter().flatten().min() });
    }
    Ok(Gate { ledger_end, domains })
}

/// Section 4.2 (3), the ledger time bound, for every domain at once (issue #407): the record
/// time at or after which an update on the domain is unsafe.
///
/// **The bound compares every domain's clock, not only the update's own.** A pruned update's
/// contract was created at some ledger time `c` within `tolerance_d` of the update's record time
/// `t`, so `c <= t + tolerance_d`. Its id can be created again on any domain `e` this store has
/// used whose latest record time is `R_e`, as long as `c >= R_e - tolerance_e`: a new create's
/// ledger time must lie within `tolerance_e` of its record time, and record times only grow. The
/// recreation that is easiest is on the domain with the least `R_e - tolerance_e`, the one whose
/// clock lags most, so an update on `d` is unsafe at `t >= min_e (R_e - tolerance_e) -
/// tolerance_d`. With one domain this is `R - 2 * tolerance`, the bound of §4.2.
///
/// `i64::MIN` (every update unsafe) for every domain when a domain that has a record time has no
/// tolerance, because its clock cannot be placed and any domain could be the one that lags. A
/// domain with no record time never stamped an update, so it is no recreation target (accepted:
/// an unplaced record time is not treated as an unplaced tolerance, because such a domain has
/// applied nothing a create could be compared with), and its own updates are unsafe whatever the
/// threshold (`first_updates`). **The premise `c <= t + tolerance_d` holds for a contract this
/// node saw created on `d`; one that arrived by assignment carries its origin domain's creation
/// time, which this bound does not cover (named in design §11, issue #457).**
pub fn ledger_time_thresholds(clocks: &[(DomainId, Option<i64>)], tolerances: &BTreeMap<DomainId, i64>)
    -> BTreeMap<DomainId, i64>
{
    let mut earliest = i64::MAX;
    for (d, r) in clocks {
        let Some(r) = r else { continue };
        match tolerances.get(d) {
            Some(tol) => earliest = earliest.min(r.saturating_sub(*tol)),
            None => return clocks.iter().map(|(d, _)| (d.clone(), i64::MIN)).collect(),
        }
    }
    clocks.iter().map(|(d, r)| {
        let bound = match (r, tolerances.get(d)) {
            (Some(_), Some(tol)) => earliest.saturating_sub(*tol),
            _ => i64::MIN,
        };
        (d.clone(), bound)
    }).collect()
}

/// Canton's `GetSafePruningOffset`: the largest offset at most `ledger_end` (and at most the
/// store's own ledger end) that the gate allows and whose updates, on every domain, are
/// stamped at or before `before_or_at`; `None` when there is none.
pub async fn safe_pruning_offset(store: &ParticipantStore, params: &GateParams, before_or_at: i64,
    ledger_end: i64) -> Result<Option<i64>, StoreError>
{
    let g = gate(store, params).await?;
    let mut safe = g.largest_safe().min(ledger_end);
    // The first update anywhere stamped after `before_or_at`. The threshold is exclusive,
    // so ask for the first at or after its successor.
    if let Some(after) = before_or_at.checked_add(1) {
        let all: Vec<_> = g.domains.iter().map(|d| (d.domain.clone(), i64::MAX, i64::MAX)).collect();
        if let Some(first) = first_updates(store, &all, Some(after)).await?.into_iter()
            .filter_map(|(_, _, t)| t).min()
        {
            safe = safe.min(first - 1);
        }
    }
    Ok((safe >= 1).then_some(safe))
}

async fn read_inputs(store: &ParticipantStore, params: &GateParams)
    -> Result<(i64, BTreeMap<DomainId, Inputs>), StoreError>
{
    let mut s = Script::transaction();
    let cutoff = s.bind(int(params.dedup_cutoff));
    let end = s.stmt("RETURN type::record('counter', ['ledger_offset']).value ?? 0");
    let wm = s.stmt("SELECT domain, record_time FROM counter WHERE name = 'applied_seq' AND domain != NONE");
    let st = s.stmt("SELECT domain, e_prev FROM acs_state");
    let pe = s.stmt("SELECT domain, peer, periods FROM acs_period");
    let nw = s.stmt("SELECT domain, participant FROM acs_no_wait");
    // A record whose transaction no longer exists bounds nothing, and left in, it would make
    // `math::min` over the group a float infinity (SurrealDB 4.0.1, found by review; 4.1.0 still
    // does, measured on 2026-12-10).
    let dd = s.stmt(format!("SELECT domain, math::min(transaction.ledger_offset) AS first FROM dedup \
        WHERE state = 'accepted' AND at > {cutoff} AND transaction.ledger_offset != NONE GROUP BY domain"));
    let mut r = store.inner.run(s).await?;
    let ledger_end = match script::take(&mut r, end)? {
        surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => n,
        other => return Err(backend(format!("ledger end {other:?}"))),
    };
    let mut out: BTreeMap<DomainId, Inputs> = BTreeMap::new();
    let dom = |row: &script::Row<'_>| -> Result<DomainId, StoreError> {
        DomainId::new(row.str("domain")?).map_err(backend)
    };
    for row in rows(&script::take(&mut r, wm)?)? {
        out.entry(dom(&row)?).or_default().record_time = row.opt_i64("record_time")?;
    }
    // The commitment state, the no-wait list and the dedup records of a domain without a
    // watermark bound nothing: no update was ever applied there.
    for row in rows(&script::take(&mut r, st)?)? {
        if let Some(i) = out.get_mut(&dom(&row)?) { i.e_prev = row.opt_i64("e_prev")?; }
    }
    for row in rows(&script::take(&mut r, pe)?)? {
        if let Some(i) = out.get_mut(&dom(&row)?) {
            i.periods.insert(row.str("peer")?, crate::commitment::decode_periods(&row.bytes("periods")?)?);
        }
    }
    for row in rows(&script::take(&mut r, nw)?)? {
        if let Some(i) = out.get_mut(&dom(&row)?) { i.no_wait.insert(row.str("participant")?); }
    }
    for row in rows(&script::take(&mut r, dd)?)? {
        if let Some(i) = out.get_mut(&dom(&row)?) { i.dedup = row.opt_i64("first")?; }
    }
    Ok((ledger_end, out))
}

/// For each `(domain, a, b)`, the least offset of an update (a transaction or a
/// reassignment) on the domain stamped at or after `a`, and at or after `b`; with `any`,
/// also the least stamped at or after `any`. An update with no record time is unsafe
/// whatever the threshold, because it cannot be placed in time.
///
/// **Each lookup is a range on the `domain, record_time` index**, not a walk of the
/// history: the first stamp at or after the threshold, then the least offset carrying that
/// stamp. Within one domain, offsets grow with sequences and record times never decrease,
/// so the first stamp's least offset is the least offset at or after the threshold. On
/// 200,000 transactions in one domain, a threshold near the head took 4 to 6 ms a
/// statement this way, and 520 ms as one walk of the `ledger_offset` index with the
/// threshold as a filter (SurrealDB 4.0.1 in memory, 2026-12-09; not measured again on 4.1.0).
async fn first_updates(store: &ParticipantStore, thresholds: &[(DomainId, i64, i64)], any: Option<i64>)
    -> Result<Vec<(Option<i64>, Option<i64>, Option<i64>)>, StoreError>
{
    let mut s = Script::new();
    let mut idx = Vec::with_capacity(thresholds.len());
    let first = |s: &mut Script, d: &str, t: i64| -> usize {
        let t = s.bind(int(t));
        let mut parts = Vec::new();
        for table in ["transaction", "reassignment"] {
            let r = s.let_var(format!("(SELECT VALUE record_time FROM {table} WHERE domain = {d} \
                AND record_time >= {t} ORDER BY record_time LIMIT 1)[0]"));
            for stamp in [r.as_str(), "NONE", "NULL"] {
                parts.push(format!("(SELECT VALUE ledger_offset FROM {table} WHERE domain = {d} \
                    AND record_time = {stamp} ORDER BY ledger_offset LIMIT 1)"));
            }
        }
        s.stmt(format!("RETURN array::flatten([{}])", parts.join(", ")))
    };
    for (domain, a, b) in thresholds {
        let d = s.bind(string(domain.as_str()));
        let ia = first(&mut s, &d, *a);
        let ib = first(&mut s, &d, *b);
        let ic = any.map(|t| first(&mut s, &d, t));
        idx.push((ia, ib, ic));
    }
    let mut r = store.inner.run(s).await?;
    let mut opt = |i: usize| -> Result<Option<i64>, StoreError> {
        let v = script::take(&mut r, i)?;
        let surrealdb::types::Value::Array(a) = &v else {
            return Err(backend(format!("expected offsets, found {v:?}")));
        };
        let mut least = None;
        for x in a.iter() {
            match x {
                surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) =>
                    least = Some(least.map_or(*n, |l: i64| l.min(*n))),
                other => return Err(backend(format!("expected an offset, found {other:?}"))),
            }
        }
        Ok(least)
    };
    idx.into_iter().map(|(a, b, c)| Ok((opt(a)?, opt(b)?, c.map(&mut opt).transpose()?.flatten()))).collect()
}

// ---------------------------------------------------------------------------------------
// The no-wait list (design D4, Canton's `SetNoWaitCommitmentsFrom` and its siblings)

/// Stop waiting for commitments from each of `participants` on each of `domains`. An empty
/// list on either side changes nothing, as in Canton.
pub async fn set_no_wait(store: &ParticipantStore, domains: &[DomainId], participants: &[String])
    -> Result<(), StoreError>
{
    let mut s = Script::transaction();
    for d in domains {
        let dv = s.bind(string(d.as_str()));
        for p in participants {
            let pv = s.bind(string(p.clone()));
            s.stmt(format!("UPSERT type::record('acs_no_wait', [{dv}, {pv}]) SET domain = {dv}, \
                participant = {pv} RETURN NONE"));
        }
    }
    store.inner.run(s).await?;
    Ok(())
}

/// Wait again for commitments from each of `participants` on each of `domains`.
pub async fn reset_no_wait(store: &ParticipantStore, domains: &[DomainId], participants: &[String])
    -> Result<(), StoreError>
{
    let mut s = Script::transaction();
    for d in domains {
        let dv = s.bind(string(d.as_str()));
        for p in participants {
            let pv = s.bind(string(p.clone()));
            s.stmt(format!("DELETE type::record('acs_no_wait', [{dv}, {pv}]) RETURN NONE"));
        }
    }
    store.inner.run(s).await?;
    Ok(())
}

/// The no-wait list, as `(domain, participant)` pairs.
pub async fn no_wait(store: &ParticipantStore) -> Result<BTreeSet<(DomainId, String)>, StoreError> {
    let mut s = Script::new();
    let i = s.stmt("SELECT domain, participant FROM acs_no_wait");
    let mut r = store.inner.run(s).await?;
    let v = script::take(&mut r, i)?;
    rows(&v)?.iter().map(|row| Ok((DomainId::new(row.str("domain")?).map_err(backend)?, row.str("participant")?)))
        .collect()
}

/// Every counter-participant this node keeps periods for, as `(domain, participant)` pairs:
/// the ones the commitment bound waits for unless they are on the no-wait list.
pub async fn counter_participants(store: &ParticipantStore) -> Result<BTreeSet<(DomainId, String)>, StoreError> {
    let mut s = Script::new();
    let i = s.stmt("SELECT domain, peer FROM acs_period");
    let mut r = store.inner.run(s).await?;
    let v = script::take(&mut r, i)?;
    rows(&v)?.iter().map(|row| Ok((DomainId::new(row.str("domain")?).map_err(backend)?, row.str("peer")?)))
        .collect()
}

// ---------------------------------------------------------------------------------------
// The prune itself (stage P2, design sections 5 and 6)

/// The store's pruning marks (design section 6.1): `started`, the offset up to which a
/// prune has begun deleting, and `done`, up to which it has finished. Both are participant
/// offsets, `0` before any prune. Every read below `started` is refused (section 7);
/// `started > done` means a prune stopped mid-batch, and the next one resumes from `done`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub started: i64,
    pub done: i64,
}

/// The pruning marks record, `counter:['pruned_up_to']`.
pub(crate) const MARKS: &str = "type::record('counter', ['pruned_up_to'])";

/// The store's pruning marks.
pub async fn marks(store: &ParticipantStore) -> Result<Marks, StoreError> {
    let mut s = Script::new();
    let i = s.stmt(format!("RETURN {{ started: {MARKS}.started ?? 0, done: {MARKS}.done ?? 0 }}"));
    let mut r = store.inner.run(s).await?;
    let v = script::take(&mut r, i)?;
    let row = script::Row::of(&v)?;
    Ok(Marks { started: row.i64("started")?, done: row.i64("done")? })
}

/// Moves `started` up to `offset`, never down, in a transaction of its own: committed
/// before the batch it covers deletes anything, so a read that sees a batch's deletion
/// also sees the mark that refuses it.
#[doc(hidden)]
pub async fn mark_started(store: &ParticipantStore, offset: i64) -> Result<(), StoreError> {
    let mut s = Script::transaction();
    let o = s.bind(int(offset));
    s.stmt(format!("UPSERT {MARKS} SET name = 'pruned_up_to', started = math::max([started ?? 0, {o}]), \
        done = done ?? 0 RETURN NONE"));
    store.inner.run(s).await?;
    Ok(())
}

/// Moves `done` up to `offset`, never down, once the batches up to it have committed.
#[doc(hidden)]
pub async fn mark_done(store: &ParticipantStore, offset: i64) -> Result<(), StoreError> {
    let mut s = Script::transaction();
    let o = s.bind(int(offset));
    s.stmt(format!("UPSERT {MARKS} SET name = 'pruned_up_to', started = math::max([started ?? 0, {o}]), \
        done = math::max([done ?? 0, {o}]) RETURN NONE"));
    store.inner.run(s).await?;
    Ok(())
}

/// What a batch's delete throws when the apply worker made a contract it removes live again
/// after the batch's read.
const PRUNE_CONFLICT: &str = "prune_conflict: a contract the batch removes became live";

/// What one batch deleted, and the archiving exercises it kept as stubs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    /// Transaction trees removed whole, but for their stubs.
    pub transactions: usize,
    /// `created` records removed: those of the removed trees, and contracts that arrived by
    /// assignment.
    pub contracts: usize,
    /// Archiving exercises kept as stubs, because their target's record stays.
    pub stubs_kept: usize,
    /// Stubs an earlier batch kept, removed with their target.
    pub stubs_removed: usize,
    pub reassignments: usize,
    pub deactivations: usize,
}

impl std::ops::AddAssign for Removed {
    fn add_assign(&mut self, o: Removed) {
        self.transactions += o.transactions;
        self.contracts += o.contracts;
        self.stubs_kept += o.stubs_kept;
        self.stubs_removed += o.stubs_removed;
        self.reassignments += o.reassignments;
        self.deactivations += o.deactivations;
    }
}

/// One `created` record a batch considers, with what decides whether it may go.
struct Candidate {
    id: surrealdb::types::Value,
    contract_id: String,
    /// The ledger offset of its creating transaction; `None` for a contract that arrived by
    /// assignment, which has no tree.
    tree: Option<i64>,
    /// The offset of the exercise that archived it here, if any.
    consumed_at: Option<i64>,
    /// No stakeholder of it is hosted here: this node saw it only as a witness.
    witness_only: bool,
    /// It has an open activation in `active` (#338), on some domain.
    active: bool,
    /// It is unassigned and not yet assigned (in transit, #245).
    in_transit: bool,
    /// The latest offset of a reassignment record that names it.
    last_reassignment: Option<i64>,
}

impl Candidate {
    /// A removable contract at `hi` (design section 5): archived at or before `hi`, or, for
    /// a contract created in a tree, witness-only; never one with an open activation, in
    /// transit, or named by a reassignment record after `hi`.
    fn removable(&self, hi: i64) -> bool {
        let gone = self.consumed_at.is_some_and(|c| c <= hi) || (self.tree.is_some() && self.witness_only);
        gone && !self.active && !self.in_transit && self.last_reassignment.is_none_or(|r| r <= hi)
    }
}

/// One `exercised` record of a candidate tree.
struct Exercise {
    id: surrealdb::types::Value,
    tree: i64,
    /// The contract it archived, when its `consumes` edge is in the store.
    consumes: Option<String>,
    /// Its `acted` and `choice_observer` edges, which a stub does not keep.
    party_edges: Vec<surrealdb::types::Value>,
}

fn values(v: Option<&surrealdb::types::Value>) -> Vec<surrealdb::types::Value> {
    match v {
        Some(surrealdb::types::Value::Array(a)) => a.iter().cloned().collect(),
        _ => Vec::new(),
    }
}

fn array(v: Vec<surrealdb::types::Value>) -> surrealdb::types::Value {
    surrealdb::types::Value::Array(v.into())
}

/// Deletes what is removable at `hi` among the updates in `(lo, hi]` and the trees an
/// earlier batch kept (design sections 5 and 6.2). The caller has moved `started` to `hi`
/// first.
///
/// **Which trees it considers.** Every transaction in `(lo, hi]`, and every older one
/// still in the store that created a contract which an exercise in `(lo, hi]` archived, or
/// which a reassignment or a deactivation in `(lo, hi]` names: those are the events that
/// can make a kept tree removable, because a tree is kept only by a contract of its own
/// that is live, in transit, active, or reassigned after the earlier batch's `hi`. All are
/// found through indexes or key ranges, so a batch costs the history it deletes plus the
/// trees it reconsiders, not the store's size.
///
/// **Read, then delete.** The batch reads its candidates in one script and deletes in a
/// second, one transaction. The apply worker runs meanwhile, and an assignment can make a
/// removed contract live again between the two: a contract witnessed on one domain whose
/// stakeholder is hosted here on another, reassigned there. So the delete script checks
/// again, inside its own transaction, that no contract it removes has an open activation,
/// is in transit, or is named by a reassignment after `hi`, and throws `prune_conflict`
/// otherwise; [`prune`] then runs the batch again from its read.
///
/// **An archiving exercise stays as a stub while its target's record stays** (Q14). It
/// keeps its own fields and its `consumes` and `target` edges, which is where the four
/// readers of archived status look. A stub an earlier batch kept is found by its fields,
/// `consuming` and `contract_id` (the `exercised_contract` index), whose transaction is
/// gone, and deleted in the batch that deletes its target.
#[doc(hidden)]
pub async fn prune_batch(store: &ParticipantStore, lo: i64, hi: i64) -> Result<Removed, StoreError> {
    let plan = plan_batch(store, lo, hi).await?;
    apply_batch(store, plan).await
}

/// What a batch's read decided to delete; [`apply_batch`] deletes it.
#[doc(hidden)]
pub struct BatchPlan {
    lo: i64,
    hi: i64,
    removed_cids: Vec<String>,
    removed_records: Vec<surrealdb::types::Value>,
    removed_trees: Vec<i64>,
    tree_records: Vec<surrealdb::types::Value>,
    gone_exercises: Vec<surrealdb::types::Value>,
    stub_edges: Vec<surrealdb::types::Value>,
    stubs: usize,
    orphans: Vec<surrealdb::types::Value>,
}

/// The read half of [`prune_batch`].
#[doc(hidden)]
pub async fn plan_batch(store: &ParticipantStore, lo: i64, hi: i64) -> Result<BatchPlan, StoreError> {
    let mut s = Script::transaction();
    let l = s.bind(int(lo));
    let h = s.bind(int(hi));
    let txs = s.let_var(format!("(SELECT VALUE ledger_offset FROM transaction \
        WHERE ledger_offset > {l} AND ledger_offset <= {h})"));
    // The contracts the range's exercises archived, and the older trees that created them.
    let archived = s.let_var(format!("array::distinct(array::flatten((SELECT VALUE ->consumes->created FROM exercised \
        WHERE ledger_offset > {l} AND ledger_offset <= {h} AND consuming = true)))"));
    // Contracts whose reassignment or deactivation falls in the range: either can end what
    // kept an older tree (a reassignment after an earlier batch's `hi`, an open activation),
    // with no archive in this range to point back at it.
    let moved = s.let_var(format!("array::filter(array::map(array::distinct(array::concat(\
        (SELECT VALUE contract_id FROM reassignment WHERE ledger_offset > {l} AND ledger_offset <= {h}), \
        (SELECT VALUE contract_id FROM deactivation:[{l} + 1]..[{h} + 1]))), \
        |$c| type::record('created', $c)), |$r| record::exists($r))"));
    let reconsidered = s.let_var(format!("array::distinct(array::concat({archived}, {moved}))"));
    let back = s.let_var(format!("(SELECT VALUE ledger_offset FROM array::distinct(array::map(\
        array::filter({reconsidered}, |$c| $c.node_id != NONE), \
        |$c| type::record('transaction', [$c.first_domain, $c.offset]))) \
        WHERE ledger_offset != NONE AND ledger_offset <= {l})"));
    let trees = s.let_var(format!("array::union({txs}, {back})"));
    let fields = "id, contract_id, node_id, ledger_offset, witnesses, reassigned_to, \
        array::distinct(array::concat(->signatory->party.party_id, ->observer->party.party_id)) AS stakeholders, \
        (<-consumes<-exercised.ledger_offset)[0] AS consumed_at, \
        array::len((SELECT VALUE id FROM active WHERE contract_id = $parent.contract_id LIMIT 1)) > 0 AS active, \
        (SELECT VALUE ledger_offset FROM reassignment WHERE contract_id = $parent.contract_id \
            ORDER BY ledger_offset DESC LIMIT 1)[0] AS last_reassignment";
    let ci = s.stmt(format!("SELECT {fields} FROM created WHERE ledger_offset IN {trees} AND node_id != NONE"));
    // Contracts that arrived by assignment have no tree; only an archive here removes one.
    let ai = s.stmt(format!("SELECT {fields} FROM array::filter({reconsidered}, |$c| $c.node_id = NONE)"));
    let xi = s.stmt(format!("SELECT id, ledger_offset, (->consumes->created.contract_id)[0] AS consumes, \
        array::concat(->acted, ->choice_observer) AS party_edges \
        FROM exercised WHERE ledger_offset IN {trees}"));
    let ti = s.stmt(format!("SELECT id, ledger_offset FROM transaction WHERE ledger_offset IN {trees}"));
    // A reassignment record in the range whose contract this store never held.
    let oi = s.stmt(format!("SELECT VALUE id FROM reassignment WHERE ledger_offset > {l} AND ledger_offset <= {h} \
        AND !record::exists(type::record('created', contract_id))"));
    let mut r = store.inner.run(s).await?;
    let mut candidates = Vec::new();
    for i in [ci, ai] {
        for row in rows(&script::take(&mut r, i)?)? {
            let witnesses: BTreeSet<String> = row.strs("witnesses")?.into_iter().collect();
            let stakeholders = row.strs("stakeholders")?;
            candidates.push(Candidate {
                id: row.get("id").cloned().ok_or_else(|| backend("a created record without its id"))?,
                contract_id: row.str("contract_id")?,
                tree: if row.opt_i64("node_id")?.is_some() { Some(row.i64("ledger_offset")?) } else { None },
                consumed_at: row.opt_i64("consumed_at")?,
                witness_only: !stakeholders.iter().any(|p| witnesses.contains(p)),
                active: row.bool("active")?,
                in_transit: row.opt_str("reassigned_to")?.is_some(),
                last_reassignment: row.opt_i64("last_reassignment")?,
            });
        }
    }
    let mut exercises = Vec::new();
    for row in rows(&script::take(&mut r, xi)?)? {
        exercises.push(Exercise {
            id: row.get("id").cloned().ok_or_else(|| backend("an exercised record without its id"))?,
            tree: row.i64("ledger_offset")?,
            consumes: row.opt_str("consumes")?,
            party_edges: values(row.get("party_edges")),
        });
    }
    let mut transactions = BTreeMap::new();
    for row in rows(&script::take(&mut r, ti)?)? {
        transactions.insert(row.i64("ledger_offset")?,
            row.get("id").cloned().ok_or_else(|| backend("a transaction record without its id"))?);
    }
    let orphans = values(Some(&script::take(&mut r, oi)?));

    // A tree goes when every contract it created goes.
    let mut kept_trees = BTreeSet::new();
    for c in &candidates {
        if let Some(t) = c.tree && !c.removable(hi) { kept_trees.insert(t); }
    }
    let removed_trees: BTreeSet<i64> = transactions.keys().filter(|t| !kept_trees.contains(t)).copied().collect();
    let removed: Vec<&Candidate> = candidates.iter()
        .filter(|c| match c.tree { Some(t) => removed_trees.contains(&t), None => c.removable(hi) })
        .collect();
    let removed_ids: BTreeSet<&str> = removed.iter().map(|c| c.contract_id.as_str()).collect();
    let (mut stubs, mut gone_exercises, mut stub_edges) = (0, Vec::new(), Vec::new());
    for x in exercises.into_iter().filter(|x| removed_trees.contains(&x.tree)) {
        match &x.consumes {
            Some(c) if !removed_ids.contains(c.as_str()) => { stubs += 1; stub_edges.extend(x.party_edges); }
            _ => gone_exercises.push(x.id),
        }
    }
    Ok(BatchPlan {
        lo, hi,
        removed_cids: removed_ids.iter().map(|c| c.to_string()).collect(),
        removed_records: removed.iter().map(|c| c.id.clone()).collect(),
        tree_records: removed_trees.iter().map(|t| transactions[t].clone()).collect(),
        removed_trees: removed_trees.into_iter().collect(),
        gone_exercises, stub_edges, stubs, orphans,
    })
}

/// The delete half of [`prune_batch`], one transaction; it throws `prune_conflict`,
/// deleting nothing, when a contract the plan removes became live since the read.
#[doc(hidden)]
pub async fn apply_batch(store: &ParticipantStore, plan: BatchPlan) -> Result<Removed, StoreError> {
    let BatchPlan { lo, hi, removed_cids, removed_records, removed_trees, tree_records, gone_exercises,
        stub_edges, stubs, orphans } = plan;
    let mut s = Script::transaction();
    let l = s.bind(int(lo));
    let h = s.bind(int(hi));
    let cids = s.bind(strings(removed_cids));
    s.throw_if(format!("array::len(array::filter({cids}, |$c| \
        array::len((SELECT VALUE id FROM active WHERE contract_id = $c LIMIT 1)) > 0 \
        OR type::record('created', $c).reassigned_to != NONE \
        OR array::len((SELECT VALUE id FROM reassignment WHERE contract_id = $c AND ledger_offset > {h} LIMIT 1)) > 0)) > 0"),
        PRUNE_CONFLICT);
    // Stubs an earlier batch kept, whose target goes now; before their targets, though they
    // are found by their fields and not their edge.
    let old = s.stmt(format!("RETURN array::len((DELETE exercised WHERE consuming = true AND contract_id IN {cids} \
        AND !record::exists(type::record('transaction', [domain, offset])) RETURN BEFORE))"));
    let ex = s.bind(array(gone_exercises));
    s.stmt(format!("DELETE {ex} RETURN NONE"));
    let se = s.bind(array(stub_edges));
    s.stmt(format!("DELETE {se} RETURN NONE"));
    let offs = s.bind(array(removed_trees.iter().map(|t| int(*t)).collect()));
    s.stmt(format!("DELETE fetched WHERE ledger_offset IN {offs} RETURN NONE"));
    let ri = s.stmt(format!("RETURN array::len((DELETE reassignment WHERE contract_id IN {cids} \
        AND ledger_offset <= {h} RETURN BEFORE))"));
    let orphan_count = orphans.len();
    let ov = s.bind(array(orphans));
    s.stmt(format!("DELETE {ov} RETURN NONE"));
    let contracts = removed_records.len();
    let cv = s.bind(array(removed_records));
    s.stmt(format!("DELETE {cv} RETURN NONE"));
    let tv = s.bind(array(tree_records));
    s.stmt(format!("DELETE {tv} RETURN NONE"));
    let di = s.stmt(format!("RETURN array::len((DELETE deactivation:[{l} + 1]..[{h} + 1] RETURN BEFORE))"));
    let mut r = store.inner.run(s).await?;
    let count = |r: &mut surrealdb::IndexedResults, i: usize| -> Result<usize, StoreError> {
        match script::take(r, i)? {
            surrealdb::types::Value::Number(surrealdb::types::Number::Int(n)) => Ok(n as usize),
            other => Err(backend(format!("a count is {other:?}"))),
        }
    };
    Ok(Removed {
        transactions: removed_trees.len(),
        contracts,
        stubs_kept: stubs,
        stubs_removed: count(&mut r, old)?,
        reassignments: count(&mut r, ri)? + orphan_count,
        deactivations: count(&mut r, di)?,
    })
}

/// Each domain's record time at `offset` (design section 4.1, `T_d(o)`): the record time
/// of the last update on the domain at or before it. Read before a prune deletes
/// anything; a resumed prune may find that update already gone and read an earlier time,
/// which prunes fewer commitments, never more.
pub async fn domain_times(store: &ParticipantStore, offset: i64) -> Result<Vec<(DomainId, i64)>, StoreError> {
    let domains = known_domains(store).await?;
    let mut s = Script::new();
    let o = s.bind(int(offset));
    let mut idx = Vec::with_capacity(domains.len());
    for d in &domains {
        let dv = s.bind(string(d.as_str()));
        let mut parts = Vec::new();
        for table in ["transaction", "reassignment"] {
            parts.push(format!("(SELECT VALUE record_time FROM {table} WHERE domain = {dv} \
                AND ledger_offset <= {o} AND record_time != NONE ORDER BY ledger_offset DESC LIMIT 1)"));
        }
        idx.push(s.stmt(format!("RETURN math::max(array::flatten([{}]))", parts.join(", "))));
    }
    let mut r = store.inner.run(s).await?;
    let mut out = Vec::new();
    for (d, i) in domains.into_iter().zip(idx) {
        if let surrealdb::types::Value::Number(surrealdb::types::Number::Int(t)) = script::take(&mut r, i)? {
            out.push((d, t));
        }
    }
    Ok(out)
}

/// `T_d(target)` for the commitment step, kept in the marks record (`times`) before any
/// batch deletes. A prune that resumes or repeats finds the updates its times came from
/// already deleted, so it reads the times back and takes, per domain, the later of the
/// stored and the measured one: `T_d` never decreases with the offset, so neither can be
/// past the true time.
async fn record_domain_times(store: &ParticipantStore, target: i64) -> Result<Vec<(DomainId, i64)>, StoreError> {
    let mut times: BTreeMap<DomainId, i64> = domain_times(store, target).await?.into_iter().collect();
    let mut s = Script::new();
    let i = s.stmt(format!("RETURN {MARKS}.times ?? []"));
    let mut r = store.inner.run(s).await?;
    for row in rows(&script::take(&mut r, i)?)? {
        let d = DomainId::new(row.str("domain")?).map_err(backend)?;
        let t = row.i64("time")?;
        let e = times.entry(d).or_insert(t);
        *e = (*e).max(t);
    }
    let mut s = Script::transaction();
    let v = s.bind(array(times.iter().map(|(d, t)| {
        let mut o = surrealdb::types::Object::new();
        o.insert("domain".to_string(), string(d.as_str()));
        o.insert("time".to_string(), int(*t));
        surrealdb::types::Value::Object(o)
    }).collect()));
    s.stmt(format!("UPSERT {MARKS} SET name = 'pruned_up_to', started = started ?? 0, done = done ?? 0, \
        times = {v} RETURN NONE"));
    store.inner.run(s).await?;
    Ok(times.into_iter().collect())
}

/// What [`prune`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// The offset the store is now pruned up to.
    pub up_to: i64,
    pub batches: usize,
    pub removed: Removed,
    /// Each domain's record time at `up_to`, for the commitment step (section 6.3).
    pub domain_times: Vec<(DomainId, i64)>,
}

/// Prunes the store's history up to `offset` in batches of `batch_size` offsets (design
/// section 6), after the caller's gate check. Resumes from `done`, and runs at least up to
/// `started`, which a prune that stopped mid-batch left above `done`: reads below it are
/// already refused. `offset` at or below `done` deletes nothing.
pub async fn prune(store: &ParticipantStore, offset: i64, batch_size: u64) -> Result<Pruned, StoreError> {
    prune_observed(store, offset, batch_size, async |_, _, _| {}).await
}

/// Where in a batch [`prune_observed`] stops for its observer.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchStep {
    /// The batch's `started` mark has committed and its delete has not run.
    BeforeDelete,
    /// The batch's delete has committed and its `done` mark has not moved.
    AfterDelete,
}

/// [`prune`], calling `observe(step, lo, hi)` at each [`BatchStep`] of every batch and
/// waiting for it. A test reads there to meet a prune that has overtaken it at a point it
/// chooses, rather than racing a timer (issue #442).
#[doc(hidden)]
pub async fn prune_observed(store: &ParticipantStore, offset: i64, batch_size: u64,
    mut observe: impl AsyncFnMut(BatchStep, i64, i64)) -> Result<Pruned, StoreError>
{
    let batch = i64::try_from(batch_size.max(1)).unwrap_or(i64::MAX);
    let m = marks(store).await?;
    if m.started > m.done {
        tracing::warn!(node = %store.node, started = m.started, done = m.done,
            "resuming a prune that stopped mid-batch");
    }
    let target = offset.max(m.started);
    let domain_times = record_domain_times(store, target).await?;
    let mut out = Pruned { up_to: m.done.max(target), domain_times, ..Pruned::default() };
    let mut lo = m.done;
    while lo < target {
        let hi = lo.saturating_add(batch).min(target);
        mark_started(store, hi).await?;
        observe(BatchStep::BeforeDelete, lo, hi).await;
        let mut attempt = 0;
        let r = loop {
            match prune_batch(store, lo, hi).await {
                Err(StoreError::Backend(e)) if e.contains(PRUNE_CONFLICT) && attempt < 5 => {
                    attempt += 1;
                    tracing::info!(node = %store.node, from = lo, to = hi, attempt,
                        "a contract the batch removes became live; reading the batch again");
                }
                r => break r?,
            }
        };
        observe(BatchStep::AfterDelete, lo, hi).await;
        mark_done(store, hi).await?;
        tracing::debug!(node = %store.node, from = lo, to = hi, removed = ?r, "pruned a batch");
        out.removed += r;
        out.batches += 1;
        lo = hi;
    }
    Ok(out)
}
