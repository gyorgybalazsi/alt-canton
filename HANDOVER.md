# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs `## 1.`
to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It cleared the pilot's first two queue items and wrote no code.** Seven commits on
`feature/verdict-privacy-design`, over `main` at `dfd4273`. Measured 2026-09-09:
`git diff --stat dfd4273..HEAD` touches three files — `HANDOVER.md` and two documents — and no
crate source at all.

- **#83 and #89 are closed on GitHub**, each with its verification re-measured against `main`
  first. A repo-wide ripgrep for `parse_parties` returns no match, and `demo_layer3.rs:477` spawns
  the mediator.
- `462f19b` — the #105 design,
  `docs/superpowers/specs/2026-09-08-altcanton-verdict-privacy-design.md`.
- `aa65b17` — a self-verification of that design against the code. One false claim, five
  unsupported ones.
- `32a1568` — the previous handover rewrite.
- `dc63df3` — the implementation plan,
  `docs/superpowers/plans/2026-09-08-altcanton-verdict-privacy.md`, and the design marked approved.
- `9d5586e` — the revision after five verification lenses. This is the commit that matters.
- `1c26098` — four line citations, and the stale comments the delivery change invalidates.
- `ff3e7cd` — five more citations, pointing at a loop rather than at its comment.
- **#106 carries a comment** saying its cost side changed now that a verdict is addressed.

## Current measured state

Each number names the day it was taken.

- **The branch is `feature/verdict-privacy-design` at `ff3e7cd`, seven commits over `main`, and it
  has no pull request.** The working tree is clean. Measured 2026-09-09.
- **The design is approved**, dated 2026-09-08 in its own Status line. The plan holds **six tasks**,
  runs as a **relay**, and adds **15 tests** against a 640 baseline, so the suite should read
  **655**. Measured 2026-09-09 by `grep -c '^### Task'`.
- **No test has been run this session, and none needed to be.** No crate source changed, so every
  number `main` carries at `dfd4273` still holds: 640 tests in six groups reading 497, 83, 18, 28,
  6 and 8; `just lint` at seven pre-existing warning locations; the sabotage table byte-identical.
  Those were measured 2026-09-08 at `3c5f0ab` and are restated, not re-taken.
- **36 issues are open**, measured 2026-09-09 with `gh issue list --state open`. The reading was 38
  before #83 and #89 closed.

## Open decisions

**None.** The pilot took three decisions on 2026-09-08 and all three are written into the design:
address the verdict with one body per recipient; gate a participant-authored reject detail on a new
`Verdict.reject_view_hash`; and let check 2 skip a held view the verdict does not mention rather
than reject the transaction.

**What waits on him is a choice of next action, not a decision.** Execute the plan, open a pull
request for the two documents first, or start the Solana layer, which is the queue's third item.

## Loose ends

None of these blocks execution.

- **The branch has no PR.** Nothing depends on one; `main` protection is local-only here, so a PR
  buys review rather than enforcement.
- **`CHANGELOG.md` is untouched.** Task 6 writes it. This work changes behaviour, so it earns an
  entry, unlike the documents-only PRs that skip it.
- **Five verification agents are idle in this session.** They edited nothing and ran no cargo
  command, which was checked before and after: `git status` is clean.
- **The demo's stdout narration still says the mediator broadcasts a reject verdict.** Task 3 fixes
  it, along with two code comments. Until then the demo describes the old behaviour correctly.
- **`altcanton-view`'s `a_rejection_names_the_gate_that_fired` is flaky.** Nobody has established
  the cause. It passed in group 4 on 2026-09-08. Do not manufacture a fix for it.
- **Five test files hold near-identical `start_participant` helpers.** Issue #59 predates this work.
- **The 3d B2 session's four loose ends are all filed and still open**: #112 (§11's tolerated-input
  warning has no test), #113 (`apply_sequenced` has no production caller), #114 (a verdict for an
  unknown root logs at DEBUG only) and #115 (a participant with no `--store-uri` starts and does
  nothing). Read the issues rather than a copy of them here.

## What not to relearn

**A self-reviewed plan ships blockers, and the fifth lens is the one nobody runs.** Five
fresh-context lenses read this plan and returned 51 findings, four of them blockers. The `plan`
skill's four lenses hold the spec fixed by design, so none of them attacks the design itself. A
fifth lens, briefed with the `scope` skill's verification section and told to assume the design is
wrong, found the worst defect of the run: the narrowing coupled two party maps that nothing keeps
in step, so one wrong `--party-map` line would make a node reject every transaction while the
network committed. **Run five lenses whenever one session wrote both the spec and the plan.**

**Two of the four blockers were claims stated confidently, not omissions.** One said a dependency
cycle made a test placement impossible — `crates/altcanton-participant/Cargo.toml` already carries
`altcanton-sync` under `[dev-dependencies]`, and five of its test files use it. The other was a
`narrow()` that gated a reject *detail* by recipient while passing the rejecting view's *hash*
through ungated, inside a design whose whole purpose was to stop that leak; `AncestorStep` carries
every child of an ancestor, so a recipient could match that hash against a sibling it never
received. **Before writing "cannot" or "does not exist", run the command that would refute it.**

**Three sabotages in that plan could never have gone red, and one is worth remembering.**
`a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting` submits its tree to
`"not-the-mediator"`, and `mediator.rs:449` calls `handle_payload` only for an envelope naming the
mediator. No aggregation starts, so **no verdict exists on any path**, and no change to how
verdicts are delivered can make that test fail. It now carries a positive control instead. **Ask
what edit makes a test red before writing the sabotage that claims to.**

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
