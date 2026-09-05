# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where this stands right now — 2026-09-05

**`main` is at `617d3f5`. No pull request is open, and 33 issues are.** Three PRs merged this
session: #98, #99 and #100. **B2 is next, and it is the wire:** it sends per-recipient view
envelopes and measures that the plaintext broadcast stopped.

## What this session did

- `c15498f` — **PR #98**, "Reject a tree naming a confirming party nobody hosts". Closes #94.
- `5352155` — **PR #99**, "Count each confirming party once, and name none in a verdict".
- `617d3f5` — **PR #100**, "Settle issues 80 and 84 in the 3d design". Closes #80. Spec only.

**Each PR found the previous one's defects.** #98 shipped a test that could not fail. #99 fixed
that and two more faults, and its own first draft reintroduced the leak #99 exists to close. Read
the three as one piece of work, not three.

## What the three PRs changed

**#98: the mediator now asks who hosts a confirming party.** Check 4 counted them and compared
the count against the threshold. It never asked whether any participant hosts them. A party the
topology does not resolve entered `awaited` and never left, because `on_response` counts a vote
only from the participant `hosts` names. The root stayed live until §13's backstop fired, and the
verdict blamed silence rather than the tree. It fails closed, so it cost a deadline.

**#99: three faults a review of #98 raised.**

- **A count is not a set.** `check_tree` counted confirming parties in a `Vec` while
  `Aggregator::start` built a `BTreeSet`. A view naming one party twice satisfied a threshold of
  2 and awaited 1, so one approve settled it. `check_tree` now rejects the shape.
- **A rejection may not name a party.** `handle_payload` puts it in a `Verdict`, and §7.1
  broadcasts a verdict to every subscriber. **That made the mediator an oracle for topology:**
  name P, read the broadcast, learn whether anyone hosts P. Details now carry the view index and
  the sequence only. The cost is local diagnosis, and `check_tree`'s doc comment says so.
- **§10 still taught the defect #98 had just fixed.** It said the mediator "sees only what a
  submitter declares", which the hosting check makes false.

**#100: two decisions that were the pilot's, delegated and settled.**

- **#80 is closed.** §11 and §19 point 11 contradicted each other on discarded subviews. §11 now
  states Canton's rule as the target and the fold as a **conservative approximation** of it: the
  fold never keeps a view the participant's own checks rejected, so it loses completeness, not
  soundness. Check 7 is the carve-out, because it answers per view and folds nothing.
- **#84 stays open, re-scoped.** §10 now records why the contradictory-verdict hole is
  unreachable today, and what would make it reachable.

## Current measured state

Measured 2026-09-05, at `db85e90`, which is `5352155`'s tree.

- **590 tests pass in six groups: 482, 52, 18, 24, 6, 8.** Zero failures. Each group ran in its
  own command. The previous total was 588, so the rise is exactly #99's two new tests.
- **Group 4 failed once and was re-run alone.** `a_rejection_names_the_gate_that_fired` failed on
  the first pass — issue #96, an `altcanton-view` flake the branch does not touch. Alone the group
  read 24 with zero failures, and that is the number quoted.
- The inflated-sum check came back empty on all six logs.
- `just lint` exits 0 at the same **seven** warning locations, counted as distinct `--> path:line`
  entries. None is in `altcanton-sync`. `cargo clippy -p altcanton-sync -- -D warnings` exits 0.
- `just sabotage` was not re-run, and no cell can move: `altcanton-sync` names neither
  `create_args` nor `exercise_args`.
- **#100 changed no code**, so it needed no re-measurement and no `CHANGELOG` entry. PR #77 set
  that precedent for a spec-only change.

## Open decisions

**Two, and both are Gyorgy's.**

1. **Issue #78: does the fix reach the second caller?** Check 4 turns a `StoreError` into an
   `Inconsistent` rejection. `altcanton-ledger::validate_and_commit` calls the same Layer 1 code,
   so fixing it changes behaviour for a caller outside 3d. **It runs first and is due before B2.**
2. **Should `CLAUDE.md` absorb the Docker finding below?** It refines a rule that file states, and
   it needs its own PR.

## Loose ends

- **`.claude/settings.json` is still uncommitted, and no session made it.** It removes two blank
  lines and adds `"enabledPlugins": {"bitsafe@bitsafe": false}`, disabling the bitsafe plugin for
  this project. It survived a stash and a rebase this session untouched. Decide whether to commit
  it.
- **One merged branch survives on the remote:** `fix/3d-spec-stale-claims`, from PR #77.
- **`grounding.rs:185` names a party in a rejection that can reach a broadcast verdict.** #99
  fixed the mediator's own details and left this one, because the class needs a redaction design
  rather than two format strings. **Issue #74 carries it.**
- **Issue #96 has no owner**, and it fired again this session. See the measured state above.
- **`validate_envelope` still has no caller outside its tests.** B2 gives it one, which is what
  makes #78 due first.
- **`LockRegistry::release` has no production caller** — grep finds only tests. **B2 must not wire
  lock release solely to a verdict**, because §10 now has trees that draw no verdict at all.

## What not to relearn

**A test whose every assertion is a passing call pins nothing.** #98 shipped
`a_hosted_confirming_party_passes_at_the_requests_own_sequence` asserting two `Ok`s. Both hold for
a check that reads no topology at all. Its doc comment claimed it pinned the call, and the
`CHANGELOG` repeated the claim. **Two passing calls are a control, not an assertion** — the
failable half has to be a rejection whose content can be wrong.

**Ask what a fixture reaches, not only what it is named.** #99's
`no_check_tree_rejection_names_a_party` walks four arms, and an arm that tripped an earlier guard
would be vacuous while still passing. Instrumenting the loop to print each rejection showed four
distinct guards. **A named arm is a claim about control flow, so measure it.**

**A fix can reintroduce the bug it ships beside.** #99's duplicate-party guard was drafted with a
detail naming the party — exactly the leak the same PR exists to close. The no-party test caught
it. **Write the rule as a test over every arm, not as care.**

**A cited section can measure the wrong thing.** An agent justified #80's divergence on cost,
citing §12 as measuring interpretation as dominant. §12 measures *compiling* the six fixtures and
says one interpreter serves every view in a request. **Read the section, not the citation.**

**Never count a log a background command is still writing.** One grep of a partial group-1 log read
45 result lines and summed to 330; the finished log read 60 and summed to 480. Both look plausible,
and nothing errors. Wait for the exit code, then count, and count the result lines too.

**The container-backed test groups fail when run back to back, not only concurrently.** Measured
again this session: group 4 failed on a test the branch never touched and passed alone. Run each
Docker group in its own command, and never quote a count from a chained run.

**Nothing may edit the shared checkout while you measure.** A reviewer agent proving a test fails
edits `crates/` exactly as `just sabotage` does. Restore from a scratchpad backup and verify with
`shasum`; **never `git checkout --`** when the tree holds uncommitted work.

**A subagent that stops reporting has still done the work.** `review-99` ran 15 minutes without a
verdict. Stopping it and checking its highest-value question directly took two minutes.

## What is next

**PR B2 flips the protocol and measures it.** It carries the submitter that builds the request, the
reason-code mapping for `InclusionError` and `SeedError`, addressed per-recipient delivery, the
two-phase apply path, and the demo's verdict narration. **Issue #74 stays open until B2 measures
that the plaintext broadcast stopped**, because #56's complaint was that the guarantee was asserted
rather than measured.

**Land #78 before B2.** #80 is closed, #84 is re-scoped and does not block, and #94 closed with #98.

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
