# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where things stand — 2026-08-30

**The node seed tree is built and open as PR #65. §19 decision 2 is done.**

The 3d design merged first, as PR #64. This branch was rebased onto `main` after it landed, so
PR #65 holds the seed tree alone, across 13 files. §19 decision 2 asked for exactly that, so a
reviewer sees that only ids moved.

A node's seed now derives from its parent's seed and its position among that parent's
consequences. `derive_node_seed` computes it, in `crates/altcanton-model/src/ids.rs`.
`derive_contract_id` now takes that seed, dropping the transaction seed and a `create_index`.
A participant holding one subtree can now re-derive every contract id inside it.

**The review moved the builder's guard onto the child frame.** `push_frame` used to reserve the
exercise's position on the parent, and it overwrote that reservation. Two faults followed. A
rejected nested exercise left a stale reservation behind, which `host.rs:104` makes reachable: it
hands a rejection back to the guest as an ordinary error. And a later frame's number could stand
where the recorded exercise's own belonged. `pop_frame` now returns the position beside the
consequences, and `record_exercise` takes it. An abandoned frame carries its position away. No
contract id moves, because the derivation itself is untouched.

Every derived contract id changes. The demo records no hash. This branch changed no demo
literal. Only one pinned literal in the tree recorded an id: `ids.rs`'s byte-format test. Task 2
updated it. §6.4 and §14 of the 3d design both claimed the demo's recorded hashes move. This
branch corrects both sentences in the design itself, and §6.4 now carries the seed formula it
never gave.

Five sabotage readings confirm the mechanism, grouping the eight edits Task 3 measured. Deleting
position or parent from the seed formula reddens 8 tests, including both byte-format pins.
Routing a create through the transaction seed, a fixed child position, or a sibling-blind counter
reddens 6 wiring tests, `every_id_re_derives_from_the_transaction_alone` among them. Ignoring
position below the root reddens exactly one, `a_nested_creates_position_counts_inside_its_body_too`,
which is the only test in the suite that composes depth with a non-zero position. Removing the
guard the derivation depends on reddens 2 tests, both of them dedicated to it. Putting the
guard's position back on the parent frame reddens one of those two,
`an_exercise_recorded_after_a_later_frame_opened_panics`, which is the reading that moved it to
the child.

The six-group suite totals 347 passed, all six groups measured at `ef557ad`. The workspace group
holds 258 of them. The rebase onto `main` moved every commit's hash and changed no file, so the
branch diff is byte-identical either side.

**Run `just neo4j-layer3-stop` before the first demo run after this change.** `just neo4j-layer3`
starts two containers that outlive a run, and `bootstrap()` never clears them. A database written
before this change holds ids under the old scheme. The suite needs none of this, because every
test in it starts a fresh container.

## What is next

3d ships as three branches, in §19 decision 3's order. Conformance and the new one-core entry
point come first. The mediator and the verdict come second. Views on the wire come last.

**The transaction seed is now the master key to the whole seed tree.** Anyone holding it derives
every node seed, then confirms a create's contents by guessing them and checking the id. That was
equally true of the old counter, so this is not a regression. It becomes load-bearing in 3d:
`Transaction.seed` (`crates/altcanton-proto/proto/transaction.proto:5`) travels on the wire today,
and §6.3's list of what a view carries must never include it.

## Evidence the tests can fail

**`just sabotage` produces the table below. Re-run it whenever you add a test; do not edit a
cell.** This piece of work adds tests to `altcanton-model` and `altcanton-execution`. None call
`create_args` or `exercise_args`. The table below is reproduced unchanged: no cell moved. The two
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
