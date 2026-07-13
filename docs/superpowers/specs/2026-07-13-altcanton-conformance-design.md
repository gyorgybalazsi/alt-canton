# alt-canton — Layer 2 conformance: re-interpretation check (Plan B)

**Status:** In review (drafted 2026-07-13)
**Scope:** The final piece of the Layer 2 completion sub-project — the **conformance** integrity check (spec §5 of `2026-07-12-altcanton-layer2-payload-identity-conformance-design.md`). Plan A (typed payloads + content-addressed identity) is merged; this builds on it. Consensus / multi-participant synchronization (Layer 3) remains out of scope.

## 1. Purpose

The Daml/Canton ledger model defines a valid shared ledger by three integrity conditions — **consistency**, **conformance**, and **authorization**. Layer 1 enforces consistency and authorization; conformance was deferred. Conformance is the requirement that every action on the ledger is a member of the contract model — i.e. the transaction is the result of a *valid interpretation* of the contract code.

This sub-project adds that check: given a proposed `Transaction`, **re-run the WASM contract code for the transaction's root actions** against the committed state and the transaction's recorded `seed`, and assert the produced transaction equals the recorded one. Because Plan A made contract ids content-addressed (a deterministic function of `seed`, `create_index`, and contents) and payloads canonically encoded, a faithful re-interpretation reproduces a **byte-identical** transaction — which is what makes "equals the recorded one" well-defined.

Why it matters: in a single node, conformance is belt-and-suspenders over interpretation. Its real purpose is **Layer 3**: a participant receiving a transaction from another participant re-interprets it to verify it genuinely came from the contract code, without trusting the sender. This is the mechanism that lets independent participants agree on validity.

## 2. What gets re-interpreted — the roots are the command boundary

There is no stored "command" separate from a transaction's root actions, so conformance treats each **root action as the command** and re-derives everything below and about it from the code:

- **Root `Create`** — re-run recomputes the template's `signatories`/`observers`/`precond` from the code + the create's `arguments`; the check compares them (and the create's content-addressed id) to the recorded values.
- **Root `Exercise`** — the choice body is re-run against the target contract's arguments, regenerating the entire consequence subtree, the controllers (`ACTED`), choice-observers, and consuming flag; all are compared to the recorded subtree, including every nested create's content-addressed id.
- **Root `Fetch`** — re-run checks the target and acting parties.

The root action's own *command inputs* are taken as given (a root exercise's `target`/`choice`/`argument`; a root create's `code_ref`/`arguments`); conformance does not second-guess *which* command was submitted — only that the actions are a valid *interpretation* of it. This mirrors Daml's conformance definition.

**Multi-root transactions must re-interpret in one interpreter session.** `create_index` is monotonic *per transaction* (Plan A §4.1), so a transaction with several roots must be re-run through a **single builder with the transaction's `seed`**, `create_index` advancing across all roots in order — otherwise re-derived ids would not match the recorded ones. Re-running roots in separate sessions is incorrect.

## 3. Re-interpretation mechanism

**A one-session multi-command producer.** Because a faithful multi-root transaction can only exist if its roots were interpreted in one session (shared `seed`, monotonic `create_index`) — and the current `run_create_command`/`run_exercise_command` each start their own session (so their `create_index` restarts at 0) — this sub-project adds a single-session runner:

```
enum Command {
    Create   { code_ref: String, args: serde_json::Value },
    Exercise { target: String, choice: String, arg: serde_json::Value },
    Fetch    { target: String, actors: Vec<PartyId> },
}
Interpreter::run_commands(&self, submitters: Vec<PartyId>, seed: Seed, commands: &[Command]) -> Result<Transaction, ExErr>
```

(`args`/`arg` are `serde_json::Value` for caller ergonomics — matching today's `run_create_command`/`run_exercise_command`; `run_commands` serializes to bytes for `do_create`. `target` is the `ContractId` string.)

It starts **one** session (`submitters` + `seed`), runs each command in order into the **same builder** via the existing internal fns, then `finish()`:

- `Command::Create` → `do_create(ctx, &code_ref, <args as bytes>)`
- `Command::Exercise` → `run_exercise(ctx, &target, &choice, arg)`
- `Command::Fetch` → `do_fetch(ctx, &target, actors)`

`run_create_command`/`run_exercise_command` become thin single-element wrappers over it (behavior unchanged). This is the minimal producer that makes multi-root transactions expressible; the full command-submission surface is Layer 3/4 (out of scope).

**Re-interpretation reuses it.** The conformance entry point:

```
Interpreter::reinterpret(&self, tx: &Transaction) -> Result<Transaction, ExErr>
```

extracts a `Command` from each root of `tx` using only its **command inputs** (`Create`→code_ref/arguments; `Exercise`→target/choice/argument; `Fetch`→target/actors) — a root exercise's recorded `consequences` are deliberately *not* inputs; they are re-derived by re-running the choice body and then compared — and calls `run_commands(tx.submitters, tx.seed, &cmds)`. So a transaction produced by `run_commands` is reproduced byte-identically by `reinterpret` (single-root txs from the existing wrappers are the one-command case). Existing contracts referenced by an exercise/fetch target are read through the `ContractReader` port (`Neo4jReader` over the committed store); code is loaded from the `ComponentRegistry`. No `run_fetch_command` is needed — `Command::Fetch` covers root fetches.

## 4. The comparator

The transaction types (`Transaction`, `Action`, `Create`, `Exercise`, `Fetch`) derive `PartialEq` (additive; `serde_json::Value`, `Seed`, and the `String`-newtype ids already implement it, and `serde_json::Value` compares object keys order-independently). The verdict is:

```
produced == *tx   // conformant iff byte-equal
```

Any difference in the re-derived tree — a wrong contract id, party set, field value, choice flag, or tree shape — fails equality. **Provisional decision (Option A, pending pilot confirmation):** use `==` for the verdict and, on mismatch, carry **both** transactions (recorded and produced) in the error for diagnosis. Rationale: `==` is provably correct and minimal (YAGNI); a precise field-by-field "first divergence" walk (Option B) is a strictly-later diagnostic upgrade that does not change the verdict.

**What the comparison discriminates.** `reinterpret` takes `tx.seed` and `tx.submitters` as *inputs* (it re-runs with them), so the produced transaction copies both — the discriminating power is entirely in `roots`. This is sound: `seed` is nonetheless bound into the result because every content-addressed id is re-derived from it, so a seed that disagrees with the recorded ids fails the `roots` comparison. `submitters`, however, is **not** conformance-checked — a tampered submitter set is an *authorization* concern (Layer 1 checks required authorizers ⊆ requesters) and, in Layer 3, a signature concern; conformance does not and need not detect it.

## 5. Composition and error type

Two functions in a new `altcanton-execution::conformance` module:

```
check_conformance(interp: &Interpreter, tx: &Transaction) -> Result<(), ConformanceError>
conformance_and_commit(interp: &Interpreter, store: &Neo4jStore, tx: &Transaction)
    -> Result<Committed, ConformanceError>
```

- `check_conformance` = `reinterpret(tx)` then compare; **pure Layer-2, no Layer-1 dependency**.
- `conformance_and_commit` = `check_conformance(interp, tx)?` then Layer 1 `validate_and_commit(store, tx)`. Conformance runs **before** Layer 1 validation. It commits the input `tx`; since conformance passing means `produced == tx`, committing either is equivalent.

```
ConformanceError:
  Nonconformant { recorded: Box<Transaction>, produced: Box<Transaction> }  // §4 mismatch
  MissingCode(String)          // a referenced code_ref is not registered — can't decide
  Interp(String)               // re-interpretation trapped (fuel/guest panic/backend) — not a verdict
  Rejected(Rejection)          // downstream Layer 1 rejection (inconsistent/unauthorized)
  Store(StoreError)            // backend/commit error
```

**Layer 1 stays WASM-free** — `altcanton-validation::RejectionReason` is *not* extended; nonconformance lives only here (mirroring Plan A's decision to keep the boundary clean).

**Mapping `reinterpret` failures.** `reinterpret` returns `ExErr` (`Reject(String)` | `Trap(anyhow::Error)`). The mapping must NOT conflate a *conformance verdict* (the code would not produce this) with a *state/operational* condition:
- `Trap` whose message indicates an unregistered module (`ComponentRegistry::get` → `"unknown module: …"`, raised from `precond`/`party_list_export`/`consuming_of`/`run_choice_body`) → `MissingCode`.
- `Reject` from a **`precond` or choice-body rejection** (`"precondition failed: …"` / the guest's `Err`) → `Nonconformant` — the code would not have produced this transaction; the reject detail is preserved.
- `Reject` from **target resolution** (`interp::resolve` → `"contract not found: …"`, i.e. the reader could not resolve a referenced target) → **NOT `Nonconformant`.** A reference to a contract the reader cannot see is a *consistency*/operational matter, not a conformance verdict: either the interpreter lacks a store-backed reader (operational — see §6) or the contract genuinely does not exist, which Layer 1 consistency independently rejects as `inconsistent`. Surface it as `Interp` (operational) rather than a false `Nonconformant`.
- Other `Trap` (fuel exhaustion, guest panic, reader backend error) → `Interp`.

Distinguishing the two `Reject` sub-cases robustly (rather than by matching the message prefix) is Open Point #3.

## 6. Code availability

Conformance needs every referenced `code_ref`'s component registered at check time (roots' `code_ref`s and the `code_ref` of any existing contract exercised/fetched). It also needs the interpreter wired with a **store-backed `ContractReader`** (`Interpreter::new(components).with_reader(Neo4jReader::new(store, handle))`) so that exercises/fetches on pre-existing contracts resolve against committed state; with the default `EmptyReader`, any exercise/fetch of a committed contract fails to resolve. Both are **operational preconditions supplied by the caller**, exactly as for interpretation — a missing module yields `MissingCode` and an unresolvable target yields `Interp` (§5), **not** a nonconformance rejection: the code/state needed to *decide* conformance is absent, which is an operational gap, not a verdict about the transaction.

Because `Neo4jReader` bridges the async store synchronously (`block_in_place` + `Handle::block_on`), conformance that uses it must run under a **multi-thread tokio runtime** (as the existing e2e/reader path already requires).

## 7. Architecture & dependencies

| Crate | Change |
|-------|--------|
| `altcanton-model` | Derive `PartialEq` on `Transaction`/`Action`/`Create`/`Exercise`/`Fetch` (additive). |
| `altcanton-execution` | New `conformance` module (`check_conformance`, `conformance_and_commit`, `ConformanceError`); new `Interpreter::run_commands` + `Command` (single-session multi-command producer) with `run_create_command`/`run_exercise_command` refactored to thin wrappers; new `Interpreter::reinterpret` (built on `run_commands`). `check_conformance` is Layer-1-free; `conformance_and_commit` calls Layer 1, so `altcanton-execution` gains a normal dependency on `altcanton-ledger` (promoting the existing dev-dependency in its Cargo.toml). **No cycle — verified:** `altcanton-ledger`'s `[dependencies]` are exactly `model`/`validation`/`store`, with no reference to `execution`. |
| `altcanton-validation` / `altcanton-ledger` | Unchanged. `validate_and_commit` is called as-is. |
| docs | Realize spec §5 (mark conformance implemented); note in `contract-language.md`/theory doc; `CHANGELOG.md`. |

## 8. Testing / Success criteria (ledger-model conformance, criterion 4)

Against real WASM guests (existing `counter`/`iou`/`probes` fixtures); the commit path needs Docker (Neo4j testcontainer, run `--test-threads=1`).

1. **Faithful transaction passes.** A transaction built by the interpreter (`run_*_command`) passes `check_conformance`, and `conformance_and_commit` commits it.
2. **Tampering is rejected `Nonconformant`**, one test per class: a mutated consequence (extra/removed/changed child), a wrong party set (`signatories`/`actors`/`choice_observers`), a wrong `contract_id`, and a wrong field value in `arguments`/`argument`. Each must fail *before* Layer 1 validation (assert the error is `Nonconformant`, and that no commit occurred).
3. **Multi-root.** A transaction with ≥2 root actions built via `run_commands` (so `create_index` advances across roots in one session) passes `check_conformance`; a version with one root's subtree tampered is rejected. This pins the "one session" requirement — and is only meaningful because `run_commands` (§3) can *produce* such a transaction.
4. **`MissingCode`.** A transaction referencing a `code_ref` absent from the registry yields `MissingCode`, distinct from `Nonconformant`.
5. **No Layer 1 regression.** The existing workspace suite stays green; `altcanton-validation`'s `RejectionReason` is unchanged.

## 9. Non-Goals

- Signature-based contract authentication and multi-participant distribution (Layer 3).
- The submitter/command layer that generates real `seed`s (still the harness; `Seed::ZERO` in tests).
- A precise field-by-field divergence report (Option B) — deferred unless Layer-3 diagnostics require it (§4).
- Re-verifying Layer 1's consistency/authorization inside conformance (those remain Layer 1's job, run after).

## 10. Open Points (to resolve in the implementation plan)

1. **Comparator — provisional Option A** (`==` + dump-both). Pilot to confirm vs. Option B (structural walk). §4.
2. **`MissingCode` detection mechanism** — string-match on the `"unknown module"` trap vs. a pre-check that all referenced `code_ref`s are registered before re-interpreting (cleaner, but needs to resolve existing targets' `code_ref` via the reader first). Plan picks one.
3. **`reinterpret` failure classification** — the mapping (§5) must distinguish a code-`Reject` (precond/choice-body → `Nonconformant`) from a resolution-`Reject` (`resolve` "contract not found" → `Interp`, not a verdict). Matching on the reject message prefix is fragile; the plan should decide the robust mechanism — e.g. give `resolve` a distinct `ExErr`/error kind, or have `reinterpret` classify the failure at the call site — rather than string-matching. Also confirm `precond`-failure-on-re-run should be `Nonconformant` (chosen).
4. **Crate-dependency placement** — `conformance_and_commit` in `altcanton-execution` (execution → ledger dep) vs. a thin composition at the app/demo layer keeping `altcanton-execution` ledger-free. Plan verifies no dependency cycle and picks placement.
5. **Multi-root scope** — this spec includes `run_commands` + the multi-root conformance path (§3, §8 #3) because the pilot approved multi-root support. If minimizing scope is preferred, the alternative is single-root-only conformance now (all the current interpreter can produce), deferring `run_commands` + multi-root tests to when a multi-command submission layer exists; `reinterpret` would still loop roots (forward-compatible) but go untested for >1 root. Pilot to confirm the chosen (include-now) scope vs. descope.
