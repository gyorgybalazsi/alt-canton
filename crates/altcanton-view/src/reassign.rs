//! Piece 2c's store half: what a participant knows about a contract's moves,
//! and the write that applies one approved half.
//!
//! **The appended halves carry the state, and `created` never changes** (issue #401). A
//! `reassignment` record, its id `[domain, offset]`, records each half beside the
//! `transaction` records, with `unassigns` or `assigns` to the contract. Where the contract
//! sits, its counter and whether it is in transit are read off those records by
//! [`altcanton_store::reads::latest_move`], as Canton reads them off its append-only
//! `ActiveContractStore`. The 2c design's §7 gives the record's shape; its three fields on
//! `created`, `domain` rewritten, `reassignment_counter` and `reassigned_to`, are gone.
//!
//! **Either half may reach a participant first**, because nothing orders two
//! domains. A half below the highest counter the store holds decides nothing, so the
//! order the two arrive in does not change where the contract ends up.

use crate::pipeline::{advance_watermark, check_payloads_of_create, check_watermark, set_applied,
    ApplyOutcome, Position};
use crate::store::ParticipantStore;
use altcanton_model::{ContractId, DomainId, PartyId};
use altcanton_store::reads::latest_move;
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
    // The counter `contract_info_async` read off the same records.
    let n = sc.bind(int(info.counter as i64));
    let i = sc.stmt(format!(
        "RETURN {{ rid: (SELECT VALUE in.reassignment_id FROM unassigns \
               WHERE out = {c} AND in.kind = 'unassign' AND in.counter = {n})[0] }}"));
    let mut response = store.inner.run(sc).await?;
    let v = script::take(&mut response, i)?;
    let r = Row::of(&v)?;
    let counter = info.counter;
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
    let n = sc.let_var(format!("({}).counter ?? 0", latest_move(&c)));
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
/// `completeAssignment` does). `next` is the last id of a full page, and `None`
/// when no row is left.
///
/// **The candidates are the contracts an unassignment names**, read through
/// `reassignment`'s `contract_id` index in chunks, since only a deciding unassignment puts
/// a contract in transit (issue #401). One this store never held has no linked half,
/// so [`latest_move`] answers `NONE` for it and it is left out.
pub async fn in_transit(store: &ParticipantStore, after: Option<&ContractId>, limit: usize)
    -> Result<TransitPage, StoreError>
{
    // The candidates are read in chunks through the index and decided chunk by chunk, until
    // the page is full or none is left, so a page costs the candidates it scans, not every
    // one after `after`: SurrealDB 4.0.1 evaluates a `WHERE` over the whole input before a
    // `LIMIT` applies.
    let chunk = limit.clamp(64, 1024);
    let mut cursor = after.map(|c| c.0.clone()).unwrap_or_default();
    let mut ids: Vec<String> = Vec::new();
    while ids.len() < limit {
        let mut sc = Script::new();
        let a = sc.bind(string(cursor.clone()));
        let n = sc.bind(int(chunk as i64));
        let scanned = sc.let_var(format!(
            "(SELECT VALUE contract_id FROM reassignment WHERE contract_id > {a} AND kind = 'unassign' \
             ORDER BY contract_id LIMIT {n})"));
        let i = sc.stmt(format!(
            "RETURN {{ scanned: {scanned}, transit: array::filter(array::distinct({scanned}), |$i| {{ \
             LET $tc = type::record('created', $i); ({}).kind = 'unassign' }}) }}", latest_move("$tc")));
        let mut response = store.inner.run(sc).await?;
        let v = script::take(&mut response, i)?;
        let r = Row::of(&v)?;
        let scanned = r.strs("scanned")?;
        ids.extend(r.strs("transit")?);
        match scanned.last() {
            Some(last) if scanned.len() >= chunk => cursor = last.clone(),
            _ => break,
        }
    }
    ids.truncate(limit);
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
        // The edge is the whole write: whether it puts the contract in transit is
        // `latest_move`'s to read (the assignment may have applied first here). A
        // contract this store does not hold gets no edge.
        sc.stmt(format!(
            "IF record::exists({cv}) {{ \
               INSERT RELATION IGNORE INTO unassigns {{ id: type::record('unassigns', [{r}, {cv}]), in: {r}, out: {cv} }} RETURN NONE; \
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
             template_name: {name}, domain: {d}, offset: {off}, \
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
        // Whether a held contract moves here is `latest_move`'s to read: it does
        // unless the store holds a higher counter. A fresh one's `domain` is the
        // domain it entered this store on, here, and the edge carries its counter.
        sc.relate("assigns", &r, &cv, &[]);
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
