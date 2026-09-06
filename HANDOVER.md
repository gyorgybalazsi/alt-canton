# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where this stands right now — 2026-09-06

**`main` is at `c0b418f`. One pull request is open: #104. 33 issues are open.** Six PRs merged
this session. **B2 is next, and it is the wire:** it sends per-recipient view envelopes and
measures that the plaintext broadcast stopped.

**When #104 merges, nothing is owed before B2.**

## What this session did

Six merges, and one pull request still open.

- `c15498f` — **PR #98**, "Reject a tree naming a confirming party nobody hosts". Closes #94.
- `5352155` — **PR #99**, "Count each confirming party once, and name none in a verdict".
- `617d3f5` — **PR #100**, "Settle issues 80 and 84 in the 3d design". Closes #80. Spec only.
- `d55c985` — **PR #101**, "Record PRs 98, 99 and 100, and cut the handover to current state".
- `111943f` — **PR #102**, "Disable the bitsafe plugin for this project".
- `c0b418f` — **PR #103**, "Allow pkill -f again, for the demo teardown".
- `f9b16ae` — **PR #104**, "Stop a broken store reading as a rejection in checks 4 and 5". Closes
  #78. **Open, on branch `fix/store-error-in-check-4`. Not merged.**

**Each PR found the previous one's defects.** #98 shipped a test that could not fail. #99 fixed
that and two more faults, and its own first draft reintroduced the leak #99 exists to close.
#104 then found that the blocker which deferred #78 for two PRs did not exist. Read them as one
piece of work.

## What the pull requests changed

**#98: the mediator asks who hosts a confirming party.** Check 4 counted them against the
threshold and never asked whether anyone hosts them. A party the topology does not resolve entered
`awaited` and never left, so the root stayed live until §13's backstop fired and the verdict blamed
silence. It fails closed, so it cost a deadline.

**#99: three faults a review of #98 raised.** `check_tree` counted confirming parties in a `Vec`
while `Aggregator::start` built a `BTreeSet`, so a view naming one party twice satisfied a
threshold of 2 and awaited 1. No rejection `check_tree` returns names a party any more, because
§7.1 broadcasts a verdict to every subscriber and **that made the mediator an oracle for
topology**: name P, read the broadcast, learn whether anyone hosts P. And §10 still taught the
defect #98 had just fixed.

**#100: two decisions, delegated and settled.** §11 now states Canton's valid-subtransaction rule
as the target and the fold as a **conservative approximation** of it, which closes #80. §10 records
why #84's contradictory-verdict hole is unreachable today.

**#104: a broken store no longer reads as a rejection.** `check_consistency`,
`check_consistency_tolerant`, `check_authorization` and `validate` return
`Result<Result<(), Rejection>, StoreError>`, the shape PR #85 gave checks 6, 7 and 8.

## Current measured state

Measured 2026-09-06, at `f9b16ae` plus the review fixes that sit on top of it.

- **591 tests pass in six groups: 483, 52, 18, 24, 6, 8.** Zero failures. Each group ran in its own
  command, and each command's cargo exit code was read before any count. Group 1 was re-run after
  the review's fixes and rose from 482 to 483. That one test is the review's own
  `a_broken_store_stops_the_node_rather_than_reading_as_unauthorized`, and the other five groups
  keep the counts measured at `f9b16ae`, because nothing below group 1 changed but doc comments.
- The inflated-sum check came back empty on all six logs.
- `just lint` exits 0 at the same **seven** warning locations, counted as distinct `--> path:line`
  entries. None is in `altcanton-sync` or `altcanton-validation`.
- **The sabotage table below is unchanged, and every row was measured.** `just sabotage` was killed
  twice by system memory pressure; its second run printed four of five rows, which matched
  byte-for-byte, and the fifth was measured by hand with the recipe's own `sed`.
- **Two groups failed once and passed alone.** Group 2 failed a bolt handshake with
  `Backend("version 1213486160 is not supported")` — that number is `0x48545450`, ASCII `HTTP`, so
  the client reached a container that was not ready. Group 4 failed `a_rejection_names_the_gate_
  that_fired`, which is issue #96.

Measured 2026-09-06 on GitHub: 33 issues open, and #104 is the only open pull request.

## Open decisions

**One. Gyorgy owns it.**

1. **Merge PR #104?** It closes #78, the last item owed before B2. It is `MERGEABLE` and `CLEAN`,
   16 files.

## Loose ends

None of these blocks B2.

- **Two branches survive on the remote:** `fix/store-error-in-check-4`, which is #104 and still
  needed, and `fix/3d-spec-stale-claims`, which PR #77 merged on 2026-09-04.
- **`grounding.rs:185` names a party in a rejection that can reach a broadcast verdict.** #99 fixed
  the mediator's own details and left this one, because the class needs a redaction design rather
  than two format strings. **Issue #74 carries it.**
- **`LockRegistry::release` has no production caller** — grep finds only tests. **B2 must not wire
  lock release solely to a verdict**, because §10 now has trees that draw no verdict at all.
- **Issue #84 is open and re-scoped.** §10 records why it is unreachable under total sequencer
  order. Closing it outright needs the mediator to remember settled roots, which becomes necessary
  the day `Topology::hosts` reads its sequence argument.
- **Issue #96 has no owner**, and it fired again this session.
- **This machine ran out of memory three times** during long `cargo test` and `just sabotage` runs,
  at 29% free. The tree survived every kill. Run heavy commands with `nice` and nothing else in
  flight.

## What not to relearn

**A test whose every assertion is a passing call pins nothing.** #98 shipped
`a_hosted_confirming_party_passes_at_the_requests_own_sequence` asserting two `Ok`s. Both hold for
a check that reads no topology at all, and its doc comment and the `CHANGELOG` both claimed
otherwise. **Two passing calls are a control, not an assertion.** Ask what edit makes a test red
before writing it.

**Widening a `Result` leaves call sites that still compile and read the wrong layer.** #104 changed
`Result<T, E1>` to `Result<Result<T, E1>, E2>`. Every call site failed to compile and named itself
— except `altcanton-view/pipeline.rs`, where `if let Err(r)` then bound the `StoreError` and never
read the rejection. **Every inconsistent transaction would have applied.** Both types implement
`Display`, so it type-checked. Separately, `.is_ok()` on the outer `Result` is vacuously true for a
store that cannot fail, and 37 assertions needed unwrapping. **Reading found none of the misses.**
A real test failure caught three, and sabotaging the behaviour each assertion names caught two
more. Disable the check a test claims to pin, and see whether it goes red.

**A "second caller" is only a constraint if its arguments reach the changed line.** #78 sat open
across two PRs because `altcanton-ledger::validate_and_commit` calls the same Layer 1 code. It
passes a `SnapshotStore`, whose `contract_info` is a `HashMap` lookup that never returns `Err`, and
it already catches its real store error one line earlier. The deferral was reasoned from a call
graph and never checked against the store type at the end of it.

**A compound command reports its last command's exit code, not cargo's.** A group-1 run ending in
`grep -c FAILED` made the harness say "exit 0" while cargo had exited 2 on a real failure. Put
`echo "CARGO_EXIT=$?"` immediately after cargo and nothing after it.

**The container-backed groups fail on infrastructure, and the message can look like code.** Measured
again this session. Run each Docker group in its own command, and re-run a failure alone before
attributing it — especially when the failing test sits on the code you changed.

**Nothing may edit the shared checkout while you measure.** A reviewer agent proving a test fails
edits `crates/` exactly as `just sabotage` does. Restore from a scratchpad backup and verify with
`shasum`; **never `git checkout --`** when the tree holds uncommitted work.

**A subagent that stops reporting has still done the work.** A review agent ran 15 minutes without
a verdict. Stopping it and checking its highest-value question directly took two minutes.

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
