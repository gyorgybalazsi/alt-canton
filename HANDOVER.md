# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where this stands right now — 2026-09-06

**`main` is at `5a5837d`. No pull request is open. 34 issues are open.** Both counts come from
`gh` on 2026-09-06. **PR #104 merged and closed #78, so nothing is owed before B2.** #105 and #106
were filed by this session and are the design's two conceded gaps.

**This session wrote no code.** It merged #104, scoped B2 against the 3d design, and amended that
design over three passes. **B2 is scoped and not planned.**

## What this session did

The branch is `feature/3d-b2-design`, cut from `main` at `5a5837d`. Four commits.

- `65335b4` — the handover for the first amendment.
- `079f254` — the first amendment. **Superseded; do not read it as current.**
- `b045b31` — the rewrite, after a review found fourteen defects in `079f254`.
- `7b11f49` — the second-round fixes, after a review of the rewrite found two broken mechanisms.

## The three passes, and why there were three

**Pass 1, a verification pass over the design against the code.** It found two load-bearing
claims the code did not support. The participant could not address an envelope: §8 asked it to
and §13 gave the map to the synchronizer alone. And §11 promised the recipient recomputes §10's
rule over every view, when every view it does not hold arrives as a hash. **The second is the
grounding defect again** — a sentence that reads true until you open the struct it names.

**Pass 2, three agents on the amendment: nineteen findings, fourteen in the amendment itself.**
The mechanism did not work. The check sat where the mediator never passes; the data it needed did
not exist; it admitted strangers; the `Topology` RPC was the topology oracle §10 rations; and it
broke the demo. The design file was restored from `main` and rewritten rather than patched.

**Pass 3, the same three lenses on the rewrite: nineteen more.** Two mechanisms still did not
work, and both failed on a fact from the code rather than from the prose.

**Both reviews found their sharpest defects in the code.** A detached `tokio::spawn`, an optional
flag, a `counted` list §10 truncates. **The next round should be a spike, not a fourth read.**

## What the design now says

**§19 gains four points. The pilot took every decision on 2026-09-06.**

1. **Point 14 — the participant reads the party map from its own configuration** and declares its
   hosted parties at subscribe; the synchronizer refuses a declaration that disagrees with its own
   map, or a subset. **A `Topology` RPC was designed and refused**: it hands the whole map to any
   caller, and it makes a participant trust the synchronizer for confidentiality routing.
   **Accepted: only the declaring participant's own row is checked**, while addressing reads every
   other row. Neither mechanism closes that, and the topology ledger is what will.
2. **Point 15 — the verdict audit is partial**, with a named accept and a test that proves it is
   an accept. All three checks apply to an approve verdict and only the first to a reject, because
   §10 truncates `counted` at the first rejection.
3. **Point 16 — "drop", not "reap".** A comment pass over `sequencer.rs`, `run.rs` and
   `sequencer_events.rs`.
4. **Point 17 — withdrawn.** It made the mediator undroppable and stopped the synchronizer on a
   failed delivery. **"Stop the synchronizer" stopped nothing:** `SequencerHandle::spawn` detaches
   the actor and `main` awaits `Server::serve` alone, so the process never exits. §10 already
   accepts that fault. The three refusals behind it are kept so nobody re-proposes them.

**Nine other defects are fixed**, five of them pre-existing: §7.2's stale full-audit claim, §11
and §18.1 saying "eight checks" where §9 has nine, §3A's "none of the eight has a caller", §16's
reason-code tally, §15's criterion 3, §10's interpretation-work non-sequitur, and §16's subview
line contradicting §11's fold.

**§20 carries six open gaps.** The largest is pre-existing: **a verdict broadcasts
`CountedResponse` party names to every subscriber**, so everyone learns which parties confirmed
which views of every transaction. §11's audit reads that field, so it cannot simply go. **Issue
#105 tracks it**, with three candidate fixes and why none is a one-line change. **#106 tracks**
point 15's deferred per-view counts, and says it should follow #105 rather than precede it.

## Current measured state

- **591 tests in six groups: 483, 52, 18, 24, 6, 8.** **Carried from `010765a`, not re-measured
  here.** This session changed two Markdown files and ran no tests.
- **The tree is clean and the branch is four commits ahead of `main`**, on 2026-09-06.
- Counts in §19's point 14 were measured on 2026-09-06 with `grep -rn` over `crates/*/src`,
  `crates/*/tests` and `crates/*/examples`: `SequencerService::new` 8 sites,
  `SequencerHandle::spawn` 22, `SequencerHandle::subscribe` 28, `SubscribeRequest` literals 8.

## Open decisions

**Three. Gyorgy owns all three.**

1. **Open the PR for `feature/3d-b2-design`?** Four commits, design only.
2. **Spike or plan next?** The design recommends a spike, because both review rounds found their
   real defects in the code.

## Loose ends

None of these blocks B2.

- **`backup/pre-reword-104` can be deleted.** #104 merged.
- **`grounding.rs:185` names a party in a rejection that can reach a broadcast verdict.** Issue
  #74 carries it.
- **`LockRegistry::release` still has no production caller** — grep finds only tests. B2 wires it.
- **Issue #84 is open and re-scoped.** #96 has no owner.
- **`validate_envelope` discards verdicts already computed for earlier tops** when a later top
  hits a store error. §19.8 asks for that, no production caller exists, and **B2 should decide
  deliberately**. None of the three passes settled it.
- **This machine ran out of memory during long runs** on 2026-09-05 and 2026-09-06. Run heavy
  commands with nothing else in flight.

## What is next

**PR B2 flips the protocol and measures it.** The submitter that builds the request, the
reason-code mapping for `InclusionError` and `SeedError`, addressed per-recipient delivery, the
two-phase apply path, the demo's verdict narration, and §19's points 14 to 17. **Issue #74 stays
open until B2 measures that the plaintext broadcast stopped.**

**A spike comes before the plan**, on the evidence of this session.

**Open issues carry the rest:** #16, #30, #37, #38, #39, #41, #47, #50, #54, #55, #58, #59, #61, #62, #63, #68, #71, #74, #79, #81, #83, #84, #86, #87, #88, #89, #90, #91, #92, #93, #95, #96, #105, #106.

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
