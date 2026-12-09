//! An integer overflow in a contract fails the transaction, as Daml's `Int` overflow does, rather
//! than wrapping, and it does so whatever the guest's build profile says.
//!
//! `Counter.count` is an `altcanton_contract::Int`, whose operators check in the contract crate's
//! own code. `just build-contracts` builds `counter.wasm` with `overflow-checks` and also
//! `counter_unchecked.wasm` without them, the build a hostile author could ship. Both must trap.

use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use std::sync::Arc;

async fn increment(fixture: &str, count: i64) -> Result<altcanton_model::transaction::Transaction, ExErr> {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package(fixture), "c0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => count}, &["alice"], &[]);
    let interp = Interpreter::new(vec![("counter".into(), format!("tests/fixtures/{fixture}.wasm").into())]).unwrap()
        .with_reader(Arc::new(r));
    interp.run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[Command::Exercise {
        target: "c0".into(), code_ref: Some(CodeRef::new("counter", "Counter")),
        choice: "Increment".into(), arg: fm!{}, interface: None }]).await
}

/// `Increment` computes `count + 1`. At `i64::MAX` a wrapping add gives `i64::MIN`, and `Counter`'s
/// precond, `count >= 0`, then rejects the create. `create` has no error channel, so that
/// rejection is a trap too. The guest's panic handler sends the panic's message to the host, so
/// the assertion names `Int`'s own failure rather than settling for any trap.
fn assert_traps(r: Result<altcanton_model::transaction::Transaction, ExErr>) {
    let Err(ExErr::Trap(e)) = r else { panic!("expected a trap, got {r:?}") };
    let msg = format!("{e:#}");
    assert!(msg.contains("contract aborted: Int overflow: add of 9223372036854775807 and 1"), "{msg}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_overflowing_increment_traps() {
    assert_traps(increment("counter", i64::MAX).await);
}

/// The guarantee `Int` adds: the build without `overflow-checks` traps too. Before `Int`, this
/// build wrapped, and the precond rejected the wrapped value instead.
#[tokio::test(flavor = "multi_thread")]
async fn an_overflowing_increment_traps_without_overflow_checks() {
    assert_traps(increment("counter_unchecked", i64::MAX).await);
}

/// The controls: one below the edge runs, in both builds.
#[tokio::test(flavor = "multi_thread")]
async fn an_increment_below_the_edge_runs() {
    increment("counter", i64::MAX - 1).await.unwrap();
    increment("counter_unchecked", i64::MAX - 1).await.unwrap();
}
