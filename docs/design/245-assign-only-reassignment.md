# #245 — Finish a contract stuck in transit

**Issue:** [#245](https://github.com/gyorgybalazsi/alt-canton/issues/245), a contract whose
assignment never succeeds stays in transit for good.

**Status:** design, 2026-12-05. **György chose every recommendation on 2026-12-05**: Q1 to Q5 in
§8 are decided as recommended. Q4 is issue #287 and Q5 issue #286. No code starts until he merges
this document.

**Sources.** Canton read at `3694e3f` (2026-11-23), the commit the router design read. Paths below
are relative to `community/participant/src/main/scala/com/digitalasset/canton/participant/`, written
`P/`, and `RA/` is `P/protocol/reassignment/`. The repository was read at `99285d6` (main).

---

## 1. The problem, in one paragraph

**A reassignment is two commits, and nothing finishes the second if it fails.** `Reassign` and the
router's moves order the unassignment, then order the assignment up to `ASSIGN_ATTEMPTS` (3) times
while a reassigning participant answers `unassignment_unknown`. When the attempts run out, or
`wait_for_outcome` fails, the contract stays `ReassignedAway`. From then on `Reassign` refuses it
as "already being reassigned" (`submission.rs`, `unassignment()`), `participant.proto` has no call
that only assigns, and every command that touches it is refused as `InTransit` (R10). Since the
router (#248), these moves happen automatically and concurrently for every input a command
pulls, so the case is no longer rare.

## 2. What Canton does

Canton has **three** ways to finish an assignment, and its router uses none of them itself.

1. **The router does not retry.** `ContractsReassigner.reassign` (`P/protocol/submission/routing/
   ContractsReassigner.scala:168-257`) submits the unassignment, waits for it, submits the
   assignment once, and fails the command if the assignment fails. The contract stays unassigned.
2. **An application can assign on its own.** The Ledger API's `AssignCommand`
   (`reassignment_commands.proto:107-125`) names a reassignment id, a source and a target, and
   nothing else. The participant builds the assignment from the unassignment data its reassignment
   store kept (`RA/AssignmentProcessingSteps`, `createSubmission`).
3. **Automatic assignment.** `AutomaticAssignment.perform` (`RA/AutomaticAssignment.scala:66-280`)
   is called in two places:
   - **After an unassignment commits**, on every reassigning participant that stored the
     unassignment **and did not initiate it** (`notInitiator && storedInReassignmentStore`,
     `RA/UnassignmentProcessingSteps.scala:762-771`).
   - **When the participant connects to a synchronizer**, for every incomplete reassignment in its
     store whose target that is, initiated here or not (`completeAssignment`,
     `P/sync/ConnectedSynchronizer.scala:979-983, 1047-1100`).

**How `perform` behaves from protocol version 37 on** (`AutomaticAssignment.scala:257-279`):

- It runs only when the participant hosts some stakeholder on the target (`hostedStakeholders`,
  `:84-87`, `:167-169`), and submits as the first of them (`:93-97`). `hostedOn` takes **any
  permission**, observation included, and so does the assignment's own submitter check
  (`RA/ReassignmentValidation.scala:60-99`).
- It waits a delay drawn uniformly from `[d, 2d)` after the unassignment's timestamp
  (`randomizedDelay`, `:50-54`; `triggerAfterDelay`, `:257-274`). `d` is the participant's
  `automaticAssignmentDelay`, 60 s by default, and `enableAutomaticAssignment` defaults to true
  (`community/base/.../config/ReassignmentsConfig.scala:6-22`). **The reason is stated**: "This
  leaves time for the submitter of the unassignment to submit the assignment itself."
- It retries with backoff, 1 s growing to 10 s, at most 5 retries (`:135-159`). It retries a
  mediator timeout and a submission already in flight, and stops on any other outcome.
- It treats "already completed" as success, and a disconnected or unready target as nothing to do
  (`:173-186`). Every other failure is logged at INFO and dropped (`:191`).

**The exclusivity window is gone.** Up to protocol version 36, only the unassignment's submitter
could assign before `targetTimestamp + assignmentExclusivityTimeout`, and automatic assignment
waited for that limit. `isAssignmentExclusivityEnforced` is `protocolVersion <= v36`
(`RA/ReassignmentValidation.scala:160-161`), and `checkExclusivityTimeout` checks nothing above it
(`RA/AssignmentValidation.scala:336-356`). 2c's reading (`2026-09-26-...-reassignment-reading.md`,
§4) described the old rule, and 2c's R9 declined both the window and automatic assignment because
Canton stated no reason for either. **The window stays declined**: Canton has dropped it. The
automatic assignment is what this design reconsiders (Q1).

## 3. Decisions

- **A1. A new call, `Assign`, that only assigns.** It names a contract this participant holds in
  transit, and orders the assignment of the unassignment the store recorded for it. §4 gives the
  shape. It is the assign-only path the issue asks for, and Canton's `AssignCommand`.
- **A2. An assignment is built from the store alone.** Everything the assignment's view needs is
  already stored by `apply_reassignment`: the carried contract (the `created` row), the counter
  (`reassignment_counter`), and the `reassignment` record that `unassigns` points to at that
  counter, which holds `source`, `target`, `request_seq` (the unassignment's sequence) and
  `reassignment_id`. The informees and threshold recompute with `stakeholder_informees`. **No new
  wire field, and no change to `check_reassignment`.** A confirmer cannot tell an `Assign`
  assignment from one `Reassign` ordered.
- **A3. Every assignment attempt gets a seed of its own.** One root draws one verdict (issue #84's
  rule), so a repeated seed would make a retry meet the first attempt's verdict. **`Assign` takes
  no seed**, as Canton's `AssignCommand` takes none: the participant draws a random seed for each
  call, and derives its attempts' seeds from it as `Reassign` does. A client seed would let two
  `Assign` calls with one seed repeat the same roots. An automatic assignment draws one the same
  way each time it fires.
- **A4. A participant assigns automatically, after a randomized delay (Q1, Q2).** §5 gives the
  rules.
- **A5. A participant completes the transits it holds when it starts** (Canton's
  `completeAssignment`). §5.
- **A6. "Already assigned" is success, everywhere.** `Assign` on a contract this store already holds
  active on the target, at the counter the unassignment set, answers OK and orders nothing. An
  automatic attempt that finds the same stops quietly. One that loses a race to another
  participant's assignment sees an order refused as `Conflict` on the nullifier (piece 4, N4) while
  the winner is in flight, or, once the winner's verdict has released the lock, a reject under
  `reassignment` ("already assigned", `reassignment.rs`). **After any refusal or reject, the
  assigner re-reads the store first**, and when the contract has arrived it logs "already done" at
  INFO and stops, whatever the reject said. The recipients still log their usual WARN for a
  rejected verdict; the assigner adds none.
- **A7. The router and `Reassign` keep their own retry, and say what happens next.** The three
  attempts stay; they finish the common case without waiting a minute. When they run out, the
  router's `ABORTED` message and `Reassign`'s doc say that automatic assignment will finish the
  contract after the delay, or that `Assign` finishes it now, instead of naming #245.
- **A8. The router still refuses an input in transit** (the router design's G9). Waiting for, or
  completing, someone else's half-finished move inside a command is left out, as in Canton, whose
  router does not see an unassigned contract at all.

## 4. `Assign`

```proto
rpc Assign(AssignRequest) returns (ReassignResponse);

message AssignRequest {
  string contract_id = 1;
  // Empty: the participant picks (A9). Otherwise a stakeholder it may submit for on the target.
  string submitter = 2;
}
```

**It is named by contract id, not by reassignment id** (Q3). 2c moves one contract per
reassignment (R1), and a contract is in transit under one unassignment at a time, so the contract
id and the stored counter name exactly one reassignment. The client already knows the contract id:
the router's error names it, and `Reassign` returns no reassignment id.

**What it does, in order.**

1. Read `reassignment_state`. Refuse a contract the store does not hold (`NOT_FOUND`) and one
   archived (`FAILED_PRECONDITION`).
2. Read the unassignment record at the contract's counter, through `unassigns` (A2). Then:
   - `ReassignedAway` with a record: go on.
   - `ReassignedAway` without one: refuse (`FAILED_PRECONDITION`). Only a store written before 2c
     holds such a row, and the message says so.
   - `Active`, with a record whose target is the contract's domain and whose counter is the
     contract's: already assigned. Answer OK with no half (A6).
   - `Active` otherwise, at counter 0 or on a domain no record names: refuse
     (`FAILED_PRECONDITION`, "not in transit").
3. Refuse when this participant does not order on the target.
4. Pick the submitter (A9), and run 2c's reassigning-participants precheck before ordering, so a
   stakeholder that lost its host on the target is reported here. Each side is read where the
   assignment's confirmers read it (`check_reassignment`): the source at the stored `request_seq`,
   the target at this participant's applied head on it.
5. Order the assignment and retry it on `unassignment_unknown`, up to `ASSIGN_ATTEMPTS`, exactly as
   `reassign_halves` does today. The loop moves out of `reassign_halves` into one function both
   use.
6. Answer `ReassignResponse` with `unassign` unset, `assign` the last attempt's outcome, and
   `assign_attempts`.

- **A9. The submitter.** The first stakeholder, in party-id order, that this participant may
  submit for on the target (`may_submit`: submission permission, or an external party's key).
  **An external party may be chosen**, unlike the router's G6, because an assignment carries no
  party signature (K13): the `reassignment_id` binds it to the unassignment the party signed. The
  confirmers' submitter rule stays `may_submit`; Q4 asks whether to widen it to Canton's.

## 5. Automatic assignment

**What triggers it.** Two things put a contract on this participant's assigner:

- **The apply loop applies an unassignment**, and this participant hosts some stakeholder on the
  target (`may_submit`, A9). Whether this participant initiated the unassignment does not matter
  (Q2). `apply_reassignment` answers `Applied` even when the store had already passed that counter
  (an assignment that overtook its unassignment), so the loop does not decide whether the contract
  is in transit: it hands the contract id, the counter and the record time to the assigner, and
  the assigner's fire-time re-read (step 1 below) decides. The hand-off is a non-blocking send on
  an unbounded channel, so the apply loop never waits on the assigner.
- **The participant starts**, and its store holds contracts in transit. One read lists them:
  `created` rows with `reassigned_to` set, joined to the `reassignment` record at their counter.

**When it fires.** At a base time plus a delay drawn uniformly from `[d, 2d)`, measured on the
local clock; a time already past fires at once. `d` is `--auto-assign-delay`, 60 s by default, and
`--no-auto-assign` turns automatic assignment off. These are Canton's two settings,
`automaticAssignmentDelay` and `enableAutomaticAssignment`, and as in Canton a delay of 0 fires at
once rather than turning it off. The delay leaves the initiator's own three attempts to finish
first, which is Canton's stated reason, and the randomization spreads the participants that would
otherwise all assign at once.

**The base is the record time of the unassignment's verdict**, the time `apply_reassignment`
already receives (`run.rs`, the verdict message's `record_time`). Canton's base is the
unassignment request's own timestamp. The two differ by the verdict's latency, a few seconds at
most, which only lengthens the delay a little; the record time is the domain's stamp, and on a
Solana domain it is the chain's, so comparing it with the local clock is as exact as the clocks
agree. Both are accepted. **The base needs a new field**: `apply_reassignment` stores it on the
`reassignment` record as `record_time`. A record without one (written before this change, or
applied with no record time) fires at once on start.

**What it does when it fires.**

1. Re-read the store. Stop if the contract is no longer in transit to that target at that counter;
   log "already done" at INFO when it has arrived there.
2. Run `Assign`'s steps 3 and 4, then order **one** assignment, with a fresh random seed. The
   automatic path does not run `Assign`'s inner `ASSIGN_ATTEMPTS` loop; its own backoff replaces
   it, so one fire orders at most six assignments per participant.
3. On `Applied`, stop. Otherwise go back to step 1 first, so a lost race ends quietly (A6). Then
   retry, after a backoff of 1 s doubling to at most 10 s, five retries in all as Canton's
   `Backoff`, when the outcome was one of: a reject under `unassignment_unknown`; a reject under
   `timeout` (Canton retries a mediator timeout, `AutomaticAssignment.scala:139-143`); an order
   refused as `Conflict`; a `wait_for_outcome` error. Stop on any other outcome, `not_reassigning`
   included (§7).
4. Log every outcome as a JSON event with `node` and the contract id: INFO for a scheduled, an
   applied and an already-done assignment, WARN for one that gave up, naming the last reason. A
   participant that says nothing did nothing (CLAUDE.md's logging rule), so a give-up is never
   silent.

**Where it lives.** A new module, `altcanton-participant::auto_assign`: one task per participant
that holds a timer queue keyed by contract id, fed by the apply loop through a channel and by the
start-up read. It calls the same function `Assign` does, so the two paths cannot drift. A
contract already queued is not queued twice.

**What it does not do.** It does not retry an assignment rejected for a reason outside the retry
set (`not_reassigning`, `reassignment` for anything but an arrived contract, `wrong_domain`):
retrying cannot change that verdict. Those stay in transit, the WARN says why, and `Assign` remains
the way to try again once the cause is fixed.

## 6. How this fits #256

#256 adds the target's vetting check to **unassignments**, at the submitter and at every
confirmer. It is being built in parallel, in the same files (`submission.rs`'s `unassignment()`,
`altcanton-validation::reassignment`).

- **The design composes with it unchanged.** An `Assign` assignment is checked by the same
  `check_reassignment` as `Reassign`'s, so whatever that function checks, it checks here too.
  #256's check makes a stuck transit less likely, because an unassignment to a domain that has not
  vetted the package is refused before the contract leaves.
- **Neither #256 nor this design checks vetting on the assignment.** Canton does: every assignment
  re-checks that the target vets the package (`checkTargetPackagesVetted`,
  `RA/AssignmentValidation.scala:177, 209-220`). So a host that unvets the package on the target
  between the two halves lets the contract arrive where its next transaction is rejected as
  `unvetted_package`, as #256 describes. With Canton's check, the assignment would be rejected
  instead, the contract would stay in transit, and the assigner would stop (the reject is outside
  the retry set) until the package is vetted again and `Assign` is called. Q5 asks where that check
  belongs.
- **The build waits for #256 to merge**, because both change `submission.rs` around the
  reassignment path. Issue #245 records #256 as blocking it.

## 7. Known gaps, not closed here

- **A stakeholder that loses its last host on the target while its contract is in transit** leaves
  every assignment abstaining as `not_reassigning`, for good. Canton refuses such a topology change
  unless forced (`P/topology/ParticipantTopologyValidation.scala:145-180`, incomplete
  reassignments). That is a topology-fold rule, and belongs to its own issue.
- **The startup read is unbounded.** It lists every contract in transit at once. Canton pages by
  1,000 (`ConnectedSynchronizer.scala:1049`). At this repository's scale ambition the read should
  page too; the build does it the same way, in pages of 1,000.

## 8. Questions for György, decided 2026-12-05

György chose the recommended option for each question below.

**Q1. Reverse 2c's R9, and assign automatically?** (recommended: **yes**)
- **(a) Yes, Canton's way** (§5). A transit finishes on its own after about one to two minutes, on
  any participant that hosts a stakeholder on the target, and after a restart.
- (b) No: `Assign` only. A transit stays until a client calls `Assign`; a contract the router moved
  for a command stays stuck until someone notices the error.

R9 declined automatic assignment because Canton stated no reason for it. Canton now states one for
its delay (`ReassignmentsConfig.scala:13-17`), has made it the default, and has dropped the
exclusivity window R9 also declined. #245 is the cost of not having it.

**Decided: (a).**

**Q2. Does the participant that started the unassignment also assign automatically?**
(recommended: **yes**, a deliberate departure)
- **(a) Yes.** Every participant that hosts a stakeholder on the target schedules it.
- (b) No, as Canton after an unassignment commits (`notInitiator`). Only the start-up pass covers
  the initiator.

Canton states no reason for excluding the initiator, and this repository adopts no Canton decision
whose reason is absent (§2 of the 3d design). It matters here more than in Canton: in the demos and
in most tests one participant hosts every stakeholder, so with (b) it is the only reassigning
participant, and a stuck transit would wait for a restart. The delay already gives the initiator's
own attempts the first chance.

**Decided: (a).**

**Q3. Name `Assign`'s target by contract id rather than by reassignment id?** (recommended:
**contract id**)
- **(a) Contract id.** One contract per reassignment (R1) makes it unambiguous, and it is the id the
  client holds.
- (b) Reassignment id, as Canton's `AssignCommand`. `Reassign` would have to return it, and the
  router's error would name it.

**Decided: (a), contract id.**

**Q4. Widen the assignment's submitter rule to Canton's, any permission?** (recommended: **not
here; a follow-up issue**)
- **(a) Keep `may_submit`** in this build, and file an issue to follow Canton
  (`RA/ReassignmentValidation.scala:60-99`) for assignments only. A participant that hosts every
  stakeholder on the target with observation permission alone cannot assign until then.
- (b) Widen it in this build. It changes a confirmer's check in `check_reassignment`, the file #256
  is changing, and a protocol rule deserves its own PR and review.

**Decided: (a)**, filed as #287.

**Q5. Check the target's vetting on the assignment too, as Canton does?** (recommended: **yes, as
its own issue after #256**)
- **(a) A new issue, blocked by #256**, adding Canton's `checkTargetPackagesVetted` to every
  assignment's confirmers (§6). It is #256's sibling and changes the same function, so it follows
  #256 rather than joining this build.
- (b) Add it to this build. It would grow #245 past the assign-only path and touch a confirmer
  check.
- (c) Not at all: an unvetted package is caught on the contract's next transaction, as today.

**Decided: (a)**, filed as #286, blocked by #256.

## 9. Acceptance criteria

1. `Assign` finishes a contract left in transit. The tests leave a contract in transit
   deterministically, by ordering an unassignment alone: a new `testing` feature on
   `altcanton-participant`, taken only as a dev-dependency, exposes `SubmissionService`'s
   unassignment half without the assignment. (Pausing a host's store does not work: a paused host
   answers nothing, so the attempt times out after `CALL_TIMEOUT` rather than abstaining.) The test
   calls `Assign` and finds the contract active on the target at the unassignment's counter, on
   every host of a stakeholder there.
2. `Assign` refuses an unknown, an archived and a never-reassigned active contract with the codes
   in §4, and answers OK, ordering nothing, for one already assigned. Two `Assign` calls on one
   contract in transit order different roots.
3. An external stakeholder's contract in transit is assigned by `Assign` with no wallet involved.
4. With Q1 (a): a contract left in transit is assigned with no client call, after the delay, by a
   participant that hosts a stakeholder on the target, and not before the delay has passed; with
   `--no-auto-assign` it stays in transit. Tests set a delay of about one second.
5. With Q2 (a): the initiating participant assigns its own stuck transit automatically.
6. A participant restarted with a contract in transit assigns it after starting.
7. Two participants assigning the same contract automatically end with exactly one applied
   assignment, and neither assigner logs a give-up WARN: the loser logs "already done" at INFO.
   (Recipients still log their usual WARN for any rejected verdict.)
8. An assignment rejected outside the retry set (§5) is not retried, and its assigner logs one
   give-up WARN naming the reason. One rejected as `timeout` is retried.
9. A contract handed to the assigner twice (the apply loop, then a restart's read before it fired)
   is queued once.
10. The router's `ABORTED` message and `reassign_inner`'s doc name `Assign` and the automatic
    assignment instead of #245. The book's reassignment chapter describes `Assign` and the
    automatic assignment. `CHANGELOG.md` names the crates.
11. Sabotage rows, each run: the re-read after a reject removed (7 reddens); the retry set widened
    to every reject (8 reddens); the delay's lower bound dropped so it fires at once (4's "not
    before the delay" reddens); the queue's duplicate check removed (9 reddens).
12. The five local groups pass in CI. Both Solana groups pass locally with the output pasted, since
    `chain_multidomain` drives reassignments.
