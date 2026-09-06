# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where this stands right now — 2026-09-06

**`main` is at `c0b418f`. One pull request is open: #104. 33 issues are open.** Both counts come
from `gh` on 2026-09-06. **#104 is the last item owed before B2.** GitHub reports it `MERGEABLE`.

**This session added no behaviour.** It reviewed PR #104 twice, fixed what the reviews found,
reworded the first commit's subject, and scoped a company tool out of this machine's private repos.

## What this session did

The branch is `fix/store-error-in-check-4`, tip `010765a`, in sync with the remote.

- `34610bb` — the reworded `f9b16ae`. Same tree, new subject. See "Open decisions" for the reason.
- `9bde5cd` — two vacuous assertions closed, plus a test for `check_authorization`'s store arm.
- `010765a` — three doc passages corrected to name the check each one actually reaches.

**The history was rewritten and force-pushed with `--force-with-lease`.** `git diff
backup/pre-reword-104 HEAD` came back empty, so the tree is byte-identical to the pre-rewrite
branch. All three commits kept their trailers. The PR title on GitHub was changed to match.

## What the two review rounds found

**Round one, `/code-review high --fix`: nine findings, eight fixed.**

- **Two assertions were vacuous.** The nested-`Result` refactor moved each verdict inward, and
  `authorization.rs:122` and `consistency.rs:143` still read `.is_ok()` on the outer layer. No fake
  store returns `Err`, so neither could go red. Each was proved green under sabotage before the fix
  and red under the same sabotage after it.
- **The authorization half of #78's fix had no test.** Restoring the `map_err` that `f9b16ae`
  removed reddened nothing across `altcanton-validation`, `altcanton-testkit` and
  `altcanton-participant`. Every store those suites pass answers rather than failing.
  `a_broken_store_stops_the_node_rather_than_reading_as_unauthorized` now covers it.
- **Three doc passages still taught the removed defect**, and the `CHANGELOG` tally read 20 where
  the real figure is 37.

**Round two, `/code-review high`: four findings, three fixed.** The production code came back
clean. Every call site of the six widened functions reads the inner `Result`, and no
`StoreError → Rejection` conversion survives anywhere.

- **Round one's own rewrite was false.** It wrote that the `StoreThatBreaksAfter::new(4)` arm lands
  in check 4. It does not.
- **`StoreThatBreaksAfter`'s doc claimed the count names which check failed.** That held before #78
  closed. All three checks now answer with the same `StoreError`, so `new(2)` and `new(4)` assert
  an identical value.
- **§19's eighth point described check 8 alone**, and the rule now reaches every check that reads a
  store.

## Current measured state

Each number below names the day it was taken and the command that produced it.

- **591 tests in six groups: 483, 52, 18, 24, 6, 8.** The **483 is measured**, on 2026-09-06, with
  `echo "CARGO_EXIT=$?"` immediately after cargo and nothing after it. The inflated-sum check came
  back empty. **The other five carry from `f9b16ae`**, measured earlier the same day, because
  nothing below group 1 changed but doc comments and one assertion message.
- **`cargo test -p altcanton-participant --test confirm`: exit 0, 17 passed**, on 2026-09-06. That
  is the only part of group 2 this session re-ran, and the only part it changed.
- **The tree is clean and the branch is in sync with the remote**, on 2026-09-06.
- `just lint` was not re-run. This session changed comments, one assertion message, one new test and
  three documents.

**A caveat worth stating.** Groups 2 to 6 were not re-run at the tip. Re-run all six before merging
if you want a number measured at one commit.

## Open decisions

**One. Gyorgy owns it.**

1. **Merge PR #104?** It closes #78, the last item owed before B2. GitHub reports it `MERGEABLE`.

**One decision already taken, recorded because it broke a standing rule.** `CLAUDE.md` forbids
`git commit --amend` after pushing. Gyorgy asked for the subject of `f9b16ae` to be reworded
anyway, because it named §9's check 5, which reads no store and which the PR does not touch. The
new subject is "Stop a broken store reading as a rejection in every check that reads one". The
commit body was left alone: its "20 assertions" and "590 tests" were true of its own tree.

## Loose ends

None of these blocks B2.

- **`backup/pre-reword-104` still exists locally.** It is the pre-rewrite branch, kept as the proof
  the trees match. Delete it once #104 merges.
- **Three heads exist on the remote**, measured 2026-09-06: `main`, `fix/store-error-in-check-4`
  which is #104 and still needed, and `fix/3d-spec-stale-claims` which PR #77 merged on 2026-09-04.
- **`grounding.rs:185` names a party in a rejection that can reach a broadcast verdict.** #99 fixed
  the mediator's own details and left this one, because the class needs a redaction design rather
  than two format strings. **Issue #74 carries it.**
- **`LockRegistry::release` has no production caller** — grep finds only tests. **B2 must not wire
  lock release solely to a verdict**, because §10 now has trees that draw no verdict at all.
- **Issue #84 is open and re-scoped.** §10 records why it is unreachable under total sequencer
  order.
- **Issue #96 has no owner.**
- **`validate_envelope` discards verdicts already computed for earlier tops** when a later top hits
  a store error. §19.8 asks for exactly that, and no production caller exists yet. **B2 should
  decide deliberately** whether the mediator sees nothing or sees the earlier tops' answers.
- **This machine ran out of memory during long runs** on 2026-09-05 and 2026-09-06. The tree
  survived every kill. Run heavy commands with nothing else in flight.

## What not to relearn

**A `--fix` review pass writes new prose, and nothing checks it.** Round one replaced a false doc
claim with a different false claim. Round two caught it. **Always run a plain review after a
`--fix` review**, and read the sentences the fix pass wrote rather than only the code it changed.

**Measure which check a test reaches; do not reason it out.** A recording `LedgerStore` plus
`std::backtrace::Backtrace::force_capture()` at each read gives the order and the caller in about
five minutes. Over `a_two_view_envelope()` the five reads are `5#0`, `6#0`, `6#0`, `5#0`, `6#0`:
reads 1 and 2 are per-view check 4, one per top; read 3 is check 8, which reads once because only
the second top's lookup reaches the store; reads 4 and 5 are the envelope-wide consistency check.

**A test whose every assertion is a passing call pins nothing.** #98 shipped
`a_hosted_confirming_party_passes_at_the_requests_own_sequence` asserting two `Ok`s. Both hold for
a check that reads no topology at all. Ask what edit makes a test red before writing it.

**Widening a `Result` leaves call sites that still compile and read the wrong layer.** #104 changed
`Result<T, E1>` to `Result<Result<T, E1>, E2>`. Every call site failed to compile and named itself
— except `altcanton-view/pipeline.rs`, where `if let Err(r)` then bound the `StoreError` and never
read the rejection. **Every inconsistent transaction would have applied.** Separately, `.is_ok()`
on the outer `Result` is vacuously true for a store that cannot fail, and 37 assertions needed
unwrapping. **Reading found none of the misses**, across two review rounds. Sabotage found them.

**A "second caller" is only a constraint if its arguments reach the changed line.** #78 sat open
across two PRs because `altcanton-ledger::validate_and_commit` calls the same Layer 1 code. It
passes a `SnapshotStore`, whose `contract_info` never returns `Err`.

**A compound command reports its last command's exit code, not cargo's.** Put
`echo "CARGO_EXIT=$?"` immediately after cargo and nothing after it.

**Nothing may edit the shared checkout while you measure.** Copy the file to the scratchpad first,
restore with `cp`, and verify with `shasum`. **Never `git checkout --`** when the tree holds
uncommitted work. This session instrumented `confirm.rs` twice and restored it byte-identically
both times.

## Not in this repository, but it changed how pushes work here

**Nanoclaw's git hooks no longer run in this repo, as of 2026-09-06.** `~/.gitconfig` set
`core.hooksPath` globally, so a company `pre-push` wrapper ran in every private repo on this
machine. It had displaced alt-canton's own main-push guard and discarded its exit code, so the
guard printed its refusal and exited 0 from 2026-09-04.

The hooks are now split by owner. `~/.config/git/hooks-personal` is the default and holds the
alt-canton guard. Nanoclaw's chain stays in `~/.config/git/hooks`, reached only through
`[includeIf "gitdir:~/nanoclaw-work/"]`. Measured after the change, feeding one ref-update line on
stdin from inside alt-canton: `refs/heads/main` exits **1**, `refs/heads/fix/x` exits **0**, and
`git push --dry-run` prints no warnings.

**GitHub still protects nothing here**, because the repo is private on a free plan. This hook is
the only gate.

## What is next

**PR B2 flips the protocol and measures it.** It carries the submitter that builds the request, the
reason-code mapping for `InclusionError` and `SeedError`, addressed per-recipient delivery, the
two-phase apply path, and the demo's verdict narration. **Issue #74 stays open until B2 measures
that the plaintext broadcast stopped**, because #56's complaint was that the guarantee was asserted
rather than measured.

**Merge #104 first.** After that nothing is owed before B2.

**Open issues carry the rest:** #16, #30, #37, #38, #39, #41, #47, #50, #54, #55, #58, #59, #61,
#62, #63, #68, #71, #74, #78, #79, #81, #83, #84, #86, #87, #88, #89, #90, #91, #92, #93, #95, #96.

## Evidence the tests can fail

**Five sabotage readings back the seed tree**, grouping the eight edits PR #65 measured by hand
against that same code. Deleting position or parent from the seed formula reddens 8 tests, including
both byte-format pins. Routing a create through the transaction seed, a fixed child position, or a
sibling-blind counter reddens 6 wiring tests. Ignoring position below the root reddens exactly one,
`a_nested_creates_position_counts_inside_its_body_too`, which is the only test in the suite that
composes depth with a non-zero position. Removing the builder's guard reddens 2 tests, both
dedicated to it. Putting the guard's position back on the parent frame reddens one of those two,
`an_exercise_recorded_after_a_later_frame_opened_panics`. **Task 3 of
`docs/superpowers/plans/2026-08-29-altcanton-node-seed-tree.md` holds the eight rows, each with
its edit and its measured red set.**

**`just sabotage` produces the table below. Re-run it whenever you add a test; do not edit a
cell.** PR #65 added tests to `altcanton-model` and `altcanton-execution`. None of them calls
`create_args` or `exercise_args`. A fresh run reproduced the table below byte-identical, so no
cell moved. The two
`?` sabotages are gone: `leaves()` is total, so neither helper returns a
`Result` any more. Two leaf sabotages replace them, because the leaves are what the `Result`
used to carry.

| Sabotage | `altcanton-contract` | `altcanton-execution` | `altcanton-model` | `altcanton-participant` | `altcanton-proto` |
|---|---|---|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the template's leaves in `create_args` | 1 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the choice's leaves in `exercise_args` | 1 red: `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the choice's own name where `exercise_args` owes the template's | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the template's name where `exercise_args` owes its module | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |

**`altcanton-model` joined the table by discovery**, because `fieldmap.rs`'s rustdoc names
`create_args`. Its `0` is honest — measured, nothing red — but it is a doc mention rather than a
helper call, and the recipe's grep cannot tell the two apart.

**`altcanton-participant` and `altcanton-proto` join the table the same way, new this
sub-project.** `crates/altcanton-participant/tests/submission.rs` names `exercise_args` in a
comment, and `crates/altcanton-proto/tests/participant_wire.rs` does too. Neither test calls
either helper. Both `0`s are honest — measured, nothing red — but they are doc mentions, not
guarded calls. `demo_layer3.rs` is the one real caller in this branch, and it stays an example,
so it never reaches this table at all.
