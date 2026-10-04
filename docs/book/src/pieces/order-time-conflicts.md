# Order-time conflicts (piece 4)

Two requests that try to consume the same contract are now caught by the ordering layer, before either one is validated. Each request declares a **nullifier** for every contract it consumes, the ordering authority refuses a request whose nullifier another in-flight request already holds, and the mediator's verdict releases the locks. A lock that no verdict releases expires after `D = 40` sequences, and the mediator releases an orphaned lock at its own deadline.

## The problem

A double spend is two transactions consuming one contract. In the Canton model, and in this system before piece 4, each participant finds the conflict on its own after both requests are ordered: it locks a contract when the first request arrives, rejects the second, and releases the lock when the verdict comes.

That works, but it has three weaknesses:

- **The losing request runs the whole protocol.** It is ordered, every participant validates it, the mediator aggregates it, and only then is it rejected.
- **The locks are in memory.** A participant that restarts forgets which contracts are locked.
- **Each holder decides separately.** Every participant holding the contract must reach the same answer on its own.

## The protocol

The ordering authority (the gRPC sequencer, or the ordering program on Solana) keeps a set of nullifiers held by requests still in flight.

```text
 submitter                       ordering authority                 mediator
 ---------                       ------------------                 --------
 interpret the commands
 one nullifier per consumed
 contract
 order(batch, nullifiers) ----->  any nullifier held?
                                    yes -> refuse; no sequence
                                    no  -> take the locks,
                                           assign a sequence  -----> collect responses
                                                                      decide verdict
                                  release the locks,          <----- order(verdict,
                                  assign a sequence                        release = request seq)
```

1. **Declare.** The submitter computes one nullifier per consumed contract and sends them beside its batch.
2. **Take or refuse.** If any nullifier is already held, the whole order is refused: no sequence is assigned, no participant sees the request, and the client's submission fails with a `conflict` status (gRPC code `ABORTED`). Otherwise the locks are taken and the request gets its sequence.
3. **Release with the verdict.** The mediator orders its verdict and the release of that request's locks as **one item**, whether the verdict approves or rejects. Only the domain's mediator may release.
4. **Check coverage.** Every participant that holds a consumed contract recomputes its nullifier and rejects a view whose request did not declare it, under the reason code `undeclared_consumption`. Without this check a submitter could omit a nullifier and the lock set would never see the consume.

Both orderings apply the same rules in the same order (release, then take, then assign the sequence), so the gRPC and the Solana domains give the same answer to the same traffic.

## What a nullifier is

```text
nullifier = H( "altcanton-nullifier-v1" ‖ domain ‖ contract id ‖ reassignment counter )
```

The ordering authority compares hashes and learns nothing else from them.

| Ingredient | Why |
|---|---|
| domain | Two domains never hold the same value for one contract, so a contract's move between domains cannot be linked through their lock sets. |
| contract id | The contract being consumed. |
| reassignment counter | How many times the contract has moved (0 if never). A contract that leaves a domain and comes back publishes a fresh value there. |

A reassignment takes locks too. The unassignment locks the contract on the source domain, and the assignment locks it on the target until its verdict, so a transaction cannot consume the contract on the target while it is still arriving.

## Why the verdict carries the release

If the release were a separate order, a verdict could land and its release fail, or the reverse. Bundling them gives the key safety property:

> **An approving verdict can be ordered only while its request still holds every lock.** So no second request consuming the same contract can have been ordered in between.

If a lock has already been taken over (see expiry below), the release is **stale** and the order fails. The mediator then sends the same verdict again without the release, turning an approve into a `timeout` reject.

## Expiry and orphaned locks

A request whose informee tree never reaches the mediator gets no verdict, so nothing would release its locks, and one faulty or malicious submitter could block a contract for good. Two mechanisms prevent that.

**Sequence expiry.** A lock may be taken over once the domain has advanced `D` sequences past the request that took it (`next >= holder + D`). `D` defaults to **40**, twice the mediator's default deadline of 20 sequences. On a gRPC domain it is the synchronizer's `--lock-ttl` flag; on Solana it is fixed when the domain's counter is created.

**The mediator's backstop.** The mediator watches every ordered item that took locks but started no aggregation. When the item's deadline passes (20 sequences, or 30 seconds of wall-clock time, whichever comes first), the mediator orders a release-only item for it.

```text
seq 5    request R takes lock L                 (holder = 5)
seq 25   mediator deadline, no tree arrived  -> release-only item frees L
         ... or, if the mediator is down ...
seq 44   another request on L                -> refused   (5 + 40 > 44)
seq 45   another request on L                -> takes it  (5 + 40 <= 45)
         R's late verdict                    -> stale; sent as a timeout reject
```

Expiry counts sequences, and a refused order does not advance the counter, so on a quiet network only the mediator's backstop frees a lock quickly. Expiry is the last resort for a mediator that is down.

## Guarantees

- **A conflict is refused once, at order time**, and the losing request costs no validation and no mediator round.
- **The lock survives a participant restart.** On Solana it lives on the chain; on gRPC it lives in the sequencer for as long as the sequencer's own counter does.
- **No two approvable requests on one contract.** The atomic release protects approves; the participants' own locks (kept as a second check) cover the one window where expiry lets a second request in while the first verdict is still coming.
- **The relay cannot tamper with nullifiers.** On Solana they are arguments of the chain transaction, read from the chain by every node.

## On Solana

Each held nullifier is its own small account on the chain, at an address derived from the counter and the nullifier, so checking a lock is checking whether the account exists, and nothing is scanned. The submitter pays the account's rent while it holds the lock, and the release refunds it. A Solana transaction is limited to 1232 bytes, which caps a chain request at **10 consumed contracts** (measured: 10 fit, 11 do not). A request over the cap is refused before anything is stored. gRPC domains have no cap.

## Design decisions in brief

| Id | Decision |
|---|---|
| N2 | Nullifiers are unsalted. Anyone who knows a contract id can see when it was locked. Accepted. |
| N3 | Locks are released by any verdict. There is no permanent spent set; participants already refuse an archived contract. |
| N4 | A conflicting request is refused, not ordered and rejected. |
| N5 | Both orderings enforce the rule; on gRPC the set lives in the sequencer. |
| N6 | The submitter computes the nullifiers; they travel beside the batch, not inside it. |
| N7 | Recipients check that every consumed contract they hold was declared. |
| N8 | The verdict carries the release in the same item; only the mediator may release. |
| N9 | A lock expires after `D` sequences, default 40. |
| N10 | On Solana, one account per held lock, with its rent refunded at release. |
| N11 | At most 10 nullifiers per chain request. |
| N12 | Participants keep their own in-memory locks as a second check. |

Three more complete the set: reassignment takes locks on both halves (N13), restart persists nothing new (N14), and the mediator releases orphaned locks at its deadline (N15).

## Compared with Canton

Canton's sequencer cannot detect conflicts: it orders encrypted batches it cannot read. Conflict detection happens at each participant, which locks the contracts a request consumes and releases them with the mediator's verdict. **Piece 4 departs from Canton deliberately.** It moves the in-flight lock to the ordering layer, which here can compare hashes because the submitter computes them and the ordering layer never sees contract content. It also keeps Canton's participant-side lock as a second check. Canton's own conflict detector was not read for this design, so the description of Canton above rests on its documentation.

## Limits

- The chain publishes one nullifier per consumed contract, which reveals when a contract was archived to anyone who knows its id. Bounded to a local validator.
- Any member that knows a contract id can hold that contract for up to `D` sequences.
- With the mediator down and no other traffic, a stuck lock waits.
- A chain request consumes at most 10 contracts.
- A Solana counter created before piece 4 cannot be read; starting a new counter (a new relay key) is the migration.

## Further reading

- [Piece 4 design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-4-order-time-conflicts-design.md)
- [The ordering program](https://github.com/gyorgybalazsi/alt-canton/blob/main/solana-programs/ordering/programs/altcanton-ordering/src/lib.rs)
- [CHANGELOG](https://github.com/gyorgybalazsi/alt-canton/blob/main/CHANGELOG.md)
- [PR #188: nullifiers and the coverage check](https://github.com/gyorgybalazsi/alt-canton/pull/188)
- [PR #189: refusal in the gRPC sequencer](https://github.com/gyorgybalazsi/alt-canton/pull/189)
- [PR #190: locks on the chain](https://github.com/gyorgybalazsi/alt-canton/pull/190)
