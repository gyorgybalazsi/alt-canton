# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs `## 1.`
to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It cleared the queue's first two items. No code changed.** The branch is
`feature/verdict-privacy-design`, two commits over `main` at `dfd4273`.

- **#83 and #89 are closed**, each with its verification re-measured against `main` first. A
  repo-wide ripgrep for `parse_parties` returns no match, and `demo_layer3.rs:477` spawns the
  mediator.
- `462f19b` — the #105 design, `docs/superpowers/specs/2026-09-08-altcanton-verdict-privacy-design.md`.
  The pilot took both decisions on 2026-09-08: address the verdict with one body per recipient, and
  gate a participant-authored reject detail on a new `Verdict.reject_view_hash`.
- `aa65b17` — a verification pass against the code, which found one false claim and five
  unsupported ones. See "What the verification found" below.

**The previous session** finished sub-project 3d and merged it: Tasks 8, 9 and 10 of the B2 plan
plus a code review's fixes, squashed to `main` at `dfd4273` over commits `4c8d3a5`, `81ecb8f`,
`71aea39`, `7581d93`, `3c5f0ab` and `25d33aa`.

## Current measured state

Each number names the day it was taken and the commit it was taken at.

- **`main` is `dfd4273`.** Its tree is byte-identical to the measured branch head `25d33aa`.
  Measured 2026-09-08. **Every number below therefore holds on `main` with no re-run.**
- **640 tests pass in six groups, and none fails.** The groups read 497, 83, 18, 28, 6 and 8.
  Measured at `3c5f0ab` on 2026-09-08. Each group ran as its own command. A `docker rm -f` ran
  between them.
- **No result line carries a non-zero filtered count.** That check catches a child test binary
  inflating the sum. Measured 2026-09-08 over all six logs.
- **`just lint` exits 0 at seven warning locations.** All seven pre-date this work.
  `cargo clippy -p altcanton-sync -- -D warnings` also exits 0. Measured 2026-09-08.
- **`just sabotage` reproduces its table byte-identical.** Nothing 3d added calls `create_args` or
  `exercise_args`. Measured 2026-09-08 by diffing the output.
- **The demo runs the protocol end to end.** All five transactions draw a verdict. Four approve and
  the fifth rejects at sequence 14. Bob never holds the `Private` contract. Measured at `81ecb8f`
  on 2026-09-07.
- **36 issues are open.** Measured 2026-09-08 with `gh issue list --state open`, after #83 and
  #89 were closed. The reading before they closed was 38.

## Open decisions

**One. The pilot reads the #105 spec, and nothing is built until he has.** That is the scope
skill's own gate, not a formality.

## The queue, set by the pilot on 2026-09-08

1. ~~**Close #83 and #89.**~~ Done 2026-09-08.
2. **Scope #105.** The spec is written, verified and committed. **It awaits the pilot's read.**
   Then `plan` turns it into tasks.
3. **Start the Solana layer.** Read the end-goal memory before scoping it.

## Where to start

**Read `docs/superpowers/specs/2026-09-08-altcanton-verdict-privacy-design.md`.** It closes #105's
design question. The mediator derives its recipients from the informee tree it already holds, gives
each one the counted entries for the views it received, and gates a reject detail on a new
`Verdict.reject_view_hash`.

**The issue names one leak and there are two.** `mediator.rs:330` copies a participant's reject
reason into the verdict verbatim, and `checks.rs:192` builds that reason as
`format!("declared {declared:?}, recomputed {computed:?}")` — a whole view's informee map, every
party and every role, broadcast to every subscriber. That is larger than `grounding.rs:185`, which
names one party and which #74 and #105 both pointed at.

## What the verification found

**Six findings, one of them false rather than merely unsupported.** Recorded because the pattern
repeats, not because the spec still carries them.

- **`Aggregator::start` has no `Topology`** (`mediator.rs:229`), so it could not run the lookup the
  design gave it. It gains one, and three call sites move — one is the `agg()` helper that 21 tests
  in `mediator_aggregation.rs` share.
- **Nothing argued that `recipients` covers every view the aggregation awaits.** `confirming` and
  `awaited` read `tree.views`; `recipients` walks down from `root_view_hashes`. They agree because
  check 3 rejects an orphan, check 2 gives a claimed view one parent, and a claim cycle would be a
  hash cycle. Nothing checks acyclicity and nothing needs to.
- **`optional bytes` had no precedent** in the four `.proto` files, so the generated shape was a
  guess. Measured by adding the field and building: prost 0.14 emits
  `Option<Vec<u8>>`. The probe was reverted.
- **`Topology::hosts` ignores its `_seq` argument** (`topology.rs:27`, issue #110), so "reads
  topology at the request's sequence" is a rule the code follows, not a behaviour it gets.
- **`Topology::parties_of` returns more than the transaction's informees**, so the agreement test
  must build its party set the way `request.rs:141` does.
- **`Role::Plain` appears in no test under `crates/altcanton-participant`.** One planned test needs
  a new fixture, not a new assertion.

**The self-review caught a seventh, before the verification ran.** The design's first draft selected
"the views a participant is an informee of". `collect_tops` (`spine.rs:92`) sends a maximal view
with its whole subtree, so a recipient holds subviews it is no informee of, and `audit_verdict`
check 2 quantifies over all of them. That draft would have rejected every transaction with
`verdict_evidence`.

## Loose ends

None of these blocks the queue above.

- **§11's tolerated-input warning has no test.** No example contract creates a contract and
  consumes it in one transaction. Issue #112 carries the reason.
- **`apply_sequenced` has no production caller.** Its 38 references in `pipeline.rs` pin helpers
  `apply_views` reuses. Issue #113 carries the decision to keep it.
- **A verdict for an unknown root logs at DEBUG only.** Issue #114 explains why raising the level
  would bury the case that matters.
- **A participant with no `--store-uri` starts and does nothing.** Issue #115 carries it.
- **`altcanton-view`'s `a_rejection_names_the_gate_that_fired` is flaky.** Nobody has established
  the cause. It passed in group 4 on 2026-09-08. Do not manufacture a fix for it.
- **Five test files now hold near-identical `start_participant` helpers.** The 3d B2 session added
  two of them. Issue #59 predates that work.

## What not to relearn

**macOS Gatekeeper scans every freshly linked test binary.** It stalls the binary in `dyld` on its
first execution. This is why runs here die at their timeout and look like hangs in different
crates.

Measured 2026-09-08 on one binary, same repo and same command:

| Host terminal | Listed in Developer Tools | First execution |
|---|---|---|
| Warp | no | 25.45 s, then 24.77 s |
| Terminal.app | yes | 0.03 s |
| Warp | yes, after restarting Warp | 0.00 s |

The second execution reads 0.00 s in every case. **The cure is to list the terminal application in
System Settings, under Privacy & Security, Developer Tools.** The exemption applies per application.
Warp is now listed, so this machine no longer pays it. The workspace holds 75 test targets, so a
full relink used to cost about 31 minutes of scanning alone.

**A prose test body can be unwritable, and the plan will not tell you.** Task 8 specified nine test
bodies as doc comments. One could not be written as specified. Check 2 quantifies over a superset of
check 3's pairs, so an omitted entry fails check 2 first. A test built on an omission passes and
pins the wrong check. The test alters an entry instead. Four of Task 7's seven had the same problem.
**Probe the fixture before writing a body against it.**

## The sabotage table

**`just sabotage` produces the table below. Re-run it whenever you add a test. Never edit a cell.**
Regenerated 2026-09-08. It is byte-identical to the table this work inherited.

| Sabotage | `altcanton-contract` | `altcanton-execution` | `altcanton-model` | `altcanton-participant` | `altcanton-proto` |
|---|---|---|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the template's leaves in `create_args` | 1 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the choice's leaves in `exercise_args` | 1 red: `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the choice's own name where `exercise_args` owes the template's | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the template's name where `exercise_args` owes its module | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |

**Four crates reach this table by a doc mention rather than a helper call.** `altcanton-model`'s
`fieldmap.rs` names `create_args` in rustdoc. `altcanton-participant`'s `tests/submission.rs` and
`altcanton-proto`'s `tests/participant_wire.rs` name `exercise_args` in comments. Their zeros are
honest, because the recipe measured them. The recipe's grep cannot tell a mention from a call.
`demo_layer3.rs` is the one real caller, and it is an example, so it never reaches this table.
