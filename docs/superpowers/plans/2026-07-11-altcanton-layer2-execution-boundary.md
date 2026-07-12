# Layer 2 WASM Execution Boundary Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a Wasmtime host interpreter that runs Rust→WASM contract components (via host-imported ledger operations) and produces the Layer 1 `altcanton_model::transaction::Transaction`, honoring conformance, determinism, and the pure/update metadata split.

**Architecture:** Two new crates — the host `altcanton-execution` and the **contract-author model layer** `altcanton-contract` — plus example guest crates under `guests/`. `altcanton-contract` is alt-canton's analogue of Daml's model layer: the intended users *write their own smart contracts* against its `Template`/`Choice` traits and typed `create`/`fetch`/`exercise` helpers, never touching the raw WIT bindings. A guest cdylib is then thin: the generated bindings, a `HostLedger` that forwards the imports, and a name→type dispatch `match`. The guest calls host-imported `create`/`fetch`/`exercise`/`log` (WebAssembly Component Model, WIT contract, wasmtime 45 `bindgen!` with `imports: { default: trappable }`). The host accumulates a `Transaction` in a **frame-stacked partial-transaction builder**: each exercise body runs in its own frame, and **nested exercise is re-entrant** — the `exercise` host import synchronously instantiates and runs the target component in a fresh `Store` whose imports append to the same shared builder, then pops the frame into an `Exercise` action. Party-role/precondition metadata is computed by instantiating the target component in a **Pure** mode where `create`/`fetch`/`exercise` **trap** (defense-in-depth: the `Template::signatories` trait can't even reach a `Ledger`, so purity is the default, and the host trap catches a guest that bypasses the trait). Reads of committed contracts go through a synchronous `ContractReader` port (in-memory fake for unit tests; a `block_on` Neo4j adapter for the e2e).

**Tech Stack:** Rust edition 2024 (rust 1.85), `wasmtime = "45"` (host), `altcanton-contract` (model layer; `serde`/`serde_json` only, compiles native + `wasm32`), `cargo-component` + `wit-bindgen-rt` targeting `wasm32-wasip1` (guests), `serde_json` for opaque payloads, `anyhow` for traps, existing `altcanton-model` / `altcanton-validation` / `altcanton-store` / `altcanton-testkit`, `testcontainers` for the Neo4j e2e.

## Global Constraints

- **Edition `2024`, `rust-version = "1.85"`, resolver `3`** — every new crate uses `edition.workspace = true`, `rust-version.workspace = true`.
- **wasmtime `"45"`** exactly (matches the `/Users/gyorgybalazsi/wasm` reference; the component API is version-sensitive).
- **Guests build to `wasm32-wasip1` via `cargo component build --release`**; committed as prebuilt `.wasm` test fixtures so `cargo test --workspace` needs no wasm toolchain.
- **fmt is not enforced repo-wide** — do not run `cargo fmt` or reformat existing code; match the surrounding compact style.
- **PRs only — never commit to `main`.** Work on a feature branch.
- **Determinism rules (conformance):** fuel limit is a fixed constant `FUEL_PER_CALL`, identical on every call; a fresh `Store`/instance per pure and per update call; threads/SIMD off. `cargo-component`/`wasm32-wasip1` components import WASI Preview 2, so the host **must** link `wasmtime-wasi` to instantiate any guest — but with a **deny-all `WasiCtx`** (the default `WasiCtxBuilder::new().build()` grants no env/args/stdio/filesystem/network), and a fresh `WasiCtx` + `ResourceTable` per call. Guests thus get no ambient nondeterministic capability. (Decision 2026-07-12: "link WASI, lock it down"; the pilot chose this over switching guests to `wasm32-unknown-unknown`.)
- **Payloads are opaque JSON** across the boundary (`list<u8>` = JSON bytes); the host stores them as `serde_json::Value`. Canonical serialization and content-addressed ids are **out of scope** (spec §7, §10).
- **`code_ref` format is `"<module>#<Template>"`** (matches the existing fixture `CodeRef("mod#Iou")`). The part before `#` is the registry key selecting a component; the part after is the `template` argument passed to the component's exports.
- **Local contract-id wire encoding is `"local:<n>"`** (`n` = `LocalId` value); any other string is an existing `ContractId`.
- **Contract authors use `altcanton-contract`** (`Template`/`Choice` traits + typed `create`/`fetch`/`exercise`); a guest cdylib holds only the generated bindings, a `HostLedger` forwarding impl, and a `(template, choice)`→type dispatch `match`. Author-written contract logic carries **no** reference to the WIT bindings, so it is unit-testable natively against a mock `Ledger`.

## Types & Interfaces (defined once; referenced by tasks)

These are introduced by the tasks noted and reused throughout. Later tasks rely on exactly these names/signatures.

```rust
// altcanton-execution — the WIT-derived host trait (generated by bindgen!, Task 5):
//   mod ledger { pub trait Host {
//       fn create(&mut self, code_ref: String, args: Vec<u8>) -> wasmtime::Result<String>;
//       fn fetch(&mut self, cid: String) -> wasmtime::Result<Result<Vec<u8>, String>>;
//       fn exercise(&mut self, cid: String, choice: String, arg: Vec<u8>) -> wasmtime::Result<Result<Vec<u8>, String>>;
//       fn log(&mut self, msg: String) -> wasmtime::Result<()>;
//   }}
//   world struct `Contract` with call_exercise_choice / call_signatories / call_observers /
//   call_controllers / call_choice_observers / call_consuming / call_precond.

// wire.rs (Task 2)
pub fn local_cid(id: altcanton_model::LocalId) -> String;         // "local:<n>"
pub fn parse_ref(s: &str) -> altcanton_model::transaction::ContractRef;
pub fn split_code_ref(code_ref: &str) -> (&str, &str);            // ("counter","Counter")

// builder.rs (Task 3)
pub struct LocalContract { pub code_ref: altcanton_model::CodeRef, pub arguments: serde_json::Value,
    pub signatories: Vec<altcanton_model::PartyId>, pub observers: Vec<altcanton_model::PartyId> }
pub struct PartialTx { /* private */ }
impl PartialTx {
    pub fn new(submitters: Vec<altcanton_model::PartyId>) -> Self;
    pub fn push_frame(&mut self);
    pub fn pop_frame(&mut self) -> Vec<altcanton_model::transaction::Action>;
    pub fn record_create(&mut self, code_ref: altcanton_model::CodeRef, arguments: serde_json::Value,
        signatories: Vec<altcanton_model::PartyId>, observers: Vec<altcanton_model::PartyId>) -> altcanton_model::LocalId;
    pub fn record_fetch(&mut self, target: altcanton_model::transaction::ContractRef, actors: Vec<altcanton_model::PartyId>);
    pub fn record_exercise(&mut self, target: altcanton_model::transaction::ContractRef, choice: String,
        actors: Vec<altcanton_model::PartyId>, choice_observers: Vec<altcanton_model::PartyId>,
        argument: serde_json::Value, consuming: bool, consequences: Vec<altcanton_model::transaction::Action>);
    pub fn local(&self, id: altcanton_model::LocalId) -> Option<&LocalContract>;
    pub fn finish(self) -> altcanton_model::transaction::Transaction;
}

// reader.rs (Task 4)
pub struct ResolvedContract { pub code_ref: altcanton_model::CodeRef, pub arguments: serde_json::Value,
    pub signatories: Vec<altcanton_model::PartyId>, pub observers: Vec<altcanton_model::PartyId>, pub active: bool }
#[derive(Debug)] pub enum ReadError { NotFound, Backend(String) }
pub trait ContractReader { fn resolve(&self, id: &altcanton_model::ContractId) -> Result<ResolvedContract, ReadError>; }
pub struct InMemoryContracts { /* private */ }   // impls ContractReader AND altcanton_validation::LedgerStore

// interp.rs (Tasks 5-7)
#[derive(Clone, Copy, PartialEq)] pub enum Mode { Update, Pure }
#[derive(Clone)] pub struct InterpCtx { /* engine, registry (Rc), reader (Rc<dyn ContractReader>),
    builder (Rc<RefCell<PartialTx>>), depth (Rc<Cell<u32>>) */ }
pub enum ExErr { Reject(String), Trap(anyhow::Error) }            // Reject -> Ok(Err) to guest; Trap -> Err
pub struct Interpreter { /* owns Engine + ComponentRegistry */ }
impl Interpreter {
    pub fn new(components: Vec<(String /*module id*/, std::path::PathBuf)>) -> anyhow::Result<Self>;
    pub fn run_exercise_command(&self, submitters: Vec<altcanton_model::PartyId>,
        target: &str, choice: &str, arg: serde_json::Value)
        -> Result<altcanton_model::transaction::Transaction, ExErr>;
    pub fn run_create_command(&self, submitters: Vec<altcanton_model::PartyId>,
        code_ref: &str, args: serde_json::Value)
        -> Result<altcanton_model::transaction::Transaction, ExErr>;
    pub fn with_reader(self, reader: std::rc::Rc<dyn ContractReader>) -> Self;
}

// altcanton-contract — the contract-author model layer (Task 1). serde only; native + wasm32.
pub type Party = String;
pub trait Ledger {                                    // capability a guest cdylib implements over its generated imports
    fn create(&self, code_ref: &str, args: &[u8]) -> String;
    fn fetch(&self, cid: &str) -> Result<Vec<u8>, String>;
    fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String>;
    fn log(&self, msg: &str);
}
pub trait Template: serde::Serialize + serde::de::DeserializeOwned {
    const CODE_REF: &'static str;                     // e.g. "counter#Counter"
    fn name() -> &'static str;                        // part after '#'
    fn signatories(&self) -> Vec<Party>;
    fn observers(&self) -> Vec<Party> { Vec::new() }
    fn precond(&self) -> Result<(), String> { Ok(()) }
}
pub trait Choice: serde::Serialize + serde::de::DeserializeOwned {
    type Tpl: Template;
    const NAME: &'static str;
    const CONSUMING: bool;
    fn controllers(&self, tpl: &Self::Tpl) -> Vec<Party>;
    fn choice_observers(&self, _tpl: &Self::Tpl) -> Vec<Party> { Vec::new() }
    fn exercise(self, ledger: &dyn Ledger, tpl: Self::Tpl) -> Result<Vec<u8>, String>;
}
// typed author helpers
pub fn create<T: Template>(l: &dyn Ledger, tpl: &T) -> String;             // l.create(T::CODE_REF, json(tpl))
pub fn fetch<T: Template>(l: &dyn Ledger, cid: &str) -> Result<T, String>;
pub fn exercise<C: Choice>(l: &dyn Ledger, cid: &str, arg: &C) -> Result<Vec<u8>, String>;
// dispatch helpers a guest's `Guest` impl calls, one per export:
pub fn tpl_signatories<T: Template>(ca: &[u8]) -> Vec<Party>;
pub fn tpl_observers<T: Template>(ca: &[u8]) -> Vec<Party>;
pub fn tpl_precond<T: Template>(ca: &[u8]) -> Result<(), String>;
pub fn choice_controllers<C: Choice>(ca: &[u8], a: &[u8]) -> Vec<Party>;
pub fn choice_observers_of<C: Choice>(ca: &[u8], a: &[u8]) -> Vec<Party>;
pub fn choice_consuming<C: Choice>() -> bool;                              // C::CONSUMING
pub fn run_choice<C: Choice>(l: &dyn Ledger, ca: &[u8], a: &[u8]) -> Result<Vec<u8>, String>;
```

---

## Task 1: Contract-author model layer (`altcanton-contract`) + toolchain end-to-end

Two reviewable deliverables. **(a) The model layer** — the `altcanton-contract` crate (`Template`/`Choice` traits + typed helpers + dispatch helpers), proven by a **native** unit test of a sample contract's choice against a mock `Ledger` (no WASM) — this is **success criterion 6** (the intended contract-author workflow). **(b) The toolchain** — the shared WIT, a `counter` guest written *on the model layer* and compiled by `cargo component`, and a host that loads it and calls `consuming`/`signatories`.

**Files:**
- Create: `crates/altcanton-contract/Cargo.toml`, `crates/altcanton-contract/src/lib.rs`
- Create: `crates/altcanton-execution/Cargo.toml`, `crates/altcanton-execution/src/lib.rs`, `crates/altcanton-execution/src/wire.rs`
- Create: `crates/altcanton-execution/wit/contract.wit`
- Create: `guests/counter/Cargo.toml`, `guests/counter/src/lib.rs`, `guests/counter/src/bindings.rs` (generated, then committed)
- Create: `crates/altcanton-execution/tests/fixtures/counter.wasm` (built artifact, committed)
- Modify: `Cargo.toml` (workspace `[workspace.dependencies]` + `exclude = ["guests"]`)
- Modify: `justfile` (add `build-guests` recipe)
- Test: `crates/altcanton-contract/src/lib.rs` (`#[cfg(test)]`, native), `crates/altcanton-execution/tests/toolchain.rs`

**Interfaces:**
- Consumes: nothing.
- Produces: `altcanton-contract`'s `Ledger`/`Template`/`Choice` traits + helpers (Types section); the WIT world `contract` (package `alt:contract@0.1.0`); the committed `counter.wasm` fixture; workspace deps `wasmtime`, `anyhow`. The `counter` guest defines template `Counter` (`CODE_REF = "counter#Counter"`, signatory = `owner`) and choice `Increment` (`CONSUMING = true`); its body is stubbed here (real body in Task 6).

- [ ] **Step 1: Add workspace dependencies and exclude the guests**

In root `Cargo.toml`, add to `[workspace.dependencies]` (leave existing entries untouched, keep the compact style):

```toml
wasmtime = "45"
anyhow = "1"
```

The `guests/` crates target `wasm32-wasip1` and are built only via `cargo component` — they must **not** be workspace members (else `cargo test --workspace` would try to build them for the host target). They live under the workspace root, so Cargo would otherwise error "package believes it's in a workspace but the root doesn't contain it". Exclude them explicitly in the root `[workspace]` table (which keeps `members = ["crates/*"]`):

```toml
[workspace]
resolver = "3"
members = ["crates/*"]
exclude = ["guests"]
```

Each guest crate is then a **standalone package** (literal `edition = "2024"`, not `edition.workspace`); its path dependency on the workspace member `altcanton-contract` still resolves that crate's own `workspace = true` inheritance against the alt-canton root, so no duplication is needed.

- [ ] **Step 2: Create the `altcanton-contract` model layer + native unit test (criterion 6)**

`crates/altcanton-contract/Cargo.toml`:

```toml
[package]
name = "altcanton-contract"
edition.workspace = true
rust-version.workspace = true

[dependencies]
serde = { workspace = true }
serde_json = { workspace = true }
```

`crates/altcanton-contract/src/lib.rs` — the traits + helpers exactly as in the Types section, with concrete bodies:

```rust
use serde::{Serialize, de::DeserializeOwned};

pub type Party = String;

pub trait Ledger {
    fn create(&self, code_ref: &str, args: &[u8]) -> String;
    fn fetch(&self, cid: &str) -> Result<Vec<u8>, String>;
    fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String>;
    fn log(&self, msg: &str);
}

pub trait Template: Serialize + DeserializeOwned {
    const CODE_REF: &'static str;
    fn name() -> &'static str { Self::CODE_REF.split('#').nth(1).unwrap_or(Self::CODE_REF) }
    fn signatories(&self) -> Vec<Party>;
    fn observers(&self) -> Vec<Party> { Vec::new() }
    fn precond(&self) -> Result<(), String> { Ok(()) }
}

pub trait Choice: Serialize + DeserializeOwned {
    type Tpl: Template;
    const NAME: &'static str;
    const CONSUMING: bool;
    fn controllers(&self, tpl: &Self::Tpl) -> Vec<Party>;
    fn choice_observers(&self, _tpl: &Self::Tpl) -> Vec<Party> { Vec::new() }
    fn exercise(self, ledger: &dyn Ledger, tpl: Self::Tpl) -> Result<Vec<u8>, String>;
}

pub fn encode<T: Serialize>(v: &T) -> Vec<u8> { serde_json::to_vec(v).expect("serialize") }
pub fn decode<T: DeserializeOwned>(b: &[u8]) -> Result<T, String> { serde_json::from_slice(b).map_err(|e| e.to_string()) }

pub fn create<T: Template>(l: &dyn Ledger, tpl: &T) -> String { l.create(T::CODE_REF, &encode(tpl)) }
pub fn fetch<T: Template>(l: &dyn Ledger, cid: &str) -> Result<T, String> { decode::<T>(&l.fetch(cid)?) }
pub fn exercise<C: Choice>(l: &dyn Ledger, cid: &str, arg: &C) -> Result<Vec<u8>, String> { l.exercise(cid, C::NAME, &encode(arg)) }

pub fn tpl_signatories<T: Template>(ca: &[u8]) -> Vec<Party> { decode::<T>(ca).map(|t| t.signatories()).unwrap_or_default() }
pub fn tpl_observers<T: Template>(ca: &[u8]) -> Vec<Party> { decode::<T>(ca).map(|t| t.observers()).unwrap_or_default() }
pub fn tpl_precond<T: Template>(ca: &[u8]) -> Result<(), String> { decode::<T>(ca)?.precond() }
pub fn choice_controllers<C: Choice>(ca: &[u8], a: &[u8]) -> Vec<Party> {
    match (decode::<C::Tpl>(ca), decode::<C>(a)) { (Ok(t), Ok(c)) => c.controllers(&t), _ => Vec::new() }
}
pub fn choice_observers_of<C: Choice>(ca: &[u8], a: &[u8]) -> Vec<Party> {
    match (decode::<C::Tpl>(ca), decode::<C>(a)) { (Ok(t), Ok(c)) => c.choice_observers(&t), _ => Vec::new() }
}
pub fn choice_consuming<C: Choice>() -> bool { C::CONSUMING }
pub fn run_choice<C: Choice>(l: &dyn Ledger, ca: &[u8], a: &[u8]) -> Result<Vec<u8>, String> {
    let tpl = decode::<C::Tpl>(ca)?;
    decode::<C>(a)?.exercise(l, tpl)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use serde::{Serialize, Deserialize};

    #[derive(Serialize, Deserialize)] struct Sample { owner: String, count: i64 }
    impl Template for Sample { const CODE_REF: &'static str = "sample#Sample"; fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] } }
    #[derive(Serialize, Deserialize)] struct Bump;
    impl Choice for Bump {
        type Tpl = Sample; const NAME: &'static str = "Bump"; const CONSUMING: bool = true;
        fn controllers(&self, t: &Sample) -> Vec<Party> { vec![t.owner.clone()] }
        fn exercise(self, l: &dyn Ledger, t: Sample) -> Result<Vec<u8>, String> {
            let next = Sample { owner: t.owner, count: t.count + 1 };
            Ok(create(l, &next).into_bytes())
        }
    }

    #[derive(Default)] struct MockLedger { created: RefCell<Vec<(String, Vec<u8>)>> }
    impl Ledger for MockLedger {
        fn create(&self, code_ref: &str, args: &[u8]) -> String {
            let mut c = self.created.borrow_mut(); c.push((code_ref.into(), args.to_vec())); format!("local:{}", c.len() - 1)
        }
        fn fetch(&self, _cid: &str) -> Result<Vec<u8>, String> { Err("no fetch".into()) }
        fn exercise(&self, _cid: &str, _ch: &str, _a: &[u8]) -> Result<Vec<u8>, String> { Err("no exercise".into()) }
        fn log(&self, _msg: &str) {}
    }

    #[test]
    fn author_choice_runs_against_mock_ledger() {
        let l = MockLedger::default();
        let ca = encode(&Sample { owner: "alice".into(), count: 4 });
        let a = encode(&Bump);
        assert!(choice_consuming::<Bump>());
        assert_eq!(choice_controllers::<Bump>(&ca, &a), vec!["alice".to_string()]);
        let out = run_choice::<Bump>(&l, &ca, &a).unwrap();
        assert_eq!(out, b"local:0");
        let created = l.created.borrow();
        assert_eq!(created[0].0, "sample#Sample");
        let made: Sample = serde_json::from_slice(&created[0].1).unwrap();
        assert_eq!(made.count, 5);
    }
}
```

Run: `cargo test -p altcanton-contract`
Expected: PASS — the sample contract's choice logic is exercised natively, no WASM, proving the author workflow.

- [ ] **Step 3: Write the WIT contract**

Create `crates/altcanton-execution/wit/contract.wit`:

```wit
package alt:contract@0.1.0;

interface ledger {
  create: func(code-ref: string, args: list<u8>) -> string;
  fetch: func(cid: string) -> result<list<u8>, string>;
  exercise: func(cid: string, choice: string, arg: list<u8>) -> result<list<u8>, string>;
  log: func(msg: string);
}

world contract {
  import ledger;
  export exercise-choice: func(template: string, contract-arg: list<u8>, choice: string, choice-arg: list<u8>) -> result<list<u8>, string>;
  export signatories: func(template: string, contract-arg: list<u8>) -> list<string>;
  export observers: func(template: string, contract-arg: list<u8>) -> list<string>;
  export controllers: func(template: string, contract-arg: list<u8>, choice: string, choice-arg: list<u8>) -> list<string>;
  export choice-observers: func(template: string, contract-arg: list<u8>, choice: string, choice-arg: list<u8>) -> list<string>;
  export consuming: func(template: string, choice: string) -> bool;
  export precond: func(template: string, contract-arg: list<u8>) -> result<_, string>;
}
```

- [ ] **Step 4: Create the host crate skeleton**

`crates/altcanton-execution/Cargo.toml`:

```toml
[package]
name = "altcanton-execution"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-model = { path = "../altcanton-model" }
altcanton-validation = { path = "../altcanton-validation" }
altcanton-store = { path = "../altcanton-store" }
wasmtime.workspace = true
anyhow.workspace = true
serde_json.workspace = true

[dev-dependencies]
tokio.workspace = true
testcontainers.workspace = true
testcontainers-modules.workspace = true
altcanton-testkit = { path = "../altcanton-testkit" }
```

`crates/altcanton-execution/src/lib.rs`:

```rust
pub mod wire;
```

(Later tasks add `pub mod builder; pub mod reader; pub mod host; pub mod interp; pub mod neo4j;`.) Create an empty `src/wire.rs` for now (Task 2 fills it) so the crate compiles:

```rust
// filled in Task 2
```

- [ ] **Step 5: Create the `counter` guest on the model layer**

`guests/counter/Cargo.toml`:

```toml
[package]
name = "counter-guest"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
altcanton-contract = { path = "../../crates/altcanton-contract" }
wit-bindgen-rt = { version = "0.44", features = ["bitflags"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"

[package.metadata.component]
package = "alt:contract"

[package.metadata.component.target]
path = "../../crates/altcanton-execution/wit"
world = "contract"
```

`guests/counter/src/lib.rs` — the `Counter` template + `Increment` choice written on `altcanton-contract` (body stubbed until Task 6), a `HostLedger` forwarding the generated imports, and the `Guest` dispatch `match`. This structure is fixed for all guests; later guest tasks only add template/choice types and match arms.

```rust
#[allow(warnings)]
mod bindings;

use bindings::Guest;
use bindings::alt::contract::ledger as imports;   // confirm this path from the generated bindings.rs
use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

// ---- the author's contract ----
#[derive(Serialize, Deserialize)]
pub struct Counter { pub owner: String, pub count: i64 }
impl Template for Counter {
    const CODE_REF: &'static str = "counter#Counter";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
    fn precond(&self) -> Result<(), String> { if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) } }
}
#[derive(Serialize, Deserialize)]
pub struct Increment;
impl Choice for Increment {
    type Tpl = Counter;
    const NAME: &'static str = "Increment";
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<Vec<u8>, String> { Err("stub: implemented in Task 6".into()) }
}

// ---- fixed guest plumbing ----
struct HostLedger;
impl Ledger for HostLedger {
    fn create(&self, code_ref: &str, args: &[u8]) -> String { imports::create(code_ref, args) }
    fn fetch(&self, cid: &str) -> Result<Vec<u8>, String> { imports::fetch(cid) }
    fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String> { imports::exercise(cid, choice, arg) }
    fn log(&self, msg: &str) { imports::log(msg) }
}

struct Component;
impl Guest for Component {
    fn exercise_choice(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String> {
        match (t.as_str(), c.as_str()) {
            ("Counter", "Increment") => ac::run_choice::<Increment>(&HostLedger, &ca, &a),
            _ => Err(format!("no choice {c} on {t}")),
        }
    }
    fn signatories(t: String, ca: Vec<u8>) -> Vec<String> {
        match t.as_str() { "Counter" => ac::tpl_signatories::<Counter>(&ca), _ => vec![] }
    }
    fn observers(t: String, ca: Vec<u8>) -> Vec<String> {
        match t.as_str() { "Counter" => ac::tpl_observers::<Counter>(&ca), _ => vec![] }
    }
    fn controllers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> {
        match (t.as_str(), c.as_str()) { ("Counter", "Increment") => ac::choice_controllers::<Increment>(&ca, &a), _ => vec![] }
    }
    fn choice_observers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> {
        match (t.as_str(), c.as_str()) { ("Counter", "Increment") => ac::choice_observers_of::<Increment>(&ca, &a), _ => vec![] }
    }
    fn consuming(t: String, c: String) -> bool {
        match (t.as_str(), c.as_str()) { ("Counter", "Increment") => ac::choice_consuming::<Increment>(), _ => false }
    }
    fn precond(t: String, ca: Vec<u8>) -> Result<(), String> {
        match t.as_str() { "Counter" => ac::tpl_precond::<Counter>(&ca), _ => Ok(()) }
    }
}

bindings::export!(Component with_types_in bindings);
```

- [ ] **Step 6: Generate + commit the guest bindings and build the component**

Add to `justfile`:

```
# Build the WASM guest fixtures and copy them into the execution crate's test fixtures.
build-guests:
    rustup target add wasm32-wasip1
    cd guests/counter && cargo component build --release
    mkdir -p crates/altcanton-execution/tests/fixtures
    cp guests/counter/target/wasm32-wasip1/release/counter_guest.wasm crates/altcanton-execution/tests/fixtures/counter.wasm
```

Run: `just build-guests`
Expected: produces `crates/altcanton-execution/tests/fixtures/counter.wasm` and generates `guests/counter/src/bindings.rs`. Commit `bindings.rs` and `counter.wasm` (the fixture is a build input for host tests).

- [ ] **Step 7: Write the failing host toolchain test**

`crates/altcanton-execution/tests/toolchain.rs`:

```rust
use wasmtime::component::{bindgen, Component, HasSelf, Linker};
use wasmtime::{Config, Engine, Store};

bindgen!({ path: "wit", world: "contract", imports: { default: trappable } });

struct S;
impl ledger::Host for S {
    fn create(&mut self, _c: String, _a: Vec<u8>) -> wasmtime::Result<String> { Err(anyhow::anyhow!("no")) }
    fn fetch(&mut self, _c: String) -> wasmtime::Result<Result<Vec<u8>, String>> { Err(anyhow::anyhow!("no")) }
    fn exercise(&mut self, _c: String, _ch: String, _a: Vec<u8>) -> wasmtime::Result<Result<Vec<u8>, String>> { Err(anyhow::anyhow!("no")) }
    fn log(&mut self, _m: String) -> wasmtime::Result<()> { Ok(()) }
}

#[test]
fn loads_component_and_calls_consuming() {
    let mut config = Config::new();
    config.consume_fuel(true);
    let engine = Engine::new(&config).unwrap();
    let component = Component::from_file(&engine, "tests/fixtures/counter.wasm").unwrap();
    let mut linker = Linker::new(&engine);
    Contract::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s).unwrap();
    let mut store = Store::new(&engine, S);
    store.set_fuel(100_000_000).unwrap();
    let bindings = Contract::instantiate(&mut store, &component, &linker).unwrap();
    assert!(bindings.call_consuming(&mut store, "Counter", "Increment").unwrap());
    assert!(!bindings.call_consuming(&mut store, "Counter", "Nope").unwrap());
    let ca = serde_json::to_vec(&serde_json::json!({"owner":"alice","count":0})).unwrap();
    assert_eq!(bindings.call_signatories(&mut store, "Counter", &ca).unwrap(), vec!["alice".to_string()]);
}
```

- [ ] **Step 8: Run the tests**

Run: `cargo test -p altcanton-contract && cargo test -p altcanton-execution --test toolchain -- --nocapture`
Expected: PASS. The model-layer native test (criterion 6) and the toolchain test both pass. (If the generated import module path differs, adjust `impl ledger::Host` and the guest's `use bindings::...` — confirm the exact path from `guests/counter/src/bindings.rs` / the macro-expanded host bindings.)

- [ ] **Step 9: Commit**

```bash
git add Cargo.toml justfile crates/altcanton-contract crates/altcanton-execution guests/counter
git commit -m "feat(layer2): contract-author model layer + WIT + guest toolchain"
```

## Task 2: Contract-id wire encoding

**Files:**
- Modify: `crates/altcanton-execution/src/wire.rs`
- Test: same file (`#[cfg(test)]`)

**Interfaces:**
- Produces: `local_cid`, `parse_ref`, `split_code_ref` (signatures in Types section).

- [ ] **Step 1: Write failing tests**

In `crates/altcanton-execution/src/wire.rs`:

```rust
use altcanton_model::transaction::ContractRef;
use altcanton_model::{ContractId, LocalId};

pub fn local_cid(id: LocalId) -> String {
    format!("local:{}", id.0)
}

pub fn parse_ref(s: &str) -> ContractRef {
    match s.strip_prefix("local:") {
        Some(n) => ContractRef::Local(LocalId(n.parse().expect("malformed local id"))),
        None => ContractRef::Existing(ContractId(s.to_string())),
    }
}

pub fn split_code_ref(code_ref: &str) -> (&str, &str) {
    match code_ref.split_once('#') {
        Some((m, t)) => (m, t),
        None => (code_ref, code_ref),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_roundtrip() {
        assert_eq!(local_cid(LocalId(7)), "local:7");
        assert_eq!(parse_ref("local:7"), ContractRef::Local(LocalId(7)));
    }
    #[test]
    fn existing_ref() {
        assert_eq!(parse_ref("3#0"), ContractRef::Existing(ContractId("3#0".into())));
    }
    #[test]
    fn code_ref_split() {
        assert_eq!(split_code_ref("counter#Counter"), ("counter", "Counter"));
        assert_eq!(split_code_ref("solo"), ("solo", "solo"));
    }
}
```

- [ ] **Step 2: Run the tests**

Run: `cargo test -p altcanton-execution wire`
Expected: PASS (implementation is written alongside the tests; run to confirm).

- [ ] **Step 3: Commit**

```bash
git add crates/altcanton-execution/src/wire.rs
git commit -m "feat(execution): contract-id wire encoding + code_ref split"
```

## Task 3: Partial-transaction builder with a frame stack

**Files:**
- Create: `crates/altcanton-execution/src/builder.rs`
- Modify: `crates/altcanton-execution/src/lib.rs` (add `pub mod builder;`)
- Test: same file

**Interfaces:**
- Consumes: `altcanton_model::transaction::*`, ids.
- Produces: `PartialTx`, `LocalContract` (signatures in Types section). Frame discipline: `new` starts with **no** frames; the interpreter calls `push_frame()` for the root and each exercise body; `finish` requires exactly one frame remaining (the root).

- [ ] **Step 1: Write the failing tests**

`crates/altcanton-execution/src/builder.rs`:

```rust
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, ContractRef, Transaction};
use altcanton_model::{CodeRef, LocalId, PartyId};
use std::collections::HashMap;

#[derive(Clone)]
pub struct LocalContract {
    pub code_ref: CodeRef,
    pub arguments: serde_json::Value,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
}

pub struct PartialTx {
    submitters: Vec<PartyId>,
    frames: Vec<Vec<Action>>,
    next_local: u32,
    locals: HashMap<u32, LocalContract>,
}

impl PartialTx {
    pub fn new(submitters: Vec<PartyId>) -> Self {
        Self { submitters, frames: Vec::new(), next_local: 0, locals: HashMap::new() }
    }
    pub fn push_frame(&mut self) { self.frames.push(Vec::new()); }
    pub fn pop_frame(&mut self) -> Vec<Action> { self.frames.pop().expect("frame underflow") }
    fn top(&mut self) -> &mut Vec<Action> { self.frames.last_mut().expect("no active frame") }

    pub fn record_create(&mut self, code_ref: CodeRef, arguments: serde_json::Value,
        signatories: Vec<PartyId>, observers: Vec<PartyId>) -> LocalId {
        let id = LocalId(self.next_local);
        self.next_local += 1;
        self.locals.insert(id.0, LocalContract {
            code_ref: code_ref.clone(), arguments: arguments.clone(),
            signatories: signatories.clone(), observers: observers.clone(),
        });
        self.top().push(Action::Create(Create { local_id: id, code_ref, signatories, observers, arguments }));
        id
    }
    pub fn record_fetch(&mut self, target: ContractRef, actors: Vec<PartyId>) {
        self.top().push(Action::Fetch(Fetch { target, actors }));
    }
    pub fn record_exercise(&mut self, target: ContractRef, choice: String, actors: Vec<PartyId>,
        choice_observers: Vec<PartyId>, argument: serde_json::Value, consuming: bool, consequences: Vec<Action>) {
        self.top().push(Action::Exercise(Exercise { target, choice, actors, choice_observers, argument, consuming, consequences }));
    }
    pub fn local(&self, id: LocalId) -> Option<&LocalContract> { self.locals.get(&id.0) }
    pub fn finish(mut self) -> Transaction {
        assert_eq!(self.frames.len(), 1, "finish requires exactly the root frame");
        Transaction { submitters: self.submitters, roots: self.frames.pop().unwrap() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    #[test]
    fn root_create_becomes_a_root_action() {
        let mut b = PartialTx::new(vec![p("alice")]);
        b.push_frame();
        let id = b.record_create(CodeRef("counter#Counter".into()), json!({"n":0}), vec![p("alice")], vec![]);
        assert_eq!(id, LocalId(0));
        let tx = b.finish();
        assert_eq!(tx.roots.len(), 1);
        assert!(matches!(tx.roots[0], Action::Create(_)));
    }

    #[test]
    fn nested_frame_nests_consequences() {
        let mut b = PartialTx::new(vec![p("alice")]);
        b.push_frame();                       // root
        b.push_frame();                       // exercise body
        b.record_create(CodeRef("counter#Counter".into()), json!({"n":1}), vec![p("alice")], vec![]);
        let consequences = b.pop_frame();     // pull the body out
        b.record_exercise(ContractRef::Existing(altcanton_model::ContractId("0#0".into())),
            "Increment".into(), vec![p("alice")], vec![], json!({}), true, consequences);
        let tx = b.finish();
        assert_eq!(tx.roots.len(), 1);
        match &tx.roots[0] {
            Action::Exercise(ex) => { assert_eq!(ex.consequences.len(), 1); }
            _ => panic!("expected exercise root"),
        }
    }

    #[test]
    fn local_lookup_returns_recorded_contract() {
        let mut b = PartialTx::new(vec![p("alice")]);
        b.push_frame();
        let id = b.record_create(CodeRef("counter#Counter".into()), json!({"n":5}), vec![p("bob")], vec![p("alice")]);
        let lc = b.local(id).unwrap();
        assert_eq!(lc.signatories, vec![p("bob")]);
        assert_eq!(lc.arguments, json!({"n":5}));
    }
}
```

Add `pub mod builder;` to `src/lib.rs`.

- [ ] **Step 2: Run the tests**

Run: `cargo test -p altcanton-execution builder`
Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add crates/altcanton-execution/src/builder.rs crates/altcanton-execution/src/lib.rs
git commit -m "feat(execution): frame-stacked partial-transaction builder"
```

## Task 4: ContractReader port + in-memory fake

**Files:**
- Create: `crates/altcanton-execution/src/reader.rs`
- Modify: `crates/altcanton-execution/src/lib.rs` (add `pub mod reader;`)
- Test: same file

**Interfaces:**
- Produces: `ResolvedContract`, `ReadError`, `ContractReader`, `InMemoryContracts` (Types section). `InMemoryContracts` also implements `altcanton_validation::LedgerStore` so a single fake feeds both the interpreter (reads) and `altcanton_validation::validate` (status/sigs/obs).

- [ ] **Step 1: Write the failing tests**

`crates/altcanton-execution/src/reader.rs`:

```rust
use altcanton_model::{CodeRef, ContractId, PartyId};
use altcanton_validation::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use std::collections::HashMap;

#[derive(Clone)]
pub struct ResolvedContract {
    pub code_ref: CodeRef,
    pub arguments: serde_json::Value,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
    pub active: bool,
}

#[derive(Debug)]
pub enum ReadError { NotFound, Backend(String) }

pub trait ContractReader {
    fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError>;
}

#[derive(Default)]
pub struct InMemoryContracts {
    map: HashMap<String, ResolvedContract>,
}

impl InMemoryContracts {
    pub fn new() -> Self { Self::default() }
    /// Insert an active contract. `args` is the create-arguments JSON.
    pub fn insert(&mut self, id: &str, code_ref: &str, args: serde_json::Value,
        signatories: &[&str], observers: &[&str]) {
        self.map.insert(id.to_string(), ResolvedContract {
            code_ref: CodeRef(code_ref.into()),
            arguments: args,
            signatories: signatories.iter().map(|s| PartyId(s.to_string())).collect(),
            observers: observers.iter().map(|s| PartyId(s.to_string())).collect(),
            active: true,
        });
    }
}

impl ContractReader for InMemoryContracts {
    fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError> {
        self.map.get(&id.0).cloned().ok_or(ReadError::NotFound)
    }
}

impl LedgerStore for InMemoryContracts {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        Ok(match self.map.get(&id.0) {
            Some(rc) => ContractInfo {
                status: if rc.active { ContractStatus::Active } else { ContractStatus::Archived },
                signatories: rc.signatories.clone(),
                observers: rc.observers.clone(),
            },
            None => ContractInfo { status: ContractStatus::Unknown, signatories: vec![], observers: vec![] },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn resolve_and_contract_info_agree() {
        let mut c = InMemoryContracts::new();
        c.insert("0#0", "counter#Counter", json!({"n":3}), &["alice"], &[]);
        let r = c.resolve(&ContractId("0#0".into())).unwrap();
        assert_eq!(r.code_ref, CodeRef("counter#Counter".into()));
        assert!(r.active);
        let info = c.contract_info(&ContractId("0#0".into())).unwrap();
        assert_eq!(info.status, ContractStatus::Active);
        assert!(matches!(c.resolve(&ContractId("nope".into())), Err(ReadError::NotFound)));
    }
}
```

Add `pub mod reader;` to `src/lib.rs`.

- [ ] **Step 2: Run the tests**

Run: `cargo test -p altcanton-execution reader`
Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add crates/altcanton-execution/src/reader.rs crates/altcanton-execution/src/lib.rs
git commit -m "feat(execution): ContractReader port + in-memory fake"
```

## Task 5: Host plumbing + pure-mode metadata computation

Engine/config/fuel/limits, the `bindgen!`-generated host bindings, `HostState`/`Mode`/`InterpCtx`, the `ComponentRegistry`, and the fresh-Pure-instance helpers that compute `signatories`/`observers`/`controllers`/`choice-observers`/`consuming`/`precond`. The Counter guest already implements its pure metadata (Task 1), so this task adds only the host side.

**Files:**
- Create: `crates/altcanton-execution/src/host.rs`, `crates/altcanton-execution/src/interp.rs`
- Modify: `crates/altcanton-execution/src/lib.rs` (add `pub mod host; pub mod interp;`)
- Modify: `crates/altcanton-execution/Cargo.toml` (make `wasmtime-wasi` a normal `[dependencies]` entry — Task 1 had it as dev-only; see the Cargo note after Step 1)
- Test: `crates/altcanton-execution/tests/metadata.rs`

**Interfaces:**
- Consumes: `builder`, `reader`, `wire`.
- Produces: `Mode`, `InterpCtx`, `HostState`, `ComponentRegistry`, `ExErr`, and the crate-internal `interp::{party_list_export, consuming_of, precond, fresh_store, PartyExport}` used by Task 6. The Counter template's create-args JSON shape is `{"owner": <party string>, "count": <i64>}`; its signatory is `owner`, no observers; choice `Increment` is consuming.

- [ ] **Step 1: Write `host.rs` (bindings, state, registry, engine)**

```rust
use crate::interp::InterpCtx;
use anyhow::anyhow;
use altcanton_model::PartyId;
use std::collections::HashMap;
use wasmtime::component::{bindgen, Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

bindgen!({ path: "wit", world: "contract", imports: { default: trappable } });
// Task 1 CONFIRMED the generated import module is `alt::contract::ledger` (from WIT package
// `alt:contract`), and the world struct is `Contract`. Re-export both under this module.
pub use self::{Contract, alt::contract::ledger};

pub const FUEL_PER_CALL: u64 = 100_000_000;
pub const MAX_MEMORY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode { Update, Pure }

pub struct HostState {
    pub ctx: InterpCtx,
    pub mode: Mode,
    pub current_actors: Vec<PartyId>,
    pub limits: StoreLimits,
    pub wasi: WasiCtx,
    pub table: ResourceTable,
}

// wasm32-wasip1 guests import WASI Preview 2; the host must satisfy it to instantiate them.
impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> { WasiCtxView { ctx: &mut self.wasi, table: &mut self.table } }
}

pub struct ComponentRegistry {
    engine: Engine,
    linker: Linker<HostState>,
    components: HashMap<String, Component>,
}

impl ComponentRegistry {
    pub fn new(components: Vec<(String, std::path::PathBuf)>) -> anyhow::Result<Self> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config)?;
        let mut linker = Linker::new(&engine);
        // Sync host → sync WASI linker. (Confirm the exact fn against wasmtime-wasi 45; the Task 1
        // toolchain test already links WASI successfully — mirror whatever it used, sync variant.)
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;
        Contract::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s)?;
        let mut map = HashMap::new();
        for (id, path) in components {
            map.insert(id, Component::from_file(&engine, &path)?);
        }
        Ok(Self { engine, linker, components: map })
    }
    pub fn engine(&self) -> &Engine { &self.engine }
    pub fn linker(&self) -> &Linker<HostState> { &self.linker }
    pub fn get(&self, module: &str) -> anyhow::Result<&Component> {
        self.components.get(module).ok_or_else(|| anyhow!("unknown module: {module}"))
    }
}

pub fn fresh_store(ctx: &InterpCtx, mode: Mode, current_actors: Vec<PartyId>) -> Store<HostState> {
    // Deny-all WASI: the default builder grants no env/args/stdio/filesystem/network. Fresh ctx +
    // table per call preserves determinism (§6). If Task 10's determinism test ever shows
    // wasi:clocks/wasi:random leakage, inject fixed-clock + seeded-RNG overrides here.
    let mut store = Store::new(ctx.registry.engine(), HostState {
        ctx: ctx.clone(), mode, current_actors,
        limits: StoreLimitsBuilder::new().memory_size(MAX_MEMORY_BYTES).build(),
        wasi: WasiCtxBuilder::new().build(),
        table: ResourceTable::new(),
    });
    store.limiter(|s| &mut s.limits);
    store.set_fuel(FUEL_PER_CALL).expect("fuel enabled on engine");
    store
}
```

> **Cargo.toml (Task 5 modifies):** Task 1 added `wasmtime-wasi` as a *dev*-dependency for the toolchain test. `host.rs` is `src/`, so move/add `wasmtime-wasi` to `[dependencies]` of `altcanton-execution` (same major as `wasmtime`, i.e. `"45"`; add to `[workspace.dependencies]` if not already there). The confirmed import path is `alt::contract::ledger` (re-exported as `ledger` above), so `impl ledger::Host` (Task 6) resolves.

- [ ] **Step 2: Write the metadata helpers in `interp.rs`**

```rust
use crate::builder::PartialTx;
use crate::host::{fresh_store, ComponentRegistry, Contract, Mode};
use crate::reader::ContractReader;
use crate::wire::split_code_ref;
use altcanton_model::PartyId;
use anyhow::anyhow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const MAX_DEPTH: u32 = 100;

pub enum ExErr { Reject(String), Trap(anyhow::Error) }

#[derive(Clone)]
pub struct InterpCtx {
    pub registry: Rc<ComponentRegistry>,
    pub reader: Rc<dyn ContractReader>,
    pub builder: Rc<RefCell<PartialTx>>,
    pub depth: Rc<Cell<u32>>,
}

#[derive(Clone, Copy)]
pub enum PartyExport { Signatories, Observers, Controllers, ChoiceObservers }

pub fn party_list_export(ctx: &InterpCtx, code_ref: &str, which: PartyExport,
    contract_arg: &[u8], choice: &str, choice_arg: &[u8]) -> Result<Vec<PartyId>, ExErr> {
    let (module, template) = split_code_ref(code_ref);
    let comp = ctx.registry.get(module).map_err(ExErr::Trap)?;
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(ExErr::Trap)?;
    let raw = match which {
        PartyExport::Signatories => b.call_signatories(&mut store, template, contract_arg),
        PartyExport::Observers => b.call_observers(&mut store, template, contract_arg),
        PartyExport::Controllers => b.call_controllers(&mut store, template, contract_arg, choice, choice_arg),
        PartyExport::ChoiceObservers => b.call_choice_observers(&mut store, template, contract_arg, choice, choice_arg),
    }.map_err(ExErr::Trap)?;
    Ok(raw.into_iter().map(PartyId).collect())
}

pub fn consuming_of(ctx: &InterpCtx, code_ref: &str, choice: &str) -> Result<bool, ExErr> {
    let (module, template) = split_code_ref(code_ref);
    let comp = ctx.registry.get(module).map_err(ExErr::Trap)?;
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(ExErr::Trap)?;
    b.call_consuming(&mut store, template, choice).map_err(ExErr::Trap)
}

pub fn precond(ctx: &InterpCtx, code_ref: &str, contract_arg: &[u8]) -> Result<(), ExErr> {
    let (module, template) = split_code_ref(code_ref);
    let comp = ctx.registry.get(module).map_err(ExErr::Trap)?;
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(ExErr::Trap)?;
    match b.call_precond(&mut store, template, contract_arg).map_err(ExErr::Trap)? {
        Ok(()) => Ok(()),
        Err(msg) => Err(ExErr::Reject(format!("precondition failed: {msg}"))),
    }
}
```

Add `pub mod host; pub mod interp;` to `src/lib.rs`.

- [ ] **Step 3: Write the failing metadata test**

`crates/altcanton-execution/tests/metadata.rs`:

```rust
use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{consuming_of, party_list_export, precond, InterpCtx, PartyExport};
use altcanton_execution::builder::PartialTx;
use altcanton_execution::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{ContractId, PartyId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct NoReader;
impl ContractReader for NoReader {
    fn resolve(&self, _: &ContractId) -> Result<ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

fn ctx() -> InterpCtx {
    let reg = ComponentRegistry::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();
    InterpCtx {
        registry: Rc::new(reg),
        reader: Rc::new(NoReader),
        builder: Rc::new(RefCell::new(PartialTx::new(vec![PartyId("alice".into())]))),
        depth: Rc::new(Cell::new(0)),
    }
}

#[test]
fn computes_signatories_and_consuming() {
    let ctx = ctx();
    let args = serde_json::to_vec(&serde_json::json!({"owner":"alice","count":0})).unwrap();
    let sigs = party_list_export(&ctx, "counter#Counter", PartyExport::Signatories, &args, "", &[]).unwrap();
    assert_eq!(sigs, vec![PartyId("alice".into())]);
    assert!(consuming_of(&ctx, "counter#Counter", "Increment").unwrap());
    assert!(precond(&ctx, "counter#Counter", &args).is_ok());
}

#[test]
fn precond_rejects_negative_count() {
    let ctx = ctx();
    let args = serde_json::to_vec(&serde_json::json!({"owner":"alice","count":-1})).unwrap();
    assert!(matches!(precond(&ctx, "counter#Counter", &args), Err(altcanton_execution::interp::ExErr::Reject(_))));
}
```

- [ ] **Step 4: Run the test**

Run: `cargo test -p altcanton-execution --test metadata`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-execution/src/host.rs crates/altcanton-execution/src/interp.rs crates/altcanton-execution/src/lib.rs crates/altcanton-execution/tests/metadata.rs
git commit -m "feat(execution): host plumbing + pure-mode metadata computation"
```

## Task 6: The `ledger::Host` impl + interpreter (create + root/nested exercise) — criterion 1 shape

The heart. Implements the host imports (create/fetch/exercise/log), the re-entrant `run_exercise`, `do_create`, `do_fetch`, `resolve`, the `Interpreter` public API, and the full Counter `Increment` body. `exercise` is written recursion-capable here; the depth limit + a dedicated nesting test come in Task 8.

**Files:**
- Modify: `crates/altcanton-execution/src/host.rs` (add `impl ledger::Host for HostState`)
- Modify: `crates/altcanton-execution/src/interp.rs` (add `resolve`, `do_create`, `do_fetch`, `run_exercise`, `run_choice_body`, `Interpreter`)
- Modify: `guests/counter/src/lib.rs` (real `exercise_choice`)
- Modify: `crates/altcanton-execution/tests/fixtures/counter.wasm` (rebuild)
- Test: `crates/altcanton-execution/tests/interpret.rs`

**Interfaces:**
- Consumes: everything from Tasks 2-5.
- Produces: `Interpreter::{new, with_reader, run_create_command, run_exercise_command}` (Types section). Counter `Increment` creates a successor `Counter{owner, count+1}` and returns the new local contract-id bytes.

- [ ] **Step 1: Add the host import impl to `host.rs`**

```rust
use crate::interp;
use crate::wire::local_cid;

impl ledger::Host for HostState {
    fn create(&mut self, code_ref: String, args: Vec<u8>) -> wasmtime::Result<String> {
        if self.mode == Mode::Pure { return Err(anyhow!("create() forbidden in pure/metadata context")); }
        match interp::do_create(&self.ctx, &code_ref, &args) {
            Ok(id) => Ok(local_cid(id)),
            Err(interp::ExErr::Reject(m)) => Err(anyhow!(m)), // create has no WIT error channel -> trap (aborts tx)
            Err(interp::ExErr::Trap(e)) => Err(e),
        }
    }
    fn fetch(&mut self, cid: String) -> wasmtime::Result<Result<Vec<u8>, String>> {
        if self.mode == Mode::Pure { return Err(anyhow!("fetch() forbidden in pure/metadata context")); }
        let actors = self.current_actors.clone();
        match interp::do_fetch(&self.ctx, &cid, actors) {
            Ok(b) => Ok(Ok(b)),
            Err(interp::ExErr::Reject(m)) => Ok(Err(m)),
            Err(interp::ExErr::Trap(e)) => Err(e),
        }
    }
    fn exercise(&mut self, cid: String, choice: String, arg: Vec<u8>) -> wasmtime::Result<Result<Vec<u8>, String>> {
        if self.mode == Mode::Pure { return Err(anyhow!("exercise() forbidden in pure/metadata context")); }
        let value: serde_json::Value = match serde_json::from_slice(&arg) {
            Ok(v) => v, Err(e) => return Err(anyhow!("bad choice arg json: {e}")),
        };
        match interp::run_exercise(&self.ctx, &cid, &choice, value) {
            Ok(b) => Ok(Ok(b)),
            Err(interp::ExErr::Reject(m)) => Ok(Err(m)),
            Err(interp::ExErr::Trap(e)) => Err(e),
        }
    }
    fn log(&mut self, msg: String) -> wasmtime::Result<()> { eprintln!("[guest] {msg}"); Ok(()) }
}
```

- [ ] **Step 2: Add the interpreter core to `interp.rs`**

```rust
use crate::host::{fresh_store, Contract, Mode};
use crate::wire::parse_ref;
use altcanton_model::transaction::{ContractRef, Transaction};
use altcanton_model::{CodeRef, ContractId};
use crate::reader::ReadError;

struct Resolved { target: ContractRef, code_ref: CodeRef, arguments: serde_json::Value }

fn resolve(ctx: &InterpCtx, cid: &str) -> Result<Resolved, ExErr> {
    let target = parse_ref(cid);
    match &target {
        ContractRef::Local(id) => {
            let b = ctx.builder.borrow();
            let lc = b.local(*id).ok_or_else(|| ExErr::Reject(format!("unknown local contract {cid}")))?;
            Ok(Resolved { target: target.clone(), code_ref: lc.code_ref.clone(), arguments: lc.arguments.clone() })
        }
        ContractRef::Existing(id) => match ctx.reader.resolve(id) {
            Ok(rc) => Ok(Resolved { target: target.clone(), code_ref: rc.code_ref, arguments: rc.arguments }),
            Err(ReadError::NotFound) => Err(ExErr::Reject(format!("contract not found: {cid}"))),
            Err(ReadError::Backend(e)) => Err(ExErr::Trap(anyhow!("reader backend: {e}"))),
        },
    }
}

pub fn do_create(ctx: &InterpCtx, code_ref: &str, args: &[u8]) -> Result<altcanton_model::LocalId, ExErr> {
    let value: serde_json::Value = serde_json::from_slice(args)
        .map_err(|e| ExErr::Trap(anyhow!("bad create args json: {e}")))?;
    precond(ctx, code_ref, args)?;
    let sigs = party_list_export(ctx, code_ref, PartyExport::Signatories, args, "", &[])?;
    let obs = party_list_export(ctx, code_ref, PartyExport::Observers, args, "", &[])?;
    Ok(ctx.builder.borrow_mut().record_create(CodeRef(code_ref.to_string()), value, sigs, obs))
}

pub fn do_fetch(ctx: &InterpCtx, cid: &str, actors: Vec<PartyId>) -> Result<Vec<u8>, ExErr> {
    let r = resolve(ctx, cid)?;
    let bytes = serde_json::to_vec(&r.arguments).map_err(|e| ExErr::Trap(anyhow!("{e}")))?;
    ctx.builder.borrow_mut().record_fetch(r.target, actors);
    Ok(bytes)
}

pub fn run_exercise(ctx: &InterpCtx, cid: &str, choice: &str, arg: serde_json::Value) -> Result<Vec<u8>, ExErr> {
    let d = ctx.depth.get();
    if d >= MAX_DEPTH { return Err(ExErr::Trap(anyhow!("max exercise depth {MAX_DEPTH} exceeded"))); }
    ctx.depth.set(d + 1);
    let out = (|| {
        let r = resolve(ctx, cid)?;
        let code_ref = r.code_ref.0.clone();
        let template = crate::wire::split_code_ref(&code_ref).1.to_string();
        let arg_bytes = serde_json::to_vec(&arg).map_err(|e| ExErr::Trap(anyhow!("{e}")))?;
        let contract_bytes = serde_json::to_vec(&r.arguments).map_err(|e| ExErr::Trap(anyhow!("{e}")))?;
        let consuming = consuming_of(ctx, &code_ref, choice)?;
        let actors = party_list_export(ctx, &code_ref, PartyExport::Controllers, &contract_bytes, choice, &arg_bytes)?;
        let cobs = party_list_export(ctx, &code_ref, PartyExport::ChoiceObservers, &contract_bytes, choice, &arg_bytes)?;
        ctx.builder.borrow_mut().push_frame();
        let body = run_choice_body(ctx, &code_ref, &template, &contract_bytes, choice, &arg_bytes, actors.clone());
        let consequences = ctx.builder.borrow_mut().pop_frame();
        let result_bytes = body?;
        ctx.builder.borrow_mut().record_exercise(r.target, choice.to_string(), actors, cobs, arg, consuming, consequences);
        Ok(result_bytes)
    })();
    ctx.depth.set(d);
    out
}

fn run_choice_body(ctx: &InterpCtx, code_ref: &str, template: &str, contract_arg: &[u8],
    choice: &str, choice_arg: &[u8], actors: Vec<PartyId>) -> Result<Vec<u8>, ExErr> {
    let (module, _t) = crate::wire::split_code_ref(code_ref);
    let comp = ctx.registry.get(module).map_err(ExErr::Trap)?;
    let mut store = fresh_store(ctx, Mode::Update, actors);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(ExErr::Trap)?;
    match b.call_exercise_choice(&mut store, template, contract_arg, choice, choice_arg).map_err(ExErr::Trap)? {
        Ok(bytes) => Ok(bytes),
        Err(msg) => Err(ExErr::Reject(msg)),
    }
}

struct EmptyReader;
impl ContractReader for EmptyReader {
    fn resolve(&self, _: &ContractId) -> Result<crate::reader::ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

pub struct Interpreter { registry: Rc<ComponentRegistry>, reader: Rc<dyn ContractReader> }

impl Interpreter {
    pub fn new(components: Vec<(String, std::path::PathBuf)>) -> anyhow::Result<Self> {
        Ok(Self { registry: Rc::new(ComponentRegistry::new(components)?), reader: Rc::new(EmptyReader) })
    }
    pub fn with_reader(mut self, reader: Rc<dyn ContractReader>) -> Self { self.reader = reader; self }

    fn start(&self, submitters: Vec<PartyId>) -> (InterpCtx, Rc<RefCell<PartialTx>>) {
        let builder = Rc::new(RefCell::new(PartialTx::new(submitters)));
        builder.borrow_mut().push_frame(); // root frame
        let ctx = InterpCtx { registry: self.registry.clone(), reader: self.reader.clone(),
            builder: builder.clone(), depth: Rc::new(Cell::new(0)) };
        (ctx, builder)
    }
    fn finish(ctx: InterpCtx, builder: Rc<RefCell<PartialTx>>) -> Result<Transaction, ExErr> {
        drop(ctx);
        Rc::try_unwrap(builder).map_err(|_| ExErr::Trap(anyhow!("builder still shared")))
            .map(|c| c.into_inner().finish())
    }

    pub fn run_create_command(&self, submitters: Vec<PartyId>, code_ref: &str, args: serde_json::Value) -> Result<Transaction, ExErr> {
        let (ctx, builder) = self.start(submitters);
        let bytes = serde_json::to_vec(&args).map_err(|e| ExErr::Trap(anyhow!("{e}")))?;
        do_create(&ctx, code_ref, &bytes)?;
        Self::finish(ctx, builder)
    }
    pub fn run_exercise_command(&self, submitters: Vec<PartyId>, target: &str, choice: &str, arg: serde_json::Value) -> Result<Transaction, ExErr> {
        let (ctx, builder) = self.start(submitters);
        run_exercise(&ctx, target, choice, arg)?;
        Self::finish(ctx, builder)
    }
}
```

- [ ] **Step 3: Implement `Increment`'s body on the model layer**

In `guests/counter/src/lib.rs`, replace the stubbed `Increment::exercise` (from Task 1) with the real body — it creates a successor `Counter` via the typed `ac::create` helper and returns its contract-id bytes. The `Guest` dispatch `match` is unchanged.

```rust
impl Choice for Increment {
    type Tpl = Counter;
    const NAME: &'static str = "Increment";
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<Vec<u8>, String> {
        let next = Counter { owner: t.owner, count: t.count + 1 };
        Ok(ac::create(l, &next).into_bytes())
    }
}
```

Rebuild: `just build-guests`.

- [ ] **Step 4: Write the failing interpret test (criterion 1 shape)**

`crates/altcanton-execution/tests/interpret.rs`:

```rust
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::{Action, ContractRef};
use altcanton_model::PartyId;
use serde_json::json;
use std::rc::Rc;

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
}

#[test]
fn create_command_yields_root_create() {
    let tx = interp().run_create_command(vec![PartyId("alice".into())], "counter#Counter", json!({"owner":"alice","count":0})).unwrap();
    assert_eq!(tx.roots.len(), 1);
    match &tx.roots[0] {
        Action::Create(c) => { assert_eq!(c.signatories, vec![PartyId("alice".into())]); assert_eq!(c.arguments, json!({"owner":"alice","count":0})); }
        _ => panic!("expected create"),
    }
}

#[test]
fn increment_yields_consuming_exercise_with_create_consequence() {
    let mut reader = InMemoryContracts::new();
    reader.insert("7#0", "counter#Counter", json!({"owner":"alice","count":4}), &["alice"], &[]);
    let tx = interp().with_reader(Rc::new(reader))
        .run_exercise_command(vec![PartyId("alice".into())], "7#0", "Increment", json!(null)).unwrap();
    assert_eq!(tx.roots.len(), 1);
    match &tx.roots[0] {
        Action::Exercise(ex) => {
            assert!(ex.consuming);
            assert_eq!(ex.actors, vec![PartyId("alice".into())]);
            assert_eq!(ex.target, ContractRef::Existing(altcanton_model::ContractId("7#0".into())));
            assert_eq!(ex.consequences.len(), 1);
            match &ex.consequences[0] {
                Action::Create(c) => assert_eq!(c.arguments, json!({"owner":"alice","count":5})),
                _ => panic!("expected create consequence"),
            }
        }
        _ => panic!("expected exercise root"),
    }
}
```

- [ ] **Step 5: Run the test**

Run: `cargo test -p altcanton-execution --test interpret`
Expected: PASS. Both the create-only path and the root-exercise-with-create-consequence path produce the correct tree.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-execution/src/host.rs crates/altcanton-execution/src/interp.rs guests/counter crates/altcanton-execution/tests/fixtures/counter.wasm crates/altcanton-execution/tests/interpret.rs
git commit -m "feat(execution): host imports + re-entrant interpreter (create + exercise)"
```

## Task 7: Value-dependent branching via `fetch` — criterion 2

A second guest `iou` whose choice `fetch`es another contract and branches its consequences on a decoded field — the property pure-emit cannot provide.

**Files:**
- Create: `guests/iou/Cargo.toml`, `guests/iou/src/lib.rs`, `guests/iou/src/bindings.rs`
- Create: `crates/altcanton-execution/tests/fixtures/iou.wasm`
- Modify: `justfile` (`build-guests` builds `iou`)
- Test: `crates/altcanton-execution/tests/branching.rs`

**Interfaces:**
- Produces: `iou` component, template `Iou` with args `{"owner": String, "amount": i64}`; choice `FetchAndFlag` with arg `{"other": "<contract-id>"}` (non-consuming); its body fetches `other`, and creates `Iou{owner, amount: 999}` if `other.amount > self.amount`, else `Iou{owner, amount: 0}`.

- [ ] **Step 1: Create the `iou` guest**

`guests/iou/Cargo.toml` — identical to `guests/counter/Cargo.toml` but `name = "iou-guest"` (same `altcanton-contract` dependency and `[package.metadata.component]` block). `guests/iou/src/lib.rs` — written on the model layer. The choice body uses the typed `ac::fetch::<Iou>` helper (a fetch import + decode) and branches on the fetched amount:

```rust
#[allow(warnings)]
mod bindings;
use bindings::Guest;
use bindings::alt::contract::ledger as imports;
use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Iou { pub owner: String, pub amount: i64 }
impl Template for Iou {
    const CODE_REF: &'static str = "iou#Iou";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
#[derive(Serialize, Deserialize)]
pub struct FetchAndFlag { pub other: String }
impl Choice for FetchAndFlag {
    type Tpl = Iou;
    const NAME: &'static str = "FetchAndFlag";
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Iou) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, me: Iou) -> Result<Vec<u8>, String> {
        let other: Iou = ac::fetch(l, &self.other)?;              // fetch import + decode; ? propagates a Reject
        let amount = if other.amount > me.amount { 999 } else { 0 };
        Ok(ac::create(l, &Iou { owner: me.owner, amount }).into_bytes())
    }
}

struct HostLedger;
impl Ledger for HostLedger {
    fn create(&self, code_ref: &str, args: &[u8]) -> String { imports::create(code_ref, args) }
    fn fetch(&self, cid: &str) -> Result<Vec<u8>, String> { imports::fetch(cid) }
    fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String> { imports::exercise(cid, choice, arg) }
    fn log(&self, msg: &str) { imports::log(msg) }
}

struct Component;
impl Guest for Component {
    fn exercise_choice(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String> {
        match (t.as_str(), c.as_str()) { ("Iou", "FetchAndFlag") => ac::run_choice::<FetchAndFlag>(&HostLedger, &ca, &a), _ => Err(format!("no choice {c} on {t}")) }
    }
    fn signatories(t: String, ca: Vec<u8>) -> Vec<String> { match t.as_str() { "Iou" => ac::tpl_signatories::<Iou>(&ca), _ => vec![] } }
    fn observers(_t: String, _ca: Vec<u8>) -> Vec<String> { vec![] }
    fn controllers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> { match (t.as_str(), c.as_str()) { ("Iou", "FetchAndFlag") => ac::choice_controllers::<FetchAndFlag>(&ca, &a), _ => vec![] } }
    fn choice_observers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> { match (t.as_str(), c.as_str()) { ("Iou", "FetchAndFlag") => ac::choice_observers_of::<FetchAndFlag>(&ca, &a), _ => vec![] } }
    fn consuming(t: String, c: String) -> bool { match (t.as_str(), c.as_str()) { ("Iou", "FetchAndFlag") => ac::choice_consuming::<FetchAndFlag>(), _ => false } }
    fn precond(t: String, ca: Vec<u8>) -> Result<(), String> { match t.as_str() { "Iou" => ac::tpl_precond::<Iou>(&ca), _ => Ok(()) } }
}
bindings::export!(Component with_types_in bindings);
```

Add to `build-guests`:

```
    cd guests/iou && cargo component build --release
    cp guests/iou/target/wasm32-wasip1/release/iou_guest.wasm crates/altcanton-execution/tests/fixtures/iou.wasm
```

Run `just build-guests`.

- [ ] **Step 2: Write the failing test**

`crates/altcanton-execution/tests/branching.rs`:

```rust
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::PartyId;
use serde_json::json;
use std::rc::Rc;

fn run(other_id: &str, other_amount: i64) -> altcanton_model::transaction::Transaction {
    let mut r = InMemoryContracts::new();
    r.insert("1#0", "iou#Iou", json!({"owner":"alice","amount":10}), &["alice"], &[]);
    r.insert(other_id, "iou#Iou", json!({"owner":"bob","amount":other_amount}), &["bob"], &[]);
    Interpreter::new(vec![("iou".into(), "tests/fixtures/iou.wasm".into())]).unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], "1#0", "FetchAndFlag", json!({"other": other_id})).unwrap()
}

fn created_amount(tx: &altcanton_model::transaction::Transaction) -> i64 {
    match &tx.roots[0] {
        Action::Exercise(ex) => {
            assert!(matches!(ex.consequences[0], Action::Fetch(_)), "fetch recorded first");
            match &ex.consequences[1] { Action::Create(c) => c.arguments["amount"].as_i64().unwrap(), _ => panic!() }
        }
        _ => panic!("expected exercise"),
    }
}

#[test]
fn branches_on_fetched_amount() {
    assert_eq!(created_amount(&run("2#0", 50)), 999); // other bigger
    assert_eq!(created_amount(&run("3#0", 5)), 0);     // other smaller
}
```

- [ ] **Step 3: Run the test**

Run: `cargo test -p altcanton-execution --test branching`
Expected: PASS — the two runs differ solely because the guest read a fetched field mid-execution.

- [ ] **Step 4: Commit**

```bash
git add guests/iou justfile crates/altcanton-execution/tests/fixtures/iou.wasm crates/altcanton-execution/tests/branching.rs
git commit -m "feat(execution): value-dependent branching via fetch (criterion 2)"
```

## Task 8: Nested exercise + depth limit — criterion 3

Adds two Counter choices: `IncrementOther` (exercises `Increment` on another Counter → nested `CONSEQUENCE` subtree + threaded result) and `Recur` (self-recursive, to prove the depth guard traps).

**Files:**
- Modify: `guests/counter/src/lib.rs` (add `IncrementOther`, `Recur`)
- Modify: `crates/altcanton-execution/tests/fixtures/counter.wasm` (rebuild)
- Test: `crates/altcanton-execution/tests/nesting.rs`

**Interfaces:**
- Produces: Counter choice `IncrementOther` arg `{"other":"<cid>"}` (non-consuming) → exercises `Increment` on `other`, returns the nested result bytes; choice `Recur` (non-consuming) → creates a local `Counter` and exercises `Recur` on it (unbounded, to hit `MAX_DEPTH`).

- [ ] **Step 1: Extend the Counter guest**

Add two more `Choice` types in `guests/counter/src/lib.rs` on the model layer. `IncrementOther` exercises `Increment` on another Counter (nested subtree, threaded result); `Recur` creates a local child and exercises `Recur` on it (unbounded → hits `MAX_DEPTH`). Both use the typed `ac::exercise`/`ac::create` helpers:

```rust
#[derive(Serialize, Deserialize)]
pub struct IncrementOther { pub other: String }
impl Choice for IncrementOther {
    type Tpl = Counter;
    const NAME: &'static str = "IncrementOther";
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, _t: Counter) -> Result<Vec<u8>, String> {
        ac::exercise(l, &self.other, &Increment)      // nested exercise; result threaded back
    }
}

#[derive(Serialize, Deserialize)]
pub struct Recur;
impl Choice for Recur {
    type Tpl = Counter;
    const NAME: &'static str = "Recur";
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<Vec<u8>, String> {
        let child = ac::create(l, &Counter { owner: t.owner, count: t.count });
        ac::exercise(l, &child, &Recur)               // unbounded recursion
    }
}
```

Add match arms for both choices to every dispatch method in `impl Guest for Component` (`exercise_choice`, `controllers`, `choice_observers`, `consuming` — all keyed `("Counter", "IncrementOther")` / `("Counter", "Recur")`), following the `Increment` pattern. Rebuild: `just build-guests`.

- [ ] **Step 2: Write the failing test**

`crates/altcanton-execution/tests/nesting.rs`:

```rust
use altcanton_execution::interp::{ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Action;
use altcanton_model::PartyId;
use serde_json::json;
use std::rc::Rc;

#[test]
fn nested_exercise_builds_subtree_and_threads_result() {
    let mut r = InMemoryContracts::new();
    r.insert("5#0", "counter#Counter", json!({"owner":"alice","count":0}), &["alice"], &[]); // outer
    r.insert("6#0", "counter#Counter", json!({"owner":"alice","count":40}), &["alice"], &[]); // other
    let tx = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], "5#0", "IncrementOther", json!({"other":"6#0"})).unwrap();
    match &tx.roots[0] {
        Action::Exercise(outer) => {
            assert_eq!(outer.consequences.len(), 1);
            match &outer.consequences[0] {
                Action::Exercise(inner) => {
                    assert_eq!(inner.target, altcanton_model::transaction::ContractRef::Existing(altcanton_model::ContractId("6#0".into())));
                    match &inner.consequences[0] { Action::Create(c) => assert_eq!(c.arguments["count"], 41), _ => panic!() }
                }
                _ => panic!("expected nested exercise"),
            }
        }
        _ => panic!("expected outer exercise"),
    }
}

#[test]
fn unbounded_recursion_traps_at_depth_limit() {
    let mut r = InMemoryContracts::new();
    r.insert("9#0", "counter#Counter", json!({"owner":"alice","count":0}), &["alice"], &[]);
    let err = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], "9#0", "Recur", json!(null)).unwrap_err();
    assert!(matches!(err, ExErr::Trap(_)));
}
```

- [ ] **Step 3: Run the test**

Run: `cargo test -p altcanton-execution --test nesting`
Expected: PASS — nested subtree built with the child result threaded back; unbounded recursion trapped by `MAX_DEPTH`.

- [ ] **Step 4: Commit**

```bash
git add guests/counter crates/altcanton-execution/tests/fixtures/counter.wasm crates/altcanton-execution/tests/nesting.rs
git commit -m "feat(execution): nested exercise + depth guard (criterion 3)"
```

## Task 9: Metadata purity is enforced — criterion 4

A `probes` guest whose `Naughty` template's `signatories` export calls `create`; computing it (Pure mode) must **trap**.

**Files:**
- Create: `guests/probes/Cargo.toml`, `guests/probes/src/lib.rs`, `guests/probes/src/bindings.rs`
- Create: `crates/altcanton-execution/tests/fixtures/probes.wasm`
- Modify: `justfile` (`build-guests` builds `probes`)
- Test: `crates/altcanton-execution/tests/purity.rs`

**Interfaces:**
- Produces: `probes` component with template `Naughty` whose `signatories` bypasses the trait and calls the raw `imports::create` (illegal in pure context) and template `Ticker`/choice `Tick` (used by Task 10).

- [ ] **Step 1: Create the `probes` guest**

`guests/probes/Cargo.toml` — as the others but `name = "probes-guest"` (same `altcanton-contract` dependency). `guests/probes/src/lib.rs` — the `Ticker` template/choice are written on the model layer; the `Naughty` `signatories` **deliberately bypasses the trait** and calls the raw import to prove host-side enforcement (the well-behaved `Template::signatories` has no `Ledger`, so this is the only way to even attempt an effect):

```rust
#[allow(warnings)]
mod bindings;
use bindings::Guest;
use bindings::alt::contract::ledger as imports;
use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Ticker { pub owner: String, pub seq: i64 }
impl Template for Ticker {
    const CODE_REF: &'static str = "probes#Ticker";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
#[derive(Serialize, Deserialize)]
pub struct Tick;
static mut SEQ: i64 = 0;
impl Choice for Tick {
    type Tpl = Ticker;
    const NAME: &'static str = "Tick";
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<Vec<u8>, String> {
        let n = unsafe { SEQ += 1; SEQ };                        // mutable global; Task 10 asserts no leak across calls
        Ok(ac::create(l, &Ticker { owner: t.owner, seq: n }).into_bytes())
    }
}

struct HostLedger;
impl Ledger for HostLedger {
    fn create(&self, code_ref: &str, args: &[u8]) -> String { imports::create(code_ref, args) }
    fn fetch(&self, cid: &str) -> Result<Vec<u8>, String> { imports::fetch(cid) }
    fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String> { imports::exercise(cid, choice, arg) }
    fn log(&self, msg: &str) { imports::log(msg) }
}

struct Component;
impl Guest for Component {
    fn exercise_choice(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String> {
        match (t.as_str(), c.as_str()) { ("Ticker", "Tick") => ac::run_choice::<Tick>(&HostLedger, &ca, &a), _ => Err(format!("no choice {c} on {t}")) }
    }
    fn signatories(t: String, ca: Vec<u8>) -> Vec<String> {
        match t.as_str() {
            "Ticker" => ac::tpl_signatories::<Ticker>(&ca),
            // Adversarial: bypass the trait and cause a ledger effect from a pure export. The host MUST trap this.
            "Naughty" => { let _ = imports::create("probes#Naughty", &ca); vec!["alice".into()] }
            _ => vec![],
        }
    }
    fn observers(_t: String, _ca: Vec<u8>) -> Vec<String> { vec![] }
    fn controllers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> { match (t.as_str(), c.as_str()) { ("Ticker", "Tick") => ac::choice_controllers::<Tick>(&ca, &a), _ => vec![] } }
    fn choice_observers(_t: String, _ca: Vec<u8>, _c: String, _a: Vec<u8>) -> Vec<String> { vec![] }
    fn consuming(t: String, c: String) -> bool { match (t.as_str(), c.as_str()) { ("Ticker", "Tick") => ac::choice_consuming::<Tick>(), _ => false } }
    fn precond(t: String, ca: Vec<u8>) -> Result<(), String> { match t.as_str() { "Ticker" => ac::tpl_precond::<Ticker>(&ca), _ => Ok(()) } }
}
bindings::export!(Component with_types_in bindings);
```

Add the `probes` build+copy lines to `build-guests`, then `just build-guests`.

- [ ] **Step 2: Write the failing test**

`crates/altcanton-execution/tests/purity.rs`:

```rust
use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{party_list_export, ExErr, InterpCtx, PartyExport};
use altcanton_execution::builder::PartialTx;
use altcanton_execution::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{ContractId, PartyId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct NoReader;
impl ContractReader for NoReader {
    fn resolve(&self, _: &ContractId) -> Result<ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

#[test]
fn impure_signatories_traps() {
    let reg = ComponentRegistry::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap();
    let ctx = InterpCtx {
        registry: Rc::new(reg), reader: Rc::new(NoReader),
        builder: Rc::new(RefCell::new(PartialTx::new(vec![PartyId("alice".into())]))),
        depth: Rc::new(Cell::new(0)),
    };
    let args = serde_json::to_vec(&serde_json::json!({"owner":"alice","seq":0})).unwrap();
    let r = party_list_export(&ctx, "probes#Naughty", PartyExport::Signatories, &args, "", &[]);
    assert!(matches!(r, Err(ExErr::Trap(_))), "impure metadata must trap");
}
```

- [ ] **Step 3: Run the test**

Run: `cargo test -p altcanton-execution --test purity`
Expected: PASS — the Pure-mode `create` import returns `Err(anyhow!)`, trapping the guest.

- [ ] **Step 4: Commit**

```bash
git add guests/probes justfile crates/altcanton-execution/tests/fixtures/probes.wasm crates/altcanton-execution/tests/purity.rs
git commit -m "feat(execution): enforce metadata purity via pure/update split (criterion 4)"
```

## Task 10: Determinism — criterion 5

Same command interpreted twice yields byte-identical transactions, and a guest with a mutable global does not leak state across calls (fresh instance per call).

**Files:**
- Test: `crates/altcanton-execution/tests/determinism.rs` (reuses `probes` `Ticker` from Task 9)

**Interfaces:**
- Consumes: `probes#Ticker` (uses `static mut SEQ`).

- [ ] **Step 1: Write the failing test**

`crates/altcanton-execution/tests/determinism.rs`:

```rust
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::PartyId;
use serde_json::json;
use std::rc::Rc;

fn tick() -> altcanton_model::transaction::Transaction {
    let mut r = InMemoryContracts::new();
    r.insert("1#0", "probes#Ticker", json!({"owner":"alice","seq":0}), &["alice"], &[]);
    Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(vec![PartyId("alice".into())], "1#0", "Tick", json!(null)).unwrap()
}

#[test]
fn two_runs_are_byte_identical() {
    let a = serde_json::to_vec(&tick()).unwrap();
    let b = serde_json::to_vec(&tick()).unwrap();
    assert_eq!(a, b, "interpretation must be deterministic");
}

#[test]
fn mutable_global_does_not_leak_across_calls() {
    // If the wasm instance were reused, the second Tick's SEQ would be 2, not 1.
    let t = tick();
    match &t.roots[0] {
        altcanton_model::transaction::Action::Exercise(ex) => match &ex.consequences[0] {
            altcanton_model::transaction::Action::Create(c) => assert_eq!(c.arguments["seq"], 1),
            _ => panic!(),
        },
        _ => panic!(),
    }
}
```

Note: this exercises the `probes` `("Ticker", "Tick")` dispatch arm added in Task 9 (`Tick` is non-consuming, controlled by `owner`).

- [ ] **Step 2: Run the test**

Run: `cargo test -p altcanton-execution --test determinism`
Expected: PASS — identical bytes across runs; `seq == 1` both times proves the fresh-instance guarantee.

- [ ] **Step 3: Commit**

```bash
git add crates/altcanton-execution/tests/determinism.rs
git commit -m "test(execution): determinism + no global leak (criterion 5)"
```

## Task 11: Produced transactions pass Layer 1 validation — criterion 1 (offline)

Proves the interpreter's output is a *legal* Layer 1 transaction using the sync `altcanton_validation::validate` against `InMemoryContracts` (which implements `LedgerStore`) — no Neo4j needed.

**Files:**
- Test: `crates/altcanton-execution/tests/validation.rs`

**Interfaces:**
- Consumes: `Interpreter`, `InMemoryContracts` (as `LedgerStore`), `altcanton_validation::validate`.

- [ ] **Step 1: Write the failing test**

`crates/altcanton-execution/tests/validation.rs`:

```rust
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::PartyId;
use altcanton_validation::validate;
use serde_json::json;
use std::rc::Rc;

#[test]
fn counter_increment_validates() {
    let mut reader = InMemoryContracts::new();
    reader.insert("7#0", "counter#Counter", json!({"owner":"alice","count":4}), &["alice"], &[]);
    let store = reader; // one fake serves both reads and validation
    // interpret against a clone of the same facts
    let mut r2 = InMemoryContracts::new();
    r2.insert("7#0", "counter#Counter", json!({"owner":"alice","count":4}), &["alice"], &[]);
    let tx = Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Rc::new(r2))
        .run_exercise_command(vec![PartyId("alice".into())], "7#0", "Increment", json!(null)).unwrap();
    validate(&tx, &store).expect("interpreter output must be a valid Layer 1 transaction");
}
```

- [ ] **Step 2: Run the test**

Run: `cargo test -p altcanton-execution --test validation`
Expected: PASS — consistency (target `7#0` active, consumed once) and authorization (create signatories ⊆ scope) both hold.

- [ ] **Step 3: Commit**

```bash
git add crates/altcanton-execution/tests/validation.rs
git commit -m "test(execution): interpreter output passes Layer 1 validation (criterion 1)"
```

## Task 12: Additive `resolve_contract` read on `altcanton-store`

The `LedgerStore` port exposes only `{status, signatories, observers}`; the interpreter also needs a committed contract's `code_ref` + `create_arguments`. Add a read-only async method on `Neo4jStore` that returns them. **Additive Layer 1 change — no existing signature altered.**

**Files:**
- Modify: `crates/altcanton-store/src/reads.rs` (add `ContractRow` + `Neo4jStore::resolve_contract`)
- Modify: `crates/altcanton-store/src/lib.rs` (re-export `ContractRow`)
- Test: `crates/altcanton-store/tests/` (add a resolve test alongside existing store integration tests, testcontainers)

**Interfaces:**
- Produces: `altcanton_store::ContractRow { code_ref: String, arguments: serde_json::Value, signatories: Vec<String>, observers: Vec<String>, active: bool }` and `Neo4jStore::resolve_contract(&self, id: &ContractId) -> Result<Option<ContractRow>, StoreError>` (async).

- [ ] **Step 1: Write the read (mirror existing query style)**

First **read `crates/altcanton-store/src/{schema,commit,reads}.rs`** and confirm the exact property names on `Created` (the code-ref property, per Layer 1 §5, is `template_name`; create arguments are stored as a JSON string, e.g. `create_arguments`) and the `Party` id property, and the neo4rs row-extraction idiom already used (neo4rs 0.8: `graph.execute(query)`, `RowStream::next(&graph).await`, `row.get::<T>("col")`). Then add to `reads.rs`, matching that idiom exactly:

```rust
#[derive(Debug, Clone)]
pub struct ContractRow {
    pub code_ref: String,
    pub arguments: serde_json::Value,
    pub signatories: Vec<String>,
    pub observers: Vec<String>,
    pub active: bool,
}

impl Neo4jStore {
    pub async fn resolve_contract(&self, id: &ContractId) -> Result<Option<ContractRow>, StoreError> {
        // Confirm property/edge/label names against schema.rs before finalizing.
        let cy = "MATCH (c:Created {contract_id: $id}) \
                  OPTIONAL MATCH (c)<-[cons:CONSUMES]-() \
                  OPTIONAL MATCH (c)-[:SIGNATORY]->(s:Party) \
                  OPTIONAL MATCH (c)-[:OBSERVER]->(o:Party) \
                  RETURN c.template_name AS code_ref, c.create_arguments AS args, \
                         count(cons) = 0 AS active, \
                         collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs";
        let mut stream = self.graph.execute(neo4rs::query(cy).param("id", id.0.clone()))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
        let row = match stream.next().await.map_err(|e| StoreError::Backend(e.to_string()))? {
            Some(r) => r, None => return Ok(None),
        };
        let code_ref: String = row.get("code_ref").map_err(|e| StoreError::Backend(e.to_string()))?;
        let args_str: String = row.get("args").map_err(|e| StoreError::Backend(e.to_string()))?;
        let active: bool = row.get("active").map_err(|e| StoreError::Backend(e.to_string()))?;
        let signatories: Vec<String> = row.get("sigs").map_err(|e| StoreError::Backend(e.to_string()))?;
        let observers: Vec<String> = row.get("obs").map_err(|e| StoreError::Backend(e.to_string()))?;
        let arguments = serde_json::from_str(&args_str).map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(Some(ContractRow { code_ref, arguments, signatories, observers, active }))
    }
}
```

Re-export `ContractRow` from `crates/altcanton-store/src/lib.rs` (add to the existing `pub use reads::...` line). Note: `.execute(...).next().await` here is the non-transaction stream form; match whatever the sibling `snapshot_for` uses (if it uses `graph.execute` outside a txn, mirror it exactly).

- [ ] **Step 2: Write the failing testcontainers test**

Mirror the existing store integration test setup (testcontainers Neo4j + `bootstrap`). After committing a transaction that creates a contract (reuse `altcanton_testkit::generators` or a hand-built single-create `Transaction`), assert `resolve_contract` returns its `code_ref`/`arguments`/`active=true`, and returns `None` for an unknown id. (Copy the container-bring-up boilerplate verbatim from the adjacent store test file.)

- [ ] **Step 3: Run the test**

Run: `cargo test -p altcanton-store resolve_contract -- --nocapture` (needs Docker)
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add crates/altcanton-store/src/reads.rs crates/altcanton-store/src/lib.rs crates/altcanton-store/tests
git commit -m "feat(store): additive resolve_contract read (code_ref + arguments)"
```

## Task 13: Neo4j reader adapter + end-to-end via `validate_and_commit` — criterion 1 (real store)

A `ContractReader` backed by `Neo4jStore`, bridging its async read into the synchronous import path with `block_in_place` + `block_on`. Then a full e2e: create → commit → increment → commit against a real Neo4j.

**Files:**
- Create: `crates/altcanton-execution/src/neo4j.rs`
- Modify: `crates/altcanton-execution/src/lib.rs` (add `pub mod neo4j;`)
- Test: `crates/altcanton-execution/tests/e2e.rs` (testcontainers)

**Interfaces:**
- Produces: `neo4j::Neo4jReader::new(store: Rc<altcanton_store::Neo4jStore>, handle: tokio::runtime::Handle) -> Self` implementing `ContractReader`.

- [ ] **Step 1: Write the adapter**

`crates/altcanton-execution/src/neo4j.rs`:

```rust
use crate::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{CodeRef, ContractId, PartyId};
use altcanton_store::Neo4jStore;
use std::rc::Rc;

pub struct Neo4jReader {
    store: Rc<Neo4jStore>,
    handle: tokio::runtime::Handle,
}

impl Neo4jReader {
    pub fn new(store: Rc<Neo4jStore>, handle: tokio::runtime::Handle) -> Self { Self { store, handle } }
}

impl ContractReader for Neo4jReader {
    fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError> {
        // Sync import path bridging to the async store: requires a multi-thread runtime.
        let row = tokio::task::block_in_place(|| self.handle.block_on(self.store.resolve_contract(id)))
            .map_err(|e| ReadError::Backend(format!("{e:?}")))?;
        match row {
            None => Err(ReadError::NotFound),
            Some(r) => Ok(ResolvedContract {
                code_ref: CodeRef(r.code_ref),
                arguments: r.arguments,
                signatories: r.signatories.into_iter().map(PartyId).collect(),
                observers: r.observers.into_iter().map(PartyId).collect(),
                active: r.active,
            }),
        }
    }
}
```

Add `pub mod neo4j;` to `src/lib.rs`.

- [ ] **Step 2: Write the failing e2e test**

`crates/altcanton-execution/tests/e2e.rs` — use `#[tokio::test(flavor = "multi_thread")]` (required for `block_in_place`). Copy the testcontainers Neo4j bring-up from the Layer 1 store/ledger integration tests.

```rust
use altcanton_execution::interp::Interpreter;
use altcanton_execution::neo4j::Neo4jReader;
use altcanton_ledger::validate_and_commit;
use altcanton_model::{ContractId, PartyId};
use altcanton_store::Neo4jStore;
use serde_json::json;
use std::rc::Rc;

#[tokio::test(flavor = "multi_thread")]
async fn create_then_increment_commits_against_neo4j() {
    // --- bring up Neo4j via testcontainers exactly as the Layer 1 store tests do; obtain (uri,user,pass) ---
    let store = Rc::new(Neo4jStore::connect(&uri, &user, &pass).await.unwrap());
    store.bootstrap().await.unwrap();

    let interp = || Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();

    // 1. create a Counter and commit it
    let create_tx = interp().run_create_command(vec![PartyId("alice".into())], "counter#Counter", json!({"owner":"alice","count":0})).unwrap();
    let committed = validate_and_commit(&store, &create_tx).await.unwrap();
    let (_local, cid): (_, ContractId) = committed.contract_ids[0].clone();

    // 2. increment the committed Counter, reading it back from Neo4j, and commit
    let reader = Rc::new(Neo4jReader::new(store.clone(), tokio::runtime::Handle::current()));
    let inc_tx = interp().with_reader(reader)
        .run_exercise_command(vec![PartyId("alice".into())], &cid.0, "Increment", json!(null)).unwrap();
    let committed2 = validate_and_commit(&store, &inc_tx).await.unwrap();
    assert_eq!(committed2.contract_ids.len(), 1); // the successor Counter{count:1}
}
```

- [ ] **Step 3: Run the test**

Run: `cargo test -p altcanton-execution --test e2e -- --nocapture` (needs Docker)
Expected: PASS — the interpreter reads a committed contract from Neo4j and its output commits, closing criterion 1 against the real store.

- [ ] **Step 4: Commit**

```bash
git add crates/altcanton-execution/src/neo4j.rs crates/altcanton-execution/src/lib.rs crates/altcanton-execution/tests/e2e.rs
git commit -m "feat(execution): Neo4j reader adapter + e2e via validate_and_commit"
```

## Task 14: Full-suite verification, docs, and branch finish

**Files:**
- Modify: `CHANGELOG.md` (create if absent)
- Modify: `justfile` (ensure `build-guests` is documented; optionally add a `guests` note to `test`)
- Modify: `crates/altcanton-execution/src/lib.rs` (crate-level doc comment)

- [ ] **Step 1: Run the whole workspace suite**

Run: `just build-guests && cargo test --workspace` (needs Docker for the store/e2e tests)
Expected: all Layer 1 tests still green **plus** the new `altcanton-contract` native test and the `altcanton-execution` tests (`toolchain`, `wire`, `builder`, `reader`, `metadata`, `interpret`, `branching`, `nesting`, `purity`, `determinism`, `validation`, `e2e`).

- [ ] **Step 2: Lint**

Run: `cargo clippy --workspace --all-targets`
Expected: no warnings in new code. Do **not** run `cargo fmt`.

- [ ] **Step 3: Update CHANGELOG**

Add an entry under an `## [Unreleased]` heading (create the file with a standard Keep-a-Changelog header if it does not exist):

```markdown
### Added
- Layer 2 contract-author model layer (`altcanton-contract`): `Template`/`Choice` traits with typed `create`/`fetch`/`exercise`, so authors write smart contracts without touching the WASM/WIT bindings (alt-canton's analogue of Daml's model layer); author logic is unit-testable natively.
- Layer 2 WASM execution boundary (`altcanton-execution`): a Wasmtime host interpreter that runs Rust→WASM contract components via host-imported `create`/`fetch`/`exercise` (Component Model) and produces the Layer 1 `Transaction`. Includes the pure/update metadata split, re-entrant nested exercise, per-call fresh-sandbox determinism (fuel + memory limits), a `ContractReader` port with in-memory and Neo4j (`resolve_contract`) adapters, and example guest contracts (`counter`, `iou`, `probes`) built on `altcanton-contract`.
```

- [ ] **Step 4: Add a crate doc comment**

At the top of `crates/altcanton-execution/src/lib.rs`:

```rust
//! Layer 2 WASM execution boundary: runs Rust→WASM contract components against
//! host-imported ledger operations and produces the Layer 1 `Transaction`.
//! See `docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md` and
//! `docs/superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md`.
```

- [ ] **Step 5: Commit and open a PR**

```bash
git add CHANGELOG.md crates/altcanton-execution/src/lib.rs justfile
git commit -m "docs(execution): CHANGELOG + crate docs for Layer 2 execution boundary"
```

Then use the **superpowers:finishing-a-development-branch** skill to open the PR (four-part summary per the pr-summary skill). Do not merge to `main` without review.

---

## Plan self-review

- **Spec coverage.** Spec §3 (host imports on Component Model) → Tasks 1,5,6. §4 (imperative host calls, no monad) → Tasks 1,6 (choice bodies are straight-line Rust on the `Choice::exercise` trait method). §5 (pure/update split) → Tasks 5,9. §6 (determinism/sandbox: fresh Store, fuel, memory, no WASI) → Tasks 5,10. §7 (opaque JSON payloads) → throughout (`serde_json` at the boundary). §8 (conformance = deterministic re-interpretation) → Task 10. §9 (crate architecture) → `altcanton-execution` (host) + **`altcanton-contract` (the author model layer, Task 1)** + example guests, all implemented. §11 success criteria 1–5 → Tasks 6/11/13, 7, 8, 9, 10; **criterion 6 (author model layer, added this revision) → Task 1** (native mock-`Ledger` test). §12 open points: #1 resolved (ContractReader + `resolve_contract`, Tasks 4/12); #2 (`local:<n>` encoding, Task 2); #3 resolved (guests depend on `altcanton-contract`; the model-layer types are shared, WIT bindings are per-cdylib, Task 1); #4 (`MAX_DEPTH`, Task 8); #5 (submitters from command, fetch actors = enclosing controllers, Task 6); #6 (ledger-op failure: `Ok(Err)` propagates, Task 6); #7 (async under sync imports: `block_in_place`+`block_on`, Task 13).
- **Author model layer (`altcanton-contract`).** Fully implemented (Task 1), realizing spec §9's intent: contract authors write `Template`/`Choice` trait impls with typed `create`/`fetch`/`exercise`, never touching WIT bindings; a guest cdylib adds only a `HostLedger` forwarding impl + a `(template, choice)`→type dispatch `match`. Because author logic has no bindings dependency, it is unit-testable natively (criterion 6). This is alt-canton's analogue of Daml's model layer, per the pilot's intended use case.
- **Placeholder scan:** no `TBD`/`TODO`/"add error handling"; every code step is concrete. Three intentional "confirm against generated bindings / schema" notes (the `use bindings::alt::contract::ledger` path in Tasks 1/5, and the Neo4j property names in Task 12) are verification instructions, not missing logic — they exist because the exact generated import-module path and the Neo4j property names must be read from the actual artifacts, and both have a stated default to use.
- **Type consistency:** `Interpreter`, `InterpCtx`, `HostState`, `PartialTx`, `ContractReader`, `ResolvedContract`, `ExErr`, `Mode`, `PartyExport` (host) and `Ledger`, `Template`, `Choice` + the `ac::*` helpers (author layer) are used identically across tasks and match the Types & Interfaces section. `code_ref` is `"module#Template"` everywhere; local ids are `"local:<n>"` everywhere; guest dispatch keys on `(template, choice)` strings everywhere.
- **Risk note:** the highest-risk step is the exact generated-import trait path from wasmtime 45's `bindgen!` (`ledger::Host` vs a namespaced path) — Task 1's smoke test surfaces it immediately, before any logic is built on top.
