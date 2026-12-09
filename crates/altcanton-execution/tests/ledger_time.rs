//! The ledger time design, T2: a guest reads the ledger time its transaction was given,
//! and enforces a deadline against it, through `probes#Ticker.Stamp`.

use altcanton_execution::testing::fixture_package;
use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::fieldmap::FieldMap;
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::value::Value;
use altcanton_model::{fm, CodeRef, PartyId, Seed};
use std::sync::Arc;

/// A ledger time of no zero byte and far from the epoch, so a time dropped on the way to
/// the guest cannot read back as this one.
const T: i64 = 1_764_000_123_456_789;

/// The latest storable time, `Timestamp::MAX`: a deadline nothing reaches.
const NEVER: i64 = 8_210_266_876_799_999_999;

fn interp() -> Interpreter {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("probes"), "c0", CodeRef::new("probes", "Ticker"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "seq" => 0i64}, &["alice"], &[]);
    Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap()
        .with_reader(Arc::new(r))
}

async fn stamp(interp: Interpreter, deadline: i64) -> Result<Transaction, ExErr> {
    let arg: FieldMap = fm!{"deadline" => deadline};
    interp.run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[Command::Exercise {
        target: "c0".into(), code_ref: Some(CodeRef::new("probes", "Ticker")),
        choice: "Stamp".into(), arg, interface: None }]).await
}

/// The `seq` of the one contract the exercise created.
fn created_seq(tx: &Transaction) -> Value {
    let Action::Exercise(ex) = &tx.roots[0] else { panic!("a root exercise, got {:?}", tx.roots[0]) };
    let Action::Create(c) = &ex.consequences[0] else { panic!("a create, got {:?}", ex.consequences[0]) };
    c.arguments.0["seq"].clone()
}

/// The guest reads exactly the time the interpreter was given.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_reads_the_ledger_time_its_transaction_was_given() {
    let tx = stamp(interp().with_ledger_time(T), NEVER).await.unwrap();
    assert_eq!(created_seq(&tx), Value::Int64(T));
}

/// `require_before` is strict: a deadline one microsecond after the ledger time passes,
/// and a deadline at it refuses, naming the deadline.
#[tokio::test(flavor = "multi_thread")]
async fn a_deadline_at_the_ledger_time_has_passed() {
    assert!(stamp(interp().with_ledger_time(T), T + 1).await.is_ok());
    let r = stamp(interp().with_ledger_time(T), T).await;
    let Err(ExErr::Reject(msg)) = r else { panic!("expected a rejection, got {r:?}") };
    assert!(msg.contains("deadline") && msg.contains(&T.to_string()), "{msg}");
}

/// An interpreter given no time traps the guest that asks, rather than answering zero.
#[tokio::test(flavor = "multi_thread")]
async fn a_transaction_with_no_ledger_time_traps_the_guest_that_reads_it() {
    let r = stamp(interp(), NEVER).await;
    let Err(ExErr::Trap(e)) = r else { panic!("expected a trap, got {r:?}") };
    assert!(format!("{e:#}").contains("no ledger time"), "{e:#}");
}
