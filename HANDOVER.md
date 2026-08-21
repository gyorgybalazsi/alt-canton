# Handover — alt-canton, 2026-08-21 (after the typed `CodeRef`)

**Two decisions are waiting for the pilot at the merge gate.** Both are conceded gaps that this work
records rather than closes, and both are named in §8.1 and §8.2 of the spec. The pull request repeats
them. Read those two before approving.

**Next task: the error channel on five exports.** That is item 1 of
`docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md` §14, and it is what the
sequencing has been pointing at. The four list exports gain `result<list<string>, string>` and `consuming`
gains `result<bool, string>`, which fixes the misleading rejection §5.3 of that spec describes.

## Where the project is

Layer 3 sub-project 3b is merged (PR #17). Each participant holds its own Neo4j store and its own
projected sub-DAG. No single authoritative graph exists.

Sub-project 1 of the guest-dispatch work is merged (PR #20): a guest's dispatch table is generated from
one `templates:` list and one `choices:` list.

**Sub-project 2 is this branch, `feature/typed-code-ref`.** `altcanton_model::CodeRef` is two fields.
Every parse of the `#`-joined string is gone. The WIT world carries a `code-ref` record, the proto carries
a `CodeRef` message, and a `Created` node carries `template_module` and `template_name`.

## What this change decided, and what it discovered

Four review passes over the spec and two over the plan changed the design twice. Both changes came from a
measurement, not from an argument, and both are worth knowing before touching this code.

**A string membership scan is not a type check.** The first draft asserted that every listed choice's
template appeared in the `templates:` list by comparing `MODULE` and `NAME`. Two different Rust types with
equal consts satisfy that. List `A`, give a choice `Tpl = B`, and `signatories` answers as `A` while
`consuming` answers as `B`, in silence. A marker trait `Listed` closes it by type identity, and its
diagnostic names both types.

**`#[deny(unreachable_patterns)]` inside a macro is inert for every guest.** rustc suppresses that lint
for code expanded from a macro defined in **another** crate, and every guest is another crate. Measured
with controls: silent under `--force-warn`, silent with `#![deny(..)]` at the guest's crate root, and
silent for duplicate *literal* patterns with no consts involved. It fires only when the macro is invoked
in the crate that defines it, which in this workspace is `altcanton-contract`'s own test module.

So the collision guard is a `const` assertion. A const-evaluation panic is a hard error, not a lint, and
it crosses the crate boundary. §7.5 of the spec tabulates the controls; do not "simplify" the guard back
to the attribute.

## The four guards `guest!` now carries

Each was broken on purpose and each names the offending type. None is covered by a test.

| Guard | Mechanism | Message |
|---|---|---|
| one module per package | `str_eq` assertion | `Note declares a different MODULE from the first listed template` |
| no two templates share a key | `count_pair(..) == 1` | `Counter shares its MODULE and NAME with another listed template` |
| no two choices share a key | `count_triple(..) == 1` | `Bump shares its template and NAME with another listed choice` |
| a choice's template is listed | `Listed` trait bound | `the trait bound 'Ping: Listed' is not satisfied` |

The last one is why the per-template exports need no union with `Choice::Tpl`. A choice's template is
always listed, so the `templates:` arms already cover it.

## Verified on this branch

**207 passed, 0 failed, 1 ignored.** The count goes 191 → 207: 18 new tests, one renamed, and two deleted
with the functions they covered.

Measured in two groups, because a single `cargo test --workspace` flaked on this machine. Another
project's containers were in a restart loop, and testcontainers then fails with `PortNotExposed` while
Docker thrashes. The groups were `cargo test --workspace --exclude altcanton-store --exclude
altcanton-view --exclude altcanton-ledger -- --test-threads=1` (174 passed, 1 ignored) and each of those
three crates on its own (13, 14, 6). If a `PortNotExposed` appears, it is the environment; re-run the
crate.

`cargo clippy --all-targets` adds no warnings. The pre-existing seven live in `altcanton-view`,
`altcanton-ledger`, `altcanton-ledger/examples/demo.rs`, `altcanton-execution/tests/conformance.rs` and
`altcanton-view/tests/e2e_multi_participant.rs`.

## Repo facts worth knowing before you touch anything

- **No CI exists.** No `.github/workflows`, and `gh pr checks` reports nothing. Every quality claim rests
  on a local run whose output you paste.
- `cargo fmt --all --check` reports **486 diffs across 68 files**, measured on this branch tip. That is
  pre-existing compact style, not drift. Do not "fix" it. (`main` at `744af92` was 450 across 67; an
  earlier handover said 422. Re-measure it rather than quoting one of these.)
- **`altcanton-contract` is a path dependency of every guest crate.** Editing it changes all four `.wasm`
  fixtures, even for guests whose own source never changed. Expect fixture churn from any edit to that
  crate, and do not read it as a mistake.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It suggests rewriting the macro's
  `crate::bindings` to `$crate::bindings`, which would break every guest. An
  `#[allow(clippy::crate_in_macro_def)]` with a comment is why the crate is clippy-clean.
- **A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest.** The
  `bindings` module it expands against is a hand-written stand-in. Only `just build-contracts` catches
  drift between that stand-in and wit-bindgen's real output.
- Guest crates are standalone, outside the workspace. Three sit under `example-contracts/` and `probes`
  sits under `adversarial-guests/`. Rebuild every fixture with `just build-contracts` from the repo root.
  Use absolute paths in manual commands — a persisting shell `cd` has cost time here.
- The Docker-backed suites are slow: `altcanton-view/tests/pipeline.rs` and
  `altcanton-store/tests/integration.rs` take about 125 seconds each. Always pass `-- --test-threads=1`,
  because testcontainers contend in parallel.
- All `docker run` invocations in the `justfile` use `--rm` with no volume, so nothing survives a
  container stop. That is what makes changing every contract id free.
- **`just demo-layer3` appends to those databases.** `bootstrap()` only creates constraints and never
  clears data, so restart the containers for a clean run. A `Created` node written before this change has
  no `template_module`, and `resolve_contract` fails loudly on it. The recipe now says so.
- The demo's guide port and both store URIs are overridable (`GUIDE_PORT`, `ALICE_STORE_URI`,
  `BOB_STORE_URI`), which is how to run it without disturbing an existing setup.

## What this change deliberately left open

- **The five channelless exports still answer silently.** `the_five_channelless_exports_stay_silent_for_now`
  pins that, so the next task's change shows up in a diff.
- **No test proves any of the four guards fires.** `trybuild` would need expected-stderr files, which pin
  exact diagnostic text and break across compiler versions. The spec declines it, as sub-project 1 did.
  This is the first pilot decision at the merge gate.
- **An empty module or name still decodes.** A check at the codec would buy nothing: conformance is the
  only thing that can detect a code ref naming code that does not exist, and 3b does not re-interpret a
  received transaction. A test pins the current acceptance. This is the second pilot decision.
- **The Layer 3 guide query is duplicated**, in `docs/demo-cypher.md` and in `demo_layer3.rs`'s guide
  slide. Nothing keeps them in step.

All three are in issue #23, linked from PR #22.

## Process lessons from this session, worth carrying

- **Measure a guard, do not reason about it.** Two designs passed review and failed a two-crate probe.
  The lint suppression in particular is invisible to any single-file test, and the earlier spike had
  measured the same-crate case without noticing the difference.
- **Reviewer subagents still go idle.** Two of five did not deliver a second round when asked to resume.
  Every reviewer that was told to write a report *file* first delivered; spawning a fresh reviewer with a
  self-contained brief is cheaper than chasing one.
- **An executing reviewer earns its cost.** One verification pass applied the plan in a scratch copy and
  ran the real toolchain. It measured the golden contract-id hex, confirmed the stand-in matches
  wit-bindgen's output, and found four blocking omissions that reading alone had missed.
- **Independent measurement of the same value is worth having.** The golden hex the plan carries was
  measured twice, by two implementations written from the same spec, and they agreed.

## Housekeeping

- The merged branch `feature/guest-dispatch-codegen` still exists locally and on the remote. It is fully
  contained in `main` via PR #20 and is safe to delete.

## Artifacts

- Spec: `docs/superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md`
- Plan: `docs/superpowers/plans/2026-08-20-altcanton-typed-code-ref.md`
- Parent spec, whose §14 holds the remaining backlog:
  `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md`
- Contract-author reference: `docs/contract-language.md`
- Adversarial rig: `adversarial-guests/README.md`
- Graph queries and the Layer 3 demo walkthrough: `docs/demo-cypher.md`
- Theory: `docs/theory/ledger-model-foundations.md`
