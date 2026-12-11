//! Code identity, C1 and C2: a create records the package its component was
//! loaded from, the contract id is derived under it, and a view that claims
//! another package does not conform.

use altcanton_execution::conformance::{check_view_conformance, ConformanceError};
use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_model::fieldmap::canonical_bytes;
use altcanton_model::transaction::Action;
use altcanton_model::{derive_contract_id, derive_node_seed, fm, CodeRef, PackageId, PartyId, Seed};
use altcanton_validation::decompose::decompose;
use altcanton_validation::view::{ContractIndex, CoreKind};

const COUNTER: &str = "tests/fixtures/counter.wasm";

fn counter_package() -> PackageId {
    PackageId::of_bytes(&std::fs::read(COUNTER).unwrap())
}

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), COUNTER.into())]).unwrap()
}

async fn create_counter() -> altcanton_model::transaction::Transaction {
    interp().run_commands(vec![PartyId("alice".into())], Seed([3u8; 32]), &[Command::Create {
        code_ref: CodeRef::new("counter", "Counter"), args: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64},
    }]).await.unwrap()
}

#[test]
fn the_registry_names_each_module_by_the_hash_of_its_file() {
    let registry = ComponentRegistry::new(vec![("counter".into(), COUNTER.into())]).unwrap();
    assert_eq!(registry.package_of("counter"), Some(counter_package()));
    assert_eq!(registry.package_of("token"), None);
}

#[tokio::test]
async fn a_create_records_its_components_package_and_its_id_derives_under_it() {
    let tx = create_counter().await;
    let Action::Create(c) = &tx.roots[0] else { panic!("expected a create") };
    assert_eq!(c.package, counter_package());
    let expected = derive_contract_id(&altcanton_model::derive_salt(&derive_node_seed(&Seed([3u8; 32]), 0)), 0, &counter_package(),
        &c.code_ref, &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
    assert_eq!(c.contract_id, expected);
}

/// A recipient whose build of `counter` differs from the submitter's produces a
/// create under its own package, and so a different subtree.
#[tokio::test]
async fn a_view_that_claims_another_package_does_not_conform() {
    let tx = create_counter().await;
    let mut views = decompose(&tx, &ContractIndex::new()).unwrap();
    check_view_conformance(&interp(), &views[0]).await.expect("the honest view conforms");
    let CoreKind::Create(c) = &mut views[0].core[0].kind else { panic!("expected a create") };
    c.package = PackageId([8; 32]);
    let err = check_view_conformance(&interp(), &views[0]).await.unwrap_err();
    assert!(matches!(err, ConformanceError::ViewNonconformant { .. }), "got {err:?}");
}

/// C3. A component names its own module through the `module()` export, and the
/// registry refuses one configured under another name. Before, the configuration
/// alone named it, so `counter.wasm` listed as `token` served every `token` call.
#[test]
fn a_component_configured_under_another_modules_name_is_refused() {
    let err = ComponentRegistry::new(vec![("token".into(), COUNTER.into())]).err()
        .expect("counter.wasm listed as token must be refused");
    let msg = format!("{err:#}");
    assert!(msg.contains("configured as module token") && msg.contains("serves module counter"), "{msg}");
}

/// The same bytes under two module names would give one package two modules, and the
/// registry is keyed by package.
#[test]
fn one_component_under_two_names_is_refused() {
    let err = ComponentRegistry::new(vec![("counter".into(), COUNTER.into()), ("counter2".into(), COUNTER.into())])
        .err().expect("one package under two names must be refused");
    assert!(format!("{err:#}").contains("module counter2 (tests/fixtures/counter.wasm) is the same component as module counter"), "{err:#}");
}

/// C3. An existing contract runs the build that created it, not whatever build is
/// registered under its module today. A contract recorded under a package this
/// registry does not hold is refused and the package is named, although `counter`
/// itself is registered.
#[tokio::test]
async fn an_existing_contract_runs_its_recorded_package_and_no_other() {
    use altcanton_execution::interp::ExErr;
    use altcanton_execution::reader::InMemoryContracts;
    use std::sync::Arc;
    let other = PackageId([8; 32]);
    let mut reader = InMemoryContracts::new();
    reader.insert(other, "c0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    let err = interp().with_reader(Arc::new(reader))
        .run_exercise_command(vec![PartyId("alice".into())], Seed([3u8; 32]), "c0", "Increment", fm!{})
        .await.unwrap_err();
    let want = format!("counter (package {other})");
    assert!(matches!(&err, ExErr::MissingModule(m) if *m == want), "got {err:?}");

    // The control: the same contract under the registered build runs.
    let mut reader = InMemoryContracts::new();
    reader.insert(counter_package(), "c0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    interp().with_reader(Arc::new(reader))
        .run_exercise_command(vec![PartyId("alice".into())], Seed([3u8; 32]), "c0", "Increment", fm!{})
        .await.expect("the recorded build is registered");
}

const COUNTER_UNCHECKED: &str = "tests/fixtures/counter_unchecked.wasm";

fn unchecked_package() -> PackageId {
    PackageId::of_bytes(&std::fs::read(COUNTER_UNCHECKED).unwrap())
}

/// Both builds of `counter` loaded at once, as a node holds them while it vets both.
fn two_builds() -> Interpreter {
    Interpreter::new(vec![("counter".into(), COUNTER.into()), ("counter".into(), COUNTER_UNCHECKED.into())]).unwrap()
}

async fn create_under(interp: &Interpreter) -> Result<PackageId, altcanton_execution::interp::ExErr> {
    let tx = interp.run_commands(vec![PartyId("alice".into())], Seed([3u8; 32]), &[Command::Create {
        code_ref: CodeRef::new("counter", "Counter"), args: fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64},
    }]).await?;
    let Action::Create(c) = &tx.roots[0] else { panic!("expected a create") };
    Ok(c.package)
}

/// C4(b). A node loads several builds of one module, and its vettings pick the one a new
/// create runs. Each choice is visible in the create's recorded package.
#[tokio::test]
async fn a_vetting_picks_which_loaded_build_a_create_runs() {
    assert_ne!(counter_package(), unchecked_package(), "the fixtures are two builds");
    for package in [counter_package(), unchecked_package()] {
        let interp = two_builds().with_packages([("counter".to_string(), package)].into());
        assert_eq!(create_under(&interp).await.unwrap(), package);
    }
}

/// Without a vetting, two loaded builds leave the create's build undecided, so it is
/// refused rather than guessed. One build alone needs no vetting, as Layer 2's tests have it.
#[tokio::test]
async fn two_builds_and_no_vetting_refuse_a_create() {
    use altcanton_execution::interp::ExErr;
    let err = create_under(&two_builds()).await.unwrap_err();
    assert!(matches!(&err, ExErr::MissingModule(m) if m.contains("2 builds")), "got {err:?}");
    assert_eq!(create_under(&interp()).await.unwrap(), counter_package());
    assert_eq!(two_builds_registry().package_of("counter"), None);
    assert_eq!(two_builds_registry().packages_of("counter"), [counter_package(), unchecked_package()]);
}

fn two_builds_registry() -> ComponentRegistry {
    ComponentRegistry::new(vec![("counter".into(), COUNTER.into()), ("counter".into(), COUNTER_UNCHECKED.into())]).unwrap()
}

/// Under vettings a create is refused, naming the reason, when the submitter vets no
/// build of the module, when the vetted build is not loaded here, and when the vetted
/// package serves another module. None of these falls back to the configured build.
#[tokio::test]
async fn a_create_the_vettings_cannot_place_is_refused() {
    use altcanton_execution::interp::ExErr;
    async fn refused(vetted: Option<PackageId>) -> String {
        let interp = interp().with_packages(vetted.into_iter().map(|p| ("counter".to_string(), p)).collect());
        match create_under(&interp).await {
            Err(ExErr::MissingModule(m)) => m,
            other => panic!("expected missing code, got {other:?}"),
        }
    }
    assert!(refused(None).await.contains("vets no build"));
    assert!(refused(Some(PackageId([8; 32]))).await.contains(&format!("package {}", PackageId([8; 32]))));
    let token = Interpreter::new(vec![("counter".into(), COUNTER.into()), ("token".into(), "tests/fixtures/token.wasm".into())])
        .unwrap().with_packages([("counter".to_string(), PackageId::of_bytes(&std::fs::read("tests/fixtures/token.wasm").unwrap()))].into());
    let err = create_under(&token).await.unwrap_err();
    assert!(matches!(&err, ExErr::MissingModule(m) if m.contains("serves module token")), "got {err:?}");
}

/// U1 of the smart contract upgrading design: a build runs only at the version its vetting names.
/// The fixture says 1.0.0, so a vetting at 1.0.0 creates and one at another version is refused,
/// naming both.
#[tokio::test]
async fn a_create_under_a_vetting_of_another_version_is_refused() {
    use altcanton_execution::interp::ExErr;
    use altcanton_model::schema::Version;
    let at = |v: &str| interp().with_vetted([("counter".to_string(),
        (counter_package(), Version::parse(v).unwrap()))].into());
    assert_eq!(create_under(&at("1.0.0")).await.unwrap(), counter_package());
    let err = create_under(&at("1.0.1")).await.unwrap_err();
    assert!(matches!(&err, ExErr::MissingModule(m) if m.contains("is version 1.0.0, and its vetting says 1.0.1")),
        "got {err:?}");
}

/// U1 and U2: every committed fixture reports its module, its version and a schema that reads
/// back, at the version it declares, listing the templates it serves, or for an interface module
/// its interfaces.
#[test]
fn every_fixture_declares_its_version_and_a_schema() {
    use altcanton_execution::testing::{fixture_path, fixture_version, FIXTURE_MODULES};
    for module in FIXTURE_MODULES {
        let registry = std::sync::Arc::new(ComponentRegistry::new(vec![(module.into(), fixture_path(module).into())]).unwrap());
        let package = registry.package_of(module).unwrap();
        let id = altcanton_execution::interp::identity_of(&registry, package).unwrap();
        assert_eq!((id.module.as_str(), &id.version), (module, &fixture_version(module)));
        // An interface module lists interfaces and no template (#264, I1).
        assert!(!id.schema.templates.is_empty() || !id.schema.interfaces.is_empty(), "{module} lists nothing");
    }
    // `market` uses `token`'s types, so `token` 1.0.0 is its declared dependency.
    let registry = std::sync::Arc::new(ComponentRegistry::new(vec![("market".into(), fixture_path("market").into())]).unwrap());
    let id = altcanton_execution::interp::identity_of(&registry, registry.package_of("market").unwrap()).unwrap();
    assert_eq!(id.schema.dependencies().get("token"), Some(&fixture_version("token")), "{:?}", id.schema.dependencies());
}

/// An existing contract runs its recorded build whatever the vettings say: a contract
/// created under the unchecked build keeps it after the checked one is vetted.
#[tokio::test]
async fn an_existing_contract_keeps_its_build_under_any_vetting() {
    use altcanton_execution::reader::InMemoryContracts;
    use std::sync::Arc;
    let mut reader = InMemoryContracts::new();
    reader.insert(unchecked_package(), "c0", CodeRef::new("counter", "Counter"), fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
    let tx = two_builds().with_packages([("counter".to_string(), counter_package())].into())
        .with_reader(Arc::new(reader))
        .run_commands(vec![PartyId("alice".into())], Seed([3u8; 32]), &[
            Command::Exercise { target: "c0".into(), code_ref: None, choice: "Increment".into(), arg: fm!{}, interface: None }])
        .await.unwrap();
    let Action::Exercise(ex) = &tx.roots[0] else { panic!("expected an exercise") };
    let created: Vec<PackageId> = ex.consequences.iter().filter_map(|a| match a {
        Action::Create(c) => Some(c.package), _ => None }).collect();
    assert_eq!(created, vec![counter_package()], "the successor is a new create, under the vetted build");
}

/// U1 holds for an existing contract too: the build its exercise runs is checked against the
/// version its vetting names, not only the build a create picks.
#[tokio::test]
async fn an_exercise_under_a_build_vetted_at_another_version_is_refused() {
    use altcanton_execution::interp::ExErr;
    use altcanton_execution::reader::InMemoryContracts;
    use altcanton_model::schema::Version;
    use std::sync::Arc;
    let run = |v: &'static str| async move {
        let mut reader = InMemoryContracts::new();
        reader.insert(counter_package(), "c0", CodeRef::new("counter", "Counter"),
            fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64}, &["alice"], &[]);
        interp().with_package_versions([(counter_package(), Version::parse(v).unwrap())].into())
            .with_reader(Arc::new(reader))
            .run_commands(vec![PartyId("alice".into())], Seed([3u8; 32]), &[Command::Exercise {
                target: "c0".into(), code_ref: None, choice: "IncrementOther".into(),
                arg: fm!{"other" => altcanton_model::Value::ContractId("c0".into())}, interface: None }])
            .await
    };
    let err = run("2.0.0").await.unwrap_err();
    assert!(matches!(&err, ExErr::MissingModule(m) if m.contains("is version 1.0.0, and its vetting says 2.0.0")),
        "got {err:?}");
    assert!(!matches!(run("1.0.0").await, Err(ExErr::MissingModule(_))));
}

/// `counter`'s bytes with each `from` replaced by `to`, of the same length, written to a file of
/// its own: a second build of the module whose data says something else, made without a guest
/// crate. Only the data changes, so admission and the exports still load.
fn patched(name: &str, edits: &[(&[u8], &[u8])]) -> std::path::PathBuf {
    let mut bytes = std::fs::read(COUNTER).unwrap();
    for (from, to) in edits {
        assert_eq!(from.len(), to.len());
        let at: Vec<usize> = bytes.windows(from.len()).enumerate().filter(|(_, w)| w == from).map(|(i, _)| i).collect();
        assert!(!at.is_empty(), "{} is not in counter.wasm", String::from_utf8_lossy(from));
        for i in at { bytes[i..i + to.len()].copy_from_slice(to); }
    }
    let path = std::env::temp_dir().join(format!("altcanton-{name}-{}.wasm", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path
}

fn load_with_counter(other: std::path::PathBuf) -> anyhow::Result<ComponentRegistry> {
    let r = ComponentRegistry::new(vec![("counter".into(), COUNTER.into()), ("counter".into(), other.clone())]);
    std::fs::remove_file(other).unwrap();
    r
}

/// U3: the builds a participant loads for one module must form a lineage. A 1.0.1 that renames
/// `count` drops a field 1.0.0 has, so the node refuses to start; the same 1.0.1 without the
/// rename upgrades 1.0.0 and loads.
#[test]
fn builds_of_one_module_that_are_no_lineage_are_refused_at_load() {
    let version: (&[u8], &[u8]) = (b"counter1.0.0", b"counter1.0.1");
    let rename: (&[u8], &[u8]) = (b"ownercount", b"ownercoint");
    let registry = load_with_counter(patched("lineage-ok", &[version])).expect("1.0.1 upgrades 1.0.0");
    assert_eq!(registry.packages_of("counter").len(), 2);
    let err = load_with_counter(patched("lineage-bad", &[version, rename])).err().expect("a dropped field").to_string();
    assert!(err.contains("no lineage") && err.contains("RecordFieldsMissing"), "{err}");
    // Two builds at one version must describe the same types.
    let err = load_with_counter(patched("lineage-same", &[rename])).err().expect("one version, two schemas").to_string();
    assert!(err.contains("UpgradeVersion"), "{err}");
}

/// Issue #315, R9 and R10: a build added to a running registry (`with_component`, an upload) is
/// checked against every build already loaded, not only against itself. The registry it was built
/// from is unchanged either way, and the component names its own module.
#[test]
fn an_added_build_is_checked_against_the_builds_already_loaded() {
    let version: (&[u8], &[u8]) = (b"counter1.0.0", b"counter1.0.1");
    let rename: (&[u8], &[u8]) = (b"ownercount", b"ownercoint");
    let registry = ComponentRegistry::new(vec![("counter".into(), COUNTER.into())]).unwrap();
    let read = |path: std::path::PathBuf| { let b = std::fs::read(&path).unwrap(); std::fs::remove_file(path).unwrap(); b };

    let bad = read(patched("added-bad", &[version, rename]));
    let err = registry.with_component(None, bad).err().expect("a dropped field against the loaded 1.0.0").to_string();
    assert!(err.contains("no lineage") && err.contains("RecordFieldsMissing"), "{err}");
    assert_eq!(registry.packages_of("counter").len(), 1, "the registry it was built from is unchanged");

    let good = read(patched("added-ok", &[version]));
    let package = PackageId::of_bytes(&good);
    let (next, added, identity) = registry.with_component(None, good.clone()).expect("1.0.1 upgrades 1.0.0");
    assert_eq!((added, identity.module.as_str()), (package, "counter"));
    assert_eq!(next.packages_of("counter").len(), 2);
    assert_eq!(next.module_of(&package), Some("counter"), "registered under the module its export names");
    assert!(registry.component(&package).is_none());

    let again = next.with_component(None, good).err().expect("a package already loaded").to_string();
    assert!(again.contains("same component"), "{again}");
    let empty = ComponentRegistry::from_bytes(Vec::new()).unwrap();
    let named = empty.with_component(Some("token"), std::fs::read(COUNTER).unwrap()).err()
        .expect("a module the component does not serve").to_string();
    assert!(named.contains("serves module counter"), "{named}");
}
