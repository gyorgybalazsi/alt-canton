use crate::Neo4jStore;
use altcanton_model::transaction::{Action, ContractRef, Transaction};
use altcanton_model::{ContractId, LocalId, Offset, PartyId};
use altcanton_validation::StoreError;
use neo4rs::query;
use std::collections::HashMap;

#[derive(Debug)]
pub struct Committed {
    pub offset: Offset,
    pub contract_ids: Vec<(LocalId, ContractId)>,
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

    // 2. Assign contract_ids to Creates by preorder index; build local->global map.
    let mut local_to_cid: HashMap<u32, String> = HashMap::new();
    for (idx, action) in tx.preorder() {
        if let Action::Create(c) = action {
            local_to_cid.insert(c.local_id.0, format!("{offset}#{idx}"));
        }
    }

    // 3. Create the Transaction node + REQUESTED edges.
    txn.run(query("CREATE (t:Transaction {offset: $offset})").param("offset", offset))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    for s in &tx.submitters {
        txn.run(query(
            "MERGE (p:Party {party_id:$pid}) WITH p \
             MATCH (t:Transaction {offset:$offset}) MERGE (p)-[:REQUESTED]->(t)"
        ).param("pid", s.0.clone()).param("offset", offset))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    }

    // 4. Write each action node + its edges, walking preorder with parent links.
    let ordered = tx.preorder();
    // Map preorder index -> a stable node key we can MATCH on later in this txn.
    // We tag each event node with transient properties `tmp_offset`/`tmp_idx`.
    for (idx, action) in &ordered {
        write_action(txn, offset, *idx, action, &local_to_cid).await?;
    }
    // 5. Wire ACTION (roots) and CONSEQUENCE (children) edges with `index`.
    wire_tree_edges(txn, offset, tx).await?;

    // 6. Drop the transient keys.
    txn.run(query("MATCH (n {tmp_offset:$offset}) REMOVE n.tmp_offset, n.tmp_idx")
        .param("offset", offset))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;

    let mut contract_ids: Vec<(LocalId, ContractId)> = local_to_cid.into_iter()
        .map(|(l, c)| (LocalId(l), ContractId(c))).collect();
    contract_ids.sort_by_key(|(l, _)| l.0); // deterministic order (HashMap iteration is not)
    Ok(Committed { offset: Offset(offset), contract_ids })
}

async fn write_action(
    txn: &mut neo4rs::Txn,
    offset: i64,
    idx: usize,
    action: &Action,
    local_to_cid: &HashMap<u32, String>,
) -> Result<(), StoreError> {
    let tmp = |q: neo4rs::Query| q.param("tmp_offset", offset).param("tmp_idx", idx as i64);
    match action {
        Action::Create(c) => {
            let cid = &local_to_cid[&c.local_id.0];
            txn.run(tmp(query(
                "CREATE (n:Created {contract_id:$cid, template_name:$code, \
                 create_arguments:$args, offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
            ).param("cid", cid.clone()).param("code", c.code_ref.0.clone())
             .param("args", serde_json::to_string(&c.arguments).unwrap())))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            wire_parties(txn, offset, idx, "SIGNATORY", &c.signatories).await?;
            wire_parties(txn, offset, idx, "OBSERVER", &c.observers).await?;
        }
        Action::Exercise(ex) => {
            txn.run(tmp(query(
                "CREATE (n:Exercised {choice_name:$choice, choice_argument:$arg, \
                 offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
            ).param("choice", ex.choice.clone())
             .param("arg", serde_json::to_string(&ex.argument).unwrap())))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            let cid = resolve(&ex.target, local_to_cid);
            link_target(txn, offset, idx, &cid).await?;
            if ex.consuming {
                link_consumes(txn, offset, idx, &cid).await?;
            }
            wire_parties(txn, offset, idx, "ACTED", &ex.actors).await?;
            wire_parties(txn, offset, idx, "CHOICE_OBSERVER", &ex.choice_observers).await?;
        }
        Action::Fetch(f) => {
            txn.run(tmp(query(
                "CREATE (n:Fetched {offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
            )))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            let cid = resolve(&f.target, local_to_cid);
            link_target(txn, offset, idx, &cid).await?;
            wire_parties(txn, offset, idx, "ACTED", &f.actors).await?;
        }
    }
    Ok(())
}

fn resolve(target: &ContractRef, local_to_cid: &HashMap<u32, String>) -> String {
    match target {
        ContractRef::Existing(cid) => cid.0.clone(),
        ContractRef::Local(LocalId(n)) => local_to_cid[n].clone(),
    }
}

async fn link_target(txn: &mut neo4rs::Txn, offset: i64, idx: usize, cid: &str) -> Result<(), StoreError> {
    txn.run(query(
        "MATCH (n {tmp_offset:$o, tmp_idx:$i}), (c:Created {contract_id:$cid}) \
         MERGE (n)-[:TARGET]->(c)"
    ).param("o", offset).param("i", idx as i64).param("cid", cid.to_string()))
    .await.map_err(|e| StoreError::Backend(e.to_string()))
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
         CREATE (n)-[:CONSUMES {target:$cid}]->(c) RETURN 1 AS ok"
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

async fn wire_tree_edges(txn: &mut neo4rs::Txn, offset: i64, tx: &Transaction) -> Result<(), StoreError> {
    // Recompute preorder with parent + child-position info.
    let mut counter = 0usize;
    for (child_pos, root) in tx.roots.iter().enumerate() {
        let my_idx = counter; counter += 1;
        // ACTION edge from the Transaction to this root, with index = child_pos.
        txn.run(query(
            "MATCH (t:Transaction {offset:$o}), (n {tmp_offset:$o, tmp_idx:$i}) \
             MERGE (t)-[:ACTION {index:$pos}]->(n)"
        ).param("o", offset).param("i", my_idx as i64).param("pos", child_pos as i64))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
        wire_children(txn, offset, my_idx, root, &mut counter).await?;
    }
    Ok(())
}

async fn wire_children(txn: &mut neo4rs::Txn, offset: i64, parent_idx: usize, action: &Action, counter: &mut usize) -> Result<(), StoreError> {
    if let Action::Exercise(ex) = action {
        for (child_pos, child) in ex.consequences.iter().enumerate() {
            let child_idx = *counter; *counter += 1;
            txn.run(query(
                "MATCH (parent {tmp_offset:$o, tmp_idx:$pi}), (child {tmp_offset:$o, tmp_idx:$ci}) \
                 MERGE (parent)-[:CONSEQUENCE {index:$pos}]->(child)"
            ).param("o", offset).param("pi", parent_idx as i64)
             .param("ci", child_idx as i64).param("pos", child_pos as i64))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            Box::pin(wire_children(txn, offset, child_idx, child, counter)).await?;
        }
    }
    Ok(())
}
