//! Each of the admission rules refuses a component that breaks it, and `ComponentRegistry`
//! refuses that component at load (#215, D1). Each hostile component breaks exactly one rule,
//! so deleting the rule turns exactly its test red.

use altcanton_execution::admission::{admit, Refusal, LEDGER_IMPORT};
use altcanton_execution::host::ComponentRegistry;

/// A component whose one core module carries `body` as a function, importing nothing.
fn component_with(body: &str) -> Vec<u8> {
    wat::parse_str(format!("(component (core module {body}))")).unwrap()
}

/// The registry's verdict on `bytes`, written to a file as a deployment would hold them.
fn load(bytes: &[u8]) -> anyhow::Result<ComponentRegistry> {
    let dir = std::env::temp_dir().join(format!("altcanton-admission-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{:x}.wasm", bytes.len() ^ bytes.iter().map(|b| *b as usize).sum::<usize>()));
    std::fs::write(&path, bytes).unwrap();
    ComponentRegistry::new_with_cache(vec![("hostile".into(), path)], None)
}

/// The control: an integer body is admitted, so the refusals below are each down to one rule.
#[test]
fn an_integer_only_component_is_admitted() {
    let ok = component_with("(func (param i64 i64) (result i64) local.get 0 local.get 1 i64.add)");
    assert_eq!(admit(&ok), Ok(()));
}

/// Every committed fixture passes, so the rules cost the real contracts nothing.
#[test]
fn every_committed_fixture_is_admitted() {
    for f in ["counter", "iou", "probes", "disclosure", "token", "market"] {
        let bytes = std::fs::read(format!("tests/fixtures/{f}.wasm")).unwrap();
        assert_eq!(admit(&bytes), Ok(()), "{f}");
    }
}

/// Rule 1, on a real component. `hostile/std_counter.wasm` is `counter.wasm` as main built it
/// at e74638b: with std, for `wasm32-wasip3`. It imports 14 WASI interfaces, the clocks among
/// them, so a contract built that way is refused by every participant at load.
#[test]
fn a_component_built_with_std_is_refused_for_its_wasi_imports() {
    let bytes = std::fs::read("tests/fixtures/hostile/std_counter.wasm").unwrap();
    let Err(Refusal::Import(name)) = admit(&bytes) else { panic!("admitted a std component") };
    assert!(name.starts_with("wasi:"), "{name}");
    let err = load(&bytes).err().expect("the registry loaded a std component").to_string();
    assert!(err.contains("is refused") && err.contains("wasi:"), "{err}");
}

/// A component built before the `agreement` export: `counter.wasm` as main built it at e064c5d.
/// Admission reads imports only, so it passes there, and instantiation then refuses it. Every
/// vetted package built before the export must be rebuilt, and the error has to say so.
#[test]
fn a_component_without_the_agreement_export_is_refused_at_load() {
    let bytes = std::fs::read("tests/fixtures/hostile/counter_without_agreement.wasm").unwrap();
    assert!(admit(&bytes).is_ok());
    let err = load(&bytes).err().expect("the registry loaded a component missing an export").to_string();
    assert!(err.contains("earlier contract.wit") && err.contains("agreement"), "{err}");
}

/// A component built before `exercise-choice` took the exercised contract's id (#284):
/// `counter.wasm` as main built it at f82628e, with `agreement` but the old `exercise-choice`.
/// That is every component built before the change, so it is the common case. The host's own
/// hint names both changes whatever fails, so the assertion reads only wasmtime's part, before
/// the hint: that is what proves the load failed on `exercise-choice`'s type.
#[test]
fn a_component_with_the_old_exercise_choice_is_refused_at_load() {
    let bytes = std::fs::read("tests/fixtures/hostile/counter_without_self.wasm").unwrap();
    assert!(admit(&bytes).is_ok());
    let err = load(&bytes).err().expect("the registry loaded a component with an old export").to_string();
    let (cause, hint) = err.split_once("; a component built against").expect("the host's hint");
    assert!(cause.contains("exercise-choice"), "{err}");
    assert!(hint.contains("earlier contract.wit"), "{err}");
}

/// A component built before the `version` and `schema` exports (the smart contract upgrading
/// design, U1 and U2): `counter.wasm` as main built it at 063eb1e. Every component built before
/// the change is one, so the hint names the exports it lacks. It lacks the later interface
/// exports too, and wasmtime names whichever missing export it meets first, so the cause is
/// read only for a missing export.
#[test]
fn a_component_without_the_version_and_schema_exports_is_refused_at_load() {
    let bytes = std::fs::read("tests/fixtures/hostile/counter_without_schema.wasm").unwrap();
    assert!(admit(&bytes).is_ok());
    let err = load(&bytes).err().expect("the registry loaded a component missing an export").to_string();
    let (cause, hint) = err.split_once("; a component built against").expect("the host's hint");
    assert!(cause.contains("no export `"), "{err}");
    assert!(hint.contains("`version` and `schema`"), "{err}");
}

/// A component built before the interface exports (#264, I-2): `counter.wasm` as main built it
/// at e731bbb. It has `version` and `schema`, so what it lacks is an interface export.
#[test]
fn a_component_without_the_interface_exports_is_refused_at_load() {
    let bytes = std::fs::read("tests/fixtures/hostile/counter_without_interfaces.wasm").unwrap();
    assert!(admit(&bytes).is_ok());
    let err = load(&bytes).err().expect("the registry loaded a component missing an export").to_string();
    let (cause, hint) = err.split_once("; a component built against").expect("the host's hint");
    assert!(cause.contains("no export `instance-") || cause.contains("no export `interface-"), "{err}");
    assert!(hint.contains("interface exports"), "{err}");
}

/// Rule 1 admits the ledger itself. Without this, a rule refusing every import would pass the
/// test above.
#[test]
fn the_ledger_import_alone_is_admitted() {
    let bytes = wat::parse_str(format!(
        "(component (import \"{LEDGER_IMPORT}\" (instance)))")).unwrap();
    assert_eq!(admit(&bytes), Ok(()));
    let other = wat::parse_str("(component (import \"wasi:clocks/system-clock@0.3.0\" (instance)))").unwrap();
    assert_eq!(admit(&other), Err(Refusal::Import("wasi:clocks/system-clock@0.3.0".into())));
}

/// Rule 2: one `f64.add` is enough.
#[test]
fn a_float_instruction_is_refused() {
    let bytes = component_with(
        "(func (param i64) (result i64) local.get 0 f64.convert_i64_s local.get 0 f64.convert_i64_s f64.add i64.trunc_f64_s)");
    assert!(matches!(admit(&bytes), Err(Refusal::Feature(_))), "{:?}", admit(&bytes));
    assert!(load(&bytes).is_err());
}

/// Rule 3: a `v128` local, with no SIMD instruction at all.
#[test]
fn a_simd_type_is_refused() {
    let bytes = component_with("(func (local v128))");
    assert!(matches!(admit(&bytes), Err(Refusal::Feature(_))), "{:?}", admit(&bytes));
    assert!(load(&bytes).is_err());
}

/// Rule 4: a shared memory, which only threads need.
#[test]
fn a_shared_memory_is_refused() {
    let bytes = component_with("(memory 1 1 shared)");
    assert!(matches!(admit(&bytes), Err(Refusal::Feature(_))), "{:?}", admit(&bytes));
    assert!(load(&bytes).is_err());
}

/// A core module is not a contract, whatever it imports.
#[test]
fn a_core_module_is_refused() {
    let bytes = wat::parse_str("(module)").unwrap();
    assert_eq!(admit(&bytes), Err(Refusal::NotAComponent));
}

/// Rule 1's one exception, a type alias, does not stretch to a resource: a handle imports a
/// capability, an equality-bound type does not.
#[test]
fn an_imported_resource_type_is_refused_but_a_type_alias_is_not() {
    let alias = wat::parse_str(
        "(component (type $t u32) (import \"code-ref\" (type (eq $t))))").unwrap();
    assert_eq!(admit(&alias), Ok(()));
    let resource = wat::parse_str("(component (import \"handle\" (type (sub resource))))").unwrap();
    assert_eq!(admit(&resource), Err(Refusal::Import("handle".into())));
}

/// Rule 4's async half: `context.get` needs no import, only the component model's async
/// builtins, so the import rule cannot catch it.
#[test]
fn an_async_builtin_is_refused() {
    let bytes = wat::parse_str("(component (core func (canon context.get i32 0)))").unwrap();
    assert!(matches!(admit(&bytes), Err(Refusal::Feature(_))), "{:?}", admit(&bytes));
    assert!(load(&bytes).is_err());
}

/// Rule 5: a GC array, which grows a heap the host collects outside the fuel meter.
#[test]
fn a_gc_array_is_refused() {
    let bytes = component_with("(type $a (array (mut i8))) (func (result (ref $a)) i32.const 1 array.new_default $a)");
    assert!(matches!(admit(&bytes), Err(Refusal::Feature(_))), "{:?}", admit(&bytes));
    assert!(load(&bytes).is_err());
}
