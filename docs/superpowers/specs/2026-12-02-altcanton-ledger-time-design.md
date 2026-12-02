# Ledger time for contracts

2026-12-02. **A proposal. Nothing is built until György approves it.** It answers his question of
2026-12-02: how Daml's `getTime` reads an agreed network time, and how a contract here should do the
same without the host clock. #215 decision G5 deferred ledger time to a design of its own, and this
is that design.

## 1. Where alt-canton stands

- **A contract has no time.** #217 gave guests a frozen WASI clock at the Unix epoch
  (`altcanton-execution/src/host.rs`, `FrozenClock`), and #221 removes WASI, so reading the host
  clock becomes a compile error. That is right, because a confirmer re-runs the contract and must
  get the same transaction.
- **The ordered stream carries no time.** `SequencedMessage` (`sequencer.proto`) holds a sequence,
  a sender, envelopes, a domain, nullifiers and a release. The Solana counter returns a sequence and
  nothing else.
- **Every deadline counts sequences.** The mediator's §13 deadline and the program's `lock_ttl` are
  in sequences. The mediator's wall-clock backstop is its own clock, which §5A rule 6 says only one
  mediator may use.
- **A `Timestamp` payload field exists** (scalar tag `0x05`, microseconds since the epoch), so a
  contract can already store a deadline. It cannot compare one with "now".

## 2. What Canton does

Read on 2026-12-02 at canton `3694e3f`. Files are under `community/`.

1. **Two times, not one.** The *record time* is the timestamp the sequencer gives a message when it
   orders it. Every participant sees the same one. The *ledger time* is a time the submitter picks
   and writes into the transaction. Contracts see only the ledger time.
2. **`getTime` returns the ledger time.** `SBUGetTime` (`daml-lf/interpreter/.../SBuiltinFun.scala`)
   asks the host for the time (`needTime`) and pins the transaction's time boundaries to exactly
   that instant. A re-run by a confirmer is given the same ledger time from the transaction, so it
   gets the same answer. The time is data the transaction carries, not a clock.
3. **Daml 3 adds a comparison that does not pin.** `SBULedgerTimeLT(t)` returns whether the ledger
   time is before `t` and only narrows the boundaries to one side of `t`. Daml's
   `isLedgerTimeLT`/`LE`/`GT`/`GE`, `assertWithinDeadline` and `assertDeadlineExceeded` sit on it. A
   transaction that only compares stays valid across a whole range of ledger times
   (`Transaction.Metadata.timeBoundaries`, `dependsOnTime`).
4. **The submitter picks the ledger time** from its own clock, then makes it no earlier than any
   input contract's creation time. `LedgerTimeAwareCommandExecutor` looks up the inputs' maximum
   ledger time. If it is later, it moves the time forward without re-running when the transaction
   does not depend on time, and re-runs otherwise, up to a retry limit.
5. **Every confirming participant checks two things.**
   - `TimeValidator.checkTimestamps`: `|ledger time − record time| ≤ ledgerTimeRecordTimeTolerance`,
     else `LedgerTimeRecordTimeDeltaTooLargeError`. The tolerance is a dynamic synchronizer
     parameter on the topology ledger, 60 s by default (`SynchronizerParameters.scala`).
   - `ContractConsistencyChecker.assertInputContractsInPast`: every input's creation ledger time is
     no later than the transaction's ledger time, else `ReferenceToFutureContractError`. The
     creation time is authenticated by the contract id.
6. **The mediator does not check time.** The sequencer refuses to order a request after its *max
   sequencing time*, which the submitter sets to ledger time plus the tolerance
   (`TransactionProcessingSteps.scala`). A late request is dropped before anyone validates it.
7. **Preparation time** (submission time, used for command deduplication) is a second timestamp
   checked the same way. alt-canton has no command deduplication, so it is not adopted.

So the agreement is not on a clock. Participants agree on the record time because the ordering layer
stamps it, and they agree on the ledger time because the transaction carries it. The tolerance check
ties the second to the first, so a submitter cannot pick a time far from the network's.

## 3. Proposal

### L1. The ordering authority stamps a record time on every sequenced message

`SequencedMessage` gains `record_time`, microseconds since the epoch, non-decreasing per domain.

- **gRPC sequencer:** its own clock, clamped so each stamp is greater than the last. One sequencer
  is one authority, as in Canton.
- **Solana counter:** the program reads the `Clock` sysvar's `unix_timestamp` (seconds, the
  validators' stake-weighted time), clamps it to the counter's last value, stores it in the counter
  and returns it beside the sequence. The reader takes it from the return data, as it takes the
  sequence today. The value is the cluster's, not the relay's, so every member reads the same one.

Only the ordering authority's time is safe here (§5A rule 6), and this is the only clock in the
design.

### L2. The submitter picks a ledger time, and the root hash covers it

The envelope gains `ledger_time` beside the submitters, and the root hash binds it exactly as it
binds them (§6.6). The submitter takes its own clock, raises it to the latest creation time among the
inputs, and runs the contract with it. A wallet (piece 5) signs the root hash, so the ledger time it
signs is the one confirmers check.

### L3. Each created contract records its creation time

A contract's `created_at` is the ledger time of the transaction that created it. It is written to
the `created` record, carried with an input contract in a view (§6.3 item 3), carried by a
reassignment, and **bound into the contract id**, so a submitter cannot lie about it to a confirmer
that never stored the contract. That is how Canton authenticates it.

### L4. Two new recipient checks, after Canton

In §9, beside the existing checks:

- **Time tolerance:** `|ledger_time − record_time| ≤ tolerance`, else a new `ReasonCode::LedgerTime`.
- **Inputs in the past:** every input's `created_at ≤ ledger_time`, else a new
  `ReasonCode::InputFromTheFuture`.

Re-interpretation already runs with the envelope's ledger time, so conformance needs no change. Both
checks are pure functions of ordered data, so every confirmer reaches the same answer.

### L5. The contract interface: comparisons first, an exact read when needed

`interface ledger` in `contract.wit` gains two imports:

```wit
/// The transaction's ledger time, microseconds since the epoch. Pins the transaction to it.
ledger-time: func() -> s64;
/// Whether the ledger time is before `t`. Narrows the transaction's time range only.
ledger-time-before: func(t: s64) -> bool;
```

`altcanton-contract` wraps them as `Ledger::time()` and `Ledger::time_before(t)`, with
`require_before(deadline)` and `require_not_before(t)` as sugar, the way Daml builds
`assertWithinDeadline` on `isLedgerTimeLT`. Most contracts only need a deadline, so the docs lead
with the comparisons.

The host keeps the transaction's time range, `[lo, hi]`, as Canton's interpreter does. It is local to
the submitter and goes on no wire. It lets the submitter move the ledger time forward past a late
input without re-running a contract that only compared, and it lets a wallet's `Prepare` leave the
ledger time open until `Execute`, as long as the chosen time stays in the range.

Guests outside a transaction (Layer 1's `local` domain, unit tests against the mock ledger) get the
time the caller passes in.

### L6. The tolerance lives on the topology ledger

A domain's tolerance must be the same at every participant, or two confirmers can disagree on one
view. Piece 3's topology ledger is the agreed place. The proposal adds a `DomainParameters`
topology transaction, signed by the domain's topology key, folded like the others, and read as of
the request's sequence. Genesis sets 60 s, Canton's default.

### L7. The orderer drops late requests

A submit carries `max_record_time = ledger_time + tolerance`. The gRPC sequencer refuses to order it
later, and the Solana program checks it against the `Clock` before it takes any lock. That is
Canton's max sequencing time. It saves work and frees locks early; L4's check is still the rule.

## 4. Scale

The cost is two `i64`s per message and envelope, one per contract, and one comparison per input.
There is no new round trip and no new lookup: the inputs are in the view already. The time range of
L5 is what keeps contention cheap at Canton size, because a late input then costs a re-stamp rather
than a re-run for every contract that only compares.

## 5. Stages

- **T1:** L1 (record time on both orderers; Solana counter layout changes, so its counters are
  re-initialized and the `.so` fixtures rebuilt).
- **T2:** L2, L4's tolerance check, L6 and L5's `ledger-time` read. Guests can read time from here.
- **T3:** L3 and L4's input check. Every contract id changes here, so the fixtures and pinned ids move.
- **T4:** L5's comparisons and time range, and the wallet's open ledger time.
- **T5:** L7.

T2 needs #221 merged, because it adds the first WIT import after WASI is gone.

## 6. Questions for György

- **Q1.** Adopt Canton's two-time model (record time stamped by the orderer, ledger time chosen by
  the submitter and checked within a tolerance)? *Recommended: yes.*
- **Q2.** Solana record time from the `Clock` sysvar, clamped non-decreasing, at one-second
  resolution? *Recommended: yes.* The alternative, the relay's clock, would make the relay a time
  authority that no member can check.
- **Q3.** Bind `created_at` into the contract id (L3), at the cost of every contract id changing
  once? *Recommended: yes*, as Canton does. Without it a confirmer that never stored an input must
  trust the submitter's claim of its age.
- **Q4.** Contract API: `ledger-time` plus `ledger-time-before`, with deadline sugar in the
  crate? *Recommended: yes.* The other choices are the exact read alone (simpler, but every
  time-reading transaction is then pinned to one instant) or the comparisons alone (closest to
  where Daml is heading, but a contract that wants to store "now" cannot).
- **Q5.** Track the time range at the submitter (L5) from the start, or ship the exact time first
  and add the range in T4? *Recommended: T4*, as staged.
- **Q6.** Put the tolerance on the topology ledger as a new `DomainParameters` transaction (L6)?
  *Recommended: yes.* A per-node flag is simpler but lets two confirmers disagree.
- **Q7.** Default tolerance 60 s, as Canton? *Recommended: yes.* The Solana submit measured 2.4 to
  2.7 s and a lost send expires in about 12 s, well inside it.
- **Q8.** Drop late requests at the orderer (L7)? *Recommended: yes, last.*
- **Q9.** Move the mediator's wall-clock backstop onto record time, so a decentralized mediator
  keeps it (§5A rule 6)? *Recommended: yes, as a follow-up after T1*, not part of this design's
  build.
