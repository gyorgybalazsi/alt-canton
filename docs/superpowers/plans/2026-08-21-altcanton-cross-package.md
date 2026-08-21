# The cross-package authoring pattern — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development
> (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** One package can name another package's contracts, so an author can create and exercise
across a package boundary, and §7.1 stops being a claim read from the code.

**Architecture:** A package that other packages import keeps its templates in a plain library crate,
and a thin component crate lists them. `guest!`'s marker trait gains a type parameter, so guard 4
keeps checking type identity and starts working across crates.

**Tech Stack:** Rust 2024, `cargo component` 0.21.1, `wit-bindgen` 0.41.0, `wasmtime` 45, `just`.

**Spec:** `docs/superpowers/specs/2026-08-21-altcanton-cross-package-design.md`

## This plan does not promote its spike

The previous sub-project promoted its spike, because the spike was the change. This one does not.
The spike answered design questions with throwaway crates named `spike-tokens`, `spike-tokens-lib`
and `spike-market`, and a probe that `panic!`s to print transactions. None of that is shippable.

**Use the spike as the answer key for two things only:** the `ListedIn` change to `guest.rs`, which is
correct as written, and the crate layout in §7 of the spec. Write everything else fresh.

The spike lives in `.claude/worktrees/spike+cross-package`. Its report is
`<scratchpad>/crosspkg-spike.md`.

## This plan depends on two pull requests landing first

The pilot took both on 2026-08-21, after reopening a decision settled at PR #22's gate.

1. **Pin the toolchain.** `rust-toolchain.toml` says `channel = "stable"`, so rustc floats and every
   release can change diagnostic wording. Pin it to `1.97.1`, which is the current rustc, so the pin
   costs no fixture churn today. Its own small pull request, before anything here.
2. **Adopt `trybuild` and cover all four `guest!` guards**, closing issue #23. The objection recorded
   in the codegen spec's §9.3 was that expected-stderr files break across compiler versions. Pinning
   removes that. `trybuild` is the standard tool for this in the Rust ecosystem, and a hand-rolled
   compile-fail harness would be bespoke machinery only this repo knows.

**One requirement this plan places on the prerequisite.** `guest!` expands
`impl crate::bindings::Guest for Component`, and a `trybuild` case is compiled as its own crate with
no `bindings` module. Without a stand-in, every guard case emits an unresolved-module error beside
the guard failure, and the `.stderr` files stop being readable evidence. Each case must therefore
carry **its own** minimal `mod bindings`, copied from the stand-in in
`crates/altcanton-contract/src/bindings.rs`. It cannot import that one: `lib.rs:30` gates it behind
`#[cfg(test)]`, so it does not exist in a normal build, and `guest!` resolves `crate::bindings`
against the case crate in any event. If the prerequisite lands without that, the cases this plan
updates in Task 1 will be asserting noise.

**Order matters, and this order is deliberate.** `trybuild` lands *before* this work, against guard 4
as it stands. Then this plan changes guard 4's mechanism, and the resulting `.stderr` diff is the
evidence that it still rejects the same programs. That is strictly better than the hand-run sabotages
an earlier draft of this plan relied on, because it cannot be forgotten.

**Verify the pin changes nothing.** `channel = "1.97.1"` and `channel = "stable"` name the same
compiler today, so the four fixtures must not move when the pin lands. Rebuild and check. If they do
move, the pin is not what this plan assumes it is, and issue #30 has another cause nobody has found.

**Then start a fresh branch from `main`**, after both prerequisites have landed. The spec and this
plan are untracked in the spike worktree, so copy both across before Task 1; they are the only files
that travel. Delete the spike worktree afterwards. Nothing else in it is meant to survive.

## The pilot's decisions, taken 2026-08-21

1. **Do item 4 properly, both directions, with the shared library crate.** Not the exercise direction
   alone, and not a claim that the existing nesting test already suffices.
2. **Split only the package that gets imported.** `counter`, `iou`, `disclosure` and `probes` keep
   their present shape.
3. **Guard 4 stays a type check.** The pilot challenged an earlier proposal to compare keys instead,
   and that challenge was correct: a key check accepts a program where two Rust types share a
   `MODULE` and a `NAME`. See spec §4.1.

Do not re-open these.

## Global Constraints

- Rust edition 2024. Do not raise `rust-version`.
- **This plan happens to add no dependency**, which is an observation and not a rule. A dependency is
  allowed when it earns its place; justify it in the pull request, per the repo's normal practice.
  Earlier plans wrote "zero new dependencies" as a constraint, and that overstated it — the argument
  cost this project a real option once already, when `trybuild` was declined partly on that footing.
  The three new crates sit outside the workspace, like every guest.
- No change to the `Template`, `Choice` or `Ledger` traits.
- No change to the WIT world, the host, the model, the store, the proto or the wire format.
- No change to `guest!`'s invocation form, and no change to guards 1, 2 or 3.
- Every new crate declares an empty `[workspace]` table, or it cannot build in a worktree.
- **Never run `cargo clippy --fix` on `altcanton-contract`.**
- No reformatting. `cargo fmt --all --check` is not a gate here.
- **Never append a command after the one being measured.** `just build-contracts > log 2>&1; echo
  "EXIT=$?"` reports success whatever the recipe does.
- **Read a build log before reading a fixture hash.** Three of four hashes once matched only because
  the recipe had not reached them yet.
- **Do not compare a rebuilt fixture against a committed one from another checkout.** See issue #30.

## Baseline

**The table below is `16a5174`, which is `main` *before* the two prerequisites.** It is here for
continuity with the previous sub-project, not as this plan's starting point. Both prerequisites add
tests to `altcanton-contract`, which the non-Docker group counts, so **re-measure every row once they
land** and treat that as the real baseline. Comparing this plan's result against the table below
would credit it with the prerequisites' tests.

| Group | Result |
|---|---|
| non-Docker workspace | 195 passed, 0 failed, 2 ignored |
| `altcanton-execution` alone | 52 passed |
| `altcanton-contract` alone | 19 passed |
| `altcanton-store` / `view` / `ledger` | 13 / 14 / 6 |
| `just test-contracts` | 4 passed |
| `cargo clippy --all-targets` | 7 warnings |

Measure in four groups, never one command. Run the three Docker crates as separate, sequential
`cargo test -p` invocations while the `dlc-attestor-stack` containers loop.

## Task 1 — Give guard 4 a type parameter

- [ ] Add `pub trait ListedIn<G> {}` to `crates/altcanton-contract/src/guest.rs`, with the comment
      explaining why the parameter exists.
- [ ] Re-export it from `lib.rs`. `Listed` disappears from that same `pub use` two steps below, so
      the line ends as `pub use guest::{count_pair, count_triple, str_eq, ListedIn};`.
- [ ] In `guest!`, declare `struct AltcantonGuest;` and implement `ListedIn<AltcantonGuest>` for each
      listed template, in place of `impl Listed`.
- [ ] Change guard 4's bound to `T: $crate::ListedIn<AltcantonGuest>`.
- [ ] **Record the third reserved item name.** The expansion now declares `AltcantonGuest` beside
      `HostLedger` and `Component`. `docs/contract-language.md:181` says the macro reserves *two*
      names, and that sentence becomes false in this task, not in Task 4. Fix it here, so the tree is
      never in a state where the docs deny a collision an author can hit.
- [ ] **Delete `Listed`.** Nothing implements it by hand and nothing else reads it. The repo's rule is
      to remove dead code rather than comment it out.
- [ ] Fix the two other lines this task falsifies. `docs/contract-language.md:179` quotes guard 4's
      failure as `bound '_: Listed' is not satisfied`, and its "Keeping this current" list at line 459
      names `Listed` among the guards. Both must name `ListedIn`.
- [ ] Update the guard-4 `trybuild` case's `.stderr` with `TRYBUILD=overwrite`, and **read the diff
      before accepting it**. It must still show a rejection, now naming `ListedIn<AltcantonGuest>`
      rather than `Listed`. A diff that shows the error *disappearing* means the guard was silently
      dropped, which is the failure this whole task risks.
- [ ] Add a second `trybuild` case: a twin type, defined in a nested module with the same `MODULE` and
      `NAME` as a listed template, used as a choice's `Tpl` while only the original is listed. **This
      is the case a key comparison accepts**, and it is the one that justifies the whole design. The
      spike measured it as `E0277`; this makes it permanent.
- [ ] Rebuild the four fixtures and run the non-Docker group and `just test-contracts`.
- [ ] Commit: `refactor(contract): let guard 4 reach across a crate boundary`.

Both `trybuild` steps come **before** the commit on purpose. Updating a `.stderr` after committing
leaves one commit in the history whose tests fail, and this plan's own rule is that every commit is
green.

**Expect no behavioural change.** This task alters a compile-time guard only. The four fixtures move
because `altcanton-contract` is a path dependency of every guest, and the suite counts must not.

## Task 2 — The two example packages

Names: **`token`** defines, **`market`** imports. They follow the existing lowercase module style
(`counter`, `iou`, `disclosure`) and they teach the relationship in two words. Renaming later is
cheap; renaming after `docs/contract-language.md` teaches from them is not.

Package names follow the existing convention, where the directory is bare and the crate carries a
suffix: `counter/` holds `counter-guest`. So `token/` holds `token-guest`, `market/` holds
`market-guest`, and `token-lib/` holds `token-lib`.

- [ ] `example-contracts/token-lib`: a plain library crate. `module!("token")`, a `Token` template,
      and a `Transfer` choice. No `bindings`, no `guest!`, no `cdylib`.
- [ ] `example-contracts/token`: the component crate. Depends on `token-lib`, holds `bindings`, and
      one `guest!` listing the library's types. Nothing else.
- [ ] `example-contracts/market`: the component crate. `module!("market")`, a `Listing` template, a
      `Mint` choice that creates a `Token`, and a `Resell` choice that exercises `Transfer`. Depends
      on `token-lib` and lists only what it defines.
- [ ] Each of the three declares an empty `[workspace]`.
- [ ] Generate and **commit** `src/bindings.rs` for `token` and `market`. Every existing guest commits
      its generated bindings, and `cargo component build` writes them.
- [ ] Add `token` and `market` to `just build-contracts`, and all three to `just test-contracts`.
- [ ] Build and **commit** both new fixtures. Task 3's test cannot run without them.
- [ ] Give each new crate exactly one test, so the expected count is determinate:
      `token-lib` asserts its code refs, as the four guests do; `market` asserts its own; and `token`
      asserts its `guest!` answers for a template it does **not** define, which is the case no
      existing crate covers.
- [ ] Commit: `feat(examples): add a package pair that crosses a package boundary`.

**`market` must not list `Token` or `Transfer`.** A package lists what it defines. If listing an
import ever becomes necessary, stop: guard 1 rejects a template from another module, and that
rejection is correct.

**Dispose the "choice on another package's template" claim, and expect it to be awkward.** The spec's
§5 says a package cannot define a choice on another package's template, and calls it untested.

- [ ] Try it as a `trybuild` case first. **It needs a two-crate fixture**, which the other cases do
      not: two different `MODULE` values require two crates, because `module!` is declared once per
      crate root. A single `.rs` case file cannot express it.
- [ ] If a two-crate fixture proves impractical, fall back: give `market` the offending choice, build,
      record the exact error in the commit body, and delete the choice. Then file an issue so the gap
      has an owner.

Either way it gets a disposition. What it must not get is a sentence in the spec and nothing else.

## Task 3 — Prove §7.1 in both directions

- [ ] Add a test file to `altcanton-execution` registering both components.
- [ ] Assert the create direction: exercising `Mint` yields a consequence `Create` whose code ref is
      `token#Token`, with the signatories the `token` package computes.
- [ ] Assert the exercise direction: exercising `Resell` yields a nested `Exercise` with choice
      `Transfer`, whose own consequence creates a `token#Token`.
- [ ] Assert both transactions' shape, not only that they succeeded. A test that only checks `is_ok`
      would pass against a host that routed everything to one component.
- [ ] Run the non-Docker group and `just test-contracts`.
- [ ] Commit: `test(execution): prove a package can create and exercise across a package boundary`.

**Prove these can fail.** Change `Mint`'s body to create a `Listing` instead of a `Token`, rebuild the
`market` fixture, and confirm the create-direction assertion fails on the code ref rather than on the
call succeeding. Restore and rebuild. Record the observed failure in the commit body.

That sabotage is worth more than it looks. A cross-package test that only checks `is_ok` passes
against a host that routes every call to one component, which is the exact thing §7.1 claims it does
not do.

**Do not assert contract ids, and do not leave that silent.** The spec's §12 records that
cross-package id derivation was not examined, and this plan does not examine it either. Asserting an
id here would pin behaviour nobody has checked, and saying nothing would ship a gap with no owner.
File an issue in Task 5 naming exactly what was not measured: whether an id derived for a foreign
template commits to the defining package's module rather than the calling one. Link it from the
spec's §12.

## Task 4 — Documentation

- [ ] `docs/contract-language.md`: how one package imports another, when a package needs the
      library-crate split and when it does not, and that a package cannot define a choice on another
      package's template.
- [ ] The codegen spec's §7.3 says "No test exercises the path". Correct it and point at this work.
- [ ] `CHANGELOG.md`: the pattern, the marker change, `Listed`'s removal, and the two new packages.
- [ ] Commit: `docs: record the cross-package authoring pattern`.

## Task 5 — The full gate, then the handover

- [ ] Run all four test groups plus `just test-contracts`. Paste each result.
- [ ] Run `cargo clippy --all-targets` and confirm 7 warnings.
- [ ] Run `just demo-layer3-up`, confirm it passes, then `pkill -f demo_layer3` and
      `just neo4j-layer3-stop`.
- [ ] Confirm `git status` is empty afterwards, using `git -C <path>` — a `cd` inside a `just` recipe
      leaks into the next shell command.
- [ ] File the contract-id issue described in Task 3, and link it from the spec's §12.
- [ ] Rewrite `HANDOVER.md`.
- [ ] Delete the spike worktree, once the spec and plan have travelled.
- [ ] Open the pull request.

## The spec's four open points, resolved

1. **Delete `Listed` or deprecate it.** Delete, in Task 1. Nothing implements it by hand, nothing
   reads it after guard 4 changes, and the repo's rule is to remove dead code.
2. **Do the new fixtures get committed.** Yes, both components, in Task 2. The test cannot run
   without them, and they follow the four that exist. The fixture count goes from four to six, which
   makes issue #30 slightly worse and does not block this work. `token-lib` produces no fixture,
   because it is not a component.
3. **Does guard 4's rejection become a test.** Yes, and this reverses issue #23. The pilot reopened
   that decision on 2026-08-21 and chose `trybuild`, on the grounds that it is the ecosystem standard
   and a hand-rolled harness is not. Pinning the toolchain removes the version fragility that
   justified declining it. Guard 4 gets two cases: an unlisted template, and the twin type. **The gap
   is closed rather than accepted**, which matches the pilot's standing rule.
4. **Naming.** `token` and `market`, per Task 2.

## Expected end state

| Group | Expected |
|---|---|
| non-Docker workspace | the re-measured baseline, plus 3, or plus 4 |
| `just test-contracts` | 7 passed |
| `cargo clippy --all-targets` | 7 warnings |
| committed fixtures | 6 |

The additions, counted rather than guessed:

| Where | What | Counts in |
|---|---|---|
| Task 1 | twin-type `trybuild` case | non-Docker workspace |
| Task 2 | the foreign-`Tpl` case, **if** the two-crate fixture works | non-Docker workspace |
| Task 2 | one test each in `token-lib`, `token`, `market` | `just test-contracts` |
| Task 3 | create direction, exercise direction | non-Docker workspace |

Guard 4's existing case is *updated*, not added, so it changes no count. The absolute workspace number
cannot be written here, because it depends on how many cases the prerequisite lands.

**A number alone is not a pass.** If `just test-contracts` reads 4, the three crates never reached the
recipe. If the workspace group matches the baseline exactly, Task 3's tests were never added.

The workspace group gains Task 3's two tests and nothing else, because the three new crates sit
outside the workspace and `cargo test --workspace` never reaches them. `just test-contracts` gains
one test per new crate, which Task 2 makes exact rather than conditional.

**Re-measure rather than trusting this table.** These numbers are the baseline plus arithmetic, not a
run. If the workspace group lands on 195, Task 3's tests were never added; if `just test-contracts`
lands on 4, the three crates were never wired into the recipe. Either number is a silent pass
otherwise.

## What this plan does not touch

- The store, the view, the ledger, the proto and the Layer 3 wire format.
- `counter`, `iou`, `disclosure` and `probes`, beyond their fixtures moving.
- Cross-package contract id derivation, and a choice on another package's template. Both are recorded
  as untested in the spec's §12.
- Codegen spec §14 item 5, typed client commands. It needs the library crate this plan lands, and
  nothing else here blocks it.
