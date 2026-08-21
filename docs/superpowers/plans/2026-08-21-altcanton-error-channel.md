# The error channel on the guest exports — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development
> (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** A guest export that cannot answer names its own fault, and the host reports that fault
instead of guessing at it.

**Architecture:** Five WIT exports gain `result<..., string>`. The host wraps every guest error with
the export it called and the code ref it called on. The generated table answers `Err` on its
fall-throughs, and the four list helpers propagate a decode failure instead of answering emptily.

**Tech Stack:** Rust 2024, `cargo component` 0.21.1 for the guest fixtures, `wit-bindgen` 0.41.0,
`wasmtime` 45, `just` for the recipes.

**Spec:** `docs/superpowers/specs/2026-08-21-altcanton-error-channel-design.md`

## This plan promotes a spike, it does not build from nothing

**The pilot chose promotion on 2026-08-21.** A throwaway spike already implements every runtime
change this plan describes, and its suites are green. The spike lives in the worktree
`.claude/worktrees/spike+error-channel`, uncommitted, on top of `d5f6e65`.

So this plan does two things. It slices that working tree into atomic commits, and it finishes the
four things the spike deliberately left out.

**The reference implementation is saved** at
`<scratchpad>/final-state/spike.patch`, 3114 lines. Treat it as the answer key for the runtime
changes, not as a commit to apply whole.

### What the spike already has, green

- The five WIT signatures, and the host's `party_list_export` and `consuming_of`.
- The generated table's five `Ok(..)` arms and five `Err(..)` fall-throughs.
- The four list helpers returning `Result<Vec<Party>, String>`.
- The one message convention across all seven exports.
- The `probes` hand-written table, with every probe preserved.
- Four guest manifests declaring themselves workspace roots.
- Regenerated `bindings.rs` for three guests, and four rebuilt `.wasm` fixtures.
- `toolchain.rs` reading the error channel on a real compiled component.

### What the spike deliberately left out

1. **The host-side composed-message tests.** The spike measured every message with a throwaway probe
   and then deleted it. Nothing asserts the composed text today. Spec §9.2 requires it.
2. **The docs.** `contract-language.md`, `adversarial-guests/README.md`, `CHANGELOG.md`.
3. **The Docker-backed suites.** Not run.
4. **Any commit at all.** The branch carries no history.

## The pilot's decisions, taken 2026-08-21

1. **Close the decode gap now**, rather than filing it. A conceded gap gets closed.
2. **Carry the guest manifest fix in this pull request**, because the work cannot build without it.
3. **The host names the code ref, and the guest message stays bare** — extended to all seven exports.

Do not re-open these.

## Global Constraints

- Rust edition 2024. Do not raise `rust-version`.
- **Zero new dependencies.** No crate is added and no version moves.
- No change to the `Template`, `Choice` or `Ledger` traits.
- No change to the model, the store, the proto or the Layer 3 wire format.
- No new `RejectionReason` variant and no new `ExErr` variant.
- No change to `guest!`'s invocation form and no change to its four guards.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It rewrites `crate::bindings` to
  `$crate::bindings` inside `guest!` and breaks every guest.
- No reformatting. `cargo fmt --all --check` is not a gate in this repo. Never reformat an existing
  line, and write a new line in the style of the file it joins.
- Guest crates sit outside the workspace. Use absolute paths in every manual command, because a
  persisting shell `cd` has cost this project time.
- **Never append a command after the one being measured.** `just build-contracts > log 2>&1; echo
  "EXIT=$?"` reports success whatever the recipe does. The spike lost a measurement to exactly this.

## Baseline, measured at `d5f6e65` before any edit

| Group | Result |
|---|---|
| non-Docker workspace | 187 passed, 0 failed, 2 ignored |
| `altcanton-contract` alone | 18 passed |
| `just test-contracts` | 4 passed |
| `cargo clippy --all-targets` | 7 warnings |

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

## The promotion mechanic

The branch has no commits, so nothing needs rewriting. Reset the working tree to `d5f6e65`, then
rebuild each slice from the answer key and commit it.

- [ ] Save the answer key outside the repo, if it is not already saved.
- [ ] Rename the branch to `feature/error-channel`.
- [ ] `git checkout -- .` to return the tree to `d5f6e65`, keeping the two untracked doc files.
- [ ] Work forward through the tasks below, committing each.

**Every commit must compile and every commit must be green.** A commit that changes guest-visible
code rebuilds the four fixtures before it is made. Three tasks do that, so budget three rebuilds.

**Stage intentionally.** Use `git add <file>`, never `git add .` or `git add -A`.

## Task 1 — Give each guest crate its own workspace root

The four guest crates sit outside the workspace through the root manifest's
`exclude = ["example-contracts", "adversarial-guests"]`. Those paths resolve against the real
checkout, so a guest inside a worktree walks up, finds the root manifest, and is neither a member nor
excluded.

- [ ] Add an empty `[workspace]` table to each of the four guest manifests, above `[lib]`, with the
      three-line comment explaining why it is there.
- [ ] Verify `just build-contracts` succeeds. Read the log, not the exit code.
- [ ] **Revert the four rebuilt `.wasm` files.** This task changes no guest behaviour, so it commits
      no fixture. The committed fixtures still match the committed ABI, and Task 3 rebuilds them
      where the ABI actually moves.
- [ ] Verify `just test-contracts` and the execution suite pass against the **committed** fixtures.
      That is the behavioural check, and it replaces a byte check that cannot work here.
- [ ] Commit the four manifests alone: `build: give each guest crate its own workspace root`.

**A fixture's bytes depend on the absolute build path.** Measured on 2026-08-21, in two steps. A
pristine copy of `d5f6e65`, built outside the repo with no change at all, reproduces none of the four
committed hashes. A second build in this worktree, with no source change between them, reproduces its
own output exactly and leaves `git status` empty.

So the build **is** deterministic, and the checkout location is the variable. Earlier notes in this
repo, including `HANDOVER.md`, call the fixtures "not reproducible with today's toolchain". That
reading is wrong, and this plan corrects it.

Two consequences. Compare a rebuilt fixture only against another build at the same path, never
against the committed bytes from a different checkout. And expect a rebuild in the main checkout to
churn all four fixtures after this branch merges, because these were built in a worktree.

**Why first.** Nothing else in this plan can be built in a worktree until this lands.

## Task 2 — Name the code ref on the two exports that already have a channel

This is a pure refactor on today's ABI. It establishes the convention that Task 3 then follows, so
the branch never carries two wordings at once.

- [ ] In `interp.rs`, change `precond`'s wrapper to `Precondition on {code_ref} failed: {msg}`.
- [ ] In `interp.rs`, change `run_choice_body`'s pass-through to
      `Exercise on {code_ref} failed: {msg}`.
- [ ] In `guest.rs`, make the `precond` fall-through answer `unknown template` and the
      `exercise_choice` fall-through answer `no choice {c}`.
- [ ] In `probes/src/lib.rs`, make its `exercise_choice` fall-through answer `no choice {c}`.
- [ ] Update the three in-crate tests that asserted the code ref:
      `an_unknown_template_is_rejected_by_precond`,
      `an_unknown_choice_is_rejected_by_exercise_choice_and_named`, and
      `a_foreign_module_is_rejected_by_precond`. Assert the exact bare message with `assert_eq!`.
- [ ] Add two tests to `error_kinds.rs` asserting the composed text:
      `Precondition on counter#Nope failed: unknown template` and
      `Precondition on counter#Counter failed: count must be >= 0`.
- [ ] Rebuild the fixtures with `just build-contracts`.
- [ ] Run the non-Docker group and `just test-contracts`.
- [ ] Commit: `refactor(execution): name the code ref on every guest rejection`.

**Prove the new tests can fail.** Revert one host wrapper, confirm the matching test fails and names
the wrong text, then restore it. A test that cannot fail proves nothing. Record the observed failure
in the commit body.

## Task 3 — Give five exports an error channel

- [ ] Change the five signatures in `crates/altcanton-execution/wit/contract.wit`.
- [ ] Mirror them in the `crates/altcanton-contract/src/bindings.rs` stand-in.
- [ ] In `interp.rs`, map each guest error to `ExErr::Reject`, wrapped as
      `{which:?} on {code_ref} failed: {msg}` and `Consuming on {code_ref} failed: {msg}`.
- [ ] In `guest.rs`, wrap the five arms in `Ok(..)` and answer `Err(..)` on each fall-through, using
      the bare messages Task 2 established.
- [ ] In `probes/src/lib.rs`, adapt the five exports. **Its fall-throughs answer `Ok(vec![])` and
      `Ok(false)`, never `Err`.** `Mute` must keep reaching the host as an empty party set, because
      that is the fault the rig measures.
- [ ] Rename `the_five_channelless_exports_stay_silent_for_now` to
      `the_five_exports_report_a_key_they_do_not_know`, and assert the exact bare messages. That
      rename is the change sub-project 1's pin was written to make visible.
- [ ] Update the remaining in-crate assertions from bare values to `Result`.
- [ ] Update `toolchain.rs`: `consuming` moves to the `Result` form, and the unknown-choice case
      reads the error channel on the real compiled component.
- [ ] Add one test to `error_kinds.rs` asserting
      `Consuming on counter#Counter failed: no choice Ghost`.
- [ ] Rebuild the fixtures with `just build-contracts`.
- [ ] Run the non-Docker group and `just test-contracts`.
- [ ] Commit: `feat(wit): give five guest exports an error channel`.

**Check `error_kinds.rs` and `purity.rs` pass unchanged.** That is the evidence the adversarial rig
still measures its own faults rather than the new channel. If either needs editing, stop: the rig has
been weakened and the plan must say how.

## Task 4 — Propagate a decode failure from the four list helpers

- [ ] Change `tpl_signatories`, `tpl_observers`, `choice_controllers` and `choice_observers_of` in
      `crates/altcanton-contract/src/lib.rs` to return `Result<Vec<Party>, String>` and propagate
      with `?`.
- [ ] Drop the now-redundant `Ok(..)` wrappers from the four list arms in `guest.rs`.
- [ ] Adapt the three `probes` arms that call those helpers.
- [ ] Fix the one in-crate assertion on `choice_controllers::<Bump>`.
- [ ] Add `an_undecodable_choice_argument_is_reported_not_swallowed` to `guest.rs`'s tests.
- [ ] Add one test to `error_kinds.rs` asserting the composed decode message on the exercise path.
- [ ] Rebuild the fixtures with `just build-contracts`.
- [ ] Run the non-Docker group and `just test-contracts`.
- [ ] Commit: `feat(contract): report an undecodable argument instead of swallowing it`.

**The control that gives this task meaning.** Before the change, both an unknown choice and an
undecodable argument produced `Controllers on counter#Counter returned no parties`. Record the new
message in the commit body, so a reader sees the two faults separate.

## Task 5 — Documentation

- [ ] `docs/contract-language.md`: record the error channel on the five exports, and record the §4
      message convention so an author writing a hand-written table words its messages the same way.
      Its "Keeping this current" section already names the four helpers and the WIT world, so this
      update is required rather than optional.
- [ ] `adversarial-guests/README.md`: record why the rig's fall-throughs stay `Ok(vec![])`.
- [ ] `CHANGELOG.md`: the ABI change, the helper signatures, the message convention, and the guest
      workspace fix.
- [ ] `CLAUDE.md`: no change. The charter describes layers, and this changes none.
- [ ] Commit: `docs: record the error channel and its message convention`.

## Task 6 — The full gate, then the handover

- [ ] Run all four test groups plus `just test-contracts`. Paste each result.
- [ ] Run `cargo clippy --all-targets` and confirm 7 warnings.
- [ ] Run `just demo-layer3-up` against two fresh databases, and confirm it passes.
- [ ] Confirm `git status` is empty afterwards. The demo rebuilds all four fixtures, so a clean status
      is a second, independent confirmation that the committed fixtures match the committed source.
- [ ] Stop the demo: `pkill -f demo_layer3` then `just neo4j-layer3-stop`.
- [ ] Rewrite `HANDOVER.md` for the next session.
- [ ] Commit: `docs: hand over after the error channel`.
- [ ] Open the pull request.

**The Docker-backed groups are slow.** `altcanton-view/tests/pipeline.rs` and
`altcanton-store/tests/integration.rs` take about 125 seconds each. Always pass `-- --test-threads=1`.

**If testcontainers fails with `PortNotExposed`,** another project's containers are restarting. Stop
the `dlc-attestor-stack` containers first, or run the three Docker crates as separate `cargo test -p`
invocations.

## The four open points, resolved

The spec's §15 left four questions to this plan.

1. **Where the host-side message tests live.** `error_kinds.rs`. It already owns every
   rejection-wording test in the repo, and nothing else does. Four assertions join it, spread across
   Tasks 2, 3 and 4 so each lands with the change it covers.
2. **Whether an author's own error carries the `Exercise on …` prefix.** Yes. An author returning
   `Err("insufficient balance")` now reads as `Exercise on iou#Iou failed: insufficient balance`. No
   test anywhere asserts the old text, and no code outside `altcanton-execution` quotes it, so the
   change is safe and the consistency is worth more than the four extra words.
3. **Where the manifest fix lands.** Task 1, the first commit. It is independent, and nothing else
   builds in a worktree until it lands.
4. **Whether `contract-language.md` needs a worked example.** No. Naming the rule is enough. `probes`
   is the only hand-written table in the repo, and `adversarial-guests/README.md` covers it.

## Expected end state

| Group | Expected |
|---|---|
| non-Docker workspace | 188 passed, 0 failed, 2 ignored |
| `altcanton-contract` alone | 19 passed |
| `just test-contracts` | 4 passed |
| `cargo clippy --all-targets` | 7 warnings |

The non-Docker group gains one test over the `d5f6e65` baseline of 187, and that test is Task 4's
decode cover. Four more tests join `error_kinds.rs`, so re-measure rather than trusting this table:
these numbers come from the spike, which carried the runtime changes without the new host-side tests.

**Expect the final count to exceed 188.** If it does not, the `error_kinds.rs` tests were not added.

## What this plan does not touch

- The store, the view, the ledger, the proto and the Layer 3 wire format.
- The payload encoding.
- `guest!`'s four guards.
- Codegen spec §14 items 4 and 5. They follow this one and neither conflicts with it.
