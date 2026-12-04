//! Layer 2 demo: run Rust→WASM guest contracts through the interpreter and commit
//! the resulting transactions to a live SurrealDB server.
//!
//! 1. Start the server and its databases: `just surreal`
//! 2. Build the example-contract fixtures (once): `just build-contracts`
//! 3. Run this demo:
//!    cargo run -p altcanton-execution --example demo
//! 4. Browse the graph in SurrealDB Explorer with `just explorer ledger`:
//!    ws://localhost:8000, namespace `altcanton`, database `ledger`, user `ledger`,
//!    password `password`.
//!
//! Override the connection with env vars: SURREAL_URL, SURREAL_NAMESPACE,
//! SURREAL_DATABASE, SURREAL_USERNAME, SURREAL_PASSWORD.
//! The ledger is append-only, so re-running mints fresh contracts each time.
//!
//! Act 1 (counter): create a Counter, commit it, read it back from the store via
//! `StoreReader`, exercise `Increment` against the live contract, and commit the
//! successor. Act 2 (iou): create two Ious, then exercise `FetchAndFlag` on one
//! with the other's committed contract id as argument — the guest fetches the
//! other Iou from the store and branches on its amount, demonstrating value-dependent
//! branching on a fetched field.

use altcanton_model::CodeRef;
use altcanton_execution::interp::Interpreter;
use altcanton_execution::store_reader::StoreReader;
use altcanton_execution::reader::ContractReader;
use altcanton_ledger::validate_and_commit;
use altcanton_model::PartyId;
use altcanton_store::SurrealStore;
use anyhow::anyhow;
use altcanton_model::fm;
use std::env;
use std::sync::Arc;

fn party(s: &str) -> PartyId {
    PartyId(s.into())
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> anyhow::Result<()> {
    let cfg = altcanton_store::StoreConfig {
        url: env::var("SURREAL_URL").unwrap_or_else(|_| "ws://127.0.0.1:8000".into()),
        namespace: env::var("SURREAL_NAMESPACE").unwrap_or_else(|_| "altcanton".into()),
        database: env::var("SURREAL_DATABASE").unwrap_or_else(|_| "ledger".into()),
        username: env::var("SURREAL_USERNAME").unwrap_or_else(|_| "ledger".into()),
        password: env::var("SURREAL_PASSWORD").unwrap_or_else(|_| "password".into()),
    };

    println!("Connecting to {} ({}/{}, user {}) ...", cfg.url, cfg.namespace, cfg.database, cfg.username);
    let store = Arc::new(SurrealStore::connect(&cfg).await?);
    store.bootstrap().await?;

    let counter_path = format!("{}/tests/fixtures/counter.wasm", env!("CARGO_MANIFEST_DIR"));
    let iou_path = format!("{}/tests/fixtures/iou.wasm", env!("CARGO_MANIFEST_DIR"));
    let mut interp = Interpreter::new(vec![
        ("counter".into(), counter_path.into()),
        ("iou".into(), iou_path.into()),
    ])?;

    println!();
    println!("== Act 1: counter (create -> commit -> read from the store -> exercise -> commit) ==");

    // 1. Alice creates a Counter{owner: alice, count: 0} and commits it.
    let create_tx = interp
        .run_create_command(vec![party("alice")], altcanton_model::Seed::ZERO, &CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}).await
        .map_err(|e| anyhow!("run_create_command(Counter): {e:?}"))?;
    let committed = validate_and_commit(&store, &create_tx)
        .await
        .map_err(|e| anyhow!("commit create Counter: {e:?}"))?;
    for cid in &committed.contract_ids {
        println!("  created Counter -> committed contract id {}", cid.0);
    }
    let counter_cid = committed.contract_ids[0].clone();

    // 2. Build a reader against the live store, then exercise Increment on the
    //    committed contract (reading its current state back from the store).
    let reader = Arc::new(StoreReader::new(store.clone()));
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
        .run_create_command(vec![party("alice")], altcanton_model::Seed::ZERO, &CodeRef::new("iou", "Iou"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "amount" => 10i64}).await
        .map_err(|e| anyhow!("run_create_command(Iou alice): {e:?}"))?;
    let iou1_committed = validate_and_commit(&store, &iou1_tx)
        .await
        .map_err(|e| anyhow!("commit Iou alice: {e:?}"))?;
    let iou1_cid = iou1_committed.contract_ids[0].clone();
    println!("  created Iou{{owner: alice, amount: 10}} -> {}", iou1_cid.0);

    let iou2_tx = interp
        .run_create_command(vec![party("bob")], altcanton_model::Seed::ZERO, &CodeRef::new("iou", "Iou"), fm!{"owner" => altcanton_model::Value::Party("bob".into()), "amount" => 50i64}).await
        .map_err(|e| anyhow!("run_create_command(Iou bob): {e:?}"))?;
    let iou2_committed = validate_and_commit(&store, &iou2_tx)
        .await
        .map_err(|e| anyhow!("commit Iou bob: {e:?}"))?;
    let iou2_cid = iou2_committed.contract_ids[0].clone();
    println!("  created Iou{{owner: bob, amount: 50}} -> {}", iou2_cid.0);

    // 2. Alice exercises FetchAndFlag on her Iou, passing bob's Iou as `other`.
    //    The guest fetches `other` from the store and creates a new Iou whose amount
    //    is 999 iff other.amount (50) > me.amount (10) -- which it is.
    let flag_tx = interp
        .run_exercise_command(vec![party("alice")], altcanton_model::Seed::ZERO, &iou1_cid.0, "FetchAndFlag", fm!{"other" => altcanton_model::Value::ContractId(iou2_cid.0.clone())}).await
        .map_err(|e| anyhow!("run_exercise_command(FetchAndFlag): {e:?}"))?;
    let flag_committed = validate_and_commit(&store, &flag_tx)
        .await
        .map_err(|e| anyhow!("commit FetchAndFlag: {e:?}"))?;
    let flagged_cid = flag_committed.contract_ids[0].clone();

    // Read the new Iou back from the store to show the branch actually took effect.
    let flagged = reader.resolve(&flagged_cid).await.map_err(|e| anyhow!("resolve flagged Iou: {e:?}"))?;
    let amount = match flagged.arguments.0.get("amount") {
        Some(altcanton_model::Value::Int64(i)) => Some(*i),
        _ => None,
    };
    println!(
        "  exercised FetchAndFlag(other: {}) on {} -> new Iou {} with amount {:?} (999 because other.amount 50 > me.amount 10)",
        iou2_cid.0, iou1_cid.0, flagged_cid.0, amount
    );
    assert_eq!(amount, Some(999), "expected value-dependent branch to yield amount 999");

    println!();
    println!("Done. Browse the graph with `just explorer ledger`: ws://localhost:8000, altcanton/ledger (ledger/password).");

    Ok(())
}
