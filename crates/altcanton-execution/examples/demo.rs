//! Layer 2 demo: run Rust→WASM guest contracts through the interpreter and commit
//! the resulting transactions to a live Neo4j.
//!
//! 1. Start a Neo4j (matching the default credentials below):
//!    docker run --rm -p 7474:7474 -p 7687:7687 -e NEO4J_AUTH=neo4j/password neo4j:5
//! 2. Build the example-contract fixtures (once): `cargo xtask build-contracts`
//! 3. Run this demo:
//!    cargo run -p altcanton-execution --example demo
//! 4. Open http://localhost:7474 (user `neo4j`, password `password`) to browse the graph.
//!
//! Override the connection with env vars: NEO4J_URI, NEO4J_USER, NEO4J_PASSWORD.
//! The ledger is append-only, so re-running mints fresh contracts each time.
//!
//! Act 1 (counter): create a Counter, commit it, read it back from Neo4j via
//! `Neo4jReader`, exercise `Increment` against the live contract, and commit the
//! successor. Act 2 (iou): create two Ious, then exercise `FetchAndFlag` on one
//! with the other's committed contract id as argument — the guest fetches the
//! other Iou from Neo4j and branches on its amount, demonstrating value-dependent
//! branching on a fetched field.

use altcanton_model::CodeRef;
use altcanton_execution::interp::Interpreter;
use altcanton_execution::neo4j::Neo4jReader;
use altcanton_execution::reader::ContractReader;
use altcanton_ledger::validate_and_commit;
use altcanton_model::PartyId;
use altcanton_store::Neo4jStore;
use anyhow::anyhow;
use altcanton_model::fm;
use std::env;
use std::sync::Arc;

fn party(s: &str) -> PartyId {
    PartyId(s.into())
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> anyhow::Result<()> {
    let uri = env::var("NEO4J_URI").unwrap_or_else(|_| "neo4j://127.0.0.1:7687".into());
    let user = env::var("NEO4J_USER").unwrap_or_else(|_| "neo4j".into());
    let pass = env::var("NEO4J_PASSWORD").unwrap_or_else(|_| "password".into());

    println!("Connecting to {uri} (user {user}) ...");
    let store = Arc::new(Neo4jStore::connect(&uri, &user, &pass).await?);
    store.bootstrap().await?;

    let counter_path = format!("{}/tests/fixtures/counter.wasm", env!("CARGO_MANIFEST_DIR"));
    let iou_path = format!("{}/tests/fixtures/iou.wasm", env!("CARGO_MANIFEST_DIR"));
    let mut interp = Interpreter::new(vec![
        ("counter".into(), counter_path.into()),
        ("iou".into(), iou_path.into()),
    ])?;

    println!();
    println!("== Act 1: counter (create -> commit -> read from Neo4j -> exercise -> commit) ==");

    // 1. Alice creates a Counter{owner: alice, count: 0} and commits it.
    let create_tx = interp
        .run_create_command(vec![party("alice")], altcanton_model::Seed::ZERO, &CodeRef::new("counter", "Counter"), fm!{"owner" => "alice", "count" => 0i64}).await
        .map_err(|e| anyhow!("run_create_command(Counter): {e:?}"))?;
    let committed = validate_and_commit(&store, &create_tx)
        .await
        .map_err(|e| anyhow!("commit create Counter: {e:?}"))?;
    for cid in &committed.contract_ids {
        println!("  created Counter -> committed contract id {}", cid.0);
    }
    let counter_cid = committed.contract_ids[0].clone();

    // 2. Build a reader against the live store, then exercise Increment on the
    //    committed contract (reading its current state back from Neo4j).
    let reader = Arc::new(Neo4jReader::new(store.clone()));
    interp = interp.with_reader(reader.clone());

    let inc_tx = interp
        .run_exercise_command(vec![party("alice")], altcanton_model::Seed::ZERO, &counter_cid.0, "Increment", fm!{}).await
        .map_err(|e| anyhow!("run_exercise_command(Increment): {e:?}"))?;
    let committed2 = validate_and_commit(&store, &inc_tx)
        .await
        .map_err(|e| anyhow!("commit Increment: {e:?}"))?;
    let next_cid = committed2.contract_ids[0].clone();
    println!("  exercised Increment on {} -> successor Counter{{count:1}} committed as {}", counter_cid.0, next_cid.0);

    println!();
    println!("== Act 2: iou (value-dependent branching on a fetched field) ==");

    // 1. Create two Ious: alice's (amount 10) and bob's (amount 50).
    let iou1_tx = interp
        .run_create_command(vec![party("alice")], altcanton_model::Seed::ZERO, &CodeRef::new("iou", "Iou"), fm!{"owner" => "alice", "amount" => 10i64}).await
        .map_err(|e| anyhow!("run_create_command(Iou alice): {e:?}"))?;
    let iou1_committed = validate_and_commit(&store, &iou1_tx)
        .await
        .map_err(|e| anyhow!("commit Iou alice: {e:?}"))?;
    let iou1_cid = iou1_committed.contract_ids[0].clone();
    println!("  created Iou{{owner: alice, amount: 10}} -> {}", iou1_cid.0);

    let iou2_tx = interp
        .run_create_command(vec![party("bob")], altcanton_model::Seed::ZERO, &CodeRef::new("iou", "Iou"), fm!{"owner" => "bob", "amount" => 50i64}).await
        .map_err(|e| anyhow!("run_create_command(Iou bob): {e:?}"))?;
    let iou2_committed = validate_and_commit(&store, &iou2_tx)
        .await
        .map_err(|e| anyhow!("commit Iou bob: {e:?}"))?;
    let iou2_cid = iou2_committed.contract_ids[0].clone();
    println!("  created Iou{{owner: bob, amount: 50}} -> {}", iou2_cid.0);

    // 2. Alice exercises FetchAndFlag on her Iou, passing bob's Iou as `other`.
    //    The guest fetches `other` from Neo4j and creates a new Iou whose amount
    //    is 999 iff other.amount (50) > me.amount (10) -- which it is.
    let flag_tx = interp
        .run_exercise_command(vec![party("alice")], altcanton_model::Seed::ZERO, &iou1_cid.0, "FetchAndFlag", fm!{"other" => iou2_cid.0.clone()}).await
        .map_err(|e| anyhow!("run_exercise_command(FetchAndFlag): {e:?}"))?;
    let flag_committed = validate_and_commit(&store, &flag_tx)
        .await
        .map_err(|e| anyhow!("commit FetchAndFlag: {e:?}"))?;
    let flagged_cid = flag_committed.contract_ids[0].clone();

    // Read the new Iou back from Neo4j to show the branch actually took effect.
    let flagged = reader.resolve(&flagged_cid).await.map_err(|e| anyhow!("resolve flagged Iou: {e:?}"))?;
    let amount = match flagged.arguments.0.get("amount") {
        Some(altcanton_model::Scalar::Int(i)) => Some(*i),
        _ => None,
    };
    println!(
        "  exercised FetchAndFlag(other: {}) on {} -> new Iou {} with amount {:?} (999 because other.amount 50 > me.amount 10)",
        iou2_cid.0, iou1_cid.0, flagged_cid.0, amount
    );
    assert_eq!(amount, Some(999), "expected value-dependent branch to yield amount 999");

    println!();
    println!("Done. Browse the graph at http://localhost:7474 (neo4j/password).");

    Ok(())
}
