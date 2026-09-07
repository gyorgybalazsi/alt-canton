# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## What this session did

**It began executing the B2 plan and completed five of its ten tasks.** The branch is
`feature/3d-b2-the-flip`, pushed, five commits ahead of `main`. **The suite is green at every one
of them**, which is the whole reason the tasks were taken in this order.

- `b7780b9` — Task 1. `Topology::parse` and `Topology::parties_of`; the synchronizer's
  `--parties` becomes `--party-map`.
- `7eb2006` — Task 2. `SubscribeRequest` gains `repeated string parties`, and the synchronizer
  refuses a declaration that disagrees with its own row.
- `7bc8d70` — Task 3. The participant takes `--party-map` and `--mediator`, plus decision 4's
  replaced `--component` rule.
- `28debe4` — Task 4. `request::contract_index` — the submitter reads each input contract from
  its own store.
- `bc9200c` — **Task 6, taken out of order.** `apply_views`, `ApplyOutcome::PartiallyApplied`,
  and the root hash on the participant's `Transaction` node.

**Task 6 ran before Task 5, and the pilot took that decision on 2026-09-07.** The plan's own
dependency chain is 2→3, 4→5, 5→7, 6→7, 7→8: Tasks 1, 4 and 6 consume nothing, and the header
says they could start together. They were sequenced for review convenience, not dependency. Task
6 first buys one more green commit before the flip's red window opens.

## Where to start

**Task 5, in `docs/superpowers/plans/2026-09-06-altcanton-3d-pr-b2-the-flip.md`.** Read the
plan's header, then Task 5.

**Tasks 5, 7 and 8 are one indivisible stretch, and this is the single most important thing to
know before starting.** Task 5 leaves the suite red, Task 6 does not fix it — it is already
done — and Task 7 leaves it red too. Green returns only when Task 8 lands. **Do not start Task 5
without an uninterrupted window**, because a red suite mid-flip tells a reader nothing, and a
flake inside a red window is unreadable.

Then Task 9 (the demo) and Task 10 (privacy, the sabotage table, the six-group measurement, the
PR).

## What a fresh session will not inherit

**The judgement behind the corrections below.** A cold session reads *that* the plan was wrong in
three places. It does not get the feel for how a twice-reviewed plan still loses to the compiler,
so it may trust Tasks 7 and 8's prose more than it should.

**Those two tasks specify sixteen test bodies in prose rather than code** — seven in Task 7 step 1
and nine in Task 8 step 1, each written as `{ /* ... */ }` with a doc comment saying what it
asserts and which fixture shape it needs. Tasks 9 and 10 add one more each. **Task 5's five tests
are written out in full Rust**, so the prose starts at Task 7 and not before.

The plan says to stop and ask rather than guess, and this file says it again. **A fresh session
under momentum is exactly where that gets skipped.** Treat a body you cannot write from its doc
comment as a question for the pilot, not as a gap to fill in with something plausible.

## Current measured state

Each number names the day it was taken and the command that produced it.

- **`main` is at `76b1a43`.** `feature/3d-b2-the-flip` is at `bc9200c`, five commits ahead, and
  **pushed to `origin`**. From `git` on 2026-09-07.
- **No pull request is open. 35 issues are open.** From `gh` on 2026-09-07.
- **Issue #110 is new this session**, filed by Task 2 step 1: the subscribe check reads topology
  at sequence 0. Two code comments in `crates/altcanton-sync/src/service.rs` name it.
- **`.claude/settings.json` holds 53 permission rules.** Counted on 2026-09-07.
- **Per-crate counts at `bc9200c`:** `altcanton-model` 54, `altcanton-sync` 68,
  `altcanton-participant` 52 plus 3 new in `request_index` and 20 in `config`,
  `altcanton-view` 28 (was 24). `cargo check --workspace --all-targets` exits 0.
  **The six-group total was not measured this session** — Task 10 step 5 is what measures it, and
  no group beyond these ran.
- **The sabotage table below is unchanged, byte for byte.** `just sabotage` was **not** run.
  Crates did change, so **the table is stale until Task 10 step 4 regenerates it**. It was left
  alone deliberately: the recipe edits a crate file in place, nothing may touch the checkout while
  it runs, and Task 10 is where the plan schedules it.

## Sixteen sabotages, all measured

**Every new assertion in these five tasks was proved able to fail.** Each sabotage below reddened
exactly the tests named and no others, and each was restored and re-verified green.

- Task 1: inverting `parties_of`'s filter — 2 red in `altcanton-model`.
- Task 2: disabling the set comparison — 2 red; comparing as lists — 2 red.
- Task 3: four rules, one at a time — 1 red each.
- Task 4: skipping a missing store row — 1 red; ignoring locally created targets — 1 red.
- Task 6: writing `None` in place of the root hash — 1 red, **and the `apply_sequenced` shape
  test stayed green**; reporting `Applied` unconditionally — 2 red.

**That green/red pairing in Task 6 is the one worth remembering.** It is what makes the two
`Transaction` node shapes deliberate rather than accidental.

## Three places the plan was wrong, and what the code says instead

The plan had two review rounds behind it and still carried these. **Believe the compiler and the
test runner, not the document.**

1. **Task 2 step 7 mispredicts both its own sabotages.** Disabling the set comparison reddens
   **two** tests, not three — the step's own sentence says "three" and then names two. Comparing
   as lists reddens **two**, not one: `a_node_naming_one_party_twice_subscribes` goes red with
   `a_node_declaring_its_row_in_another_order_subscribes`, because a list of three cannot equal a
   set of two.
2. **Task 1 step 8 claims no `altcanton-sync` test may go red with the `parties_of` sabotage.
   Five do.** Step 5 of that same task rewires `SyncConfig`'s mediator collision check to read
   `parties_of`, so breaking the accessor must break the config tests. The claim contradicts the
   step two above it.
3. **Task 3's file list misses three existing tests its new rules invalidate.**
   `parses_store_flags` needed a `--component` once `--store-uri` required one;
   `parses_listen_and_repeated_components` needed a `--party-map` once `--listen` required one;
   and `component_without_listen_is_rejected` asserted the retired rule outright. All three are
   fixed in `7bc8d70`.

## Loose ends

- **`altcanton-view`'s `a_rejection_names_the_gate_that_fired` is flaky, and the cause is not
  established.** It failed once — captured 0 gate events where it expects 1 — in the run
  immediately after an out-of-memory kill, then passed in **five** later runs, three of them the
  identical command. Nothing in this branch touches `pipeline.rs`'s subject code. It is a
  `set_default` event-capture test running beside neighbours that install subscribers at other
  levels, which is a fragile shape, but **that is a suspicion and not a measurement**. Do not
  manufacture a fix for it.
- **Six orphaned `neo4j:5` testcontainers were leaking ~2.9 GB** — aged 36 hours and 7 days,
  random names, ephemeral ports. They killed the first Docker group of this session outright. The
  pilot approved removing them and they are gone. **Testcontainers is not reaping them, so they
  accumulate.** Check `docker ps` before a long Docker run.
- **The plan's code blocks still have not all been compiled.** Five tasks' worth now have. Tasks
  5, 7, 8, 9 and 10 remain precise intent rather than tested code, and Task 7 step 1 and Task 8
  step 1 specify seven and nine test bodies **in prose**. Each says to stop and ask rather than
  guess.
- **Task 2 step 1's issue is filed (#110); Task 10 step 8 still owes two more.**

## What not to relearn

**Nothing implements `LedgerStore` for the Neo4j store.** `grep -rn 'impl LedgerStore for'`
returns `SnapshotStore`, `ContractIndex`, `LayeredStore`, `InMemoryContracts` and test fakes. Task
7 step 3 adds `snapshot_for_subtrees` for exactly this. Three prose passes missed it; one grep
found it.

**`block_in_place` panics on a current-thread runtime.** B2 puts one in the apply loop for the
first time. Every test that reaches a view envelope needs
`#[tokio::test(flavor = "multi_thread")]`. The panic names nothing that would lead you here.

**The apply loop's worker carries a `String` error**, and there is no `From<StoreError> for
String`, so a bare `?` on a store call does not compile. Use `map_err`.

**`msg.sender` is what tells a verdict from a view envelope.** Decode order cannot: a reject
verdict with no reason omits fields 2 and 3 under proto3 and then shares `ViewEnvelope`'s wire
types at those numbers.

**A compound command ending in anything after `cargo` hides cargo's exit code.** This session read
`exit code 0` from the harness while cargo had exited 101 on a real failure. Write
`cargo … >log 2>&1; echo $?` and **read the echoed number**, not the harness's status.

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
