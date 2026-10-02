//! Piece 3's store half: a participant records every topology transaction it
//! accepts in its own graph, and rebuilds its topology from there on restart
//! (T10). **Configuration never rebuilds it**: the topology key is the only
//! topology a configuration names.
//!
//! **One `TopologyTransaction` node per accepted transaction**, carrying its
//! domain, the sequence that ordered it as `offset`, its position among that
//! sequence's topology transactions, its op, serial, mapping and signature. A
//! hosting or a party key links to its party with `HOSTS` or `KEYS`, so the
//! graph answers "which transactions placed alice" without parsing a property.
//!
//! **Piece 5 stores the consent too** (K14): `co_signatures` is one byte
//! property of 96-byte `key ‖ signature` records, so `rebuild_topology` can
//! check every one of them again. A node without it was written before piece
//! 5, and the rebuild refuses it rather than folding a transaction nobody
//! consented to. A rejected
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
use altcanton_validation::topology::{consent_and_fold, CoSignature, SignedTopologyTransaction};
use altcanton_validation::StoreError;
use neo4rs::query;

fn backend(e: impl std::fmt::Display) -> StoreError { StoreError::Backend(e.to_string()) }

/// The co-signatures as one byte string of 96-byte `key ‖ signature` records.
fn co_signatures_bytes(c: &[CoSignature]) -> Vec<u8> {
    c.iter().flat_map(|(k, s)| k.iter().chain(s.iter()).copied()).collect()
}

fn co_signatures_of(b: &[u8]) -> Result<Vec<CoSignature>, StoreError> {
    if !b.len().is_multiple_of(96) {
        return Err(backend(format!("stored co-signatures are {} bytes, not a multiple of 96", b.len())));
    }
    Ok(b.as_chunks::<96>().0.iter().map(|r| {
        let (k, s) = r.split_at(32);
        (k.try_into().expect("32 bytes"), s.try_into().expect("64 bytes"))
    }).collect())
}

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
            let (kind, member_id, member_key, party, participant, party_key) = match &signed.tx.mapping {
                Mapping::Member { id, key } =>
                    ("member", Some(id.clone()), key.map(|k| k.to_vec()), None, None, None),
                Mapping::Hosting { party, participant } =>
                    ("hosting", None, None, Some(party.0.clone()), Some(participant.clone()), None),
                Mapping::PartyKey { party, key } =>
                    ("party_key", None, None, Some(party.0.clone()), None, Some(key.to_vec())),
            };
            // The edge's type depends on the mapping, and Cypher cannot take a
            // relationship type as a parameter, so each kind runs its own MERGE.
            txn.run(query(
                "CREATE (t:TopologyTransaction {domain:$d, offset:$s, position:$pos, op:$op, \
                 serial:$serial, mapping:$kind, member_id:$mid, member_key:$mkey, party:$party, \
                 participant:$participant, party_key:$pkey, signature:$sig, co_signatures:$co}) \
                 WITH t \
                 FOREACH (_ IN CASE WHEN $kind = 'hosting' THEN [1] ELSE [] END | \
                   MERGE (p:Party {party_id:$party}) MERGE (t)-[:HOSTS]->(p)) \
                 FOREACH (_ IN CASE WHEN $kind = 'party_key' THEN [1] ELSE [] END | \
                   MERGE (p:Party {party_id:$party}) MERGE (t)-[:KEYS]->(p))"
            ).param("d", domain.as_str()).param("s", s).param("pos", position as i64)
             .param("op", signed.tx.op.as_str()).param("serial", signed.tx.serial as i64)
             .param("kind", kind).param("mid", member_id).param("mkey", member_key)
             .param("party", party).param("participant", participant).param("pkey", party_key)
             .param("sig", signed.signature.to_vec())
             .param("co", co_signatures_bytes(&signed.co_signatures))).await.map_err(backend)?;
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
                t.participant AS participant, t.party_key AS pkey, t.signature AS sig, \
                t.co_signatures AS co \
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
            "party_key" => {
                let key: Vec<u8> = r.get("pkey").map_err(backend)?;
                Mapping::PartyKey {
                    party: PartyId(r.get("party").map_err(backend)?),
                    key: key.as_slice().try_into().map_err(|_| backend("a stored party key is not 32 bytes"))?,
                }
            }
            other => return Err(backend(format!("a stored topology mapping is {other:?}"))),
        };
        let sig: Vec<u8> = r.get("sig").map_err(backend)?;
        let signature = sig.as_slice().try_into()
            .map_err(|_| backend("a stored topology signature is not 64 bytes"))?;
        // **Absent is an error, not an empty list.** A node written before
        // piece 5 has no `co_signatures`, and reading it as none would fold
        // a transaction whose consent nobody stored.
        let co: Option<Vec<u8>> = r.get("co").map_err(backend)?;
        let co = co.ok_or_else(|| backend(format!(
            "the topology transaction stored at sequence {offset} has no co_signatures; \
             this store was written before piece 5")))?;
        out.push((offset as u64, SignedTopologyTransaction {
            tx: TopologyTransaction { op, serial: serial as u32, mapping }, signature,
            co_signatures: co_signatures_of(&co)? }));
    }
    Ok(out)
}

/// `domain`'s topology as this store holds it: `genesis` with every stored
/// transaction folded in order.
///
/// **The topology key's signature is not checked again.** It was checked
/// before the transaction was stored, and the store is this participant's
/// own. **The co-signatures and the fold's checks do run again** (piece 5's
/// section 10), and a stored transaction that no longer passes is a store
/// error: it means the store was written by other code than this, and a
/// participant that guessed past it would judge requests against a topology
/// no other node holds.
pub async fn rebuild_topology(store: &ParticipantStore, domain: &DomainId, genesis: Topology)
    -> Result<Topology, StoreError>
{
    let mut topology = genesis;
    for (seq, signed) in stored_topology(store, domain).await? {
        consent_and_fold(&mut topology, domain, seq, &signed).map_err(|e| backend(format!(
            "the topology transaction stored at sequence {seq} on domain {domain} no longer \
             folds: {e}")))?;
    }
    Ok(topology)
}
