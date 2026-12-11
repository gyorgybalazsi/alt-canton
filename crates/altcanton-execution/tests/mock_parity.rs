//! The contract boilerplate design's B8: `MockLedger` is a convenience, not the authority. This file
//! runs one set of commands both ways, natively through the mock and as Wasm through the
//! interpreter, and requires the same outcome from each.
//!
//! The scenarios are `token-lib`'s, because a test can name a library crate's Rust types and a
//! component crate's it cannot. They cover each rule the mock claims to apply: a consuming choice
//! that archives and creates, a controller who is not an authorizer, a precondition, and a create
//! whose signatory the submitter is not. One is `ticket-lib`'s: a nonconsuming choice that
//! archives the contract it runs on through `self_id` (#284). One is `disclosure-lib`'s: a choice
//! whose controller comes from its argument, not from the contract (#371).
//!
//! An outcome is what an author would assert on: whether the command committed, the token each
//! created, whether the input survived, and for a refusal, the cause the contract or the rule names.
//! The mock's wording and the interpreter's differ around that cause, so a refusal compares by the
//! phrase each must contain, not by the whole message.

use altcanton_contract::testing::MockLedger;
use altcanton_contract::{exercise_args, create_args, Int, Template};
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::testing::fixture_package;
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{fm, CodeRef, PartyId, Seed, Value};
use std::sync::Arc;
use token_lib::{Token, Transfer};

/// A token as both sides report it: issuer, owner, amount.
type Held = (String, String, i64);

#[derive(Debug, PartialEq)]
enum Outcome {
    Committed { created: Vec<Held>, input_active: bool },
    Refused,
}

/// The token every scenario starts from: acme issued it, alice holds it.
fn seed_token() -> Token { Token { issuer: "acme".into(), owner: "alice".into(), amount: Int::new(7) } }

fn interpreter() -> Interpreter {
    Interpreter::new(vec![("token".into(), "tests/fixtures/token.wasm".into())]).unwrap()
}

fn facts() -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("token"), "2#0", CodeRef::new("token", "Token"),
        fm!{"issuer" => Value::Party("acme".into()), "owner" => Value::Party("alice".into()), "amount" => 7i64},
        &["acme"], &["alice"]);
    r
}

fn creates(tx: &Transaction) -> Vec<Held> {
    fn walk(a: &Action, out: &mut Vec<Held>) {
        match a {
            Action::Create(c) => {
                let party = |k: &str| match &c.arguments.0[k] { Value::Party(p) => p.clone(), v => panic!("{v:?}") };
                let Value::Int64(n) = c.arguments.0["amount"] else { panic!("amount") };
                out.push((party("issuer"), party("owner"), n));
            }
            Action::Exercise(e) => e.consequences.iter().for_each(|c| walk(c, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    tx.roots.iter().for_each(|a| walk(a, &mut out));
    out
}

fn consumed_input(tx: &Transaction) -> bool {
    tx.roots.iter().any(|a| matches!(a, Action::Exercise(e) if e.consuming))
}

fn held(t: Token) -> Held { (t.issuer.0, t.owner.0, t.amount.get()) }

/// Runs `Transfer { to }` on the seed token, submitted by `by`, through the mock.
fn mock_transfer(by: &str, to: &str) -> (Outcome, Option<String>) {
    let l = MockLedger::new();
    let t = l.create_as(&["acme".into()], &seed_token()).unwrap();
    match l.exercise_as(&[by.into()], &t, Transfer { to: to.into() }) {
        Ok(moved) => (Outcome::Committed {
            created: vec![held(l.get::<Token>(&moved).unwrap())],
            input_active: l.is_active(&t),
        }, None),
        Err(e) => (Outcome::Refused, Some(e)),
    }
}

async fn wasm_transfer(by: &str, to: &str) -> (Outcome, Option<String>) {
    let cmd = exercise_args(&Transfer { to: to.into() }, |module, name, choice, fields| Command::Exercise {
        target: "2#0".into(),
        code_ref: Some(CodeRef::new(module, name)),
        choice: choice.into(),
        arg: altcanton_model::FieldMap::from_guest(fields).unwrap(),
        interface: None,
    });
    match interpreter().with_reader(Arc::new(facts()))
        .run_commands(vec![PartyId(by.into())], Seed::ZERO, &[cmd]).await
    {
        Ok(tx) => (Outcome::Committed { created: creates(&tx), input_active: !consumed_input(&tx) }, None),
        Err(e) => (Outcome::Refused, Some(format!("{e:?}"))),
    }
}

fn mock_create(by: &str, tpl: &Token) -> (Outcome, Option<String>) {
    let l = MockLedger::new();
    match l.create_as(&[by.into()], tpl) {
        Ok(c) => (Outcome::Committed { created: vec![held(l.get::<Token>(&c).unwrap())], input_active: true }, None),
        Err(e) => (Outcome::Refused, Some(e)),
    }
}

async fn wasm_create(by: &str, tpl: &Token) -> (Outcome, Option<String>) {
    let cmd = create_args(tpl, |module, name, fields| Command::Create {
        code_ref: CodeRef::new(module, name),
        args: altcanton_model::FieldMap::from_guest(fields).unwrap(),
    });
    match interpreter().run_commands(vec![PartyId(by.into())], Seed::ZERO, &[cmd]).await {
        Ok(tx) => (Outcome::Committed { created: creates(&tx), input_active: true }, None),
        Err(e) => (Outcome::Refused, Some(format!("{e:?}"))),
    }
}

/// Both sides agree on the outcome, and a refusal's message on each side names `cause`.
fn agree(mock: (Outcome, Option<String>), wasm: (Outcome, Option<String>), cause: Option<&str>) -> Outcome {
    assert_eq!(mock.0, wasm.0, "mock {:?} / interpreter {:?}", mock.1, wasm.1);
    if let Some(cause) = cause {
        for (side, msg) in [("mock", &mock.1), ("interpreter", &wasm.1)] {
            let msg = msg.as_deref().unwrap_or_default();
            assert!(msg.contains(cause), "the {side} should name `{cause}`, got: {msg}");
        }
    }
    mock.0
}

#[tokio::test]
async fn the_holder_transfers_alike_both_ways() {
    let out = agree(mock_transfer("alice", "bob"), wasm_transfer("alice", "bob").await, None);
    // The outcome itself, so two sides that agreed on nothing useful cannot pass.
    assert_eq!(out, Outcome::Committed {
        created: vec![("acme".into(), "bob".into(), 7)],
        input_active: false,
    });
}

/// Both sides name the controller that did not authorize, alice, rather than the submitter.
#[tokio::test]
async fn a_stranger_cannot_transfer_either_way() {
    let out = agree(mock_transfer("bob", "bob"), wasm_transfer("bob", "bob").await, Some("alice"));
    assert_eq!(out, Outcome::Refused);
}

#[tokio::test]
async fn the_precondition_refuses_alike_both_ways() {
    let zero = Token { amount: Int::new(0), ..seed_token() };
    let out = agree(mock_create("acme", &zero), wasm_create("acme", &zero).await, Some("amount must be positive"));
    assert_eq!(out, Outcome::Refused);
}

#[tokio::test]
async fn the_holder_cannot_issue_either_way() {
    let out = agree(mock_create("alice", &seed_token()), wasm_create("alice", &seed_token()).await, Some("acme"));
    assert_eq!(out, Outcome::Refused);
}

#[tokio::test]
async fn the_issuer_creates_alike_both_ways() {
    let out = agree(mock_create("acme", &seed_token()), wasm_create("acme", &seed_token()).await, None);
    assert_eq!(out, Outcome::Committed { created: vec![("acme".into(), "alice".into(), 7)], input_active: true });
    // The code ref both sides stored under is the one the type names.
    assert_eq!((Token::MODULE, Token::NAME), ("token", "Token"));
}

/// `ticket`'s `Transfer` is nonconsuming and archives its own cash through `self_id` (#284). Both
/// sides must pay the new owner and leave the old cash archived: the mock because the body's
/// `archive` reached the contract it was exercised on, the interpreter because the nested
/// `Archive` names the exercise's own target.
#[tokio::test]
async fn a_nonconsuming_choice_archives_self_alike_both_ways() {
    use ticket_lib::{Cash, Decimal, Transfer};
    let cash = || Cash { issuer: "bank".into(), owner: "alice".into(), amount: Decimal::from_int(Int::new(3)) };
    let paid = |c: Cash| (c.issuer.0, c.owner.0, 3i64);

    let l = MockLedger::new();
    let t = l.create_as(&["bank".into()], &cash()).unwrap();
    let moved = l.exercise_as(&["alice".into()], &t, Transfer { new_owner: "bob".into() }).unwrap();
    let mock = (Outcome::Committed { created: vec![paid(l.get::<Cash>(&moved).unwrap())], input_active: l.is_active(&t) }, None);

    let facts = || {
        let mut r = InMemoryContracts::new();
        let args = create_args(&cash(), |_, _, fields| altcanton_model::FieldMap::from_guest(fields).unwrap());
        r.insert(fixture_package("ticket"), "2#0", CodeRef::new("ticket", "Cash"), args, &["bank"], &["alice"]);
        r
    };
    let cmd = exercise_args(&Transfer { new_owner: "bob".into() }, |module, name, choice, fields| Command::Exercise {
        target: "2#0".into(),
        code_ref: Some(CodeRef::new(module, name)),
        choice: choice.into(),
        arg: altcanton_model::FieldMap::from_guest(fields).unwrap(),
        interface: None,
    });
    let tx = Interpreter::new(vec![("ticket".into(), "tests/fixtures/ticket.wasm".into())]).unwrap()
        .with_reader(Arc::new(facts()))
        .run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[cmd]).await
        .unwrap();
    // Committed means the consistency and authorization walk accepts it, as on the mock.
    altcanton_validation::validate(&tx, &facts()).expect("the fact store never fails")
        .expect("Transfer archiving its own cash must be a valid transaction");
    let Action::Exercise(e) = &tx.roots[0] else { panic!("expected an exercise root") };
    let [Action::Create(c), Action::Exercise(a)] = e.consequences.as_slice() else {
        panic!("expected a create and an Archive under Transfer, got {:?}", e.consequences)
    };
    let owner = |k: &str| match &c.arguments.0[k] { Value::Party(p) => p.clone(), v => panic!("{v:?}") };
    let archived_self = !e.consuming && a.consuming && a.choice == "Archive" && a.target == e.target;
    let wasm = (Outcome::Committed { created: vec![(owner("issuer"), owner("owner"), 3)], input_active: !archived_self }, None);

    let out = agree(mock, wasm, None);
    assert_eq!(out, Outcome::Committed { created: vec![("bank".into(), "bob".into(), 3)], input_active: false });
}

/// `disclosure`'s `Redeem` names its controller in the argument (#371). acme issues a voucher whose
/// fields name no holder, and `by` redeems it for `holder`. Both sides must read the controller
/// from the argument: the mock through `Choice::controllers(&self, ..)`, the interpreter through
/// the guest's `controllers` export, which receives the argument.
async fn redeem_both_ways(by: &str, holder: &str) -> ((Outcome, Option<String>), (Outcome, Option<String>)) {
    use disclosure_lib::{Private, Redeem, Voucher};
    let voucher = Voucher { issuer: "acme".into(), amount: Int::new(5) };
    // `Private` has no issuer, so the first place of a `Held` is empty on both sides.
    let owned = |p: Private| (String::new(), p.owner.0, p.amount.get());

    let l = MockLedger::new();
    let v = l.create_as(&["acme".into()], &voucher).unwrap();
    let mock = match l.exercise_as(&[by.into()], &v, Redeem { holder: holder.into() }) {
        Ok(p) => (Outcome::Committed { created: vec![owned(l.get::<Private>(&p).unwrap())], input_active: l.is_active(&v) }, None),
        Err(e) => (Outcome::Refused, Some(e)),
    };

    let facts = {
        let mut r = InMemoryContracts::new();
        let args = create_args(&voucher, |_, _, fields| altcanton_model::FieldMap::from_guest(fields).unwrap());
        r.insert(fixture_package("disclosure"), "2#0", CodeRef::new("disclosure", "Voucher"), args, &["acme"], &[]);
        r
    };
    let cmd = exercise_args(&Redeem { holder: holder.into() }, |module, name, choice, fields| Command::Exercise {
        target: "2#0".into(),
        code_ref: Some(CodeRef::new(module, name)),
        choice: choice.into(),
        arg: altcanton_model::FieldMap::from_guest(fields).unwrap(),
        interface: None,
    });
    let wasm = match Interpreter::new(vec![("disclosure".into(), "tests/fixtures/disclosure.wasm".into())]).unwrap()
        .with_reader(Arc::new(facts))
        .run_commands(vec![PartyId(by.into())], Seed::ZERO, &[cmd]).await
    {
        Ok(tx) => {
            let created = match &tx.roots[0] {
                Action::Exercise(e) => e.consequences.iter().map(|a| {
                    let Action::Create(c) = a else { panic!("expected a create, got {a:?}") };
                    let Value::Party(owner) = &c.arguments.0["owner"] else { panic!("owner") };
                    let Value::Int64(n) = c.arguments.0["amount"] else { panic!("amount") };
                    (String::new(), owner.clone(), n)
                }).collect(),
                a => panic!("expected an exercise root, got {a:?}"),
            };
            (Outcome::Committed { created, input_active: !consumed_input(&tx) }, None)
        }
        Err(e) => (Outcome::Refused, Some(format!("{e:?}"))),
    };
    (mock, wasm)
}

#[tokio::test]
async fn the_arguments_controller_redeems_alike_both_ways() {
    let (mock, wasm) = redeem_both_ways("bob", "bob").await;
    let out = agree(mock, wasm, None);
    assert_eq!(out, Outcome::Committed { created: vec![(String::new(), "bob".into(), 5)], input_active: false });
}

/// The issuer signs the voucher, but the argument names bob, so both sides refuse acme and name bob.
/// Each side must refuse the exercise itself, not the `Private` it would create for bob: that
/// create also lacks bob's authority, so a refusal that merely names bob could come from it.
#[tokio::test]
async fn the_issuer_cannot_redeem_for_the_arguments_controller_either_way() {
    let (mock, wasm) = redeem_both_ways("acme", "bob").await;
    let (mock_msg, wasm_msg) = (mock.1.clone().unwrap_or_default(), wasm.1.clone().unwrap_or_default());
    let out = agree(mock, wasm, Some("bob"));
    assert_eq!(out, Outcome::Refused);
    assert!(mock_msg.contains("controller bob not authorized"), "the mock refuses the exercise: {mock_msg}");
    assert!(wasm_msg.contains("Exercise of Redeem"), "the interpreter refuses the exercise: {wasm_msg}");
}

// --- #264: interfaces ----------------------------------------------------------------------
//
// `asset`'s `Give` on the seed token, through `ContractId<dyn Asset>`, both ways. The mock needs
// the token's instance named (`with_instance`); the interpreter reads it from `token`'s schema.
// Where the two still differ is listed on `MockLedger`: its handles are not scoped per call, and
// an update method called from a party-set function, or one that fails after acting, is a
// catchable error there but aborts here. No scenario below reaches those.

fn iface_interpreter() -> Interpreter {
    Interpreter::new(vec![("token".into(), "tests/fixtures/token.wasm".into()),
        ("asset".into(), "tests/fixtures/asset.wasm".into()),
        ("market".into(), "tests/fixtures/market.wasm".into())]).unwrap()
}

/// `Give { to }` on the seed token through the interface, submitted by `by`, through the mock.
/// `with_instance` false leaves the token without its instance, as a template that never
/// implemented `Asset` would be.
fn mock_give(by: &[&str], to: &str, with_instance: bool) -> (Outcome, Option<String>) {
    use altcanton_contract::ContractId;
    use asset_lib::{Asset, Give};
    let l = if with_instance { MockLedger::new().with_instance::<Token, dyn Asset>() } else { MockLedger::new() };
    let t = l.create_as(&["acme".into()], &seed_token()).unwrap();
    let asset: ContractId<dyn Asset> = t.clone().coerce();
    let by: Vec<_> = by.iter().map(|p| (*p).into()).collect();
    match l.exercise_interface_as(&by, &asset, Give { to: to.into() }) {
        Ok(moved) => (Outcome::Committed {
            created: vec![held(l.get::<Token>(&moved.coerce()).unwrap())],
            input_active: l.is_active(&t),
        }, None),
        Err(e) => (Outcome::Refused, Some(e)),
    }
}

async fn wasm_give(by: &[&str], to: &str, with_instance: bool) -> (Outcome, Option<String>) {
    let interface = Some(altcanton_model::transaction::InterfaceRef {
        code_ref: CodeRef::new("asset", "Asset"), package: fixture_package("asset") });
    // A listing stands in for a template without the instance: its build declares none.
    let (target, facts) = if with_instance { ("2#0", facts()) } else {
        let mut r = facts();
        r.insert(fixture_package("market"), "1#0", CodeRef::new("market", "Listing"),
            fm!{"seller" => Value::Party("acme".into())}, &["acme"], &[]);
        ("1#0", r)
    };
    let cmd = Command::Exercise { target: target.into(), code_ref: None, choice: "Give".into(),
        arg: fm!{"to" => Value::Party(to.into())}, interface: interface.map(Into::into) };
    match iface_interpreter().with_reader(Arc::new(facts))
        .run_commands(by.iter().map(|p| PartyId((*p).into())).collect(), Seed::ZERO, &[cmd]).await
    {
        Ok(tx) => (Outcome::Committed { created: creates(&tx), input_active: !consumed_input(&tx) }, None),
        Err(e) => (Outcome::Refused, Some(format!("{e:?}"))),
    }
}

#[tokio::test]
async fn an_asset_is_given_through_the_interface_alike_both_ways() {
    let out = agree(mock_give(&["alice", "bob"], "bob", true), wasm_give(&["alice", "bob"], "bob", true).await, None);
    assert_eq!(out, Outcome::Committed { created: vec![("acme".into(), "bob".into(), 7)], input_active: false });
}

/// `Give`'s controllers are the view's owner and the recipient, so the owner alone is refused,
/// naming the recipient, on both sides.
#[tokio::test]
async fn the_interface_controllers_refuse_alike_both_ways() {
    let out = agree(mock_give(&["alice"], "bob", true), wasm_give(&["alice"], "bob", true).await, Some("bob"));
    assert_eq!(out, Outcome::Refused);
}

/// A contract whose template has no instance of the interface is refused on both sides.
#[tokio::test]
async fn a_contract_without_the_instance_is_refused_alike_both_ways() {
    let out = agree(mock_give(&["alice", "bob"], "bob", false), wasm_give(&["acme", "bob"], "bob", false).await,
        Some("does not implement interface asset:Asset"));
    assert_eq!(out, Outcome::Refused);
}
