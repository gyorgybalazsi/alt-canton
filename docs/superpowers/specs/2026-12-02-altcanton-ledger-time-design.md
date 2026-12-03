# Ledger time for contracts

2026-12-02, revised 2026-12-03 after an independent review. **Approved by György on 2026-12-03
with every recommendation (Q1 to Q10).** Model (b) goes to the external-party work, as issue #240. It answers his question of 2026-12-02: how Daml's `getTime` reads an agreed
network time, and how a contract here should do the same without the host clock. #215 decision G5
deferred ledger time to a design of its own, and #223 left `Timestamp`'s arithmetic to it. This is
that design.

## 1. Where alt-canton stands

- **A contract has no time.** #221 removed WASI, so a guest cannot reach a host clock at all. That is
  right, because a confirmer re-runs the contract and must get the same transaction.
- **The ordered stream carries no time.** `SequencedMessage` (`sequencer.proto`) holds a sequence,
  a sender, envelopes, a domain, nullifiers and a release. The Solana `order` instruction returns a
  bare `u64` sequence, which the reader decodes (`reader.rs`, `sequence_from_return_data`).
- **Every deadline counts sequences.** The mediator's §10 deadline (configured in §13) and the
  program's `lock_ttl` are in sequences. The mediator's wall-clock backstop is its own clock, which
  §5A rule 6 says only one mediator may use.
- **#233's `Value` has `Timestamp(i64)` and `Date(i32)`**, checked against SurrealDB's datetime
  range (`UnstorableTimestamp`, `UnstorableDate`). A contract can store a deadline. It cannot compare
  one with "now", and `Timestamp(pub i64)`'s arithmetic wraps in an unchecked build (#223).
- **An input contract a view carries is not authenticated.** `InputContract` (`view.rs`) holds no
  seed or salt, so a participant that never stored it cannot recompute its id.
  `checks.rs` says so: "A front hit is a submitter's assertion, and nothing here checks it" (#71).

## 2. What Canton does

Read on 2026-12-02 and 2026-12-03 at canton `3694e3f`. Files are under `community/`.

1. **Two times, not one.** The *record time* is the timestamp the sequencer gives a message when it
   orders it, and every participant sees the same one. The *ledger time* is a time the submitter
   picks and writes into the transaction. Contracts see only the ledger time.
2. **`getTime` returns the ledger time.** `SBUGetTime` (`daml-lf/interpreter/.../SBuiltinFun.scala`)
   asks the host for the time (`needTime`) and pins the transaction's time boundaries to exactly
   that instant. A confirmer's re-run is given the same ledger time from the transaction, so it gets
   the same answer. The time is data the transaction carries, not a clock.
3. **Daml 3 adds a comparison that does not pin.** `SBULedgerTimeLT(t)` returns whether the ledger
   time is before `t` and narrows the boundaries to one side of `t` only (to `t − 1µs` above). Daml's
   `isLedgerTimeLT`/`LE`/`GT`/`GE`, `assertWithinDeadline` and `assertDeadlineExceeded` sit on it.
4. **An ordinary submitter fixes the ledger time before it interprets.** It takes its clock, runs the
   command, then looks up the inputs' latest creation time (`LedgerTimeAwareCommandExecutor`). If an
   input is later, it moves the time forward without re-running only when the transaction did not
   look at time at all (`dependsOnTime` is `timeBoundaries != unconstrained`,
   `Transaction.scala`). Any read or comparison forces a re-run.
5. **An external signer signs time bounds, not a time.** `PreparedTransaction`'s metadata carries
   `min_ledger_effective_time` and `max_ledger_effective_time`; its field 1 "used to contain the
   ledger effective time" and is reserved (`ledger-api-proto/.../interactive_submission_service.proto`).
   The participant picks the time at execute, inside the bounds
   (`PreparedTransactionDecoder.adjustLedgerTimeToBounds`). The signer can also sign a
   `max_record_time`, which confirmers check (`TimeValidator`, `ExternallySignedRecordTimeExceedsMaximum`).
   This works because Canton never puts the time into a contract id during interpretation: V2 ids are
   relative while interpreting and made absolute afterwards by hashing the relative suffix, the
   update id and the ledger time (`ContractIdAbsolutizer.absoluteSuffixV2`).
6. **Every confirming participant checks two things.**
   - `TimeValidator.checkTimestamps`: `|ledger time − record time| ≤ ledgerTimeRecordTimeTolerance`,
     else `LedgerTimeRecordTimeDeltaTooLargeError`. The tolerance is a dynamic synchronizer parameter
     on the topology ledger, 60 s by default (`SynchronizerParameters.scala`).
   - `ContractConsistencyChecker.assertInputContractsInPast`: every input's creation time is no later
     than the transaction's ledger time, else `ReferenceToFutureContractError`. The creation time is
     authenticated because the contract id commits to it and the input carries the salt that lets
     any recipient recompute the id (`ContractAuthenticationData`, `recomputeUnicum`).
7. **The mediator does not check time.** The sequencer refuses to order a request after its *max
   sequencing time*, which the submitter sets to ledger time plus the tolerance
   (`TransactionProcessingSteps.scala`).
8. **Preparation time** is a second timestamp, checked against its own tolerance (24 h by default).
   It feeds command deduplication and the transaction seed, and it is what lets an external signer
   take hours. alt-canton has no command deduplication; whether it needs a preparation time is Q4.

So nobody agrees on a clock. Participants agree on the record time because the ordering layer
stamps it, and on the ledger time because the transaction carries it. The tolerance check ties the
second to the first.

## 3. The choice that shapes everything else

The ledger time is either fixed before the contract runs, or chosen after it inside bounds the run
produced. The two cannot be mixed: if the time enters a contract id during interpretation, every id
and every payload holding an id depends on it, so it cannot move afterwards.

- **(a) Fixed before the run.** The participant picks the time at `Prepare` (or at submit), runs the
  contract with it, and the root hash covers it. A wallet signs that time, so it must sign and
  `Execute` must be ordered within the tolerance. Contract ids can commit to the creation time
  directly. This is Canton's ordinary submission.
- **(b) Chosen inside bounds.** The run records a time range; contract ids stay relative while
  running and are made absolute after the time is chosen, as Canton's V2 ids are. The wallet signs
  the bounds, not the time, so it can take as long as the bounds allow. This is Canton's external
  submission, and it needs a two-phase contract id that alt-canton does not have.

**Recommendation: (a) now, with (b) kept possible.** (a) is a small change to the code that exists,
and it covers every submitter alt-canton has except a slow wallet. (b) changes contract ids again and
belongs with the external-party work, as a later design. Q1.

## 4. Proposal, under (a)

### L1. The ordering authority stamps a record time on every sequenced message

`SequencedMessage` gains `record_time`, microseconds since the epoch, non-decreasing per domain.

- **gRPC sequencer:** its own clock, clamped so each stamp is greater than the last.
- **Solana counter:** the program reads the `Clock` sysvar's `unix_timestamp`, clamps it to the
  counter's last value, stores it in the counter, and returns `(sequence, record_time)`. The counter's
  layout and the return data both change, so the reader's decoding changes too, existing counters are
  re-initialized, and the `.so` fixtures are rebuilt.

`Clock.unix_timestamp` is the validators' stake-weighted estimate at one-second resolution. It can
drift from real time, and mainnet has lagged by minutes before. L2 therefore does not compare it with
the submitter's own clock. How far it drifts on `solana-test-validator` at `--ticks-per-slot 8` is
measured before T1 is built. Q3.

Only the ordering authority's time is safe here (§5A rule 6), and this is the only clock in the
design.

### L2. The participant picks a ledger time, and the root hash covers it

The participant that interprets the command picks the ledger time as the later of:

- the domain's last observed record time plus an expected ordering latency, and
- the latest creation time among the inputs it knows.

Basing it on the domain's own record time, not the node's wall clock, means a skewed Solana clock
skews both sides equally. If interpretation meets an input created later than the chosen time, it
re-runs with the later time, up to a retry limit, as Canton does.

**Wire and hash.** `ledger_time` travels on the envelope beside the submitters. The mediator rebuilds
the root hash from `InformeeTree { root_hash, submitters_hash }` (`confirmation.proto`,
`hash.rs` `root_hash_from_parts`), so the tree gains `ledger_time` too, and `root_hash_from_parts`
hashes it under a new domain separator that passes `no_domain_separator_is_a_prefix_of_another`.
Re-interpretation is handed the envelope's ledger time, which is a change to the conformance path.

**Wallets.** A wallet signs a root hash that covers the ledger time, so a slow wallet fails the
tolerance. `Prepare` answers with the time and the latest record time by which `Execute` must be
ordered, so a wallet can tell its user. Q2.

### L3. Each created contract commits to its creation time

A contract's `created_at` is the ledger time of the transaction that created it. Under (a) it is known
while the contract runs, so the id derivation (`builder.rs`, `seeds.rs`) hashes it in. It is written
to the `created` record and carried in every place the contract travels: an `InputContract` in a view
(and so in the inputs hash), and a reassignment (and so `reassignment.rs`'s `root_hash_of`, or an
unassignment could change it). Every contract id changes once. Q5.

### L4. Input contracts are authenticated

Binding `created_at` into the id proves nothing to a participant that cannot recompute the id.
`InputContract` gains the contract's salt: a 32-byte value the creating node derives from its node
seed, so the seed itself stays private. A recipient recomputes the id from the salt, `created_at`, the
package, the code ref, the parties and the arguments, and refuses a mismatch with
`ReasonCode::ContractId`. This closes #71's gap for every field, not only the time. It is Canton's
`ContractAuthenticationData` and `recomputeUnicum`, reimplemented. Q6.

### L5. Two new recipient checks, after Canton

In §9, beside the existing checks:

- **Time tolerance:** `|ledger_time − record_time| ≤ tolerance`, else a new `ReasonCode::LedgerTime`.
- **Inputs in the past:** every input's `created_at ≤ ledger_time`, else a new
  `ReasonCode::InputFromTheFuture`.

Both are pure functions of ordered, authenticated data, so every confirmer reaches the same answer.
That holds for every host of a multi-host party (#211), since all of them read the same record time
and tolerance.

### L6. The contract interface and `Timestamp`

`interface ledger` in `contract.wit` gains two imports. WIT has no named timestamp type, only the
`timestamp(s64)` case of a value, so both use the same microseconds and the crate wraps them in
`Timestamp`:

```wit
/// The transaction's ledger time, microseconds since the epoch.
ledger-time: func() -> s64;
/// Whether the ledger time is before `t`, microseconds since the epoch.
ledger-time-before: func(t: s64) -> bool;
```

`altcanton-contract` wraps them as `Ledger::time()` and `Ledger::time_before(t)`, with
`require_before(deadline)` and `require_not_before(t)` as sugar, the way Daml builds
`assertWithinDeadline` on `isLedgerTimeLT`. Under (a) the comparison gives the same answers as
reading the time, and it buys nothing at run time. It exists so that contracts written now keep
working unchanged if (b) is adopted later, which is Daml 3's reason for adding it. The docs lead with
it for deadlines.

`Timestamp` stops exposing its field. It gains a `Duration` (microseconds, an `Int`-style checked
wrapper) and checked `+`, `-` and `Timestamp − Timestamp`, which trap on overflow under any build as
#223 decided for `Int`. A result outside SurrealDB's datetime range traps too, matching #233's
`UnstorableTimestamp`. `Date` gets checked `add_days` and `sub_days` on the same terms. The host's
`ledger-time-before` treats `t` at the minimum timestamp as "never before" rather than computing
`t − 1µs`. Q7.

Guests outside a transaction (Layer 1's `local` domain, unit tests against the mock ledger) get the
time the caller passes in.

### L7. The tolerance lives on the topology ledger

The tolerance must be the same at every participant, or two confirmers disagree on one view. The
proposal adds a `DomainParameters` topology transaction, signed by the domain's topology key, folded
like the others, and read as of the request's sequence. Genesis sets 60 s. Q8.

### L8. The orderer drops late requests

A submit carries `max_record_time = ledger_time + tolerance`. The gRPC sequencer refuses to order it
later. On Solana, `order` sees only a batch root, nullifiers and a release, so `max_record_time`
becomes a new instruction argument, checked against the `Clock` before any lock is taken. L5's check
stays the rule; this saves work and frees locks early. Q9.

## 5. Reassignment across domains

Domains' record times are separate clocks. A contract created on a domain whose clock leads, then
reassigned to one whose clock lags, fails L5's input check on the target until the target's record
time, and so a ledger time within tolerance of it, passes `created_at`. That is a delay, not a safety
problem. It is bounded by the skew between the two domains, so it is small between gRPC domains and
can be larger between Solana clusters. The design accepts it. Canton has the same property.

## 6. Scale

The cost is one `i64` per sequenced message, one per envelope and informee tree, one `i64` and a
32-byte salt per input contract, and one comparison and one id recomputation per input. There is no
new round trip and no new store lookup: the inputs are in the view already. The id recomputation is
one hash per input, the same order of work as the view hash.

## 7. Stages

- **T0:** measure `Clock.unix_timestamp`'s drift on the test validator.
- **T1:** L1 on both orderers.
- **T2:** L2, L5's tolerance check, L7, and L6's interface with the `Timestamp` API.
- **T3:** L3 and L4, and L5's input check. Every contract id changes here, so the fixtures and pinned
  ids move.
- **T4:** L8.

## 8. Questions for György

- **Q1.** Fix the ledger time before the contract runs (model (a)) now, and leave Canton's
  time-bounds model (b) to the external-party work? *Recommended: yes.*
- **Q2.** Under (a), a wallet must sign and `Execute` within the tolerance, 60 s by default. Accept
  that for now? *Recommended: yes.* Model (b) lifts it.
- **Q3.** Solana record time from the `Clock` sysvar, clamped non-decreasing, at one-second
  resolution, with the ledger time based on the domain's last record time rather than the node's
  clock? *Recommended: yes, after T0 measures the drift.* Using the relay's clock instead would make
  the relay a time authority no member can check.
- **Q4.** Leave out Canton's preparation time while alt-canton has no command deduplication?
  *Recommended: yes.* It returns with model (b), where it keys the seed and bounds a slow signer.
- **Q5.** Commit `created_at` into the contract id, at the cost of every contract id changing once?
  *Recommended: yes*, as Canton does.
- **Q6.** Authenticate input contracts with a salt (L4), which also closes #71? *Recommended: yes.*
  Without it, the input check is sound only at participants that stored the input.
- **Q7.** Contract API: `ledger-time` and `ledger-time-before`, with deadline sugar, and a checked
  `Timestamp`/`Duration`/`Date` API that traps on overflow and on an unstorable result?
  *Recommended: yes.*
- **Q8.** Put the tolerance on the topology ledger as a `DomainParameters` transaction, 60 s at
  genesis? *Recommended: yes.* A per-node flag is simpler but lets two confirmers disagree.
- **Q9.** Drop late requests at the orderer (L8), last? *Recommended: yes.*
- **Q10.** Move the mediator's wall-clock backstop onto record time, so a decentralized mediator keeps
  it (§5A rule 6), as a follow-up after T1? *Recommended: yes*, outside this design's build.
