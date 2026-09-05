# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where this stands right now — 2026-09-05

**PR B1 is done: §9's eight checks have a caller, and the mediator runs inside a process.** Five
tasks landed on `feature/3d-pr-b1`, based on `65e2d41`, and this section (Task 6) is the
measurement the repo's no-CI rule requires before a merge. **It changes no byte on the
confirmation wire.** The submission service still broadcasts one envelope holding a whole
`Transaction` in plaintext; issue #74 stays open until PR B2 sends a real view envelope and §16's
privacy test measures that the broadcast stopped.

**Task 1 swept the store-failure defect out of checks 6, 7 and 8.** A `StoreError` reaching any
of the three used to read as a rejection of the transaction. All three now stop the node instead
and raise no reason code, per the pilot's decision of 2026-09-04 (§19 point 8). Check 4's own
conversion, in Layer 1's `consistency.rs`, is a fourth instance of the same defect and is
deliberately untouched: `altcanton-ledger::validate_and_commit` calls the same code, so fixing it
is a decision this branch leaves standing rather than one it can make alone. `reason.rs` also
gains a sixteenth code, `reassembly` (§19 point 12), so `grounding.rs`'s cross-view failure stops
borrowing `conformance`'s code.

**Task 2 moved the apply path onto `ReasonCode`** (§19 point 9): `pipeline.rs`'s four free
string literals and `ApplyOutcome::Rejected`'s `String` are now the closed set, so an operator
reads one vocabulary across the local log and the wire.

**Task 3 built `crates/altcanton-participant/src/confirm.rs`**, the first caller any of §9's
eight checks has had outside their own crate's tests. `validate_envelope` walks the view tree and
answers **per view**, in `informee_tree`'s own order (§19 point 11) — a plan-verification round
found the mediator's awaited set and the recipient's verdict list disagreed before any of this
code existed, because `check_view_informees` does not recurse and a subview's declared informees
would otherwise never be rechecked. Check 7 now runs per view; checks 2 through 6 and 8 cover a
whole subtree already and run once, folding one answer into every view below it — including views
an ungrounded party has nothing to do with. §19 point 11 accepts that coarseness on purpose; a
reviewer who wants a per-view grounding answer changes `check_envelope_grounding`'s signature
next, and Task 3 grows.

**Task 4 gave the synchronizer §13's four settings, and Task 5 ran the mediator inside it**,
under §13's reserved identifier. The mediator's loop now calls `on_clock` on a timer as well as
on `inbox.recv()` (§19 point 13), because §13's wall-clock backstop needs a clock that ticks with
no further network traffic to wake it — `altcanton-sync` gains its first clock, one `now_ms()`
feeding both `Aggregator::start` and the tick.

**Measured at `7a8dcb1`.** The six-group suite reads 473, 50, 18, 24, 6, 8: **579 passed, 0
failed**, up from the 556 baseline at `b791628` by exactly the branch's own additions (+7
`altcanton-sync`, +15 `altcanton-participant`, +1 `altcanton-view`, none in `altcanton-store`,
`altcanton-ledger`, or the contracts). The inflated-sum check came back empty on all six logs.
`just lint` and `cargo clippy -p altcanton-sync -- -D warnings` both exit 0, at the same seven
pre-existing warning locations this file has carried since `1906c31` — none of them this branch's.

**The demo ran end to end, and one line changed on purpose.** `just demo-layer3-up` produced the
same five sequences, the same divergent stores, and the same rejected double-archive as every
prior run, except that the archive-replay rejection now reads `consistency: inconsistent: contract
b40229b5a5a7e3d90a9e69dc80780bd52c19ff4829c80a00c8c35fc75035f141 is archived` rather than the bare
`inconsistent: …` text. Task 2 made `ApplyOutcome::Rejected` carry a `ViewRejection`, whose
`Display` is `"{code}: {detail}"`, and `submission.rs` puts that string into the gRPC response
`demo_layer3.rs` prints verbatim — an operator now reads a reason code, which is the point of the
change. The demo rebuilt the six wasm fixtures as always; `git checkout --
crates/altcanton-execution/tests/fixtures/` restored them and `git status` came back clean.

**`just sabotage` reproduced the table below byte-identical.** This branch adds tests to
`altcanton-participant`, `altcanton-view` and `altcanton-sync`, and rewrites three in
`altcanton-validation`; none of them calls `create_args` or `exercise_args`, and the diff against
the pre-run table confirmed no cell moved.

## The second review round — 2026-09-05

**Four reviewers ran against the branch, and the round changed three behaviours.** Each finding
below was verified against the code before it was acted on.

**Check 6 ran on informee data check 7 had never validated.** `grounding.rs` states its
precondition as "check 7 must already have passed for every view", and `validate_envelope` broke it
twice. A top whose `whole_subtree_checks` failed skipped check 7 entirely and still had check 6 run
over it. A view whose check 7 failed still grounded its descendants on its declared informees. The
module header called that exact reordering the defect it exists to prevent. Check 6 now runs inside
the per-top loop, through a new `check_top_grounding`, and only for a top every earlier check
passed. Issue #82 closes with it; issue #90 carries what the per-top gate still costs.

**Any sender could settle a live transaction as rejected.** The mediator broadcast a malformed-tree
reject before it checked whether that root was already aggregating. A tree naming a live root with
no views was enough. Issue #84 named the arm and rated it low, while its own last paragraph named
this harm. The live check now runs first, and #84 is re-scoped to the order this leaves open.

**The mediator warned once per legitimate transaction.** §7.1 delivers a broadcast to every
subscriber, B1 broadcasts every transaction, and a `Transaction` decodes as neither a tree nor a
response — measured. The loop now acts only on an envelope that names the mediator.

**The demo is not evidence for the mediator.** `demo_layer3.rs` builds its own sequencer in process
and never runs `altcanton-sync`'s binary, so `just demo-layer3-up` executes none of Task 5's
wiring. Issue #89 carries it. Everything else the section above claims about the demo stands.

**The mediator runs and receives nothing, and that is B1's shape rather than a fault.** Every
production sender broadcasts: `submission.rs`, `participant/src/main.rs`, and the mediator's own
verdict. Nothing addresses the mediator by name, because addressing the informee tree to it is B2's
work. So the mediator node writes nothing at all in a real run. The `mediator subscribed` line comes
from `main.rs` under `node = SYNCHRONIZER`, which is the sequencer's identifier, not the mediator's.
`mediator_service.rs` drives the loop over a real sequencer, which is where the loop's coverage
comes from.

**Measured at `5f8894f`: 584 tests in six groups** (477, 51, 18, 24, 6, 8), up from 579 by the
five tests the round added. Each of the five was proved to fail against a sabotage of the
production line it names, and each sabotage was restored. `just lint` exits 0 at the same seven
pre-existing warning locations, and `cargo clippy -p altcanton-sync -- -D warnings` exits 0 with
none. The inflated-sum check came back empty on all six logs.

**One Docker flake, named rather than hidden.** Running the six groups back to back failed
`a_stopped_apply_loop_aborts_the_request` with testcontainers' `PortNotExposed`, not an assertion.
`docker container prune` and a re-run of that group alone came back 51 green. The test is one this
branch does not touch.

**Nine comments asserted something the code contradicted.** One of them was the sixth
self-contradiction in `confirm.rs`, and it survived the commit whose whole subject was fixing the
fifth. Re-reading a fix is not the same as re-reading the file the fix lives in.

## The third round found a ninth check — 2026-09-05

**Two tops of one envelope could consume the same contract, and every check passed.** §9's eight
checks are per view, so none compares one top against another. Check 4 judges one subtree at a time
and the store said the contract was active for each. Check 8 exempts the envelope's own root hash.
So every recipient would have approved a transaction that spends one contract twice.

**It was latent in B1 and the fix lands before B2 makes it live.** The submitter still broadcasts
the whole transaction, so `apply_sequenced` runs Layer 1's consistency over all of it and catches
the double spend at apply time. B2 removes that second reading. `check_envelope_consistency`
(`altcanton-validation::checks`) is check 4 run once over every top together, and §9 now records it
as the ninth check with the reason it sits outside the eight.

**The fix moved a measured number, and a test caught that.** The two-view fixture needed three
store lookups before and needs five now. `a_store_failure_after_check_four_leaves_as_a_store_error_and_settles_no_view`
carries both ends — four fails, five passes — so the count is pinned rather than assumed. The new
check inherits check 4's `StoreError` conversion, so issue #78 covers one more path; that is
recorded on the issue.

**Measured at `93cb4f4`: 585 tests in six groups** (477, 52, 18, 24, 6, 8). Two more than the
second round: the two-top test and the tightened control. A fourth round then added one more, for
`handle_payload`'s two warn-only arms, taking the workspace group to 478 and the total to 586. `just sabotage` reproduced the table
below byte-identical, confirmed by diffing it: the round's new tests reach neither `create_args`
nor `exercise_args`. Every new test was proved to fail against a break of the line it
names.

**Docker failed twice in this session, both times on tests this branch does not touch.** The
participant group hit testcontainers' `PortNotExposed`, and the view group's
`two_participants_build_different_views_of_one_ordered_stream` hung for ten minutes with both
containers up and started. Each time the trigger was running the Docker groups back to back in one
shell, and each time the group passed when run alone. CLAUDE.md warns against running two Docker
groups at once; running them in immediate succession is close enough to reproduce it.

**Filed rather than fixed:** #86 (junk traffic burns the sequence deadline), #87 (zero deadlines
and duplicate parties are accepted), #88 (a response entry drops a non-confirming party silently),
#89 (the demo never starts the mediator), #90 (check 6's gate is per top), #91 (two structural
faults report different codes), #92 (a fabricated spine suppresses check 5), #93 (a reason code
reaches the log flattened), #94 (`check_tree` accepts a tree nobody can answer), #95 (the
mediator's live map has no cap).

## The fourth round found nothing blocking — 2026-09-05

**A fresh reviewer, briefed on nothing, returned three fail-closed nits and no defect.** It named
every property a recipient must establish, found each one established by a check with a caller, and
re-ran three of this branch's sabotages itself rather than trusting the reports. #94 and #95 are
its two new issues; the third finding was a false sentence in the ninth check's own doc comment,
fixed rather than filed.

**That sentence is the lesson of the round.** It said `collect_tops` returns disjoint subtrees, so
no action is counted twice. `collect_tops` does — and it is the *submitter's* builder. An envelope
B2 reads off the wire is not one this participant built, and `check_inclusion` accepts a top
together with its own descendant. **A true sentence about the wrong subject reads exactly like a
true sentence.** The doc now names the assumption instead of borrowing a guarantee from elsewhere.

**Four rounds, and the finds changed character twice.** Round 1 found two soundness defects. Round
2 found only claims, one of them written by round 1's own fix. Round 3 found a soundness gap again,
the cross-top spend. Round 4 found no defect. That is where a gap-finding pass converges.

**A measurement of my own collided with a reviewer's sabotage**, and two tests failed for a change
neither of us had made. The checkout is shared. Do not measure while a reviewer is editing it —
`just sabotage` carries the same rule.

**Final measurement at `08d84e9`: 586 tests in six groups** (478, 52, 18, 24, 6, 8), each group run
on its own. `just lint` exits 0 at the same seven pre-existing warning locations, and
`cargo clippy -p altcanton-sync -- -D warnings` returns none. The inflated-sum check is empty on all
six logs.

**A third environment failure, and this one is filed rather than dismissed.** Running the groups
back to back, `a_rejection_names_the_gate_that_fired` captured zero `rejecting` events while its own
outcome assertion still saw a rejection — a shape that should be unreachable, since every rejection
site writes that event before returning. It passed alone immediately afterwards. Issue #96 carries
the observation and the two candidate mechanisms. A test that can silently capture nothing is worse
than one that fails, because the same mechanism would let it pass while measuring nothing.

## Where things stood — 2026-09-04

**The 3d spec now matches the code, and PR B1 has a plan.** This branch changes documents only.
It adds no code and no test, so the six-group suite and the sabotage table stand exactly as PR
#73 left them, at 556 passed.

**The check-and-fix loop ran five rounds over the spec's PR-B sections, and it converged.** Round
1 found stale citations. Round 2 found arithmetic contradictions. Round 3 found staleness in §19
and §20. Round 4 found one ambiguity. Round 5 found a gap the code concedes and the spec never
disposed of. The finds changed character, so the loop stopped.

**Round 1 asserted one thing that was false, and round 2 caught it by opening the file.** Round 1
claimed §9's check 3 had no implementation. `altcanton-execution/src/conformance.rs:94` holds
`check_view_conformance`, and `interp.rs:326` holds `Interpreter::run_core`. Both landed in PR
#67. **All eight of §9's checks exist, and none has a caller outside its own crate's tests.** So
B1 wires code rather than writing algorithms.

**Verifying the plan against the tree changed it three times.** The recipient's pipeline moved
from `altcanton-view` to `altcanton-participant`, because `altcanton-view` does not depend on
`altcanton-execution` and check 3 needs an interpreter. A folded grounding result cannot use `?`
on a `ViewRejection`. And the store-failure defect that §19 point 8 settled for check 8 recurs in
checks 6 and 7, so B1's first task is a sweep of all four store-reading checks.

**A second loop then ran five rounds over the plan itself, and found about thirty defects.** The
first loop read the spec; none of its rounds read the plan back against the tree. Round 1 found
blockers: Task 1 named a test file that does not exist, told the implementer to add three tests
that already exist asserting the opposite, and had no step for one of the three checks its own
heading named. Round 2 found stale rationale. Round 3 read the plan against §9 and §13. Round 4
found a race. Round 5 found nothing new against the code.

**Round 3's find is the one to remember.** `informee_tree` says every view appears, and
`push_view` recurses, so the mediator awaits a confirmation for every subview hash.
`validate_envelope` answered only for top views, and `check_view_informees` does not recurse. Any
transaction carrying a subview would have timed out, and **no fixture in the plan had a subview**,
so nothing would have caught it. That is the fixture trap `CLAUDE.md` records, in a plan rather
than in a codec.

**Round 3 also withdrew a §13 sentence the architecture cannot support.** It said the synchronizer
reports a party-map mismatch at startup. The two processes exchange no configuration, so it has
nothing to compare.

**The pilot took all four decisions on 2026-09-04**, and §19 gains points 11 to 13. A recipient
answers **per view**, so `validate_envelope` walks the view tree and check 7 runs per view. §7.2
gains a `reassembly` row, so `reason.rs` goes from fifteen codes to sixteen and `grounding.rs:97`
moves onto it. The mediator's loop calls `on_clock` on a timer, and `altcanton-sync` gains its
first clock. `confirm.rs` is approved.

**Task 1 owes the pilot a number, not a decision.** §19 point 8 was settled believing check 8 was
the only place a `StoreError` becomes a rejection. It is four places, and B1 fixes three: check 4's
conversion sits in Layer 1 code `altcanton-ledger::validate_and_commit` also calls.

## Where things stood — 2026-09-03

**PR #73 is merged.** It squashed to `main` at `b791628`. The paragraphs below describe the branch
as it stood before the merge, and their commit citations are pre-squash.

The review pass after the code found three defects, and all three are fixed and merged.

1. `38d6d1f` — the codec's `Subview` arm reached neither encoder nor decoder, and every `Anchor`
   in the fixture read `{0, 0}`. Four sabotages measured both gaps. Each left all eleven tests
   green before the fix, and each reddens `a_view_envelope_round_trips_whole` and
   `a_round_tripped_view_hashes_to_the_same_value` after it.
2. `903ee54` — `run.rs` and `apply_events.rs` justified the undecodable-payload arm by saying the
   sequencer hands every subscriber the same bytes. That branch is what stopped that being true.
3. `fd0a4eb` — `CLAUDE.md` gains the two shapes of the fixture-value trap the review found.

**Measured at `fd0a4eb`, on this machine.** The six-group suite reads 466, 35, 18, 23, 6 and 8:
**556 passed, 0 failed**. The total does not move, because the fix strengthens a fixture rather
than adding a test. The inflated-sum check came back empty on all six logs. `just lint` exits 0
with the same seven pre-existing warning locations.
`cargo clippy -p altcanton-sync -- -D warnings` exits 0.

**`just sabotage` ran to completion and reproduced the table below byte-identical.** No cell
moved. An earlier revision of this section called that run the one gate left before merge, which
overstated it. `CLAUDE.md`'s trigger is *adding a test*, and that branch strengthened a fixture
instead. The table measures `create_args` and `exercise_args`, and nothing on the branch calls
either. A moved cell would have meant a stale document rather than a wrong wire.

**Two sessions must not run `just sabotage` at once.** The recipe edits
`crates/altcanton-contract/src/lib.rs` in place, and every local session shares one checkout. Two
runs overlapped on 2026-09-03 and each corrupted cells the other measured. Both exited 0 and
neither warned. Check `pgrep -f "T/just-.*sabotage"` before starting, claim `crates/` out loud,
and never switch branches while a run holds that file. A worktree per session ends the whole
class: `git worktree add <path> -b <branch> origin/main`.

**PR #75 is merged too**, at `1bf5466`. It adds `.claude/settings.json`, a 52-entry permission
allow list covering this repo's toolchain. `pkill -f` was in its first draft and is not in the
merged file. It kills by pattern match, and it is what killed both sabotage runs above. `rm`,
`git push` and `git reset` are absent, so they still prompt.

## Where things stand — 2026-08-31

**3d's third branch, PR A, sits on `feature/3d-addressed-envelopes` at `1906c31`, ten tasks in,
based on `main` at `e401a6d`.** The plan's own verification pass fixed thirteen defects before
Task 1 ran; execution found five more, all one family (below). PR A puts addressed envelopes on
the sequencer and defines the confirmation wire's codec. **It changes no participant decision.**
The submission service still broadcasts one envelope holding a whole `Transaction`, exactly as
before main; nothing sends a view envelope until PR B.

Module by module: Task 1 gives `Envelope` a `to`/`broadcast` constructor pair and widens
`SubmitRequest`/`SequencedMessage` to carry a list of them, an empty recipient list meaning
broadcast. Task 2's sequencer addresses each subscriber's own envelopes rather than handing every
subscriber the whole batch, and its `sequenced` event now reports `envelopes`/`bytes` per delivery
rather than bytes alone. Tasks 3 and 4 carry the new type through the gRPC service and its client.
Task 5 is the branch's largest. The participant's apply loop reads only its own envelopes.
`empty_deliveries_do_not_read_as_a_gap` proves an all-empty run still advances the watermark
without tripping the gap check. Six sabotages confirm every wired path. One sabotage panics with
a closed-broadcast-channel message, not the gap error. `apply_loop.rs` drops its own tracing
event, so the real message is never logged. Reading it needed a temporary, reverted `eprintln!`.
Task 6 moves `ViewResponse`, `ConfirmationResponse`, `CountedResponse` and `Verdict` out of
`altcanton-sync::mediator` into `altcanton-validation::confirmation`, re-exported with `pub use`
so `altcanton-sync`'s public API and both mediator test files are unchanged. Task 7 adds
`confirmation.proto`: `FullView` (five fields, no `view_hash`), `CoreAction`, `AncestorStep`, and
the response/verdict messages §7.2 lists. Task 7 also makes `altcanton-proto` depend on
`altcanton-validation` for the first time. The codec needs it to map wire types onto that crate's
model types. `Cargo.lock` moved with it. Tasks 8 and 9 write `altcanton-proto::confirmation`, the
codec, reusing `altcanton.transaction.Create`/`Exercise` per the plan's Decision 2 rather than
duplicating them as `CoreCreate`/`CoreExercise`.

**Ten type names now appear on both sides of the codec** — `ViewEnvelope`, `TopView`,
`AncestorStep`, `Informee`, `InputContract`, `Subview`, `ConfirmationResponse`, `ViewResponse`,
`Verdict`, `CountedResponse`. Task 8 settled the convention the codec follows throughout; see
`CLAUDE.md`'s "Confirmation's three modules."

**Execution found five defects in one family, all in Tasks 8 and 9's round-trip tests, none in
verification.** *A round-trip test proves nothing about a field whose fixture value equals what a
dropped-field bug would produce, or an arm no fixture reaches.* Instances: `CoreKind::Fetch` had
zero coverage until a fetch action joined the fixture (`c162b22`); `CountedResponse.approve`'s only
fixture value was `false` (`6b6fa3f`); `ViewResponse.reason`'s only fixture value was `None`
(`c34caa9`), which also incidentally closed a fifth — every `ViewResponse.approve` fixture was
`true`; `Create.observers`'s only fixture value was an empty vec (`1906c31`). Each was invisible to
sabotage until its fixture carried both states, and each was caught by running the sabotage and
reading that nothing reddened, not by reading the code. The standing exception: every singular
`bytes` field is self-defending regardless of fixture, because `hash_of` and `seed_of` demand
exactly 32 bytes and fail `CodecError::BadHashLength` before any comparison runs. A `repeated
bytes` field does not share that exception. Decoding maps `hash_of` over each element in the
list. A dropped field decodes to an empty `Vec`, and `hash_of` then runs zero times. Only a
non-empty fixture catches a dropped `repeated bytes` field. `CLAUDE.md`'s measurement discipline
now carries this as its own bullet, because it is this branch's most expensive lesson.

**The six-group suite reads 556 passed, at `1906c31`.** Workspace 466 (+18 over the `f23ffc9`
baseline of 448 — proto +12, sync +4, validation +2), participant 35 (+1), store 18, view 23,
ledger 6, contracts 8; the four Docker groups and contracts unchanged from baseline. The
inflated-sum check (`grep 'test result' <log> | grep -v '0 filtered out'`) came back empty across
all six logs, and no test failed.

**`just lint` carries exactly 7 warning locations, unchanged from `f23ffc9` and none this
branch's**: `altcanton-ledger/src/lib.rs:28`, `altcanton-view/src/pipeline.rs:50` and `:362`,
`altcanton-execution/tests/conformance.rs:110`, `altcanton-view/tests/e2e_multi_participant.rs:73`,
`altcanton-ledger/examples/demo.rs:5` and `:7`. `just lint` exits 0 at `1906c31`.
`cargo clippy -p altcanton-sync -- -D warnings`, without `--all-targets`, also exits 0 — the gate
`CLAUDE.md` states, because `--all-targets` builds this crate's tests, which dev-depend on
`altcanton-participant` and pull the same seven locations in.

**`just sabotage` reproduced the table below byte-identical.** No test this branch adds calls
`create_args` or `exercise_args`, so no cell moved.

**The demo ran end to end, unchanged.** `just demo-layer3-up` rebuilt the six wasm fixtures as its
second-to-last step; on this machine the rebuild produced byte-identical output, so
`git checkout -- crates/altcanton-execution/tests/fixtures/` found nothing to restore. None is
committed regardless. Nothing on this branch touches a binary the demo runs, so its narration and
outcomes — five sequences, alice's and bob's divergent stores, the rejected double-archive — match
a run before this branch.

**Issue #56 itself is already closed.** The pilot closed it 2026-08-30T15:35:29Z, without comment,
before this branch existed. Its own text scoped its ask to *recording* the store-versus-wire
privacy gap. It named the two follow-on changes — recipient addressing and per-view encryption —
as explicitly out of its own scope.

**The gap it named does not close with this branch, and issue #74 now tracks that gap.** This
branch adds addressed-envelope types and delivery. The submission service still broadcasts one
envelope holding the whole `Transaction`, so every participant still receives every action in
plaintext. §16's privacy test needs a real view envelope on the wire, and nothing sends one until
PR B.

## What is next

**PR B ships as two pull requests.** The pilot chose the split on 2026-09-04, and §19 point 7
records it. **B1 is done** — this file's top section carries the measurement — and B2 is next.

**B2 flips the protocol and measures it.** It carries the seven PR B items B1 leaves: the
submitter that builds the request, the reason-code mapping for `InclusionError` and `SeedError`,
the two-phase apply loop, `ApplyOutcome`'s partly-applied case, the root hash on the `Transaction`
node, the demo's verdict narration, and §16's privacy test.

**Issue #74 closes in B2, not in B1.** Its first item stops the broadcast, and its last one
measures that the broadcast stopped. #74 says outright that it must not close without the
measurement, because #56's complaint was that the guarantee was asserted rather than measured.

**Open issues carry the rest:** #74, #71, #68, #63, #62, #61, #59, #58, #55, #54, #50, #47, #41,
#39, #38, #37, #30, #16.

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
