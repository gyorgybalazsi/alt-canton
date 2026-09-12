# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It ran review rounds four and five over the Solana ordering design, and merged both repairs.**
Two pull requests, both documents only, both on 2026-09-12.

- **`5981aaf` — PR #133, round four.** One fresh-context lens read `git diff 842656e 1a9a868`,
  which is PR #131's own diff. It returned nine findings. A verification pass checked each against
  the tree and added two more. **Eleven were fixed.**
- **`1dca658` — PR #134, round five.** One lens read `git diff 9aa7b58 5981aaf`, PR #133's own
  diff. It returned **eight findings**, and all eight were fixed.

**The whole arc now runs to five rounds.** PR #129 merged the design. PR #130 repaired nine
blockers that four lenses and a spike found. PR #131 repaired thirteen that one scoped lens found.
PR #133 repaired eleven. PR #134 repaired eight. **Every round found its defects inside the
previous round's fix.**

**Round four's blocker was the mediator's timing paragraph.** PR #130 wrote that both of the
mediator's verdict submits sit in a `select!`. PR #131 corrected that to neither. Both statements
were false, and PR #133 then wrote a third false version. See "What not to relearn".

## Current measured state

Each number below carries the date it was taken.

- **`main` is at `1dca658`**, in sync with origin, working tree clean (2026-09-12). **`main` is the
  only branch**, local and remote. **No pull request is open.** **39 issues are open.**
- **Both merges carried their branch trees exactly.** `git diff --stat 3d469d2 5981aaf` and
  `git diff --stat fa8a1d2 1dca658` both returned empty (2026-09-12).
- **The design document runs to 809 lines** (2026-09-12).
- **This session ran no test, build or lint.** It changed one markdown file and nothing else.
- **The suite's last full run stands from 2026-09-12, before the design work**: `cargo check
  --workspace --all-targets` exits 0 with zero warnings, and the six groups exit 0 at **673 passed,
  0 failed, 5 ignored** — 514 workspace, 99 `altcanton-participant` at one thread, 18
  `altcanton-store`, 28 `altcanton-view`, 6 `altcanton-ledger`, 8 `just test-contracts`.
- **`just lint` last exited 0 at the seven pre-existing warning locations** (2026-09-12).
- **`just sabotage` did not run.** The table below is unchanged. Neither merged diff touches a
  crate file, so no cell can have moved.

## The next thing to do

**Run the `plan` skill.** The design asks for three branches: the `Orderer` trait first, then the
program with `batch.rs`, then the relay, the reader and the demo. Only the third needs a validator.

**Do not run a sixth prose review.** Round five's finds were a stale heading count, a wrong verb, a
lint gate that does not exist, and four wording defects. The finds have changed character rather
than stopped, which `CLAUDE.md` names as the convergence signal. **The next real defect will come
from a compiler.**

## Open decisions

**None.** Nothing waits on the pilot.

**Five accepts carry the date 2026-09-12**, all recorded in the design's own open questions. **Nine
decisions in the design are the author's, not the pilot's**, each listed with its alternative. Eight
of the nine are already built into the Design, so overturning one edits the Design rather than a
list entry. The seventh is the exception, because the reproducibility measurement settles it.

## Loose ends

- **PR #134 has had no review pass of its own.** It does not block the plan, because its eight
  findings were clerical and each was verified against the tree before the fix.
- **Five facts in the design are unmeasured**, and its open questions name them: the finality time
  at `--ticks-per-slot 8`, a dependency resolve against this workspace, the client API that builds
  an Ed25519SigVerify instruction, the release trains on the day the plan starts, and whether an
  Anchor build is byte-reproducible here. The last one decides whether the `.so` is committed.
- **`--poll-interval-ms 50` is derived, not measured.** It is one slot at `--ticks-per-slot 8`,
  which is the rule the 400 ms default already follows.
- **Issue #128** carries the relay's retention rule, including what a node does when it asks for a
  batch that was pruned.
- **The demo has not run under rustc 1.98.1.** PR #127's evidence stops at the test suite.
- **`cargo-build-sbf` 4.3.0 and platform-tools v1.57 are installed on this machine**, from an
  earlier spike. Nothing in the repository depends on them yet.

## What not to relearn

**One paragraph was wrong in three successive drafts, and every draft cited correct line numbers.**
The mediator's timing bullet describes where `submit` blocks the loop. PR #130 put both calls in the
`select!`. PR #131 put neither there. PR #133 said the inner call "blocks `inbox.recv()` itself".
The truth: `mediator.rs:592` awaits `handle_payload` in the body of the arm that `inbox.recv()`
completes, so it cannot block that `recv()`. It holds the loop before the next one.
**Cite-checking cannot catch a wrong verb.** When a paragraph has been repaired twice, read the call
graph instead of the citations.

**Running the command does not stop you writing its opposite.** PR #133 asserted that `just lint`
gates on exactly seven warning locations. I had already run `rg -A12 '^lint' justfile` in that same
session and seen no `-D warnings` on the workspace line. `justfile:121` says outright that seven
warnings stand there on purpose. **A claim about what fails is a claim about an exit code**, so
check the exit code rather than the recipe's name.

**Four smaller lessons from this session live in memory**, not here: a heading count that went
stale when its list was split, a scope widened while tidying, a substring match that looked like a
missed call site, and why a review pass belongs on the repair's diff.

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
