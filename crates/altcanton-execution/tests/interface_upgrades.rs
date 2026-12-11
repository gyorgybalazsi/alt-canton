//! #264, stage I-3: Daml's `requires` through the host (design I10), the registry's load-time
//! instance check (I9, issue #431), and the interface build a recorded action may name (I1,
//! issue #432).
//!
//! `iface_probe`'s `Badge` requires its `Probe`, and `probes`'s `Ticker` implements both.
//! `Narrow`, a `Badge` choice, reaches the contract as a `Probe` through `to_required`, in its
//! controllers and in its body; `Widen`, a `Probe` choice, casts back with `from_requiring` and,
//! by the raw import, to `asset:Asset`, which `Ticker` does not implement.

use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::testing::fixture_package;
use altcanton_model::fm;
use altcanton_model::transaction::{Action, InterfaceRef, Transaction};
use altcanton_model::{CodeRef, FieldMap, PackageId, PartyId, Seed, Value};
use altcanton_validation::validate;
use std::collections::BTreeMap;
use std::sync::Arc;

const FIXTURES: &str = "tests/fixtures";

fn components() -> Vec<(String, std::path::PathBuf)> {
    ["asset", "token", "iou", "probes", "iface_probe"].iter()
        .map(|m| (m.to_string(), format!("{FIXTURES}/{m}.wasm").into()))
        .collect()
}

fn p(n: &str) -> PartyId { PartyId(n.into()) }
fn party(n: &str) -> Value { Value::Party(n.into()) }

/// `3#0` an IOU alice signs, an `Asset`; `4#0` a `Ticker` alice owns, a `Probe` and a `Badge`.
fn facts() -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("iou"), "3#0", CodeRef::new("iou", "Iou"),
        fm!{"owner" => party("alice"), "amount" => 5i64}, &["alice"], &[]);
    r.insert(fixture_package("probes"), "4#0", CodeRef::new("probes", "Ticker"),
        fm!{"owner" => party("alice"), "seq" => 3i64}, &["alice"], &[]);
    r
}

fn interp() -> Interpreter {
    Interpreter::new(components()).unwrap().with_reader(Arc::new(facts()))
}

fn iface(module: &str, name: &str, package: PackageId) -> InterfaceRef {
    InterfaceRef { code_ref: CodeRef::new(module, name), package }
}

fn through(i: InterfaceRef, target: &str, choice: &str, arg: FieldMap) -> Command {
    Command::Exercise { target: target.into(), code_ref: None, choice: choice.into(), arg, interface: Some(i.into()) }
}

async fn holds(tx: &Transaction) {
    validate(tx, &facts()).expect("the fact store never fails")
        .expect("an interface exercise must produce a valid Layer 1 transaction");
    let again = interp().reinterpret(tx).await.expect("the re-run succeeds");
    assert_eq!(&again, tx, "re-interpretation rebuilt another tree");
}

/// I10: `Narrow`'s controllers read the owner through `to_required::<dyn Probe>()`, in a
/// party-set function, and its body calls `Probe`'s update method `poke` through the same cast,
/// which creates the next `Ticker` in the body's frame. The exercise records `Badge`.
#[tokio::test]
async fn a_cast_to_a_required_interface_reaches_its_view_and_its_update_method() {
    let badge = iface("iface_probe", "Badge", fixture_package("iface_probe"));
    let tx = interp().run_commands(vec![p("alice")], Seed::ZERO, &[through(badge.clone(), "4#0", "Narrow", fm!{})])
        .await.unwrap();
    let Action::Exercise(e) = &tx.roots[0] else { panic!("expected an exercise root") };
    assert_eq!((e.choice.clone(), e.interface.clone()), ("Narrow".to_string(), Some(badge)));
    assert_eq!(e.actors.iter().cloned().collect::<Vec<_>>(), vec![p("alice")]);
    let [Action::Create(c)] = e.consequences.as_slice() else { panic!("poke creates one Ticker: {:?}", e.consequences) };
    assert_eq!(c.code_ref, CodeRef::new("probes", "Ticker"));
    assert_eq!(c.arguments.0.get("seq"), Some(&Value::Int64(4)));
    holds(&tx).await;
}

/// I10 both ways: `from_requiring::<dyn Badge>()` answers the contract as a `Badge`, whose method
/// then runs; a cast to `asset:Asset`, which `Ticker` does not implement, answers `none`.
#[tokio::test]
async fn a_cast_answers_only_for_an_interface_the_template_implements() {
    let cmd = through(iface("iface_probe", "Probe", fixture_package("iface_probe")), "4#0", "Widen", fm!{});
    let (_, results) = interp().run_core_with_results(Seed::ZERO, &cmd, &[p("alice")], &[]).await.unwrap();
    let text = |s: &str| Value::Text(s.into());
    assert_eq!(results[0], Some(Value::List(vec![text("true"), text("false"), text("TICKER 3")])));
}

/// #431: the registry refuses at load a template build whose instance disagrees with a loaded
/// build of its interface module. Here `asset`'s method `describe` is renamed at equal length,
/// so `token`'s instance, compiled against `describe`, no longer matches. The renamed `asset`
/// loads on its own, so the refusal is the instance check's.
#[test]
fn a_template_build_compiled_against_another_interface_is_refused_at_load() {
    let renamed = patched("asset", "renamed", &[(b"describe", b"descrabe")]);
    ComponentRegistry::new(vec![("asset".into(), renamed.clone())]).expect("the renamed interface loads alone");
    let e = ComponentRegistry::new(vec![("asset".into(), renamed.clone()),
        ("token".into(), format!("{FIXTURES}/token.wasm").into())]).map(|_| ()).unwrap_err();
    std::fs::remove_file(renamed).unwrap();
    let msg = format!("{e:#}");
    assert!(msg.contains("cannot load beside interface build") && msg.contains("method list"), "{msg}");
}

/// #432: with vettings, an action through an interface must record the interface build the
/// submitting participant's vettings resolve to, as a create's build must. A second loaded build
/// of `asset` (1.0.1, equal interfaces, so a lineage) is refused when the vettings name 1.0.0,
/// and runs when they name it; without vettings the recorded build runs as before.
#[tokio::test]
async fn a_recorded_interface_build_other_than_the_vetted_one_is_refused() {
    // The component's version (guest!'s) and its types' (asset-lib's module!) are two strings.
    let later = patched("asset", "later", &[(b"asset1.0.0", b"asset1.0.1"), (b"\x0d\0\0\x001.0.0", b"\x0d\0\0\x001.0.1")]);
    let later_package = PackageId::of_bytes(&std::fs::read(&later).unwrap());
    let mut comps = components();
    comps.push(("asset".into(), later.clone()));
    let with = |vetted: Option<PackageId>| {
        let i = Interpreter::new(comps.clone()).unwrap();
        match vetted { Some(pkg) => i.with_packages(BTreeMap::from([("asset".to_string(), pkg)])), None => i }
    };
    let describe = |pkg: PackageId| through(iface("asset", "Asset", pkg), "3#0", "Describe", fm!{});
    let run = |i: Interpreter, cmd: Command| async move {
        i.with_reader(Arc::new(facts())).run_commands(vec![p("alice")], Seed::ZERO, &[cmd]).await
    };

    let err = run(with(Some(fixture_package("asset"))), describe(later_package)).await.unwrap_err();
    assert!(matches!(&err, ExErr::Reject(m) if m.contains("vettings resolve the module to")), "{err:?}");
    run(with(Some(later_package)), describe(later_package)).await.expect("the build the vettings name runs");
    run(with(Some(fixture_package("asset"))), describe(fixture_package("asset"))).await
        .expect("the build the vettings name runs");
    run(with(None), describe(later_package)).await.expect("without vettings the recorded build runs");
    std::fs::remove_file(later).unwrap();
}

/// A copy of fixture `module` with each byte string replaced at equal length, in a temporary file.
fn patched(module: &str, tag: &str, edits: &[(&[u8], &[u8])]) -> std::path::PathBuf {
    let mut bytes = std::fs::read(format!("{FIXTURES}/{module}.wasm")).unwrap();
    for (from, to) in edits {
        assert_eq!(from.len(), to.len());
        let at: Vec<usize> = bytes.windows(from.len()).enumerate().filter(|(_, w)| w == from).map(|(i, _)| i).collect();
        assert!(!at.is_empty(), "{} is not in {module}.wasm", String::from_utf8_lossy(from));
        for i in at { bytes[i..i + to.len()].copy_from_slice(to); }
    }
    let path = std::env::temp_dir().join(format!("altcanton-{module}-{tag}-{}.wasm", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path
}
