# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It closed out PR #143 and wrote this handover.** The pilot merged PR #143 on 2026-09-15.

- **PR #143 is squashed to `main` as `a018469`.** The eight guest crates are root workspace members.
  Their lockfiles are gone, and `lint`, `test-contracts` and `build-contracts` name them from the
  root. `git diff --stat origin/main 50adde9` prints nothing, so the merged tree equals the reviewed
  head.
- **Local `main` is fast-forwarded to `a018469`.**
- **`feature/guests-in-root-workspace` is deleted**, locally and on the remote, on the pilot's yes.
- **This PR rewrites the handover.** It changes no code.

## Current measured state

Each number below was measured on 2026-09-14 unless it names another date.

- **`origin/main` is at `a018469`**, measured 2026-09-15. No other pull request is open, `main` is
  the only remote branch, and 39 issues are open.
- **The suite passes 688 in five groups at `ac16937`:** 536 workspace, 100 `altcanton-participant`,
  18 `altcanton-store`, 28 `altcanton-view` and 6 `altcanton-ledger`. Every group exits 0. The
  later commits change comments and three lockfile entries that no built target uses.
- **`just lint` exits 0 at the seven known warning locations**, measured at `3237073`.
- **The six committed fixtures reproduce.** A rebuild after deleting `target/wasm32-wasip1` printed
  six `Creating component` lines and left `git status` clean, at `a66dfec`.
- **`findReferences` on `altcanton_contract::create` returns all 10 locations**, at `ac16937`. That
  is the definition plus all 9 calls. The plan measured 5 locations on its base, `5478ead`.
- **`775926a` changes no build.** `cargo tree -i` finds neither `wasip2` nor `libredox` for
  `aarch64-apple-darwin` or `wasm32-wasip1`. It finds `wasip2` under `--target all`, which is the
  control. `cargo check --workspace --all-targets` exits 0 and compiles nothing.
- **No checkout on this machine holds an old `<guest>/target/` directory.** `find` over both guest
  directories printed nothing, and `git worktree list` shows only the canonical checkout.
- **`just sabotage` did not run.** No commit touches `create_args` or `exercise_args`.

## The next thing to do

**Write branch two's plan for the Solana ordering design**, with the `plan` skill. Branch two
covers the program and `batch.rs`. The design is
`docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`. Its Constraints give the
plan's first task two jobs. That task generates the program's address, and it measures whether the
`.so` reproduces.

**`50adde9`'s repairs had no review of their own before the merge.** They touch only this handover
and two comments.

## Open decisions

- **The general `cargo update` stays open.** A dry run on 2026-09-14 reported "Locking 137
  packages", `tokio` and `wasm-encoder` among them. Four of them are in the guests' build graph:
  `bitflags`, `serde_json`, `syn` and `zmij`. `cargo tree -e normal,build --target wasm32-wasip1`
  over the eight guests measured that, at `aec4b22`. So the update can move the fixtures, and it
  needs the full suite.

## Loose ends

- **The Solana design counts test groups on the pre-#143 basis.** No branch two exists yet, and
  its plan is unwritten. The design names six existing groups at lines 537, 606 and 674, and a
  seventh group at lines 107, 541 and 552. PR #143 cuts the suite to five groups, so those become
  five and a sixth. Branch two's plan must translate the design's counts. It must also add `just
  build-program` beside the justfile recipes PR #143 rewrote.
- **A checkout made before PR #143 keeps its old `<guest>/target/` directories**, and nothing uses
  them. Delete them with `find <checkout>/example-contracts <checkout>/adversarial-guests -maxdepth
  2 -type d -name target -prune -exec rm -rf {} +`.
- **A relay agent that waits on a `run_in_background` notice can stall.** Task 5's agent ended its
  turn to wait, and it sat idle for about 70 minutes after the command exited. The cause is not
  verified. Tell relay agents to run long commands in the foreground.
- **The dated plans and the approved design still quote `grep -v '0 filtered out'`.** They are
  records. The guest-workspace plan and `CLAUDE.md` use the anchored pattern.
- **Three obligations pass to Solana branch three.** Bound the chain's finality wait. Treat an
  aborted submit as possibly landed. Revisit issue #84's two verdicts for one root, which can now
  take their sequences in either order.
- **`demo_layer3.rs` drops the result of `mediator::run`.** A verdict fails only after the sequencer
  task stops, so the demo loses nothing today.
- **Branch three's chain orderer must not resubmit on an `OrderError`.** An error does not prove the
  batch went unordered.
- **The Solana design's reason for a separate `just build-program` recipe no longer holds.** Line
  549 cites the demo's `rust-src` rewrite, and PR #137 measured that `rust-src` moves no current
  fixture. Branch two's plan should restate the reason.
- **The five chain facts the Solana design leaves unmeasured still stand.** Branch two's plan
  measures them first.
- **The demo has not run under rustc 1.98.1.**
- **`cargo-build-sbf` 4.3.0 and platform-tools v1.57 are installed on this machine.** Branch two
  uses them.

## What not to relearn

**An unattended run stalls on command shape, not on real permission needs.** The permission checker
cannot follow a `cd`, a relative file argument after `git -C`, or a shell variable in a path. `rm`,
`tar` and `echo` are not allowlisted. A standalone `echo $?` reads a fresh shell's 0, and under
zsh one unmatched glob aborts a whole `ls` or `rm`. The plan's Global Constraints encode all of it.

**`findReferences` undercounts silently in two cases.** It sees only crates in the root workspace.
It also returns no call that macro output makes, from `macro_rules!` bodies or proc macros such as
`#[derive(Payload)]`, whatever the layout. For such a symbol, search the macro source, then list the
invocation sites with an anchored `rg` pattern.

## The sabotage table

**`just sabotage` produces the table below. Re-run it whenever you add a test. Never edit a cell.**
Regenerated 2026-09-08. It is byte-identical to the table this work inherited.

| Sabotage | `altcanton-contract` | `altcanton-execution` | `altcanton-model` | `altcanton-participant` | `altcanton-proto` |
|---|---|---|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the template's leaves in `create_args` | 1 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the choice's leaves in `exercise_args` | 1 red: `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the choice's own name where `exercise_args` owes the template's | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the template's name where `exercise_args` owes its module | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |

**Four crates reach this table by a doc mention rather than a helper call.** `altcanton-model`'s
`fieldmap.rs` names `create_args` in rustdoc. `altcanton-participant`'s `tests/submission.rs` and
`altcanton-proto`'s `tests/participant_wire.rs` name `exercise_args` in comments. Their zeros are
honest, because the recipe measured them. The recipe's grep cannot tell a mention from a call.
`demo_layer3.rs` is the one real caller, and it is an example, so it never reaches this table.
