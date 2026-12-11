# #401 — A contract journal per domain, as Canton keeps one per synchronizer

**Issue:** [#401](https://github.com/gyorgybalazsi/alt-canton/issues/401). Stage 1 is
[PR 424](https://github.com/gyorgybalazsi/alt-canton/pull/424). It stops reassignments from changing
`created`, and reads a contract's place off its `reassignment` records at read time. This design
is stage 2: Canton's own shape, one indexed change log per domain. György asked for it on
2026-12-10 ("do as canton does"), after PR 424 named two departures from Canton and the cost of
deciding at read time.

**Status:** design, revised after an independent review (§9). György took the recommended answer
to every question, Q1 to Q8 (§8), on 2026-12-10.

**Sources.** The repository was read at `dd6be20` (main) and PR 424's head `1a1edc9`. Canton was
read on 2026-12-10 at `digital-asset/canton` `3694e3f`:

- `community/participant/src/main/scala/com/digitalasset/canton/participant/store/ActiveContractStore.scala`:
  the store's contract, the change kinds (`Create`, `Add`, `Archive`, `Purge`, `Assignment`,
  `Unassignment`), the statuses (`Active`, `Archived`, `Purged`, `ReassignedAway`) and the
  warnings (`AcsWarning`).
- `.../participant/store/db/DbActiveContractStore.scala`: the table `par_active_contracts`, the
  latest-state query (`fetchStatesFromDb`), and the consistency checks
  (`checkReassignmentCountersShouldIncrease`, `checkActivationsDeactivationConsistency`,
  `checkIdempotence`).
- `.../participant/store/ActivationsDeactivationsConsistencyCheck.scala`: which irregularities
  are reported.
- `community/app-base/.../config/CantonConfig.scala`: `enableAdditionalConsistencyChecks`, false
  by default. The comment there says the checks "will degrade performance".
- `.../protocol/submission/routing/RoutingSynchronizerStateFactory.scala`
  (`getSynchronizersOfContracts`) and `ContractsSynchronizerData.scala`: how the router finds a
  contract's synchronizer.

## 1. Problem

A participant reads one stream per domain. Every validation check asks the store one
participant-wide question: `LedgerStore::contract_info(id)` returns a status, one domain and one
counter. Before PR 424, the answer came from three fields on `created` that each reassignment
rewrote. After PR 424, it comes from a SurrealQL block, `latest_move`, that decides the place
on every read by walking the contract's `unassigns` and `assigns` edges.

That has three costs, which PR 424 measured on 10,000 contracts:

- the commitment's contract list went from 67–71 ms to 159–165 ms;
- the start-up in-transit listing went from 194–212 ms to 553 ms;
- the snapshot of 100 ids went from 6.4 ms to 9.4 ms.

It also departs from Canton in two ways:

- **One place per participant, not one state per synchronizer.** Canton's conflict detection
  and its router never ask where a contract is: each synchronizer asks its own active contract
  store (ACS) whether the contract is active there. The participant-wide questions (does the
  contract exist, who are its stakeholders, is it active for the Ledger API) go to other stores,
  the contract store `par_contracts` and the indexer.
- **A rule built for this code, not Canton's.** `latest_move` breaks ties by when the participant
  applied each half (`ledger_offset`), which replays piece 2c's write rule rather than anything
  Canton does.

## 2. What Canton does

**One journal per synchronizer, append-only.** `par_active_contracts` holds one row per change,
keyed `(synchronizer_idx, contract_id, ts, repair_counter, change)`, where `change` is activation
or deactivation. The other columns are `operation` (`create`, `add`, `archive`, `purge`,
`assign`, `unassign`), `reassignment_counter` and `remote_synchronizer_idx` (the source of an
assignment, the target of an unassignment).

- **Time of change** is `(ts, repair_counter)`, where `ts` is the timestamp of the confirmation
  request on that synchronizer.
- **A row is never updated, and a write is idempotent.** The Scaladoc says "Updates must be
  idempotent" (`ActiveContractStore.scala` l.42); the insert is `on conflict do nothing`, with a
  warning only when the stored row's operation differs.
- **Pruning** (`doPrune`, `DbActiveContractStore.scala` ~l.650) deletes, for each contract, every
  row up to its latest deactivation (archive or unassignment) at or before the prune time.

**The state on a synchronizer is its newest change there.** `fetchStatesFromDb` takes, for each
contract, the row first in the order `ts desc, repair_counter desc, change asc`. So when an
activation and a deactivation share one time of change, the deactivation wins. The
`ActiveContractStore` Scaladoc says the same: a contract created or assigned and then archived or
unassigned at the same time of change is `Archived` or `ReassignedAway`.

The resulting status is one of:

- `Active(counter)` after a create or an assignment;
- `Archived`;
- `ReassignedAway(target, counter)` after an unassignment.

A contract that has no row on a synchronizer is unknown there. The Scaladoc of `ReassignedAway`
is explicit that it says nothing about any other synchronizer: "this state does not imply … the
contract now resides on the target synchronizer".

**The router asks each synchronizer in turn.** `getSynchronizersOfContracts` walks the connected
synchronizers that are ready for submission, and asks each one's request tracker for the
contract's approximate state, which includes changes still in flight. The first synchronizer that
reports it active or archived is the one the router uses. A contract none reports is treated as
possibly divulged and left out.

**Irregularities are warnings, and they are off by default.** With
`enableAdditionalConsistencyChecks` set, every write is followed by checks that report each of
the following as an `AcsWarning`, which is logged and never fails the write:

- `SimultaneousActivation` / `SimultaneousDeactivation`: two different changes of one kind at one
  time of change;
- `DoubleContractCreation` / `DoubleContractArchival`;
- `ReassignmentCounterShouldIncrease`: the counter does not rise with the time of change, checked
  against the newest earlier change and the oldest later one.

The flag defaults to false, because the checks "will degrade performance".

**A second assignment is rejected, but not by the ACS.** The assignment's validation refuses a
reassignment the target has already completed (`ReassignmentCompleted` → `AssignmentCompleted`
in the reassignment store, `protocol/reassignment/AssignmentValidation.scala`), and the conflict
detector's `checkFree` on the target refuses an assignment of a contract that is not free there
(`AssignmentProcessingSteps.scala` ~l.445).

**Correction to PR 424 and the thread.** PR 424 says Canton reports a second assignment at one
counter as an ACS irregularity. The ACS warning exists only with the flag set; what stops a
second assignment in production Canton is the reassignment store and `checkFree` above. Two
assignments of one contract to two different synchronizers land in two journals, and no ACS
check compares across journals.


## 3. Design

### 3.1 The journal

Add one table, `contract_change`, Canton's `par_active_contracts` (Q8 asks whether to extend
#338's activation facts instead):

| Field | Meaning |
|---|---|
| id | `[domain, contract_id, toc, kind]`, natural key |
| `domain` | the domain whose stream carried the change |
| `contract_id` | |
| `toc` | the time of change: the sequence on `domain` at which the change applied (Q2) |
| `kind` | `'d'` for a deactivation, `'a'` for an activation. In the descending read of §3.2, `'d'` comes before `'a'` at a shared `toc`, which gives Canton's `change asc` result: a deactivation wins |
| `operation` | `create`, `archive`, `assign` or `unassign` |
| `counter` | the reassignment counter; for an archive, the counter it was active at |
| `remote` | the source of an assignment, the target of an unassignment, `NONE` otherwise |
| `ledger_offset` | the participant offset of the write, for pruning and the read API |

The fields are `READONLY` in the schema, so the store itself refuses an update, not only a test.
An index on `[domain, operation, contract_id]` serves the in-transit listing.

- **Each write that changes activeness on a domain appends its rows in the same transaction**:
  a create the store keeps, a consuming exercise of a held contract (one bulk `INSERT` per
  apply, as #292 writes every table), and each reassignment half. Layer 1's commit path
  (`altcanton-store::commit`) appends rows under the domain `local` the same way.
- **A write is idempotent, as Canton's is.** A row whose key already holds an identical row is
  skipped. A row whose key holds a different operation fails the write, because at one key that
  can only be a corrupt replay; Canton warns there instead (§4).
- **The held rule is the one `link_target_if_held` already applies**
  (`altcanton-view::pipeline`): a create gets a row on every participant that stores it. A
  contract created only for a witness never learns of its archive, so its row stays an
  activation forever. That is harmless for the checks (no view of this node's will ever consume
  it as a stakeholder) but not for counting: the commitment and the router read only contracts
  with a hosted stakeholder, through `created`'s party edges, as today. Canton's ACS holds only
  stakeholder contracts; this is a named departure (§4).
- **An unassignment of a contract this store never held** writes its `reassignment` record, as
  now, and no row. An assignment that brings a contract into the store writes its row.

### 3.2 Two lookups, as Canton has two stores

Canton answers two different questions from two stores: the contract store (`par_contracts`:
does the contract exist, what are its stakeholders) and the per-synchronizer ACS (is it active
here, at what counter). Today's `LedgerStore::contract_info(id)` answers both. The design splits
it (Q1):

- `contract(id) -> Option<ContractFacts>`: participant-wide. Signatories, observers, the domain it
  entered this store on. Read off `created`, which never changes.
- `activeness(id, domain) -> Activeness`: per domain, from the journal's newest row on that
  domain: `Active { counter }` after a create or an assignment, `Archived` after an archive,
  `ReassignedAway { target, counter }` after an unassignment, `Unknown` with no row.

Every caller then asks the question it means:

| Caller | Asks |
|---|---|
| duplicate-create gate (`pipeline.rs` ~189, ~458) | `contract`: ids are global, so a contract held on any domain is a duplicate |
| `link_target_if_held` (`pipeline.rs` ~856) | `contract` |
| signatories and observers in `authorization.rs`, `consistency.rs`, `projection.rs`, `locks.rs` | `contract` |
| §9's checks and the snapshot (`snapshot_for`, `view.rs` `ContractIndex`, `checks.rs` `LayeredStore`) | `activeness` on the view's domain; `check_view_domain` goes away (Q3) |
| nullifiers (`nullifier.rs:46`) | `activeness` on the view's domain, for its counter |
| reassignment, `reassignment_state` | `activeness` on source and target, §3.3 |
| submission-time interpretation (`resolve_contract`'s `active`, `store_reader.rs`, `reader.rs` `InMemoryContracts`) | participant-wide "active somewhere": #338's `active` record, the indexer's view, as Canton's command interpretation reads the participant-wide index |
| the router and its input rules (`request.rs` `input_domains`, R10 `InTransit`, disclosure's `Stale`) | `activeness` on each domain, §3.4 |
| the commitment's contracts on d | the journal range on d, joined to `created`'s party edges for the H4 party filter |
| the in-transit listing and #245's assigner (`auto_assign.rs`) | the `unassign` index per domain; the assigner pages each domain in turn |
| the demos (`demo_network.rs:893`, `demo_multihost.rs:256`) | whichever they print |

The fakes that implement `LedgerStore` move to the two traits: testkit's `FakeStore`, and the
test stores in `confirm.rs`, `domain_check.rs`, `view_checks.rs`, `locks.rs`, `consistency.rs`,
`authorization.rs` and `projection.rs`.

### 3.3 Reassignment

- **An unassignment** reads the source, and must find the contract `Active` there at the
  counter it names.
- **An assignment at counter n is valid only when the target reads `Unknown`, or
  `ReassignedAway` at a counter below n, and the target has not completed its
  `reassignment_id` before.** Anything else is rejected, as Canton's `AssignmentValidation`
  (reassignment completed) and `checkFree` do. This closes two cases an "is the newest row an
  activation" rule would miss: an assignment replayed after the contract was archived on the
  target, and one replayed after the contract moved on to a third domain.
- **An assignment applied before its unassignment** (2c allows it) makes the contract active on
  both domains until the unassignment applies on the source and reads `ReassignedAway` there.
  The journals record exactly that; the router's rule (Q5) handles the window.

### 3.4 The router

The router asks each domain for each input, in the router's own ranking (priority, then the
reassignments needed, then id), and stops at the first domain where the input is `Active` or
`Archived`, as `getSynchronizersOfContracts` does (Q5). An input that reads `ReassignedAway`
everywhere and `Active` nowhere is in transit (R10). The router reads committed rows only;
Canton's request tracker also sees changes in flight (§4).

### 3.5 Irregularities (Q4)

Behind a participant flag, `--additional-consistency-checks`, off by default as Canton's is, each
apply that writes journal rows checks them against their neighbours on the same domain. It logs
one WARN event per irregularity, with the node, the contract, both times of change and the kind,
and never fails the apply. The kinds are Canton's: simultaneous activation or deactivation,
double creation or archival, and a counter that does not rise with the time of change, plus
`checkIdempotence`'s differing operation at one key. The tests turn the flag on.

### 3.6 Pruning (#254)

P2 deletes, for each contract on a domain, every journal row up to its latest deactivation at
or before the prune point, as `doPrune` does. A pruned archived contract then reads `Unknown`
on that domain, as in Canton; the contract store (`created`, under #254's stub rule) still
answers `contract`. A contract in transit keeps its unassignment row, so D5's "never prune a
contract in transit" reads the journal. The build amends `docs/design/254-pruning.md` to say so.

### 3.7 What PR 424 leaves behind

`latest_move` and `Placement` go away, and so does PR 424's two-part commitment query. The
`reassignment` records and their `unassigns` / `assigns` edges stay: the explorer and the read
API read them. `created.domain` keeps the meaning PR 424 gave it: the domain where the contract
entered this store.

### 3.8 Stores written before this (Q6)

A store that holds `created` records and no `contract_change` record is refused at startup,
naming the wipe, as #338 refused stores without activation facts. Demo databases are in memory,
so a restart is enough.

## 4. Departures from Canton

- **The time of change is the domain's sequence**, not a timestamp and repair counter. This repo
  has no repair service, and the domain's order is total.
- **No `Add` or `Purge` operations.** They serve Canton's repair service, which this repo lacks.
- **The journal lives in each participant's one database**, keyed by domain, rather than in one
  table partitioned by synchronizer index. The effect is the same.
- **A differing row at one key fails the write**; Canton skips it and warns. A replay that
  disagrees with what was applied is corruption here, and the node stops rather than diverge.
- **Witness-only contracts get rows** (§3.1); Canton's ACS holds stakeholder contracts only.
  Readers that count filter by hosted stakeholder.
- **The router ranks domains by priority**, not Canton's order of connected synchronizers, and
  reads committed rows, not the request tracker's in-flight states.
- **A new table**, against the 2026-12-09 preference for existing records quoted in #401. The
  reason is Canton's shape and its cost (§5); Q8 offers the alternative.

## 5. Cost

| Read | Before PR 424 (10k contracts) | PR 424 | Expected here |
|---|---|---|---|
| one contract's state | 2 field reads | 2 edge walks + 4 subqueries | a range read of the contract's rows on d, then a top-1 sort (`RecordIdScan`, `Sort [keep: 1]` in 4.0.1's EXPLAIN): cost grows with the contract's changes on d, few in practice |
| the commitment's contracts on d | scan of all `created`, 67–71 ms | 159–165 ms | scan of d's journal range plus the party join; grows with d's history until pruning |
| the in-transit listing | scan of all `created`, 194–212 ms | 553 ms | the `[domain, operation]` index plus one state read each |
| snapshot of 100 ids | 6.1–6.4 ms | 9.4–9.9 ms | 100 state reads |

**The write grows** by one row per kept create and per archive. #292's bulk `INSERT` writes them
in one statement per apply. `store_throughput` measures it.

## 6. Risks

- **The lookup split reaches about 25 files across seven crates** (validation, execution, store,
  view, ledger, testkit, participant), every fake store, two demos and four book chapters
  (`several-synchronizers.md`, `reassignment.md`, `transaction-lifecycle.md`'s `wrong_domain`,
  `concepts/graph-store.md`). Every test that seeds a contract by hand must seed its journal row.
- **On-disk format.** A new table and a startup refusal. Each build PR gets two reviewers.
- **The checks' semantics move.** A contract known only on another domain stops being a
  `wrong_domain` rejection and becomes `Unknown` on this one (Q3).
- **Two activeness structures.** #338's `active`/`deactivation` (offset order, stakeholder hosts
  only) and the journal (domain order). Q8 decides which; if both stay, a test checks that they
  agree at quiescence.

## 7. Stages and acceptance criteria

- **J1. The journal is written.** The table, the writes on every path (view apply, reassignment,
  Layer 1 commit), the startup check. No reader changes.
  - Every write path appends the expected rows; an update of a row is refused by the schema.
  - A replay of an apply writes nothing new; a differing row at one key fails the write.
- **J2a. The lookup is split.** `contract` and `activeness`, every caller in §3.2's table except
  the router, the commitment and the listing. `latest_move`'s use in checks goes.
  - A create and an archive in one transaction read `Archived` (shared toc).
  - Both replayed-assignment cases of §3.3 are rejected.
  - An assignment applied before its unassignment: active on both, then `ReassignedAway` on the
    source.
  - A duplicate create of a contract held on another domain is refused, not a store failure.
  - Restart and replay leave every state unchanged.
- **J2b. The router, the commitment and the listing read the journal.** `latest_move` and
  `Placement` are removed.
  - The router picks the first domain where an input is active (Q5) and refuses an in-transit
    input.
  - Commitments match before and after on the reassign tests; the cost test runs before and
    after, against both pre-424 and 424, with the numbers in the PR and the CHANGELOG.
- **J3. The consistency checks behind the flag**, with one test per warning kind.

Sabotage rows: swap `'d'` and `'a'`; flip `<` to `<=` in the assignment's counter rule; drop the
completed-`reassignment_id` check.

## 8. Questions

All eight were decided as recommended (György, 2026-12-10).

**Q1. Should the lookup split into a participant-wide contract lookup and a per-domain
activeness lookup?** Recommended: yes, as Canton splits its contract store from its ACS. A single
per-domain `contract_info(id, domain)` would make the duplicate-create gate and the stakeholder
lookups wrong for a contract held on another domain.

**Q2. What is the time of change?** Recommended: the sequence on the change's own domain at which
the change applied. Each domain's order is total, so this is Canton's `ts` without its repair
counter. The alternative, the participant's `ledger_offset`, mixes domains, which Canton's per-
synchronizer journals never do.

**Q3. Is a contract held on another domain unknown here?** Recommended: yes, as in Canton. A
contract with no change on d is `Unknown` on d, and `check_view_domain` is removed. #364 already
makes a confirming stakeholder host reject a contract it does not hold on d; a confirming host
that is not a stakeholder accepts it, as in Canton. The alternative keeps today's `wrong_domain`
rejection, stricter than Canton, as a named departure.

**Q4. Should the irregularity checks be on by default?** Recommended: off by default, behind
`--additional-consistency-checks`, as Canton has them, with the tests and demos turning them on.
The alternative turns them always on, at about two extra range reads per row written.

**Q5. What if the router finds an input active on two domains?** This can happen when an
assignment applied before its unassignment. Recommended: the first domain, in the router's
existing ranking, where the input is active, as `getSynchronizersOfContracts` takes the first
synchronizer that reports the contract active.

**Q6. Refuse a store written before this, or rebuild its journal?** Recommended: refuse at
startup and name the wipe, as #338 did. The demo databases are in memory. The alternative rebuilds
the journal at bootstrap from `created`, `consumes` and the `reassignment` records, the only
migration code the repository would hold.

**Q7. Should PR 424 merge first?** Recommended: yes, as stage 1 (`Part of #401`). It makes
`created` immutable now, and its tests of 2c's arrival orders carry over to J2. The alternative
closes PR 424 and builds from main, which saves reviewing `latest_move`, which J2b deletes.

**Q8. A new journal, or #338's activation facts extended?** #338's `active`/`deactivation`
records are already per-domain activation facts, keyed `[contract, domain, offset]`, ordered by
the participant offset under R6, and open only for stakeholder hosts. Recommended: the new
journal, as Canton keeps its per-synchronizer ACS apart from the indexer's activation tables,
with #338's records staying the read API's and a test that the two agree at quiescence. The
alternative adds a domain-sequence key and the reassignment counter to #338's records and reads
both uses from them: no new table, which #401's issue text prefers, but one structure under two
orderings.

## 9. Review

One independent review (2026-12-10) checked the Canton claims against `3694e3f`, ran the key's
range reads against SurrealDB 4.0.1, and grepped every caller. Its findings and their status:

| Finding | Status |
|---|---|
| B1: "newest row is an activation" lets a replayed assignment revive an archived contract, or make it active on two domains | Fixed: §3.3 takes Canton's rule (target free, reassignment not completed), with tests in J2a |
| B2: one per-domain lookup breaks the duplicate-create gate, held check, submission-time `active` and stakeholder lookups | Fixed: §3.2 splits the lookup as Canton splits its stores; Q1 rewritten |
| Canton claims overstated (never asks where; production reports nothing; pruning rule) | Fixed in §1 and §2 |
| Unnamed departures (idempotence, router order and in-flight states, `Add`/`Purge`, new table) | Named in §4 |
| Missed callers, fakes, demos, book chapters, Layer 1 writes, seven crates | Listed in §3.2 and §6 |
| Pruning not covered | §3.6 |
| Overlap with #338 should be a question | Q8 |
| Cost claims optimistic | §5 corrected; J2b measures against both baselines |
| Held rule implicit | §3.1 |
| Stages lack criteria; J2 too large | §7: criteria, tests, J2 split, sabotage rows |
| Nits (`'d'` wording, snapshot range, `checkIdempotence`, Q3 note) | Fixed |
