# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

It executed the plan for issue #121, and it reviewed what it wrote.

**Merged to `main` before this session.**

- `bcf6932` — PR #122, "Pin the verdict-before-notice ordering in the apply loop".

**On `feature/tolerated-inputs-after-verdict`, nine commits over `bcf6932`, no pull request.**
The first five are documents and predate this session. The last four are the code.

- `03cbe0a`, `77be939`, `6e4c1bf`, `25c3b88`, `36e2c43` — the design, the plan, and the rewrite
  of both after four verification lenses and a spike found six blockers.
- `c949f4a` — Task 1. `tolerated_inputs` becomes a pure function over the tops that will be
  written and the tops that will not. `TopEffects` carries a top's creates and consumes;
  `on_envelope` records them and `on_verdict` partitions them. `run.rs`'s warning is reworded
  and `altcanton-sync/tests/verdict_audit.rs` follows the field rename.
- `13f1e02` — Task 2. Six unit tests over the pure function.
- `c026f39` — Task 3. The local-path test, the rewritten `apply_verdict_events.rs` docstring,
  and the CHANGELOG entry.
- `22a381c` — the first review pass's fixes. See **Open decisions** for what it left.

**The work closed three defects.** #121 is the verdict-time drop. Beside it, the old question
was per view where a top is written per top, and a rejected verdict named a tolerated contract
while writing nothing. The second was measured live against the old code before any fix.

## Current measured state

Each number was taken on 2026-09-11 unless it says otherwise.

- **`main` is at `bcf6932`.** The branch is `feature/tolerated-inputs-after-verdict`, head
  `22a381c`, nine commits over `main`. The working tree is clean.
- **The `altcanton-participant` group reads 99 tests**, single-threaded, exit 0, with
  `grep 'test result' | grep -v '0 filtered out'` empty. The plan expected 98 from an 89
  baseline; the first review pass added a tenth unit test, which is the ninety-ninth. **The
  second review pass changed no test count**: it corrected two comments and a CHANGELOG line.
- **`altcanton-sync` reads 84 tests**, exit 0, run on 2026-09-10 because Task 1 edited one of
  its test files. Nothing since has touched that crate.
- **`cargo check --workspace --all-targets` exits 0.** This is the gate, not
  `cargo test -p altcanton-participant`, which does not build another crate's test targets.
- **`just lint` exits 0 at the same seven pre-existing warning locations**, and no others.
- **The other four test groups have not run since `e40baf1`.** This branch changes one library
  crate, `altcanton-participant`, and one test file in `altcanton-sync`. Nothing else depends
  on either, so the suite total is unremeasured rather than known.
- **`just sabotage` did not run**, and the table below is unchanged. The diff from `e40baf1` to
  `22a381c` names neither `create_args` nor `exercise_args`, measured by grepping that diff,
  which returned zero matches.
- **36 issues are open.** #112 carries a comment recording that its stated blocker is false.
  #121 is closed by this branch's pull request, once one exists.

## Open decisions

**Two, both raised by the first review pass and both waiting on the pilot.**

- **The warning covers consuming exercises alone, and three things are tolerated.**
  `check_consistency_inner` (`altcanton-validation/src/consistency.rs:52-68`) routes
  `Action::Fetch` and a non-consuming `Action::Exercise` through the same `check_target_active`
  with `tolerate_unknown` that a consuming exercise takes. So a written top that *fetches* a
  contract a dropped top created is tolerated identically and warns nothing. §19 point 5 says
  "consumes" too, so the code matches the spec: this is a gap in the spec, not a defect against
  it. Widening it changes what the spec promises, so it waits.
- **The reworded warning breaches the project's own writing rules.** It reads `applying a view
  whose input a view this node will not write created`, and the verb lands eight words after
  its subject with two bare noun phrases nested inside. The reviewer proposed `a view this node
  applies consumes a contract it will not create`. The pilot's decision of 2026-09-10 was to
  name the consequence rather than the cause, and both wordings do that, so this is a rewording
  within that decision rather than a reversal of it.

- **A dropped top's declared contract id can force a false warning.** `effects_of` runs on
  `top.view` before any verdict is consulted, so a top that failed a check still contributes the
  id its create *declares*. A submitter who adds a failing top declaring an id a written top
  legitimately consumes makes the intersection non-empty, and the node warns about a contract it
  holds. Ledger state is unaffected. **The second review pass proposed subtracting the written
  tops' own `creates`, and that does not fix it**: the colliding contract comes from the store,
  not from a written top. A real narrowing asks the store whether the id resolves, and
  `on_verdict` takes a `&Verdict` and no store. Low, and recorded rather than fixed.

All three are written into the design's "Open questions and accepted gaps", which until
2026-09-11 said "Nothing else is deferred" while the first two existed.

The four decisions of 2026-09-10 are all taken and written into the spec.

## Loose ends

- **No pull request exists**, and #121 is not closed. The branch is ready for one.
- **The reworded warning has no event-capture test.** Such a test calls `set_global_default`
  and so needs a file of its own. The three integration tests assert `Settled.tolerated`
  directly, which is the value the warning renders. Accepted by the pilot on 2026-09-10.
- **#112 stays open and its stated blocker is false.** Two root commands make one top create a
  contract another top consumes, with today's `token.wasm`, because `resolve` reads the
  in-transaction table before the store. The issue carries a comment saying so. It remains open
  for the shape it does describe: a choice consuming what its own body created.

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
**A unit test over a pure function does not cover the function that feeds it, and a docstring
saying otherwise is worse than no docstring.** The fifth unit test was named
`a_non_consuming_exercise_records_no_consume` and its docstring said it reached `effects_of`'s
`ex.consuming` guard. It hands `tolerated_inputs` a `TopEffects` built by hand, so it never
calls `effects_of` at all. Its `written` side was empty besides, so the assertion held for a
reason unrelated to what it named. The plan and the commit message both recorded honestly that
the guard was undetected; only the docstring claimed otherwise, and a docstring is what the next
reader believes. **Ask which function a test actually calls, not which one its name mentions.**

**Three assertions in this branch were vacuous, and all three came from a fixture whose value
was already what a correct answer looks like.** The order test held two contracts in one written
top, and `TopEffects.consumes` is a `BTreeSet`, so they arrived sorted whatever the outer
collect did — deleting the outer `collect::<BTreeSet<_>>()` left it green. `effects_of`'s walk
into subviews had the same shape: the `token` fixture puts the create and the consume both in a
top's own core, so `for v in [top]` left all 32 tests green. The fix in each case was to move
one value so the two paths disagree — two written tops instead of one, and a create in the
subview with the consume in the core. **A plan verified by four lenses and a spike still shipped
all three**, which is the argument for reviewing after the code as well as verifying before it.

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
