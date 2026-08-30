# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where things stand — 2026-08-30

**3d's first branch is built and reviewed, at `73eeed7` on `feature/3d-view-conformance`.** Six
tasks built it. Every task adds library code. Nothing in production calls any of it yet.
`altcanton-validation::view` holds the view tree and `View::subtree`, the reassembly that inverts
the split. `decompose` (`altcanton-validation::decompose`) is §6.1's split itself. It merges a
child into its parent's core when their informee roles match exactly. `check_seeds_and_ids`
(`altcanton-validation::seeds`) is §9's check 2. `Interpreter::run_core`
(`altcanton-execution::interp`) runs one view core under a node seed the caller supplies.
`check_view_conformance` (`altcanton-execution::conformance`) is §9's check 3. Wasmtime's
compilation cache (`altcanton-execution::host`) is on, process-wide.

**The six-group suite reads 412 passed, at `73eeed7`.** The count still stands at the tip: the
commits after it change documentation and comments, apart from one pair that removes
`DecomposeError::Store` and restores it, which nets to no diff at all. The workspace group holds 323, up from 258
at `3493b72`. The four Docker groups and `just test-contracts` sum to 89, unchanged from `main`.
`just lint` exits 0, with the same 7 clippy warnings `main` carried. `just sabotage` reproduced the
table below byte-identical. This branch's tests call neither `create_args` nor `exercise_args`, so
no cell moved.

**The demo ran end to end, unchanged apart from the first cold compile.** Nothing on this branch
touches a binary. The narration and the verdict-free outcome match a run before it. The wasm
compilation cache adds one new cost: `just build-contracts` rebuilds every fixture, and the first
run after it pays the cold compile cost again.

## What is next

**3d's second branch: the mediator and the verdict.** The second branch puts views on the wire,
per §19 decision 3. It adds §6.6's view hash and its inclusion spine. It adds the mediator and the
verdict. It closes §9's checks 4 through 8. This branch supplied the library those checks call.

**Three things the branch inherits, still true and still unclosed.**

- **The transaction seed is the master key to the whole seed tree.** Anyone holding it derives
  every node seed. They then confirm a create's contents by guessing them and checking the id.
  `Transaction.seed` (`crates/altcanton-proto/proto/transaction.proto:5`) still travels on the
  wire. §6.3's list of what a view carries must never include it.
- **§9's check 2 concedes the outermost view's topmost seed.** Its parent sits in a view this
  participant does not hold, so nothing here can check it.
  `the_topmost_seed_of_a_view_is_taken_as_given` is now the test that pins the concession. The
  test proves the check does not simply reject every view.
- **Issue #56 closes on the third branch and not before.** Privacy on the wire is what that branch
  builds.

**One thing new on this branch.**

- **Conformance does not bind a view's command inputs.** §9's check 3 re-interprets the topmost
  action from its own recorded code ref, target, choice, and arguments. The whole-transaction check
  already works the same way. A changed argument on that one action produces a subtree that agrees
  with the change. §6.6's view hash is what closes this gap, on the next branch.
  `conformance_does_not_catch_a_changed_argument_on_the_topmost_action` is the test that says so. A
  reviewer who reads check 3 as covering more than it does should read that test.

**Open issues carry the rest:** #63, #62, #61, #59, #58, #56, #55, #54, #50, #47, #41, #39, #38,
#37, #30, #16. §19 decision 4 puts 3d ahead of #30 and #50.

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
