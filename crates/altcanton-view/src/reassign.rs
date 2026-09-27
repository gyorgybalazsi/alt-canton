//! Piece 2c's store half: what a participant knows about a contract's moves,
//! and the write that applies one approved half.
//!
//! **Three properties on `Created` carry the state.** `domain` names the domain
//! the contract sits on, `reassignment_counter` its counter (absent is 0), and
//! `reassigned_to` is set while it is in transit. A `Reassignment` node records
//! each half beside the `Transaction` nodes, with `UNASSIGNS` or `ASSIGNS` to
//! the contract. The design's §7 gives the shape.
//!
//! **Either half may reach a participant first**, because nothing orders two
//! domains. A half whose counter the store has already passed writes its node
//! and changes no state, so the order the two arrive in does not change where
//! the contract ends up.

use crate::pipeline::{check_payloads_of_create, check_watermark, set_applied, ApplyOutcome, Position};
use crate::store::ParticipantStore;
use altcanton_model::{ContractId, DomainId, PartyId};
use altcanton_store::commit::scalar_to_bolt;
use altcanton_validation::reassignment::{reassignment_id, ReassignmentEnvelope,
    ReassignmentKind, ReassignmentState};
use altcanton_validation::{ContractStatus, Hash, InputContract, ReasonCode, StoreError,
    ViewRejection};
use neo4rs::query;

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
    let mut rows = store.inner.graph.execute(query(
        "MATCH (c:Created {contract_id:$cid}) \
         OPTIONAL MATCH (r:Reassignment {kind:'unassign'})-[:UNASSIGNS]->(c) \
           WHERE r.counter = coalesce(c.reassignment_counter, 0) \
         RETURN coalesce(c.reassignment_counter, 0) AS counter, r.reassignment_id AS rid"
    ).param("cid", id.0.clone())).await.map_err(backend)?;
    let (counter, rid) = match rows.next().await.map_err(backend)? {
        Some(r) => {
            let counter: i64 = r.get("counter").map_err(backend)?;
            let rid: Option<Vec<u8>> = r.get("rid").map_err(backend)?;
            (counter as u64, rid)
        }
        None => (0, None),
    };
    let unassignment_id = match rid {
        Some(b) => Some(Hash(b.as_slice().try_into()
            .map_err(|_| backend("a stored reassignment id is not 32 bytes"))?)),
        None => None,
    };
    Ok(ReassignmentState {
        status: info.status,
        domain: info.domain,
        counter,
        stored: row.map(|r| InputContract {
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
) -> Result<ApplyOutcome, StoreError> {
    if let Position::AlreadyPassed = check_watermark(store, domain, seq).await? {
        return Ok(ApplyOutcome::Skipped);
    }
    let v = &env.view;
    let c = &v.contract;
    if let Err(r) = check_payloads_of_create(c) {
        tracing::debug!(node = %store.node, seq, gate = "payload", reason = %r, "rejecting");
        set_applied(store, domain, seq, cursor).await?;
        return Ok(ApplyOutcome::Rejected(ViewRejection::new(ReasonCode::Payload, r)));
    }
    let (kind, rid) = match &v.kind {
        ReassignmentKind::Unassign { .. } => ("unassign",
            reassignment_id(&v.source, &v.target, request_seq, &c.contract_id, v.counter)),
        ReassignmentKind::Assign { reassignment_id, .. } => ("assign", *reassignment_id),
    };
    let s = seq as i64;
    let n = v.counter as i64;
    let cid = c.contract_id.0.clone();
    let mut txn = store.inner.graph.start_txn().await.map_err(backend)?;
    let result: Result<(), StoreError> = async {
        txn.run(query(
            "CREATE (r:Reassignment {domain:$d, offset:$s, request_seq:$rs, root_hash:$rh, \
             kind:$k, counter:$n, source:$src, target:$tgt, reassignment_id:$rid, tmp_tx:true})"
        ).param("d", domain.as_str()).param("s", s).param("rs", request_seq as i64)
         .param("rh", root_hash.0.to_vec()).param("k", kind).param("n", n)
         .param("src", v.source.as_str()).param("tgt", v.target.as_str())
         .param("rid", rid.0.to_vec())).await.map_err(backend)?;
        txn.run(query(
            "MATCH (r:Reassignment {tmp_tx:true}) MERGE (p:Party {party_id:$pid}) \
             MERGE (p)-[:REQUESTED]->(r)"
        ).param("pid", env.submitter.0.clone())).await.map_err(backend)?;
        if v.is_unassign() {
            // The contract goes into transit only if the store has not already
            // passed this counter: the assignment may have applied first here.
            txn.run(query(
                "MATCH (r:Reassignment {tmp_tx:true}), (c:Created {contract_id:$cid}) \
                 MERGE (r)-[:UNASSIGNS]->(c) \
                 WITH c WHERE coalesce(c.reassignment_counter, 0) < $n \
                 SET c.reassigned_to = $tgt, c.reassignment_counter = $n"
            ).param("cid", cid.clone()).param("n", n).param("tgt", v.target.as_str()))
            .await.map_err(backend)?;
        } else {
            // A contract this store never held enters its visibility here, from
            // the carried copy. Canton's non-reassigning participants learn a
            // contract the same way (the reading, §4).
            txn.run(query(
                "OPTIONAL MATCH (c:Created {contract_id:$cid}) WITH c WHERE c IS NULL \
                 CREATE (:Created {contract_id:$cid, template_module:$module, template_name:$name, \
                  domain:$d, offset:$s, reassignment_counter:$n, tmp_tx:true})"
            ).param("cid", cid.clone()).param("module", c.code_ref.module.clone())
             .param("name", c.code_ref.name.clone()).param("d", domain.as_str())
             .param("s", s).param("n", n)).await.map_err(backend)?;
            if !c.arguments.0.is_empty() {
                let mut props = std::collections::HashMap::new();
                for (k, sc) in &c.arguments.0 { props.insert(k.clone(), scalar_to_bolt(sc)?); }
                txn.run(query("MATCH (c:Created {contract_id:$cid, tmp_tx:true}) SET c += $props")
                    .param("cid", cid.clone()).param("props", props)).await.map_err(backend)?;
            }
            for (rel, parties) in [("SIGNATORY", &c.signatories), ("OBSERVER", &c.observers)] {
                for p in parties {
                    txn.run(query(&format!(
                        "MATCH (c:Created {{contract_id:$cid, tmp_tx:true}}) \
                         MERGE (p:Party {{party_id:$pid}}) MERGE (c)-[:{rel}]->(p)"
                    )).param("cid", cid.clone()).param("pid", p.0.clone())).await.map_err(backend)?;
                }
            }
            // A held contract moves here unless the store has passed this
            // counter. In transit to this target at this counter is the usual
            // case; below it means the assignment overtook its unassignment.
            txn.run(query(
                "MATCH (r:Reassignment {tmp_tx:true}), (c:Created {contract_id:$cid}) \
                 MERGE (r)-[:ASSIGNS]->(c) \
                 WITH c WHERE coalesce(c.reassignment_counter, 0) < $n \
                   OR (c.reassignment_counter = $n AND c.reassigned_to = $d) \
                 SET c.domain = $d, c.reassignment_counter = $n REMOVE c.reassigned_to"
            ).param("cid", cid.clone()).param("n", n).param("d", domain.as_str()))
            .await.map_err(backend)?;
            txn.run(query("MATCH (c:Created {tmp_tx:true}) REMOVE c.tmp_tx"))
                .await.map_err(backend)?;
        }
        txn.run(query("MATCH (r:Reassignment {tmp_tx:true}) REMOVE r.tmp_tx"))
            .await.map_err(backend)?;
        txn.run(query("MERGE (c:Counter {name:'applied_seq', domain:$d}) \
                       SET c.value = $next, c.last_signature = $sig")
            .param("d", domain.as_str()).param("next", s + 1).param("sig", cursor))
            .await.map_err(backend)?;
        Ok(())
    }.await;
    match result {
        Ok(()) => txn.commit().await.map_err(backend)?,
        Err(e) => { let _ = txn.rollback().await; return Err(e); }
    }
    Ok(ApplyOutcome::Applied)
}
