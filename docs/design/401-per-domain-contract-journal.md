# #401 — A contract journal per domain, as Canton keeps one per synchronizer

**Issue:** [#401](https://github.com/gyorgybalazsi/alt-canton/issues/401). Stage 1 is
[PR 424](https://github.com/gyorgybalazsi/alt-canton/pull/424). It stops reassignments from changing
`created`, and reads a contract's place off its `reassignment` records at read time. This design
is stage 2: Canton's own shape, one indexed change log per domain. György asked for it on
2026-12-10 ("do as canton does"), after PR 424 named two departures from Canton and the cost of
deciding at read time.

**Status:** design. Q1 to Q7 (§8) await György.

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

- **One place per participant, not one state per synchronizer.** Canton never asks where a
  contract is. Each synchronizer asks its own store whether the contract is active there.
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
- **A row is never updated.** Pruning deletes the rows of archived contracts.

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

**The router asks each synchronizer in turn.** `getSynchronizersOfContracts` asks every connected
synchronizer's request tracker for the contract's approximate state. The first synchronizer that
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

**Correction to PR 424 and the thread.** PR 424 says Canton reports a second assignment at one
counter as an irregularity. That holds only with the flag set; a production Canton reports
nothing. Also, two assignments of one contract to two different synchronizers land in two
journals. Each makes the contract active on its own synchronizer, and no check compares across
journals.

## 3. Design

### 3.1 The journal

Add one table, `contract_change`, Canton's `par_active_contracts`:

| Field | Meaning |
|---|---|
| id | `[domain, contract_id, toc, kind]`, natural key |
| `domain` | the domain whose stream carried the change |
| `contract_id` | |
| `toc` | the time of change: the sequence on `domain` at which the change applied (Q2) |
| `kind` | `'d'` for a deactivation or `'a'` for an activation. `'d'` sorts first, so a key range read in reverse yields the deactivation first at a shared `toc`, matching Canton's `change asc` |
| `operation` | `create`, `archive`, `assign` or `unassign` |
| `counter` | the reassignment counter; for an archive, the counter it was active at |
| `remote` | the source of an assignment, the target of an unassignment, `NONE` otherwise |
| `ledger_offset` | the participant offset of the write, for pruning and the read API |

- **Each write that changes activeness on a domain appends its rows in the same transaction:**
  a witnessed create or a witnessed consuming exercise of a held contract (one bulk `INSERT` per
  apply, as #292 writes every table), and each reassignment half. A row is never updated.
  `INSERT` carries no `IGNORE`, so a second write of one key fails the write, as a second
  `consumes` does.
- **Only a held contract gets rows, as today.** A create gets a row on every participant that
  stores it. An unassignment of a contract this store never held writes its `reassignment`
  record, as now, and no row. An assignment that brings a contract into the store writes its row.
- **The key is the index.** "The newest change of c on d" is a reverse range read over
  `contract_change:[d, c, ..]` with `LIMIT 1`. That is one index seek, the same cost as reading a
  field off `created`.

### 3.2 Reads ask a domain

`LedgerStore::contract_info(id)` becomes `contract_info(id, domain)`, Canton's per-synchronizer
lookup (Q1). `ContractInfo` keeps `status`, `signatories`, `observers` and `counter`, and loses
`domain`, because the caller names it.

- `Active`: the newest change on `domain` is a create or an assignment.
- `Archived`: the newest change on `domain` is an archive.
- `ReassignedAway { target, counter }`: the newest change on `domain` is an unassignment.
- `Unknown`: no change on `domain`.

The callers change as follows:

- **§9's checks and the snapshot** read the view's own domain, and `snapshot_for` takes the domain
  too. `check_view_domain` goes away, because a contract held on another domain is now `Unknown`
  on this one (Q3).
- **Reassignment.** An unassignment reads its source, and must find the contract `Active` there
  at the counter it names. An assignment reads its target: if the contract's newest change there
  is an activation at a counter at least as high as the assignment's, the assignment is a
  duplicate. `reassignment_state` reads both domains.
- **The router** asks each domain this node reads, in the router's own order, for each input. The
  first domain where the input is `Active` is its domain, as `getSynchronizersOfContracts` does
  (Q5).
- **The commitment's contracts on d** read the journal range `[d, ..]` and take each contract's
  newest change. The cost is the domain's changes, not the store's contracts, and needs no graph
  edge.
- **The in-transit listing** reads the `unassign` rows whose contract's newest change on that
  domain is that unassignment, and that have no assignment row at that counter on the target.
- **Layer 1** reads and writes the domain `local`, as its records already do.

The read API's activation records from #338 (`active`, `deactivation`) stay as they are. They
serve the Ledger API under R6's rules, as Canton's indexer keeps its own activation tables beside
the participant's ACS.

### 3.3 What PR 424 leaves behind

`latest_move` and `Placement` go away, and so does PR 424's two-part commitment query. The
`reassignment` records and their `unassigns` / `assigns` edges stay: the explorer and the read
API read them.

`created.domain` keeps the meaning PR 424 gave it: the domain where the contract entered this
store.

### 3.4 Irregularities (Q4)

Behind a participant flag, `--additional-consistency-checks`, off by default as Canton's is, each
apply that writes journal rows checks them against their neighbours on the same domain. It logs
one WARN event per irregularity, with the node, the contract, both times of change and the kind,
and never fails the apply. The kinds are Canton's:

- simultaneous activation or deactivation;
- double creation or archival;
- a counter that does not rise with the time of change.

The tests turn the flag on.

### 3.5 Stores written before this (Q6)

A store that holds `created` records and no `contract_change` record is refused at startup,
naming the wipe, as #338 refused stores without activation facts. Demo databases are in memory,
so a restart is enough.

## 4. Departures from Canton

- **The time of change is the domain's sequence**, not a timestamp and repair counter. This repo
  has no repair service, and the domain's order is total.
- **The journal lives in each participant's one database**, keyed by domain, rather than in one
  table partitioned by synchronizer index. The effect is the same.
- **Q3, if György keeps today's stricter rule:** see §8.

## 5. Cost

| Read | Before PR 424 | PR 424 | Expected here |
|---|---|---|---|
| one contract's state | 2 field reads | 2 edge walks + 4 subqueries | 1 index seek |
| the commitment's contracts on d | scan of all `created` | scan + per-row edge counts | scan of d's journal range |
| the in-transit listing | scan of all `created` | index chunks + per-candidate decision | scan of `unassign` rows + one seek each |

The build measures all three with `reassign_cost.rs`, before and after, and states the results in
the PR and the CHANGELOG.

**The write grows** by one row per witnessed create and archive. #292's bulk `INSERT` writes them
in one statement per apply, so the cost is per row, not per statement. `store_throughput` measures
it.

## 6. Risks

- **The lookup change reaches about 18 files across six crates** (validation, store, view,
  ledger, testkit, participant), plus every fake `LedgerStore` in the tests. Every test that seeds
  a contract by hand must seed its journal row too.
- **On-disk format.** A new table and a startup refusal. The PR needs two reviewers.
- **The checks' semantics move.** A contract known only on another domain stops being a
  `wrong_domain` rejection and becomes `Unknown` (Q3). #364's rule then decides: a confirming
  stakeholder host rejects a contract it should hold and does not.

## 7. Stages

- **J1.** The table, the writes and the startup check. Reads unchanged. Tests show that every
  write path appends the expected rows and that no row is ever changed.
- **J2.** The lookup takes the domain. Validation, the snapshot, reassignment, the router, the
  commitment and the listing read the journal. `latest_move` is removed. Measure.
- **J3.** The consistency checks behind the flag, with one test per warning kind.

Each stage is one PR. J1 and J2 may share a PR if J1 alone leaves the code reading two sources.

## 8. Questions

**Q1. Should the lookup take the domain?** Recommended: yes, `contract_info(id, domain)`. This is
Canton's per-synchronizer lookup, and it is what removes the participant-wide "where is it"
question. The alternative keeps one participant-wide answer, decided from the journal. That would
be cheaper to build but keeps the first departure.

**Q2. What is the time of change?** Recommended: the sequence on the change's own domain at which
the change applied. Each domain's order is total, so this is Canton's `ts` without its repair
counter. The alternative, the participant's `ledger_offset`, mixes domains, which Canton's per-
synchronizer journals never do.

**Q3. Is a contract held on another domain unknown here?** Recommended: yes, as in Canton. A
contract with no change on d is `Unknown` on d, and `check_view_domain` is removed. #364 already
makes a confirming stakeholder host reject a contract it does not hold on d. The alternative keeps
today's `wrong_domain` rejection, which is stricter than Canton, by also asking whether the
contract has changes on any other domain. That would be a named departure.

**Q4. Should the irregularity checks be on by default?** Recommended: off by default, behind
`--additional-consistency-checks`, as Canton has them, with the tests and demos turning them on.
The alternative turns them always on. That costs two index seeks per row written.

**Q5. What if the router finds an input active on two domains?** This can happen when an
assignment applied before its unassignment. Recommended: the first domain, in the router's
existing order, where the input is active, as Canton's `getSynchronizersOfContracts` takes the
first connected synchronizer that reports the contract active.

**Q6. Refuse a store written before this, or rebuild its journal?** Recommended: refuse at
startup and name the wipe, as #338 did. The demo databases are in memory. The alternative rebuilds
the journal at bootstrap from `created`, `consumes` and the `reassignment` records. That would be
the only migration code in the repository.

**Q7. Should PR 424 merge first?** Recommended: yes, as stage 1 (`Part of #401`). It makes
`created` immutable now, and its tests of 2c's arrival orders carry over to J2. The alternative
closes PR 424 and builds J1 and J2 from main. That saves reviewing `latest_move`, which J2
deletes.
