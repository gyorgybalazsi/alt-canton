//! Payloads that cross between packages, translated to the caller's view (#366, the smart
//! contract upgrading design's U4: "from the caller's view of `token`'s types, which U2's schema
//! records, to the running build's, and back for the result").
//!
//! `market` 1.0.0 (`market.wasm`) is compiled against `token` 1.0.0's types, and `market` 1.1.0
//! (`market_1_1.wasm`) against `token` 1.1.0's, whose `Token` gains an optional `memo`. Each mints
//! (`Mint`, a create of `Token`), fetches (`Inspect`, which answers the fetched `Token`) and
//! transfers (`Resell`, a nested exercise of `Transfer`) tokens running under the other `token`
//! build. A guest's payload decoder is strict both ways, so without the translation each call
//! fails on `memo`: as a missing field where the receiving side is 1.1.0's (`token` 1.1.0 for a
//! mint by `market` 1.0.0, `market` 1.1.0 for a fetch from `token` 1.0.0), and as an unknown field
//! where it is 1.0.0's.
//!
//! Contracts are seeded by hand: `acme` issues, `alice` holds, and `alice` sells.

use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::testing::{fixture_package, fixture_path};
use altcanton_model::fieldmap::FieldMap;
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{fm, CodeRef, PackageId, PartyId, Seed, Value};
use std::sync::Arc;

fn token_1_0() -> PackageId { fixture_package("token") }
fn token_1_1() -> PackageId { fixture_package("token_1_1") }
fn market_1_0() -> PackageId { fixture_package("market") }
fn market_1_1() -> PackageId { fixture_package("market_1_1") }

/// Both builds of `token` and of `market`. Loading both builds of a module runs U3's lineage
/// check, so this also says `market` 1.1.0, whose only change is its view of `token`, is an
/// upgrade of 1.0.0, and so keeps the two market sources in step.
fn interp(contracts: InMemoryContracts) -> Interpreter {
    Interpreter::new(vec![
        ("token".into(), fixture_path("token").into()),
        ("token".into(), fixture_path("token_1_1").into()),
        ("market".into(), fixture_path("market").into()),
        ("market".into(), fixture_path("market_1_1").into()),
        // `market`'s `Settle` and `Appraise` name `asset`'s interface, and `token` implements it.
        ("asset".into(), fixture_path("asset").into()),
    ]).unwrap().with_reader(Arc::new(contracts))
}

/// `token`'s existing contracts run under `package`, and its new ones are created under it, as U6
/// will choose one build per module for a transaction.
fn running(i: Interpreter, package: PackageId) -> Interpreter {
    i.with_targets([("token".to_string(), package)].into())
        .with_packages([("token".to_string(), package)].into())
}

fn party(s: &str) -> Value { Value::Party(s.into()) }
fn alice() -> Vec<PartyId> { vec![PartyId("alice".into())] }
fn record(f: FieldMap) -> Value { Value::Record(f.0) }
fn none() -> Value { Value::Optional(None) }
fn some_text(s: &str) -> Value { Value::Optional(Some(Box::new(Value::Text(s.into())))) }

/// A token in 1.0.0's shape, with no `memo` field at all.
fn token_v1_0() -> FieldMap { fm!{"issuer" => party("acme"), "owner" => party("alice"), "amount" => 5i64} }

/// A token in 1.1.0's shape.
fn token_v1_1(memo: Value) -> FieldMap {
    fm!{"issuer" => party("acme"), "owner" => party("alice"), "amount" => 5i64, "memo" => memo}
}

/// Alice's listing `l0` under `market`, and the token `t0` created under `token` with `args`.
fn ledger(market: PackageId, token: PackageId, args: FieldMap) -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(market, "l0", CodeRef::new("market", "Listing"), fm!{"seller" => party("alice")}, &["alice"], &[]);
    r.insert(token, "t0", CodeRef::new("token", "Token"), args, &["acme"], &["alice"]);
    r
}

async fn on_listing(i: &Interpreter, choice: &str, arg: FieldMap) -> Result<Transaction, ExErr> {
    i.run_exercise_command(alice(), Seed([6; 32]), "l0", choice, arg).await
}

/// `Inspect`'s answer: the token as the listing's `market` build read it.
async fn inspect(i: &Interpreter) -> Result<Value, ExErr> {
    let cmd = Command::Exercise { target: "l0".into(), code_ref: None, choice: "Inspect".into(),
        arg: fm!{"token" => Value::ContractId("t0".into())}, interface: None };
    let (_, results) = i.run_core_with_results(Seed([6; 32]), &cmd, &alice(), &[]).await?;
    Ok(results[0].clone().expect("the root exercise has a result"))
}

fn resell() -> FieldMap {
    fm!{"token" => Value::ContractId("t0".into()), "transfer" => record(fm!{"to" => party("bob")})}
}

/// The one create a root exercise made, at any depth: its package and its arguments.
fn created(tx: &Transaction) -> (PackageId, FieldMap) {
    fn walk(a: &Action, out: &mut Vec<(PackageId, FieldMap)>) {
        match a {
            Action::Create(c) => out.push((c.package, c.arguments.clone())),
            Action::Exercise(e) => e.consequences.iter().for_each(|c| walk(c, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    tx.roots.iter().for_each(|a| walk(a, &mut out));
    assert_eq!(out.len(), 1, "expected one create: {out:?}");
    out.pop().unwrap()
}

/// The upgrade, create direction: `market` 1.0.0 mints a token running under 1.1.0, and its
/// 1.0.0-shaped argument gains 1.1.0's `memo` as `None`. Without the translation `token` 1.1.0's
/// strict decoder refuses the argument for its missing `memo`.
#[tokio::test]
async fn market_1_0_mints_a_token_under_token_1_1() {
    let i = running(interp(ledger(market_1_0(), token_1_0(), token_v1_0())), token_1_1());
    let tx = on_listing(&i, "Mint", fm!{"amount" => 3i64}).await.unwrap();
    let (package, args) = created(&tx);
    assert_eq!(package, token_1_1());
    assert_eq!(args, fm!{"issuer" => party("alice"), "owner" => party("alice"), "amount" => 3i64, "memo" => none()});

    // The control: under 1.0.0 the argument crosses as it is.
    let i = running(interp(ledger(market_1_0(), token_1_0(), token_v1_0())), token_1_0());
    let (package, args) = created(&on_listing(&i, "Mint", fm!{"amount" => 3i64}).await.unwrap());
    assert_eq!((package, args), (token_1_0(), fm!{"issuer" => party("alice"), "owner" => party("alice"), "amount" => 3i64}));
}

/// The upgrade, fetch direction: a token running under 1.1.0 reaches `market` 1.0.0 in 1.0.0's
/// shape, its `None` memo dropped, whether it was created under 1.1.0 or created under 1.0.0 and
/// upgraded to run under 1.1.0. A `Some` memo cannot cross, and aborts as an upgrade failure.
#[tokio::test]
async fn market_1_0_fetches_a_token_running_under_token_1_1() {
    let seen = |r: Result<Value, ExErr>| r.unwrap_or_else(|e| panic!("{e:?}"));
    let in_1_0 = record(token_v1_0());
    let i = interp(ledger(market_1_0(), token_1_1(), token_v1_1(none())));
    assert_eq!(seen(inspect(&i).await), in_1_0, "created under 1.1.0, run under its creation build");
    let i = running(interp(ledger(market_1_0(), token_1_0(), token_v1_0())), token_1_1());
    assert_eq!(seen(inspect(&i).await), in_1_0, "created under 1.0.0, run under 1.1.0");

    let i = interp(ledger(market_1_0(), token_1_1(), token_v1_1(some_text("paid"))));
    let err = inspect(&i).await.unwrap_err();
    assert!(matches!(&err, ExErr::Upgrade(m)
        if m.contains("The argument of fetched token#Token cannot cross from token 1.1.0 to market 1.0.0's view of token")
            && m.contains("field memo holds a value and market 1.0.0's view of token has no such field")), "got {err:?}");
}

/// The upgrade, exercise direction: `market` 1.0.0 resells a token running under 1.1.0. Its
/// `Transfer` argument crosses in, the body runs 1.1.0's `Transfer`, which keeps the memo, and the
/// result, a contract id, crosses back.
#[tokio::test]
async fn market_1_0_transfers_a_token_running_under_token_1_1() {
    let i = running(interp(ledger(market_1_0(), token_1_1(), token_v1_1(some_text("paid")))), token_1_1());
    let tx = on_listing(&i, "Resell", resell()).await.unwrap();
    let (package, args) = created(&tx);
    assert_eq!(package, token_1_1());
    assert_eq!(args.0.get("owner"), Some(&party("bob")));
    assert_eq!(args.0.get("memo"), Some(&some_text("paid")), "1.1.0's body saw the whole token");
}

/// The downgrade, create direction: `market` 1.1.0 mints with 1.1.0's `memo`, which it sets to
/// `None`, and a token running under 1.0.0 is created without it.
#[tokio::test]
async fn market_1_1_mints_a_token_under_token_1_0() {
    let i = running(interp(ledger(market_1_1(), token_1_0(), token_v1_0())), token_1_0());
    let (package, args) = created(&on_listing(&i, "Mint", fm!{"amount" => 3i64}).await.unwrap());
    assert_eq!((package, args), (token_1_0(), fm!{"issuer" => party("alice"), "owner" => party("alice"), "amount" => 3i64}));
}

/// The downgrade, fetch direction: a token running under 1.0.0 reaches `market` 1.1.0 with the
/// `memo` its view expects, as `None`. Without the translation `market` 1.1.0's strict decoder
/// refuses it for the missing field.
#[tokio::test]
async fn market_1_1_fetches_a_token_running_under_token_1_0() {
    let i = interp(ledger(market_1_1(), token_1_0(), token_v1_0()));
    assert_eq!(inspect(&i).await.unwrap(), record(token_v1_1(none())));
    let i = running(interp(ledger(market_1_1(), token_1_1(), token_v1_1(none()))), token_1_0());
    assert_eq!(inspect(&i).await.unwrap(), record(token_v1_1(none())), "created under 1.1.0, run under 1.0.0");
}

/// The downgrade, exercise direction: `market` 1.1.0 resells a token running under 1.0.0.
#[tokio::test]
async fn market_1_1_transfers_a_token_running_under_token_1_0() {
    let i = running(interp(ledger(market_1_1(), token_1_0(), token_v1_0())), token_1_0());
    let (package, args) = created(&on_listing(&i, "Resell", resell()).await.unwrap());
    assert_eq!((package, args.0.get("owner")), (token_1_0(), Some(&party("bob"))));
    assert_eq!(args.0.get("memo"), None);
}

/// A caller that was compiled against the running build's version crosses as it is, so nothing
/// it sends is checked against a view: `market` 1.1.0 calling `token` 1.1.0 and `market` 1.0.0
/// calling `token` 1.0.0 behave as before #366, which `cross_package.rs` pins.
#[tokio::test]
async fn a_caller_of_the_running_version_needs_no_translation() {
    let i = running(interp(ledger(market_1_1(), token_1_1(), token_v1_1(some_text("paid")))), token_1_1());
    assert_eq!(inspect(&i).await.unwrap(), record(token_v1_1(some_text("paid"))));
    let (package, _) = created(&on_listing(&i, "Resell", resell()).await.unwrap());
    assert_eq!(package, token_1_1());
}

/// A confirmer re-running the transaction translates as the submitter did, so it conforms; a
/// confirmer that runs `token` under another build re-runs into the upgrade failure, which it
/// reports as `upgrade_validation`.
#[tokio::test]
async fn a_translated_transaction_conforms_and_an_untranslatable_one_is_an_upgrade_failure() {
    use altcanton_execution::conformance::{check_conformance, ConformanceError};
    let contracts = || ledger(market_1_0(), token_1_1(), token_v1_1(some_text("paid")));
    let tx = on_listing(&running(interp(contracts()), token_1_1()), "Resell", resell()).await.unwrap();
    check_conformance(&running(interp(contracts()), token_1_1()), &tx).await.expect("it conforms");

    let contracts = || ledger(market_1_0(), token_1_1(), token_v1_1(none()));
    let cmd = fm!{"token" => Value::ContractId("t0".into())};
    let tx = on_listing(&interp(contracts()), "Inspect", cmd).await.unwrap();
    check_conformance(&interp(contracts()), &tx).await.expect("the control conforms");
    let some = || ledger(market_1_0(), token_1_1(), token_v1_1(some_text("paid")));
    let err = check_conformance(&interp(some()), &tx).await.unwrap_err();
    assert!(matches!(&err, ConformanceError::Upgrade(m) if m.contains("field memo holds a value")), "got {err:?}");
}

/// `probes` records nothing of `counter` in its schema, as a package that names another only from
/// a body (#350). Its `Swallow` exercises a counter's `Increment` (`how` 2) or creates a counter
/// (`how` 3) through the raw payload calls. With no view to translate from, each is refused
/// before it runs, naming the type, and never passed through untranslated: as an upgrade failure,
/// which no body catches, although `Swallow` ignores what its call answers. A fetch is the one
/// call that goes through (`how` 0, which `authorization_as_it_goes.rs` drives), as the payload
/// reaches a caller that cannot decode it.
#[tokio::test]
async fn a_call_into_a_module_the_callers_schema_does_not_record_is_refused() {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("probes"), "t0", CodeRef::new("probes", "Ticker"),
        fm!{"owner" => party("alice"), "seq" => 0i64}, &["alice"], &[]);
    r.insert(fixture_package("counter"), "c0", CodeRef::new("counter", "Counter"),
        fm!{"owner" => party("alice"), "count" => 0i64}, &["alice"], &[]);
    let i = Interpreter::new(vec![
        ("counter".into(), fixture_path("counter").into()),
        ("probes".into(), fixture_path("probes").into()),
    ]).unwrap().with_reader(Arc::new(r));
    let swallow = |how: i64| Command::Exercise { target: "t0".into(), code_ref: None, choice: "Swallow".into(),
        arg: fm!{"other" => Value::ContractId("c0".into()), "how" => how}, interface: None };
    for (how, what, ty) in [(2, "The argument of choice Increment on counter#Counter", "counter:Increment"),
        (3, "The argument of a create of counter#Counter", "counter:Counter")]
    {
        let err = i.run_commands(alice(), Seed::ZERO, &[swallow(how)]).await.unwrap_err();
        assert!(matches!(&err, ExErr::Upgrade(m) if m.contains(what)
            && m.contains(&format!("type {ty} is not in probes 1.0.0's view of counter"))), "how {how}: got {err:?}");
    }
    // The control: the fetch of the same counter goes through.
    i.run_commands(alice(), Seed::ZERO, &[swallow(0)]).await.unwrap();
}

/// A nested exercise's argument crosses in and its result crosses back, where both hold a type the
/// two builds differ on. `Relay` on a listing under one `market` build exercises `Echo` on a
/// listing under the other, each running its creation build (no target is set), handing it a
/// `Token` in the caller's view: the body sees it in its own, and the caller gets the answer in
/// its own. The exercise records the argument in the running build's shape, the one its body saw.
#[tokio::test]
async fn a_nested_exercise_translates_its_argument_in_and_its_result_back() {
    let listings = || {
        let mut r = InMemoryContracts::new();
        r.insert(market_1_0(), "l0", CodeRef::new("market", "Listing"), fm!{"seller" => party("alice")}, &["alice"], &[]);
        r.insert(market_1_1(), "l1", CodeRef::new("market", "Listing"), fm!{"seller" => party("alice")}, &["alice"], &[]);
        r
    };
    let relay = |from: &str, to: &str, token: FieldMap| Command::Exercise { target: from.into(), code_ref: None,
        choice: "Relay".into(), arg: fm!{"listing" => Value::ContractId(to.into()), "token" => record(token)}, interface: None };
    let run = |cmd: Command| async move {
        let i = interp(listings());
        let (root, results) = i.run_core_with_results(Seed([6; 32]), &cmd, &alice(), &[]).await?;
        let Action::Exercise(r) = root else { panic!("expected an exercise root") };
        let [Action::Exercise(echo)] = r.consequences.as_slice() else { panic!("expected one nested exercise") };
        Ok::<_, ExErr>((echo.argument.clone(), results[0].clone().expect("a result")))
    };

    // 1.0.0 to 1.1.0: in, `memo` appears as `None`; back, it is dropped.
    let (echoed, answer) = run(relay("l0", "l1", token_v1_0())).await.unwrap();
    assert_eq!(echoed, fm!{"token" => record(token_v1_1(none()))});
    assert_eq!(answer, record(token_v1_0()));

    // 1.1.0 to 1.0.0: a `None` memo is dropped on the way in and appears again on the way back.
    let (echoed, answer) = run(relay("l1", "l0", token_v1_1(none()))).await.unwrap();
    assert_eq!(echoed, fm!{"token" => record(token_v1_0())});
    assert_eq!(answer, record(token_v1_1(none())));

    // A `Some` memo cannot cross to 1.0.0's view.
    let err = run(relay("l1", "l0", token_v1_1(some_text("paid")))).await.unwrap_err();
    assert!(matches!(&err, ExErr::Upgrade(m)
        if m.contains("The argument of choice Echo on market#Listing cannot cross from market 1.1.0 to market 1.0.0")
            && m.contains("field memo holds a value")), "got {err:?}");
}

/// An update method calls the ledger in its template build's view. `Settle` gives a token through
/// `asset`'s interface, and `token` 1.0.0's `give_to`, which runs the contract under its creation
/// build, creates the new token in 1.0.0's shape; the vetting names 1.1.0 for new tokens, so the
/// argument gains its `memo` on the way in.
#[tokio::test]
async fn an_update_method_creates_in_its_builds_view() {
    let i = interp(ledger(market_1_0(), token_1_0(), token_v1_0())).with_packages([
        ("token".to_string(), token_1_1()), ("asset".to_string(), fixture_package("asset"))].into());
    let tx = i.run_exercise_command(vec![PartyId("alice".into()), PartyId("bob".into())], Seed([6; 32]), "l0", "Settle",
        fm!{"asset" => Value::ContractId("t0".into()), "buyer" => party("bob")}).await.unwrap();
    let (package, args) = created(&tx);
    assert_eq!((package, args), (token_1_1(),
        fm!{"issuer" => party("acme"), "owner" => party("bob"), "amount" => 5i64, "memo" => none()}));
}

/// A party that may not see a contract learns nothing of its shape: the fetch's authorization
/// check comes before the translation, so carol's token, whose `memo` could not cross to
/// `market` 1.0.0's view, fails as an unauthorized fetch, not as an upgrade failure that would
/// say what the token holds.
#[tokio::test]
async fn a_fetch_is_authorized_before_its_payload_crosses() {
    let mut r = InMemoryContracts::new();
    r.insert(market_1_0(), "l0", CodeRef::new("market", "Listing"), fm!{"seller" => party("alice")}, &["alice"], &[]);
    r.insert(token_1_1(), "t0", CodeRef::new("token", "Token"),
        fm!{"issuer" => party("acme"), "owner" => party("carol"), "amount" => 5i64, "memo" => some_text("paid")},
        &["acme"], &["carol"]);
    let err = inspect(&interp(r)).await.unwrap_err();
    assert!(matches!(&err, ExErr::Reject(m) if m.contains("Fetch of t0 is not authorized")), "got {err:?}");
}
