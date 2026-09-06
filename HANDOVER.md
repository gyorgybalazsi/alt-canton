# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## What this session did

**It ran the spike, amended the design with what the spike measured, and merged PR #107.** The
3d design is settled. **The next step is `plan` for B2.**

- `5c831b4` — the spike. Throwaway, on branch `spike/3d-b2`, **deleted 2026-09-06**. It changed
  17 files and answered one question.
- `c786d59` — §19 amended with the spike's four findings, on `feature/3d-b2-design`.
- `ac0f63b` — PR #107 squashed to `main`. Two files, +586 and -176. The branch is deleted.

**The spike's one question was whether §19's fourteenth point compiles and runs end to end.** It
does. **Nothing in the spike contradicted the design.** It found four things the design did not
carry, and §19 now carries all four.

1. **The blast radius undercounted by two symbols.** `altcanton_participant::run::subscribe` has
   9 call sites and `SubmissionService::new` has 4. The design said "`subscribe`'s 28 sites" and
   meant `SequencerHandle::subscribe`, a different function.
2. **The map's flag collided.** Gyorgy chose `--party-map` in both binaries on 2026-09-06.
3. **The startup check §19.14 proposes already exists**, in `SyncConfig::parse`, since PR #70.
4. **`decompose` takes a `ContractIndex` and nothing in production builds one.** §19 gained a
   nineteenth point for it.

## Current measured state

Each number names the day it was taken and the command that produced it.

- **`main` is at `ac0f63b`, in sync with the remote, working tree clean.** `main` is the only
  local branch. From `git` on 2026-09-06.
- **No pull request is open. 30 issues are open.** From `gh` on 2026-09-06.
- **The 3d design is 2444 lines. §19 holds 19 points and §20 holds 10 open gaps.** Counted on
  2026-09-06.
- **591 tests in six groups: 483, 52, 18, 24, 6, 8. Carried from `010765a`, not re-measured.**
  **No test ran against `ac0f63b`.** The spike measured 489 and 52 for groups 1 and 2. That
  ran on the spike branch, whose six extra tests account for the 489. Re-run all six groups
  before merging anything that touches code.

## Open decisions

**None.** Gyorgy settled the one this session raised: the party map's flag is `--party-map` in
both binaries.

## What `plan` must carry into B2

B2 flips the protocol. These four come from the spike and would otherwise be rediscovered.

1. **The rename.** `altcanton-sync/src/config.rs` carries three `--parties` lines and
   `tests/config.rs` carries seven. Neither the justfile nor the demo passes the flag.
2. **The four call-site counts**, measured at `5a5837d`: `SequencerService::new` 8,
   `SubscribeRequest` literals 8, `run::subscribe` 9, `SubmissionService::new` 4.
3. **The submitter's `ContractIndex`.** Read each input contract through
   `Neo4jStore::resolve_contract`. Skip targets the transaction creates itself.
4. **The spike did not flip the wire**, so the two-phase apply path is unproven. `run.rs`'s apply
   loop still matches exactly one envelope and decodes it as a `Transaction`.

## Loose ends

None of these blocks `plan`.

- **Nine stale remote-tracking refs would prune.** `git remote prune origin` clears them.
  `origin/fix/3d-spec-stale-claims` still exists on GitHub; PR #77 merged it on 2026-09-04.
- **#105 is the largest open gap and it is older than this session.** A verdict broadcasts
  `CountedResponse` party names to every subscriber. §11's audit reads that field, so it cannot
  simply go. **#106 should follow #105, not precede it.**
- **`grounding.rs:185` names a party in a rejection that can reach a broadcast verdict.** Issue
  #74 carries it. The class needs a redaction design, not two format strings.
- **`LockRegistry::release` has no production caller.** Grep finds only tests. B2 wires it, and
  must not wire it solely to a verdict: §10 has trees that draw no verdict at all.
- **Issue #84 is open and re-scoped. Issue #96 has no owner.**
- **Six Neo4j containers were running at session end**, aged 33 hours and 7 days. They predate
  this session and were left alone.
- **This machine ran out of memory during long runs** on 2026-09-05 and 2026-09-06. Run heavy
  commands with nothing else in flight.

## What not to relearn

**A spike converged what three prose passes could not.** Two review rounds and three amendment
passes had run over §19's fourteenth point. The spike found four more defects in one session, and
every one was a fact about existing code rather than an error in reasoning. **When a design
invents a mechanism, stop reviewing prose and write a spike.**

**A spike answers one question and stops.** This one deliberately left the wire alone. Flipping it needs the two-phase
apply path, and that is B2's work. A spike that flipped it would have measured B2 rather than the
decision under test.

**Name the type, not just the method.** "`subscribe`'s 28 sites" was true of
`SequencerHandle::subscribe` and silent about `altcanton_participant::run::subscribe`. Two types
carried one method name, the count read one of them, and nothing errored. §19's seventeenth point
now writes the name in full and says why.

**`cargo build --workspace` does not build test targets.** Two of the four missed call sites lived
in tests and compiled only under `cargo check --all-targets`.

**Read what an equal number means before repeating it.** Two recipients received envelopes of
identical byte length. Comparing digests showed the payloads were byte-identical, and §6.5 says
that is correct: an informee of a view receives every subview below it. The size alone would have
supported either conclusion.

**`ContractIndex` fails open, and one guard is the whole defence.** Its `LedgerStore` arm answers
`Ok` with empty signatory and observer lists for an id it does not hold. A submitter that skipped
a missing row would build a view omitting that contract's stakeholders, and nothing downstream
would error.

**A squash merge makes the PR body `main`'s commit message.** PR #107's body still said "nothing
here is executed" after the spike had executed it. Correct a stale body before merging, not after.

**A docs-only PR merges with no `CHANGELOG` entry.** Measured over PRs #100, #77 and #101. The
`CHANGELOG` records behaviour, and a design amendment changes none.

**`$?` after a pipe reads the last command in it.** `cargo check ... | tail` reported 0 while
cargo had failed. Put `echo $?` straight after cargo, with nothing between.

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
