# Order-time conflicts

Two requests that consume the same contract are caught by the ordering layer, before either is validated. Each request declares a **nullifier** for every contract it consumes. The ordering authority refuses a request whose nullifier another in-flight request holds, and the mediator's verdict releases the locks.

## The problem

In Canton, and here before this piece, each participant found a double spend on its own after both requests were ordered: lock the contract on the first, reject the second, release on the verdict. That works, but the losing request runs the whole protocol, the locks are in memory and lost on restart, and every holder must reach the same answer separately.

## How it works

```text
 submitter                     ordering authority                    mediator
 one nullifier per consumed
 contract
 order(batch, nullifiers) ---> any nullifier held?
                                 yes -> refuse; no sequence
                                 no  -> take the locks, assign seq ---> collect, decide
                               release the locks, assign seq  <------- order(verdict,
                                                                         release = request seq)
```

1. **Declare.** The submitter sends one nullifier per consumed contract beside its batch.
2. **Take or refuse.** If any is held, the whole order is refused: no sequence, no participant sees it, and the client gets `conflict` (`ABORTED`).
3. **Release with the verdict.** The mediator orders its verdict and the release as **one item**. Only the synchronizer's mediator may release.
4. **Check coverage.** Every participant holding a consumed contract recomputes its nullifier, and rejects a view that did not declare it (`undeclared_consumption`). Without this a submitter could simply omit one.

The gRPC sequencer and the Solana program apply the same rules in the same order, so both orderings answer the same traffic the same way.

```text
nullifier = H("altcanton-nullifier-v1" ‖ domain ‖ contract id ‖ reassignment counter)
```

The synchronizer keeps a contract's moves unlinkable across synchronizers' lock sets, and the counter makes a contract that comes back to a synchronizer publish a fresh value. Both halves of a [reassignment](reassignment.md) take locks too. When the [router](several-synchronizers.md) moves a transaction's inputs first, it computes the nullifiers after the moves, since a move changes both the synchronizer and the counter.

**Why the verdict carries the release:** an approving verdict can be ordered only while its request still holds every lock, so no second request on the same contract can have been ordered in between. If a lock was taken over, the release is stale, and the mediator resends the verdict without it, as a `timeout` reject.

**Expiry.** A request whose tree never reaches the mediator would hold its locks forever. So a lock may be taken over by an order whose record time is strictly more than `D` past the record time the lock was taken at (`--lock-ttl-ms`, 60 s by default, and always more than the confirmation timeout; on Solana the counter fixes it); the difference is the time the mediator's verdict has to reach the orderer. `D` is in record time, as the mediator's deadline is, so no number of orders, honest or junk, expires a lock before its request's deadline. And the mediator orders a release for any item that took locks but started no aggregation, once its deadline passes: the item's record time plus the confirmation timeout, or the wall-clock backstop on a quiet network.

## On Solana

Each held nullifier is a small account at an address derived from the counter and the nullifier, so a lock check is an existence check. The submitter pays the account's rent while it holds the lock, refunded at release. Solana's 1,232-byte transaction limit caps a chain request at **10 consumed contracts**, measured. gRPC synchronizers have no cap.

## Compared with Canton

Canton's sequencer orders encrypted batches it cannot read, so conflict detection happens at each participant. **This piece departs from Canton deliberately**: it moves the in-flight lock to the ordering layer, which can compare hashes the submitter computes without seeing any contract, and keeps the participant-side lock as a second check. Canton's description here rests on its documentation, not its conflict detector's code.

## Limits

- Nullifiers are unsalted, so the chain reveals when a contract was archived to anyone who knows its id.
- Any member that knows a contract id can hold it for up to `D` of record time.
- With the mediator down, a stuck lock is freed only by the next order that takes it over, `D` after it was taken.

## Further reading

- [Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-4-order-time-conflicts-design.md), decisions N2 to N15
- PRs [#188](https://github.com/gyorgybalazsi/alt-canton/pull/188), [#189](https://github.com/gyorgybalazsi/alt-canton/pull/189), [#190](https://github.com/gyorgybalazsi/alt-canton/pull/190)
