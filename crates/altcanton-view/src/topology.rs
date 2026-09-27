//! Piece 3's store half: a participant records every topology transaction it
//! accepts in its own graph, and rebuilds its topology from there on restart
//! (T10). **Configuration never rebuilds it**: the topology key is the only
//! topology a configuration names.
//!
//! **One `TopologyTransaction` node per accepted transaction**, carrying its
//! domain, the sequence that ordered it as `offset`, its position among that
//! sequence's topology transactions, its op, serial, mapping and signature. A
//! hosting links to its party with `HOSTS`, so the graph answers "which
//! transactions placed alice" without parsing a property. A rejected
//! transaction is written nowhere (T11); its sequence still moves the
//! watermark.
//!
//! **The nodes and the watermark move in one transaction.** A crash between
//! them would either replay a sequence whose transactions are stored, and fold
//! them twice, or skip one whose transactions are not.

use crate::pipeline::{check_watermark, ApplyOutcome, Position};
use crate::store::ParticipantStore;
use altcanton_model::topology::{Mapping, Op, Topology, TopologyTransaction};
use altcanton_model::{DomainId, PartyId};
use altcanton_validation::topology::SignedTopologyTransaction;
use altcanton_validation::StoreError;
use neo4rs::query;

fn backend(e: impl std::fmt::Display) -> StoreError { StoreError::Backend(e.to_string()) }

/// Record the topology transactions `accepted` at `seq` on `domain`, in the
/// order they folded, and advance that domain's watermark past `seq`.
///
/// **The caller folds first and stores only what folded.** An empty slice is a
/// sequence whose every topology transaction was refused, and it still moves
/// the watermark.
pub async fn apply_topology(
    store: &ParticipantStore,
    domain: &DomainId,
    seq: u64,
    accepted: &[SignedTopologyTransaction],
    cursor: Option<&str>,
) -> Result<ApplyOutcome, StoreError> {
    if let Position::AlreadyPassed = check_watermark(store, domain, seq).await? {
        return Ok(ApplyOutcome::Skipped);
    }
    let s = seq as i64;
    let mut txn = store.inner.graph.start_txn().await.map_err(backend)?;
    let result: Result<(), StoreError> = async {
        for (position, signed) in accepted.iter().enumerate() {
            let (kind, member_id, member_key, party, participant) = match &signed.tx.mapping {
                Mapping::Member { id, key } =>
                    ("member", Some(id.clone()), key.map(|k| k.to_vec()), None, None),
                Mapping::Hosting { party, participant } =>
                    ("hosting", None, None, Some(party.0.clone()), Some(participant.clone())),
            };
            txn.run(query(
                "CREATE (t:TopologyTransaction {domain:$d, offset:$s, position:$pos, op:$op, \
                 serial:$serial, mapping:$kind, member_id:$mid, member_key:$mkey, party:$party, \
                 participant:$participant, signature:$sig}) \
                 WITH t WHERE $party IS NOT NULL \
                 MERGE (p:Party {party_id:$party}) MERGE (t)-[:HOSTS]->(p)"
            ).param("d", domain.as_str()).param("s", s).param("pos", position as i64)
             .param("op", signed.tx.op.as_str()).param("serial", signed.tx.serial as i64)
             .param("kind", kind).param("mid", member_id).param("mkey", member_key)
             .param("party", party).param("participant", participant)
             .param("sig", signed.signature.to_vec())).await.map_err(backend)?;
        }
        txn.run(query("MERGE (c:Counter {name:'applied_seq', domain:$d}) \
                       SET c.value = $next, c.last_signature = $cursor")
            .param("d", domain.as_str()).param("next", s + 1).param("cursor", cursor))
            .await.map_err(backend)?;
        Ok(())
    }.await;
    match result {
        Ok(()) => txn.commit().await.map_err(backend)?,
        Err(e) => { let _ = txn.rollback().await; return Err(e); }
    }
    Ok(ApplyOutcome::Applied)
}

/// Every topology transaction stored for `domain`, with the sequence that
/// ordered it, in the order they folded.
pub async fn stored_topology(store: &ParticipantStore, domain: &DomainId)
    -> Result<Vec<(u64, SignedTopologyTransaction)>, StoreError>
{
    let mut rows = store.inner.graph.execute(query(
        "MATCH (t:TopologyTransaction {domain:$d}) \
         RETURN t.offset AS offset, t.op AS op, t.serial AS serial, t.mapping AS kind, \
                t.member_id AS mid, t.member_key AS mkey, t.party AS party, \
                t.participant AS participant, t.signature AS sig \
         ORDER BY t.offset, t.position"
    ).param("d", domain.as_str())).await.map_err(backend)?;
    let mut out = Vec::new();
    while let Some(r) = rows.next().await.map_err(backend)? {
        let offset: i64 = r.get("offset").map_err(backend)?;
        let op = match r.get::<String>("op").map_err(backend)?.as_str() {
            "replace" => Op::Replace,
            "remove" => Op::Remove,
            other => return Err(backend(format!("a stored topology op is {other:?}"))),
        };
        let serial: i64 = r.get("serial").map_err(backend)?;
        let mapping = match r.get::<String>("kind").map_err(backend)?.as_str() {
            "member" => {
                let key: Option<Vec<u8>> = r.get("mkey").map_err(backend)?;
                Mapping::Member {
                    id: r.get("mid").map_err(backend)?,
                    key: key.map(|k| k.as_slice().try_into()
                        .map_err(|_| backend("a stored member key is not 32 bytes"))).transpose()?,
                }
            }
            "hosting" => Mapping::Hosting {
                party: PartyId(r.get("party").map_err(backend)?),
                participant: r.get("participant").map_err(backend)?,
            },
            other => return Err(backend(format!("a stored topology mapping is {other:?}"))),
        };
        let sig: Vec<u8> = r.get("sig").map_err(backend)?;
        let signature = sig.as_slice().try_into()
            .map_err(|_| backend("a stored topology signature is not 64 bytes"))?;
        out.push((offset as u64, SignedTopologyTransaction {
            tx: TopologyTransaction { op, serial: serial as u32, mapping }, signature }));
    }
    Ok(out)
}

/// `domain`'s topology as this store holds it: `genesis` with every stored
/// transaction folded in order.
///
/// **The signatures are not checked again.** Each was checked before it was
/// stored, and the store is this participant's own. **The fold's checks do
/// run again**, and a stored transaction that no longer folds is a store
/// error: it means the store was written by other code than this, and a
/// participant that guessed past it would judge requests against a topology
/// no other node holds.
pub async fn rebuild_topology(store: &ParticipantStore, domain: &DomainId, genesis: Topology)
    -> Result<Topology, StoreError>
{
    let mut topology = genesis;
    for (seq, signed) in stored_topology(store, domain).await? {
        topology.fold(seq, signed.tx).map_err(|e| backend(format!(
            "the topology transaction stored at sequence {seq} on domain {domain} no longer \
             folds: {e}")))?;
    }
    Ok(topology)
}
