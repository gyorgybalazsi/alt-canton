# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where this stands right now — 2026-09-05

**PR #85 is merged. Sub-project 3d's PR B1 is done, and PR B2 is next.** B2 is the wire: it sends
per-recipient view envelopes and measures that the plaintext broadcast stopped.

## What this session did

The session reviewed PR #85 to convergence, fixed what the review found, and merged it.

- `dbe6d7c` — the squash that landed on `main`. "Wire section 9's recipient checks, and run the
  mediator in-process (#85)".

Ten commits went into that squash from this session's review. **The branch and its worktree are
now deleted**, so these hashes are unreachable; they are listed for the record, not for checkout.

- `e13a0d4` — gate check 6, guard the mediator, and address its inbox.
- `5f8894f` — correct the fix's own claims, and sharpen two guards.
- `0d73151` — name the commit the 584-test measurement was taken at.
- `f615771` — drop two words that overstate what the code does.
- `5e1ad81` — align three claims with what the code and the log say.
- `93cb4f4` — check consistency across an envelope's tops, not only within one.
- `400ae4d` — name the commit the 585-test measurement was taken at.
- `f931021` — state what the ninth check assumes, rather than borrowing it.
- `08d84e9` — test that junk addressed to the mediator does not stop it.
- `1560f57` — record the final measurement and a third container failure.

**Four review rounds ran. The finds changed character twice: defect, then claims, then defect,
then none.** Round 4 read the branch with no briefing and returned no defect. That is where the
review stopped.

**Four behaviours changed.** Check 6 was reading informee data that check 7 had never validated,
and now runs per top, gated on that top passing. The mediator broadcast a malformed-tree rejection
before checking whether that root was already aggregating, which let any sender settle someone
else's transaction. The mediator read every broadcast envelope, so it warned once per legitimate
transaction. And nothing compared consumption across the tops of one envelope, so two tops could
each spend the same contract with every check passing.

**Section 9 of the 3d design gained a ninth check.** `check_envelope_consistency` is check 4 run
once over every top together. The design records why it sits beside the eight rather than among
them.

## Current measured state

Measured 2026-09-05, at `08d84e9`, whose tree is byte-identical to `dbe6d7c` on `main`.

- **586 tests pass in six groups: 478, 52, 18, 24, 6, 8.** Zero failures. Each group was run in its
  own command.
- The previous total was 556. The eight new tests came from the review rounds. Each was run against
  a deliberate break of the production line it names and confirmed to fail.
- `just lint` exits 0, at the same seven pre-existing warning locations.
- `cargo clippy -p altcanton-sync -- -D warnings` and the same for `altcanton-validation` both
  return zero warnings.
- `just sabotage` reproduced the table below byte-identical, confirmed by diffing the file.
- The inflated-sum check came back empty on all six logs.

Measured 2026-09-05, on GitHub: 35 issues are open. Seventeen were opened or touched today.

## Open decisions

**Two, both small, both left for Gyorgy.**

1. **Should `CLAUDE.md` absorb the Docker finding below?** It refines a rule that file already
   states. It needs its own PR.
2. **Delete the remote branch `fix/3d-spec-stale-claims`?** It is the branch behind PR #77, which
   merged on 2026-09-04. Measured 2026-09-05: its tree equals `main`'s tree at `65e2d41`, the commit
   that landed it, so all of its content is on `main`. Nothing was done to it, because nothing asked
   for it.

## Loose ends

- **The branch and worktree are gone**, deleted 2026-09-05 after their tree was confirmed identical
  to `main`'s. Removing the worktree also freed 26 GB of build artefacts, so the next build in this
  repo is cold.
- **Issue #96 has no owner.** A test recorded none of the events it counts while its own outcome
  check still saw the rejection those events describe. It passed alone straight afterwards. It
  blocks nothing, and it is filed because a test that can silently record nothing is worse than one
  that fails.
- **Eleven follow-up issues came out of the review: #86 through #96.** Four are owed before B2:
  #78, #80, #84 and #94. The rest can wait.
- **`validate_envelope` still has no caller outside its tests.** That is B1's stated scope. B2 gives
  it one, which is what makes #78 due first.

## What not to relearn

**A true sentence about the wrong subject reads exactly like a true one.** The fourth round's only
find was a comment saying a helper returns non-overlapping parts, so no action is counted twice.
The helper does. It is the *sender's* code, and an envelope B2 reads off the network is not one this
participant built. Twenty sentences on this branch named something and then described it wrongly,
and three of those were written by the commits that fixed earlier ones. Re-read the whole file a fix
lives in, not only the lines it changed.

**The container-backed test groups fail when run back to back, not only when run at the same time.**
Three failures in this session, all on tests the branch never touched, all green when the group ran
alone. One of them failed an assertion about the code rather than a container API, which is what
makes it dangerous. Run each Docker group in its own command, and never quote a count from a chained
run.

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

**Land these before B2:** #78 (check 4 still converts a store error, and a fifth site now inherits
that conversion), #80 (§11 and §19 point 11 contradict each other on discarded subviews), #84 (a
malformed tree can still contradict a verdict when it arrives first), #94 (`check_tree` accepts a
tree no participant can answer).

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
