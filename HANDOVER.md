# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It moved the guest crates toward the root workspace, from question to merged plan.** The session
began with search errors recorded in memory. It measured that rust-analyzer's references miss calls
in guest crates outside the workspace, and that led to a design and a plan. Nothing is implemented.

- **`c503ee1`** — PR #137: `rust-src` and `rust-analyzer` join the toolchain's components, so the
  Claude Code LSP tool starts. `rust-src` moved no fixture byte, measured with and without it.
- **`5478ead`** — PR #139: the design,
  `docs/superpowers/specs/2026-09-13-altcanton-guests-in-root-workspace-design.md`. Three
  fresh-context lens rounds returned 22 findings, and each was verified.
- **`43e8f33`** — PR #140: the plan,
  `docs/superpowers/plans/2026-09-13-altcanton-guests-in-root-workspace.md`. Three lens rounds
  returned 34 findings, and each was verified.
- **`0fcdd19`** — PR #141: `CLAUDE.md`'s inflated-sum check now filters `'; 0 filtered out;'`. The
  bare pattern also matched `10 filtered out`. The plan's Task 1 guard now covers only build inputs.
- **Issue #30** gained a comment. `rust-src` changes a fixture only when a guest compiles std code
  with a panic location. The issue stays open, because the checkout-path dependence is untouched.

## Current measured state

Each number below was measured on 2026-09-14 unless it names another date.

- **`origin/main` and local `main` are at `0fcdd19`.** `main` is the only branch on the remote. 0
  pull requests and 39 issues are open.
- **No code changed since the last full suite run.** That run passed 688 on 2026-09-13, at
  `2199508`, `7064d66` and `1b11cf4`. `git diff --stat 7064d66 origin/main` over `crates`,
  `example-contracts`, `adversarial-guests`, `Cargo.toml`, `Cargo.lock` and `justfile` prints
  nothing.
- **`just lint` exits 0 at the seven known warning locations**, measured at `5478ead` on
  2026-09-13.
- **`findReferences` on `altcanton_contract::create` returns 5 of its 9 calls.** It misses every
  call in `counter`, `iou`, `market` and `probes`. The plan's success criterion is 10 locations,
  which is the definition plus all 9 calls.
- **`.codegraph/` is gitignored.** Another tool created that directory, and it holds `config.json`,
  `codegraph.db` and its own `.gitignore`. Before the rule, `git status --short` printed it.
- **Docker holds no image, volume or build cache.** A cleanup on 2026-09-13 pruned everything,
  named volumes included, so the next Docker test group pulls the Neo4j image first.
- **`just sabotage` did not run.** No commit touches `create_args` or `exercise_args`.

## The next thing to do

**Execute the guest-workspace plan in a fresh session.** Read the plan's Preconditions and Global
Constraints first. It runs as a relay in `/Users/gyorgybalazsi/alt-canton`, never in a worktree,
because fixture bytes depend on the build path. Four steps belong to the main session: the Docker
window before Task 5, both LSP checks, and the final report.

**Queued behind it: branch two's plan for the Solana ordering design**, which covers the program and
`batch.rs`. The design's Constraints give that plan's first task two jobs. It generates the
program's address, and it measures whether the `.so` reproduces.

## Open decisions

- **None blocks Task 1.** Its guard requires `git status --short` to print nothing except
  `?? .claude/worktrees/`. This handover is committed, and `.codegraph/` is ignored.
- **A dependency upgrade after the implementation merges is the pilot's follow-up.** The targeted
  form is `cargo update -p wasip2 -p libredox`. The general form is `cargo update`, which moves the
  fixtures.

## Loose ends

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
