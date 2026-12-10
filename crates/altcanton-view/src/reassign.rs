//! Piece 2c's store half: what a participant knows about a contract's moves,
//! and the write that applies one approved half.
//!
//! **Three fields on a `created` record carry the state.** `domain` names the
//! domain the contract sits on, `reassignment_counter` its counter (absent is 0),
//! and `reassigned_to` is set while it is in transit. A `reassignment` record,
//! its id `[domain, offset]`, records each half beside the `transaction` records,
//! with `unassigns` or `assigns` to the contract. The design's §7 gives the shape.
//!
//! **Either half may reach a participant first**, because nothing orders two
//! domains. A half whose counter the store has already passed writes its node
//! and changes no state, so the order the two arrive in does not change where
//! the contract ends up.

use crate::pipeline::{advance_watermark, check_payloads_of_create, check_watermark, set_applied,
    ApplyOutcome, Position};
use crate::store::ParticipantStore;
use altcanton_model::{ContractId, DomainId, PartyId};
use altcanton_store::script::{self, bytes, creation_values, fieldmap_canon, fieldmap_to_value, int, opt,
    string, Row, Script};
use altcanton_validation::reassignment::{reassignment_id, ReassignmentEnvelope,
    ReassignmentKind, ReassignmentState};
use altcanton_validation::{ContractStatus, Hash, InputContract, ReasonCode, StoreError,
    ViewRejection};

fn backend(e: impl std::fmt::Display) -> StoreError { StoreError::Backend(e.to_string()) }

/// What this participant's store says about `id`, for `check_reassignment`.
pub async fn reassignment_state(store: &ParticipantStore, id: &ContractId)
    -> Result<ReassignmentState, StoreError>
{
    let info = store.inner.contract_info_async(id).await?;
    if info.status == ContractStatus::Unknown {
        return Ok(ReassignmentState::unknown());
    }
    let row = store.inner.resolve_contract(id).await?;
    // The unassignment that put the contract at its current counter, if this store
    // holds one.
    let mut sc = Script::new();
    let cid = sc.bind(string(id.0.clone()));
    let c = sc.let_var(format!("type::record('created', {cid})"));
    let i = sc.stmt(format!(
        "RETURN {{ counter: {c}.reassignment_counter ?? 0, \
         rid: (SELECT VALUE in.reassignment_id FROM unassigns \
               WHERE out = {c} AND in.kind = 'unassign' \
               AND in.counter = ({c}.reassignment_counter ?? 0))[0] }}"));
    let mut response = store.inner.run(sc).await?;
    let v = script::take(&mut response, i)?;
    let r = Row::of(&v)?;
    let counter = r.i64("counter")? as u64;
    let rid = r.opt_bytes("rid")?;
    let unassignment_id = match rid {
        Some(b) => Some(Hash(b.as_slice().try_into()
            .map_err(|_| backend("a stored reassignment id is not 32 bytes"))?)),
        None => None,
    };
    Ok(ReassignmentState {
        status: info.status,
        domain: info.domain,
        counter,
        stored: row.map(|r| InputContract { salt: r.salt, created_at: r.created_at, package: r.package,
            contract_id: id.clone(),
            code_ref: r.code_ref,
            signatories: r.signatories.into_iter().map(PartyId).collect(),
            observers: r.observers.into_iter().map(PartyId).collect(),
            arguments: r.arguments,
        }),
        unassignment_id,
    })
}

/// The unassignment a store recorded for a contract at its current counter
/// (issue #245): what an assignment of it is built from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unassignment {
    pub contract_id: ContractId,
    pub source: DomainId,
    pub target: DomainId,
    /// Where the unassignment itself was ordered, on `source`.
    pub request_seq: u64,
    pub reassignment_id: Hash,
    pub counter: u64,
    /// The record time of the unassignment's verdict, in microseconds. `None`
    /// for a record written before issue #245, or applied with no record time.
    pub record_time: Option<i64>,
}

/// The unassignment recorded for `id` at the counter the store holds it at, if
/// any. A contract in transit has one; so has one that arrived, at the same
/// counter, on this store's target.
pub async fn unassignment_of(store: &ParticipantStore, id: &ContractId)
    -> Result<Option<Unassignment>, StoreError>
{
    let mut sc = Script::new();
    let cid = sc.bind(string(id.0.clone()));
    let c = sc.let_var(format!("type::record('created', {cid})"));
    let n = sc.let_var(format!("{c}.reassignment_counter ?? 0"));
    let rs = sc.let_var(format!("{c}<-unassigns<-reassignment"));
    let i = sc.stmt(format!(
        "RETURN (SELECT source, target, request_seq, reassignment_id, counter, record_time \
         FROM {rs} WHERE kind = 'unassign' AND counter = {n})[0]"));
    let mut response = store.inner.run(sc).await?;
    let v = script::take(&mut response, i)?;
    if matches!(v, surrealdb::types::Value::None | surrealdb::types::Value::Null) {
        return Ok(None);
    }
    let r = Row::of(&v)?;
    let domain = |f: &str| r.str(f).and_then(|s| DomainId::new(s).map_err(backend));
    let unsigned = |f: &str| r.i64(f).and_then(|x| u64::try_from(x).map_err(|_| backend(format!("{f} is negative"))));
    Ok(Some(Unassignment {
        contract_id: id.clone(),
        source: domain("source")?,
        target: domain("target")?,
        request_seq: unsigned("request_seq")?,
        reassignment_id: Hash(r.bytes("reassignment_id")?.as_slice().try_into()
            .map_err(|_| backend("a stored reassignment id is not 32 bytes"))?),
        counter: unsigned("counter")?,
        record_time: r.opt_i64("record_time")?,
    }))
}

/// One page of the contracts this store holds in transit, in contract-id order,
/// after `after` (issue #245's start-up pass, which pages as Canton's
/// `completeAssignment` does). A contract in transit with no recorded
/// unassignment, which only a store written before piece 2c holds, is left out
/// of `found` but still counts towards the page: `next` is the last id scanned
/// when the page was full, and `None` when no row is left.
pub async fn in_transit(store: &ParticipantStore, after: Option<&ContractId>, limit: usize)
    -> Result<TransitPage, StoreError>
{
    let mut sc = Script::new();
    let a = sc.bind(string(after.map(|c| c.0.clone()).unwrap_or_default()));
    let l = sc.bind(int(limit as i64));
    let i = sc.stmt(format!(
        "SELECT contract_id FROM created WHERE reassigned_to != NONE AND contract_id > {a} \
         ORDER BY contract_id LIMIT {l}"));
    let mut response = store.inner.run(sc).await?;
    let v = script::take(&mut response, i)?;
    let ids = script::rows(&v)?.iter().map(|r| r.str("contract_id")).collect::<Result<Vec<_>, _>>()?;
    let next = (ids.len() >= limit).then(|| ids.last().map(|id| ContractId(id.clone()))).flatten();
    let mut found = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(u) = unassignment_of(store, &ContractId(id)).await? {
            found.push(u);
        }
    }
    Ok(TransitPage { found, next })
}

/// One page of [`in_transit`].
#[derive(Debug)]
pub struct TransitPage {
    pub found: Vec<Unassignment>,
    /// Where the next page starts, or `None` when this was the last.
    pub next: Option<ContractId>,
}

/// Apply one approved half at `seq`, the sequence its verdict landed at on
/// `domain`. `request_seq` is where the request itself was ordered; an
/// unassignment's id derives from it (R4).
///
/// **A payload fault the sender caused is a rejection, not a store error**,
/// for the reason `check_payloads` gives: a store error stops the node. It can
/// only reach here through an assignment of a contract this store never held,
/// since every other path writes no payload.
#[allow(clippy::too_many_arguments)]
pub async fn apply_reassignment(
    store: &ParticipantStore,
    domain: &DomainId,
    seq: u64,
    request_seq: u64,
    root_hash: Hash,
    env: &ReassignmentEnvelope,
    cursor: Option<&str>,
    record_time: Option<i64>,
) -> Result<ApplyOutcome, StoreError> {
    apply_reassignment_with(store, domain, seq, request_seq, root_hash, env, cursor, record_time, None)
        .await.map(|(o, _)| o)
}

/// [`apply_reassignment`], naming the parties this participant hosts on the domain at the
/// request's sequence, which name the half's witnesses (#260, R5; `None`, Layer 1's
/// and tests', names none), and returning the participant offset the write took (R2).
#[allow(clippy::too_many_arguments)]
pub async fn apply_reassignment_with(
    store: &ParticipantStore,
    domain: &DomainId,
    seq: u64,
    request_seq: u64,
    root_hash: Hash,
    env: &ReassignmentEnvelope,
    cursor: Option<&str>,
    record_time: Option<i64>,
    hosted: Option<&std::collections::BTreeSet<PartyId>>,
) -> Result<(ApplyOutcome, Option<i64>), StoreError> {
    if let Position::AlreadyPassed = check_watermark(store, domain, seq).await? {
        return Ok((ApplyOutcome::Skipped, None));
    }
    let v = &env.view;
    let c = &v.contract;
    if let Err(r) = check_payloads_of_create(c) {
        tracing::debug!(node = %store.node, seq, gate = "payload", reason = %r, "rejecting");
        set_applied(store, domain, seq, cursor, record_time).await?;
        return Ok((ApplyOutcome::Rejected(ViewRejection::new(ReasonCode::Payload, r)), None));
    }
    let mut witnesses: Vec<String> = c.signatories.iter().chain(&c.observers)
        .filter(|p| hosted.is_some_and(|h| h.contains(*p))).map(|p| p.0.clone()).collect();
    witnesses.sort();
    witnesses.dedup();
    let (kind, rid) = match &v.kind {
        ReassignmentKind::Unassign { .. } => ("unassign",
            reassignment_id(&v.source, &v.target, request_seq, &c.contract_id, v.counter)),
        ReassignmentKind::Assign { reassignment_id, .. } => ("assign", *reassignment_id),
    };
    let mut sc = Script::transaction();
    let d = sc.bind(string(domain.as_str()));
    let off = sc.bind(int(seq as i64));
    let n = sc.bind(int(v.counter as i64));
    let cid = sc.bind(string(c.contract_id.0.clone()));
    let rs = sc.bind(int(request_seq as i64));
    let rh = sc.bind(bytes(root_hash.0.to_vec()));
    let k = sc.bind(string(kind));
    let src = sc.bind(string(v.source.as_str()));
    let tgt = sc.bind(string(v.target.as_str()));
    let rid = sc.bind(bytes(rid.0.to_vec()));
    let sub = sc.bind(string(env.submitter.0.clone()));
    // Issue #245: the base of an automatic assignment's delay.
    let rt = sc.bind(opt(record_time.map(int)));
    let w = sc.bind(altcanton_store::script::strings(witnesses));
    // R2: every reassignment record takes an offset, a contract this store does not hold
    // included; the update filter decides who sees it.
    let lo = crate::pipeline::next_ledger_offset(&mut sc);
    let r = sc.let_var(format!("type::record('reassignment', [{d}, {off}])"));
    sc.stmt(format!(
        "CREATE {r} CONTENT {{ domain: {d}, offset: {off}, request_seq: {rs}, root_hash: {rh}, \
         kind: {k}, counter: {n}, source: {src}, target: {tgt}, reassignment_id: {rid}, \
         record_time: {rt}, ledger_offset: {lo}, contract_id: {cid}, witnesses: {w}, \
         submitter: {sub} }} RETURN NONE"));
    let p = sc.party(&env.submitter.0);
    sc.relate("requested", &p, &r, &[]);
    let cv = sc.let_var(format!("type::record('created', {cid})"));
    if v.is_unassign() {
        // The contract goes into transit only if the store has not already
        // passed this counter: the assignment may have applied first here. A
        // contract this store does not hold gets no edge and no state.
        sc.stmt(format!(
            "IF record::exists({cv}) {{ \
               INSERT RELATION IGNORE INTO unassigns {{ id: type::record('unassigns', [{r}, {cv}]), in: {r}, out: {cv} }} RETURN NONE; \
               IF ({cv}.reassignment_counter ?? 0) < {n} {{ \
                 UPDATE {cv} SET reassigned_to = {tgt}, reassignment_counter = {n} RETURN NONE; \
               }}; \
             }}"));
    } else {
        // A contract this store never held enters its visibility here, from
        // the carried copy. Canton's non-reassigning participants learn a
        // contract the same way (the reading, §4).
        let package = sc.bind(string(c.package.to_hex()));
        let module = sc.bind(string(c.code_ref.module.clone()));
        let name = sc.bind(string(c.code_ref.name.clone()));
        let canon = sc.bind(fieldmap_canon(&c.arguments)?);
        let args = sc.bind(fieldmap_to_value(&c.arguments)?);
        let [salt, micros, at] = creation_values(&c.salt, c.created_at)?.map(|v| sc.bind(v));
        let fresh = sc.let_var(format!("!record::exists({cv})"));
        sc.stmt(format!(
            "IF {fresh} {{ CREATE {cv} CONTENT {{ contract_id: {cid}, package: {package}, template_module: {module}, \
             template_name: {name}, domain: {d}, offset: {off}, reassignment_counter: {n}, \
             create_arguments: {args}, create_arguments_canon: {canon}, salt: {salt}, \
             created_at_micros: {micros}, created_at: {at}, ledger_offset: {lo}, first_domain: {d}, \
             witnesses: {w} }} RETURN NONE; }}"));
        // Its parties are wired only when this write created it. A held contract
        // already has its own.
        for (rel, parties) in [("signatory", &c.signatories), ("observer", &c.observers)] {
            for p in parties {
                let pid = sc.bind(string(p.0.clone()));
                sc.stmt(format!(
                    "IF {fresh} {{ \
                       INSERT IGNORE INTO party {{ id: type::record('party', {pid}), party_id: {pid} }} RETURN NONE; \
                       INSERT RELATION IGNORE INTO {rel} {{ id: type::record('{rel}', [{cv}, type::record('party', {pid})]), \
                         in: {cv}, out: type::record('party', {pid}) }} RETURN NONE; \
                     }}"));
            }
        }
        // A held contract moves here unless the store has passed this
        // counter. In transit to this target at this counter is the usual
        // case; below it means the assignment overtook its unassignment.
        sc.relate("assigns", &r, &cv, &[]);
        sc.stmt(format!(
            "IF ({cv}.reassignment_counter ?? 0) < {n} \
                OR ({cv}.reassignment_counter = {n} AND {cv}.reassigned_to = {d}) {{ \
               UPDATE {cv} SET domain = {d}, reassignment_counter = {n}, reassigned_to = NONE RETURN NONE; \
             }}"));
    }
    // The ACS's activation facts (#338). They follow R6, not the counters above: an
    // unassignment closes the contract on its source, an assignment opens it on its target.
    if v.is_unassign() {
        crate::acs_facts::deactivated(&mut sc, &src, &lo, vec![c.contract_id.0.clone()]);
    } else {
        crate::acs_facts::assigned(&mut sc, &tgt, &lo, &cid, &n);
    }
    advance_watermark(&mut sc, domain, seq, cursor, record_time);
    let ret = sc.stmt(format!("RETURN {lo}"));
    let mut response = store.inner.run(sc).await?;
    let offset = crate::pipeline::ledger_offset_of(&mut response, ret)?;
    Ok((ApplyOutcome::Applied, Some(offset)))
}
