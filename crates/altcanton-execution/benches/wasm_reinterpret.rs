//! The cost of running contracts, on the submitter and in §9's check 3 (issue #274):
//! `cargo bench -p altcanton-execution --bench wasm_reinterpret`.
//!
//! The CPU benches in `altcanton-validation` leave the Wasm out, because it measures the
//! contracts rather than the ledger model. This measures it with the committed fixtures, so
//! the numbers are what a real guest costs, and prints two Markdown tables:
//!
//! - **Batches of `counter` increments.** One transaction of `n` root `Increment` commands,
//!   each an exercise and a create, so `2n` nodes and `n` views. It times the submitter's
//!   interpretation and a recipient's check 3 once per top, which is what a participant
//!   hosting every informee runs. Each view here is a top of its own.
//! - **One `market` order on a book of `k` orders.** The book crosses the Wasm boundary as one
//!   nested value, twice (the target's arguments in, the new book out), so this shows how the
//!   payload's size moves one call's cost, and where the per-transaction fuel refuses it.
//!
//! Each time is the median of five runs, after one warm-up run that fills the compilation
//! cache. A node builds one `Interpreter` per envelope, because its fuel and node budget is the
//! envelope's, so every run here builds a fresh one and the times include that; the first
//! line printed says what building one costs alone.

use altcanton_execution::conformance::check_view_conformance;
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::testing::fixture_package;
use altcanton_model::{fm, CodeRef, PartyId, Seed, Value};
use altcanton_validation::decompose::decompose;
use altcanton_validation::view::{ContractIndex, InputContract, View};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn all_views(roots: &[View]) -> Vec<&View> {
    fn push<'a>(v: &'a View, out: &mut Vec<&'a View>) {
        out.push(v);
        for s in &v.subviews { push(&s.view, out); }
    }
    let mut out = Vec::new();
    for v in roots { push(v, &mut out); }
    out
}

/// The median of five runs of `f`, in milliseconds, after one warm-up.
async fn median<F, Fut>(mut f: F) -> f64
where F: FnMut() -> Fut, Fut: std::future::Future<Output = ()> {
    f().await;
    let mut t = Vec::new();
    for _ in 0..5 {
        let s = Instant::now();
        f().await;
        t.push(s.elapsed().as_secs_f64() * 1e3);
    }
    t.sort_by(|a, b| a.total_cmp(b));
    t[2]
}

fn counter_input(i: usize) -> InputContract {
    InputContract { contract_id: altcanton_model::ContractId(format!("c{i}")),
        salt: altcanton_model::Salt([0; 32]), created_at: 0, package: fixture_package("counter"),
        code_ref: CodeRef::new("counter", "Counter"), signatories: vec![p("alice")], observers: vec![],
        arguments: fm!{"owner" => Value::Party("alice".into()), "count" => i as i64} }
}

async fn counters() {
    println!("| increments | nodes | views | interpret ms | check 3, every top ms | check 3 per view ms |");
    println!("|---:|---:|---:|---:|---:|---:|");
    let base = || Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();
    // `MAX_NODES` caps a guest-built transaction at 1,000 actions, so 499 increments is the most.
    for n in [1usize, 10, 100, 499] {
        let mut own = InMemoryContracts::new();
        let mut index = ContractIndex::new();
        for i in 0..n {
            let c = counter_input(i);
            own.insert(c.package, &c.contract_id.0, c.code_ref.clone(), c.arguments.clone(), &["alice"], &[]);
            index.insert(c);
        }
        let own = Arc::new(own);
        let interp = || base().with_reader(own.clone());
        let commands: Vec<Command> = (0..n).map(|i| Command::Exercise { target: format!("c{i}"),
            code_ref: None, choice: "Increment".into(), arg: fm!{}, interface: None }).collect();
        let interpret = median(|| async {
            interp().run_commands(vec![p("alice")], Seed([7; 32]), &commands).await.unwrap();
        }).await;
        let tx = interp().run_commands(vec![p("alice")], Seed([7; 32]), &commands).await.unwrap();
        let views = decompose(&tx, &index).unwrap();
        let every = all_views(&views);
        // The recipient's interpreter reads only the views' inputs (`check_view_conformance`).
        let check = median(|| async {
            let recipient = base();
            // Once per top, as a recipient runs it: a top's check re-runs its whole subtree.
            for v in &views { check_view_conformance(&recipient, v).await.unwrap(); }
        }).await;
        println!("| {n} | {} | {} | {interpret:.2} | {check:.2} | {:.3} |",
            tx.preorder_nodes().len(), every.len(), check / every.len() as f64);
    }
}

fn order(i: usize) -> Value {
    Value::Record(BTreeMap::from([
        ("trader".to_string(), Value::Party(format!("trader{}", i % 50))),
        ("side".to_string(), Value::Enum(if i.is_multiple_of(2) { "Buy" } else { "Sell" }.into())),
        ("price".to_string(), Value::Variant("Limit".into(), Box::new(Value::Int64(90 + (i % 20) as i64)))),
        ("quantity".to_string(), Value::Int64(1 + (i % 9) as i64)),
    ]))
}

async fn order_books() {
    println!();
    println!("| book orders | interpret Place ms | check 3 ms |");
    println!("|---:|---:|---:|");
    let base = || Interpreter::new(vec![("market".into(), "tests/fixtures/market.wasm".into())]).unwrap();
    let code_ref = CodeRef::new("market", "OrderBook");
    for k in [10usize, 100, 1_000, 2_000, 5_000, 10_000] {
        let args = fm!{"operator" => Value::Party("olga".into()),
            "orders" => Value::List((0..k).map(order).collect())};
        let mut own = InMemoryContracts::new();
        own.insert(fixture_package("market"), "book", code_ref.clone(), args.clone(), &["olga"], &[]);
        let mut index = ContractIndex::new();
        index.insert(InputContract { contract_id: altcanton_model::ContractId("book".into()),
            salt: altcanton_model::Salt([0; 32]), created_at: 0, package: fixture_package("market"),
            code_ref: code_ref.clone(), signatories: vec![p("olga")], observers: vec![], arguments: args });
        let own = Arc::new(own);
        let interp = || base().with_reader(own.clone());
        let cmd = [Command::Exercise { target: "book".into(), code_ref: None, choice: "Place".into(),
            arg: fm!{"order" => order(k)}, interface: None }];
        // A book past some size cannot be updated at all: the call spends its fuel copying it.
        if let Err(e) = interp().run_commands(vec![p("olga")], Seed([7; 32]), &cmd).await {
            let e = format!("{e:?}");
            let why = if e.contains("fuel") { "out of fuel" } else { e.lines().next().unwrap_or("") };
            println!("| {k} | refused: {why} | |");
            continue;
        }
        let interpret = median(|| async {
            interp().run_commands(vec![p("olga")], Seed([7; 32]), &cmd).await.unwrap();
        }).await;
        let tx = interp().run_commands(vec![p("olga")], Seed([7; 32]), &cmd).await.unwrap();
        let views = decompose(&tx, &index).unwrap();
        let check = median(|| async {
            let recipient = base();
            for v in &views { check_view_conformance(&recipient, v).await.unwrap(); }
        }).await;
        println!("| {k} | {interpret:.2} | {check:.2} |");
    }
}

#[tokio::main]
async fn main() {
    let build = median(|| async {
        Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();
    }).await;
    println!("Building an interpreter over one cached component: {build:.2} ms");
    println!();
    counters().await;
    order_books().await;
}
