# Handover — alt-canton, 2026-08-21 (derived-name surface done; next is the error channel)

**Next task: §14 item 1 of the codegen spec, the error channel on five exports.** The four list
exports gain `result<list<string>, string>` and `consuming` gains `result<bool, string>`. That fixes
the misleading rejection §5.3 of that spec describes: an unknown choice makes `consuming` answer
`false`, and `controllers` then rejects while naming the wrong cause.
`the_five_channelless_exports_stay_silent_for_now` pins today's behaviour, so the change shows in a
diff. It has no spec and no plan yet.

Then §14 items 4 and 5 of the same spec: a cross-package test, and typed client commands with a
shared library crate.

## Where the project is

Layers 1 and 2 merged. Layer 3 sub-project 3a (PR #13) and 3b (PR #17) merged. No single
authoritative graph exists; each participant holds its own Neo4j store and its own projected sub-DAG.

The guest-dispatch work has three sub-projects done:

- **1, dispatch codegen (PR #20).** A guest's seven WIT exports come from one `templates:` list and
  one `choices:` list, via `altcanton_contract::guest!`.
- **2, the typed `CodeRef` (PR #22).** A code ref is two fields, not one `#`-joined string. Every
  parse is gone.
- **3, the derived-name surface (this branch, `feature/derived-name-surface`).** An author declares
  the module once per crate and never writes a template or choice name. The 22 hand-written name
  constants are gone from the four guests.

## What sub-project 3 built

Two attribute proc macros in a new crate, `altcanton-contract-macros`:

```rust
altcanton_contract::module!("counter");          // once, at the crate ROOT

#[altcanton_contract::template]
impl Template for Counter {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}

#[altcanton_contract::choice]
impl Choice for Increment {
    type Tpl = Counter;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<Vec<u8>, String> { /* … */ }
}
```

Each attribute injects the constants into the impl block the author writes and emits everything else
unchanged. The traits did not change, so a hand-written impl stays legal and `guest!` was not edited.
`type Tpl` and `const CONSUMING` stay in the body, because both are author decisions.

**Inside `altcanton-contract` the paths are `crate::module!` and `#[crate::template]`.** A crate
cannot name itself in edition 2024. The guests write `altcanton_contract::`.

## Verified state of this branch

Measure the suite in four groups, never one command. A single `cargo test --workspace` flakes on this
machine when another project's containers restart, and testcontainers then fails with
`PortNotExposed`.

```
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger -- --test-threads=1
cargo test -p altcanton-store  -- --test-threads=1
cargo test -p altcanton-view   -- --test-threads=1
cargo test -p altcanton-ledger -- --test-threads=1
just test-contracts
```

**219 passed, 0 failed, 2 ignored**, measured at the branch tip. `main` gives 207, 0 and 1. The
twelve new tests are ten in `altcanton-contract-macros` and two in `altcanton-contract`; the second
ignored test is the new crate's ````ignore` doc example. Per group: 186 non-Docker, 13 store, 14 view,
6 ledger.

`just test-contracts` runs four more, one per guest, which the workspace run does not reach.

**`just demo-layer3-up` was run on this branch and passed**, against two fresh databases. Alice
witnessed 4 of 5 transactions and Bob 3 of 5. Bob does not hold `Private`, because he never
witnessed its creation. `Revealed` is active in both stores, and Bob's store shows one exercise event
pointing at no contract, which is the divulged exercise whose target he does not hold. Both nodes
independently rejected `seq=4` and named the same already-archived contract. The party sets the
derived impls compute are the ones the stores hold. The recipe rebuilt all four fixtures on the way
through and `git status` stayed empty afterwards, which is a second, independent confirmation that
the conversion changes no emitted byte.

`cargo clippy --all-targets` gives the same **seven** pre-existing warnings as `main`, and the new
crate is clippy-clean.

`cargo fmt --all --check` reports **486** diffs across 68 files, against 487 before this work. The
count is not a quality gate, and chasing it is a mistake: this repo is written in a compact style
that rustfmt disagrees with, and the README says fmt is not enforced. Deleting eight compact constant
lines removed two diffs; one new compact `let … else` in `branching.rs` added one back. The rule that
matters is narrower — **never reformat an existing line, and write a new line in the style of the
file it joins.** Re-measure rather than quoting this number.

## Decisions the pilot took, so do not re-open them

- **An attribute proc macro, not `macro_rules!`** (2026-08-21, at the spec's §12 item 5). The spec
  recommended it on four counts. Three held; the fourth did not — see the traps below.
- **`syn` tracks 3** (2026-08-21, during execution). `disclosure`'s lock already carried syn 3.0.3,
  and one source cannot compile against both majors, because syn 3 drops the negative-impl marker
  from `ItemImpl::trait_`. The workspace and three older guest locks each gain one syn unit until
  they update. `quote` and `proc-macro2` were already everywhere.
- **The four `guest!` guards stay untested, and `trybuild` is declined** (2026-08-21, PR #22's merge
  gate, issue #23). If ever closed, use a hand-rolled compile-fail check that greps our **own**
  authored substring, never rustc's stderr. The new attributes need no such workaround: their errors
  are unit-tested directly, because the expansion is a plain function over a `TokenStream`.
- **An empty module or name may decode from the wire until sub-project 3d** (same gate).

## The traps this sub-project measured

- **A proc macro cannot author the error for a forgotten `module!`.** The spec's §10.1 claimed it
  could, and that was its fourth reason for preferring the proc macro. Measured: the error is
  `error[E0425]: cannot find value '__ALTCANTON_MODULE' in the crate root`, once per derived
  template, exactly as the `macro_rules!` form would give. A macro sees only the item it is attached
  to, so it cannot detect a missing sibling item. The searchable constant name plus
  `docs/contract-language.md` are the whole mitigation. The decision does not turn on this.
- **The committed `.wasm` fixtures are not reproducible with today's toolchain.** A rebuild of an
  *unmodified* guest source does not reproduce the committed hash. So comparing a rebuilt fixture
  against the committed one proves nothing. The comparison with power is: rebuild the pre-change
  source **today, under the same dependency graph**, and compare that against the converted build.
  Under that control this conversion is byte identical for `counter`, `iou` and `disclosure`, and 25
  bytes smaller for `probes`, whose two hand-written module constants become one. Sabotaging one
  token of `Iou::signatories` moved the hash, which is what gives the check power.
- **The fixtures also move when the macro crate's dependency graph changes.** That graph feeds every
  downstream crate's symbol-mangling hash, so the syn 3 bump moved all four fixtures without
  changing a byte of emitted logic. Do not read a changed fixture as a changed behaviour.
- **Conformance cannot detect a changed guest**, and this cost real coverage. It re-runs the same
  guest fixture and compares the result against itself, so a changed guest changes both sides
  equally. `conformance.rs::tampered_signatory_is_nonconformant` tampers with the *recorded
  transaction*, which is a different check. `iou` had one test reading the created `amount` alone, so
  a build whose `Iou::signatories` returned an extra party passed the whole suite, 44 of 44. Issue
  #27 closed that hole for `iou`. **When a guest's behaviour needs cover, only a test that reads the
  produced transaction gives it.**
- **`#[deny(unreachable_patterns)]` inside a `macro_rules!` expansion is inert when the macro is
  defined in another crate** (from sub-project 2, still true). Every guest is another crate. So
  `guest!`'s collision guards are `const` assertions, because a const-evaluation panic is a hard
  error that crosses the crate boundary. **Do not "simplify" them back to the attribute.**
- **Comparing `MODULE` and `NAME` as strings is not a type check** (from sub-project 2). Two distinct
  Rust types with equal constants satisfy it. The `Listed` marker trait closes that.

## The four guards `guest!` carries

Sub-project 3 deleted none of them, and guard 1 is not weakened: a hand-written impl can still typo
its `MODULE`, which is guard 1's original hazard.

| Guard | Mechanism | Message |
|---|---|---|
| 1. one module per package | `str_eq` assertion | `Note declares a different MODULE from the first listed template` |
| 2. no two templates share a key | `count_pair(..) == 1` | `Counter shares its MODULE and NAME with another listed template` |
| 3. no two choices share a key | `count_triple(..) == 1` | `Bump shares its template and NAME with another listed choice` |
| 4. a choice's template is listed | `Listed` trait bound | `the trait bound 'Ping: Listed' is not satisfied` |

Guard 4 is the load-bearing one. Deleting it **and** dropping a template from a `templates:` list
makes `a_choices_template_is_listed_and_answers` fail. Deleting guard 4 alone goes unnoticed.

## Repo facts worth knowing before you touch anything

- **No CI exists.** No `.github/workflows`, and `gh pr checks` reports nothing. Every quality claim
  rests on a local run whose output you paste.
- **`altcanton-contract` is a path dependency of every guest crate**, and it now depends on
  `altcanton-contract-macros`. Editing either changes all four `.wasm` fixtures, even for a guest
  whose own source never changed.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It suggests rewriting `guest!`'s
  `crate::bindings` to `$crate::bindings`, which breaks every guest. The
  `#[allow(clippy::crate_in_macro_def)]` and its comment are why the crate is clippy-clean. The proc
  macro needed no second such allow: the lint applies to a `macro_rules!` body, and a proc macro is
  not one.
- **A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest.** The
  `bindings` module it expands against is a hand-written stand-in. Only `just build-contracts`
  catches drift from wit-bindgen's real output.
- **A guest crate's own tests run on the host target**, including its generated `bindings` and its
  `export!` call, with no `crate-type` change. `just test-contracts` runs all four, and `just test`
  now depends on it.
- Guest crates are standalone, outside the workspace. Three sit under `example-contracts/` and
  `probes` sits under `adversarial-guests/`. Rebuild every fixture with `just build-contracts` from
  the repo root. Use absolute paths in manual commands — a persisting shell `cd` has cost time here.
- The Docker-backed suites are slow: `altcanton-view/tests/pipeline.rs` and
  `altcanton-store/tests/integration.rs` take about 125 seconds each. Always pass
  `-- --test-threads=1`.
- All `docker run` invocations in the `justfile` use `--rm` with no volume, so nothing survives a
  container stop. That is what makes changing every contract id free.
- **`just demo-layer3` appends to those databases.** `bootstrap()` only creates constraints and never
  clears data, so restart the containers for a clean run.
- The demo's guide port and both store URIs are overridable (`GUIDE_PORT`, `ALICE_STORE_URI`,
  `BOB_STORE_URI`).
- **The Layer 3 guide query is duplicated**, in `docs/demo-cypher.md` and in `demo_layer3.rs`'s guide
  slide. Nothing keeps them in step. Issue #23 records it.

## Process lessons worth carrying

- **Measure a mechanism, do not reason about it, and measure it in the shape it will really take.**
  A three-crate spike settled the proc-macro form before the plan was written, and it corrected three
  of the spec's claims.
- **Every comparison needs a control.** Two fixture measurements in this sub-project looked
  meaningful and were void: one compared a build against itself, and one compared against a
  fixture no current toolchain reproduces. A deliberate one-token sabotage is what proved the
  comparison could detect anything at all.
- **Check which revision you extracted.** `git show HEAD~2:file` gave the converted source, not the
  pre-change one, and the resulting "byte identical" reading was worthless.
- **State a measured number with the commit it was measured at.** The `cargo fmt` figure went stale
  four times in one session on the last sub-project: 422, 450, 486, 487. It is 485 now.
- **Require every reviewer subagent to write a report file and reply short.** Reviewers asked to
  report in their reply alone go idle. Resuming a finished reviewer with `SendMessage` also failed
  twice — spawn a fresh one with a self-contained brief.

## Housekeeping

- **This work merged as PR #26**, seventeen commits, from `feature/derived-name-surface`. Delete that
  branch after merging, as PRs #20, #22 and #24 were. `main` is otherwise the only branch.
- Issue #23 stays open as the record of three accepted gaps. It is not a blocker.
- Issue #27 is closed: the `iou` party-set assertions landed.

## Artifacts

- **This sub-project:** `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md` and
  `docs/superpowers/plans/2026-08-21-altcanton-template-identity.md`, whose last section lists the
  five corrections execution produced.
- Sub-project 2: `docs/superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md` and
  `docs/superpowers/plans/2026-08-20-altcanton-typed-code-ref.md`
- Sub-project 1, whose §14 holds the remaining backlog:
  `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md`
- Contract-author reference: `docs/contract-language.md`
- Adversarial rig: `adversarial-guests/README.md`
- Graph queries and the Layer 3 demo walkthrough: `docs/demo-cypher.md`
- Theory: `docs/theory/ledger-model-foundations.md`
