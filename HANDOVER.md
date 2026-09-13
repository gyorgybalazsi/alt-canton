# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It planned branch one of the Solana ordering design, the `Orderer` trait, and verified the plan
three times.** Four commits, all on the local branch `feature/solana-ordering-plan-1`. The branch
changes one file: `docs/superpowers/plans/2026-09-12-altcanton-solana-ordering-1-orderer-trait.md`.

- **`8f366ca`** — the plan: five relay tasks, written from a throwaway spike that compiled, ran and
  sabotaged every code block.
- **`6edfbbc`** — repaired against five fresh lenses (44 findings) and a second spike.
- **`58f0856`** — repaired against `/plan verify`'s three lenses (20 findings) and a third spike.
- **`59030b4`** — repaired against a second `/plan verify` lens (10 findings), measured in the same
  third spike.

**The pilot took every recommendation on 2026-09-13**: the branch boundary, the plan's six
decisions and its six accepted gaps. The plan records that.

**The session also cleaned up.** Three throwaway worktrees and their branches were removed, and so
were two Neo4j containers that a low-memory kill left behind.

## Current measured state

Each number below was measured on 2026-09-13 unless it says otherwise.

- **`main` and `origin/main` are both at `653ac77`.** The plan branch is at `59030b4`, and
  `git ls-remote` shows no copy of it on the remote. **No pull request is open. 39 issues are open.**
- **The working tree is clean**, and `git worktree list` shows only the main checkout. `docker ps`
  shows no container.
- **The plan runs to 2255 lines.** It expects fourteen new tests and 687 across the six groups:
  527 workspace, 100 `altcanton-participant`, 18 `altcanton-store`, 28 `altcanton-view`, 6
  `altcanton-ledger`, 8 `just test-contracts`.
- **Where those counts come from.** The third spike measured the workspace group at 527 on
  2026-09-13. The second spike measured the other five groups on 2026-09-12. The third spike
  changed only test files and comments after that, and reran `apply_loop.rs` at 8 of 8.
- **`main` itself was not rebuilt or tested this session.** The last full run on `main` stands from
  2026-09-12: 673 tests across the six groups, and `just lint` at its seven warning locations.
- **`just sabotage` did not run.** No commit touches a crate file, so no cell below can have moved.

## The next thing to do

**Execute the plan.** Its header says how: relay, one subagent per task, in the order written. Enter
a worktree with `EnterWorktree` named `orderer-trait`, then rename its branch to
`feature/orderer-trait`. Review with `/code-review` before the pull request. The plan's "Finishing
the branch" section lists the gates.

**Do not run a fourth prose review first.** The last pass found ten defects, and nine were wording.
The one substantive find, an untested rule, is now tested. The next real defect will come from
executing the tasks.

## Open decisions

**None.** The pilot took every recommendation on 2026-09-13.

## Loose ends

- **The plan branch is not pushed.** Nothing blocks on it, because execution starts from this local
  branch. Push it when the pilot wants a pull request for the plan itself.
- **Three obligations pass to branch three**, and the plan lists them: bound the chain's finality
  wait, treat an aborted submit as possibly landed, and revisit issue #84's two verdicts for one
  root. None applies until a chain orderer exists.
- **The five chain facts the design leaves unmeasured still stand.** Branch one needs none of them.
  Branch two's plan must measure them first.
- **The demo has not run under rustc 1.98.1.** The plan's tasks run no demo, so this does not block
  them.
- **`cargo-build-sbf` 4.3.0 and platform-tools v1.57 are installed on this machine**, from the
  design's spike. Branch one does not use them; branch two will.

## What not to relearn

**A spike-backed plan still needed every lens round.** Every code block was measured before it was
written, and each lens round still found major defects inside the previous round's repair. The
worst was a rule a repair added in prose, "the mediator stops at the first failure", with no test
behind it. **A spike measures the code it wrote. It cannot see a promise the prose adds beside that
code.** Before committing a repair, ask which test fails if the code breaks each new sentence.

**A literal-executor lens is worth its build.** One agent in its own worktree applied all five tasks
exactly as written. Its tree matched the spike line for line, which proves the plan executes as
text. Its worktree then served as the next spike's base and saved a full rebuild.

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
