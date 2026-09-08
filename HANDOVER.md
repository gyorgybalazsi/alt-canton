# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

## What this session did

**It executed Tasks 8, 9 and 10 of the B2 plan, then took a code review's fixes. All ten tasks
are done and the branch is green.** `feature/3d-b2-the-flip`, eleven commits over `main` at
`76b1a43`.

- `4c8d3a5` — Task 8. The verdict audit, the rekeyed outcome broadcast, and a mediator in three
  test harnesses. **This is the commit that closes the red window Task 5 opened.**
- `81ecb8f` — Task 9. The demo runs the mediator, and §15's second criterion gets a test.
- `71aea39` — Task 10, first half. `tests/privacy.rs`, and §19 point 16's rename.
- `3c5f0ab` — a review's three fixes. See "What a review found" below.

**Every `§N` in this file, in the code comments and in the PR body names the design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names the plan**, which has no §-numbered sections.

## Where to start

**The branch is ready to push and to open as a pull request. Nothing else in the plan is
owed.** The §15 table below is what the PR body needs.

## Measured state, each number with its commit

- **640 tests in six groups, 0 failed**, measured at `3c5f0ab`: **497, 83, 18, 28, 6, 8**. Each
  group ran as its own command with `docker rm -f` between. The child-binary check is empty — no
  result line carries a non-zero filtered count. The previous baseline was 591, carried from
  `010765a`; the reading before the review's fixes was 638 at `71aea39`, and the two new
  `Topology::parse` tests are the difference.
- **`just lint` exits 0 at the same seven pre-existing warning locations**, and
  `cargo clippy -p altcanton-sync -- -D warnings` exits 0. This branch adds no location.
- **`cargo check --workspace --all-targets` exits 0 with zero warnings.**
- **The sabotage table below was regenerated with `just sabotage` and is byte-identical to the
  one this branch inherited.** Nothing this branch added calls `create_args` or `exercise_args`,
  so no cell moved. That is a measurement, not an assumption — the run took about 25 minutes and
  the diff against the committed table was empty.
- **The demo runs end to end on the confirmation path**, measured 2026-09-07 at `81ecb8f`. All
  five transactions draw a verdict, four approve and the fifth rejects at seq 14. A request costs
  three sequences, so the requests are sequenced 0, 3, 6, 9 and 12. Alice applied four
  transactions and bob three; both discarded one view of the replay and both rejected it; bob
  never holds the `Private` contract. The six `.wasm` fixtures did not move.

## §15's ten criteria, and where each is proved

| # | Criterion | Where it is proved |
|---|---|---|
| 1 | The demo runs end to end, with a verdict per transaction | The demo run above, at `81ecb8f` |
| 2 | A conflicting pair commits once, and both participants agree which | `two_phase.rs::a_conflicting_pair_commits_once_and_both_participants_agree_which` |
| 3 | A participant receives no view outside the subtrees its parties are informees of | `privacy.rs::no_party_data_travels_in_an_envelope_addressed_elsewhere`, measured red against the broadcast |
| 4 | A tampered view fails its recipient's hash check | `confirm.rs`'s check 1 tests, from Task 4 |
| 5 | A tampered core fails conformance | `confirm.rs`'s check 3 tests, from Task 4 |
| 6 | A contract id that does not re-derive is rejected | `two_phase.rs`'s `corrupt` fixture, which every phase-one test reads |
| 7 | A participant that never answers causes a timeout reject rather than a stall | `altcanton-sync`'s mediator deadline tests |
| 8 | A nested action no ancestor authorizes is rejected, by a participant with authority | `grounding.rs`'s check 6 tests |
| 9 | A rejecting participant does not write the view, writes the ones that passed, and warns | `apply_verdict_events.rs::a_discarded_view_warns_once_and_names_its_gate` |
| 10 | Every group of the six-group suite is green, counts stated at the commit | The six counts above |

## Nine sabotages this session, every new assertion proved able to fail

- Drop `if !v.approve { return Ok(()); }` — 1 red: `a_rejected_batchs_later_entries_are_absent_and_that_is_not_tampering`.
- Delete check 2's loop — 1 red: `a_verdict_omitting_a_confirming_party_of_a_held_view_is_rejected`. **`a_fabricated_approve_for_a_view_this_participant_does_not_hold_is_undetectable` stays green, which is what makes the accept an accept.**
- Delete check 3's loop — 1 red: `a_verdict_omitting_this_participants_own_answer_is_detected`.
- One warning per transaction rather than per discarded view — 1 red: `a_discarded_view_warns_once_and_names_its_gate`.
- Drop the `gate` field from that warning — the same test, on a different assertion.
- Delete the trailing `skip` — **4 red**, not one: `a_second_command_targets_what_the_first_created`, `a_store_failure_stops_the_loop`, `archiving_twice_is_rejected_with_layer_ones_reason`, `deliveries_this_node_cannot_apply_do_not_read_as_a_gap`.
- Delete the restored `applied` event — 1 red: `the_apply_loop_names_the_node_the_sequence_and_the_reason`.
- Address the stall test's tree to the mediator — 1 red: `a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting`. **The test asserts an absence, so breaking the code under it shows nothing; breaking the test is the proof.**
- Broadcast each recipient's envelope rather than addressing it — 1 red in `privacy.rs`, and 3 more in `request_envelopes.rs`.

**One assertion was measured to be a control and now says so.** In
`a_conflicting_pair_commits_once_and_both_participants_agree_which`, the rejected request's
`passed` subtrees were already empty, so asserting it writes nothing cannot fail: writing them
regardless reddens four other tests and leaves that one green. Removing the lock is what reddens
it.

## Five things the plan did not carry, each found by the compiler or the runner

The plan had two review rounds behind it. **Believe the compiler and the test runner, not the
document.**

1. **Check 3's test was unwritable as specified.** The plan said to omit this participant's entry
   from `counted`. Check 2 quantifies over every confirming party of every held view and check 3
   over this participant's own answers, a strict subset, so an omission fails check 2 first. The
   test alters the entry instead, and deleting check 3 then reddens it alone.
2. **The apply loop said nothing when a request applied.** The only `applied` event lived in the
   transaction arm Task 7 deleted, and Task 8's own code block never restores it. It is back,
   carrying the node, the verdict's sequence, the root hash and the discarded count.
3. **Four sequence assertions were exact and no longer can be.** A request costs three sequences
   now, and the client is not the sequencer's only submitter. `assert_eq!(resp.sequence, 1)` read
   3. Three tests failed on this, in two files the plan does not mention.
4. **`apply_verdict_events.rs` cannot hold two tests.** The plan specifies two event-capturing
   tests in one file, and this crate's own rule — stated in `apply_events.rs` — is one per file,
   because `set_global_default` takes effect once per process.
5. **The trailing-`skip` sabotage reddens four tests, not one.** That is the sixth misprediction
   of this family on this branch.

## Three decisions the pilot took, 2026-09-07

8. **Group 2's three tests, decided per test.** They exercised the transaction path the flip
   deleted. `every_applied_sequence_is_published_to_subscribers` is deleted, because the two
   tests that wait for an outcome already pin the publish. `empty_deliveries_do_not_read_as_a_gap`
   is rewritten onto the confirmation path as
   `deliveries_this_node_cannot_apply_do_not_read_as_a_gap`, and
   `the_apply_loop_names_the_node_the_sequence_and_the_reason` is rewritten in place.
9. **One event test, not two.** `apply_verdict_events.rs` holds the discarded-view warning alone.
10. **The tolerated-input warning gets an issue rather than a test.** Issue #112. No example
    contract creates a contract and consumes it in one transaction, and a hand-built envelope
    cannot stand in: check 3 re-interprets every view, so a fabricated view is discarded rather
    than kept, and only a kept view tolerates an input.

## Issues this branch filed

- **#112** — the tolerated-input warning has no test, and no fixture can reach it.
- **#113** — `apply_sequenced` has no production caller after the flip. Decision 3 keeps it.
- **#114** — a verdict for a root a participant never had pending is invisible above DEBUG.

**#74 is closed by `tests/privacy.rs`.** The four §20 gaps this branch inherits rather than
closes each already have a home: #105 (a verdict broadcasts party names), the locks a missing
informee tree holds for ever, the mediator identifier configured twice with nothing comparing
the two, and #106.

## What a review found, 2026-09-08

**Five findings over the whole branch. Three are fixed in `3c5f0ab`; two are dispositioned.** The
reviewer traced the two-phase machinery — the verdict/request discriminator, the lock registry's
take/release symmetry, the verdict-to-view index alignment `on_envelope` and `tolerated_inputs`
share, the watermark across the new trailing `skip`, and the mediator's `counted` against
`audit_verdict` — and found no correctness defect in it.

1. **The demo's `LAST_SEQ` went stale at the flip.** It said 4 while the last verdict lands at 14,
   so `wait_for` returned during the second transaction and bob's store could be printed before
   bob had applied the rest. **The run that measured this branch was correct only by luck** —
   alice's `describe` gave bob time to catch up. `Scenario` now carries the last response's
   `verdict_sequence`.
2. **`Topology::parse` accepted an empty half.** `alice=` yields a participant named `""`, and
   `addressed_to` treats an empty *recipient list* as a broadcast but an empty *name* as one
   nobody matches — so the view reached nobody and the transaction ended at the mediator's
   deadline with nothing saying why. Both halves are refused now.
3. **A doc block sat on the wrong function**, leaving `apply_views` undocumented.
4. **`--component` with neither `--listen` nor `--store-uri` is silently ignored.** Not fixed. The
   gap is wider than the finding: `main.rs` puts every meaningful path inside
   `if let Some(uri) = cfg.store_uri`, and `--listen` already requires `--store-uri`, so a node
   with no store does nothing at all. The pilot chose issue **#115** over a narrow CLI rule.
5. **A refused confirmation response is logged and dropped after locks are taken.** Not fixed, and
   read as intended: it self-heals through the mediator's deadline, and stopping the node is worse.

**Two things the review itself got wrong, both caught by measuring.** It said the fix adds *three*
`Topology` tests and quoted 641; the diff adds **two**, and the measured group 1 is **497** against
a 495 baseline, so the total is **640**. And its own group-1 run was **killed at its `gtimeout`
bound** rather than completed, so no count from it was evidence either way — it said so itself.

**A machine fact worth keeping: macOS Gatekeeper scans every freshly linked test binary**, stalling
it in `dyld`, and that is why runs here die at their bound looking like hangs in different crates.
`wire_smoke` timed out at 120 s on first exec and finished in 0.00 s on the second, same binary.
Check `docker ps -a` first; if it is empty, this is the cause.

## Loose ends

- **`altcanton-view`'s `a_rejection_names_the_gate_that_fired` is flaky, and the cause is not
  established.** Untouched this session. It passed in group 4. Do not manufacture a fix for it.
- **PR #111 is open and ready for review**, retitled and rewritten for the whole of B2. The branch
  already carried a draft PR from the part-one session, and GitHub allows only one per branch.

**`just sabotage` produces the table below. Re-run it whenever you add a test; do not edit a
cell.** Regenerated 2026-09-07 and byte-identical to the table this branch inherited.

| Sabotage | `altcanton-contract` | `altcanton-execution` | `altcanton-model` | `altcanton-participant` | `altcanton-proto` |
|---|---|---|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the template's leaves in `create_args` | 1 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the choice's leaves in `exercise_args` | 1 red: `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the choice's own name where `exercise_args` owes the template's | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the template's name where `exercise_args` owes its module | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |

**`altcanton-model` joined the table by discovery**, because `fieldmap.rs`'s rustdoc names
`create_args`. Its `0` is honest — measured, nothing red — but it is a doc mention rather than a
helper call, and the recipe's grep cannot tell the two apart. **`altcanton-participant` and
`altcanton-proto` join it the same way.** `crates/altcanton-participant/tests/submission.rs` names
`exercise_args` in a comment, and `crates/altcanton-proto/tests/participant_wire.rs` does too.
Neither test calls either helper. `demo_layer3.rs` is the one real caller in this branch, and it
stays an example, so it never reaches this table at all.
