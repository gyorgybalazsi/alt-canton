# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where things stand — 2026-08-30

**The node seed tree is merged, and 3d's design with it.** PR #65 squashed onto `main` as
`3493b72`. PR #64 merged before it, as `f51819e`. §19 decision 2 is done, and nothing now blocks
3d's first branch.

A node's seed derives from its parent's seed and its position among that parent's consequences.
`derive_node_seed` computes it, in `crates/altcanton-model/src/ids.rs`. `derive_contract_id` takes
that seed in place of the transaction seed and a `create_index`. A participant holding one subtree
can re-derive every contract id inside it. §9's check 2 is what will call that.

**PR #65's review moved the builder's guard onto the child frame.** `push_frame` used to reserve
the exercise's position on the parent, and it overwrote that reservation. Two faults followed. A
rejected nested exercise left a stale reservation behind, which `host.rs:104` makes reachable: it
hands a rejection back to the guest as an ordinary error. And a later frame's number could stand
where the recorded exercise's own belonged. `pop_frame` now returns the position beside the
consequences, and `record_exercise` takes it. An abandoned frame carries its position away.

**The review also corrected the 3d design in two places.** §6.4 and §14 both said the demo's
recorded hashes move. The demo records no hash. §6.4 also stated the rule for a node's seed and
never gave the function. It now gives `SHA-256(DS ‖ parent ‖ position)`, with the two refusals
behind it.

**The six-group suite reads 347 passed.** The workspace group holds 258. `just lint` exits 0 with
7 clippy warnings, the same 7 `main` carried before. Every run below happened on PR #65's branch
before the squash, at a tree whose code `3493b72` reproduces exactly.

**Run `just neo4j-layer3-stop` before the first demo run.** `just neo4j-layer3` starts two
containers that outlive a run, and `bootstrap()` never clears them. Any database written before
`3493b72` holds ids under the old scheme. The suite needs none of this, because every test in it
starts a fresh container.

## What is next

**3d's first branch: conformance, and the entry point that runs one view core.** §19 decision 3
fixed the order and the reason. This repository has no CI, so every quality claim rests on a local
run somebody reads. One branch carrying the view tree, the mediator and addressed delivery would
not be reviewable at that standard.

What the branch builds:

- **An `altcanton-execution` entry point that runs one core.** `Interpreter::reinterpret`
  (`interp.rs`) runs a whole transaction's roots as commands, and a view core is not a
  transaction's roots. The new entry point takes the core, its node seeds and its input contracts.
  §9's closing paragraph states it.
- **A `check_conformance` sibling that takes a view.** §9's check 3 is what consumes it.
- **The interpreter's placement, and wasmtime's compilation cache.** §12 decided both and priced
  the cache: 1346 ms cold against 55 ms warm, over the six fixtures at `703c1ee`. §12 also names
  two caveats a plan must handle. The cache directory is shared across concurrently running tests,
  and the first run after a fixture rebuild pays the cold cost.

What the branch does not build: the view tree on the wire, the mediator, the verdict, and
addressed delivery. Those are branches two and three. **Issue #56 closes on the third branch and
not before**, because privacy on the wire is what that branch builds.

**Read before planning it**, in
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`: §9 for the eight
checks, §12 for the interpreter, §16 for the tests 3d owes, §17 for the non-goals, and §19
decision 3 for the split.

**Two things the branch inherits.**

- **The transaction seed is the master key to the whole seed tree.** Anyone holding it derives
  every node seed, then confirms a create's contents by guessing them and checking the id. The old
  counter had the same property, so this is not a regression. `Transaction.seed`
  (`crates/altcanton-proto/proto/transaction.proto:5`) travels on the wire today, and §6.3's list
  of what a view carries must never include it. **Issue #54 is the same property from the
  submitter's side**, and the seed tree sharpened it rather than creating it.
- **§9's check 2 concedes one gap, and it stays open until branch three.** A received subtree's
  topmost seed cannot be checked, because its parent sits in a view this participant does not
  hold. Nothing in the tree receives a subtree yet, so the gap is not reachable today.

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
