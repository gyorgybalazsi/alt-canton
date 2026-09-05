# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where this stands right now — 2026-09-05

**`main` is at `4aebf46`. PR #98 is open and fixes issue #94.** Sub-project 3d's PR B1 merged
earlier today. B2 is next, and it is the wire: it sends per-recipient view envelopes and measures
that the plaintext broadcast stopped.

## What this session did

- `4aebf46` — "Record that PR B1 merged, and cut the handover back (#97)". The file described a
  branch in progress after that branch had merged. The rewrite cut 368 lines to 110.
- `8bcadb3` — "Reject a tree naming a confirming party nobody hosts". This is PR #98, on branch
  `fix/mediator-unhosted-confirming-party`. It is not merged.
- A second commit on that same branch carries this file and `CHANGELOG.md`'s entry for the fix.
  The code commit shipped without one, and every merged PR in this repository has one.
- A third commit carries a code review's fixes. **The review found that one of the two new tests
  could not fail.** `a_hosted_confirming_party_passes_at_the_requests_own_sequence` asserted two
  `Ok`s and nothing else, and both hold for a check that reads no topology at all. Its own doc
  comment claimed it pinned the call, and `CHANGELOG.md` repeated that claim. The test now also
  asserts that a rejection's detail names the sequence `check_tree` was given, which is the part
  that can fail. The review also made the hosting loop iterate by value.

The session also deleted one stash and confirmed one deletion.

- **Stash `48a9f67` is dropped.** It held partial edits to `checks.rs`, `grounding.rs` and
  `locks.rs`. Those are checks 6, 7 and 8, and PR #85 landed all three in a cleaner form. Deleting
  a branch does not drop its stashes, which is why this one outlived `feature/3d-pr-b1`.
- **The branch `feature/3d-pr-b1` and the worktree `/Users/gyorgybalazsi/alt-canton-b1` are gone.**
  Both were deleted while this session ran. Their tree matched `main`'s before removal.

## What PR #98 changes

The mediator's check 4 counted a view's confirming parties against the declared threshold. It
never asked whether any participant hosts them.

A party topology does not resolve entered `awaited` and stayed there. `on_response` counts a vote
only from the participant `hosts` names, so no response could ever remove that party. The root
stayed live until §13's wall-clock backstop fired, and the verdict blamed silence rather than the
tree. This fails closed, so it cost a deadline rather than a wrong commit.

`check_tree` now takes the topology and the request's own sequence. It rejects such a party as
`UnanswerableView`. §10 already fixes topology as of that sequence, so both arguments were
available at the one production call site.

## Current measured state

Measured 2026-09-05, at `8bcadb3`.

- **588 tests pass in six groups: 480, 52, 18, 24, 6, 8.** Zero failures. Each group ran in its own
  command. The previous total was 586, so the rise is exactly PR #98's two new tests.
- The failing test came first. `a_confirming_party_no_participant_hosts_is_rejected` was run
  against the unfixed code and failed with `called Result::unwrap_err() on an Ok value: ()`. That
  is the defect itself: the tree passed when it had to be rejected.

The review's commit re-measured group 1 alone, because its changes reach no other group. **Group 1
still reads 480 over 60 result lines, exit 0, and the inflated-sum check came back empty.** The
count cannot move: the review strengthened an existing test rather than adding one. The
strengthened assertion was proved to fail — replacing `{seq}` with a literal `0` in the rejection
detail reddened it and **only** it, 12 of 13 still passing, which is what says the two `Ok`s pinned
nothing. `cargo clippy -p altcanton-sync -- -D warnings` exits 0 after the change.
- `just lint` exits 0, at the same seven pre-existing warning locations. None is in
  `altcanton-sync`.
- `cargo clippy -p altcanton-sync -- -D warnings` exits 0.
- The inflated-sum check came back empty on all six logs.
- `just sabotage` was not re-run. PR #98 adds two tests to `altcanton-sync`, and neither calls
  `create_args` or `exercise_args`, so no cell in the table below can move.

Measured 2026-09-05, on GitHub: 35 issues are open, and PR #98 is the only open pull request.

## Open decisions

**Four. Gyorgy owns all of them.**

1. **Merge PR #98?** It closes #94 through its commit message.
2. **Issue #80: which spec section changes, §11 or §19 point 11?** They contradict each other on
   discarded subviews. B1 implements §19 point 11. B2's apply path is written from §11. Two
   developers reading the two sections build different filters.
3. **Issue #84: remember settled roots, or declare a verdict advisory?** A malformed tree naming a
   root that is not yet live makes the mediator broadcast a reject. A valid tree for that root then
   aggregates and broadcasts a second, contradictory verdict. Remembering settled roots needs state
   with no eviction rule today.
4. **Issue #78: does the fix reach the second caller?** Check 4 turns a `StoreError` into an
   `Inconsistent` rejection. `altcanton-ledger::validate_and_commit` calls the same Layer 1 code,
   so fixing it changes behaviour for a caller outside 3d.

Two smaller ones carried over and neither blocks anything.

5. **Should `CLAUDE.md` absorb the Docker finding below?** It refines a rule that file states. It
   needs its own PR.
6. **Delete the remote branch `fix/3d-spec-stale-claims`?** PR #77 merged it on 2026-09-04, and its
   tree equals `main`'s at `65e2d41`.

## Loose ends

- **`.claude/settings.json` has an uncommitted change this session did not make.** It removes two
  blank lines and adds `"enabledPlugins": {"bitsafe@bitsafe": false}`. That disables the bitsafe
  plugin for this project. Decide whether to commit it.
- **Two merged branches survive on the remote:** `fix/handover-post-b1-merge` and
  `fix/3d-spec-stale-claims`. Both merged. Neither blocks anything.
- **Issue #96 has no owner.** A test recorded none of the events it counts while its own outcome
  check still saw the rejection those events describe. It passed alone straight afterwards. It is
  filed because a test that can silently record nothing is worse than one that fails.
- **`validate_envelope` still has no caller outside its tests.** That was B1's stated scope. B2
  gives it one, which is what makes #78 due first.
- **The next build in this repo is cold.** Deleting the worktree freed 26 GB of shared build
  artefacts. One crate's `cargo test` took 6m01s afterwards.

## What not to relearn

**Never count a log a background command is still writing.** One grep of the group-1 log read 45
result lines and summed to 330. The finished log read 60 lines and summed to 480. Both look like
plausible totals, and nothing errors: `cargo test` runs its targets in sequence, so a partial log
holds whole, well-formed result lines for the targets that already ran. Wait for the exit code,
then count. Counting the result lines as well as summing them is the cheap check.

**A true sentence about the wrong subject reads exactly like a true one.** PR B1's fourth review
round found a comment saying a helper returns non-overlapping parts, so no action is counted twice.
The helper does. It is the *sender's* code, and an envelope B2 reads off the network is not one
this participant built. Re-read the whole file a fix lives in, not only the lines it changed.

**The container-backed test groups fail when run back to back, not only when run at the same time.**
Three failures on 2026-09-05, all on tests the branch never touched, all green when the group ran
alone. One failed an assertion about the code rather than a container API, which is what makes it
dangerous. Run each Docker group in its own command, and never quote a count from a chained run.

**Nothing may edit the shared checkout while you measure.** A reviewer agent proving a test can fail
edits `crates/` exactly as `just sabotage` does. A measurement run against a mid-flight sabotage
produced two failures nobody had caused. Wait for the agents to go idle. And never restore a file
with `git checkout --` when it holds uncommitted work: that took a whole fix with it.

## What is next

**PR B2 flips the protocol and measures it.** It carries the submitter that builds the request, the
reason-code mapping for `InclusionError` and `SeedError`, addressed per-recipient delivery, the
two-phase apply path, and the demo's verdict narration. **Issue #74 stays open until B2 measures
that the plaintext broadcast stopped.** #74 says outright that it must not close without the
measurement, because #56's complaint was that the guarantee was asserted rather than measured.

**Land these before B2:** #78, #80 and #84. #94 is fixed in PR #98 and closes when that merges.

**Open issues carry the rest:** #86, #87, #88, #89, #90, #91, #92, #93, #95, #96, #83, #81, #79,
#71, #68, #63, #62, #61, #59, #58, #55, #54, #50, #47, #41, #39, #38, #37, #30, #16.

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
