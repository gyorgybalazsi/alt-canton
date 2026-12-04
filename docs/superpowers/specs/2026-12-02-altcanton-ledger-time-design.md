# Ledger time for contracts

2026-12-02, revised 2026-12-03 after an independent review. **Approved by György on 2026-12-03
with every recommendation (Q1 to Q10).** Model (b) goes to the external-party work, as issue #240.
**Amended on 2026-12-03 after a second independent review** (§9), and on 2026-12-04 after a third
review of the amendment (§10). Q11 to Q14 are new; György approved them as recommended on
2026-12-04, with §10's refinements. Q4's premise is corrected. It answers his question of 2026-12-02: how Daml's `getTime` reads an agreed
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
   take hours. alt-canton has command deduplication since #213, with no preparation time; Q4 asks
   whether it needs one.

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

- **gRPC sequencer:** its own clock, clamped so each stamp is greater than the last. The clamp lives
  as long as the numbering does: today's sequencer persists neither, so a restart starts a new
  numbering and a new clamp together. A sequencer that persists its sequence persists the last stamp
  with it.
- **Solana counter:** the program reads the `Clock` sysvar's `unix_timestamp`, clamps it to the
  counter's last value, stores it in the counter, and returns `(sequence, record_time)`. The counter's
  layout and the return data both change, so the reader's decoding changes too, existing counters are
  re-initialized, and the `.so` fixtures are rebuilt.

`Clock.unix_timestamp` is the validators' stake-weighted estimate at one-second resolution. It can
drift from real time, and mainnet has lagged by minutes before. L2 therefore does not compare it with
the submitter's own clock. T0 measured it on `solana-test-validator` 4.2.2 at `--ticks-per-slot 8`:
`Clock` stayed within 1.2 s of the host clock over ten minutes and never went back. Q3.

An existing counter cannot be re-initialized, because `initialize` fails on an account that exists. A
counter created before T1 fails every `order` with Anchor's 3003, and takes a new relay key or a reset
ledger (`solana.rs`, `initialize_if_absent`).

Only the ordering authority's time is safe here (§5A rule 6), and the record time is the only clock a
confirmer checks. The other clocks in this design, the participant's in L2, only *pick* a time.

### L2. The participant picks a ledger time, and the root hash covers it

The participant that interprets the command picks the ledger time as the later of:

- the domain's current time, read fresh at submission, and
- the latest creation time among the inputs it knows.

**The domain's current time.** Canton takes the participant's wall clock on every path
(`ApiInteractiveSubmissionService`, `currentLedgerTime`, read 2026-12-03 at `3694e3f`). A gRPC domain
does the same, because its sequencer's clock is a machine clock like the participant's. **A Solana
domain departs from Canton here, for a reason Canton does not have:** its record time is the cluster's
`Clock`, a stake-weighted estimate rather than a machine clock, and it can drift from any machine's by
more than the tolerance. A participant clock would then fail L5 on every request. So the participant
reads the latest finalized slot's `getBlockTime`, a fresh reading of the authority's own clock. The
finalized block lags the tip by a few seconds (T0 measured about 2.6 s), well inside the tolerance.
Solana's slots advance with no traffic, so the reading moves on a quiet domain too. An earlier draft
used the domain's *last observed* record time; that rejected the first request after any quiet spell
longer than the tolerance, because a record time moves only when something is ordered. Q11.

**The domain is known only after interpretation**, because a request routes to the domain its inputs
sit on (piece 2a). The participant therefore interprets with a provisional time: the named domain's
time when the request names one, and its own clock otherwise. After routing it reads the routed
domain's time. The provisional time stands when it is within half the tolerance of that reading and
no earlier than every input's `created_at`; otherwise the participant re-runs with the routed domain's
time. On a gRPC domain the two readings are the same clock, so this never re-runs.

**A ledger time ahead of the domain waits.** When an input's `created_at` pushes the ledger time past
the domain's current time, the participant delays the submission until the domain's time reaches it,
as Canton's `CommandSubmissionServiceImpl.submitTransactionWithDelay` does. A request is then delayed,
never rejected for a time the submitter could not avoid. If interpretation meets an input created
later than the chosen time, it re-runs with the later time, up to a retry limit. **Every such move
re-runs**, unlike Canton, which moves the time without re-running when the transaction never read it
(`dependsOnTime`, §2 item 4). Here `created_at` enters every contract id (L3, L4), so a moved time
changes the ids even when the contract never read the time, and check 2 would reject ids derived from
the old one. The same holds for the provisional time above.

**Wire and hash.** `ledger_time` travels on the envelope beside the submitters. The mediator rebuilds
the root hash from `InformeeTree { root_hash, submitters_hash, root_view_hashes }`
(`confirmation.proto`, `hash.rs` `root_hash_from_parts`), so the tree gains `ledger_time` too.
`ROOT_DS` moves from `altcanton-root-v1` to `-v2`, and the body appends the ledger time as a fixed
eight-byte big-endian `i64` with no length prefix. A decoder refuses a ledger time outside SurrealDB's
datetime range. Re-interpretation is handed the envelope's ledger time, which is a change to the
conformance path.

**Reassignments carry no ledger time, and get a root hash of their own.** Today they share
`root_hash_from_parts` and `ROOT_DS` with transactions: `reassignment.rs`'s `root_hash_of` and
`informee_tree`, the wallet's `review_reassign`, and the mediator's one check at `mediator.rs` l.125.
`hash.rs` therefore splits it in two. `transaction_root_hash` uses `ROOT_DS` v2 with the ledger time;
`reassignment_root_hash` uses a new `REASSIGN_ROOT_DS`, `altcanton-reassign-root-v1`, with the body
today's `root_hash_from_parts` writes. Every reassignment's root hash changes once. The informee tree's
`ledger_time` is a proto3 `optional int64`, because a plain `int64` defaults to 0, a valid 1970 time:
present means a transaction, and the mediator recomputes with `transaction_root_hash`; absent means a
reassignment, and it uses `reassignment_root_hash`. A transaction tree that drops the field hashes
under the other separator, so its root hash no longer matches the one every view envelope's
recipients recompute, and they reject it. A reassigned contract's `created_at` and salt travel inside
the contract, which the reassignment's hash covers (L3). Canton's unassignment carries no ledger time
either.

**Wallets.** A wallet signs a root hash that covers the ledger time, so a slow wallet fails the
tolerance. `PrepareResponse` gains `ledger_time`, and the wallet's recomputation of the root hash
(`wallet.rs`) includes it, so the wallet signs a time it has seen and shows it. The wallet does not
compare it with its own clock. On a Solana domain the cluster's time may sit more than the tolerance
from any machine's, and a clock check would then refuse every request. Nor would it protect much: inside
the tolerance a participant can pick any time, which is Q13's softness. A participant that picks a time
outside the tolerance only gets its request rejected by L5. Q2, Q12.

### L3. Each created contract commits to its creation time

A contract's `created_at` is the ledger time of the transaction that created it. Under (a) it is known
while the contract runs, so the id derivation hashes it in (L4 gives the derivation). It is written,
with the salt, to the `created` record and carried in every place the contract travels: an
`InputContract` in a view (its proto and so the inputs hash), and a reassignment (and so
`reassignment.rs`'s `root_hash_of`, or an unassignment could change it). Every contract id changes
once. Q5.

### L4. Input contracts are authenticated

Binding `created_at` into the id proves nothing to a participant that cannot recompute the id.
`InputContract` gains the contract's salt. The derivation in `ids.rs` becomes:

- `salt = SHA-256(SALT_DS ‖ node_seed)`, with a new separator `SALT_DS = altcanton-contract-salt-v1`,
  so the salt reveals nothing of the seed and no other node's seed derives from it;
- `id = SHA-256(CID_DS ‖ salt ‖ created_at ‖ package ‖ code ref ‖ arguments ‖ signatories ‖
  observers)`, with `CID_DS` bumped a version. `created_at` is a fixed eight-byte big-endian `i64`
  with no length prefix. Every other field is written as `derive_contract_id` writes it today: the
  salt length-prefixed like the seed it replaces, and the signatories and the observers each sorted
  and length-prefixed.

Both separators must pass `no_domain_separator_is_a_prefix_of_another`. Check 2
(`seeds.rs`, `check_seeds_and_ids`) derives the salt from the seed it re-derives and takes the
envelope's ledger time as `created_at`. A recipient of an input recomputes its id from the salt and
the fields, and refuses a mismatch with `ReasonCode::ContractId`. This closes #71's gap for every
field, not only the time.

This is Canton's `ContractAuthenticationData` and `recomputeUnicum`, reimplemented. Canton's salt is
built differently (`UnicumGenerator`, `ContractSalt.createV1`, read 2026-12-03 at `3694e3f`): an HMAC
keyed by the view's salt over the synchronizer, the mediator, a UUID, the view position and the create
index. alt-canton's node seed already binds the transaction (its seed is drawn from the participant's
entropy, `derive_transaction_seed`) and the create's position (§6.4), so one hash of it gives the same
two properties Canton's salt has: unique per create, and unlinkable to other nodes' secrets. Q6.

### L5. Two new recipient checks, after Canton

In §9, beside the existing checks:

- **Time tolerance:** reject when `ledger_time < record_time − tolerance` or
  `ledger_time > record_time + tolerance`, Canton's two-sided form (`TimeValidator.checkTimestamps`),
  with saturating arithmetic and never `abs()`, which panics at `i64::MIN`. Else a new
  `ReasonCode::LedgerTime`.
- **Inputs in the past:** every input's `created_at ≤ ledger_time`, else a new
  `ReasonCode::InputFromTheFuture`.

The two codes extend §7.2's closed set, and this design amends §7.2 to list them. Both checks are
pure functions of ordered, authenticated data, so every confirmer reaches the same answer. That holds
for every host of a multi-host party (#211), since all of them read the same record time and
tolerance.

**A deadline is soft by the tolerance.** A submitter may pick any ledger time within the tolerance
of the record time, so it can act up to 60 s past a deadline, or claim to be up to 60 s early.
Canton behaves the same way. The contract docs name this. Q13.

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
`UnstorableTimestamp`. The contract crate has no `Date` yet (only the host's `Value` does); when the
nested-values stages give guests one, it gets checked `add_days` and `sub_days` on the same terms. The host's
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
becomes a new instruction argument, an `Option<i64>` because the mediator's release orders carry no
ledger time. The program checks it against the record time it would stamp, `Clock.unix_timestamp × 10⁶`
computed with checked arithmetic and clamped to the counter's last stamp, before any lock is taken,
so a clock that went back cannot let a late request in, and refuses with a new `OrderingError` variant at the end of the
enum. The chain reader's `order_arguments` accepts exactly the instruction's arguments and nothing
after, so it changes in the same step, or every order would stop parsing. The argument is public on
the chain, which §5A rule 3 permits: it is a time, not a party or a payload. L5's check stays the
rule; this saves work and frees locks early. Q9.

**A refusal settles the command.** An `OrderedTooLate` refusal, or the gRPC sequencer's, means the
request will never be ordered, so the submitter reports a rejection, frees the change in
deduplication (`dedup.rs`), and does not retry the same request. An outcome the submitter does not
know, such as a Solana send that never confirmed, resolves the same way once the domain's record time
passes the request's `max_record_time`, as Canton's `TransactionSubmissionUnknown(maxSequencingTime)`
does. Today `Pending::unknown` holds such a change for the whole seven-day window. T4 builds both.

## 5. Reassignment across domains

Domains' record times are separate clocks. A contract created on a domain whose clock leads, then
reassigned to one whose clock lags, has a `created_at` ahead of the target's time. L2 then picks a
ledger time no earlier than `created_at` and delays the submission until the target's time reaches
it, so the request waits rather than failing L5's input check. That is a delay, not a safety
problem. It is bounded by the skew between the two domains, so it is small between gRPC domains and
can be larger between Solana clusters. The design accepts it. Canton has the same property.

## 6. Scale

The cost is one `i64` per sequenced message, one per envelope and informee tree, one `i64` and a
32-byte salt per input contract, and one comparison and one id recomputation per input. There is no
new round trip and no new store lookup: the inputs are in the view already. The id recomputation is
one hash per input, the same order of work as the view hash.

## 7. Stages

- **T0:** measure `Clock.unix_timestamp`'s drift on the test validator.
- **T1:** L1 on both orderers, with L8's program and reader changes, so the program, its `.so`
  fixtures and the reader change once.
- **T2:** L2, L5's tolerance check, L7, and L6's interface with the `Timestamp` API.
- **T3:** L3 and L4, and L5's input check. Every contract id changes here, so the fixtures and pinned
  ids move.
- **T4:** the rest of L8: the gRPC sequencer's refusal, the submitter setting `max_record_time`, and
  a refusal or a passed `max_record_time` settling the command in deduplication.

## 8. Questions for György

- **Q1.** Fix the ledger time before the contract runs (model (a)) now, and leave Canton's
  time-bounds model (b) to the external-party work? *Recommended: yes.*
- **Q2.** Under (a), a wallet must sign and `Execute` within the tolerance, 60 s by default. Accept
  that for now? *Recommended: yes.* Model (b) lifts it.
- **Q3.** Solana record time from the `Clock` sysvar, clamped non-decreasing, at one-second
  resolution? *Recommended: yes*; T0 measured the drift. **Amended 2026-12-04:** this question also
  based the ledger time on the domain's last record time, the rule §9 found blocking. Q11 replaces
  that part. Using the relay's clock instead would make
  the relay a time authority no member can check.
- **Q4.** Leave out Canton's preparation time? *Recommended: yes.* **Corrected 2026-12-03:** the
  question said alt-canton has no command deduplication, which is wrong; #213 added it
  (`altcanton-participant/src/dedup.rs`), with a window on the participant's wall clock. The
  recommendation stands for another reason: Canton's preparation time keys the transaction seed, and
  `ids.rs`'s `derive_transaction_seed` already draws the participant's entropy instead. It returns
  with model (b), where it bounds a slow signer. Q14 asks about the dedup window.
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
- **Q11.** Take a gRPC domain's current time from the participant's clock, as Canton does, and a
  Solana domain's from the latest finalized slot's block time, read fresh at submission; and delay a
  submission whose ledger time is ahead of the domain's? *Recommended: yes.*
- **Q12.** A wallet sees the ledger time in `Prepare`'s answer and signs it? *Recommended: yes.*
  **Amended 2026-12-04:** the wallet no longer refuses a time far from its own clock (L2, §10).
- **Q13.** Accept that a contract's deadline is soft by the tolerance (60 s), as in Canton, and say so
  in the contract docs? *Recommended: yes.*
- **Q14.** Measure the deduplication window in record time rather than the participant's clock, as a
  follow-up once T1 lands? *Recommended: yes*, outside this design's build.

## 9. The second review, 2026-12-03

A second independent reviewer read the approved design against main and Canton. It found one blocking
problem and seven others, and the sections above now carry the fixes:

- **Blocking:** basing the ledger time on the last observed record time rejected the first request
  after a quiet spell. L2 now reads the domain's time fresh and delays a request that is ahead (Q11).
- Q4's premise was wrong (Q4 corrected, Q14).
- Reassignments' root hash was unspecified (L2).
- The salt and id derivation were not spelled out, and Canton's salt was not cited (L4).
- L8's extra argument would have made the reader drop every order (L8, T1).
- A wallet could not see the ledger time it signs (L2, Q12).
- The tolerance check needed exact arithmetic (L5).
- A deadline's softness needed a named accept (L5, Q13).
- Nits: `ROOT_DS` is bumped rather than a new separator added, the contract crate has no `Date`, the
  public `max_record_time`, the sequencer's clamp across restarts, §7.2's reason-code amendment, and
  `root_view_hashes` in the informee tree.

## 10. The third review, 2026-12-04

A third independent reviewer read the amendment against main at `772b55a` (T1) and Canton. It found
nothing blocking in the protocol: the quiet-domain fix holds, L1 and L8 match what T1 built, and the
Canton claims it checked hold. It found these, and the sections above carry the fixes:

- Reassignments shared the transaction root hash, so bumping `ROOT_DS` would have broken them. L2 now
  splits the hash and makes the informee tree's ledger time an `optional` field.
- Q12's wallet clock check would refuse every request on a drifting Solana domain, and protected less
  than it claimed. It is dropped (L2, Q12).
- The Solana time source is a departure from Canton, not Canton's time proofs, and now says so (L2).
- L1 called the record time the only clock in the design; it is the only one a confirmer checks.
- Q3 still asked to base the ledger time on the last record time; it now points to Q11.
- §2 item 8 still said alt-canton has no deduplication.
- A refused or unknown request stayed pinned in deduplication for seven days. L8 and T4 now settle it.
- Every time move must re-run, unlike Canton, because the time enters contract ids (L2).
- Nits: §5 said a reassigned contract fails where it now waits, T0's result and the impossibility of
  re-initializing a counter go in L1, L4's derivation is spelled out byte for byte, and a paragraph in
  L5 moved.

The domain a request routes to is known only after interpretation, which the amendment did not
handle; L2 now interprets with a provisional time and re-runs when the routed domain's time is far
from it.

## 11. Building T3, 2026-12-04

T3 built L3, L4, L5's input check and L2's input floor. Where the build had to choose, it chose
this, and each point is open to the pilot:

- **The salt is written as the seed was: 32 bytes, no length prefix.** L4 said "length-prefixed
  like the seed it replaces", but `derive_contract_id` never prefixed the seed. Both are fixed
  width, so the next field's prefix still starts at a fixed offset. `CID_DS` is
  `altcanton-cid-v3`, and `derive_contract_id_byte_format_is_pinned` rebuilds the preimage byte by
  byte.
- **The salt and the creation time travel on every create, and check 2 compares them.** A view's
  create carries both on the wire (`transaction.Create` fields 8 and 9), so a recipient stores
  them as it stores the rest of the create. Check 2 refuses a salt that does not derive from the
  create's node seed, a creation time other than the envelope's ledger time, and an id that does
  not derive from both. The view hash covers both fields too, which a sabotage run showed is
  redundant with check 2; it is kept so the hash covers everything a view says.
- **The input check reads every declared copy, duplicates included,** in the view and every
  subview, and refuses a copy whose id does not derive as `contract_id` before it reads that
  copy's time. A reassignment's carried contract gets the same id check, at every recipient, and a
  holder's comparison with its own copy covers the salt and the creation time.
- **Issue #71's comparison stays, and is now implied for an honest store.** An authentic declared
  copy and a correctly stored one derive the same id, so they cannot differ. It still catches a
  store record that disagrees with an authentic copy, in every field the id commits to: the
  independent review found it compared five of the seven, so it now compares the salt and the
  creation time too. Those two arms guard only against a store record that disagrees with its own
  id, since a declared copy that differs from an honest record already fails as `contract_id`;
  the second review said so, and the submitter's floor reads its own store, not this check.
  Removing the comparison would save one store read per input; that is the pilot's call.
- **A request whose input is ahead of the domain waits until the domain's time is within half
  the tolerance of the ledger time**, the margin L2 already grants a provisional time, rather
  than until the ledger time itself as Canton's `submitTransactionWithDelay` does. A wait longer
  than the whole tolerance is refused as `unavailable`, so a client retries later rather than
  holding a call open for minutes, and the whole wait is bounded so a domain whose time stops
  refuses the request. The wait comes after decomposition, the vetting check and the
  nullifiers, so a request those refuse is refused at once rather than after the wait. No test
  stops the domain's clock mid-wait: under the default 60 s tolerance the bound is at least a
  minute, and that is a named accept. The bound also assumes a read of the domain's time
  returns; the gRPC orderer reads the local clock, and the Solana one makes two RPC calls with
  no timeout of their own.
- **The second independent review, after main's router was merged in**, found the merge sound
  and four low points. A settling re-interpretation forgot which domains' times could not be
  read, so a floor that moved the time could route the request to an unreachable domain and
  refuse it; the settle loop now routes around them too. Three named accepts: the router's
  refusals of an external party, of an input that moved since routing, and a failed nullifier
  read come after the wait, because they run when the request is ordered; the wait does not
  check that a domain clock jumping during one sleep overshot the window, which only a jump
  larger than the tolerance within a second could do; and no test combines the floor with a
  router move, a two-domain path that is correct on reading.
- **A run without a ledger time stamps its creates at 0.** Only Layer 2's own tests run that way;
  both participant paths set the time, and check 2 refuses a create stamped with any other time
  than the envelope's.
- **A `created` record stores `salt` (bytes), `created_at_micros` (the integer every read takes)
  and `created_at`**, a datetime in canton-event-graph-syncer's shape for the explorer. None of
  the three names joins `RESERVED_CREATED`: a payload is stored as its own `create_arguments`
  object since the nested payload values design, so a payload field of those names collides with
  nothing, and refusing `created_at` would refuse a likely field name.


## 12. Building T4, 2026-12-04

T4 is built in two parts. **T4a** is the orderers' refusal and what the submitter does with it.
**T4b** settles an unknown outcome once the domain's record time passes `max_record_time`.

- **Both orderers refuse an order past its `max_record_time`, before any lock or sequence.** The
  gRPC sequencer stamps the record time it would give, refuses with `OrderedTooLate` when that
  passes the maximum, and leaves its sequence and its clamp where they were. A stamp at the
  maximum itself is in time, as the Solana program's `record_time <= max_record_time` is. Over
  gRPC the refusal travels as `DEADLINE_EXCEEDED` with the maximum's 8 bytes as details, and the
  client reads it back into the same variant, as piece 4's refusals do. On Solana the submitter
  maps the program's error 6018 to the same variant.
- **A request's `max_record_time` is its ledger time plus the tolerance the submitter read at
  `Prepare`.** A confirmer reads the tolerance at the request's sequence, so a tolerance changed
  in between makes the two differ; the confirmers' check stays the rule, and this one only saves
  work. Reassignments and the mediator's orders carry none: a reassignment has no ledger time.
- **A refusal is `ABORTED`, and the change is free before the client hears of it.** Canton
  answers the same case with `NOT_SEQUENCED_TIMEOUT`, category `ContentionOnSharedResources`,
  which is `ABORTED` (`TransactionProcessor.scala`, `TimeoutError`, at 3694e3f, read 2026-12-04).
  A guard dropped after a refusal used to free the change on a spawned task, so a retry straight
  after the refusal was refused as in flight; `Pending::refused` now frees it first.
- **Every answer marks the guard done only after its write** (found by independent review). A
  client that hung up while an answer awaited the store dropped a guard already marked done, so
  nothing released the change until the process restarted. The four answers had the pattern, and
  `refused` repeated it. No test drops a guard mid-answer; it is a named accept, since it needs a
  store slow enough to hold the await.
- **A gRPC `DEADLINE_EXCEEDED` is a refusal only with the server's 8 bytes.** A transport
  timeout carries none and stays `Rpc`, which keeps the change refused, because its request may
  have landed. A test pins that direction.
- **T4b needs the record time a participant has applied up to, which no store records yet.** An
  unknown outcome may be settled only when this node has applied a message stamped after the
  request's `max_record_time` and never saw the request sequenced: a request that was sequenced
  is settled by its verdict, which may come later than the maximum. Canton's
  `InFlightSubmissionTracker` settles on the same condition. That means the watermark carries the
  record time, written by every applying path in the same transaction, and the dedup record
  carries `max_record_time` and the sequence the apply path saw. Until T4b, such a change stays
  refused for the deduplication window, as before T4.

T4b, as built:

- **Every write that moves a domain's watermark writes the sequence's record time beside
  it**, in the same transaction: a skipped sequence, a topology sequence, a reassignment, a
  verdict with nothing to write and an applied transaction. Both orderers stamp record times
  that never decrease along the sequences, so a watermark whose record time passes a request's
  `max_record_time` has been carried past every sequence the request could have taken.
- **A `pending` record carries `max_record_time`**, and the apply loop writes `seen`, the
  sequence of this node's own request, as soon as it decodes it, before anything can refuse it
  and before the watermark moves. It finds the record by domain and root hash, as
  `observeSequencedRootHash` finds Canton's (`InFlightSubmissionTracker.scala`, at 3694e3f,
  read 2026-12-04). Every request reaches its sender, because the sender hosts every submitter
  (check 0) and a submitter is an informee of its root action.
- **The settlement is a read, not a write.** `lookup` returns nothing for a `pending` or
  `unknown` record with no sequence from the submitter, no `seen`, and a maximum its domain's
  watermark has passed, so the change takes a fresh `pending` record on its next submission.
  Canton publishes a rejection event at the timeout instead; alt-canton has no command
  completion stream to publish one on, and the next submission is the only reader.
- **A record also keeps the watermark it was written under, and settles only once the
  watermark has moved past it** (found by independent review). The gap check makes every
  sequence after a domain's first applied one pass through the apply loop, but a fresh store
  may start part-way through: a node that stopped before its first apply on a domain could
  resume past its own request without seeing it, and a multi-hosted submitter's other hosts
  could still commit that request. A record written before the domain's first apply never
  settles. The same rule keeps a renumbered gRPC sequencer, whose sequences the watermark
  reads as already applied and whose record time it therefore never updates, from settling
  anything against the stale time.
- **Named accepts.** No Solana-group test checks that the reader delivers this node's own
  order to it so that it is marked `seen`; the mark is the apply loop's, which both orderings
  share. `record_seen` scans `dedup` by domain and root hash with no index, as the acceptance
  `write_projection` writes already does. No test pins the record time the apply loop passes
  to a verdict's write: one dropped there leaves the watermark's time behind until the next
  sequence, which settles later, never sooner. `lookup` checks the record's state, though a
  record with no sequence is never `accepted`, so the check is redundant (its sabotage row
  stays green). A request whose own envelope this node cannot decode is never marked
  seen; this node then cannot confirm it either, and a submitter it hosts is a confirming
  party, so the request commits only if another host confirms for that party. A record from
  before T4b has no maximum and stays refused for the window.
