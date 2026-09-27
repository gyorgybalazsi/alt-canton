use crate::Neo4jStore;
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, Offset, PartyId};
use altcanton_validation::StoreError;
use neo4rs::query;

/// Structural properties on a committed `Created` node. A top-level payload
/// field with one of these names would overwrite one, so the commit rejects it
/// and the read path skips it. `tmp_offset`/`tmp_idx` are protected too: they
/// are still on the node when the payload is written, `write_transaction` strips
/// them later, and an overwrite would break the edge and party MATCHes on them.
///
/// This is the only such list. `altcanton-view` writes `Created` nodes as well
/// and reads this one, and `altcanton-execution`'s payload boundary rejects
/// these names before a transaction exists. `reads::resolve_contract` skips
/// exactly these when it rebuilds a payload, which is what binds the three
/// readers together.
///
/// **The host rejects these names in every payload, not only a create.** A
/// choice argument lands under an `arg.` prefix, so it cannot collide today.
/// That prefix is one writer's detail rather than a guarantee, and an author
/// should not have to know which payload makes a name legal.
///
/// **Two names come from one writer each, and both belong here.** This module
/// sets `_lock` on the target of an exercise or a fetch and removes it at the
/// end of the commit, so a payload field of that name is overwritten and then
/// deleted. `altcanton-view` strips `tmp_tx` from every node in the transaction,
/// `Created` included, so a payload field of that name vanishes in silence.
/// Both losses leave the stored payload disagreeing with the contract id it was
/// hashed from.
///
/// **`domain` joined the list with piece 2a.** Every `Created` node carries the
/// domain its creating transaction was ordered on, and a recipient's domain
/// check reads it. A payload field of that name would overwrite it, and the
/// contract would then read as created on whatever domain the payload named.
///
/// **`reassignment_counter` and `reassigned_to` joined with piece 2c.** A
/// reassignment writes both on the contract, and `domain` now names the domain
/// the contract sits on rather than the one it was created on. A payload field
/// of either name would overwrite the counter or put the contract in transit.
///
/// **`choice_name` is deliberately absent**, though `altcanton-view` once listed
/// it. It belongs to an `Exercised` node, whose payload keys all carry the
/// `arg.` prefix. No writer sets or removes it on a `Created` node.
pub const RESERVED_CREATED: &[&str] = &[
    "contract_id", "template_module", "template_name", "offset", "domain", "tmp_offset",
    "tmp_idx", "tmp_tx", "_lock", "reassignment_counter", "reassigned_to",
];

#[derive(Debug)]
pub struct Committed {
    pub offset: Offset,
    pub contract_ids: Vec<ContractId>,
}

impl Neo4jStore {
    pub async fn commit(&self, tx: &Transaction) -> Result<Committed, StoreError> {
        let mut txn = self.graph.start_txn().await.map_err(|e| StoreError::Backend(e.to_string()))?;

        // neo4rs 0.8's `Txn` has no `Drop` impl that rolls back — dropping it merely
        // returns the connection to the pool with the transaction still open server-side
        // (and its locks, e.g. on the singleton Counter node, still held) until that
        // connection is next recycled. So on any error we must roll back explicitly
        // before returning, not just let `?` drop `txn`.
        match write_transaction(&mut txn, tx).await {
            Ok(committed) => {
                txn.commit().await.map_err(|e| StoreError::Backend(e.to_string()))?;
                Ok(committed)
            }
            Err(e) => {
                let _ = txn.rollback().await; // best-effort; the original error is what matters
                Err(e)
            }
        }
    }
}

/// Everything commit() does inside the transaction *except* the final `commit`/`rollback`,
/// so the caller can decide which of those to call based on this function's `Result`.
async fn write_transaction(txn: &mut neo4rs::Txn, tx: &Transaction) -> Result<Committed, StoreError> {
    // 1. Assign the next offset atomically.
    let mut rows = txn.execute(query(
        "MERGE (c:Counter {name:'offset'}) \
         ON CREATE SET c.value = 0 \
         SET c.value = c.value + 1 RETURN c.value AS offset"
    )).await.map_err(|e| StoreError::Backend(e.to_string()))?;
    // neo4rs 0.8: `Txn::execute` returns a `RowStream` (not `DetachedRowStream`), whose
    // `next` needs the txn handle passed back in on every call (it doesn't carry its own
    // connection). The brief assumed a bare `rows.next().await`; adapted here and below.
    let offset: i64 = rows.next(&mut *txn).await.map_err(|e| StoreError::Backend(e.to_string()))?
        .and_then(|r| r.get("offset").ok())
        .ok_or_else(|| StoreError::Backend("counter returned no row".into()))?;
    drop(rows);

    // Single preorder walk with parent + child-position context; every step below
    // (node writes, edge wiring) reads from this one vec, so node ordering can never
    // drift the way two independent traversals could.
    let nodes = tx.preorder_nodes();

    // 2. Create the Transaction node (carrying its seed) + REQUESTED edges. The
    //    content-addressed contract_ids are already carried on each Create.
    txn.run(query("CREATE (t:Transaction {domain: $domain, offset: $offset, seed: $seed})")
        .param("domain", altcanton_model::DomainId::LOCAL).param("offset", offset).param("seed", tx.seed.0.to_vec()))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    for s in &tx.submitters {
        txn.run(query(
            "MERGE (p:Party {party_id:$pid}) WITH p \
             MATCH (t:Transaction {domain:$domain, offset:$offset}) MERGE (p)-[:REQUESTED]->(t)"
        ).param("pid", s.0.clone()).param("domain", altcanton_model::DomainId::LOCAL).param("offset", offset))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    }

    // 4. Write each action node + its edges. Each event node is tagged with transient
    // properties `tmp_offset`/`tmp_idx` so later steps can MATCH it within this txn.
    for n in &nodes {
        write_action(txn, offset, n.index, n.action).await?;
    }
    // 5. Wire ACTION (roots) and CONSEQUENCE (children) edges with `index`, driven by
    // the same walk: a root (parent == None) gets an ACTION edge from the Transaction;
    // every other node gets a CONSEQUENCE edge from its parent. `child_pos` is the edge
    // `index`.
    for n in &nodes {
        match n.parent {
            None => {
                txn.run(query(
                    "MATCH (t:Transaction {domain:$domain, offset:$o}), (n {tmp_offset:$o, tmp_idx:$i}) \
                     MERGE (t)-[:ACTION {index:$pos}]->(n)"
                ).param("domain", altcanton_model::DomainId::LOCAL).param("o", offset)
                 .param("i", n.index as i64).param("pos", n.child_pos as i64))
                .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            }
            Some(parent_idx) => {
                txn.run(query(
                    "MATCH (parent {tmp_offset:$o, tmp_idx:$pi}), (child {tmp_offset:$o, tmp_idx:$ci}) \
                     MERGE (parent)-[:CONSEQUENCE {index:$pos}]->(child)"
                ).param("o", offset).param("pi", parent_idx as i64)
                 .param("ci", n.index as i64).param("pos", n.child_pos as i64))
                .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            }
        }
    }

    // 6. Drop the transient keys: `tmp_offset`/`tmp_idx` on this txn's new event nodes,
    // and `_lock` on every node this txn write-locked (target/consumed contracts, which
    // may belong to earlier transactions and so aren't tagged with `tmp_offset`).
    txn.run(query("MATCH (n {tmp_offset:$offset}) REMOVE n.tmp_offset, n.tmp_idx")
        .param("offset", offset))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    txn.run(query("MATCH (c {_lock:$offset}) REMOVE c._lock")
        .param("offset", offset))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;

    // Preorder Create ids, in preorder (deterministic by construction).
    let contract_ids: Vec<ContractId> = nodes.iter().filter_map(|n| match n.action {
        Action::Create(c) => Some(c.contract_id.clone()),
        _ => None,
    }).collect();
    Ok(Committed { offset: Offset(offset), contract_ids })
}

async fn write_action(
    txn: &mut neo4rs::Txn,
    offset: i64,
    idx: usize,
    action: &Action,
) -> Result<(), StoreError> {
    let tmp = |q: neo4rs::Query| q.param("tmp_offset", offset).param("tmp_idx", idx as i64);
    match action {
        Action::Create(c) => {
            let cid = c.contract_id.0.clone();
            txn.run(tmp(query(
                "CREATE (n:Created {contract_id:$cid, template_module:$module, template_name:$name, \
                 domain:$domain, offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
            ).param("cid", cid.clone()).param("domain", altcanton_model::DomainId::LOCAL)
             .param("module", c.code_ref.module.clone())
             .param("name", c.code_ref.name.clone())))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;

            // The payload already is a field map, so it goes straight through.
            let fm = &c.arguments;
            // Reserved-name guard: a top-level payload field named like a structural property
            // would be silently overwritten by `SET n += $props` (and mis-skipped on read).
            // See `RESERVED_CREATED` for what the names are and why `tmp_*` is in the list.
            for k in fm.0.keys() {
                if RESERVED_CREATED.contains(&k.as_str()) {
                    return Err(StoreError::Backend(format!("payload field '{k}' collides with a reserved Created property")));
                }
            }
            if !fm.0.is_empty() {
                let mut props: std::collections::HashMap<String, neo4rs::BoltType> = std::collections::HashMap::new();
                for (k, v) in &fm.0 { props.insert(k.clone(), scalar_to_bolt(v)?); }
                txn.run(query("MATCH (n:Created {contract_id:$cid}) SET n += $props")
                    .param("cid", cid).param("props", props))
                    .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            }
            wire_parties(txn, offset, idx, "SIGNATORY", &c.signatories).await?;
            wire_parties(txn, offset, idx, "OBSERVER", &c.observers).await?;
        }
        Action::Exercise(ex) => {
            txn.run(tmp(query(
                "CREATE (n:Exercised {choice_name:$choice, \
                 offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
            ).param("choice", ex.choice.clone())))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;

            let fm = &ex.argument;
            // `arg.` prefix guarantees no collision with structural Exercised props
            // (choice_name/offset/tmp_offset/tmp_idx) — none start with `arg.` — so no
            // reserved-name guard is needed here (unlike the Create branch).
            if !fm.0.is_empty() {
                let mut props: std::collections::HashMap<String, neo4rs::BoltType> = std::collections::HashMap::new();
                for (k, v) in &fm.0 { props.insert(format!("arg.{k}"), scalar_to_bolt(v)?); }
                txn.run(tmp(query("MATCH (n {tmp_offset:$tmp_offset, tmp_idx:$tmp_idx}) SET n += $props"))
                    .param("props", props))
                    .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            }
            link_target(txn, offset, idx, &ex.target.0).await?;
            if ex.consuming {
                link_consumes(txn, offset, idx, &ex.target.0).await?;
            }
            wire_parties(txn, offset, idx, "ACTED", &ex.actors).await?;
            wire_parties(txn, offset, idx, "CHOICE_OBSERVER", &ex.choice_observers).await?;
        }
        Action::Fetch(f) => {
            txn.run(tmp(query(
                "CREATE (n:Fetched {offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
            )))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            link_target(txn, offset, idx, &f.target.0).await?;
            wire_parties(txn, offset, idx, "ACTED", &f.actors).await?;
        }
    }
    Ok(())
}

async fn link_target(txn: &mut neo4rs::Txn, offset: i64, idx: usize, cid: &str) -> Result<(), StoreError> {
    // Commit-time active re-check (§7.1/§9): the consistency snapshot was read in
    // autocommit *before* this txn opened, so a concurrent commit could have archived
    // the target in the window between. Mirror `link_consumes`: `SET` forces a write
    // lock on the target so a concurrent archival serializes behind us, then create the
    // TARGET edge only if the contract exists and has no incoming CONSUMES. This closes
    // the snapshot->commit window for non-consuming exercises and fetches; the whole
    // commit fails (rolls back) if the target is archived or absent. For a *consuming*
    // exercise this runs before `link_consumes` on the same target — the CONSUMES edge
    // does not exist yet at this point, so this check passes and link_consumes then adds
    // it. A Local target created earlier in this same txn is active (no CONSUMES yet),
    // so create-then-use still commits.
    let mut rows = txn.execute(query(
        "MATCH (c:Created {contract_id:$cid}) SET c._lock = $o \
         WITH c WHERE NOT EXISTS { (c)<-[:CONSUMES]-() } \
         MATCH (n {tmp_offset:$o, tmp_idx:$i}) \
         MERGE (n)-[:TARGET]->(c) RETURN 1 AS ok"
    ).param("o", offset).param("i", idx as i64).param("cid", cid.to_string()))
    .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    let created = rows.next(&mut *txn).await.map_err(|e| StoreError::Backend(e.to_string()))?;
    // Drop the stream (releases the &mut txn borrow) before returning to the caller.
    drop(rows);
    match created {
        Some(_) => Ok(()),
        None => Err(StoreError::Backend(format!("target contract {cid} is absent or archived"))),
    }
}

async fn link_consumes(txn: &mut neo4rs::Txn, offset: i64, idx: usize, cid: &str) -> Result<(), StoreError> {
    // The guarded write below returns zero rows both when the target doesn't exist and
    // when it's already consumed. Check existence first (no lock needed — it's only for
    // an accurate error message, not for the correctness guard itself) so we can tell
    // the two cases apart.
    let mut exists_rows = txn.execute(
        query("MATCH (c:Created {contract_id:$cid}) RETURN count(c) > 0 AS found").param("cid", cid.to_string())
    ).await.map_err(|e| StoreError::Backend(e.to_string()))?;
    let found: bool = exists_rows.next(&mut *txn).await.map_err(|e| StoreError::Backend(e.to_string()))?
        .and_then(|r| r.get("found").ok()).unwrap_or(false);
    drop(exists_rows);
    if !found {
        return Err(StoreError::Backend(format!("contract {cid} does not exist")));
    }

    // Single-archival guard (§9): SET forces a write lock on the target, so a
    // concurrent archival blocks here; then create the CONSUMES edge only if the
    // contract is not already consumed. If it is, the WHERE yields no row and we
    // fail the whole commit transaction (it rolls back — nothing is written).
    let mut rows = txn.execute(query(
        "MATCH (c:Created {contract_id:$cid}) SET c._lock = $o \
         WITH c WHERE NOT EXISTS { (c)<-[:CONSUMES]-() } \
         MATCH (n {tmp_offset:$o, tmp_idx:$i}) \
         CREATE (n)-[:CONSUMES]->(c) RETURN 1 AS ok"
    ).param("o", offset).param("i", idx as i64).param("cid", cid.to_string()))
    .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    let created = rows.next(&mut *txn).await.map_err(|e| StoreError::Backend(e.to_string()))?;
    // Drop the stream (releases the &mut txn borrow) before returning to the caller.
    drop(rows);
    match created {
        Some(_) => Ok(()),
        None => Err(StoreError::Backend(format!("contract {cid} already consumed"))),
    }
}

async fn wire_parties(txn: &mut neo4rs::Txn, offset: i64, idx: usize, rel: &str, parties: &[PartyId]) -> Result<(), StoreError> {
    for p in parties {
        txn.run(query(&format!(
            "MATCH (n {{tmp_offset:$o, tmp_idx:$i}}) \
             MERGE (p:Party {{party_id:$pid}}) MERGE (n)-[:{rel}]->(p)"
        )).param("o", offset).param("i", idx as i64).param("pid", p.0.clone()))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    }
    Ok(())
}

/// Whether a timestamp has a Neo4j temporal representation.
///
/// chrono spans about plus or minus 262,000 years, and an i64 of microseconds spans
/// about 292,000, so the extremes have no datetime. [`scalar_to_bolt`] fails on one of
/// them, and a store error stops the node. Every writer upstream rejects first, and
/// each calls this so the three cannot disagree about the range.
pub fn timestamp_is_storable(micros: i64) -> bool {
    chrono::DateTime::from_timestamp_micros(micros).is_some()
}

/// Convert one payload scalar to the Bolt value Neo4j stores. `altcanton-view`
/// writes the same node shapes, so it calls this rather than keeping a copy.
pub fn scalar_to_bolt(s: &altcanton_model::Scalar) -> Result<neo4rs::BoltType, StoreError> {
    use altcanton_model::Scalar::*;
    Ok(match s {
        Int(i) => (*i).into(),
        Bool(b) => (*b).into(),
        Str(s) => s.clone().into(),
        List(items) => {
            // Neo4j refuses a collection inside a collection:
            // `Neo.ClientError.Statement.TypeError`. A peer can build one, because
            // `proto_to_scalar` recurses into `ValueList` and nothing between the wire and
            // here flattens it. Report it rather than let Neo4j refuse it, because a store
            // error stops the node and a peer must not be able to halt one.
            let vals: Vec<neo4rs::BoltType> = items.iter()
                .map(|it| match it {
                    List(_) => Err(StoreError::Backend(
                        "a nested list is not storable as a Neo4j property".into())),
                    other => scalar_to_bolt(other),
                })
                .collect::<Result<_, _>>()?;
            vals.into()
        }
        // A Neo4j temporal value, not an integer, so a Cypher reader sees a datetime.
        // `BoltDateTime`'s fields are pub(crate) and its only public constructor is
        // `From<DateTime<FixedOffset>>`, so chrono is unavoidable here.
        //
        // **Fallible on purpose.** chrono represents about plus or minus 262,000 years and
        // an i64 of micros spans about 292,000, so `i64::MAX` and `i64::MIN` have no
        // datetime. Substituting one would store the Unix epoch for a value the contract
        // id was hashed from, and the store's copy would disagree with its own id in
        // silence. Report it instead.
        Timestamp(t) => {
            let dt = chrono::DateTime::from_timestamp_micros(*t).ok_or_else(|| {
                StoreError::Backend(format!(
                    "timestamp {t} is outside the range a Neo4j temporal value can hold"
                ))
            })?;
            neo4rs::BoltType::from(dt.fixed_offset())
        }
    })
}
