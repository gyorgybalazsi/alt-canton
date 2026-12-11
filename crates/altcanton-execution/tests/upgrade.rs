//! Running a contract under a build other than its creation build (the smart contract upgrading
//! design, U4 and U5).
//!
//! `token` 1.0.0 is `token.wasm` (`token-lib`'s `Token`, `Transfer`); `token` 1.1.0 is
//! `token_1_1.wasm`, which appends an optional `memo` to `Token`, adds an `Annotate` choice, and
//! tightens the precondition to at most 1,000,000. `Interpreter::with_targets` names the build a
//! module's existing contracts run under, which U6 will fill from the request.
//!
//! Every contract is seeded by hand: `acme` issues, `alice` holds, as in `cross_package.rs`.

use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::testing::{fixture_package, fixture_path};
use altcanton_model::fieldmap::FieldMap;
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{fm, CodeRef, ContractId, PackageId, PartyId, Seed, Value};
use std::sync::Arc;

fn v1_0() -> PackageId { fixture_package("token") }
fn v1_1() -> PackageId { fixture_package("token_1_1") }

/// Both builds of `token`, and `market`, which calls `token` 1.0.0's `Transfer`. Loading both
/// builds runs U3's lineage check, so this also says 1.1.0 is an upgrade of 1.0.0.
fn interp(contracts: InMemoryContracts) -> Interpreter {
    Interpreter::new(vec![
        ("token".into(), fixture_path("token").into()),
        ("token".into(), fixture_path("token_1_1").into()),
        ("market".into(), fixture_path("market").into()),
    ]).unwrap().with_reader(Arc::new(contracts))
}

/// Runs `token`'s existing contracts under `package`, and creates new ones under it: before U6 a
/// create follows `with_packages`, and with two builds loaded and no vetting it is refused.
trait Target { fn running(self, package: PackageId) -> Self; fn creating(self, package: PackageId) -> Self; }
impl Target for Interpreter {
    fn running(self, package: PackageId) -> Self {
        self.with_targets([("token".to_string(), package)].into()).creating(package)
    }
    fn creating(self, package: PackageId) -> Self {
        self.with_packages([("token".to_string(), package)].into())
    }
}

fn party(s: &str) -> Value { Value::Party(s.into()) }

fn alice() -> Vec<PartyId> { vec![PartyId("alice".into())] }

/// A token of `amount`, in 1.0.0's shape: no `memo` field at all.
fn token_1_0(amount: i64) -> FieldMap {
    fm!{"issuer" => party("acme"), "owner" => party("alice"), "amount" => amount}
}

/// A token in 1.1.0's shape.
fn token_1_1(memo: Option<&str>) -> FieldMap {
    let memo = Value::Optional(memo.map(|m| Box::new(Value::Text(m.into()))));
    fm!{"issuer" => party("acme"), "owner" => party("alice"), "amount" => 5i64, "memo" => memo}
}

/// `t0`, created under `package` with `args`.
fn one_token(package: PackageId, args: FieldMap) -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(package, "t0", CodeRef::new("token", "Token"), args, &["acme"], &["alice"]);
    r
}

async fn exercise(i: &Interpreter, choice: &str, arg: FieldMap) -> Result<Transaction, ExErr> {
    i.run_exercise_command(alice(), Seed([4; 32]), "t0", choice, arg).await
}

/// The one create under the root exercise: its package and its arguments.
fn created(tx: &Transaction) -> (PackageId, FieldMap) {
    let Action::Exercise(ex) = &tx.roots[0] else { panic!("expected an exercise root, got {:?}", tx.roots[0]) };
    let [Action::Create(c)] = ex.consequences.as_slice() else { panic!("expected one create, got {:?}", ex.consequences) };
    (c.package, c.arguments.clone())
}

fn none() -> Value { Value::Optional(None) }

/// The acceptance criterion's upgrade: a 1.0.0 contract runs under 1.1.0, its missing `memo` reads
/// as `None`, and 1.1.0's new choice runs on it.
#[tokio::test]
async fn a_1_0_0_token_runs_under_1_1_0_and_its_memo_reads_as_none() {
    let i = interp(one_token(v1_0(), token_1_0(5))).running(v1_1());
    // `Transfer` copies the token with `..t`, so the new token carries the memo 1.1.0 read.
    let tx = exercise(&i, "Transfer", fm!{"to" => party("bob")}).await.unwrap();
    let (package, args) = created(&tx);
    assert_eq!(package, v1_1(), "the body ran 1.1.0, so its create is 1.1.0's");
    assert_eq!(args.0.get("memo"), Some(&none()), "{args:?}");
    assert_eq!(args.0.get("owner"), Some(&party("bob")));

    // A choice 1.0.0 does not have.
    let tx = exercise(&i, "Annotate", fm!{"memo" => Value::Text("paid".into())}).await.unwrap();
    let (_, args) = created(&tx);
    assert_eq!(args.0.get("memo"), Some(&Value::Optional(Some(Box::new(Value::Text("paid".into()))))));
}

/// The control for the test above: without a target the contract runs its creation build, which
/// has no `Annotate`, and `Transfer` makes a 1.0.0 token without a memo.
#[tokio::test]
async fn without_a_target_a_contract_runs_its_creation_build() {
    let i = interp(one_token(v1_0(), token_1_0(5))).creating(v1_0());
    let tx = exercise(&i, "Transfer", fm!{"to" => party("bob")}).await.unwrap();
    let (package, args) = created(&tx);
    assert_eq!(package, v1_0());
    assert_eq!(args.0.get("memo"), None);
    assert!(exercise(&i, "Annotate", fm!{"memo" => Value::Text("paid".into())}).await.is_err());
}

/// The acceptance criterion's fetch under 1.1.0.
#[tokio::test]
async fn a_1_0_0_token_is_fetched_under_1_1_0() {
    let i = interp(one_token(v1_0(), token_1_0(5))).running(v1_1());
    let tx = i.run_commands(alice(), Seed([4; 32]), &[Command::Fetch { target: "t0".into(), interface: None }]).await.unwrap();
    assert!(matches!(&tx.roots[0], Action::Fetch(f) if f.target == ContractId("t0".into())), "{:?}", tx.roots);
}

/// A fetch runs the target's checks too: a 1.0.0 token above 1.1.0's cap is fetched under its
/// creation build and refused under 1.1.0.
#[tokio::test]
async fn a_fetch_under_the_target_runs_the_targets_checks() {
    let fetch = |i: Interpreter| async move {
        i.run_commands(alice(), Seed([4; 32]), &[Command::Fetch { target: "t0".into(), interface: None }]).await
    };
    fetch(interp(one_token(v1_0(), token_1_0(2_000_000)))).await.expect("the creation build fetches it");
    let err = fetch(interp(one_token(v1_0(), token_1_0(2_000_000))).running(v1_1())).await.unwrap_err();
    assert!(matches!(&err, ExErr::Upgrade(m) if m.contains("at most 1,000,000")), "got {err:?}");
}

/// A downgrade drops `memo` when it is `None`.
#[tokio::test]
async fn a_1_1_0_token_whose_memo_is_none_runs_under_1_0_0() {
    let i = interp(one_token(v1_1(), token_1_1(None))).running(v1_0());
    let tx = exercise(&i, "Transfer", fm!{"to" => party("bob")}).await.unwrap();
    let (package, args) = created(&tx);
    assert_eq!(package, v1_0());
    assert_eq!(args.0.get("memo"), None, "1.0.0 has no memo field: {args:?}");
}

/// A downgrade that would drop a value is refused as an upgrade failure, for an exercise and for a
/// fetch alike.
#[tokio::test]
async fn a_1_1_0_token_with_a_memo_does_not_run_under_1_0_0() {
    let i = interp(one_token(v1_1(), token_1_1(Some("paid")))).running(v1_0());
    let err = exercise(&i, "Transfer", fm!{"to" => party("bob")}).await.unwrap_err();
    assert!(matches!(&err, ExErr::Upgrade(m) if m.contains("field memo holds a value")), "got {err:?}");
    let err = i.run_commands(alice(), Seed([4; 32]), &[Command::Fetch { target: "t0".into(), interface: None }]).await.unwrap_err();
    assert!(matches!(&err, ExErr::Upgrade(m) if m.contains("field memo holds a value")), "got {err:?}");
}

/// U5: 1.1.0's precondition caps the amount at 1,000,000, so a 1.0.0 token above it cannot run
/// under 1.1.0, although 1.0.0 runs it.
#[tokio::test]
async fn a_token_whose_precondition_fails_under_the_target_does_not_run() {
    let contracts = || one_token(v1_0(), token_1_0(2_000_000));
    let err = exercise(&interp(contracts()).running(v1_1()),
        "Transfer", fm!{"to" => party("bob")}).await.unwrap_err();
    assert!(matches!(&err, ExErr::Upgrade(m) if m.contains("at most 1,000,000")), "got {err:?}");
    // The control: at 1,000,000 it runs, and under its creation build it runs whatever its amount.
    exercise(&interp(one_token(v1_0(), token_1_0(1_000_000))).running(v1_1()),
        "Transfer", fm!{"to" => party("bob")}).await.unwrap();
    exercise(&interp(contracts()).creating(v1_0()), "Transfer", fm!{"to" => party("bob")}).await.unwrap();
}

/// U5: the stakeholders the target computes must be the recorded ones. A contract recorded with
/// an extra observer is one 1.1.0 gives other observers.
#[tokio::test]
async fn a_token_whose_stakeholders_differ_under_the_target_does_not_run() {
    let mut r = InMemoryContracts::new();
    r.insert(v1_0(), "t0", CodeRef::new("token", "Token"), token_1_0(5), &["acme"], &["alice", "carol"]);
    let err = exercise(&interp(r).running(v1_1()),
        "Transfer", fm!{"to" => party("bob")}).await.unwrap_err();
    assert!(matches!(&err, ExErr::Upgrade(m) if m.contains("observers")), "got {err:?}");

    let mut r = InMemoryContracts::new();
    r.insert(v1_0(), "t0", CodeRef::new("token", "Token"), token_1_0(5), &["acme", "alice"], &["alice"]);
    let err = exercise(&interp(r).running(v1_1()),
        "Transfer", fm!{"to" => party("bob")}).await.unwrap_err();
    assert!(matches!(&err, ExErr::Upgrade(m) if m.contains("signatories")), "got {err:?}");
}

/// A body cannot carry on past an upgrade failure: `market`'s `Resell` exercises `Transfer` on a
/// token that cannot run under the target, and the transaction fails as an upgrade, not as a
/// rejection `Resell`'s body returned. Canton reports it as an interpretation error, which no Daml
/// `try` catches.
#[tokio::test]
async fn an_upgrade_failure_under_a_nested_exercise_aborts_the_transaction() {
    let mut r = one_token(v1_1(), token_1_1(Some("paid")));
    r.insert(fixture_package("market"), "l0", CodeRef::new("market", "Listing"), fm!{"seller" => party("alice")}, &["alice"], &[]);
    let i = interp(r).running(v1_0());
    let err = i.run_exercise_command(alice(), Seed([4; 32]), "l0", "Resell",
        fm!{"token" => Value::ContractId("t0".into()), "transfer" => Value::Record(fm!{"to" => party("bob")}.0)}).await.unwrap_err();
    assert!(matches!(&err, ExErr::Upgrade(m) if m.contains("field memo holds a value")), "got {err:?}");
}

/// A target that is not loaded is missing code, as an unloaded creation build is.
#[tokio::test]
async fn a_target_this_participant_has_not_loaded_is_missing_code() {
    let other = PackageId([9; 32]);
    let i = interp(one_token(v1_0(), token_1_0(5))).running(other);
    let err = exercise(&i, "Transfer", fm!{"to" => party("bob")}).await.unwrap_err();
    assert!(matches!(&err, ExErr::MissingModule(m) if *m == format!("token (package {other})")), "got {err:?}");
}

/// A target of another module is refused as missing code, not run.
#[tokio::test]
async fn a_target_that_serves_another_module_is_refused() {
    let i = interp(one_token(v1_0(), token_1_0(5))).running(fixture_package("market"));
    let err = exercise(&i, "Transfer", fm!{"to" => party("bob")}).await.unwrap_err();
    assert!(matches!(&err, ExErr::MissingModule(m) if m.contains("serves module market")), "got {err:?}");
}

/// Conformance reports an upgrade failure as its own error, which a confirmer turns into
/// `upgrade_validation` rather than `conformance`. The transaction is the one the creation build
/// produced; re-running it with a target it cannot run under fails as an upgrade.
#[tokio::test]
async fn conformance_reports_an_upgrade_failure_as_its_own_error() {
    use altcanton_execution::conformance::{check_conformance, ConformanceError};
    let contracts = || one_token(v1_1(), token_1_1(Some("paid")));
    let tx = exercise(&interp(contracts()).creating(v1_1()), "Transfer", fm!{"to" => party("bob")}).await.unwrap();
    check_conformance(&interp(contracts()).creating(v1_1()), &tx).await.expect("the control conforms");
    let err = check_conformance(&interp(contracts()).running(v1_0()), &tx).await.unwrap_err();
    assert!(matches!(&err, ConformanceError::Upgrade(m) if m.contains("field memo holds a value")), "got {err:?}");
}

/// A transaction run under a target conforms when a confirmer re-runs it under the same target:
/// both reach the same translated argument.
#[tokio::test]
async fn a_transaction_run_under_a_target_conforms_under_the_same_target() {
    use altcanton_execution::conformance::check_conformance;
    let contracts = || one_token(v1_0(), token_1_0(5));
    let tx = exercise(&interp(contracts()).running(v1_1()), "Transfer", fm!{"to" => party("bob")}).await.unwrap();
    check_conformance(&interp(contracts()).running(v1_1()), &tx).await.expect("it conforms under 1.1.0");
}

/// A confirmer's cores share one upgrade cache, as they share one budget, so two tops that reach
/// one contract check it once, as the submitter, running both in one context, does.
#[tokio::test]
async fn the_cores_of_one_envelope_check_a_contract_once() {
    let i = interp(one_token(v1_0(), token_1_0(5))).running(v1_1());
    let fetch = Command::Fetch { target: "t0".into(), interface: None };
    for seed in [5u8, 6] {
        i.run_core(Seed([seed; 32]), &fetch, &alice(), &[]).await.unwrap();
    }
    assert_eq!(i.core_upgrades_checked(), 1);
}
