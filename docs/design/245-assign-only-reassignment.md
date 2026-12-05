# #245 — Finish a contract stuck in transit

**Issue:** [#245](https://github.com/gyorgybalazsi/alt-canton/issues/245), a contract whose
assignment never succeeds stays in transit for good.

**Status:** design, 2026-12-05. No code starts until György merges this document. Four choices
are open, Q1 to Q4 in §8, each with a recommendation.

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
  rule), so a repeated seed would make a retry meet the first attempt's verdict. `Assign` derives
  its attempts' seeds from the client's seed, as `Reassign` does; an automatic assignment draws a
  random seed each time it fires.
- **A4. A participant assigns automatically, after a randomized delay (Q1, Q2).** §5 gives the
  rules.
- **A5. A participant completes the transits it holds when it starts** (Canton's
  `completeAssignment`). §5.
- **A6. "Already assigned" is success, everywhere.** `Assign` on a contract this store already holds
  active on the target, at the counter the unassignment set, answers OK and orders nothing. An
  automatic attempt that finds the same stops quietly. One that loses a race to another
  participant's assignment sees an order refused as `Conflict` on the nullifier (piece 4, N4), or a
  reject because it is already assigned; it re-reads the store before retrying and stops when the
  contract has arrived.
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
  bytes seed = 3;  // 32 bytes; the first attempt's, the rest derive from it as Reassign's do
}
```

**It is named by contract id, not by reassignment id** (Q3). 2c moves one contract per
reassignment (R1), and a contract is in transit under one unassignment at a time, so the contract
id and the stored counter name exactly one reassignment. The client already knows the contract id:
the router's error names it, and `Reassign` returns no reassignment id.

**What it does, in order.**

1. Read `reassignment_state` and the stored unassignment (A2). Refuse a contract the store does not
   hold (`NOT_FOUND`), one archived (`FAILED_PRECONDITION`), and one active anywhere but on the
   unassignment's target at its counter (`FAILED_PRECONDITION`, "not in transit"). Answer OK with
   no half for one already assigned (A6).
2. Refuse when the store holds no unassignment record at the contract's counter. That happens only
   on a store written before 2c, and the message says so.
3. Refuse when this participant does not order on the target.
4. Pick the submitter (A9), and run 2c's reassigning-participants precheck on the target at its
   applied head, as `unassignment()` does, so a stakeholder that lost its host on the target is
   reported before ordering.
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

- **The apply loop applies an unassignment** that leaves the contract in transit here, and this
  participant hosts some stakeholder on the target (`may_submit`, A9). Whether this participant
  initiated the unassignment does not matter (Q2).
- **The participant starts**, and its store holds contracts in transit. One read lists them:
  `created` rows with `reassigned_to` set, joined to the `reassignment` record at their counter.

**When it fires.** At the unassignment's record time plus a delay drawn uniformly from `[d, 2d)`,
measured on the local clock; a time already past fires at once. `d` is `--auto-assign-delay`,
60 s by default as Canton's, and `--auto-assign-delay 0` turns automatic assignment off (Canton's
`enableAutomaticAssignment = false`). The delay leaves the initiator's own three attempts to finish
first, which is Canton's stated reason, and the randomization spreads the participants that would
otherwise all assign at once. **The record time needs a new field**: `apply_reassignment` already
receives the record time, and stores it on the `reassignment` record as `record_time`. A record
written before this change has none and fires at once on start.

**What it does when it fires.**

1. Re-read the store. Stop if the contract is no longer in transit to that target at that counter.
2. Run `Assign`'s steps 3 to 5, with a fresh random seed.
3. On `Applied`, stop. On a reject in the abstain class, an order refused as `Conflict`, or a
   `wait_for_outcome` error, back off and retry from step 1: 1 s, doubling to at most 10 s, five
   retries, as Canton's `Backoff`. On any other reject, stop.
4. Log every outcome as a JSON event with `node` and the contract id: INFO for a scheduled, an
   applied and an already-done assignment, WARN for one that gave up, naming the last reason. A
   participant that says nothing did nothing (CLAUDE.md's logging rule), so a give-up is never
   silent.

**Where it lives.** A new module, `altcanton-participant::auto_assign`: one task per participant
that holds a timer queue keyed by contract id, fed by the apply loop through a channel and by the
start-up read. It calls the same function `Assign` does, so the two paths cannot drift. A
contract already queued is not queued twice.

**What it does not do.** It does not touch a contract whose assignment was rejected for a reason
outside the abstain class (`reassignment`, `wrong_domain`, a vetting reject once #256 lands):
retrying cannot change that verdict. Those stay in transit, the WARN says why, and `Assign` remains
the way to try again once the cause is fixed.

## 6. How this fits #256

#256 adds the target's vetting check to unassignments, at the submitter and at every confirmer. It
is being built in parallel, in the same files (`submission.rs`'s `unassignment()`,
`altcanton-validation::reassignment`).

- **The design composes with it unchanged.** An `Assign` assignment is checked by the same
  `check_reassignment` as `Reassign`'s, so whatever #256 checks for an assignment, it checks here
  too. #256's unassignment check makes a stuck transit less likely, because an unassignment to a
  domain that has not vetted the package is refused before the contract leaves.
- **A vetting reject is final for the assigner.** If a host unvets the package on the target between
  the two halves, the assignment is rejected outside the abstain class, and the automatic assigner
  stops with a WARN (§5). Re-vetting and calling `Assign` finishes it. Canton behaves the same:
  its assignment re-checks that the target vets the package (`checkTargetPackagesVetted`,
  `RA/AssignmentValidation.scala:177, 209-220`).
- **The build waits for #256 to merge**, because both change `submission.rs` around the
  reassignment path. The issue records #256 as blocking it.

## 7. Known gaps, not closed here

- **A stakeholder that loses its last host on the target while its contract is in transit** leaves
  every assignment abstaining as `not_reassigning`, for good. Canton refuses such a topology change
  unless forced (`P/topology/ParticipantTopologyValidation.scala:145-180`, incomplete
  reassignments). That is a topology-fold rule, and belongs to its own issue.
- **The startup read is unbounded.** It lists every contract in transit at once. Canton pages by
  1,000 (`ConnectedSynchronizer.scala:1049`). At this repository's scale ambition the read should
  page too; the build does it the same way, in pages of 1,000.

## 8. Questions for György

**Q1. Reverse 2c's R9, and assign automatically?** (recommended: **yes**)
- **(a) Yes, Canton's way** (§5). A transit finishes on its own after about one to two minutes, on
  any participant that hosts a stakeholder on the target, and after a restart.
- (b) No: `Assign` only. A transit stays until a client calls `Assign`; a contract the router moved
  for a command stays stuck until someone notices the error.

R9 declined automatic assignment because Canton stated no reason for it. Canton now states one for
its delay (`ReassignmentsConfig.scala:13-17`), has made it the default, and has dropped the
exclusivity window R9 also declined. #245 is the cost of not having it.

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

**Q3. Name `Assign`'s target by contract id rather than by reassignment id?** (recommended:
**contract id**)
- **(a) Contract id.** One contract per reassignment (R1) makes it unambiguous, and it is the id the
  client holds.
- (b) Reassignment id, as Canton's `AssignCommand`. `Reassign` would have to return it, and the
  router's error would name it.

**Q4. Widen the assignment's submitter rule to Canton's, any permission?** (recommended: **not
here; a follow-up issue**)
- **(a) Keep `may_submit`** in this build, and file an issue to follow Canton
  (`RA/ReassignmentValidation.scala:60-99`) for assignments only. A participant that hosts every
  stakeholder on the target with observation permission alone cannot assign until then.
- (b) Widen it in this build. It changes a confirmer's check in `check_reassignment`, the file #256
  is changing, and a protocol rule deserves its own PR and review.

## 9. Acceptance criteria

1. `Assign` finishes a contract left in transit: a test makes every assignment attempt of a
   `Reassign` abstain (a second host of a stakeholder on the target, its store paused), resumes it,
   calls `Assign`, and finds the contract active on the target at the unassignment's counter, on
   both hosts.
2. `Assign` refuses an unknown, an archived and an active contract with the codes in §4, and answers
   OK, ordering nothing, for one already assigned.
3. An external stakeholder's contract in transit is assigned by `Assign` with no wallet involved.
4. With Q1 (a): a contract left in transit is assigned with no client call, after the delay, by a
   participant that hosts a stakeholder on the target; with `--auto-assign-delay 0` it stays in
   transit. It is not assigned before the delay has passed. Tests set a delay of about one second.
5. With Q2 (a): the initiating participant assigns its own stuck transit automatically.
6. A participant restarted with a contract in transit assigns it after starting.
7. Two participants assigning the same contract automatically end with exactly one applied
   assignment, and neither logs a WARN.
8. An assignment rejected outside the abstain class is not retried, and logs one WARN naming the
   reason.
9. The router's `ABORTED` message and `reassign_inner`'s doc name `Assign` and the automatic
   assignment instead of #245. The book's reassignment chapter describes `Assign` and the automatic
   assignment. `CHANGELOG.md` names the crates.
10. Sabotage rows, each run: the fire-time re-read removed (7 or 6 reddens); the abstain-class test
    widened to every reject (8 reddens); the delay's lower bound dropped so it fires at once (4's
    "not before the delay" reddens).
11. The five local groups pass in CI. Both Solana groups pass locally with the output pasted, since
    `chain_multidomain` drives reassignments.
