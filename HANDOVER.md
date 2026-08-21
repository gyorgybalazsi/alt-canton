# Handover — alt-canton, 2026-08-21 (typed `CodeRef` merged; next is the derived-name surface)

**Next task: sub-project 3, the derived-name surface.** The spec is written and verified:
`docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md`. It has no plan yet.

**Answer §12 item 5 first.** It asks the pilot one question — `macro_rules!` or a proc macro — and a plan
written against the losing option is wasted work. The spec recommends the proc macro. Its first draft
recommended the opposite, on a cost that turned out to be false; §10.1 has the corrected numbers.

The pilot asked for this change directly: stop hand-writing `Template::NAME`, `Choice::NAME` and
`MODULE`. Derive both names from the Rust identifier and declare the module once per crate.

## Where the project is

Layers 1 and 2 merged. Layer 3 sub-project 3a (PR #13) and 3b (PR #17) merged. No single authoritative
graph exists; each participant holds its own Neo4j store and its own projected sub-DAG.

The guest-dispatch work has two sub-projects merged:

- **1, dispatch codegen (PR #20).** A guest's seven WIT exports come from one `templates:` list and one
  `choices:` list, via `altcanton_contract::guest!`.
- **2, the typed `CodeRef` (PR #22, merged 2026-08-21).** A code ref is two fields, not one `#`-joined
  string. Every parse is gone. The WIT world carries a `code-ref` record, the proto carries a `CodeRef`
  message, and a `Created` node carries `template_module` and `template_name`.

`main` is at the PR #22 merge. Verified there: `cargo check --workspace --all-targets` is clean, and the
non-Docker suites give 174 passed, 0 failed, 1 ignored.

## Verified state of `main`

**207 passed, 0 failed, 1 ignored.** Measure it in two groups, not one command:

```
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=1     # 13
cargo test -p altcanton-view  -- --test-threads=1     # 14
cargo test -p altcanton-ledger -- --test-threads=1    # 6
```

A single `cargo test --workspace` flakes on this machine. The `dlc-attestor-stack` containers sometimes
sit in a restart loop, and testcontainers then fails with `PortNotExposed` while Docker thrashes. That is
the environment, not the code — re-run the crate.

`cargo clippy --all-targets` gives seven warnings, all pre-existing: `altcanton-ledger/src/lib.rs:28`,
`altcanton-view/src/pipeline.rs:58` and `:267`, `altcanton-ledger/examples/demo.rs:5` and `:7`,
`altcanton-execution/tests/conformance.rs:110`, `altcanton-view/tests/e2e_multi_participant.rs:71`.

`cargo fmt --all --check` reports **487 diffs across 68 files**. Pre-existing compact style, not drift.
Do not "fix" it, and re-measure rather than quoting this number.

## Decisions the pilot already took, so do not re-open them

Both were the merge gate on PR #22, taken 2026-08-21, recorded in that PR's comments and in issue #23.

- **The four `guest!` guards stay untested, and `trybuild` is declined.** Its `.stderr` files pin rustc's
  exact wording and `rust-toolchain.toml` follows `stable`. If this is ever closed, do it with a
  hand-rolled compile-fail check that greps for **our own** authored substring — `declares a different
  MODULE`, `shares its MODULE and NAME`, `shares its template and NAME`, `Listed`. Those strings come
  from `concat!`/`stringify!`, so such a test never reads rustc's wording and does not rot.
- **An empty module or name may decode from the wire until sub-project 3d.** A codec check would cover a
  strict subset of a problem only conformance solves, and 3b does not re-interpret a received
  transaction. `an_empty_module_and_name_decode_successfully` pins today's behaviour.

## The trap that cost the most last session

**`#[deny(unreachable_patterns)]` inside a `macro_rules!` expansion is inert when the macro is defined in
another crate.** Every guest is another crate. Measured with controls: silent under `--force-warn`,
silent with `#![deny(..)]` at the guest's crate root, and silent for duplicate *literal* patterns with no
consts involved. It fires only when the macro is invoked in the crate that defines it, which here is
`altcanton-contract`'s own test module.

So `guest!`'s collision guards are `const` assertions, because a const-evaluation panic is a hard error
that crosses the crate boundary. `docs/superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md`
§7.5 tabulates the controls. **Do not "simplify" them back to the attribute.**

A second trap from the same session: comparing `MODULE` and `NAME` as strings is not a type check. Two
distinct Rust types with equal constants satisfy it, and then one export family answers as one type while
another answers as the other. The `Listed` marker trait is what closes that.

## The four guards `guest!` carries, and what sub-project 3 does to them

Each was broken by hand and each names the offending type. None is covered by a test.

| Guard | Mechanism | Message |
|---|---|---|
| 1. one module per package | `str_eq` assertion | `Note declares a different MODULE from the first listed template` |
| 2. no two templates share a key | `count_pair(..) == 1` | `Counter shares its MODULE and NAME with another listed template` |
| 3. no two choices share a key | `count_triple(..) == 1` | `Bump shares its template and NAME with another listed choice` |
| 4. a choice's template is listed | `Listed` trait bound | `the trait bound 'Ping: Listed' is not satisfied` |

Guard 4 is the load-bearing one. The per-template exports used to take the union of `templates:` with
each choice's `Choice::Tpl`, and that union was removed *because* guard 4 replaced it. Measured:
deleting guard 4 **and** dropping a template from a `templates:` list makes
`a_choices_template_is_listed_and_answers` fail. Deleting guard 4 alone goes unnoticed.

Sub-project 3 deletes none of them. §6 of its spec explains why, and §12 item 3 has the one open question
about `probes`.

## Sub-project 3, in short

Read the spec. The shape is three macros and no trait change:

```rust
altcanton_contract::module!("disclosure");          // once, in the guest's lib.rs

altcanton_contract::template!(Shared {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
});

altcanton_contract::choice!(Archive {
    type Tpl = Shared;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Shared) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: Shared) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
});
```

It removes 22 hand-written string constants across the four guests and adds four `module!` calls. The
traits keep their constants, so a hand-written impl stays legal and `guest!` does not change.

**The one question for the pilot: `macro_rules!` or a proc macro (§10.1, §12 item 5).**

```rust
#[altcanton_contract::template]          // the proc-macro form
impl Template for Iou {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
```

The spec's first draft declined the proc macro because it "costs three dependencies". That is false, and
§12.1 of the codegen spec had already measured why: `syn`, `quote` and `proc-macro2` are compiled by
every guest build today, because `serde`'s derive is itself a proc macro. The real cost is one new
workspace crate and zero new dependencies.

With that corrected, the proc macro wins on four counts. It keeps `impl Template for Iou` in the source,
which the `macro_rules!` form hides. It reads as ordinary Rust. It avoids a second
`#[allow(clippy::crate_in_macro_def)]`, and so avoids widening the `clippy --fix` footgun below. And it
can emit an authored error for a forgotten `module!`, which `macro_rules!` cannot.

Against it: one new crate, proc-macro debug ergonomics, and a `macro_rules!` version already measured
working end to end. This closes §14 item 6 of the codegen spec, which deferred exactly this
re-evaluation.

**What the verification pass corrected, so you do not re-derive it.** Four blocking findings, all
measured: `module!` must be invoked at the **crate root**, because `template!` reads `crate::`; a crate
can therefore carry only one derived module name, so one of `altcanton-contract`'s two test modules stays
hand-written; §12 item 2's recommended test location does not work, because all four guests are
`crate-type = ["cdylib"]` and emit no rlib; and a rename is **not** the silent hazard the first draft
claimed — the existing suite catches it loudly on both paths, with the messages recorded in §4.3.

## Repo facts worth knowing before you touch anything

- **No CI exists.** No `.github/workflows`, and `gh pr checks` reports nothing. Every quality claim rests
  on a local run whose output you paste.
- **`altcanton-contract` is a path dependency of every guest crate.** Editing it changes all four `.wasm`
  fixtures, even for a guest whose own source never changed. Expect fixture churn; it is not a mistake.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It suggests rewriting the macro's
  `crate::bindings` to `$crate::bindings`, which breaks every guest. The
  `#[allow(clippy::crate_in_macro_def)]` and its comment are why the crate is clippy-clean. Sub-project 3
  adds a second such path, `crate::__ALTCANTON_MODULE`, for the same reason.
- **A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest.** The
  `bindings` module it expands against is a hand-written stand-in. Only `just build-contracts` catches
  drift from wit-bindgen's real output. Keep the stand-in no more permissive than the real thing; it
  briefly derived `PartialEq` where wit-bindgen does not, and a review caught it.
- Guest crates are standalone, outside the workspace. Three sit under `example-contracts/` and `probes`
  sits under `adversarial-guests/`. Rebuild every fixture with `just build-contracts` from the repo root.
  Use absolute paths in manual commands — a persisting shell `cd` has cost time here.
- The Docker-backed suites are slow: `altcanton-view/tests/pipeline.rs` and
  `altcanton-store/tests/integration.rs` take about 125 seconds each. Always pass `-- --test-threads=1`.
- All `docker run` invocations in the `justfile` use `--rm` with no volume, so nothing survives a
  container stop. That is what makes changing every contract id free.
- **`just demo-layer3` appends to those databases.** `bootstrap()` only creates constraints and never
  clears data, so restart the containers for a clean run. A `Created` node written before PR #22 has no
  `template_module`, and `resolve_contract` fails loudly on it. The recipe says so.
- The demo's guide port and both store URIs are overridable (`GUIDE_PORT`, `ALICE_STORE_URI`,
  `BOB_STORE_URI`).
- **The Layer 3 guide query is duplicated**, in `docs/demo-cypher.md` and in `demo_layer3.rs`'s guide
  slide. Nothing keeps them in step. Issue #23 records it.

## After sub-project 3

**§14 item 1 of the parent spec: the error channel on five exports.** The four list exports gain
`result<list<string>, string>` and `consuming` gains `result<bool, string>`. That fixes the misleading
rejection §5.3 of the parent spec describes: an unknown choice makes `consuming` answer `false`, and
`controllers` then rejects while naming the wrong cause.

It is independent of sub-project 3 — the error channel touches the seven export signatures, sub-project 3
touches the trait impls — so either order works.
`the_five_channelless_exports_stay_silent_for_now` pins today's behaviour so that change shows in a diff.

Then §14 items 4 and 5: a cross-package test, and typed client commands with a shared library crate.

## Process lessons worth carrying

- **Measure a mechanism, do not reason about it, and measure it in the shape it will really take.** Two
  designs passed review and failed a two-crate probe. A single-file probe had missed both, because the
  defect only appears across a crate boundary.
- **Require every reviewer subagent to write a report file and reply short.** Reviewers asked to report in
  their reply alone go idle. Resuming a finished reviewer with `SendMessage` also failed twice — spawning
  a fresh one with a self-contained brief is cheaper.
- **One reviewer that executes the plan in a scratch copy is worth several that read it.** It measured the
  golden contract-id hash, confirmed the bindings stand-in matched wit-bindgen's real output, and found
  four blocking omissions that reading alone had missed. Tell it never to touch the real tree, and to
  check `git status` there before finishing.
- **State a measured number with the commit it was measured at.** The `cargo fmt` figure went stale three
  times in one session: 422, then 450, then 486, then 487.

## Housekeeping

- **No branches to clean up.** `main` is the only branch, local and remote. `feature/typed-code-ref`
  (PR #22) and `docs/spec-template-identity` (PR #24) were deleted after merging, and
  `feature/guest-dispatch-codegen` (PR #20) was already gone — an earlier handover claimed it survived,
  which was wrong.
- Issue #23 stays open as the record of three accepted gaps. It is not a blocker.

## Artifacts

- **Next task's spec:** `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md`
- Sub-project 2: `docs/superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md` and
  `docs/superpowers/plans/2026-08-20-altcanton-typed-code-ref.md`
- Sub-project 1, whose §14 holds the remaining backlog:
  `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md`
- Contract-author reference: `docs/contract-language.md`
- Adversarial rig: `adversarial-guests/README.md`
- Graph queries and the Layer 3 demo walkthrough: `docs/demo-cypher.md`
- Theory: `docs/theory/ledger-model-foundations.md`
