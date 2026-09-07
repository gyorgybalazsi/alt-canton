# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## What this session did

**It executed Tasks 5 and 7 of the B2 plan. Seven of the ten tasks are now done.** The branch is
`feature/3d-b2-the-flip`, seven commits ahead of `main`.

- `0d2ac54` — Task 5. `confirmation_request`, `RequestError`, and a submission service that
  addresses envelopes instead of broadcasting a `Transaction`.
- `48e4d98` — Task 7. `apply.rs`, `snapshot_for_subtrees`, and the apply loop's three-arm
  dispatch. The participant answers the mediator per view.

**The suite is red, and that is the plan's own shape.** Task 5 opened the window and only Task 8
closes it. Do not read the red set as breakage; read it as the list below.

## Where to start

**Task 8, in `docs/superpowers/plans/2026-09-06-altcanton-3d-pr-b2-the-flip.md`.** It settles the
verdict and turns the suite green. Then Task 9 (the demo) and Task 10 (privacy, the sabotage
table, the six-group measurement, the PR).

**Read the two decisions below before you start.** One is waiting for the pilot.

## The red set, measured one test at a time

**Six red, three green.** Measured 2026-09-07 at `48e4d98`, each test run alone under a watchdog.
**They split in two, and the split is what matters.**

**Group 1 — waiting for a verdict. Task 8 publishes it, and these go green.** All three *hang*
rather than fail: `wait_for_outcome` loops on a channel nothing writes.

- `apply_loop::a_second_command_targets_what_the_first_created`
- `apply_loop::archiving_twice_is_rejected_with_layer_ones_reason`
- `submission_events::a_submission_carries_its_span_from_the_request_to_the_sequence`

**Group 2 — testing the transaction path the flip removed. Task 8 CANNOT restore them.** Each
submits a broadcast `Transaction` and asserts `ApplyOutcome::Applied`. That path is gone.

- `apply_loop::every_applied_sequence_is_published_to_subscribers`
- `apply_loop::empty_deliveries_do_not_read_as_a_gap`
- `apply_events::the_apply_loop_names_the_node_the_sequence_and_the_reason`

Green: `a_store_failure_stops_the_loop`, `a_reserved_field_name_is_rejected_on_the_clients_route`,
`a_stopped_apply_loop_aborts_the_request`.

**`cargo test -p altcanton-participant` does not terminate.** Three tests hang, so the group
command never returns. Run one test at a time until Task 8 lands.

## A decision the pilot owes, and one already taken

**Open: what happens to group 2.** Three tests exercise a path this branch deleted. The plan's red
list does not mention them, and no later task restores them. The two answers are to rewrite them
onto the confirmation path, or to keep them with an issue filed, exactly as decision 3 does for
`apply_sequenced`. **Do not guess this one** — it decides whether the PR deletes three tests.

**Taken 2026-09-07: the two new fixtures in `tests/two_phase.rs`.** The plan told Task 7 to copy
`confirm.rs`'s `counter` helpers, and **four of its seven test bodies were not writable from
them.** Measured: every informee of that fixture is `Role::Confirming`, so no hosted set over it
can express a plain informee, and its single root yields exactly one top. The pilot approved
building a `disclosure` fixture instead. Two `Reveal` commands give two roots and so two tops; the
choice observer gives a plain informee. `ApplyState::pending` was the fifth gap — an accessor the
duplicate test needs to read the state it must not disturb.

**Taken 2026-09-07: `#[allow(clippy::too_many_arguments)]` over a `Routing` struct.**
`SubmissionService::new`, `start_submission` and `apply_stream` each take eight arguments. The
repo draws this line already at `builder.rs::record_exercise`: the args mirror the struct's fields
1:1. A new type would have had to thread through Tasks 8, 9 and 10 mid-flip.

## Five places the plan was wrong, and what the code says instead

The plan had two review rounds behind it. **Believe the compiler and the test runner, not the
document.** Three of these were found last session; the fourth and fifth are new.

1. **Task 2 step 7 mispredicts both its own sabotages.** Disabling the set comparison reddens
   **two** tests, not three. Comparing as lists reddens **two**, not one.
2. **Task 1 step 8 claims no `altcanton-sync` test may go red with the `parties_of` sabotage.
   Five do.**
3. **Task 3's file list misses three existing tests its new rules invalidate.** All three are
   fixed in `7bc8d70`.
4. **Task 5 step 7 mispredicts its first sabotage.** Broadcasting the informee tree reddens
   **two** tests, not one: `a_wrong_row_for_another_participant_misroutes_its_view` reads the
   recipient list positionally, so it goes red beside the test the step names.
5. **Task 7 step 7 mispredicts its first sabotage too.** Dropping the
   `if mine.is_empty() { continue; }` guard reddens **three** tests, not one.

## What a fresh session will not inherit

**Task 8 specifies nine test bodies in prose**, as Task 7 did with seven. **Four of Task 7's seven
were not writable as specified.** Treat that as the base rate, not as bad luck. Measure the
fixture before writing a body against it: a two-minute probe that prints a view's informees and
roles is what caught all four.

**The plan says to stop and ask rather than guess, and it was right to.** A fresh session under
momentum is exactly where that gets skipped.

## Traps this session hit

**Bound every run with `gtimeout`, and clean up after it.** **A hang is an expected outcome on
this branch**, so a bounded runner is not optional:

```sh
gtimeout 150 cargo test -p altcanton-participant --test <bin> -- --exact "<name>" \
    --test-threads=1 > log 2>&1
echo "rc=$?"      # 124 means it hit the cap
docker ps -q | xargs -r docker rm -f > /dev/null 2>&1
```

This machine had no `timeout(1)` until 2026-09-07, and a first attempt to measure the red set with
it reported eight `FAILED` at `rc=127` — the missing binary, and not one real test result.
`brew install coreutils` fixed that. The binary is `gtimeout`, and **`gnubin` is deliberately not
on `PATH`**: it would shadow every BSD core utility at once. Measured the same day, with
`--foreground` as the control: `gtimeout` signals its own process group, so it kills the test
binary as well as `cargo` and needs no `pkill`.

**Killing a test run orphans its Neo4j container, and `gtimeout` does not save you.** Measured
2026-09-07: a timed-out run left the container up, because a signal does not run Rust `Drop`, so
testcontainers never cleans up. One also survived a `TaskStop` earlier the same day. It breaks the
*next* Docker group rather than the run that caused it, which is what makes it expensive to
diagnose. `docker ps` before and after.

**A compound command ending in anything after `cargo` hides cargo's exit code.** Measured again
this session: the harness reported exit 0 while cargo had exited 101 on a real failure. Write
`cargo … >log 2>&1; echo $?` and read the echoed number.

**`block_in_place` panics on a current-thread runtime**, and Task 7 puts one in the apply loop.
`apply_loop.rs::a_store_failure_stops_the_loop` was a bare `#[tokio::test]`; it is now
`multi_thread`. It would have stayed green by accident — its transaction bytes fail to decode
before reaching that line — and a test that passes only because a decode fails is one wire change
from a panic naming nothing.

**The worker's error type needs pinning now.** Removing the transaction path removed the
`return Err(format!(...))` that inferred it, and the worker's closing `Ok(())` became E0282. It
reads `Ok::<(), String>(())`.

## Current measured state

Each number names the day it was taken and the command that produced it.

- **`main` is at `76b1a43`.** `feature/3d-b2-the-flip` is at `48e4d98`, seven commits ahead.
  **The last two commits are NOT pushed.** From `git` on 2026-09-07.
- **The workspace group reads 494 passed, 0 failed**, with no inflated sum. Measured at `0d2ac54`.
- **29 non-Docker participant tests pass** at `48e4d98`: `two_phase` 7, `request_envelopes` 5,
  `confirm` 17.
- **`cargo check --workspace --all-targets` exits 0 with zero warnings.**
- **`cargo clippy -p altcanton-participant -p altcanton-view --all-targets` adds no warning
  location.** `altcanton-view`'s `e2e_multi_participant` warning is pre-existing; it is newly
  visible only because this session ran `--all-targets` on that crate.
- **The six-group total was not measured this session.** Task 10 step 5 measures it, and it cannot
  run while three tests hang.
- **The sabotage table below is unchanged, byte for byte.** `just sabotage` was **not** run. Two
  crates changed, so **the table is stale until Task 10 step 4 regenerates it.**

## Sixteen sabotages from Tasks 1 to 6, plus seven from this session

**Every new assertion in Tasks 5 and 7 was proved able to fail.**

Task 5, two sabotages: broadcasting the informee tree — 2 red; skipping an unplaceable informee —
1 red.

Task 7, five sabotages over seven tests. **Every one of the seven goes red under at least one.**

- Drop the hosts-a-confirming-party guard — **3 red**: `a_plain_informee_sends_no_entry_for_that_view`,
  `a_confirming_participant_holding_no_valid_view_rejects`,
  `a_participant_that_confirms_nothing_and_holds_no_valid_view_sends_nothing`.
- Record a `Pending` on the duplicate path — 1 red: `a_duplicate_root_is_rejected_and_leaves_the_first_request_alone`.
- Lock every consumed contract regardless of verdict — **1 red**:
  `a_contract_locked_only_by_a_rejected_view_is_free_for_a_second_request`. **Its doc comment
  claims no other test catches this, and the measurement confirms it.**
- Approve every view regardless of verdict — 3 red.
- Answer even when nothing is confirmed — 1 red.

Tasks 1 to 6's sixteen are in the previous handover, at `965f3c9`.

## Loose ends

- **`altcanton-view`'s `a_rejection_names_the_gate_that_fired` is flaky, and the cause is not
  established.** Untouched this session. Do not manufacture a fix for it.
- **The demo has not been run on this branch.** Task 9 is where it runs. `bootstrap()` never
  clears a database and B2 changes the `Transaction` node's shape, so run
  `just neo4j-layer3-stop` first.
- **`apply_sequenced` now has no production caller.** Decision 3 keeps it; Task 10 step 8 files
  the issue.
- **Task 10 step 8 owes two issues beyond #110.**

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
