# #254 — Prune a participant's history, gated by ACS commitments

**Issue:** [#254](https://github.com/gyorgybalazsi/alt-canton/issues/254), a participant's store
keeps its whole history.

**Status:** design, 2026-12-09. No implementation starts until György has merged it. The scope
decisions György made on 2026-12-04 (issue comment) are taken as given: what a prune removes, that
offsets do not move, a per-domain `pruned` error, a manual command first. §12 lists what is still
open, Q1 to Q11, each with a recommendation.

**Sources.** The repository was read at `2209693` (main), with open PR 369 (#338, activation
records) read as it stood on 2026-12-09. Canton was read at `3694e3f` (digital-asset/canton,
2026-11-23), in a blob-less sparse checkout, on 2026-12-09. Paths are abbreviated: `P/` is
`community/participant/src/main/scala/com/digitalasset/canton/participant/`, `D/` is
`docs-open/src/sphinx/`. §2 quotes or cites each claim it rests on.

---

## 1. The problem

Nothing in a participant's store is ever deleted. Every `transaction`, `created`, `exercised` and
`fetched` record (the event graph: one node per action of a transaction this participant witnessed)
stays for ever, with its edges. So do the ACS commitment tables: `acs_received` (every commitment a
counter-participant (another participant that shares contracts with this one) sent) and
`acs_period` (each counter-participant's periods, the time ranges a commitment covers, with their
match state). A long-running participant's store grows without bound, whatever is still live.

Three things follow:

- **Storage and write cost grow for ever.** #268 is one instance: while one period stays
  outstanding (no commitment received for it yet) or mismatched (a commitment received that differs
  from ours), every later matched period for that peer is kept, and its row is rewritten in full at
  every checkpoint.
- **Reads at an old offset slow down.** PR 369 makes a read of the active contract set (ACS) at the
  ledger end cheap, but a read at an older offset still walks everything deactivated since.
- **Data cannot be forgotten.** Canton names GDPR and HIPAA retention as a reason for pruning
  (`D/overview/explanations/canton/pruning.rst`, the first section). alt-canton offers no way to
  delete a party's old data at all.

## 2. What Canton does

- **What a participant must keep.** "Pruning never removes active (i.e., non-archived) Daml
  contracts." A participant's snapshot at `t` holds the active contracts, in-flight reassignments
  ("participants do not yet prune reassignment data"), all past topology ("Nodes do not yet
  implement pruning of topology state"), and command deduplication data
  (`pruning.rst`, "History vs. State Snapshot" and "Pruning Safeguards").
- **The gate.** "A participant prunes its history at time t only if it has received a matching
  pairwise commitment message from every counter-participant at time t. The participant also
  prunes all commitments for timestamps before the pruning timestamp" (`pruning.rst`,
  "Non-repudiation guarantees"). A participant can "configure not to wait for commitments from
  specific counter-participants, at the cost of giving up non-repudiation with those" (same file),
  through the admin calls `SetNoWaitCommitmentsFrom`, `ResetNoWaitCommitmentsFrom` and
  `GetNoWaitCommitmentsFrom` (`community/admin-api/.../participant/v30/pruning_service.proto`).
- **How the gate is computed, in code.** `noOutstandingCommitments`
  (`P/store/db/DbAcsCommitmentStore.scala:416-475`) takes the earlier of the requested time and the
  last commitment computed and sent, collects every period of a counter-participant not on the
  no-wait list whose state is not `Matched` and that starts before that time, and walks back
  through them (`AcsCommitmentStore.latestCleanPeriod`, `P/store/AcsCommitmentStore.scala:416-434`)
  to the latest time no such period covers. A request may relax the state it requires:
  `SafeToPruneCommitmentState` is `MATCH` (the default), `MATCH_MISMATCH` or `ALL`
  (`pruning_service.proto:99-107`).
- **The redesigned processor does not apply that gate yet.** `FirstUnsafeOffsetComputation`
  (`P/pruning/FirstUnsafeOffsetComputation.scala:325-357`) uses `CantonTimestamp.MaxValue` as the
  commitment bound once the legacy processor is disabled (protocol version 36 or 38 and later), so
  `noOutstandingCommitments` runs only for the legacy processor. The redesign bounds pruning by its
  own crash-recovery watermarks instead: the latest digest checkpoint and the matcher's watermark
  (lines 371-397). Its period store is pruned by time like the rest (`PrunableByTime`,
  `P/store/AcsCommitmentPeriodStore.scala:45`). alt-canton's commitment check follows the redesign
  (#206), so this design adopts the gate from the documentation and the legacy code (Q1).
- **The other bounds.** The first unsafe offset is the earliest of: the commitment bound, the
  earliest in-flight submission, the synchronizer index's crash-recovery point, the digest and
  matcher watermarks, the request journal's clean replay point, a not-yet-effective topology
  transaction, and the first offset published within the maximum deduplication duration
  (`FirstUnsafeOffsetComputation.scala:125-170, 312-420`). A prune past it fails
  `LedgerPruningOffsetUnsafeToPrune`, which names the synchronizer, the cause and the last safe
  offset (`P/pruning/PruningProcessor.scala`, `ensurePruningOffsetIsSafe`). A prune past the ledger
  end fails `LedgerPruningOffsetAfterLedgerEnd`.
- **A prune takes a ledger offset and runs in batches.** The Ledger API's
  `ParticipantPruningService.Prune(prune_up_to)` removes "all normal and divulged contracts that
  have been archived before `prune_up_to`", "all transaction events and completions before
  `prune_up_to`", and "all immediately divulged contracts created before `prune_up_to`"
  (`community/ledger-api-proto/.../v2/admin/participant_pruning_service.proto`). The processor
  marks a batch started, prunes it, marks it done, and resumes from the last done mark
  (`PruningProcessor.scala`, `pruneLedgerEvents` and `pruneLedgerEventBatch`); a batch is
  `maxPruningBatchSize` offsets. Per synchronizer it maps the offset to that synchronizer's last
  record time at or before it, and prunes the commitment stores by that time (`pruneSynchronizer`).
  `GetSafePruningOffset(before_or_at, ledger_end)` answers the largest safe offset, or none.
- **A read below the pruned offset fails.** `PARTICIPANT_PRUNED_DATA_ACCESSED`, category
  `InvalidGivenCurrentSystemStateOther` (gRPC `FAILED_PRECONDITION`), carries the earliest readable
  offset as metadata; `PARTICIPANT_PRUNING_IN_PROGRESS` is its sibling
  (`community/ledger/.../RequestValidationErrors.scala:341-360`).
- **Automatic pruning** is a cron expression, a maximum duration and a retention period
  (`D/participant/howtos/operate/pruning/pruning.rst`), on the same processor.
- **Multi-hosted parties.** The documentation says "a participant node only requires
  threshold-many counter-participants to send matching commitments" for a multi-hosted party
  (`pruning.rst`, "Fifth, ..."). Neither processor's code does this at `3694e3f`: the gate above
  filters only by the no-wait list (Q2).

## 3. Decisions proposed

| # | Decision | Canton precedent |
|---|---|---|
| D1 | A prune names a **participant ledger offset** `o` (#260's `ledger_offset`, one counter across every domain). Offsets do not move. | `Prune(prune_up_to)` |
| D2 | `o` is safe only if, on every domain, it is below that domain's **first unsafe offset**, the earliest of four bounds (§4). | `FirstUnsafeOffsetComputation` |
| D3 | The commitment bound: every period of every counter-participant not on the no-wait list that starts before `t` must be matched, and `t` is at most the last checkpoint closed. | `noOutstandingCommitments`, `latestCleanPeriod` |
| D4 | A no-wait list per domain, set and read at run time, stored. | `SetNoWaitCommitmentsFrom` |
| D5 | A prune removes whole transaction trees whose every created contract is consumed at or before `o` or has no hosted stakeholder, never an active contract, never topology, never a contract in transit (§5). | "never removes active contracts", divulged contracts, reassignment data kept |
| D6 | It removes received commitments and periods that end at or before the domain's pruned record time. | "prunes all commitments for timestamps before" |
| D7 | A per-store `pruned_up_to` mark, written before a batch's deletion and again after it; every read below it fails `pruned`. | `markPruningStarted`/`Done`, `PARTICIPANT_PRUNED_DATA_ACCESSED` |
| D8 | A manual `Prune` and `GetSafePruningOffset` first; the schedule later, on the same code path. | `prune`, `find_safe_offset`, `set_schedule` |

## 4. The safe point

### 4.1 Mapping an offset to each domain

For each domain `d` the participant is connected to, `T_d(o)` is the record time of the last update
(transaction or reassignment) on `d` whose `ledger_offset` is at most `o`. Every `transaction` and
`reassignment` record already carries `ledger_offset` and `record_time`
(`crates/altcanton-view/src/pipeline.rs`, `write_projection`; `reassign.rs`). A domain with no
update at or before `o` has nothing to prune and no `T_d`.

### 4.2 The four bounds on a domain

Each bound is a ledger offset `U` on `d`: every update on `d` at `U` or later is unsafe. A domain's
first unsafe offset is the least of them, and the prune fails if `o >= U_d` on any domain.

1. **Commitments (D3).** Let `E_d` be the domain's last checkpoint closed (`acs_state.e_prev`,
   `crates/altcanton-view/src/commitment.rs`). Collect every stored period of every peer not on
   `d`'s no-wait list whose state the request does not accept (default: every state but `Matched`)
   and whose `from_exclusive < E_d`. Walk them from the latest end backwards, as
   `latestCleanPeriod` does: start with `S = E_d`; for each period, latest `to_inclusive` first,
   stop if it ends before `S`, else lower `S` to its `from_exclusive`. `U` is the first update on
   `d` with `record_time >= S`. No checkpoint closed yet means nothing on `d` is safe.
   A peer with no stored period shares no contract here and does not block, as in Canton. Matched
   periods `compact_periods` already dropped are matched, so the walk never needs them.
2. **Deduplication.** `U` is the least `sequence` of an `accepted` `dedup` record on `d` whose `at`
   is inside the deduplication window (7 days by default, `altcanton-participant::dedup`). Such a
   record links its `transaction`, and a resubmitted command is answered with it. Canton's bound is
   by publication time over all offsets; this one is narrower and exact (§11).
3. **Ledger time.** `U` is the first update on `d` with `record_time >= R_d - 2 × tolerance`, where
   `R_d` is the domain's latest record time and `tolerance` its `ledger_time_tolerance`. A contract
   id commits to the contract's creation time (T3), and a new create's ledger time must lie within
   `tolerance` of its record time (L5), so a create whose creation time is older than
   `R_d - tolerance` can never be submitted again. The factor 2 covers a creation stamped `tolerance`
   after its own record time. Without this bound, a pruned contract's id could be recreated by a
   submitter that picks its salt freely, and nothing in the store would refuse the second create
   (§11, Q9).
4. **Ledger end.** `o` must be at most the ledger end, or the prune fails `after_ledger_end`.

Canton's other bounds have no counterpart here, because nothing alt-canton reads after a crash
lives in the history: an apply is one SurrealDB transaction, including its watermark, so there is
no clean-replay point; the commitment state is written after each apply with its own crash mark,
which rebuilds from active contracts only; topology is never pruned; and a `pending` dedup record
is settled from the watermark and its `seen` field, not from a stored transaction (§11).

### 4.3 What the gate reads, and why it may be stale

The gate reads the stored `acs_period` and `acs_state` rows, while the apply worker owns the live
copies (`altcanton-participant::commitment`). The stored rows are at most one apply behind, and
every way they move only makes the gate more permissive later: a period turns `Matched`, and a new
period starts at or after the stored `E_d`. A stale read can therefore only refuse an offset that is
already safe, never allow one that is not. A sabotage row pins this (§10).

## 5. What a prune removes

A **tree** is one `transaction` record with everything reachable from it through `action` and
`consequence` (its `created`, `exercised` and `fetched` nodes), their party edges (`signatory`,
`observer`, `acted`, `choice_observer`) and the `requested` edges into it. A tree is **removable**
at `o` when its `ledger_offset <= o` and each `created` node in it is either:

- **consumed** at or before `o`: a `consumes` edge reaches it from an `exercised` node whose
  `ledger_offset <= o`; or
- **witness-only**: no stakeholder of it is hosted here, so this participant saw it only as a
  witness and will never see its archive (PR 369 records no activation for it). Canton prunes these
  "divulged" contracts by creation offset (Q3).

A contract that is active, unassigned and waiting for its assignment (in transit, #245), or assigned
to another domain is never consumed here, so its tree stays. That is Canton's "never deletes
in-flight reassignments".

A prune at `o` deletes, in batches of offsets (§6):

| Table | Deleted |
|---|---|
| `transaction`, `created`, `exercised`, `fetched` and their edges | every removable tree |
| `reassignment` and its `unassigns`/`assigns` edges | a reassignment at or before `o` whose contract went with a removable tree |
| `deactivation` (PR 369) | rows whose deactivation offset is at or before `o` |
| `acs_received` | rows whose `to_inclusive <= T_d(o)` |
| `acs_period` | each peer's periods whose `to_inclusive <= T_d(o)`, through the apply worker (§6.3) |

It never deletes: `topology_transaction` and its edges, `party`, `counter`, `dedup` (its own window
prunes it), `acs_state`, the digests, `acs_pending` (commitments owed and not yet sent), `active`
(PR 369), and any tree with a contract that is still active.

**Why whole trees.** The decision of 2026-12-04 removes a transaction only when all its contracts
are archived. A tree stays readable as one unit in the store and in SurrealDB Explorer, and no kept
node loses its parent. The cost: a long-lived contract keeps its whole creating transaction alive.
Canton prunes per event and keeps only the active contract's create. §11 names the difference; Q4
asks whether to keep it.

An `exercised` node in a kept tree may lose its `target` and `consumes` edges, when the contract
they reach was created in a removed tree. That happens only below `pruned_up_to`, where no read is
served. SurrealDB deletes a relation when either end is deleted; the build measures this against
4.0.1 before relying on it, and deletes the edges explicitly if not.

## 6. Running a prune

### 6.1 The marks

`counter:['pruned_up_to']` holds two fields, `started` and `done`, both participant offsets.
For each batch, the prune writes `started = batch end`, deletes the batch in one script (one
SurrealDB transaction), then writes `done = batch end`. Reads check `started` (§7), so no read is
ever served a half-pruned range. A node that stopped mid-prune holds `started > done`; the next
`Prune` resumes from `done`, as Canton's `pruneLedgerEvents` resumes from `completedO`, and the
node logs a WARN at start naming both. `started` never goes down.

### 6.2 Batches

A batch is up to `--pruning-batch-size` participant offsets, default 1,000 (Q8). Each batch's
script finds its removable trees with one query per table over the `ledger_offset` indexes, so a
batch's cost follows the history it deletes, not the store's size. One `Prune` call runs its
batches in order; a second call while one runs fails `pruning_in_progress`.

### 6.3 Concurrency with the apply worker

The tree deletion runs beside the apply worker, not inside it. It touches only trees whose every
contract is consumed or witness-only, and the apply loop never writes to such a node again: a
consumed contract cannot be consumed twice, and a later request that names one as an input finds
it unknown, which a confirmer (a participant that must approve a view) refuses since #364 (PR 365,
merged 2026-12-09) as it refused an archived one. The rejection reason changes from inactive to
unknown, and nothing else.

The commitment tables are different: the apply worker holds each peer's periods in memory and
rewrites the peer's `acs_period` row in full after an apply. A deletion from outside would be
undone. So the prune sends the worker one message per domain, `prune_commitments(d, T_d)`, which
the worker runs between two deliveries, as it runs every other hook: it drops the periods that end
at or before `T_d` from memory, saves, and deletes the `acs_received` rows. That closes #268 for a
participant that prunes (Q7).

## 7. Reads after a prune

- `GetUpdates` with `begin_exclusive < started`, `GetUpdateByOffset` below it, `GetUpdateById` of an
  update below it, and `GetActiveContracts` at an offset below it all fail with gRPC
  `FAILED_PRECONDITION`, reason `PARTICIPANT_PRUNED_DATA_ACCESSED`, and the earliest readable
  offset (`started + 1`) in the status details, as Canton does.
- A running `GetUpdates` stream re-reads `started` before each page and fails the same way when its
  cursor has fallen below it, rather than skipping what was deleted.
- `GetLatestPrunedOffsets`, Canton's Ledger API call, answers `started`. Canton's second field, the
  divulged-contracts mark, is the same value here, because one prune removes both.
- The ACS commitment rebuild at start (S2) reads only active contracts, and the conformance and
  reassignment checks read only inputs, which a prune never removes while active. Neither changes.

## 8. The admin API

One gRPC service, `PruningService`, with Canton's call and field names:

- `Prune(prune_up_to, safe_state)` runs §6 after §4 succeeds, and returns when the last batch is
  done. A failure names the domain, the bound (`acs_commitments`, `deduplication`, `ledger_time`,
  `after_ledger_end`) and the largest safe offset.
- `GetSafePruningOffset(before_or_at, ledger_end, safe_state)` answers the largest `o <= ledger_end`
  whose update times are at or before `before_or_at` and that §4 allows, or none. It changes nothing.
- `SetNoWaitCommitmentsFrom(domains, participants)`, `ResetNoWaitCommitmentsFrom(...)`,
  `GetNoWaitCommitmentsFrom(...)`, stored as `acs_no_wait:[domain, participant]`.

`safe_state` is Canton's `SafeToPruneCommitmentState`, `MATCH` by default (Q5). The service sits on
the participant's admin address that #315 adds (its R13), or adds that address if #315 is not built
first. It takes #317's `ParticipantAdmin` right once #317 is built; until then it is as open as every
other participant call, which the PR says (Q6). A `just prune <participant-url> <offset>` recipe and
`just prune-safe <participant-url> <time>` call it.

## 9. Crates and build order

| Crate | Change |
|---|---|
| `altcanton-validation` | `commitment::latest_clean(e, periods, accepted)`: §4.2 (1), pure. |
| `altcanton-view` | `prune` module: the four bounds, removable trees, batch deletion, the marks; reads check `started`; `acs_no_wait`. |
| `altcanton-participant` | `PruningService`; the worker's `prune_commitments` hook; `--pruning-batch-size`. |
| `altcanton-proto` | `pruning.proto`. |
| `altcanton-store` | Schema: `acs_no_wait`, an index on `consumes` by `in.ledger_offset` if the build's measurement needs one. |
| `docs/book` | A `pruning.md` chapter. |

1. **P1, the gate:** `latest_clean`, the four bounds, `GetSafePruningOffset`, the no-wait calls.
   Nothing is deleted yet.
2. **P2, the prune:** removable trees, batches, the marks, the reads' `pruned` error, the worker's
   commitment hook, `Prune`, the `just` recipes and the book chapter. Needs P1 and PR 369.
3. **P3, the schedule** (Canton's `SetSchedule`): its own issue after P2 (Q10).

## 10. Testing

- **`latest_clean` (pure):** Canton's walk on overlapping and nested unclean periods; a peer on the
  no-wait list never blocks; `MATCH_MISMATCH` passes a mismatched period and stops at an
  outstanding one. **Sabotage row:** `>=` to `>` in the commitment bound's `record_time >= S`
  comparison must redden the test with an update stamped exactly `S`.
- **The bounds (store):** an accepted dedup record in the window blocks its offset and one outside
  does not; an update inside `2 × tolerance` of the domain's record time blocks; a prune past the
  ledger end fails `after_ledger_end`; a domain with no checkpoint blocks everything on it.
  **Sabotage row:** a stale read (§4.3): feed the gate periods one apply older and assert it refuses
  at least as much.
- **Removable trees:** a tree with one consumed and one active contract stays; a tree whose last
  contract was consumed at `o + 1` stays; a witness-only tree goes; a contract in transit keeps its
  tree; a non-consuming exercise's tree goes once its contracts are gone; topology, dedup and
  `active` rows survive. Each fixture holds values a dropped condition would change (a consumed
  contract at `o` and at `o + 1`, a witness-only and a stakeholder contract), so a missing clause
  reddens a test. **Sabotage row:** `<=` to `<` in "consumed at or before `o`".
- **Marks and crash:** a prune killed between `started` and `done` (a paused store, `TestServer`'s
  `pause()`) leaves reads refused from `started`, and the next `Prune` finishes from `done`.
- **Reads:** each read in §7 below `started` fails `FAILED_PRECONDITION` with the earliest offset;
  a `GetUpdates` stream across a concurrent prune fails rather than skipping.
- **Commitments:** after a prune, `acs_period` and `acs_received` hold nothing ending at or before
  `T_d`, the worker's next save does not bring them back, and a period still open after `T_d`
  survives.
- **End to end (`altcanton-participant`, one thread):** two participants exchange commitments, one
  archives contracts, prunes after the next matched period, and its ACS, its next commitments and
  both nodes' later transactions are unchanged; a peer that never answers blocks the prune until it
  is put on the no-wait list.

## 11. Canton and limits

**Matches Canton:** the gate's rule and its walk (`latestCleanPeriod`), the no-wait list and the
three safe states, the offset-based `Prune` in batches with started and done marks, pruning the
commitment stores by the domain's record time, the error and its metadata, keeping topology,
reassignment data in transit and active contracts.

**Departures, each named:**

- **The gate is the documented one, not the redesign's code** (Q1). Canton's redesigned processor
  does not consult matched commitments when pruning at `3694e3f`.
- **Whole trees, not single events** (Q4, decided 2026-12-04). A long-lived contract pins its
  creating transaction.
- **No multi-host threshold** (Q2). The documented optimization is absent from Canton's code, and
  the CLAUDE.md rule adopts nothing whose reason the code does not carry.
- **The deduplication bound is per record**, not by publication time over all offsets, because the
  dedup table here is separate from the event graph and only `accepted` records link into it.
- **No in-flight or crash-recovery bound**, because nothing alt-canton reads to recover a submission
  or an apply lives in the pruned history (§4.2).
- **The ledger time bound is ours** (Q9). Canton has no such named cause.

**What the tests cannot catch:**

- A contract id recreated on **another** domain: the ledger time bound uses each domain's own record
  time, and two domains' clocks are not compared. Recreating needs a creation time older than
  `2 × tolerance` before the pruned domain's head; a domain whose clock lags by more than that could
  accept it. It holds today because the demos' domains share one clock; the build files an issue.
- The store-level guard against a second archival (`consumes` unique on `out`) no longer stands
  behind a pruned contract. The confirmers' check (#364) does, as Canton's does.
- Non-repudiation evidence older than `T_d` is deleted. Canton does the same.

## 12. Questions for György

**Q1. Gate on matched commitments, as Canton documents and its legacy processor does, although its
redesigned processor does not yet. Recommended: yes.** It is what the issue and the 2026-12-04
decision ask, and it is the non-repudiation guarantee the documentation promises. Without it, a
prune could delete the history behind an undetected fork.

**Q2. Leave out the multi-host threshold optimization, and file it as an issue. Recommended: yes.**
Canton documents it but its code does not do it. The no-wait list already lets an operator stop a
faulty host from blocking.

**Q3. Prune witness-only contracts by their creation offset, as Canton prunes divulged contracts.
Recommended: yes.** This adds to the 2026-12-04 rule: without it, a tree holding a contract this
participant only witnessed is never pruned, because its archive never arrives here.

**Q4. Keep the whole-tree rule. Recommended: yes, for now.** It is what was decided, and it keeps
every stored tree whole. If a measurement shows long-lived contracts pin much of the history, a
later issue can move to Canton's per-event pruning, keeping only an active contract's `created`
node.

**Q5. Offer Canton's three safe states, `MATCH` by default. Recommended: yes.** `ALL` lets an
operator prune whatever the commitments say, which Canton allows on purpose, and the request names
it explicitly.

**Q6. One `PruningService` on #315's admin address, authorized by #317's `ParticipantAdmin` once
that exists. Recommended: yes.** Canton splits `Prune` between the Ledger API admin service and the
Admin API; one service is simpler and the call names stay Canton's.

**Q7. Close #268 with P2. Recommended: yes.** Canton bounds its period store the same way, by
pruning. A participant that never prunes keeps growing, in Canton as here.

**Q8. Batches of 1,000 offsets, `--pruning-batch-size`. Recommended: 1,000**, measured in P2 and
changed there if one batch's script takes more than about a second.

**Q9. Add the ledger time bound (§4.2, 3). Recommended: yes.** It costs one comparison, and without
it a pruned contract id could be created a second time.

**Q10. The schedule as its own issue after P2. Recommended: yes**, following the 2026-12-04
decision (manual first).

**Q11. Prune a reassignment record only with its contract. Recommended: yes.** Canton keeps its
reassignment store unpruned for now; keeping in-transit ones and dropping those whose contract was
removed is the least that keeps the store bounded.

## 13. Acceptance criteria

- `GetSafePruningOffset` and `Prune` exist with §8's names; a prune past any domain's first unsafe
  offset fails naming the domain, the bound and the largest safe offset, and deletes nothing.
- The commitment bound follows §4.2 (1), the no-wait list is stored and honoured, and the three
  safe states behave as Canton's; tests and a sabotage row pin the boundary.
- A prune deletes exactly §5's removable trees and rows, in batches, with `started` and `done`
  marks; a killed prune resumes; active contracts, contracts in transit, topology and dedup rows
  are never deleted.
- Every read in §7 below `started` fails `FAILED_PRECONDITION` with the earliest readable offset,
  including a stream that a concurrent prune overtakes.
- Received commitments and periods ending at or before `T_d` are gone after a prune and stay gone.
- The end-to-end test in §10 passes, and the book has a pruning chapter.
