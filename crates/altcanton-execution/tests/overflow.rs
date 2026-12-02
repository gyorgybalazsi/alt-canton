//! An `i64` overflow in a contract fails the transaction, as Daml's `Int` overflow does, rather
//! than wrapping. `just build-contracts` builds every guest with `overflow-checks`.

use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use std::sync::Arc;

async fn increment(count: i64) -> Result<altcanton_model::transaction::Transaction, ExErr> {
    let mut r = InMemoryContracts::new();
    r.insert("c0", CodeRef::new("counter", "Counter"), fm!{"owner" => "alice", "count" => count}, &["alice"], &[]);
    let interp = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Arc::new(r));
    interp.run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[Command::Exercise {
        target: "c0".into(), code_ref: Some(CodeRef::new("counter", "Counter")),
        choice: "Increment".into(), arg: fm!{} }]).await
}

/// `Increment` computes `count + 1`. At `i64::MAX` a release build without the checks wraps to
/// `i64::MIN`, and `Counter`'s precond, `count >= 0`, would then reject the result instead, so
/// the assertion reads the trap's message rather than settling for any failure. The guest's panic handler sends the panic's message
/// to the host's `abort`, which is how the trap names the overflow.
#[tokio::test(flavor = "multi_thread")]
async fn an_overflowing_increment_traps() {
    let r = increment(i64::MAX).await;
    let Err(ExErr::Trap(e)) = r else { panic!("expected a trap, got {r:?}") };
    let msg = format!("{e:#}");
    assert!(msg.contains("contract aborted: attempt to add with overflow"), "{msg}");
}

/// The control: one below the edge runs.
#[tokio::test(flavor = "multi_thread")]
async fn an_increment_below_the_edge_runs() {
    increment(i64::MAX - 1).await.unwrap();
}
