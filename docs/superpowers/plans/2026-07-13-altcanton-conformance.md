# Conformance Re-Interpretation Implementation Plan (Plan B)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add the ledger-model **conformance** check: re-run a transaction's root actions through the WASM interpreter (in one session, against committed state + the recorded seed) and reject it if the produced transaction doesn't equal the recorded one.

**Architecture:** A single-session multi-command producer (`Interpreter::run_commands`) makes multi-root transactions expressible; `Interpreter::reinterpret(tx)` re-runs a transaction's roots through it; `altcanton-execution::conformance::check_conformance` compares `reinterpret(tx) == tx` (verdict) and `conformance_and_commit` composes that with Layer 1 `validate_and_commit`. Layer 1 stays WASM-free; nonconformance is an execution-layer error.

**Tech Stack:** Rust (edition 2024), Wasmtime component interpreter (existing), `serde_json`, Neo4j (Docker testcontainer only for the commit path). No new external dependencies; `altcanton-execution` promotes its existing `altcanton-ledger` dev-dependency to a normal dependency.

**Scope:** Spec `docs/superpowers/specs/2026-07-13-altcanton-conformance-design.md`. Builds on merged Plan A (content-addressed ids + native storage). Layer 3 (consensus, signatures, real seed generation) is out of scope.

## Global Constraints

- Rust **edition 2024**, resolver 3, **MSRV 1.93**. Do not raise the floor.
- **`cargo fmt` is NOT enforced — do not reformat existing code.** Match the surrounding compact style.
- **Never commit to `main`.** Work on the current feature branch `feature/layer2-conformance`; the pilot merges via PR. Stage files intentionally (`git add <path>`), never `git add -A`/`.`.
- Commit trailer on every commit, exactly: `Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>`.
- **Comparator = Option A (pilot-confirmed):** verdict is `produced == recorded`; on mismatch the error carries both transactions.
- **Multi-root = include now (pilot-confirmed):** `run_commands` + multi-root conformance path are in scope.
- **Layer 1 stays WASM-free:** do NOT extend `altcanton-validation::RejectionReason`. Nonconformance lives only in the new execution-layer error.
- Store/commit tests need Docker (Neo4j testcontainer); run with `-- --test-threads=1` (testcontainer contention). Conformance *check* tests use `InMemoryContracts` and need neither Docker nor tokio.
- `cargo test --workspace` is green at the start. Every task ends green.

---

## File Structure

**New files:**
- `crates/altcanton-execution/src/conformance.rs` — `ConformanceError`, `check_conformance`, `conformance_and_commit`. New module because conformance is a cohesive concern distinct from interpretation.
- `crates/altcanton-execution/tests/conformance.rs` — Docker-free conformance-check tests (faithful / tampering / multi-root / missing-code / unresolvable-target) via `InMemoryContracts`.
- `crates/altcanton-execution/tests/conformance_commit.rs` — the Docker-backed `conformance_and_commit` test.

**Modified files:**
- `crates/altcanton-model/src/transaction.rs` — derive `PartialEq` on the transaction types.
- `crates/altcanton-execution/src/interp.rs` — `ExErr::NotFound`/`MissingModule`; `Command` enum; `run_commands`; `run_*_command` → wrappers; `reinterpret`; a `component()` helper.
- `crates/altcanton-execution/src/host.rs` — new `ExErr` match arms (create/fetch/exercise).
- `crates/altcanton-execution/src/lib.rs` — `pub mod conformance;`.
- `crates/altcanton-execution/Cargo.toml` — promote `altcanton-ledger` from dev-dep to normal dep.
- Docs: spec §5 realized note, `contract-language.md`/theory, `CHANGELOG.md`.

---

## Task 1: Derive `PartialEq` on the transaction types

**Files:**
- Modify: `crates/altcanton-model/src/transaction.rs`

**Interfaces:**
- Produces: `Transaction`, `Action`, `Create`, `Exercise`, `Fetch` all implement `PartialEq` (enables the conformance comparator `produced == recorded`).

- [ ] **Step 1: Write the failing test**

Add to `crates/altcanton-model/src/transaction.rs` `mod tests` (it already has `use super::*;`, `use serde_json::json;`, and helpers):

```rust
    #[test]
    fn transactions_compare_by_value() {
        let mk = || Transaction {
            seed: crate::Seed::ZERO,
            submitters: vec![PartyId("alice".into())],
            roots: vec![create(0)],
        };
        assert_eq!(mk(), mk());
        let mut different = mk();
        different.submitters = vec![PartyId("bob".into())];
        assert_ne!(mk(), different);
    }
```

(Confirm the existing `create(local)` test helper builds a `Create`; if its signature differs, call it as the module defines it — the point is two identical transactions compare equal.)

- [ ] **Step 2: Run test, verify it fails**

Run: `cargo test -p altcanton-model transaction::tests::transactions_compare_by_value 2>&1 | tail -15`
Expected: FAIL to compile — `Transaction` does not implement `PartialEq` (binary operation `==` cannot be applied).

- [ ] **Step 3: Add the derives**

In `crates/altcanton-model/src/transaction.rs`, add `PartialEq` to the derive lists of `Create`, `Exercise`, `Fetch`, `Action`, and `Transaction` (each currently `#[derive(Clone, Debug, Serialize, Deserialize)]` — some `Create`/`Exercise`/`Fetch` may also already omit it). All field types already implement `PartialEq`: `serde_json::Value`, `Seed` (derives `PartialEq, Eq`), and the `String`-newtype ids (`ContractId`/`PartyId`/`CodeRef`). Example:

```rust
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Create { /* unchanged fields */ }
```

Do the same for `Exercise`, `Fetch`, `Action`, `Transaction`.

- [ ] **Step 4: Run test, verify it passes**

Run: `cargo test -p altcanton-model transaction 2>&1 | tail -15`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-model/src/transaction.rs
git commit -m "feat(model): derive PartialEq on transaction types (for conformance comparison)

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 2: Typed `ExErr::NotFound` / `ExErr::MissingModule`

**Files:**
- Modify: `crates/altcanton-execution/src/interp.rs`, `crates/altcanton-execution/src/host.rs`

**Interfaces:**
- Produces: `ExErr` gains `NotFound(String)` (a referenced contract could not be resolved) and `MissingModule(String)` (a `code_ref`'s module is not registered), distinct from `Reject(String)` (guest/precond rejection) and `Trap(anyhow::Error)`. This lets conformance classify re-interpretation failures without matching guest-controlled strings.

**Why:** conformance must tell "the host couldn't resolve a target / code is missing" (operational) from "the guest rejected" (a real nonconformance). A guest's choice body can return an arbitrary `Reject` string (even one that looks like "contract not found"), so string-matching `Reject` is unsafe — hence distinct variants.

- [ ] **Step 1: Write the failing test**

Add to `crates/altcanton-execution/tests/` a new `error_kinds.rs` (mirrors the existing `nesting.rs`/`metadata.rs` test style; uses the internal fns via `altcanton_execution::interp`):

```rust
use altcanton_execution::interp::{Interpreter, ExErr};
use altcanton_model::{PartyId, Seed};
use serde_json::json;

#[test]
fn unknown_module_is_missing_module() {
    // registry has no "counter" component registered
    let interp = Interpreter::new(vec![]).unwrap();
    let err = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        "counter#Counter", json!({"owner":"alice","count":0})).unwrap_err();
    assert!(matches!(err, ExErr::MissingModule(m) if m == "counter"), "got {err:?}");
}
```

(A `NotFound` test needs a target contract absent from the reader; it is exercised in Task 5's conformance tests via `InMemoryContracts`. This task's test pins `MissingModule`.)

- [ ] **Step 2: Run test, verify it fails**

Run: `cargo test -p altcanton-execution --test error_kinds 2>&1 | tail -20`
Expected: FAIL — the test doesn't compile because `ExErr::MissingModule` doesn't exist yet (a compile-fail is a valid RED for this variant-introducing task).

- [ ] **Step 3: Add the variants + a `component` helper + reroute `resolve`**

In `crates/altcanton-execution/src/interp.rs`:

```rust
#[derive(Debug)]
pub enum ExErr { Reject(String), Trap(anyhow::Error), NotFound(String), MissingModule(String) }
```

Add a helper and use it at the four `ctx.registry.get(module).map_err(ExErr::Trap)?` sites (lines ~36, ~50, ~58, ~133):

```rust
fn component<'a>(ctx: &'a InterpCtx, module: &str) -> Result<&'a wasmtime::component::Component, ExErr> {
    ctx.registry.get(module).map_err(|_| ExErr::MissingModule(module.to_string()))
}
```

Replace each `let comp = ctx.registry.get(module).map_err(ExErr::Trap)?;` with `let comp = component(ctx, module)?;`. (Import `wasmtime::component::Component` or reference it by full path — match how `host.rs` names it.)

In `resolve` (the `ReadError::NotFound` arm), change:

```rust
Err(ReadError::NotFound) => Err(ExErr::NotFound(cid.to_string())),
```

(Leave the `ReadError::Backend` arm as `ExErr::Trap`.)

- [ ] **Step 4: Add host.rs match arms**

In `crates/altcanton-execution/src/host.rs`, the `create`, `fetch`, and `exercise` `Host` methods each match `ExErr`. Add arms preserving current guest-facing behavior:

- `create` (a create can't resolve, so `NotFound` is unreachable, but the match must be exhaustive):
```rust
    Err(interp::ExErr::NotFound(m)) => Err(wasmtime::Error::msg(m)),
    Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
```
- `fetch` and `exercise` (a not-found target is guest-recoverable, as before; a missing module traps):
```rust
    Err(interp::ExErr::NotFound(m)) => Ok(Err(m)),
    Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
```

(Match the existing arm ordering/style in each method.)

- [ ] **Step 5: Run tests, verify green**

Run: `cargo test -p altcanton-execution --test error_kinds 2>&1 | tail -10` — Expected: PASS.
Run: `cargo test -p altcanton-execution 2>&1 | tail -25` (non-Docker tests) — Expected: existing tests still pass. `nesting.rs`/`metadata.rs`/`purity.rs` match `Trap`/`Reject` for depth/precond/purity reasons unaffected by the new variants (a `matches!` on one variant is unaffected by added variants). Docker tests (`e2e`, `neo4j_reader`) require Docker — run them with `-- --test-threads=1` if Docker is available; otherwise note they were not run.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-execution/src/interp.rs crates/altcanton-execution/src/host.rs crates/altcanton-execution/tests/error_kinds.rs
git commit -m "feat(execution): typed ExErr::NotFound / MissingModule (distinct from guest Reject)

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 3: `Command` + `run_commands` (single-session multi-command producer)

**Files:**
- Modify: `crates/altcanton-execution/src/interp.rs`

**Interfaces:**
- Consumes: internal `do_create`/`run_exercise`/`do_fetch`; `Interpreter::start`/`finish` (private methods).
- Produces:
  - `pub enum Command { Create { code_ref: String, args: serde_json::Value }, Exercise { target: String, choice: String, arg: serde_json::Value }, Fetch { target: String, actors: Vec<PartyId> } }`
  - `Interpreter::run_commands(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, commands: &[Command]) -> Result<Transaction, ExErr>` — runs all commands in ONE session (shared `seed`, monotonic `create_index`).
  - `run_create_command`/`run_exercise_command` become thin wrappers (unchanged signatures/behavior).

- [ ] **Step 1: Write the failing test**

Add to `crates/altcanton-execution/tests/conformance.rs` (new file; more tests land in Task 5):

```rust
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_model::{PartyId, Seed};
use serde_json::json;

fn counter_interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
}

#[test]
fn run_commands_multi_root_shares_create_index() {
    // Two root creates in ONE session get distinct content-addressed ids
    // (create_index 0 and 1) — not two id-0 creates.
    let tx = counter_interp().run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[
        Command::Create { code_ref: "counter#Counter".into(), args: json!({"owner":"alice","count":0}) },
        Command::Create { code_ref: "counter#Counter".into(), args: json!({"owner":"alice","count":0}) },
    ]).unwrap();
    assert_eq!(tx.roots.len(), 2);
    let ids: Vec<String> = tx.roots.iter().map(|a| match a {
        altcanton_model::transaction::Action::Create(c) => c.contract_id.0.clone(),
        _ => panic!("expected create"),
    }).collect();
    assert_ne!(ids[0], ids[1], "identical creates in one tx must get distinct ids via create_index");
}
```

- [ ] **Step 2: Run test, verify it fails**

Run: `cargo test -p altcanton-execution --test conformance run_commands_multi_root 2>&1 | tail -15`
Expected: FAIL — `Command` / `run_commands` do not exist.

- [ ] **Step 3: Implement**

In `crates/altcanton-execution/src/interp.rs`:

```rust
pub enum Command {
    Create { code_ref: String, args: serde_json::Value },
    Exercise { target: String, choice: String, arg: serde_json::Value },
    Fetch { target: String, actors: Vec<PartyId> },
}

impl Interpreter {
    pub fn run_commands(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, commands: &[Command]) -> Result<Transaction, ExErr> {
        let (ctx, builder) = self.start(submitters, seed);
        for cmd in commands {
            match cmd {
                Command::Create { code_ref, args } => {
                    let bytes = serde_json::to_vec(args).map_err(|e| ExErr::Trap(anyhow!("{e}")))?;
                    do_create(&ctx, code_ref, &bytes)?;
                }
                Command::Exercise { target, choice, arg } => {
                    run_exercise(&ctx, target, choice, arg.clone())?;
                }
                Command::Fetch { target, actors } => {
                    do_fetch(&ctx, target, actors.clone())?;
                }
            }
        }
        Self::finish(ctx, builder)
    }
}
```

Replace the bodies of the two existing command methods with wrappers:

```rust
    pub fn run_create_command(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, code_ref: &str, args: serde_json::Value) -> Result<Transaction, ExErr> {
        self.run_commands(submitters, seed, &[Command::Create { code_ref: code_ref.to_string(), args }])
    }
    pub fn run_exercise_command(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, target: &str, choice: &str, arg: serde_json::Value) -> Result<Transaction, ExErr> {
        self.run_commands(submitters, seed, &[Command::Exercise { target: target.to_string(), choice: choice.to_string(), arg }])
    }
```

- [ ] **Step 4: Run tests, verify green**

Run: `cargo test -p altcanton-execution --test conformance run_commands_multi_root 2>&1 | tail -10` — Expected: PASS.
Run: `cargo test -p altcanton-execution 2>&1 | tail -20` — Expected: existing non-Docker tests still pass (the wrappers preserve behavior). Docker tests (`e2e`, `neo4j_reader`) as in Task 2.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-execution/src/interp.rs crates/altcanton-execution/tests/conformance.rs
git commit -m "feat(execution): Command + run_commands single-session producer; run_*_command are wrappers

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 4: `Interpreter::reinterpret`

**Files:**
- Modify: `crates/altcanton-execution/src/interp.rs`
- Test: `crates/altcanton-execution/tests/conformance.rs`

**Interfaces:**
- Consumes: `run_commands`, `Command` (Task 3).
- Produces: `Interpreter::reinterpret(&self, tx: &Transaction) -> Result<Transaction, ExErr>` — extracts a `Command` from each root of `tx` (command inputs only; recorded consequences are ignored and re-derived) and runs them via `run_commands(tx.submitters, tx.seed, ...)`.

- [ ] **Step 1: Write the failing test**

Add to `crates/altcanton-execution/tests/conformance.rs`:

```rust
#[test]
fn reinterpret_reproduces_a_faithful_tx() {
    let interp = counter_interp();
    let tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        "counter#Counter", json!({"owner":"alice","count":0})).unwrap();
    let again = interp.reinterpret(&tx).unwrap();
    assert_eq!(again, tx, "re-interpreting a faithful tx reproduces it byte-identically");
}
```

- [ ] **Step 2: Run test, verify it fails**

Run: `cargo test -p altcanton-execution --test conformance reinterpret_reproduces 2>&1 | tail -15`
Expected: FAIL — `reinterpret` does not exist.

- [ ] **Step 3: Implement**

In `crates/altcanton-execution/src/interp.rs`, add to `impl Interpreter`:

```rust
    pub fn reinterpret(&self, tx: &Transaction) -> Result<Transaction, ExErr> {
        use altcanton_model::transaction::Action;
        let cmds: Vec<Command> = tx.roots.iter().map(|a| match a {
            Action::Create(c) => Command::Create { code_ref: c.code_ref.0.clone(), args: c.arguments.clone() },
            Action::Exercise(ex) => Command::Exercise { target: ex.target.0.clone(), choice: ex.choice.clone(), arg: ex.argument.clone() },
            Action::Fetch(f) => Command::Fetch { target: f.target.0.clone(), actors: f.actors.clone() },
        }).collect();
        self.run_commands(tx.submitters.clone(), tx.seed, &cmds)
    }
```

- [ ] **Step 4: Run test, verify it passes**

Run: `cargo test -p altcanton-execution --test conformance reinterpret_reproduces 2>&1 | tail -10`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-execution/src/interp.rs crates/altcanton-execution/tests/conformance.rs
git commit -m "feat(execution): Interpreter::reinterpret (re-run a tx's roots via run_commands)

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 5: `check_conformance` + `ConformanceError` (+ Docker-free conformance tests)

**Files:**
- Create: `crates/altcanton-execution/src/conformance.rs`
- Modify: `crates/altcanton-execution/src/lib.rs`
- Test: `crates/altcanton-execution/tests/conformance.rs`

**Interfaces:**
- Consumes: `Interpreter::reinterpret`, `ExErr` (Tasks 2/4); `Transaction`.
- Produces:
  - `pub enum ConformanceError { Nonconformant { recorded: Box<Transaction>, produced: Box<Transaction> }, NonconformantReject(String), MissingCode(String), Interp(String), Rejected(altcanton_validation::Rejection), Store(altcanton_validation::StoreError) }` — the last two are used only by Task 6; Task 5 defines the enum with all variants and produces only the first four. Both reference `altcanton-validation` (already a normal dependency of `altcanton-execution`), so Task 5 needs **no** `altcanton-ledger` dependency — the enum and `check_conformance` are Layer-1-free. The `altcanton-ledger` dependency is added in Task 6, where `conformance_and_commit` actually calls it.
  - `pub fn check_conformance(interp: &Interpreter, tx: &Transaction) -> Result<(), ConformanceError>`

**Note (refines spec §5):** a re-interpretation that *rejects* (`ExErr::Reject`, from a precond/choice-body) has no produced tree to show, so it maps to a distinct `NonconformantReject(String)` (still a nonconformance — the code would not produce this), whereas a re-interpretation that *succeeds but differs* maps to `Nonconformant { recorded, produced }`.

- [ ] **Step 1: Write the failing tests**

Add to `crates/altcanton-execution/tests/conformance.rs`:

```rust
use altcanton_execution::conformance::{check_conformance, ConformanceError};
use altcanton_execution::reader::InMemoryContracts;
use std::rc::Rc;

// counter_interp() from Task 3; add a reader-backed variant:
fn counter_interp_with(reader: InMemoryContracts) -> Interpreter {
    counter_interp().with_reader(Rc::new(reader))
}

#[test]
fn faithful_create_is_conformant() {
    let interp = counter_interp();
    let tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        "counter#Counter", json!({"owner":"alice","count":0})).unwrap();
    assert!(check_conformance(&interp, &tx).is_ok());
}

#[test]
fn tampered_create_field_is_nonconformant() {
    let interp = counter_interp();
    let mut tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        "counter#Counter", json!({"owner":"alice","count":0})).unwrap();
    // Mutate the recorded create's argument; the recorded id no longer matches re-derivation.
    if let altcanton_model::transaction::Action::Create(c) = &mut tx.roots[0] {
        c.arguments = json!({"owner":"alice","count":999});
    }
    assert!(matches!(check_conformance(&interp, &tx), Err(ConformanceError::Nonconformant { .. })));
}

#[test]
fn tampered_signatory_is_nonconformant() {
    let interp = counter_interp();
    let mut tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        "counter#Counter", json!({"owner":"alice","count":0})).unwrap();
    if let altcanton_model::transaction::Action::Create(c) = &mut tx.roots[0] {
        c.signatories = vec![PartyId("bob".into())]; // code computes [alice]
    }
    assert!(matches!(check_conformance(&interp, &tx), Err(ConformanceError::Nonconformant { .. })));
}

#[test]
fn wrong_contract_id_is_nonconformant() {
    let interp = counter_interp();
    let mut tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        "counter#Counter", json!({"owner":"alice","count":0})).unwrap();
    if let altcanton_model::transaction::Action::Create(c) = &mut tx.roots[0] {
        c.contract_id = altcanton_model::ContractId("deadbeef".into());
    }
    assert!(matches!(check_conformance(&interp, &tx), Err(ConformanceError::Nonconformant { .. })));
}

#[test]
fn multi_root_tampered_subtree_is_nonconformant() {
    let interp = counter_interp();
    let mut tx = interp.run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[
        Command::Create { code_ref: "counter#Counter".into(), args: json!({"owner":"alice","count":0}) },
        Command::Create { code_ref: "counter#Counter".into(), args: json!({"owner":"alice","count":1}) },
    ]).unwrap();
    assert!(check_conformance(&interp, &tx).is_ok()); // faithful multi-root passes
    if let altcanton_model::transaction::Action::Create(c) = &mut tx.roots[1] {
        c.arguments = json!({"owner":"alice","count":7});
    }
    assert!(matches!(check_conformance(&interp, &tx), Err(ConformanceError::Nonconformant { .. })));
}

#[test]
fn faithful_exercise_conformant_but_tampered_consequence_not() {
    use altcanton_model::transaction::Action;
    // An existing committed counter, exposed via the in-memory reader.
    let mut reader = InMemoryContracts::new();
    reader.insert("existing", "counter#Counter", json!({"owner":"alice","count":5}), &["alice"], &[]);
    let interp = counter_interp_with(reader);
    // Increment is consuming and creates a successor Counter{count+1} as its consequence.
    let mut tx = interp.run_exercise_command(vec![PartyId("alice".into())], Seed::ZERO,
        "existing", "Increment", json!(null)).unwrap();
    assert!(check_conformance(&interp, &tx).is_ok(), "faithful exercise re-interprets identically");
    // Tamper the consequence create's arguments; re-running Increment yields count 6, not 999.
    if let Action::Exercise(ex) = &mut tx.roots[0] {
        if let Action::Create(c) = &mut ex.consequences[0] {
            c.arguments = json!({"owner":"alice","count":999});
        }
    }
    assert!(matches!(check_conformance(&interp, &tx), Err(ConformanceError::Nonconformant { .. })),
        "a mutated consequence subtree must be nonconformant");
}

#[test]
fn missing_code_is_missing_code() {
    let empty = Interpreter::new(vec![]).unwrap(); // no components registered
    // Build a tx with a create referencing an unregistered module (hand-built; ids irrelevant).
    let tx = Transaction {
        seed: Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![altcanton_model::transaction::Action::Create(altcanton_model::transaction::Create {
            contract_id: altcanton_model::ContractId("x".into()),
            code_ref: altcanton_model::CodeRef("counter#Counter".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![],
            arguments: json!({"owner":"alice","count":0}),
        })],
    };
    assert!(matches!(check_conformance(&empty, &tx), Err(ConformanceError::MissingCode(_))));
}
```

Add the imports the new tests need at the top of the file (`Transaction`, `Create`, `ContractId`, `CodeRef`). Verify the counter guest's `signatories`/`arguments` shape against `example-contracts/counter` (the `{"owner","count"}` payload and `signatory owner`); adjust the literals if the fixture differs.

- [ ] **Step 2: Run tests, verify they fail**

Run: `cargo test -p altcanton-execution --test conformance 2>&1 | tail -20`
Expected: FAIL — `conformance` module / `check_conformance` / `ConformanceError` do not exist.

- [ ] **Step 3: Implement `conformance.rs`**

Create `crates/altcanton-execution/src/conformance.rs`:

```rust
use crate::interp::{ExErr, Interpreter};
use altcanton_model::transaction::Transaction;

#[derive(Debug)]
pub enum ConformanceError {
    /// Re-interpretation succeeded but produced a different transaction.
    Nonconformant { recorded: Box<Transaction>, produced: Box<Transaction> },
    /// Re-interpretation itself rejected (a precond / choice-body error) — the code
    /// would not have produced this transaction.
    NonconformantReject(String),
    /// A referenced code_ref's module is not registered — conformance cannot be decided.
    MissingCode(String),
    /// An operational failure during re-interpretation (unresolvable target, trap, backend).
    Interp(String),
    /// Downstream Layer 1 validation rejection (produced only by `conformance_and_commit`).
    Rejected(altcanton_validation::Rejection),
    /// Backend/commit error (produced only by `conformance_and_commit`).
    Store(altcanton_validation::StoreError),
}

/// Conformance verdict (spec §4/§5): re-run `tx`'s roots and require the produced
/// transaction to equal `tx`. Pure Layer-2 — no Layer-1 dependency.
pub fn check_conformance(interp: &Interpreter, tx: &Transaction) -> Result<(), ConformanceError> {
    match interp.reinterpret(tx) {
        Ok(produced) => {
            if produced == *tx {
                Ok(())
            } else {
                Err(ConformanceError::Nonconformant {
                    recorded: Box::new(tx.clone()),
                    produced: Box::new(produced),
                })
            }
        }
        Err(ExErr::MissingModule(m)) => Err(ConformanceError::MissingCode(m)),
        Err(ExErr::NotFound(m)) => Err(ConformanceError::Interp(format!("unresolvable target: {m}"))),
        Err(ExErr::Reject(m)) => Err(ConformanceError::NonconformantReject(m)),
        Err(ExErr::Trap(e)) => Err(ConformanceError::Interp(format!("{e:#}"))),
    }
}
```

Add to `crates/altcanton-execution/src/lib.rs`:

```rust
pub mod conformance;
```

The `Rejected`/`Store` variants reference `altcanton_validation::{Rejection, StoreError}` — `altcanton-validation` is already a normal dependency of `altcanton-execution`, so Task 5 compiles with **no** new dependency and `check_conformance`/`ConformanceError` stay Layer-1-free. (The `altcanton-ledger` dependency is added in Task 6, the only place `validate_and_commit`/`LedgerError` are used.)

- [ ] **Step 4: Run tests, verify they pass**

Run: `cargo test -p altcanton-execution --test conformance 2>&1 | tail -25`
Expected: PASS (7 tests: faithful-create, tampered-field, tampered-signatory, wrong-id, multi-root, faithful-exercise+tampered-consequence, missing-code). These use `InMemoryContracts`/no reader — **no Docker, no tokio**.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-execution/src/conformance.rs crates/altcanton-execution/src/lib.rs crates/altcanton-execution/tests/conformance.rs
git commit -m "feat(execution): check_conformance + ConformanceError (re-interpret and compare)

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 6: `conformance_and_commit` (+ Docker-backed test)

**Files:**
- Modify: `crates/altcanton-execution/src/conformance.rs`, `crates/altcanton-execution/Cargo.toml`
- Test: `crates/altcanton-execution/tests/conformance_commit.rs`

**Interfaces:**
- Consumes: `check_conformance` (Task 5); `altcanton_ledger::{validate_and_commit, LedgerError}`; `altcanton_store::{Neo4jStore, Committed}`.
- Produces: `pub async fn conformance_and_commit(interp: &Interpreter, store: &Neo4jStore, tx: &Transaction) -> Result<Committed, ConformanceError>` — conformance check, then Layer 1 `validate_and_commit`. Commits the input `tx` (equal to `produced`).

- [ ] **Step 1: Promote the `altcanton-ledger` dependency**

In `crates/altcanton-execution/Cargo.toml`, move `altcanton-ledger = { path = "../altcanton-ledger" }` from `[dev-dependencies]` to `[dependencies]`. **No cycle** — `altcanton-ledger`'s `[dependencies]` are exactly `model`/`validation`/`store` (verified), with no reference to `execution`. Run `cargo build -p altcanton-execution 2>&1 | tail -5` — Expected: builds.

- [ ] **Step 2: Write the failing test**

Create `crates/altcanton-execution/tests/conformance_commit.rs` (mirror `e2e.rs`'s testcontainer + `Neo4jReader` wiring: `Rc<Neo4jStore>`, `tokio::runtime::Handle::current()`, `#[tokio::test(flavor = "multi_thread")]`):

```rust
// Uses the same testcontainer setup as e2e.rs — start a Neo4j container, connect a
// Neo4jStore, bootstrap, build an Interpreter over the counter fixture with a
// Neo4jReader, then:
#[tokio::test(flavor = "multi_thread")]
async fn conformance_and_commit_commits_a_faithful_tx() {
    // ... container + store + bootstrap + interp-with-Neo4jReader (see e2e.rs) ...
    let tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        "counter#Counter", serde_json::json!({"owner":"alice","count":0})).unwrap();
    let committed = conformance_and_commit(&interp, &store, &tx).await.unwrap();
    assert_eq!(committed.contract_ids.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn conformance_and_commit_rejects_tampered_before_commit() {
    // ... same setup ...
    let mut tx = interp.run_create_command(vec![PartyId("alice".into())], Seed::ZERO,
        "counter#Counter", serde_json::json!({"owner":"alice","count":0})).unwrap();
    if let altcanton_model::transaction::Action::Create(c) = &mut tx.roots[0] {
        c.arguments = serde_json::json!({"owner":"alice","count":42});
    }
    let err = conformance_and_commit(&interp, &store, &tx).await.unwrap_err();
    assert!(matches!(err, altcanton_execution::conformance::ConformanceError::Nonconformant { .. }));
    // and nothing was committed: the tampered contract_id must be absent
    let cid = match &tx.roots[0] { altcanton_model::transaction::Action::Create(c) => c.contract_id.clone(), _ => unreachable!() };
    assert!(store.resolve_contract(&cid).await.unwrap().is_none());
}
```

(Copy the exact container/store/`Neo4jReader` construction from `crates/altcanton-execution/tests/e2e.rs`.)

- [ ] **Step 3: Run test, verify it fails**

Run: `cargo test -p altcanton-execution --test conformance_commit -- --test-threads=1 2>&1 | tail -20`
Expected: FAIL — `conformance_and_commit` does not exist. Requires Docker.

- [ ] **Step 4: Implement**

Add to `crates/altcanton-execution/src/conformance.rs`:

```rust
use altcanton_ledger::{validate_and_commit, LedgerError};
use altcanton_store::{Committed, Neo4jStore};

/// Conformance check (§5) composed above Layer 1: on a conformant transaction,
/// commit it via Layer 1 `validate_and_commit`. Commits the input `tx` (which,
/// conformance having passed, equals the re-interpreted transaction).
pub async fn conformance_and_commit(interp: &Interpreter, store: &Neo4jStore, tx: &Transaction) -> Result<Committed, ConformanceError> {
    check_conformance(interp, tx)?;
    validate_and_commit(store, tx).await.map_err(|e| match e {
        LedgerError::Rejected(r) => ConformanceError::Rejected(r),
        LedgerError::Store(s) => ConformanceError::Store(s),
    })
}
```

(`LedgerError::Rejected(Rejection)` and `LedgerError::Store(StoreError)` bind their inner value directly into the matching `ConformanceError` variant — no move-after-match, no clone needed.)

- [ ] **Step 5: Run tests, verify they pass**

Run: `cargo test -p altcanton-execution --test conformance_commit -- --test-threads=1 2>&1 | tail -20`
Expected: PASS (2 tests). Requires Docker; on a transient `PortNotExposed` testcontainer flake, re-run.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-execution/src/conformance.rs crates/altcanton-execution/Cargo.toml crates/altcanton-execution/tests/conformance_commit.rs
git commit -m "feat(execution): conformance_and_commit (conformance check then Layer 1 commit)

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 7: Documentation

**Files:**
- Modify: `docs/superpowers/specs/2026-07-12-altcanton-layer2-payload-identity-conformance-design.md` (§5/§8 conformance now implemented), `docs/contract-language.md` (or theory doc), `CHANGELOG.md`

**Interfaces:** none (docs).

- [ ] **Step 1: Mark conformance implemented in the Layer 2 design doc**

In `docs/superpowers/specs/2026-07-12-altcanton-layer2-payload-identity-conformance-design.md`, update §5 and the §8 conformance-related lines to note conformance re-interpretation is now implemented (`altcanton-execution::conformance`, `check_conformance`/`conformance_and_commit`), pointing to the Plan B spec `2026-07-13-altcanton-conformance-design.md`. Do not rewrite history — add a short "Implemented (2026-07-13)" note.

- [ ] **Step 2: Note it in the theory doc / contract-language**

In `docs/theory/ledger-model-foundations.md` (the "how this maps to code" / maintenance section), record that all three integrity conditions are now realized: consistency + authorization (Layer 1) and **conformance** (Layer 2 re-interpretation). One or two sentences.

- [ ] **Step 3: CHANGELOG entry**

Add a `CHANGELOG.md` entry: Layer 2 conformance re-interpretation — `check_conformance`/`conformance_and_commit` re-run a transaction's roots (via `Interpreter::run_commands`/`reinterpret`) and reject it if the produced transaction differs from the recorded one; nonconformance is an execution-layer `ConformanceError`, Layer 1 unchanged.

- [ ] **Step 4: Full workspace test + commit**

Run: `cargo test --workspace -- --test-threads=1 2>&1 | tail -20`
Expected: PASS (Docker required for store/e2e/conformance_commit).

```bash
git add docs/superpowers/specs/2026-07-12-altcanton-layer2-payload-identity-conformance-design.md docs/theory/ledger-model-foundations.md CHANGELOG.md
git commit -m "docs: conformance re-interpretation implemented (all three integrity conditions realized)

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Self-Review

**Spec coverage:**
- §2 roots-as-command-boundary → Task 4 (`reinterpret` uses only command inputs).
- §3 `run_commands` + `Command` + `reinterpret` → Tasks 3, 4.
- §4 comparator (`==`, Option A) → Task 5 (`check_conformance` verdict + `Nonconformant` carries both trees). `PartialEq` derives → Task 1.
- §5 composition + `ConformanceError` + failure mapping (incl. the refined `NonconformantReject`, `NotFound→Interp`, `MissingModule→MissingCode`) → Tasks 2, 5, 6.
- §6 code availability (`MissingCode`) + store-backed reader precondition → Task 2 (`MissingModule`), Task 5 (test), Task 6 (Neo4jReader).
- §7 architecture (execution→ledger dep, no cycle; PartialEq additive) → Tasks 1, 5/3b.
- §8 tests: faithful (Task 5), tampering ×4 classes — field/party/id + multi-root subtree (Task 5), multi-root (Task 5), MissingCode (Task 5), before-Layer-1 + no-commit (Task 6), no Layer-1 regression (Task 6/7 full suite). Choice-observer/consuming tampering is covered by the same `==` verdict; the four representative classes in Task 5 exercise the mechanism.
- §9 non-goals — respected (no signatures, no real seed gen, no consistency re-check).
- §10 open points: #1 comparator RESOLVED (Task 5); #2 MissingCode via typed `ExErr::MissingModule` not string-match (Task 2); #3 failure classification via typed variants (Task 2/5); #4 crate placement = execution→ledger (Task 5/3b, 6); #5 multi-root RESOLVED (Task 3).

**Placeholder scan:** the only deferred specifics are "copy the exact container/reader wiring from `e2e.rs`" (Task 6) and "verify the counter fixture's payload shape" (Task 5) — both are concrete lookups against a named existing file, not open-ended TODOs.

**Type consistency:** `ExErr` variants (`NotFound`/`MissingModule`) defined in Task 2 are matched in Task 5's `check_conformance`; `Command` (Task 3) is consumed by `reinterpret` (Task 4) and the tests; `ConformanceError` variants (Task 5) are produced in Tasks 5 and 6; `run_commands`/`reinterpret`/`check_conformance`/`conformance_and_commit` signatures match across tasks and the spec. `Committed.contract_ids` is a `Vec<ContractId>` (Plan A) — Task 6's test uses `.len()`, consistent.

**Open dependency:** Tasks 6 (and the `--workspace` run in Task 7) require Docker. Tasks 1–5 do not (Task 5's conformance tests use `InMemoryContracts`) — so the entire conformance *mechanism* is verifiable without Docker; only the commit composition needs it.
