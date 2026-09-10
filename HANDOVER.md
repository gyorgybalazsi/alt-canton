# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

It closed issue #120 and it designed and planned issue #121. **It wrote no production code.**

**Merged to `main`.**

- `bcf6932` — PR #122, "Pin the verdict-before-notice ordering in the apply loop". Five commits
  squashed. It adds one test, `a_notice_before_its_verdict_in_one_batch_still_applies` in
  `crates/altcanton-participant/tests/apply_loop.rs`, and the harness split that allows it.

**On `feature/tolerated-inputs-after-verdict`, five commits over `bcf6932`, no pull request.**

- `03cbe0a` — the first design for #121.
- `77be939` — a verification pass over that design, which measured the fixture it rests on.
- `6e4c1bf` — the first plan, two tasks.
- `25c3b88` — **the design and the plan rewritten from scratch**, after four verification lenses
  and a spike found six blockers between them.
- `36e2c43` — one step the rewrite had dropped.

## Current measured state

Each number names the day it was taken. All were taken on 2026-09-10.

- **`main` is at `bcf6932`.** The branch is `feature/tolerated-inputs-after-verdict`, head
  `36e2c43`, five commits over `main`, and its whole diff is two files under
  `docs/superpowers/`. The working tree is clean.
- **The `altcanton-participant` group reads 89 tests**, single-threaded, exit 0, with
  `grep 'test result' | grep -v '0 filtered out'` empty. The baseline at `e40baf1` was 88.
- **The other five test groups have not run since `e40baf1`.** Nothing since then changes a
  library or a binary, so the suite total is unremeasured rather than known.
- **`just lint` exits 0 at the same seven pre-existing warning locations.**
- **`just sabotage` did not run**, and the table below is unchanged. The diff from `e40baf1` to
  `36e2c43` names neither `create_args` nor `exercise_args`, measured by grepping that diff,
  which returned zero matches.
- **36 issues are open.** #120 is closed. #121 and #112 are open.

## Open decisions

**None.** The pilot took four decisions on 2026-09-10 and all four are written into the spec.
Two shaped #121's design: `run.rs`'s warning names the consequence rather than the cause, and
the reject path returns an empty set rather than building one nothing can observe. Two shaped
the process: take #112 out of #121's scope, and spike the mechanism rather than rewrite the plan
on paper.

## Loose ends

- **#121 has a spec and a plan and no code.** The plan is
  `docs/superpowers/plans/2026-09-10-altcanton-tolerated-inputs-after-verdict.md`: three tasks,
  inline, expecting 98 tests from an 89 baseline. Every code block in it has been executed
  during the spike. Nothing blocks execution.
- **#112 stays open and its stated blocker is false.** It says no fixture can make one view
  create a contract another view consumes. Two root commands do, with today's `token.wasm`.
  The plan's last step posts a comment saying so. #112 remains open for the shape it does
  describe: a choice consuming what its own body created.
- **The reworded warning has no event-capture test.** Such a test calls `set_global_default`
  and so needs a file of its own. The three integration tests assert `Settled.tolerated`
  directly, which is the value the warning renders. Accepted by the pilot on 2026-09-10.
- **`effects_of`'s `ex.consuming` guard is stated by a unit test and detected by none.** Delete
  the guard and every test stays green. Task 2's third sabotage measures that and records the
  result rather than claiming coverage.

## What not to relearn

**A search anchored on punctuation misses a struct literal, and the whole plan was wrong
because of it.** I measured a field's blast radius with `rg '\.tolerated' crates/`, got two
files, and wrote "one crate changes" into a spec and a plan. `Pending { … tolerated: … }` in
`crates/altcanton-sync/tests/verdict_audit.rs:123` has no leading dot.
`rg '\btolerated\b' crates/` names **eight** files. Worse, the verifying command both documents
carried — `cargo test -p altcanton-participant` — does not build another crate's test targets,
so it **exits 0 on a broken workspace**. The gate that settles it is
`cargo check --workspace --all-targets`.

**Two plausible sabotages of one line can disagree, and only running them tells you which.**
The reject-verdict test needed a fixture where something was locally dropped; on the plain
fixture the intersection is empty whatever the code does, so no sabotage reddens it. Then, on
the right fixture, one sabotage stayed green and another turned red. The requirement was on
where the partition sits, not on where the computation sits. Four lenses argued about this and
disagreed. The spike answered it in twenty minutes and reversed a conclusion I had stated
confidently an hour earlier.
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
