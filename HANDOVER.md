# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It executed branch one of the Solana ordering design: the `Orderer` trait.** The plan is
`docs/superpowers/plans/2026-09-12-altcanton-solana-ordering-1-orderer-trait.md`. Five relay
tasks ran, one subagent per task, in the worktree `.claude/worktrees/orderer-trait` on branch
`feature/orderer-trait`. The branch starts from the plan branch, so it also carries the plan's
five commits.

- **`5190c14`** — Task 1: the new crate `altcanton-chain`, with `Orderer`, `OrderError`, and the
  trait's implementation for the gRPC client.
- **`dc3f001`** — Task 2: `SequencerHandle::submit` returns a `Result` and implements `Orderer`. A
  stopped actor is `OrderError::SequencerStopped`, not a panic.
- **`6777174`** — Task 3: the mediator orders each verdict in a `JoinSet` task and stops on the
  first failure. The synchronizer binary exits when the mediator stops.
- **`11d1568`** — Task 4: the participant's three submit paths go through `Orderer`.
  `client::submit` is deleted.
- **`1b11cf4`** — Task 5: the apply loop hands each confirmation response to a spawned task.

**Every sabotage the plan lists failed as the plan measured, with one count that differs.** Task 3's
sabotage 7 failed 5 tests, not 3. The plan measured it before its last two tests existed, and
both of those read the same source error.

**Task 4's subagent amended its own unpushed commit** to restore one space in
`crates/altcanton-participant/Cargo.toml`. The compile gate reran clean after it. The tests did not
rerun, because the change is whitespace only.

**The first `/code-review high` found no code defect.** Its one finding was this file, which still
described the plan-only branch. The branch was then pushed as **PR #136**.

**The pilot's `/code-review high --fix` found two low findings, and three commits repair them.**

- **`81923cc`** — `OrderError`'s doc said an error means the batch went unordered. A gRPC call can
  fail after the service sequenced the batch, so a caller must not resubmit on an error.
- **`2199508`** — `ordered()` called `into_panic` on a cancelled `JoinError`, which panics. A
  multi-thread runtime can cancel a verdict task during shutdown while another worker polls the
  mediator. **The pilot chose `Ok(())` for a cancellation.** A unit test in `mediator.rs` failed
  with the reported panic, passed with the guard, and failed again with the guard reverted.
- **`7064d66`** — one lens scoped to those two commits found three prose defects in them. Every
  claim that a failed verdict "strands every recipient's locks" now says it may.

**Both open pull requests then merged, on 2026-09-13.**

- **`ec0e1a6`** — PR #136, squashed. `git diff --stat 5f088a2 ec0e1a6` printed nothing, so the
  squash kept the branch's tree exactly.
- **`c503ee1`** — PR #137, squashed on top. Another session wrote it: `rust-src` and
  `rust-analyzer` join the toolchain's components. It merged without a rebase. `main` equals the
  tree that `git merge-tree --write-tree` predicted before the merge.

**The session then removed its own worktree and branches.** `feature/orderer-trait` and
`feature/solana-ordering-plan-1` are deleted, locally and on the remote.

## Current measured state

Each number below was measured on 2026-09-13 in the worktree.

- **The six groups total 688.** 528 workspace and 100 `altcanton-participant` at `2199508`; 28
  `altcanton-view` at `7064d66`. 18 `altcanton-store`, 6 `altcanton-ledger` and 8
  `just test-contracts` at `1b11cf4`: none of those three depends on `altcanton-sync` or
  `altcanton-chain`, so the repair cannot reach them. The base `653ac77` measured 673. Every group
  exited 0, every `test result` line reads `0 filtered out`, and `docker ps` was empty after each
  Docker group.
- **`7064d66` changes comments, one CHANGELOG sentence and two assertion messages.** After it,
  `cargo test -p altcanton-sync --lib --test mediator_service` passed 1 and 24.
- **`just lint` exits 0 at exactly the seven known warning locations**, at `2199508`.
- **`cargo check --workspace --all-targets` exits 0 with no warning**, at `7064d66` and again at
  `c503ee1`.
- **The six groups did not run at `c503ee1`.** PR #137 changes the toolchain's components list, one
  CHANGELOG entry and `CLAUDE.md`, and no Rust source.
- **No `.wasm` fixture moved.** No task ran `just build-contracts` or the demo.
- **`origin/main` is at `c503ee1`, and it is the only branch on the remote. 39 issues and no pull
  request are open.**
- **`just sabotage` did not run.** No commit touches `create_args` or `exercise_args`, so no cell
  below can have moved.

## The next thing to do

**Write branch two's plan: the program and `batch.rs`.** Use the `plan` skill, in a fresh session.
The design's Constraints give that plan's first task two jobs. It generates the program's address,
and it measures whether the `.so` reproduces.

## Open decisions

**None.** The pilot took every recommendation in the plan on 2026-09-13.

## Loose ends

- **Three obligations pass to branch three**, and the plan lists them. Bound the chain's finality
  wait. Treat an aborted submit as possibly landed. Revisit issue #84's two verdicts for one root,
  which can now take their sequences in either order.
- **`demo_layer3.rs` drops the result of `mediator::run`.** With `SequencerHandle` as the orderer,
  a verdict fails only after the sequencer task stops, so the demo loses nothing today. The review
  noted it and did not report it.
- **Branch three's chain orderer must not resubmit on an `OrderError`.** `OrderError`'s doc now says
  an error does not prove the batch went unordered, which is the second obligation above in the
  trait's own words.
- **The design's reason for a separate `just build-program` recipe no longer holds.** Line 549 of
  the Solana ordering design cites the demo's `rust-src` rewrite, and PR #137 measured that
  `rust-src` moves no current fixture. Branch two's plan should restate the reason.
- **A local `main` can sit behind the remote.** The canonical checkout's `main` read `653ac77` after
  both merges, because another session held that checkout. Branch from `origin/main`.
- **The five chain facts the design leaves unmeasured still stand.** Branch two's plan must measure
  them first.
- **The demo has not run under rustc 1.98.1**, and it has not run on this branch.
- **`cargo-build-sbf` 4.3.0 and platform-tools v1.57 are installed on this machine.** Branch two
  uses them.

## What not to relearn

**A plan that five lens rounds and three spikes verified executed with no code deviation.** Each
subagent applied its task as written. The only surprises were a stale sabotage count and a typo
the subagent introduced itself. The first review found nothing in the code.

**A second review found what the plan had argued away.** The plan said "`ordered`'s `into_panic`
cannot meet a cancelled task", on the reasoning that `run` aborts nothing. tokio's multi-thread
shutdown cancels tasks from one worker while another still polls, and a unit test measured the
panic in one line. **A claim about what a runtime cannot do needs the runtime's source**, not the
caller's code.

**The repair's own lens found three defects in the repair**, all prose. This is the pattern the
earlier rounds recorded: the next defect sits in the last fix.

**Check each subagent's diff, not its report.** Task 4's typo compiled and passed both test groups,
because the TOML stayed valid. Only a read of `git show` found it. Reading every task's diff before
dispatching the next task keeps a defect from crossing a task boundary.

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
