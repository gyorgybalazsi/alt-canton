# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where this stands right now — 2026-09-06

**`main` is at `5a5837d`. No pull request is open. 32 issues are open.** Both counts come from
`gh` on 2026-09-06. **PR #104 merged, so nothing is owed before B2**, and #78 closed with it —
which is why the count fell from 33.

**This session wrote no code.** It merged #104, then ran a verification pass over the 3d design's
B2 half against the code, and amended the design with what the pass found.

## What this session did

The branch is `feature/3d-b2-design`, cut from `main` at `5a5837d`.

- Committed the last session's `HANDOVER.md` rewrite onto #104, where this repo's convention puts
  it, and merged #104 with `--squash --delete-branch`.
- Ran the `scope` skill's verification pass over §7, §8, §11, §13, §14, §15 and §16.
- `079f254` — the design amendment. §19 gains points 14 to 17; §7.1, §11, §13, §14 and §16 change
  with them.

**B2 is scoped and not planned.** The next step is the `plan` skill against the amended design.

## What the verification pass found

**Two load-bearing claims the code does not support.**

- **The participant could not address an envelope.** §8's fourth step has the submitter build one
  envelope per recipient participant. `ParticipantConfig` carries its own hosted parties alone,
  and §13 gave the map to the synchronizer, so the two sections contradicted each other. This was
  a blocker for B2's first task.
- **§11 promised an audit the recipient cannot perform.** It said the participant recomputes
  §10's rule over the counted responses. That rule quantifies over every view, and a recipient
  holds informee data only for views it is an informee of. Every other view arrives as a hash.
  **This is the same shape as the grounding defect** that fifteen prose review rounds missed and
  one reading of a struct found.

**Three smaller finds.** The demo runs no mediator, so §14's "narration gains a verdict" has
nothing to run. The demo's fifth transaction is rejected by Layer 1 at apply time today, and its
narration says so; under B2 check 4 rejects it at confirmation time. And §15's second criterion
needs two concurrent requests, which the demo's five sequential transactions never produce.

**Five citations checked out**, so the pass was not one-sided: `commit.rs:92`, `pipeline.rs:220`,
`consistency.rs:23`, `projection.rs:45` and `config.rs:53` all land. `LockRegistry`'s API is
sufficient for the two-phase loop, and `envelope_for`, `informee_tree` and the confirmation codec
all exist with no production caller, exactly as §16 says.

**One claim of my own was wrong, and the correction is in the design.** I first blamed a lock leak
on the mediator's repeated-root arm. `LockRegistry::take` rejects a duplicate root before taking
anything, so that arm cannot leak. The real path is a tree that never reaches the mediator.

## The four decisions the pilot took on 2026-09-06

They are §19's points 14 to 17. Each carries its own refusals in the design.

1. **The participant declares its parties when it subscribes**, and reads the map and the
   mediator's identifier from a new unary `Topology` call. The declaration rides on `Subscribe`
   because it must fail closed at delivery; the map does not, because changing `Subscribe`'s
   stream type would touch every consumer.
2. **The verdict audit is partial**, and the gap is a named accept with a test that proves it is
   an accept. Per-view expected counts in the verdict are deferred and **owe an issue**.
3. **"Drop", not "reap".** A comment pass over `sequencer.rs`, `run.rs` and `sequencer_events.rs`.
4. **The mediator is never dropped**, and a failed delivery to it stops the synchronizer.

**The topology ledger stays deferred**, and the pilot confirmed the end goal is to replicate
Canton Network's. Delivery is live-only, so sequenced topology events would never reach a
participant that subscribed after they were ordered.

## Current measured state

- **591 tests in six groups: 483, 52, 18, 24, 6, 8.** **Carried from `010765a`, not re-measured
  here.** This session changed one Markdown file and ran no tests. Re-run all six at the branch
  tip before merging anything that touches code.
- **The tree is clean and the branch is one commit ahead of `main`**, on 2026-09-06.
- Counts in §19's point 14 were measured on 2026-09-06 with `grep -rn` over `crates/*/src`,
  `crates/*/tests` and `crates/*/examples`: `SequencerHandle::spawn` 22 sites, of which 2 sit
  outside tests; `SequencerHandle::subscribe` 28; `SequencerService::new` 8; subscribes naming the
  mediator 7.

## Open decisions

**Two. Gyorgy owns both.**

1. **Run `plan` against the amended design?** That is the next step, and nothing blocks it.
2. **File the issue point 15 owes**, for per-view expected counts in the verdict.

## Loose ends

None of these blocks B2.

- **`backup/pre-reword-104` can be deleted.** #104 has merged, so the branch it proved has served
  its purpose.
- **`grounding.rs:185` names a party in a rejection that can reach a broadcast verdict.** #99 fixed
  the mediator's own details and left this one, because the class needs a redaction design rather
  than two format strings. **Issue #74 carries it.**
- **`LockRegistry::release` still has no production caller** — grep finds only tests. B2 wires it.
  §19's seventeenth point removes the reason the handover previously gave for not keying release
  on a verdict.
- **Issue #84 is open and re-scoped.** §10 records why it is unreachable under total sequencer
  order.
- **Issue #96 has no owner.**
- **`validate_envelope` discards verdicts already computed for earlier tops** when a later top hits
  a store error. §19.8 asks for exactly that, and no production caller exists yet. **B2 should
  decide deliberately** whether the mediator sees nothing or sees the earlier tops' answers. The
  verification pass did not settle this one.
- **This machine ran out of memory during long runs** on 2026-09-05 and 2026-09-06. The tree
  survived every kill. Run heavy commands with nothing else in flight.

## What is next

**PR B2 flips the protocol and measures it.** It carries the submitter that builds the request,
the reason-code mapping for `InclusionError` and `SeedError`, addressed per-recipient delivery,
the two-phase apply path, the demo's verdict narration, and now §19's points 14 to 17. **Issue #74
stays open until B2 measures that the plaintext broadcast stopped**, because #56's complaint was
that the guarantee was asserted rather than measured.

**Run `plan` first.** The design is amended and unplanned.

**Open issues carry the rest:** #16, #30, #37, #38, #39, #41, #47, #50, #54, #55, #58, #59, #61,
#62, #63, #68, #71, #74, #79, #81, #83, #84, #86, #87, #88, #89, #90, #91, #92, #93, #95, #96.

## What not to relearn

**A `--fix` review pass writes new prose, and nothing checks it.** Round one replaced a false doc
claim with a different false claim. Round two caught it. **Always run a plain review after a
`--fix` review**, and read the sentences the fix pass wrote rather than only the code it changed.

**Measure which check a test reaches; do not reason it out.** A recording `LedgerStore` plus
`std::backtrace::Backtrace::force_capture()` at each read gives the order and the caller in about
five minutes. Over `a_two_view_envelope()` the five reads are `5#0`, `6#0`, `6#0`, `5#0`, `6#0`:
reads 1 and 2 are per-view check 4, one per top; read 3 is check 8, which reads once because only
the second top's lookup reaches the store; reads 4 and 5 are the envelope-wide consistency check.

**A test whose every assertion is a passing call pins nothing.** #98 shipped
`a_hosted_confirming_party_passes_at_the_requests_own_sequence` asserting two `Ok`s. Both hold for
a check that reads no topology at all. Ask what edit makes a test red before writing it.

**Widening a `Result` leaves call sites that still compile and read the wrong layer.** #104 changed
`Result<T, E1>` to `Result<Result<T, E1>, E2>`. Every call site failed to compile and named itself
— except `altcanton-view/pipeline.rs`, where `if let Err(r)` then bound the `StoreError` and never
read the rejection. **Every inconsistent transaction would have applied.** Separately, `.is_ok()`
on the outer `Result` is vacuously true for a store that cannot fail, and 37 assertions needed
unwrapping. **Reading found none of the misses**, across two review rounds. Sabotage found them.

**A "second caller" is only a constraint if its arguments reach the changed line.** #78 sat open
across two PRs because `altcanton-ledger::validate_and_commit` calls the same Layer 1 code. It
passes a `SnapshotStore`, whose `contract_info` never returns `Err`.

**A compound command reports its last command's exit code, not cargo's.** Put
`echo "CARGO_EXIT=$?"` immediately after cargo and nothing after it.

**Nothing may edit the shared checkout while you measure.** Copy the file to the scratchpad first,
restore with `cp`, and verify with `shasum`. **Never `git checkout --`** when the tree holds
uncommitted work. This session instrumented `confirm.rs` twice and restored it byte-identically
both times.

## Not in this repository, but it changed how pushes work here

**Nanoclaw's git hooks no longer run in this repo, as of 2026-09-06.** `~/.gitconfig` set
`core.hooksPath` globally, so a company `pre-push` wrapper ran in every private repo on this
machine. It had displaced alt-canton's own main-push guard and discarded its exit code, so the
guard printed its refusal and exited 0 from 2026-09-04.

The hooks are now split by owner. `~/.config/git/hooks-personal` is the default and holds the
alt-canton guard. Nanoclaw's chain stays in `~/.config/git/hooks`, reached only through
`[includeIf "gitdir:~/nanoclaw-work/"]`. Measured after the change, feeding one ref-update line on
stdin from inside alt-canton: `refs/heads/main` exits **1**, `refs/heads/fix/x` exits **0**, and
`git push --dry-run` prints no warnings.

**GitHub still protects nothing here**, because the repo is private on a free plan. This hook is
the only gate.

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
