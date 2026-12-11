# #254 — Prune a participant's history, gated by ACS commitments

**Issue:** [#254](https://github.com/gyorgybalazsi/alt-canton/issues/254), a participant's store
keeps its whole history.

**Status:** design, 2026-12-09. **György accepted every recommendation on 2026-12-09**: Q1 to Q14
in §12 are decided as recommended. No implementation starts until he has merged it. The scope
decisions György made on 2026-12-04 (issue comment) are taken as given: what a prune removes, that
offsets do not move, a `pruned` error, a manual command first. §12 lists the choices this design
added, Q1 to Q14; Q12 and Q13 are where it changes a decision of that day.
That comment also said to decide the relay's batch retention (#128) in the same piece. György
reversed that on 2026-12-07 (Q6 of the #128 design: build it independently), and #128's R1 to R4
are merged, so this design leaves the relay alone.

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
  (`FirstUnsafeOffsetComputation.scala:125-170, 312-420`). Every registered synchronizer counts
  unless all its connections are inactive (lines 81-110). A prune past it fails
  `LedgerPruningOffsetUnsafeToPrune`, which names the synchronizer, the cause and the last safe
  offset (`P/pruning/PruningProcessor.scala`, `ensurePruningOffsetIsSafe`). A prune past the ledger
  end fails `LedgerPruningOffsetAfterLedgerEnd` (`FirstUnsafeOffsetComputation.scala:128-135`).
- **A prune takes a ledger offset and runs in batches.** The Ledger API's
  `ParticipantPruningService.Prune(prune_up_to)` removes "all normal and divulged contracts that
  have been archived before `prune_up_to`", "all transaction events and completions before
  `prune_up_to`", and "all immediately divulged contracts created before `prune_up_to`"
  (`community/ledger-api-proto/.../v2/admin/participant_pruning_service.proto`). The processor
  marks a batch started, prunes it, marks it done, and resumes from the last done mark
  (`PruningProcessor.scala`, `pruneLedgerEvents` and `pruneLedgerEventBatch`); a batch is
  `maxPruningBatchSize` offsets. Per synchronizer it maps the offset to that synchronizer's last
  record time at or before it, and prunes the commitment stores by that time (`pruneSynchronizer`);
  the same prune also prunes its command deduplication store (`pruneDeduplicationStore`). It never
  prunes reassignment data (`TODO(#2600) Prune the reassignment store`, `pruneSynchronizer`).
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
| D5 | A prune removes whole transaction trees whose every created contract is archived at or before `o` or has no hosted stakeholder; never an active contract, never topology, never a contract in transit, and keeps an archiving exercise as a stub while its target stays (§5). | "never removes active contracts", divulged contracts; contract status kept per contract |
| D6 | It removes received commitments and periods that end at or before the domain's pruned record time. | "prunes all commitments for timestamps before" |
| D7 | One `pruned_up_to` mark per store, in participant offsets, written before a batch's deletion and again after it; every read below it fails `pruned`, checked in the same snapshot as the read. | `markPruningStarted`/`Done`, `PARTICIPANT_PRUNED_DATA_ACCESSED` |
| D8 | A manual `Prune` and `GetSafePruningOffset` first; the schedule later, on the same code path. | `prune`, `find_safe_offset`, `set_schedule` |

## 4. The safe point

### 4.1 Mapping an offset to each domain

For each domain `d` that has an update in the store, whether or not the node still names it with
`--domain` (as Canton counts every synchronizer that is not wholly inactive), `T_d(o)` is the record
time of the last update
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
2. **Deduplication.** `U` is the least `ledger_offset` of a `transaction` that an `accepted`
   `dedup` record on `d` links, among records whose `at` is inside the deduplication window (7 days
   by default, `altcanton-participant::dedup`). `at` is this node's wall clock, as Canton's
   publication time is the participant's own clock, and the window is measured on it; the
   record's `sequence` is a domain offset, so the bound reads the linked transaction's
   `ledger_offset` instead. A resubmitted command inside the window is answered with that
   transaction. Canton's bound is by publication time over all offsets; this one is narrower and
   exact (§11).
3. **Ledger time** (amended by issue #407). `U` on domain `d` is the first update with
   `record_time >= B - tolerance_d`, where `B = min over every domain e this store has applied of
   (R_e - tolerance_e)`, `R_e` is `e`'s latest record time, and `tolerance_e` is the greatest
   `ledger_time_tolerance` `e` has ever held (its genesis value, its live latest, or any stored
   `DomainParameters`, read without folding). A contract id commits to the contract's creation time
   (T3), and a new create's ledger time must lie within `tolerance_e` of its record time (L5), so
   on domain `e` an id whose creation time is below `R_e - tolerance_e` can never be created again.
   A pruned update's contract was created at most `tolerance_d` after the update's record time, so
   it is out of reach on every domain exactly when the update is older than `B - tolerance_d`. With
   one domain this is `R - 2 × tolerance`, the first form of this bound. Without it, a pruned
   contract's id could be recreated by a submitter that picks its salt freely, and nothing in the
   store would refuse the second create (§11, Q9). **Why the least clock and not the latest:** the
   domain whose clock lags most is the one that still accepts an old creation time. **Why the
   greatest tolerance:** a tolerance lowered after a raise does not shrink what a create accepted
   under the raise could reach, and a raise already applied here before the prune is covered. A domain
   whose tolerance cannot be placed makes every update unsafe. The tolerance of a domain no
   `--domain` names (a chain domain included) is read from its stored rows, with the default as
   its genesis value.
4. **Ledger end.** `o` must be at most the ledger end, or the prune fails `after_ledger_end`.

Canton's other bounds have no counterpart here, because nothing alt-canton reads after a crash
lives in the history: an apply is one SurrealDB transaction, including its watermark, so there is
no clean-replay point; the commitment state is written after each apply with its own crash mark,
which rebuilds from active contracts only; topology is never pruned; and a `pending` dedup record
is settled from the watermark and its `seen` field, not from a stored transaction (§11).

### 4.3 What the gate reads, and why it may be stale

The gate reads the stored `acs_period` and `acs_state` rows, while the apply worker owns the live
copies (`altcanton-participant::commitment`). **It reads both, and the no-wait list, in one script,
run as one SurrealDB transaction**, so it sees one save of `save_commitments`, which writes `e_prev`
and the periods together. That save is at most one apply behind, and every way it moves later only
makes the gate more permissive: a period turns `Matched`, and a new period starts at or after the
stored `E_d`. A stale but consistent read can therefore only refuse an offset that is already safe.
Reading `e_prev` and the periods in two scripts would break this: the gate could see a newer `E_d`
without the outstanding period that came with it, and pass an unsafe time. A sabotage row pins it
(§10).

## 5. What a prune removes

**Archival is read from the archiving exercise.** Four readers decide whether a contract is
archived, and all of them look at the exercise that consumed it:

- `altcanton-store::reads::contract_fields` and `commit::check_and_lock` (`array::len(<-consumes)`);
- `altcanton-view::commitment::active_contracts` (the `consumes` edge);
- `altcanton-view::reads::active_contracts`, the read API's ACS at an offset, which reads
  `exercised` records with `consuming = true` at or before the offset.

Deleting the `exercised` node that archived a contract deletes that evidence, its `consumes` edge
with it, and the contract would read as active again: a confirmer would pass it as an input, the
commitment rebuild would count it, and an ACS read would list it. So **a prune keeps an archiving
exercise as a stub while its target's `created` record stays.** When a removable tree holds an
`exercised` node with a `consumes` edge to a contract that this prune does not remove, the prune
deletes the rest of the tree and keeps that one node, with its own fields and only its `consumes`
and `target` edges; its `acted` and `choice_observer` edges go with the tree, and a deletion done
edge by edge must spare the two it keeps. The stub goes in the batch that removes its target's
`created` record, **found by its fields, not its edge**: `consuming = true AND contract_id IN <the
ids this batch removes>` (the `exercised_contract` index), deleted in the same script and before
the `created` records. SurrealDB deletes a relation when either end goes (measured below), so
deleting `created` first would drop the stub's edge and leave it unfindable through the edge.

This changes no schema and no reader: the edge and the `exercised` record are exactly what the four
readers read today, and no event is updated after the fact. A stub sits below `pruned_up_to`, where
no read is served, and keeps only itself: not its transaction, not its siblings, not any contract
its transaction created. (We first considered an `archived_at` field on `created`, which changes a
created event after the fact, and then an `archival` record, which duplicates the `consumes` edge;
György ruled out both on 2026-12-09.)

The fourth reader is the one on main. PR 369 moves the read API's ACS onto its `active` and
`deactivation` tables; a read at `X >= pruned_up_to` then needs no `deactivation` row at or before
the prune, so deleting those rows (below) is safe, and the stub still serves the other three. P2
re-checks this list against whatever has merged.

A **removable contract** at `o` is a `created` record that is either:

- **archived** at or before `o`: a `consumes` edge reaches it from an `exercised` node whose
  `ledger_offset <= o`; or
- **witness-only**: no stakeholder of it is hosted here, so this participant saw it only as a
  witness and may never see its archive (PR 369 records no activation for it), created at or
  before `o`. Canton prunes these "divulged" contracts by creation offset (Q3).

A **tree** is one `transaction` record with everything reachable from it through `action` and
`consequence` (its `created`, `exercised` and `fetched` nodes), their party edges (`signatory`,
`observer`, `acted`, `choice_observer`) and the `requested` edges into it. A tree is **removable**
at `o` when its `ledger_offset <= o` and every `created` node in it is a removable contract. It is
removed except for its stubs.

A contract that arrived by **assignment** has a `created` record and no tree
(`altcanton-view::reassign`, `apply_reassignment_with`). It is removed, with the `reassignment`
records and `assigns`/`unassigns` edges that name it, once it is a removable contract and the
records that name it are at or before `o`. A contract created here and later reassigned is removed
with its tree, together with its reassignment records, under the same condition. Either way, the
stub that archived it goes in the same batch.

A tree kept by a contract that is archived later becomes removable at a later prune, so each prune
also reconsiders the trees still kept below its `o`, and the stubs whose target it now removes. A
tree is kept only by a contract it created itself that is still active.

**Why not "keep the whole archiving tree while the contract stays".** The independent review's
first fix did that, and it chains: if T1 creates a long-lived contract and an asset, T2 transfers
the asset, T3 transfers it again, and so on, then T1 pins T2, T2 pins T3, and one long-lived
contract keeps an unbounded history. A stub cuts the chain: T2 leaves one `exercised` node behind,
and T2's own new asset does not keep T2.

A contract that is active, unassigned and waiting for its assignment (in transit, #245), or
assigned to another domain, is never consumed here, so its records stay. That is Canton's "never
deletes in-flight reassignments".

A prune at `o` deletes, in batches of offsets (§6):

| Table | Deleted |
|---|---|
| `transaction`, `created`, `exercised`, `fetched` and their edges | every removable tree |
| `created` without a tree, `reassignment`, `assigns`, `unassigns` | a removable contract reached by assignment, and its reassignment records |
| `exercised` stubs | a stub left by an earlier prune, in the batch that removes its target |
| `deactivation` (PR 369) | rows whose deactivation offset is at or before `o` |
| `acs_received` | rows whose `to_inclusive <= T_d(o)` |
| `acs_period` | each peer's periods whose `to_inclusive <= T_d(o)`, through the apply worker (§6.3) |

It never deletes: `topology_transaction` and its edges, `party`, `counter`, `dedup` (its own window
prunes it), `acs_state`, the digests, `acs_pending` (commitments owed and not yet sent), `active`
(PR 369), a contract that is still active and has a hosted stakeholder, or its tree.

**Why whole trees.** The decision of 2026-12-04 removes a transaction only when all its contracts
are archived. A tree stays readable as one unit in the store and in SurrealDB Explorer, and no kept
node loses its parent. The cost: a long-lived contract keeps its whole creating transaction alive,
and nothing more. Canton prunes per event
and keeps only the active contract's create. §11 names the difference; Q4 asks whether to keep it.

An `exercised` node in a kept tree may lose its `target` edge, when the contract it reaches was
removed. Below `pruned_up_to` no read is served. Above it, this happens only for a witness-only
contract pruned while still active (Q3), and a read does not notice: an exercised event's template
and stakeholders come from the `exercised` record's own fields (`altcanton-view::reads`,
`EXERCISED_FIELDS`), not from the edge. SurrealDB 4.0.1 deletes a relation when either end is deleted, measured on 2026-12-09 (`DELETE` of
the `in` record and of the `out` record each removed the `consumes` edge), and 4.1.0 still does,
measured on 2026-12-10. It does let `RELATE`
create an edge whose ends do not exist, which counts in `<-consumes` afterwards; the design does not
rely on that.

## 6. Running a prune

### 6.1 The marks

`counter:['pruned_up_to']` holds two fields, `started` and `done`, both participant offsets: one
mark for the whole store, not one per domain as the 2026-12-04 comment said, because the read API
counts in #260's participant offsets, which run across every domain (Q12). For each batch, the
prune commits `started = batch end` in a script of its own, then deletes the batch in one script
(one SurrealDB transaction), then writes `done = batch end`. A read checks `started` inside its own
read transaction (§7), so it sees either the mark moved or every record of the batch still there,
never a half-pruned range. A node that stopped mid-prune holds `started > done`; the next
`Prune` resumes from `done`, as Canton's `pruneLedgerEvents` resumes from `completedO`, and the
node logs a WARN at start naming both. `started` never goes down. The commitment step (§6.3) runs
after the last batch, and a resumed prune runs it again, so a crash between the last `done` and
that step leaves old commitments only until the next prune.

### 6.2 Batches

A batch is up to `--pruning-batch-size` participant offsets, default 1,000 (Q8). Each batch's
script finds its removable trees with one query per table over the `ledger_offset` indexes, so a
batch's cost follows the history it deletes, plus the trees still kept below it (§5), not the
store's size. One `Prune` call runs its
batches in order; a second call while one runs fails `pruning_in_progress`.

### 6.3 Concurrency with the apply worker

The tree deletion runs beside the apply worker, not inside it. It touches only removable trees
and contracts (§5), and the apply loop never writes to such a node again: a consumed contract
cannot be consumed twice, and a later request that names one as an input finds it unknown. A
confirmer (a participant that must approve a view, because it hosts a stakeholder that confirms)
refuses an unknown input since #364 (PR 365, merged 2026-12-09) as it refused an archived one: for
it, only the rejection reason changes, from inactive to unknown. A host that is not a confirmer of
that view never checked the input, before or after a prune. A witness-only contract pruned while
active is the one case where this node's own behaviour changes (Q3).

The commitment tables are different: the apply worker holds each peer's periods in memory and
rewrites the peer's `acs_period` row in full after an apply. A deletion from outside would be
undone. So the prune sends the worker one message per domain, `prune_commitments(d, T_d)`, which
the worker runs between two deliveries, as it runs every other hook: it drops the periods that end
at or before `T_d` from memory, saves, and deletes the `acs_received` rows. That closes #268 for a
participant that prunes (Q7).

## 7. Reads after a prune

- `GetUpdates` with `begin_exclusive < started`, `GetUpdateByOffset` below it, and
  `GetActiveContracts` at an offset below it all fail with gRPC
  `FAILED_PRECONDITION`, reason `PARTICIPANT_PRUNED_DATA_ACCESSED`, and the earliest readable
  offset (`started + 1`) in the status details, as Canton does.
- `GetUpdateById` of a pruned update answers `NOT_FOUND`: once its records are gone nothing maps
  the id to an offset, so the read cannot tell pruned from never existing. Keeping an id-to-offset
  tombstone for every pruned update would grow with the history pruning removes, so we do not.
- **The check runs in the same read transaction as the data it guards.** Every read above, and
  every page of a `GetUpdates` or `GetActiveContracts` stream, is one script run as one
  transaction that reads `started` first and fails when the cursor or offset is below it. A check
  in a script of its own, before the read, would race a batch committed between the two, and the
  page would silently miss the deleted trees (or, for an ACS stream at `X`, the `deactivation` rows
  in `(X, o]`).
- `GetLatestPrunedOffsets`, Canton's Ledger API call, answers `started`. Canton's second field, the
  divulged-contracts mark, is the same value here, because one prune removes both.
- The ACS commitment rebuild at start (S2) reads only active contracts, and the conformance and
  reassignment checks read only inputs, which a prune never removes while active. Neither changes.

## 8. The admin API

One gRPC service, `PruningService`, with Canton's call and field names:

- `Prune(prune_up_to, counter_participants_commitments_state)` runs §6 after §4 succeeds, and returns when the last batch is
  done. A failure names the domain, the bound (`acs_commitments`, `deduplication`, `ledger_time`,
  `after_ledger_end`) and the largest safe offset.
- `GetSafePruningOffset(before_or_at, ledger_end, counter_participants_commitments_state)` answers the largest `o <= ledger_end`
  whose update times are at or before `before_or_at` and that §4 allows, or none. It changes nothing.
- `SetNoWaitCommitmentsFrom(domains, participants)`, `ResetNoWaitCommitmentsFrom(...)`,
  `GetNoWaitCommitmentsFrom(...)`, stored as `acs_no_wait:[domain, participant]`.

`counter_participants_commitments_state` is Canton's `SafeToPruneCommitmentState`, `MATCH` by default (Q5). The service sits on
the participant's admin address that #315 adds (its R13), or adds that address if #315 is not built
first. It takes #317's `ParticipantAdmin` right once #317 is built; until then it is as open as every
other participant call, which the PR says (Q6). A `just prune <participant-url> <offset>` recipe and
`just prune-safe <participant-url> <time>` call it.

## 9. Crates and build order

| Crate | Change |
|---|---|
| `altcanton-validation` | `commitment::latest_clean(e, periods, accepted)`: §4.2 (1), pure. |
| `altcanton-view` | `prune` module: the four bounds, removable trees and their stubs, batch deletion, the marks; reads check `started`; `acs_no_wait`. |
| `altcanton-participant` | `PruningService`; the worker's `prune_commitments` hook; `--pruning-batch-size`. |
| `altcanton-proto` | `pruning.proto`. |
| `altcanton-store` | Schema: `acs_no_wait`. |
| `docs/book` | A `pruning.md` chapter. |

1. **P1, the gate:** `latest_clean`, the four bounds, `GetSafePruningOffset`, the no-wait calls.
   Nothing is deleted yet.
2. **P2, the prune:** removable trees, batches, the marks, the reads' `pruned` error, the worker's
   commitment hook, `Prune`, the `just` recipes and the book chapter. Needs P1 and PR 369.
3. **P3, the schedule** (Canton's `SetSchedule`): its own issue after P2 (Q10).

## 10. Testing

- **`latest_clean` (pure):** Canton's walk on overlapping and nested unclean periods; a peer on the
  no-wait list never blocks; `MATCH_MISMATCH` passes a mismatched period and stops at an
  outstanding one; `ALL` passes every state. **Sabotage row:** `>=` to `>` in the commitment bound's `record_time >= S`
  comparison must redden the test with an update stamped exactly `S`.
- **The bounds (store):** an accepted dedup record in the window blocks its offset and one outside
  does not; an update inside `2 × tolerance` of the domain's record time blocks; a prune past the
  ledger end fails `after_ledger_end`; a domain with no checkpoint blocks everything on it; a domain
  dropped from `--domain` still bounds the prune. A refused prune leaves every table as it was, and
  its error names the domain, the bound and the largest safe offset, which a second `Prune` at that
  offset then accepts. `GetSafePruningOffset` answers that same offset, answers none when
  `before_or_at` precedes every safe update, and never answers past `before_or_at`. The no-wait
  list survives a restart. **Sabotage row:** split the gate's read into two scripts, `e_prev` after
  the periods, with an apply landing between them (§4.3); the test that a new outstanding period
  blocks must redden.
- **Removable trees:** the review's case: T1 creates C1 (active) and C2, T2 consumes C2 and creates
  nothing; T2 goes except its stub, T1 stays, and C2 still reads as archived to all four readers
  (status, commitment rebuild, an ACS read at `o`). **Sabotage rows:** delete the stub with its
  tree, and, separately, keep the stub but delete its `consumes` edge; each must redden (the ACS
  read depends on the stub's fields, the other three on its edge). A target pruned in a later prune
  takes its stub with it, and no `exercised` node is left whose target is gone. The chain case: T1 creates a long-lived C1 and an asset, T2 and T3 each
  transfer the asset; after a prune past T3, T1, the asset's live copy, and one stub for the
  archive of T1's asset remain. When C1 is archived and pruned later, T1 and that stub go too. A tree with one consumed and one active contract stays; a tree whose last
  contract was consumed at `o + 1` stays; a witness-only tree goes; a contract in transit keeps its
  tree; a non-consuming exercise's tree goes once its contracts are gone; topology, dedup and
  `active` rows survive; an archived contract that arrived by assignment goes with its reassignment
  records. Each fixture holds values a dropped condition would change (a consumed
  contract at `o` and at `o + 1`, a witness-only and a stakeholder contract), so a missing clause
  reddens a test. **Sabotage row:** `<=` to `<` in "consumed at or before `o`".
- **Marks, batches and crash:** a prune at `--pruning-batch-size 2` over ten offsets runs five
  batches and ends with `started = done = o`; a prune killed between `started` and `done` (a paused
  store, `TestServer`'s `pause()`) leaves reads refused from `started`, and the next `Prune`
  finishes from `done` and runs the commitment step.
- **Reads:** each read in §7 below `started` fails `FAILED_PRECONDITION` with the earliest offset;
  a `GetUpdates` stream and a `GetActiveContracts` stream across a concurrent prune fail rather than
  skipping. **Sabotage row:** move the `started` check into a script of its own before the page,
  and hold a batch's commit between the two (a paused store); the stream test must redden.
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
commitment stores by the domain's record time, the error and its metadata, keeping topology and
active contracts, and counting every domain the store has used.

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
- **Reassignment records are pruned with their contract** (Q11). Canton prunes no reassignment
  data at all yet (`TODO(#2600)`).
- **One `pruned_up_to` mark for the store**, as Canton's participant has, rather than the
  per-domain mark of 2026-12-04 (Q12).
- **A witness-only contract that is still active is pruned** (Q3), as Canton prunes a divulged one.
  This node's later commands that use it fail as unknown, and a later witnessed exercise of it has
  no `target` edge in the store. A host never gains a stakeholder of such a contract later, because
  piece 6's H6 fixes a party's hosts at its creation, so no commitment digest needs it again.

**What the tests cannot catch:**

- A contract id recreated after the prune, in two ways the bound cannot reach (#407, filed as
  #457): a tolerance **raised after** the prune, which widens what a later create may carry, and a
  domain this store has **never applied anything from**, whose clock may lag by any amount. Both
  need a horizon the confirmer enforces, which is a protocol decision. A dropped domain whose
  genesis set a tolerance above the default and never stored it is read as the default (no genesis
  built today sets one); a domain
  that was ever configured stores every `DomainParameters` it folds, so only a genesis value can
  be missed.
- A contract that **arrived by assignment** carries its origin domain's creation time, so the
  premise that a pruned update's contract is at most `tolerance_d` newer than the update does not
  hold for it: an origin domain whose clock leads can stamp a creation time past the bound (#457).
- A second archival of a contract whose record was pruned is refused only by the confirmers'
  check (#364), as in Canton; while the contract's record stays, its stub's `consumes` edge refuses
  it at the store too.
- Non-repudiation evidence older than `T_d` is deleted. Canton does the same.

## 12. Questions for György, decided 2026-12-09 as recommended

**Q1. Gate on matched commitments, as Canton documents and its legacy processor does, although its
redesigned processor does not yet. Decided: yes.** It is what the issue and the 2026-12-04
decision ask, and it is the non-repudiation guarantee the documentation promises. Without it, a
prune could delete the history behind an undetected fork.

**Q2. Leave out the multi-host threshold optimization, and file it as an issue. Decided: yes.**
Canton documents it but its code does not do it. The no-wait list already lets an operator stop a
faulty host from blocking.

**Q3. Prune witness-only contracts by their creation offset, as Canton prunes divulged contracts.
Decided: yes.** This adds to the 2026-12-04 rule: without it, a tree holding a contract this
participant only witnessed is never pruned, because its archive never arrives here. Its costs, named
in §11: a command this node submits that uses such a contract fails as unknown, as it does in
Canton once a divulged contract is pruned (explicit disclosure, #316, is the way to use it), and a
later witnessed exercise of it has no `target` edge here. The alternative keeps such trees for
ever.

**Q4. Keep the whole-tree rule. Decided: yes, for now.** It is what was decided, and it keeps
every stored tree whole. If a measurement shows long-lived contracts pin much of the history, a
later issue can move to Canton's per-event pruning, keeping only an active contract's `created`
node.

**Q5. Offer Canton's three safe states, `MATCH` by default. Decided: yes.** `ALL` lets an
operator prune whatever the commitments say, which Canton allows on purpose, and the request names
it explicitly.

**Q6. One `PruningService` on #315's admin address, authorized by #317's `ParticipantAdmin` once
that exists. Decided: yes.** Canton splits `Prune` between the Ledger API admin service and the
Admin API; one service is simpler and the call names stay Canton's.

**Q7. Close #268 with P2. Decided: yes.** Canton bounds its period store the same way, by
pruning. A participant that never prunes keeps growing, in Canton as here.

**Q8. Batches of 1,000 offsets, `--pruning-batch-size`. Decided: 1,000**, measured in P2 and
changed there if one batch's script takes more than about a second.

**Q9. Add the ledger time bound (§4.2, 3), as an explicit exception to the CLAUDE.md rule.
Decided: yes.** The rule adopts no decision whose reason is absent from Canton's code, and
Canton's code names no such cause, so this needs your exception. It costs one comparison, and
without it a submitter that picks its salt freely could create a pruned contract id a second time,
which nothing in the store would refuse. The alternative is to accept that gap as Canton does.

**Q10. The schedule as its own issue after P2. Decided: yes**, following the 2026-12-04
decision (manual first).

**Q11. Prune a reassignment record with its contract. Decided: yes.** This departs from
Canton, which keeps all reassignment data for now. Without it, every contract that arrived by
assignment stays for ever, archived or not, and the GDPR reason for pruning is unmet for it.
In-transit contracts are never removed, because they are not consumed.

**Q12. One `pruned_up_to` mark for the whole store, in participant offsets, instead of one per
domain. Decided: yes.** The 2026-12-04 comment said per domain, before #260 gave the read API
one offset across every domain. Canton's participant also has one pruning offset. A per-domain
mark would let a read cross a pruned range on one domain and an intact one on another.

**Q13. Leave the relay alone. Decided: yes.** The 2026-12-04 comment said to decide #128 in the
same piece; the #128 design's Q6 (2026-12-07) reversed that, and its R1 to R4 are merged.

**Q14. Keep an archiving exercise as a stub while its target contract stays. Decided: yes** (György, 2026-12-09).
It keeps archived status where the four readers read it today, with no schema change and no
update of any event, and it does not chain. The alternatives were an `archived_at` field on
`created` (changes an event after the fact) and an `archival` record (duplicates the `consumes`
edge); you ruled out both on 2026-12-09. Separately: reassignment already updates `domain`,
`reassigned_to` and `reassignment_counter` on `created` today, outside this design; moving those
into appended facts would be its own issue.

## 13. Acceptance criteria

- `GetSafePruningOffset` and `Prune` exist with §8's names; a prune past any domain's first unsafe
  offset fails naming the domain, the bound and the largest safe offset, and deletes nothing.
- The commitment bound follows §4.2 (1), the no-wait list is stored and honoured, and the three
  safe states behave as Canton's; tests and a sabotage row pin the boundary.
- A prune never makes an archived contract read as active, to any of the four readers: the
  archiving exercise stays as a stub until its target is removed.
- A prune deletes exactly §5's removable trees and rows, in batches, with `started` and `done`
  marks; a killed prune resumes; active contracts, contracts in transit, topology and dedup rows
  are never deleted.
- Every read in §7 below `started` fails `FAILED_PRECONDITION` with the earliest readable offset,
  including a stream that a concurrent prune overtakes.
- Received commitments and periods ending at or before `T_d` are gone after a prune and stay gone.
- The end-to-end test in §10 passes, and the book has a pruning chapter.
