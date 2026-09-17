# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It executed Solana ordering branch two's plan, and merged it.** The plan is
`docs/superpowers/plans/2026-09-15-altcanton-solana-ordering-2-program-and-batch.md`. The pilot
chose to branch the code from `main` at `a018469`, so the plan and the code merged as separate PRs.

The code went in as PR #146, squashed to `e69737d`. Its branch commits were:

- **`b9f6629`** — Task 1: `altcanton_validation::batch`, three new domain separators, and the
  empty `--id` and `--mediator` guards.
- **`cf4a22e`** — Task 2: the Anchor workspace at `solana-programs/ordering/`, the counter, the
  LiteSVM harness, `just build-program`, and a third `just lint` line.
- **`a05d370`** — Task 3: the pinned ed25519 receipt check, and the test-only probe program.
- **`72c58b6`** — Task 4: the CPI rule, the trailing-instruction rule, the sysvar address pin, and
  the counter's overflow check.
- **`9ea59af`** — the probe address check. The pilot's `/code-review high --fix` found that
  nothing compared the probe's three address copies.

The session also merged the plan and the previous handover:

- **PR #145, the plan, is squashed to `11f7f61`.**
- **PR #144, the previous handover, is squashed to `eaddeb5`.** Its text predated the execution.
  This PR replaces it.
- **Local `main` is fast-forwarded to `eaddeb5`.** The three merged branches are deleted, locally
  and on the remote, on the pilot's yes.

The main session ran every task itself. No relay agent ran. Two `/code-review high` runs found no
defect.

## Current measured state

Each number below was measured on 2026-09-17 unless it names another date.

- **`origin/main` is at `eaddeb5`.** `main` is the only branch, locally and on the remote. No pull
  request was open before this one, and 39 issues are open.
- **The merged trees match the reviewed heads.** `git diff b42ebb2 origin/main` over the plan file
  and `git diff bc0e526 origin/main -- HANDOVER.md` print nothing. `git diff 9ea59af origin/main`
  shows only those two files.
- **The suite passed 739 in five groups at `72c58b6`:** 585 workspace, 102
  `altcanton-participant`, 18 `altcanton-store`, 28 `altcanton-view` and 6 `altcanton-ledger`. The
  plan predicted 739. Every group exited 0, and `docker ps` was empty before and after each one.
- **The workspace group passed 586 at `9ea59af`,** so the total is 740. The other four groups were
  not rerun. That commit changes one test file in `altcanton-chain`, which none of them runs. No
  group was rerun on the merged `main`.
- **`cargo check --workspace --all-targets` exits 0 with no warning,** at `72c58b6`.
- **`just lint` exits 0 at the seven known warning locations,** at `9ea59af`. Its new line holds
  the Anchor programs to `-D warnings`.
- **Both `.so` fixtures reproduce.** Deleting `solana-programs/ordering/target` and running `just
  build-program` gave identical hashes at the end of Tasks 2, 3 and 4. Each build printed both
  `Compiling … v` lines.
- **No `.wasm` fixture moved.** `git diff --stat main -- crates/altcanton-execution/tests/fixtures`
  printed nothing at `9ea59af`.
- **Every sabotage row in the plan was run.** The four tables hold 51 rows. Four rows leave every
  test green on purpose, and the plan names each one as an accept.
- **The active Solana install is Agave 4.2.2.**
- **`just sabotage` did not run.** No commit touches `create_args` or `exercise_args`.

## Open decisions

- **The general `cargo update` stays open.** A dry run on 2026-09-14 reported "Locking 137
  packages". Four of them are in the guests' build graph, so the update can move the `.wasm`
  fixtures, and it needs the full suite.

## Loose ends

None of these blocks a merge.

- **Branch three owns the rest of the Solana design:** the relay, the chain reader, every new flag,
  and the validator test group. The plan's "Accepted gaps and open items" lists seven obligations
  for it.
- **Branch three's chain orderer must not resubmit on an `OrderError`.** An error does not prove
  the batch went unordered.
- **Finality at `--ticks-per-slot 8` is unmeasured.** No test in this branch runs a validator.
  Branch three measures it.
- **Reproducibility under a different `CARGO_HOME` is unmeasured.** The pilot stopped that run on
  2026-09-15. The fixtures reproduce under this machine's one `CARGO_HOME`.
- **Several sentences in the Solana design are now false.** The plan's last section lists each one
  with its line numbers. #146 has merged, so a design amendment can correct them now.
- **Task 1's sabotage rows 7, 8 and 15 redden more tests than the plan names.** Each reddens every
  named test, plus tests that later review rounds added. The coverage is stronger than the plan
  says. #146's description records the extra tests.
- **The program's two `.get()` checks for `MalformedReceipt` are unreachable.** The precompile
  refuses an out-of-range offset before `order` runs. The plan accepts this.
- **A checkout made before PR #143 keeps its old `<guest>/target/` directories**, and nothing uses
  them. Delete them with `find <checkout>/example-contracts <checkout>/adversarial-guests -maxdepth
  2 -type d -name target -prune -exec rm -rf {} +`.
- **The dated plans and the approved designs still quote `grep -v '0 filtered out'`.** They are
  records. `CLAUDE.md` uses the anchored pattern.
- **`demo_layer3.rs` drops the result of `mediator::run`.** A verdict fails only after the sequencer
  task stops, so the demo loses nothing today.
- **The demo has not run under rustc 1.98.1.**

## What not to relearn

**The editor's rust-analyzer holds the lock on the shared `target/`.** Three instances ran against
this checkout. One `cargo test` that edits and rebuilds in a loop ran past ten minutes. Setting
`CARGO_TARGET_DIR` to a scratchpad path cut each cycle to about seven seconds. Do not kill the
editor's processes.

**Two shell habits hid a long run's result.** Under zsh, `${PIPESTATUS[0]}` reads empty, so print
`$?` directly after the command. A `| tail -N` buffers until the command ends, so a background run
shows no progress. Redirect to a file and read the file.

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
