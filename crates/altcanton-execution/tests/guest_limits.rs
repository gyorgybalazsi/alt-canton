//! The host's determinism and resource guarantees, each driven by a probe choice in
//! `adversarial-guests/probes` that breaks it when the guarantee is missing. Safety
//! report of 2026-11-30, findings 1, 4, 5 and 10.

use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::limits::{FUEL_PER_TRANSACTION, MAX_NODES};
use altcanton_execution::reader::{ContractReader, InMemoryContracts, ReadError, ResolvedContract};
use altcanton_model::fieldmap::{FieldMap, Scalar};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{fm, CodeRef, ContractId, PartyId, Seed};
use std::sync::Arc;

fn interp() -> Interpreter {
    let mut r = InMemoryContracts::new();
    r.insert("c0", CodeRef::new("probes", "Ticker"), fm!{"owner" => "alice", "seq" => 0i64}, &["alice"], &[]);
    Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap()
        .with_reader(Arc::new(r))
}

async fn ex(choice: &str, arg: FieldMap) -> Result<Transaction, ExErr> {
    interp().run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[Command::Exercise {
        target: "c0".into(), code_ref: Some(CodeRef::new("probes", "Ticker")),
        choice: choice.into(), arg }]).await
}

/// The `seq` of the first contract the exercise created.
fn first_seq(t: &Transaction) -> i64 {
    let Action::Exercise(e) = &t.roots[0] else { panic!("not an exercise") };
    let Action::Create(c) = &e.consequences[0] else { panic!("not a create") };
    match c.arguments.0["seq"] { Scalar::Int(i) => i, ref s => panic!("seq is {s:?}") }
}

/// Finding 1. `Clock` stores `SystemTime::now()`. With the real clock two runs made two
/// different transactions; the guest's clock is now frozen at the Unix epoch.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_reading_the_clock_gets_the_same_time_on_every_run() {
    let a = ex("Clock", fm!{}).await.unwrap();
    let b = ex("Clock", fm!{}).await.unwrap();
    assert_eq!(a, b);
    assert_eq!(first_seq(&a), 0, "the guest's clock reads the Unix epoch");
}

/// Finding 1. Rust's std seeds every `HashMap` from `wasi:random`. With the OS-seeded RNG
/// `HashOrder`'s first key took 7 values in 8 runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_hash_map_iterates_in_the_same_order_on_every_run() {
    let first = first_seq(&ex("HashOrder", fm!{}).await.unwrap());
    for _ in 0..7 {
        assert_eq!(first_seq(&ex("HashOrder", fm!{}).await.unwrap()), first);
    }
}

/// Finding 4. A create naming a field the template does not have is refused, by the
/// guest's own decode, before any contract is recorded.
#[tokio::test(flavor = "multi_thread")]
async fn a_create_with_a_field_the_template_lacks_is_rejected() {
    let r = interp().run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[Command::Create {
        code_ref: CodeRef::new("probes", "Ticker"),
        args: fm!{"owner" => "alice", "seq" => 0i64, "junk" => "anything"} }]).await;
    let Err(ExErr::Reject(msg)) = r else { panic!("expected a rejection, got {r:?}") };
    assert!(msg.contains("junk"), "{msg}");
}

/// The control: the same create without the extra field is accepted.
#[tokio::test(flavor = "multi_thread")]
async fn a_create_with_exactly_the_templates_fields_is_accepted() {
    let r = interp().run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[Command::Create {
        code_ref: CodeRef::new("probes", "Ticker"), args: fm!{"owner" => "alice", "seq" => 0i64} }]).await;
    assert!(r.is_ok(), "{r:?}");
}

/// Finding 5. `Burn` creates `n` contracts whose `precond` each spends about half a
/// call's fuel. Every create starts fresh stores, so with fuel per call alone any `n`
/// passed. Thirty of them pass the transaction's budget.
#[tokio::test(flavor = "multi_thread")]
async fn a_transaction_past_its_fuel_budget_traps() {
    let r = ex("Burn", fm!{"n" => 30i64, "k" => 5_000_000i64}).await;
    let Err(ExErr::Trap(e)) = r else { panic!("expected a trap, got {r:?}") };
    let msg = format!("{e:#}");
    assert!(msg.contains(&format!("fuel budget of {FUEL_PER_TRANSACTION}"))
        || msg.contains("all fuel consumed"), "{msg}");
}

/// The control: three of the same creates fit.
#[tokio::test(flavor = "multi_thread")]
async fn a_transaction_within_its_fuel_budget_runs() {
    assert!(ex("Burn", fm!{"n" => 3i64, "k" => 5_000_000i64}).await.is_ok());
}

/// Finding 5. A choice body that creates `MAX_NODES` contracts records one action more
/// than the cap, counting its own exercise.
#[tokio::test(flavor = "multi_thread")]
async fn a_transaction_past_the_node_cap_traps() {
    let r = ex("Fanout", fm!{"n" => i64::from(MAX_NODES)}).await;
    let Err(ExErr::Trap(e)) = r else { panic!("expected a trap, got {r:?}") };
    let msg = format!("{e:#}");
    assert!(msg.contains(&format!("more than {MAX_NODES} actions")), "{msg}");
}

/// What holds today and keeps the deadline a backstop: the exports are synchronous, so
/// a guest cannot block without spending fuel.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_cannot_sleep() {
    let r = ex("Sleep", fm!{"ms" => 5_000i64}).await;
    let Err(ExErr::Trap(e)) = r else { panic!("expected a trap, got {r:?}") };
    assert!(format!("{e:#}").contains("cannot block"), "{e:#}");
}

struct FailingStore;
#[async_trait::async_trait]
impl ContractReader for FailingStore {
    async fn resolve(&self, _: &ContractId) -> Result<ResolvedContract, ReadError> {
        Err(ReadError::Backend("the store is down".into()))
    }
}

/// Finding 10. A store failure under the interpreter is `ExErr::Store`, which
/// conformance maps to `ConformanceError::Store`, which the participant treats as a
/// stopped node. Before, it was a trap, and a trap became a `Conformance` rejection of
/// a view that may have been valid.
#[tokio::test(flavor = "multi_thread")]
async fn a_store_failure_is_reported_as_one_and_not_as_a_trap() {
    let i = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap()
        .with_reader(Arc::new(FailingStore));
    let r = i.run_exercise_command(vec![PartyId("alice".into())], Seed::ZERO, "c0", "Tick", fm!{}).await;
    assert!(matches!(&r, Err(ExErr::Store(m)) if m == "the store is down"), "got {r:?}");
}

/// Finding 5, the nested case. `Dive` burns most of a call's fuel in its own body and
/// then exercises itself one level deeper. Fuel is reserved when a store starts, so the
/// levels on the stack hold the budget between them, and the dive runs out of fuel
/// about ten levels down. Charged only when a store finished, every level got a fresh
/// call's worth and the dive burned about MAX_DEPTH calls' fuel before the first charge.
#[tokio::test(flavor = "multi_thread")]
async fn a_nested_dive_cannot_spend_more_than_the_budget() {
    let r = ex("Dive", fm!{"depth" => 50i64, "k" => 4_000_000i64}).await;
    let Err(ExErr::Trap(e)) = r else { panic!("expected a trap, got {r:?}") };
    let msg = format!("{e:#}");
    assert!(msg.contains(&format!("fuel budget of {FUEL_PER_TRANSACTION}"))
        || msg.contains("all fuel consumed"), "{msg}");
}

/// The control: a shallow dive fits.
#[tokio::test(flavor = "multi_thread")]
async fn a_shallow_dive_runs() {
    assert!(ex("Dive", fm!{"depth" => 3i64, "k" => 4_000_000i64}).await.is_ok());
}

/// A participant re-runs one core per top view. Every `run_core` on one interpreter
/// shares its budget, so an envelope of many tops cannot multiply the budget. Each run
/// here fits alone, and the second does not fit after the first.
#[tokio::test(flavor = "multi_thread")]
async fn the_cores_of_one_envelope_share_one_budget() {
    use altcanton_validation::view::InputContract;
    let inputs = [InputContract { package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId("c0".into()), code_ref: CodeRef::new("probes", "Ticker"),
        signatories: vec![PartyId("alice".into())], observers: vec![],
        arguments: fm!{"owner" => "alice", "seq" => 0i64},
    }];
    let cmd = Command::Exercise { target: "c0".into(), code_ref: None, choice: "Burn".into(),
        arg: fm!{"n" => 10i64, "k" => 5_000_000i64} };
    let fresh = || Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap();
    let alone = fresh().run_core(Seed::ZERO, &cmd, &inputs).await;
    assert!(alone.is_ok(), "one core fits alone: {alone:?}");
    let shared = fresh();
    assert!(shared.run_core(Seed::ZERO, &cmd, &inputs).await.is_ok());
    let second = shared.run_core(Seed::ZERO, &cmd, &inputs).await;
    assert!(matches!(second, Err(ExErr::Trap(_))), "got {second:?}");
}

/// Running past the deadline is wall time, which differs between participants, so it
/// is `ExErr::Store` and never a rejection. A budget started an hour ago is past it.
#[tokio::test(flavor = "multi_thread")]
async fn a_transaction_past_its_deadline_is_no_verdict() {
    use altcanton_execution::builder::PartialTx;
    use altcanton_execution::host::ComponentRegistry;
    use altcanton_execution::interp::{precond, InterpCtx};
    use altcanton_execution::limits::Budget;
    let reg = ComponentRegistry::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap();
    let ctx = InterpCtx::with_budget(Arc::new(reg), Arc::new(InMemoryContracts::new()),
        Arc::new(std::sync::Mutex::new(PartialTx::new(vec![PartyId("alice".into())], Seed::ZERO))),
        Arc::new(Budget::starting_at(std::time::Instant::now() - std::time::Duration::from_secs(3600))));
    let r = precond(&ctx, &CodeRef::new("probes", "Ticker"), &fm!{"owner" => "alice", "seq" => 0i64}).await;
    assert!(matches!(&r, Err(ExErr::Store(m)) if m.contains("deadline")), "got {r:?}");
}
