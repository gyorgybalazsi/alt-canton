# Layer 2 (WASM Execution Boundary) — follow-ups

Non-blocking items surfaced during subagent-driven execution and the final whole-branch review of `feature/layer2-execution-boundary`. All are cosmetic or test-hardening — none affects correctness, none blocked merge. Batch into a "Layer 2 polish" pass.

## Test hardening (highest value)

- **Purity trap message** — `crates/altcanton-execution/tests/purity.rs`: `assert!(matches!(r, Err(ExErr::Trap(_))))` doesn't inspect the trap message, so it would false-pass on an *unrelated* future trap (fuel exhaustion, instantiation failure). Strengthen: assert the message contains `"forbidden in pure"`.
- **Determinism no-leak test** — `crates/altcanton-execution/tests/determinism.rs`: `mutable_global_does_not_leak_across_calls` makes a single `tick()`, so it only proves `SEQ` starts at 0 within one call; the real cross-call proof is `two_runs_are_byte_identical`. Add a two-`Tick`-on-**one**-`Interpreter` variant (and rename) so the test name matches what it proves.

## Cosmetic / docs

- **Stale dev comment** — `example-contracts/counter/src/lib.rs:5`: `// confirm this path from the generated bindings.rs` (path was confirmed = `alt::contract::ledger`; iou/probes already dropped it). Delete.
- **`unsafe impl Send` SAFETY comment** — `crates/altcanton-execution/src/host.rs`: add one line noting the promise becomes unsound the moment `HostState` is driven from a second thread (async executor / cross-thread pooling), to protect future maintainers.
- **`precond` message wrapping** — `crates/altcanton-execution/src/interp.rs`: `precond` re-wraps an already-descriptive guest message as `"precondition failed: {msg}"`. Harmless; drop the prefix or leave.
- **e2e registry re-instantiation** — `crates/altcanton-execution/tests/e2e.rs`: `interp()` recompiles the wasm registry per call. Test-only, negligible; ignore or memoize.

## Design notes worth a one-line doc callout

- **Create-precond Reject/Trap asymmetry** — a failed `precond` is a catchable `Reject` at the top level (`run_create_command`) but an **uncatchable Trap** when a create happens *inside* a choice body, because the WIT `create` has no error channel (documented at `host.rs`). Intentional and consistent with the design, but a guest author cannot handle a rejected sub-create — worth a note in the Layer 2 spec so authors aren't surprised.
- **`Neo4jReader::resolve` runtime requirement** — `crates/altcanton-execution/src/neo4j.rs`: uses `block_in_place` + `Handle::block_on`, which **panics** on a current-thread tokio runtime (documented; `e2e.rs` uses `flavor = "multi_thread"`). For library robustness, consider mapping the wrong-runtime case to `ReadError::Backend` instead of panicking.

## Deferred to the next Layer 2 sub-project (already out of scope per spec §10)

- Canonical payload serialization + content-addressed `contract_id`s (spec §7, §12 #1).
- Author-facing code generation (deriving guest exports/dispatch from template/choice definitions).
- Command processing above the interpreter; cross-language/Daml interop; contract keys.
