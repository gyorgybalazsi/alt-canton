# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It executed plan 3.1, the relay and the Solana submitter, and merged it.** Eight commits on
`feature/relay-and-submitter`, branched from `main` at `3b549df`: four tasks, then four repairs
from two review passes.

- `12dbaad` Task 1 — `relay.proto`, `altcanton_chain::relay`, `MemberKeys`, the two signing
  prefixes, the receipt, and the wire conversions. 11 tests.
- `479d8db` Task 2 — `altcanton_sync::RelayService`: `Store` writes the batch through a
  per-write temporary file and only then signs the receipt; `Fetch` returns a member's own leaf
  and the broadcast leaf. 20 tests.
- `0bf45e5` Task 3 — `altcanton_chain::solana`: `SolanaOrderer`, `initialize`,
  `sequence_from_return_data`, the `solana-test-validator` harness, and the sixth test group.
  8 offline tests, 1 new program test, 5 validator tests.
- `26e1a7d` Task 4 — the fault paths: a lying relay, a lost send, a lost read, expiry, and a
  failure after preflight. The validator group reaches 12.
- `e3e0d1a` the repair pass — four findings `/code-review high` raised, listed below.
- `cc24fde` the lens over the repair — two wrong counts and one unpinned consequence.
- `330af2f` the damaged-batch assertion names the root, not just the phrase.
- `1836712` the fetch error names the member list, because a membership change reads as corruption
  otherwise.

**Every code block in the plan was transcribed byte-for-byte.** A checker compared each written
file against the plan's own fenced block; all ten came back identical.

**Every sabotage row ran, and every reading matched.** The plan's 52 rows — 10 wire, 24 relay
service, 10 submitter at Task 3, 8 at Task 4 — plus two the repairs added: W11 over the map's
insert and R25 over the dedup path's sync. **54 distinct rows, 46 red and 8 green**, and each of
the 8 is a named accept. 68 runs in all, because each repair re-measured the rows whose code it
touched; W3 reddens three tests now and W11 five.

**Counted from the logs, not from memory, and the first count was wrong.** Three summaries in this
session said "six rows leave every test green". The real figure is **eight**: R4, R5, R6, R14, R23,
R24, S14 and R25. The plan's accept text enumerates the first seven, which is where the six came
from — it says "four crash-consistency steps" because it folds R6 and R14 into "dropping either
`sync_all`". **Also discard one row run:** the first W11 attempt replaced a line with an equivalent
line, a no-op that came back green and proved nothing. It was re-run properly and reddens five
tests.

## Current measured state

Measured on 2026-09-18, on this machine. The six-group reading was taken at `330af2f`; the commit
after it changes one error-message string, whose only assertion is in the relay-service group,
rerun at the head and green at 20.

- **Six groups, run one at a time, all exit 0:** 628 + 102 + 18 + 28 + 6 + 12 = **794**. The plan
  predicted 792; the two repair commits add two wire tests. The workspace group also reports 17
  ignored. `docker ps` was empty
  before and after each Docker group, and `pgrep -fl solana-test-validator` printed nothing after
  the sixth.
- **The child-binary check is clean in every group.** `grep 'test result' | grep -v '; 0 filtered
  out;'` prints nothing for all six logs.
- **`cargo check --workspace --all-targets` exits 0 with zero `warning` lines.**
- **`just lint` exits 0 at the seven known warning locations**, unchanged.
- **The `.wasm` and `.so` fixtures are untouched.** `git diff --stat main -- <both fixture
  directories>` prints nothing.
- **No commit message carries an issue reference**, so no closing keyword can bind. The Task 4
  subject opens with "Resolve", which closes nothing without a `#N`.
- **`Cargo.lock` grew by 2083 lines**, the 145 packages `solana-client = "=4.2.2"` adds.
- **This run's own chain numbers:** one submit took 2.685 s and 2.722 s from call to finalized
  sequence, three in a row took 7.680 s and 7.900 s, and a send that never reached the cluster
  expired after 12.318 s.

## What the code review found, and what the repair did

**`/code-review high` over `main...feature/relay-and-submitter` returned seven findings**, two
medium and five low, one of the five a scope trade-off rather than a defect. It verified with its
own `cargo check` and three test targets, and it did not start a validator.

**Four are repaired in `e3e0d1a`:**

1. **`persist`'s dedup path returned without syncing the directory.** A second store of one root,
   arriving after the first renamed its file and before that first store reached its own sync,
   signed a receipt for a batch a crash could still lose — the one invariant the module exists to
   hold. Both paths now go through a `sync_dir` helper. No test can pin it, so it joins the
   crash-consistency accepts, and its row (R25) is green by design.
2. **`MemberKeys::new` blamed a shared key for a duplicate id.** One pair given twice reported
   "gives &lt;key&gt; to both p1 and p1" — measured with a throwaway probe test. The duplicate-id check
   now runs first, and `the_map_refuses_one_pair_given_twice_as_a_duplicate_id` holds the case.
3. **`a_batch_damaged_on_disk_is_not_served` asserted only `Code::Internal`**, which all three
   internal branches of `fetch` return. It now names the branch it exists for.
4. **The `declare_id!` paragraph in `program.rs` documented the wrong test.** The plan's insertion
   anchor put the new test between that comment and the test it describes.

**Three were trade-offs, and the pilot said "go with your recommendations". All three are now
disposed of:**

- **A member-list change makes every stored batch unfetchable.** `1836712` improved the message to
  name the member list as the likeliest cause; the `Internal` status stays, per decision 27. The
  durable fix is the batch file carrying its own member list, which changes `relay.proto`, so it is
  **issue #151** rather than a change here.
- **A lost send costs a full expiry window**, 12.3 s measured. **Left as built, deliberately.**
  Re-sending the identical signed transaction is idempotent at the cluster, but a naive retry runs
  preflight again, and preflight failing with "already processed" would be mapped to `Failed` — a
  failure reported for an order that took a sequence, which decisions 19 and 20 exist to prevent. A
  correct retry needs `skip_preflight` on later attempts and its own red-first tests: **issue
  #152.**
- **The solana crates stay in `[dependencies]`.** Branch 3.3 has the synchronizer call `initialize`
  and the participant use `SolanaOrderer`, so both crates become real users and a feature gate added
  now would be removed then. Gating `pub mod solana` would also drop `solana.rs` out of
  `cargo check --workspace --all-targets`, which is the same hazard that made the plan reject a
  feature for the validator tests.

**The three trust decisions stand as built**, and the pull request records why. Decision 3, `Store`
accepting only a member's signed request, closes two openings the design left and costs nothing
while the design is being amended anyway. Decision 14, the submitter checking the relay's root and
receipt before paying a fee, duplicates an on-chain check but cannot drift silently, because
`the_submitters_instructions_are_the_bytes_these_tests_send` pins the bytes. Decision 19, a failure
ending the wait only at finalized, is the one no test can settle — one local validator never forks —
and it stands because the two errors are not symmetric: waiting costs latency, while reporting early
would report a failure for a transaction every other node applies.

**A lens then read the repair itself, and found four things: no blockers, and the repair sound.**
Two were my own counts, and both are now fixed in `cc24fde`:

- **The comment beside the new assertion said `Fetch` answers `Internal` at three branches.** It
  answers at **five**: two on the read, three below it. The source comment three lines above scopes
  itself to "everything below" the read; the test comment dropped that scoping and the commit
  message said "of Fetch", which is false. Measured with `awk` over the function.
- **The dedup path's sync is a fifth crash-consistency step**, and the plan's accept enumerates
  four by sabotage row (R4, R5, R6/R14, R24). The code comment now says no test pins it, beside the
  reason it exists. The plan and `HANDOVER.md` still say four, and this branch touches neither.

The other two were informational, and one earned a test:

- **The duplicate-id check winning over the shared-key search is global**, not limited to the
  self-blame case: `[("p1", k1), ("p2", k2), ("p1", k2)]` used to report `DuplicateKey` and now
  reports `DuplicateId`. Both inputs are refused either way, so the accepted set is unchanged — the
  refusal predicate is `empty ∨ id present ∨ key present` before and after. Nothing pinned which
  message that input gets, and `a_repeated_id_is_reported_even_when_it_also_shares_a_key` now does.
- **`"hashes to"` was unique in practice, not structurally — and `330af2f` closes that.**
  `BatchError::UnknownRecipient` carries a recipient string read off the batch file, so the
  "no longer forms a batch" branch can quote arbitrary caller text, that phrase included. It is
  unreachable in the test, which stores both batches itself through one member map, so no recipient
  in either is a stranger. The assertion now names the other batch's root, which pins the branch
  whatever a future fixture stores and pins that the file served was the copied batch. Both
  neighbouring rows still discriminate: the root-check row reddens only this test, and the
  batch-check row only its own.

**It also cleared things worth recording.** `resolve`'s expiry race is closed only because the
block height is read at finalized: `finalized > last_valid` implies every block at or below
`last_valid` is rooted, so a transaction that landed was already in the earlier status read. A
confirmed or processed height there would make `Expired` reachable for an order that took a
sequence. Separately, `super::sequencer::Envelope` in the generated `altcanton.relay.rs` resolves
only because `lib.rs` names that module `sequencer`; renaming it breaks the build.

## Two defects in the plan's text, both cosmetic

Neither changes the code or the tests. Both are wrong "Red:" lines in sabotage rows.

1. **R24's "Red:" line names a test R24 cannot touch.** It names
   `solana_orderer_offline.rs — a_relay_that_never_answers_is_unresolved_before_any_transaction_exists`.
   Measured, R24 leaves every test green, which the plan's own accepted-gaps section states: the
   one write-failure test fails at `File::create`, before a temporary file exists.
2. **S18's "Red:" line names the same test.** Measured, S18 reddens
   `solana_orderer.rs — a_relay_that_answers_with_a_malformed_root_is_refused`, and the offline
   group stays green at 8 passed. The plan's round-two notes agree: "a malformed relay root ... has
   its own test and row (S18)".

## One deviation from the plan's text

**The measurement bullet `CLAUDE.md` gains now reads 2.39 to 2.73 s and 11.1 to 12.4 s.** The plan
wrote 2.39 to 2.60 s and 11.1 to 12.3 s, which its own facts table already contradicted
(2.42 to 2.74 s), and which this execution's five readings sit above. The bullet names both dates.

## Loose ends

- **The branch is not pushed and no pull request exists.** Hand the pilot the push command.
- **`HANDOVER.md` on the branch is still the pre-execution text.** This draft replaces it; it
  lives in the scratchpad so the branch's tree stays clean, as the 2026-09-16 wrap-up did.
- **3.2 and 3.3 own what the plan hands them**, unchanged: the reader, `apply_stream`'s `Stream`
  bound, `last_signature`, `--poll-interval-ms`, `interleave`'s stop, the adversarial relay; then
  every flag, both binaries' wiring, `just demo-layer3-up solana`, issue #84 and the design
  amendment.
- **Five design sentences are false**, and 3.3 amends them: the 50 ms slot, the 1.6 s finality,
  `Store`'s unauthenticated shape, the two-call `Fetch`, and the idempotent retry.
- **The general `cargo update` stays open**, as before.

## What not to relearn

**rust-analyzer's own `cargo check` can stall a measurement for ten minutes.** Adding
`solana-client` made three rust-analyzer instances re-check 145 crates, and the first Task 3
sabotage row sat on the build-directory lock with no output. `ps` showed `rustc` invocations with
`--emit=dep-info,metadata`, which is a check, not a build. Waiting for `pgrep -x rustc` to come
back empty and then rerunning cost nothing; a second `CARGO_TARGET_DIR` would have cost a cold
build and tens of gigabytes, and `target/` is already 145 GB with 170 GB free.

**Never chain the Docker groups into one command, and that includes chaining a count onto the
next group's run.** This session stopped a three-group chain before it did damage, then made the
same mistake in a smaller form: one command counted the participant group and started the view
group. Three `altcanton-view` tests this branch never touches failed with
`WaitContainer(StartupTimeout)`. Rerun alone, the group was green at 28. A count from a chained run
is not quotable, and the failure reads exactly like a code fault.

**`pgrep -c` does not exist on macOS.** A wait loop built on it printed a usage message every
iteration and never terminated. `[ -z "$(pgrep -x rustc)" ]` is the working form.

**A `python3` driver piped into `tail` shows no progress.** The first sabotage run's output was
invisible for ten minutes because `tail` buffers the whole stream. Redirect to a file and read it,
or pipe through `grep --line-buffered`.

**Another session shares this checkout, and it is dirty.** The session `justfile-to-nushell` is
porting the justfile, and while this branch was being merged it held `Cargo.toml`, `Cargo.lock`,
`.cargo/`, `xtask/` and `just.nu` uncommitted. Earlier it had a live sabotage on
`crates/altcanton-contract/src/lib.rs`. None of it reached any commit here — every `git add` named
its paths explicitly, and this branch never touches that crate. **It is why local `main` is not
fast-forwarded and why this file came from a worktree.** A stranded sabotage there would also make
`just sabotage` refuse to run, so check that file before the next measurement.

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
