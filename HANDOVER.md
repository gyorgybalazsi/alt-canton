# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It planned the first third of the Solana design's branch three, and merged that plan.** No code
changed. `docs/superpowers/plans/2026-09-17-altcanton-solana-ordering-3-1-relay-and-submitter.md`
is on `main`, 4163 lines, four tasks.

**The pilot split branch three into three sub-branches**, on the session's recommendation:

- **3.1, this plan:** `relay.proto`, the relay service, the Solana submitter, the validator
  harness, and a sixth test group.
- **3.2:** the chain reader, `apply_stream`'s `Stream` bound, `last_signature` beside the
  watermark, `--poll-interval-ms`, `interleave`'s stop on `BeyondBroadcasts`, and an adversarial
  relay.
- **3.3:** every flag, both binaries' wiring, `initialize` only when the counter is absent,
  `just demo-layer3-up solana`, the end-to-end test, issue #84, and the design amendment.

**The pilot also chose the validator shape:** one `solana-test-validator` per test binary, shared
by its tests, each test isolated by a fresh relay key, because the counter's address derives from
that key.

**The plan was built from code, not from prose.** A spike built the whole branch in a clone of
`main`; three replays then executed the plan's own text, one commit per task. None of that code is
committed — the plan carries it.

**Six fresh-context lenses reviewed it over two rounds, and two of them executed all four tasks.**
Round one returned 36 findings, round two nine. No blockers, and every finding is repaired. The
three commits are the draft and the two repairs; `git log origin/main -1` holds all three messages.

**PR #148 merged as `bae351f`.** `git diff 13e5efa origin/main` is empty, so the squash carried the
reviewed tree exactly. 39 issues stayed open. The branch was deleted locally and on the remote on
the pilot's yes, so `main` is the only branch.

## Current measured state

Every number below was measured on 2026-09-17 or 2026-09-18, on this machine.

- **`origin/main` is at `bae351f`**, local `main` equals it, the checkout is clean, and `main` is
  the only branch. 39 issues open, and this handover's own PR is the only one open.
- **No code changed, so no suite group was rerun on `main`.** The last full reading stands at
  `9ea59af`: 740 in five groups.
- **What the plan predicts, measured in its replay** at the replay's `b9c55cc`: the workspace group
  reads **626 passed and 17 ignored**, a sixth validator group reads **12**, and the total is
  **792**. Per task: 11 wire, 20 relay service, 8 offline, 23 program (22 plus one), 5 validator,
  then seven red and 12 green.
- **`just lint` stays at the seven known warning locations** after every task of the replay, and
  `cargo check --workspace --all-targets` exits 0 with no warning.
- **`solana-client = "=4.2.2"` resolves against this lockfile.** It adds 145 packages and moves
  none; `tokio` 1.52.3, `tonic` 0.14.6 and `prost` 0.14.4 stay. The guests' build graph is
  identical before and after, 28 packages each way, so no `.wasm` fixture can move.
- **The chain's own numbers, against a local validator at `--ticks-per-slot 8`:** a slot takes
  about 73 ms, finalized trails processed by about 30 slots, one submit takes 2.42 s to 2.74 s from
  call to finalized sequence, and a send that never reaches the cluster expires after 11.0 s to
  12.3 s. **The design's 50 ms slot and 1.6 s finality are arithmetic, and both are wrong.**
- **Sequence 0 comes back as 8 bytes of return data.** The RPC does not trim it.
- **The active Solana install is Agave 4.2.2**, and the validator group refuses any other version.

## Open decisions

- **Twenty-five of the plan's twenty-seven decisions are the author's and unreviewed.** Each names
  its alternative. The three that change the trust story are 3 (`Store` accepts only a member's
  signed request), 14 (the submitter checks the relay's root and receipt before paying a fee) and
  19 (a failure ends the wait only at finalized).
- **The general `cargo update` stays open.** A dry run on 2026-09-14 reported "Locking 137
  packages". Four of them are in the guests' build graph, so it can move the `.wasm` fixtures, and
  it needs the full suite.

## Loose ends

None of these blocks a merge.

- **The next step is executing plan 3.1 in a fresh session**, in the canonical checkout, on
  `feature/relay-and-submitter` branched from `bae351f`. The plan's own constraints say how.
- **The plan hands four measurements and three obligations onward.** 3.2 owns the fetch-timeout
  measurement, `interleave`'s stop, a counter-account reader and the reader's poll interval; 3.3
  owns the finality-timeout flag, issue #84 and the design amendment.
- **Five design sentences are now false**, and the plan lists each one for 3.3's amendment: the
  50 ms slot, the 1.6 s finality, `Store`'s unauthenticated shape, the two-call `Fetch`, and the
  idempotent retry.
- **Six sabotage rows in the plan leave every test green**, each a named accept: the relay's four
  crash-consistency steps, its blocking-pool move, and the finalized-only failure gate, which one
  local validator cannot exercise because it produces no fork.
- **`altcanton-chain` will gain 145 packages when Task 3 lands.** Nothing in this session's diff
  touches `Cargo.lock`.
- **The demo has not run under rustc 1.98.1.**
- **`demo_layer3.rs` drops the result of `mediator::run`.** A verdict fails only after the
  sequencer task stops, so the demo loses nothing today.

## What not to relearn

**A sabotage restore reads the index, so it reverts an uncommitted repair.** The runner restores
each sabotaged file with `git checkout -- <file>`. Two repairs written but not committed sat in
files a later row sabotaged, and both vanished silently; one test then measured a guard that was no
longer there. Commit or stage every repair before running a single row, and read
`git status --short` after a run. The plans already tell the implementer this; it holds for the
plan's author too.

**A validator's own log is not the log a shell captures.** Under `--quiet` the validator writes to
`<ledger>/validator.log` — 1.2 MB against the captured file's 108 bytes, measured — and `--quiet`
with `--log` is rejected outright. A harness that tails the wrong one reports a start failure with
no cause.

**`kill -0 <pid>` succeeds on a zombie.** A watchdog that polls it waits until the dead process is
reaped, which kept a validator alive for over 60 s after a Ctrl-C, twice. Reading `ps -o state=`
ends the wait at once: cleanup then took 1.1 s after a normal exit, 0.1 s after `kill -9` and 0.6 s
after a Ctrl-C.

**A "your number is unsupported" finding is worth measuring, not rewording.** Both defects above
came out of one minor lens finding about a timing claim. The instinct to widen the range in the
text would have kept both.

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
