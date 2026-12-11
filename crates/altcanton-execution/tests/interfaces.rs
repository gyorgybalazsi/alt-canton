//! #264, stage I-2: interfaces through the host.
//!
//! `asset` is an interface module (design I1): a view, a pure method `describe`, an update method
//! `give_to`, and the choices `Give` and `Describe`, with no template. `token` and `iou` each
//! declare an instance of it, and `market`'s `Settle` gives any asset through it without naming a
//! template. `iface_probe` is an interface that misbehaves on purpose, and `probes`'s `Ticker`
//! implements it.
//!
//! Every positive test asserts the tree's shape, the interface each exercise records with the
//! interface build, Layer 1's verdict, and that re-interpretation rebuilds the same tree, so a host
//! that ran the choice somewhere else, or recorded the wrong build, fails here.

use altcanton_execution::interp::{Command, ExErr, Interpreter, Through};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::testing::fixture_package;
use altcanton_model::fm;
use altcanton_model::transaction::{Action, InterfaceRef, Transaction};
use altcanton_model::{CodeRef, ContractId, FieldMap, PartyId, Seed, Value};
use altcanton_validation::validate;
use std::sync::Arc;

fn components() -> Vec<(String, std::path::PathBuf)> {
    ["asset", "token", "iou", "market", "probes", "iface_probe"].iter()
        .map(|m| (m.to_string(), format!("tests/fixtures/{m}.wasm").into()))
        .collect()
}

fn p(n: &str) -> PartyId { PartyId(n.into()) }
fn party(n: &str) -> Value { Value::Party(n.into()) }
fn cid(n: &str) -> Value { Value::ContractId(n.into()) }

/// `1#0` a listing alice sells from; `2#0` a token acme issued to alice; `3#0` an IOU alice signs;
/// `4#0` a `Ticker` alice owns, which implements `iface_probe`'s `Probe` and not `asset`'s `Asset`.
fn facts() -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("market"), "1#0", CodeRef::new("market", "Listing"), fm!{"seller" => party("alice")}, &["alice"], &[]);
    r.insert(fixture_package("token"), "2#0", CodeRef::new("token", "Token"),
        fm!{"issuer" => party("acme"), "owner" => party("alice"), "amount" => 7i64}, &["acme"], &["alice"]);
    r.insert(fixture_package("iou"), "3#0", CodeRef::new("iou", "Iou"),
        fm!{"owner" => party("alice"), "amount" => 5i64}, &["alice"], &[]);
    r.insert(fixture_package("probes"), "4#0", CodeRef::new("probes", "Ticker"),
        fm!{"owner" => party("alice"), "seq" => 3i64}, &["alice"], &[]);
    r
}

fn interp() -> Interpreter {
    Interpreter::new(components()).unwrap().with_reader(Arc::new(facts()))
}

fn asset() -> InterfaceRef {
    InterfaceRef { code_ref: CodeRef::new("asset", "Asset"), package: fixture_package("asset") }
}

fn probe() -> InterfaceRef {
    InterfaceRef { code_ref: CodeRef::new("iface_probe", "Probe"), package: fixture_package("iface_probe") }
}

async fn run(submitters: &[&str], cmd: Command) -> Result<Transaction, ExErr> {
    interp().run_commands(submitters.iter().map(|s| p(s)).collect(), Seed::ZERO, &[cmd]).await
}

fn on_listing(choice: &str, arg: FieldMap) -> Command {
    Command::Exercise { target: "1#0".into(), code_ref: None, choice: choice.into(), arg, interface: None }
}

fn through(i: InterfaceRef, target: &str, choice: &str, arg: FieldMap) -> Command {
    Command::Exercise { target: target.into(), code_ref: None, choice: choice.into(), arg, interface: Some(i.into()) }
}

/// The tree is one Layer 1 accepts, and a re-run of its roots builds it again exactly.
async fn holds(tx: &Transaction) {
    validate(tx, &facts()).expect("the fact store never fails")
        .expect("an interface exercise must produce a valid Layer 1 transaction");
    let again = interp().reinterpret(tx).await.expect("the re-run succeeds");
    assert_eq!(&again, tx, "re-interpretation rebuilt another tree");
}

/// `Settle` gives `asset` to bob through the interface, and checks the one `Give` it records.
/// Returns the asset `Give` created.
async fn settle(asset_cid: &str) -> (Transaction, altcanton_model::transaction::Create) {
    let tx = run(&["alice", "bob"], on_listing("Settle", fm!{"asset" => cid(asset_cid), "buyer" => party("bob")}))
        .await.unwrap();
    let Action::Exercise(settle) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert_eq!((settle.choice.as_str(), settle.interface.as_ref()), ("Settle", None));
    let [Action::Exercise(give)] = settle.consequences.as_slice() else {
        panic!("expected Settle to exercise once, got {:?}", settle.consequences)
    };
    assert_eq!(give.choice, "Give");
    assert_eq!(give.target, ContractId(asset_cid.into()));
    // The interface and the build of `asset` that ran the choice, which no template knows.
    assert_eq!(give.interface, Some(asset()));
    assert!(give.consuming, "Give is the interface's consuming choice");
    // The controllers come from the view's owner and the recipient, in the interface's code.
    assert_eq!(give.actors.to_vec(), vec![p("alice"), p("bob")]);
    assert_eq!(give.argument, fm!{"to" => party("bob")});
    // `give_to` is an update method: it adds no exercise of its own, so its create lands
    // directly under `Give`.
    let [Action::Create(created)] = give.consequences.as_slice() else {
        panic!("expected Give to create once, got {:?}", give.consequences)
    };
    let created = created.clone();
    (tx, created)
}

#[tokio::test]
async fn settle_gives_a_token_through_the_interface() {
    let (tx, created) = settle("2#0").await;
    // `token`'s own `give_to` ran: the issuer carries over and still signs.
    assert_eq!(created.code_ref, CodeRef::new("token", "Token"));
    assert_eq!(created.arguments, fm!{"issuer" => party("acme"), "owner" => party("bob"), "amount" => 7i64});
    assert_eq!(created.signatories.to_vec(), vec![p("acme")]);
    holds(&tx).await;
}

/// The same `Settle`, on a template `market` has never heard of: `iou`'s instance answers.
#[tokio::test]
async fn settle_gives_an_iou_through_the_same_interface() {
    let (tx, created) = settle("3#0").await;
    assert_eq!(created.code_ref, CodeRef::new("iou", "Iou"));
    assert_eq!(created.arguments, fm!{"owner" => party("bob"), "amount" => 5i64});
    assert_eq!(created.signatories.to_vec(), vec![p("bob")]);
    holds(&tx).await;
}

/// Daml's `ContractDoesNotImplementInterface`: the listing has no instance of `Asset`, and the
/// refusal comes before any of the interface's code runs.
#[tokio::test]
async fn a_contract_without_the_instance_is_refused() {
    let err = run(&["alice", "bob"], on_listing("Settle", fm!{"asset" => cid("1#0"), "buyer" => party("bob")}))
        .await.unwrap_err();
    let msg = format!("{err:?}");
    assert!(msg.contains("does not implement interface asset:Asset"), "{msg}");
}

/// A controller the interface computes is checked like a template's: alice alone cannot give
/// her token to bob, because `Give` needs the recipient too.
#[tokio::test]
async fn the_interface_controllers_are_checked() {
    let err = run(&["alice"], through(asset(), "2#0", "Give", fm!{"to" => party("bob")})).await.unwrap_err();
    let msg = format!("{err:?}");
    assert!(msg.contains("through interface asset#Asset") && msg.contains("bob"), "{msg}");
}

/// A root command through the interface, nonconsuming, whose body calls the pure method.
#[tokio::test]
async fn a_root_exercise_through_the_interface_records_it() {
    let tx = run(&["alice"], through(asset(), "3#0", "Describe", fm!{})).await.unwrap();
    let Action::Exercise(d) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert_eq!((d.choice.as_str(), d.consuming, d.interface.clone()), ("Describe", false, Some(asset())));
    assert!(d.consequences.is_empty());
    holds(&tx).await;
}

/// I6: a recorded interface build of another module is refused, so a submitter cannot have
/// confirmers run `token`'s code as `asset`'s.
#[tokio::test]
async fn a_recorded_build_of_another_module_is_refused() {
    let wrong = InterfaceRef { code_ref: CodeRef::new("asset", "Asset"), package: fixture_package("token") };
    let err = run(&["alice", "bob"], through(wrong, "2#0", "Give", fm!{"to" => party("bob")})).await.unwrap_err();
    let msg = format!("{err:?}");
    assert!(msg.contains("which serves module token"), "{msg}");
}

/// A build of the right module that declares no such interface is refused too.
#[tokio::test]
async fn an_interface_the_module_does_not_declare_is_refused() {
    let none = InterfaceRef { code_ref: CodeRef::new("asset", "Liability"), package: fixture_package("asset") };
    let err = run(&["alice"], through(none, "2#0", "Describe", fm!{})).await.unwrap_err();
    // The token has no instance of it, which is checked first.
    assert!(format!("{err:?}").contains("does not implement interface asset:Liability"), "{err:?}");
}

/// A changed interface on a recorded exercise changes what a re-run builds, so conformance tells
/// the two apart: dropping it runs the template's choice of that name, which `token` lacks.
#[tokio::test]
async fn a_dropped_interface_does_not_re_run_as_the_same_tree() {
    let tx = run(&["alice"], through(asset(), "2#0", "Describe", fm!{})).await.unwrap();
    let mut tampered = tx.clone();
    let Action::Exercise(d) = &mut tampered.roots[0] else { unreachable!() };
    d.interface = None;
    assert!(interp().reinterpret(&tampered).await.is_err(), "token has no template choice Describe");
}

/// The interface's `Tick` and `probes`'s template choice `Tick` share a name and stay distinct:
/// the one through the interface records it, peeks from its controllers, and runs `poke` in the
/// template's build, whose create lands under it.
#[tokio::test]
async fn an_interface_choice_and_a_template_choice_of_one_name_stay_distinct() {
    let tx = run(&["alice"], through(probe(), "4#0", "Tick", fm!{})).await.unwrap();
    let Action::Exercise(t) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert_eq!(t.interface, Some(probe()));
    let [Action::Create(c)] = t.consequences.as_slice() else { panic!("{:?}", t.consequences) };
    // `poke` makes the next ticker in sequence; the template's `Tick` counts with a global.
    assert_eq!(c.arguments, fm!{"owner" => party("alice"), "seq" => 4i64});
    holds(&tx).await;

    let tx = run(&["alice"], Command::Exercise { target: "4#0".into(), code_ref: None, choice: "Tick".into(),
        arg: fm!{}, interface: None }).await.unwrap();
    let Action::Exercise(t) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert_eq!(t.interface, None);
}

/// I3: whether a method is an update is read from the interface build's schema. `Sneak`'s
/// controllers call the update method `poke` through the pure path and trap.
#[tokio::test]
async fn an_update_method_from_a_party_set_function_traps() {
    let err = run(&["alice"], through(probe(), "4#0", "Sneak", fm!{})).await.unwrap_err();
    assert!(matches!(&err, ExErr::Trap(_)), "{err:?}");
    assert!(format!("{err:?}").contains("poke is an update method"), "{err:?}");
}

/// A pure method runs in `Mode::Pure`: `leak` reaching the ledger time traps.
#[tokio::test]
async fn a_pure_method_that_reaches_the_ledger_traps() {
    let err = run(&["alice"], through(probe(), "4#0", "Leak", fm!{})).await.unwrap_err();
    assert!(matches!(&err, ExErr::Trap(_)), "{err:?}");
    assert!(format!("{err:?}").contains("forbidden in pure/metadata context"), "{err:?}");
}

/// Q9: an interface value is a host handle, and a call may use only the handles issued to it.
/// Alone, `Forge` names a handle nobody was issued.
#[tokio::test]
async fn a_forged_handle_traps() {
    let err = run(&["alice"], through(probe(), "4#0", "Forge", fm!{})).await.unwrap_err();
    assert!(matches!(&err, ExErr::Trap(_)), "{err:?}");
    assert!(format!("{err:?}").contains("was not issued"), "{err:?}");
}

/// After a fetch through the interface, `Forge` names the number after its own `this`. The
/// transaction's table holds two entries by then, but a store's numbers are its own: `this` is
/// 0 in every call, so 1 names nothing `Forge`'s controllers were given.
#[tokio::test]
async fn a_handle_issued_to_another_call_traps() {
    let fetch = Command::Fetch { target: "4#0".into(), interface: Some(probe().into()) };
    let err = interp().run_commands(vec![p("alice")], Seed::ZERO, &[fetch, through(probe(), "4#0", "Forge", fm!{})])
        .await.unwrap_err();
    assert!(matches!(&err, ExErr::Trap(_)), "{err:?}");
    assert!(format!("{err:?}").contains("interface handle 1 was not issued to this call"), "{err:?}");
}

/// The handle numbers a body sees do not depend on what ran before it in the transaction, so a
/// confirmer re-running the exercise as a core of its own sees the numbers the submitter's run
/// saw. `Number` writes `this * 10 + fetched` into a create: 0 and 1, alone or after a fetch.
#[tokio::test]
async fn handle_numbers_do_not_depend_on_the_transaction_around_them() {
    let marked = |tx: &Transaction| {
        let Some(Action::Exercise(n)) = tx.roots.last() else { panic!("expected an exercise last") };
        let [Action::Fetch(_), Action::Create(c)] = n.consequences.as_slice() else { panic!("{:?}", n.consequences) };
        c.arguments.0["seq"].clone()
    };
    let alone = run(&["alice"], through(probe(), "4#0", "Number", fm!{})).await.unwrap();
    assert_eq!(marked(&alone), Value::Int64(1));
    let fetch = Command::Fetch { target: "4#0".into(), interface: Some(probe().into()) };
    let after = interp().run_commands(vec![p("alice")], Seed::ZERO, &[fetch, through(probe(), "4#0", "Number", fm!{})])
        .await.unwrap();
    assert_eq!(marked(&after), Value::Int64(1));
    holds(&after).await;
}

/// An update method adds its actions to the caller's frame, so one that fails after creating
/// aborts the transaction, even when the body catches its error: `Shrug` would otherwise commit
/// `spoil`'s create.
#[tokio::test]
async fn a_failing_update_method_aborts_even_when_caught() {
    let err = run(&["alice"], through(probe(), "4#0", "Shrug", fm!{})).await.unwrap_err();
    assert!(matches!(&err, ExErr::Trap(_)), "{err:?}");
    assert!(format!("{err:?}").contains("update method spoil of interface iface_probe#Probe failed"), "{err:?}");
}

/// An update method has the calling body's authority and nothing more (design §7): `grab`
/// creating a ticker bob signs is refused under alice's `Grab`, and one alice signs commits.
#[tokio::test]
async fn an_update_method_has_only_the_bodys_authority() {
    let tx = run(&["alice"], through(probe(), "4#0", "Grab", fm!{"who" => party("alice")})).await.unwrap();
    holds(&tx).await;
    let err = run(&["alice"], through(probe(), "4#0", "Grab", fm!{"who" => party("bob")})).await.unwrap_err();
    let msg = format!("{err:?}");
    assert!(msg.contains("not authorized") && msg.contains("bob"), "{msg}");
}

/// An interface choice's observers are the interface's, read from the view: `Tick` names the
/// owner and an auditor.
#[tokio::test]
async fn the_interface_choice_observers_are_recorded() {
    let tx = run(&["alice"], through(probe(), "4#0", "Tick", fm!{})).await.unwrap();
    let Action::Exercise(t) = &tx.roots[0] else { panic!("expected an exercise root") };
    let mut obs = t.choice_observers.clone();
    obs.sort();
    assert_eq!(obs, vec![p("alice"), p("auditor")]);
}

/// A template build whose interface module the registry does not load: the exercise fails as a
/// missing module, naming it, rather than running anything.
#[tokio::test]
async fn an_interface_module_not_loaded_fails_as_a_missing_module() {
    let without_asset = Interpreter::new(components().into_iter().filter(|(m, _)| m != "asset").collect())
        .unwrap().with_reader(Arc::new(facts()));
    let err = without_asset.run_commands(vec![p("alice"), p("bob")], Seed::ZERO,
        &[on_listing("Settle", fm!{"asset" => cid("2#0"), "buyer" => party("bob")})]).await.unwrap_err();
    assert!(format!("{err:?}").contains("unknown module: asset"), "{err:?}");
}

/// I7: `fetch_view` records a fetch through the interface, with its build; `fetch_from_interface`
/// records a fetch by template (a named departure: Canton's records the interface).
#[tokio::test]
async fn appraise_fetches_through_the_interface() {
    let tx = run(&["alice"], on_listing("Appraise", fm!{"asset" => cid("2#0")})).await.unwrap();
    let Action::Exercise(a) = &tx.roots[0] else { panic!("expected an exercise root") };
    let [Action::Fetch(by_iface), Action::Fetch(by_tpl)] = a.consequences.as_slice() else {
        panic!("expected two fetches, got {:?}", a.consequences)
    };
    assert_eq!((by_iface.target.clone(), by_iface.interface.clone()), (ContractId("2#0".into()), Some(asset())));
    assert_eq!((by_tpl.target.clone(), by_tpl.interface.clone()), (ContractId("2#0".into()), None));
    holds(&tx).await;

    // The result: the view's amount, and whether the asset is a token, which
    // `fetch_from_interface::<Token, _>` answers `None` for an IOU.
    for (asset, expected) in [("2#0", (7, true)), ("3#0", (5, false))] {
        let cmd = on_listing("Appraise", fm!{"asset" => cid(asset)});
        let (_, results) = interp().run_core_with_results(Seed::ZERO, &cmd, &[p("alice")], &[]).await.unwrap();
        let shown = format!("{:?}", results[0]);
        assert!(shown.contains(&format!("Int64({})", expected.0)) && shown.contains(&format!("Bool({})", expected.1)),
            "{asset}: {shown}");
    }
}

/// A root `Fetch` command through the interface records it, and is refused on a contract
/// without the instance.
#[tokio::test]
async fn a_fetch_command_through_the_interface() {
    let tx = run(&["alice"], Command::Fetch { target: "3#0".into(), interface: Some(asset().into()) }).await.unwrap();
    let Action::Fetch(f) = &tx.roots[0] else { panic!("expected a fetch root") };
    assert_eq!(f.interface, Some(asset()));
    holds(&tx).await;

    let err = run(&["alice"], Command::Fetch { target: "4#0".into(), interface: Some(asset().into()) }).await.unwrap_err();
    assert!(format!("{err:?}").contains("does not implement interface asset:Asset"), "{err:?}");
}

fn input(id: &str, module: &str, name: &str, args: FieldMap, sigs: &[&str], obs: &[&str])
    -> altcanton_validation::view::InputContract
{
    altcanton_validation::view::InputContract {
        salt: altcanton_model::Salt([0; 32]), created_at: 0, package: fixture_package(module),
        contract_id: ContractId(id.into()), code_ref: CodeRef::new(module, name),
        signatories: sigs.iter().map(|s| p(s)).collect(), observers: obs.iter().map(|s| p(s)).collect(),
        arguments: args,
    }
}

/// I6 end to end: `Settle`'s tree, on a token and on an IOU, splits into views, and every view,
/// the one whose core is the `Give` through the interface included, re-runs to the same subtree on a confirmer that holds
/// no contract of its own. The core carries the recorded interface build, so the confirmer runs
/// the build the submitter ran.
#[tokio::test]
async fn every_view_of_a_settlement_conforms() {
    use altcanton_execution::conformance::check_view_conformance;
    use altcanton_validation::view::{ContractIndex, CoreKind, View};
    for given in ["2#0", "3#0"] {
    let (tx, _) = settle(given).await;
    let mut ix = ContractIndex::new();
    ix.insert(input("1#0", "market", "Listing", fm!{"seller" => party("alice")}, &["alice"], &[]));
    ix.insert(input("2#0", "token", "Token",
        fm!{"issuer" => party("acme"), "owner" => party("alice"), "amount" => 7i64}, &["acme"], &["alice"]));
    ix.insert(input("3#0", "iou", "Iou", fm!{"owner" => party("alice"), "amount" => 5i64}, &["alice"], &[]));
    let views = altcanton_validation::decompose::decompose(&tx, &ix).unwrap();
    let bare = Interpreter::new(components()).unwrap();
    let (mut checked, mut through_iface) = (0, 0);
    let mut queue: Vec<&View> = views.iter().collect();
    while let Some(v) = queue.pop() {
        if let CoreKind::Exercise(ex) = &v.core[0].kind && ex.interface == Some(asset()) {
            through_iface += 1;
        }
        check_view_conformance(&bare, v).await.unwrap_or_else(|e| panic!("a view did not conform: {e:?}"));
        checked += 1;
        queue.extend(v.subviews.iter().map(|s| &s.view));
    }
    assert!(checked >= 1, "{given}: no view");
    // With a token, acme is informed of `Give` only, so it gets a view of its own; with an IOU,
    // alice and bob are informed of everything, and `Give` stays inside the one view.
    assert_eq!(through_iface, usize::from(given == "2#0"), "{given}: the Give view's core records the interface");
    }
}

/// A fetch through an interface checks the stakeholder rule before the instance, as a fetch by
/// template does: bob, no stakeholder of alice's listing, is refused as unauthorized and learns
/// nothing of the listing's template.
#[tokio::test]
async fn a_non_stakeholder_fetch_through_an_interface_learns_nothing() {
    let err = run(&["bob"], Command::Fetch { target: "1#0".into(), interface: Some(asset().into()) }).await.unwrap_err();
    let msg = format!("{err:?}");
    assert!(msg.contains("is not authorized") && !msg.contains("Listing"), "{msg}");
}

// #264, stage I-4: a client's command names the interface only.

fn by_client(target: &str, choice: &str, arg: FieldMap) -> Command {
    Command::Exercise { target: target.into(), code_ref: None, choice: choice.into(), arg,
        interface: Some(Through::interface(CodeRef::new("asset", "Asset"))) }
}

/// A client exercises `Give` on a token and on an IOU without naming either template, and
/// without naming the interface's build: the submitter resolves the build as a create's, records
/// it, and the re-run, which copies the recorded build, rebuilds the same tree.
#[tokio::test]
async fn a_client_command_names_the_interface_and_not_its_build() {
    for target in ["2#0", "3#0"] {
        let tx = run(&["alice", "bob"], by_client(target, "Give", fm!{"to" => party("bob")})).await.unwrap();
        let [Action::Exercise(give)] = tx.roots.as_slice() else { panic!("expected one exercise root") };
        assert_eq!((give.choice.as_str(), give.interface.as_ref()), ("Give", Some(&asset())));
        holds(&tx).await;
    }
}

/// The same for a fetch: the resolved build is recorded on the `Fetch`.
#[tokio::test]
async fn a_client_fetch_names_the_interface_and_not_its_build() {
    let fetch = Command::Fetch { target: "2#0".into(), interface: Some(Through::interface(CodeRef::new("asset", "Asset"))) };
    let tx = run(&["alice"], fetch).await.unwrap();
    let [Action::Fetch(f)] = tx.roots.as_slice() else { panic!("expected one fetch root") };
    assert_eq!(f.interface, Some(asset()));
    holds(&tx).await;
}

/// A client's interface command is refused, as a recorded one is, on a contract whose template
/// does not implement the interface, and for an interface the module does not declare.
#[tokio::test]
async fn a_client_command_through_a_wrong_interface_is_refused() {
    let err = run(&["alice", "bob"], by_client("1#0", "Give", fm!{"to" => party("bob")})).await.unwrap_err();
    assert!(format!("{err:?}").contains("does not implement interface asset:Asset"), "{err:?}");
    let nowhere = Command::Exercise { target: "2#0".into(), code_ref: None, choice: "Give".into(),
        arg: fm!{"to" => party("bob")}, interface: Some(Through::interface(CodeRef::new("asset", "Nothing"))) };
    let err = run(&["alice", "bob"], nowhere).await.unwrap_err();
    assert!(format!("{err:?}").contains("does not implement interface asset:Nothing"), "{err:?}");
}
