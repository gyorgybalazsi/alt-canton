# Pruning a participant's history

A participant deletes the history it no longer needs, as a Canton participant does with
`ParticipantPruningService.Prune`. Active contracts, topology and command deduplication stay; old
transactions, archived contracts and old ACS commitments go. This is stages P1 and P2 of the
[pruning design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/254-pruning.md)
(issue #254). A schedule (Canton's `SetSchedule`) is a later issue.

## The problem

Nothing in a participant's store was ever deleted. Every transaction tree (a `transaction` record
and its `created`, `exercised` and `fetched` events) stayed for ever, and so did every ACS
commitment (a signed digest of the contracts two participants share, exchanged per period)
received from a counter-participant (another participant sharing contracts with this one). The
store grew without bound, reads at old offsets slowed, and no data could be forgotten, though
Canton names data retention law as a reason to prune.

## When a prune is safe

A prune names a participant offset `o`, one counter across every domain (see
[Reading the ledger](read-api.md)). It is refused unless, on every domain the store has used,
configured or not, `o` lies below that domain's first unsafe update, the earliest of:

- **Commitments.** The first update stamped at or after the latest time up to which every
  counter-participant's commitments matched ours, by Canton's `latestCleanPeriod` walk. A
  counter-participant on the no-wait list is not waited for, which gives up non-repudiation (the
  proof that both sides agreed) with it.
- **Deduplication.** The earliest transaction a command accepted within the 7-day deduplication
  window produced: a resubmission of that command is answered with it.
- **Ledger time.** The first update stamped within twice the ledger time tolerance of the domain's
  latest record time. A contract id commits to the contract's creation time, so an id older than
  that can never be created again. Canton has no such bound; we added it so that a pruned id cannot
  be recreated (design Q9, and issue #407 for its open edges).
- **The ledger end.**

A refusal names the domain, the bound and the largest safe offset. `GetSafePruningOffset` answers
that offset without pruning.

## What a prune removes

A prune removes **whole transaction trees**: a tree goes once every contract it created is
archived at or before `o`, or was only witnessed here (no stakeholder of it is hosted here, so its
archive may never arrive; Canton prunes such divulged contracts too). A contract that arrived by
assignment goes once archived, with its reassignment records. It never removes an active contract,
a contract in transit between domains, topology, the deduplication records, or the `active`
records the ACS reads; it removes the `deactivation` records at or before `o`, and the commitments
that end at or before the domain's record time at `o`.

**An archiving exercise stays as a stub.** Every reader of archived status (the store's status
read, the commitment rebuild, the confirmers' input check and the ACS read) looks at the exercise
that consumed the contract, through its `consumes` edge or its fields. So when a removed tree holds
the exercise that archived a contract whose own record stays, that one `exercised` node stays, with
its `consumes` and `target` edges, until the contract's record goes. Nothing is ever written into a
stored event after the fact. A stub keeps only itself, so a long-lived contract pins its own
creating transaction and nothing after it.

## How it runs

The prune deletes in batches of `--pruning-batch-size` offsets (1,000 by default; a batch of 1,000
took about 0.75 s on SurrealDB 4.0.1 in memory). Before each batch it moves the store's
`pruned_up_to.started` mark to the batch's end, and after it moves `done`. A node that stopped
mid-prune holds `started > done`, and the next prune resumes from `done`. Each batch also
reconsiders the older trees that a contract archived in its range kept, so a batch costs the
history it deletes, not the store's size.

The commitment step runs last, in the apply loop, between two deliveries: the loop owns each
counter-participant's periods in memory and rewrites them after every apply, so a deletion from
outside would come back.

## Reads after a prune

Every read checks `started` in the same SurrealDB transaction as the data it reads, so it sees
either a batch's mark or every record the batch deletes. A read below the mark fails with
`FAILED_PRECONDITION`, `PARTICIPANT_PRUNED_DATA_ACCESSED`, and the earliest offset the request may
name in `earliest_offset`, as Canton's does: `GetUpdates` from before it, `GetUpdateByOffset` at or
below it, `GetActiveContracts` before it, and a stream a prune overtakes. `GetUpdateById` of a
deleted update answers `NOT_FOUND`. `GetLatestPrunedOffsets` answers the mark.

## Running it

The `PruningService` is on the participant's admin address, `--admin-listen`, beside party
management. Until issue #317 adds rights, anyone who reaches that address may prune, so keep it
on loopback.

```sh
just prune-safe http://127.0.0.1:7101            # the largest safe offset
just prune http://127.0.0.1:7101 1200            # prune up to offset 1200
just prune-no-wait get http://127.0.0.1:7101     # who the gate waits for
just prune-no-wait set http://127.0.0.1:7101 default bob-node
```

## Canton and limits

Like Canton: the gate's rule and walk, the no-wait list and the three safe states (`MATCH`,
`MATCH_MISMATCH`, `ALL`), offset-based `Prune` in batches with started and done marks, pruning the
commitment stores by each domain's record time, the error and its metadata, and keeping topology
and active contracts.

Departures: the gate follows Canton's documentation and legacy code, since its redesigned
commitment processor does not consult commitments yet; we prune whole trees, not single events, so
a long-lived contract keeps its creating transaction; we prune reassignment records with their
contract, which Canton does not do yet; the ledger time bound is ours; and there is no multi-host
threshold, which Canton documents and does not implement.
