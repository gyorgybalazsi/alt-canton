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
use altcanton_store::script::{self, bytes, creation_values, fieldmap_canon, fieldmap_to_value, int, string, Row, Script};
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
    if let Position::AlreadyPassed = check_watermark(store, domain, seq).await? {
        return Ok(ApplyOutcome::Skipped);
    }
    let v = &env.view;
    let c = &v.contract;
    if let Err(r) = check_payloads_of_create(c) {
        tracing::debug!(node = %store.node, seq, gate = "payload", reason = %r, "rejecting");
        set_applied(store, domain, seq, cursor, record_time).await?;
        return Ok(ApplyOutcome::Rejected(ViewRejection::new(ReasonCode::Payload, r)));
    }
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
    let r = sc.let_var(format!("type::record('reassignment', [{d}, {off}])"));
    sc.stmt(format!(
        "CREATE {r} CONTENT {{ domain: {d}, offset: {off}, request_seq: {rs}, root_hash: {rh}, \
         kind: {k}, counter: {n}, source: {src}, target: {tgt}, reassignment_id: {rid} }} RETURN NONE"));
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
             created_at_micros: {micros}, created_at: {at} }} RETURN NONE; }}"));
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
    advance_watermark(&mut sc, domain, seq, cursor, record_time);
    store.inner.run(sc).await?;
    Ok(ApplyOutcome::Applied)
}
