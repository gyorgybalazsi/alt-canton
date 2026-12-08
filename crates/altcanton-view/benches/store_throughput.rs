//! SurrealDB throughput on one participant's store (issue #274):
//! `cargo bench -p altcanton-view --bench store_throughput`.
//!
//! Each run starts its own in-memory `surreal` server, as the store tests do,
//! and skips itself when the program is not on PATH or at `SURREAL_BIN`. It
//! prints one Markdown table. Three measurements:
//!
//! - **seed**: the scenario's input contracts written as one transaction of
//!   root creates, so the large write is measured once on its own.
//! - **snapshot**: `snapshot_for_subtrees`, the read a recipient makes before
//!   §9's checks. It reads every contract the subtrees reference in one round trip (#291).
//! - **apply**: `apply_views` of the whole transaction as one participant's
//!   subtrees, the worst case: a participant hosting every informee writes
//!   every node.
//!
//! Then a stream of small transactions, one create each, applied one after the
//! other, which is the steady-state rate a single participant can apply.
//!
//! The sizes default to 1,000 and 10,000 nodes; `ALTCANTON_BENCH_SIZES`
//! replaces them, as in the validation benches. `ALTCANTON_BENCH_STREAM` sets
//! the stream's length, 500 by default.

use altcanton_model::transaction::{Action, Create};
use altcanton_model::{CodeRef, ContractId, DomainId, NonEmpty, PartyId};
use altcanton_store::testing::{count, TestServer};
use altcanton_testkit::scale::{scenario, Shape, LEDGER_TIME, PACKAGE};
use altcanton_validation::Hash;
use altcanton_view::{apply_views, snapshot_for_subtrees, ApplyOutcome, Evidence, ParticipantStore};
use std::time::Instant;

fn surreal_available() -> bool {
    if std::env::var_os("SURREAL_BIN").is_some() { return true; }
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("surreal").is_file()))
}

fn sizes() -> Vec<usize> {
    std::env::var("ALTCANTON_BENCH_SIZES").ok()
        .map(|s| s.split(',').map(|n| n.trim().parse().expect("a node count")).collect())
        .unwrap_or_else(|| vec![1_000, 10_000])
}

async fn fresh(server: &TestServer, name: &str) -> ParticipantStore {
    let mut store = ParticipantStore::connect("bench-node", &server.database(name).await).await.unwrap();
    // A node gives every store call `CALL_TIMEOUT`, 30 s. A large write passes it, so the bench
    // lifts the bound to measure how far: any apply above 30,000 ms would stop a real node.
    store.inner = store.inner.clone().with_timeout(std::time::Duration::from_secs(1_800));
    store.bootstrap().await.unwrap();
    store
}

fn ms(t: Instant) -> f64 { t.elapsed().as_secs_f64() * 1e3 }

#[tokio::main]
async fn main() {
    if !surreal_available() {
        eprintln!("store_throughput: no `surreal` program on PATH or at SURREAL_BIN; skipped");
        return;
    }
    let domain = DomainId::default_domain();
    let server = TestServer::start().await;
    println!("| fixture | nodes | inputs | seed ms | snapshot ms | apply ms | apply nodes/s |");
    println!("|---|---:|---:|---:|---:|---:|---:|");
    let mut db = 0;
    for (name, shape) in [("wide", Shape::Wide), ("balanced", Shape::Balanced { fanout: 10 })] {
        for nodes in sizes() {
            db += 1;
            let s = scenario(shape, nodes, 50);
            let store = fresh(&server, &format!("bench{db}")).await;

            // Seed: every input as a root create, at sequence 0.
            let seeds: Vec<Action> = s.inputs.iter().map(|c| Action::Create(Create {
                contract_id: c.contract_id.clone(), salt: c.salt, created_at: c.created_at,
                package: c.package, code_ref: c.code_ref.clone(),
                signatories: NonEmpty::new(c.signatories.clone()).unwrap(),
                observers: c.observers.clone(), arguments: c.arguments.clone() })).collect();
            let t = Instant::now();
            let out = apply_views(&store, &domain, 0, Hash([1; 32]), Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
                &s.tx.submitters, seeds, 0, None, None).await.unwrap();
            let seed_ms = ms(t);
            assert!(matches!(out, ApplyOutcome::Applied), "seed: {out:?}");

            let t = Instant::now();
            let snap = snapshot_for_subtrees(&store, &s.tx.roots).await.unwrap();
            let snap_ms = ms(t);
            drop(snap);

            let t = Instant::now();
            let out = apply_views(&store, &domain, 1, Hash([2; 32]), Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
                &s.tx.submitters, s.tx.roots.clone(), 0, None, None).await.unwrap();
            let apply_ms = ms(t);
            assert!(matches!(out, ApplyOutcome::Applied), "apply: {out:?}");
            let created = count(&store.inner, "SELECT VALUE id FROM created").await;
            assert!(created >= s.inputs.len(), "only {created} contracts stored");

            println!("| {name}/{} | {} | {} | {seed_ms:.0} | {snap_ms:.0} | {apply_ms:.0} | {:.0} |",
                s.nodes, s.nodes, s.inputs.len(), s.nodes as f64 / (apply_ms / 1e3));
        }
    }

    // A stream of one-create transactions, applied in sequence.
    let n: u64 = std::env::var("ALTCANTON_BENCH_STREAM").ok().map(|s| s.parse().unwrap()).unwrap_or(500);
    let store = fresh(&server, "stream").await;
    let alice = PartyId("party0000".into());
    let t = Instant::now();
    for seq in 0..n {
        let c = Action::Create(Create {
            contract_id: ContractId(format!("stream-{seq:08}")), salt: altcanton_model::Salt([0; 32]),
            created_at: LEDGER_TIME, package: PACKAGE, code_ref: CodeRef::new("bench", "Iou"),
            signatories: NonEmpty::one(alice.clone()), observers: vec![],
            arguments: altcanton_model::fm! {"owner" => altcanton_model::Value::Party(alice.0.clone()),
                "amount" => seq as i64} });
        let out = apply_views(&store, &domain, seq, Hash([3; 32]), Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
            std::slice::from_ref(&alice), vec![c], 0, None, None).await.unwrap();
        assert!(matches!(out, ApplyOutcome::Applied));
    }
    let total = ms(t);
    println!();
    println!("| stream | transactions | total ms | ms per transaction | transactions/s |");
    println!("|---|---:|---:|---:|---:|");
    println!("| one create each | {n} | {total:.0} | {:.2} | {:.0} |", total / n as f64, n as f64 / (total / 1e3));
}
