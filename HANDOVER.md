# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## What this session did

**It wrote no code.** It merged one pull request, scoped PR B2 against the 3d design, and amended
that design over three passes. **B2 is scoped and not planned.**

The branch is `feature/3d-b2-design`, cut from `main` at `5a5837d`. Eight commits, measured
2026-09-06.

- `65335b4` — the handover for the first amendment.
- `079f254` — the first amendment. **Superseded. Do not read it as current.**
- `b045b31` — the rewrite, after a review found fourteen defects in `079f254`.
- `7b11f49` — the second-round fixes, after a review of the rewrite found two broken mechanisms.
- `83e1172` — the handover for the rewrite.
- `7f9911c` — the two conceded gaps gain their issue numbers.
- `97f160a`, `aa080fa` — the handover records those two issues.

Before the branch, `5a5837d` merged PR #104 to `main`, closing issue #78.

**§19 of the 3d design gains four points**, numbered 14 to 17. Gyorgy decided each one on
2026-09-06.

- **14 — the participant reads the party map from its own configuration** and declares its hosted
  parties when it subscribes. The synchronizer refuses a declaration that disagrees with its own
  map. A `Topology` RPC returning the map was designed and refused twice over: it hands the whole
  map to any caller, and it makes a participant trust the synchronizer for routing.
- **15 — the verdict audit is partial**, with a named accept and a test that proves it is an
  accept.
- **16 — the word is "drop", not "reap".**
- **17 — withdrawn.** It made the mediator undroppable and stopped the synchronizer on a failed
  delivery to it. §10 already accepts that fault.

**Nine other defects are fixed**, five of them older than this session. §7.2 kept a full-audit
claim point 15 withdrew. §11 and §18.1 said "eight checks" where §9 has nine. §3A said none of the
eight had a caller. §16's reason-code tally read fifteen against a sixteen-row table. §15's third
criterion denied the divulgence §6.5 requires. §10 claimed an early reject saves interpretation
work. §16 asserted a rejected view keeps its subviews, against §11's fold.

**Two issues were filed**: #105 and #106.

## Current measured state

Each number names the day it was taken and the command that produced it.

- **`main` is at `5a5837d`. The branch is `feature/3d-b2-design` at `aa080fa`, eight commits
  ahead, in sync with the remote.** Measured with `git` on 2026-09-06.
- **No pull request is open. 34 issues are open.** Both from `gh` on 2026-09-06.
- **The 3d design is 2315 lines, and this session changed 366 and removed 44.** §19 holds 17
  points and §20 holds six open gaps. Measured 2026-09-06.
- **591 tests in six groups: 483, 52, 18, 24, 6, 8. Carried from `010765a`, not re-measured.**
  This session changed two Markdown files and ran no tests. **Re-run all six groups before merging
  anything that touches code.**
- Blast-radius counts in §19's point 14 come from `grep -rn` over `crates/*/src`, `crates/*/tests`
  and `crates/*/examples` on 2026-09-06: `SequencerService::new` 8 sites,
  `SequencerHandle::spawn` 22, `SequencerHandle::subscribe` 28, `SubscribeRequest` literals 8.

## Open decisions

**None.** Gyorgy delegated the three that were open on 2026-09-06, and all three are settled.

1. **The pull request is open.** See "What this session did".
2. **A spike comes before `plan`.** Decided 2026-09-06. Both review rounds found their decisive
   defects in the code rather than the prose, and §19's points 14 and 17 were each rewritten once
   after a code fact contradicted them. The spike's scope is below.
3. **`validate_envelope` answers for no view when its store fails.** §19's eighteenth point
   carries it, and it records what the code already does.

## The spike, before `plan`

**One question: does §19's fourteenth point compile and run end to end?** It is throwaway code, and
keeping any of it is a new request that gets its own classification.

Three things to find out, in this order.

1. **`SubscribeRequest` gains `parties`, and `SequencerService` checks it.** The service needs a
   participant-to-parties accessor that `Topology` does not have today. Write it, and see what the
   eight `SequencerService::new` sites and the eight `SubscribeRequest` literals actually cost.
2. **The submitter addresses a real envelope.** `decompose`, then `informee_tree` to the mediator,
   then one `envelope_for` per recipient participant. All four functions exist and none has a
   production caller. This is where a shape mismatch would show.
3. **The demo starts.** It has no party map and no mediator today. Both are §14's items, and the
   first B2 run refuses every subscription without them.

**Stop at the first answer that contradicts the design**, and amend §19 rather than working around
it. That is the whole reason for spiking instead of planning.

## Loose ends

None of these blocks B2.

- **`backup/pre-reword-104` still exists locally.** PR #104 merged, so the branch it proved is
  spent. Delete it.
- **#105 is the largest open gap and it is older than this session.** A verdict broadcasts
  `CountedResponse` party names to every subscriber, so everyone learns which parties confirmed
  which views of every transaction. §11's audit reads that field, so it cannot simply go. The
  issue carries three candidate fixes and picks none.
- **#106 should follow #105, not precede it.** If the verdict stops broadcasting, the cost of
  adding per-view counts changes.
- **`grounding.rs:185` names a party in a rejection that can reach a broadcast verdict.** Issue
  #74 carries it. The class needs a redaction design rather than two format strings.
- **`LockRegistry::release` has no production caller.** Grep finds only tests. B2 wires it.
- **Issue #84 is open and re-scoped. Issue #96 has no owner.**
- **This machine ran out of memory during long runs** on 2026-09-05 and 2026-09-06. The tree
  survived every kill. Run heavy commands with nothing else in flight.

## What not to relearn

**A designed mechanism converges in code, not in prose.** Three passes over one amendment produced
19 findings and then 19 more. Both rounds' decisive defects were facts about the code, not errors
in reasoning. `SequencerHandle::spawn` detaches the actor with a bare `tokio::spawn` and drops the
join handle, and `main` awaits `Server::serve` alone — so "stop the synchronizer" stopped nothing.
`--parties` is optional and defaults to empty, so a rule refusing unknown identifiers silently
retired 3a's transport-only mode. `Aggregator` truncates `counted` at the first rejection, so an
audit check written unconditionally fires on every honest reject.

**The rule that follows: two prose rounds is the limit.** If a second round still returns
mechanism-level defects rather than wording, write a spike.

**A subagent's verdict is reliable; its volunteered reasoning is not.** One agent argued that the
duplicate-request rejection kills the honest transaction. `Aggregator::on_response` guards on an
`answered` set and the apply loop is serial in sequence order, so it does not. Open the struct
before accepting the argument.

**Four of six agent reports truncated.** Every verdict line survived, because each agent was told
to open with one. Order findings worst-first, ask once for the tail by name, then `TaskStop`.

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
