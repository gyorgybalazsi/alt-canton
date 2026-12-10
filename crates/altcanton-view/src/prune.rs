//! #254's pruning gate (stage P1 of `docs/design/254-pruning.md`): which participant
//! offsets a prune may reach, and the no-wait list it honours. **Nothing here deletes
//! anything**; the prune itself is stage P2.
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
use altcanton_store::script::{self, int, rows, string, Script};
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
    /// Each domain's ledger time tolerance, in microseconds. A domain missing here has no
    /// safe update at all, because its bound cannot be placed.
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
    for (domain, i) in &inputs {
        let acs = match i.e_prev {
            Some(e) => commitment_bound(e, &i.periods, &i.no_wait, params.accepted),
            None => i64::MIN,
        };
        let lt = match (i.record_time, params.tolerances.get(domain)) {
            (Some(r), Some(tol)) => r.saturating_sub(tol.saturating_mul(2)),
            _ => i64::MIN,
        };
        thresholds.push((domain.clone(), acs, lt));
    }
    let firsts = first_updates(store, &thresholds, None).await?;
    for ((domain, i), (acs, lt, _)) in inputs.iter().zip(firsts) {
        let bounds = [acs.map(|u| (u, Bound::AcsCommitments)), i.dedup.map(|u| (u, Bound::Deduplication)),
            lt.map(|u| (u, Bound::LedgerTime))];
        domains.push(DomainGate { domain: domain.clone(), first_unsafe: bounds.into_iter().flatten().min() });
    }
    Ok(Gate { ledger_end, domains })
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
