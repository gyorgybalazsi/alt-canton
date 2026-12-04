# How contracts tell the time

A contract often needs the time: an offer expires, a loan falls due, a vote closes. Yet every participant that validates a transaction re-runs the contract and must get the same result, so a contract cannot read a clock. This chapter explains how Canton solves that, how alt-canton adopts the same solution, and how Canton's answer compares with what other ledgers and distributed systems do.

> **The short answer.** Time reaches a contract as data, not as a clock reading. The submitter writes a **ledger time** into the transaction, the ordering layer stamps a **record time** on it, and every confirmer checks that the two lie within a tolerance. The principles are standard across the industry. What is Canton's own is how it combines them: two separate times, needed because a transaction is interpreted privately before it is ordered, and a rule that a contract cannot be used before it was created.

## Why a contract cannot read a clock

In alt-canton a contract is a WebAssembly component, and the host gives it no clock, randomness or other hidden input ([Smart contracts in WASM](../concepts/contracts.md)). That is deliberate. Validation works by re-running: each confirming participant re-interprets the views it receives and compares the result with what the submitter claims. Two participants reading their own clocks would see two different times and could reach two different results, so one honest participant would reject what another approved.

Daml has the same constraint, and [What Daml's Update monad guarantees](update-monad.md) shows how its `getTime` returns the transaction's ledger time rather than a clock reading. The question is how that ledger time is chosen, and why everyone should accept it.

## Canton's answer

Canton's answer has five parts. We read them in Canton's source at commit `3694e3f` on 2026-12-02 and 2026-12-03, and the [ledger time design](https://github.com/gyorgybalazsi/alt-canton/pull/222) cites the files.

1. **Two times.** The *record time* is the timestamp the sequencer gives a message when it orders it, so every participant sees the same one. The *ledger time* is a time the submitting participant picks and writes into the transaction. Contracts see only the ledger time.
2. **The contract reads the transaction's time.** `getTime` returns the ledger time, and a confirmer's re-run is handed the same value from the transaction.
3. **Confirmers bound it.** Every confirming participant checks that the ledger time and the record time differ by at most a tolerance, 60 seconds by default, which is a domain parameter on the topology ledger. The mediator does not check time; the sequencer refuses to order a request later than ledger time plus the tolerance.
4. **No contract is used before it was created.** Every input contract's creation time must be no later than the transaction's ledger time. The creation time is bound into the contract id, so a participant that never stored the contract can still check it.
5. **Comparing is preferred to reading.** Daml 3 adds `isLedgerTimeLT` and its relatives, which answer "is it before T?" without fixing the time to one instant. An external party's wallet can then sign a range of acceptable times rather than one time, and take longer than the tolerance to sign.

Nobody agrees on a clock. Participants agree on the record time because the ordering layer stamps it, and on the ledger time because the transaction carries it. The tolerance ties the second to the first.

## How other systems do it

### Time travels as data

Every deterministic ledger gives its contracts a time that is part of the block or the transaction, never a reading of the validator's clock.

| System | What a contract reads | Who sets it, and how it is bounded |
|---|---|---|
| **Bitcoin** | a block's timestamp, through time locks | The miner proposes it. A node rejects a block whose time is not above the median of the previous 11 blocks, or more than 2 hours ahead of the node's own clock (`validation.cpp`, `MAX_FUTURE_BLOCK_TIME`). |
| **Ethereum** | `block.timestamp` | Since the merge, it is fixed by the slot: the consensus specification asserts `payload.timestamp == compute_time_at_slot(genesis_time, slot)`, so it moves in 12-second steps. |
| **Solana** | the `Clock` sysvar's `unix_timestamp` | The stake-weighted median of the time votes validators send, never moving backward, and bounded to 25% faster or 150% slower than the expected time since the epoch began (`stake_weighted_timestamp.rs`). |
| **CometBFT** (Cosmos chains) | the block's `Time` | Under BFT Time, the stake-weighted median of the validators' precommit timestamps, so faulty validators holding less than a third of the stake cannot move it outside the range of honest ones. Newer chains use proposer-based timestamps: the proposer's clock, accepted only within a precision and message-delay bound. |
| **Hyperledger Fabric** | `GetTxTimestamp()` | The client's own timestamp from the transaction header, "the same value across all endorsers". It is deterministic, but it is only as trustworthy as the client. |
| **Canton** | `getTime`, the ledger time | The submitting participant proposes it; each confirmer bounds it against the sequencer's record time. |

Bitcoin's rule is also the clearest example of "the ordering layer is the time authority, checked within a tolerance": the block's own time must fit between the recent chain's median and the node's clock plus a margin. Ethereum ties the time completely to the ordering, Solana and CometBFT take a median across validators so that no single one controls it, and Fabric shows the cost of skipping the check.

### Comparing beats reading

Many systems let a transaction state "valid only before or after T" instead of handing the time to the contract:

- **Bitcoin time locks.** `OP_CHECKLOCKTIMEVERIFY` (BIP 65) makes an output unspendable until a time, and BIP 113 compares that time with the median of the last 11 blocks rather than the block's own timestamp, so a miner cannot move it by choosing a generous timestamp.
- **Corda time windows.** A transaction may carry a `TimeWindow`, bounded on one or both sides. Its documentation states the reason: "There is no such thing as exact time in networked systems", so a time window is "an interval on the time-line; not a single instantaneous point". The notary is the time authority: it "will not sign it if it's received outside of this window". Contracts read the window, not a clock.
- **Stellar time bounds.** A transaction can set `minTime` and `maxTime`, judged against the ledger's close time. Too early is `txTOO_EARLY`, too late is `txTOO_LATE`, and the documentation strongly encourages every transaction to set them so that a stuck transaction expires.
- **Daml's ledger-time comparisons.** `isLedgerTimeLT` and `assertWithinDeadline` are the same pattern inside a contract. Canton's external signing, where a wallet signs bounds on the ledger time and the participant picks the time inside them at execution, is very close to Corda's and Stellar's designs.

A comparison constrains the time only as far as the contract needs. That is why it survives a long gap between preparing and submitting a transaction, where a fixed time would fall outside the tolerance.

### Nodes do not share a clock

Distributed systems stopped assuming a shared clock long ago. Leslie Lamport's *Time, Clocks, and the Ordering of Events in a Distributed System* (1978) orders events by an agreed sequence, logical clocks, rather than by physical time. Google's Spanner (2012) treats physical time as a bounded estimate: its TrueTime API returns an interval guaranteed to contain the true time, and a commit waits out the uncertainty before it becomes visible. Canton follows both ideas. The sequencer's order is the agreed sequence, and the record time is a stamp that the sequencer gives, not a clock that everyone shares; the tolerance plays the role of a bounded uncertainty.

## What is Canton's own

- **Two separate times.** A public blockchain usually has one time, the block's, because the same party orders the transaction and proposes the time. Canton separates them because of privacy: the submitting participant interprets the transaction, and sees only its own part of the ledger, before the sequencer orders it. So the submitter proposes and the orderer bounds.
- **No use before creation.** The check that an input's creation time is no later than the ledger time keeps cause and effect consistent across participants that each see only part of the ledger. It is the happened-before relation of Lamport's paper applied to contracts, and it is specific to the Daml ledger model.
- **The 60-second default.** This is a parameter, not a standard. Bitcoin allows 2 hours into the future, Ethereum's slot is 12 seconds, and Corda leaves the window to each transaction.

So the solution is built from generally accepted parts. The deliberate choice is to follow Canton's particular arrangement of them, so that alt-canton stays faithful to its ledger model.

## alt-canton's ledger time

The [ledger time design](https://github.com/gyorgybalazsi/alt-canton/pull/222) adopts Canton's arrangement. It was approved on 2026-12-03 and is built in four stages. The first two, T1 and T2, are built: contracts can read and compare the ledger time, and every confirmer bounds it against the record time. T3, the creation time in contract ids, and T4, the orderer dropping late requests, are not built yet.

- **The ordering layer stamps a record time** on every sequenced message, never decreasing. The gRPC sequencer uses its own clock. On Solana, the ordering program reads the `Clock` sysvar, the stake-weighted median above. *Built in T1.*
- **The submitting participant picks the ledger time before the contract runs**, and the root hash covers it. This is Canton's ordinary submission. The time is the domain's current time: the wall clock on a gRPC domain, as in Canton, and the latest finalized block's time on a Solana domain, whose `Clock` can drift from any machine's. If the domain the transaction is routed to reads more than half the tolerance away from the time it was interpreted at, the participant interprets it again. *Built in T2.* Under T3 the inputs' creation times will also bound the choice from below.
- **Each created contract commits to its creation time** in its id, and a view carries the data a recipient needs to recompute the id of every input. *T3, not built.*
- **Every confirmer runs Canton's two checks**: the ledger time is within the tolerance of the record time, and no input was created after the ledger time. The first is built (T2): it rejects with `ledger_time`, and the tolerance, 60 seconds by default, is a parameter on the domain's topology ledger, so every confirmer reads the same one. The second needs the creation times, and comes with T3.
- **Contracts read and compare.** The contract interface gains `ledger-time` and `ledger-time-before`, which the Rust contract API wraps as `Ledger::time` and `Ledger::time_before`, with `require_before` and `require_not_before` on top, as Daml builds `assertWithinDeadline` on `isLedgerTimeLT`. `Timestamp` arithmetic traps on overflow. *Built in T2.*
- **The orderer drops late requests**: a request carries ledger time plus the tolerance as its latest record time. The Solana ordering program already accepts that bound and refuses an order past it (T1), but no submitter sets it yet, and the gRPC sequencer does not check it. *T4, not built.*

One part of Canton waits. Under the approved design, the ledger time is fixed before the contract runs, so an external party's wallet must sign and execute within the tolerance. Canton's alternative, where the wallet signs a range of times and contract ids are completed only once the time is chosen, is recorded in [issue #240](https://github.com/gyorgybalazsi/alt-canton/issues/240) for the next external-party work. The comparison import exists now so that contracts written today keep working when that comes.

## Sources

- Canton, at commit `3694e3f`: `SBuiltinFun.scala` (`SBUGetTime`, `SBULedgerTimeLT`), `TimeValidator.scala`, `ContractConsistencyChecker.scala`, `SynchronizerParameters.scala`, `TransactionProcessingSteps.scala`, as cited in the [ledger time design](https://github.com/gyorgybalazsi/alt-canton/pull/222).
- Bitcoin Core [`validation.cpp`](https://github.com/bitcoin/bitcoin/blob/master/src/validation.cpp) and [`chain.h`](https://github.com/bitcoin/bitcoin/blob/master/src/chain.h); [BIP 65](https://github.com/bitcoin/bips/blob/master/bip-0065.mediawiki) and [BIP 113](https://github.com/bitcoin/bips/blob/master/bip-0113.mediawiki).
- Ethereum [consensus specification, Bellatrix](https://github.com/ethereum/consensus-specs/blob/master/specs/bellatrix/beacon-chain.md).
- Agave [`stake_weighted_timestamp.rs`](https://github.com/anza-xyz/agave/blob/master/runtime/src/stake_weighted_timestamp.rs) and Solana's [bank timestamp correction](https://github.com/solana-labs/solana/blob/master/docs/src/implemented-proposals/bank-timestamp-correction.md) proposal.
- CometBFT [BFT Time](https://github.com/cometbft/cometbft/blob/main/spec/consensus/bft-time.md) and [proposer-based timestamps](https://github.com/cometbft/cometbft/tree/main/spec/consensus/proposer-based-timestamp).
- Hyperledger Fabric [`shim/interfaces.go`](https://github.com/hyperledger/fabric-chaincode-go/blob/main/shim/interfaces.go).
- Corda [`TimeWindow.kt`](https://github.com/corda/corda/blob/release/os/4.12/core/src/main/kotlin/net/corda/core/contracts/TimeWindow.kt).
- Stellar [CAP-21](https://github.com/stellar/stellar-protocol/blob/master/core/cap-0021.md) and the [operations and transactions guide](https://developers.stellar.org/docs/learn/fundamentals/transactions/operations-and-transactions).
- Leslie Lamport, "Time, Clocks, and the Ordering of Events in a Distributed System", *Communications of the ACM* 21(7), 1978.
- James C. Corbett et al., "Spanner: Google's Globally-Distributed Database", OSDI 2012.

All web sources were read on 2026-12-03.
