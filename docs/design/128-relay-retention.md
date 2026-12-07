# #128 — When the relay may delete a batch

**Issue:** [#128](https://github.com/gyorgybalazsi/alt-canton/issues/128), the relay's batch
directory grows for ever.

**Status:** design, 2026-12-07. No code starts until György merges this document. Draft PR #312
(orphan deletion) waits on it and is rebuilt on §4 once it lands.

**Sources.** The repository was read at `f82628e` (main). Canton was read in its published
documentation on 2026-12-07, not in its source: the pruning reference
(`docs.canton.network/overview/reference/pruning`), the Super Validator pruning guide
(`docs.canton.network/global-synchronizer/production-operations/sv-pruning`), and the Scaladoc of
`SequencerPruning`, `SequencerReference.pruning`, `StoreBasedTopologyStateForInitializationService`
and `UnsequencedSubmission` (`docs.digitalasset.com/operate/3.4` and `3.5`). §2 quotes each claim it
rests on.

---

## 1. The problem

The relay writes every batch to `--batch-dir` before it signs a receipt, and nothing deletes one
(`crates/altcanton-sync/src/relay.rs`). On 2026-12-04 György decided the rule (issue comment):
delete behind every member's acknowledgement, force it after a retention period, answer a pruned
batch with an explicit `pruned`, and delete orphans once their blockhash has expired. Building it on
the 2026-12-06 night shift found two premises false:

1. **An orphan is never safe to delete today.** The program checks a receipt over
   `root ‖ submitter` and nothing about time (`check_receipt`,
   `solana-programs/ordering/programs/altcanton-ordering/src/lib.rs`). A submitter that holds a
   receipt can fetch a fresh blockhash and order the root at any later time, honestly after a
   stall or on purpose. Every reader then stops with `Unserved` at that sequence, and again after
   every restart.
2. **An ordered batch is read again from genesis.** The synchronizer's mediator reads its chain
   from sequence 0 at every start and persists no topology (T9,
   `crates/altcanton-sync/src/on_chain.rs`), and a new participant reads from 0 too. Deleting any
   ordered batch stops the next restarted synchronizer and every participant that joins after it.

This document closes both: §4 bounds a receipt in chain time, §5 says which ordered batches may go
and what each kind of reader receives instead.

## 2. What Canton does

- **A submission carries a deadline in sequencer time.** `UnsequencedSubmission`'s timeout is "the
  point in sequencer time after which the submission cannot be sequenced any more", "typically the
  max sequencing time for the SubmissionRequest". A sequencer therefore knows, from its own clock,
  when a request it holds can no longer be ordered. alt-canton already has the request-side half,
  `max_record_time` (the ledger time design's L8). The relay's receipt has no equivalent.
- **A sequencer deletes behind acknowledgements.** It "never deletes data, e.g., member's previous
  timestamp, unless the member acknowledges that it no longer needs it" (pruning reference).
  Members acknowledge periodically, about once a minute (`SequencerPruning` Scaladoc), and an
  acknowledgement is signed.
- **A retention period forces it.** "As a safeguard to unresponsive members, a sequencer [...] can
  [...] prune without acknowledgements from members" after a window "specified in time". The Super
  Validator guide recommends a `pruningInterval` of 1 hour and a `retentionPeriod` of 30 days. A
  forced prune "disables any other node" that has not read its data, and "a disabled node cannot
  reconnect". "If nodes do need older data, they need to leave the network and join fresh."
- **A long outage does not prune everything at restart.** The reference warns against it and
  offers a minimum amount of blocks to keep.
- **Topology is never pruned, and a joining node does not replay history.** The reference says
  topology state "is not yet pruned". A sequencer's snapshot holds "past topology snapshots up to
  time t", and a member being onboarded downloads its initial topology snapshot
  (`TopologyStateForInitializationService`: the state up to the effective time of the trust
  certificate that names it), rather than reading the sequencer's history from the start.
- **Once pruned to t, a sequencer "will not be able to serve events that precede t."**

## 3. Decisions proposed

| # | Decision | Canton precedent |
|---|---|---|
| D1 | The relay signs a deadline into each receipt, and the program refuses an order whose record time is past it. | `maxSequencingTime` |
| D2 | All deletion is judged in **chain record time**, the time the relay has seen the chain stamp, never the relay's wall clock. | sequencer time |
| D3 | An orphan is deleted once the chain's record time has passed its latest deadline and no sequence names it. | a request past its max sequencing time is dropped |
| D4 | Members sign acknowledgements of their read position; the relay persists the latest per member. | signed acknowledgements |
| D5 | An ordered batch is **compacted** to its broadcast leaf behind the prune point, never deleted outright, in this piece. | topology never pruned |
| D6 | The prune point is the earliest acknowledgement, forced forward after a retention period of 30 days in chain record time. | retention period |
| D7 | A batch compacted below a member that still needs its own leaf answers `pruned`, and that member stops with an ERROR saying it fell behind retention. | forced prune disables the member |

§8 lists the choices György has to make, with a recommendation each.

## 4. The receipt deadline (D1 to D3)

### 4.1 The program

The receipt becomes `root ‖ submitter ‖ not_after`, 72 bytes, where `not_after` is an `i64`
little-endian in microseconds since the Unix epoch, the unit of `Counter::record_time`. `order`
computes `record_time` (L1) **before** the receipt check, and `check_receipt` then requires
`record_time <= not_after`, refusing with a new `OrderingError::ReceiptExpired` declared **last**,
so no existing error is renumbered. A 64-byte receipt fails `WrongReceiptLength`, so an old
submitter cannot order on an upgraded program.

The comparison is the one `max_record_time` uses, against the same monotonic stamp, so the two
deadlines read alike: a request is orderable while `record_time <= min(not_after, max_record_time)`.
They stay separate because they belong to different parties: `max_record_time` is the submitter's
(its ledger time tolerance), `not_after` the relay's (how long it promises to hold an unordered
batch).

### 4.2 The relay

`Store` signs `not_after = max(wall clock, observed record time) + receipt_ttl`, where
"observed record time" is the latest record time the synchronizer's own reader has delivered.
Taking the maximum means a relay whose clock runs behind the cluster's still issues a receipt
that outlives the chain's present, so skew costs liveness at worst, never safety. `StoreResponse`
gains `not_after` (field 3), and the submitter verifies the receipt over all 72 bytes.

**Before it signs, the relay durably records the root's latest deadline**, in a sidecar
`<root>.until` written as `persist` writes a batch (temporary name, `sync_all`, rename, directory
sync), and only ever raised. A root stored twice, by two members or by one retrying, keeps the
later deadline. A missing or unreadable sidecar makes the batch undeletable, never deletable.

`--receipt-ttl-ms` defaults to **120 000**. It must exceed the time from `Store` to the order
transaction's blockhash expiring, which is about 60 s on a public cluster (150 slots) and measured
11 to 12 s on the local validator. A submitter that stalls past it gets `ReceiptExpired`, which
`SolanaOrderer` maps to a new `OrderError::ReceiptExpired` and `SubmitCommands` reports, as it
reports an expired blockhash today.

### 4.3 Why this makes orphan deletion safe

Let `H` be the record time of the latest sequence the relay's reader has delivered. If
`H > not_after(r)`, then every order of root `r` has record time `<= not_after(r) < H`. Record time
never decreases with sequence (L1), so each such order has a sequence below the one that stamped
`H`, and the reader delivers in order, so the relay has already seen it. **The relay therefore
knows every sequence that will ever name `r`**, and if there is none, `r` is an orphan no reader
will ever ask for.

The argument needs nothing about where the reader is, which matters after a restart: a
synchronizer re-reading from genesis has a small `H`, and any root ordered later has a deadline
above that `H`, so nothing is deleted until the reader has seen it.

### 4.4 Housekeeping the #312 review asked for

1. **One relay per directory.** The relay takes an exclusive `flock` on `<batch-dir>/LOCK` at
   start and refuses to start without it.
2. **A failed delete is retried.** The sweep removes a root from its tracker only after
   `remove_file` succeeds, and logs a failure at WARN.
3. **`Store` and the sweep serialize per root.** The sweep holds the root's lock while it re-reads
   the sidecar and deletes; `Store` holds it while it writes the batch and raises the sidecar.
   A store racing a sweep therefore either finds the file gone and writes it again, or raises the
   deadline first, which the sweep's re-read then sees. Because a new deadline is above `H`, the
   sweep never deletes what a fresh receipt covers.
4. **`persist` rewrites a compacted file** (§5.3) instead of returning early on an existing path,
   because a root may be stored again after it was ordered and compacted.
5. **The `on_chain.rs` wiring gets a `ChainDomain` validator test** (seventh suite group).

## 5. Ordered batches (D4 to D7)

### 5.1 Who reads an ordered batch, and what they need

| Reader | Reads from | Needs from an old batch |
|---|---|---|
| A running participant | its cursor (`Start::After`) | its own leaf and the broadcast leaf, from its cursor on |
| A restarted participant | its persisted cursor | the same |
| A participant joining later | genesis | the broadcast leaf only: it was no member at that sequence, so `Fetch` already gives it nothing else (`reader.rs`, `proven`) |
| A restarted synchronizer's mediator | genesis (T9) | the broadcast leaf only below the live head: it folds topology there and settles no old request |
| A participant re-created on an empty store under an existing member id | genesis | its own old leaves, which retention may have dropped |

**Every reader that starts from genesis needs only broadcast leaves**, which carry the topology
transactions (`Envelope::broadcast` in `altcanton-sync/src/topology.rs`) and the mediator's
settlement notices (`mediator.rs`). That is what makes compaction enough for this piece.

### 5.2 Acknowledgements (D4)

`Relay` gains `Acknowledge(member, sequence, signature)`, signed by the member's key over
`altcanton-relay-ack-v1 ‖ member ‖ sequence`, a new separator that joins
`no_domain_separator_is_a_prefix_of_another`. It means "I have durably applied everything up to
`sequence` and will not ask for anything before it". The relay keeps the maximum per member in
`<batch-dir>/acks`, written atomically. A replay is harmless, because only a larger value counts,
and a member acknowledging beyond what it read harms only itself, as in Canton.

A participant acknowledges its domain's applied watermark, and the mediator its reader's position,
every `--ack-interval-ms` (default 60 000, Canton's once a minute), and only after the store write
that made the watermark durable. A gRPC-ordered domain has no relay and sends none.

A member admitted at sequence `a` counts as having acknowledged `a - 1` until it acknowledges
itself, because it has no leaf in any earlier batch. A member removed at `r` keeps counting until it
acknowledges `r` or the retention period passes it, because it may still be reading towards `r`.

### 5.3 Compaction (D5)

Behind the prune point the relay **replaces a batch file with its compacted form**: the
`topology_seq`, the broadcast leaf and its proof, exactly what `Fetch` returns to a non-member. The
proof is computed once, at compaction, from the full batch. The root still proves it, so a reader
verifies a compacted answer as it verifies any other.

A batch `r` is compacted when **both** hold:

- the chain's record time has passed its deadline (`H > not_after(r)`, §4.3), so no later order of
  it can come; and
- every sequence that names `r` is below the prune point `P` (§5.4).

**A compacted batch is never deleted in this piece.** Deleting it would stop every reader that
starts from genesis, and the only fix is Canton's: persist the synchronizer's topology and onboard a
new participant from a topology snapshot. That changes the trust model, because a joining node
would believe the synchronizer about which topology transactions exist rather than re-proving each
against the chain. §8 Q3 proposes it as its own issue.

### 5.4 The prune point (D6)

`P = max(min over counted members of their acknowledgement + 1, F)`, where `F` is the first
sequence whose record time is at least `H - retention`. `--retention` defaults to **30 days** and
`--pruning-interval` to **1 hour**, Canton's Super Validator defaults. The sweep for orphans and for
compaction runs on the same interval.

**`H` is chain record time, so a long outage prunes nothing by itself.** The chain stamps record
time only when something is ordered, and a synchronizer that was down for 40 days sees its first
new order before `F` moves. That is the outcome Canton's "minimum amount of blocks to keep" buys,
reached without the extra setting.

### 5.5 A pruned answer (D7)

`FetchResponse` gains `bool pruned = 4`: the relay compacted this batch and cannot serve the
caller's own leaf. The broadcast leaf is still served. The reader then:

- **accepts the broadcast leaf alone** below `own_leaves_from`, a new `ReaderConfig` field. The
  synchronizer sets it to the live head it reads at start (T9 needs nothing more there). A
  participant sets it to 0;
- **stops otherwise**, with a new `ReadError::Pruned { relay, sequence, root }`, logged at ERROR as
  "this node fell behind the relay's retention at sequence N; it must rejoin as a new participant".
  That separates a pruned batch from a silent or lying relay, which the 2026-12-04 decision asked
  for. Today the same case retries for `--fetch-timeout-ms` and stops as `Unserved`.

`pruned` is the relay's claim, as Canton's "disabled" is the sequencer's. The relay is already
trusted for availability (the Solana ordering design, "The relay stays trusted for availability"),
and withholding a batch was always possible. §8 Q4 asks whether a reader should check the claim
against the chain.

## 6. What changes, by crate

| Where | Change |
|---|---|
| `solana-programs/ordering` | 72-byte receipt, `record_time` before `check_receipt`, `ReceiptExpired` last; rebuilt `.so` fixtures (`just build-program`). The program's address does not change. |
| `altcanton-chain` | `relay::receipt_message` takes `not_after`; `relay::ack_message`; the submitter verifies 72 bytes and maps `ReceiptExpired`; the reader's `pruned` arm, `own_leaves_from`, `ReadError::Pruned`. |
| `altcanton-proto` | `StoreResponse.not_after`, `FetchResponse.pruned`, `Acknowledge`. |
| `altcanton-sync` | Sidecars, directory lock, per-root locks, the acknowledgement store, the sweep (orphans and compaction), `--receipt-ttl-ms`, `--retention`, `--pruning-interval`; the mediator acknowledges. |
| `altcanton-participant` | Acknowledges each chain domain's watermark every `--ack-interval-ms`. |
| `docs/book` | The relay chapter states the retention rule. |

### Build order

1. **R1, the receipt deadline:** program, receipt, sidecar, submitter error. Nothing is deleted yet.
2. **R2, orphans:** #312 rebased onto R1's deadlines, with §4.4.
3. **R3, acknowledgements:** the RPC, its store, and both senders. Nothing is compacted yet.
4. **R4, compaction and `pruned`:** the prune point, compaction, the reader's arm.

Each is one PR. R2 and R3 can run in parallel after R1; R4 needs both.

## 7. Testing

- **The program (LiteSVM, workspace group):** an order at `record_time == not_after` lands and one
  microsecond later fails `ReceiptExpired`; a 64-byte receipt fails `WrongReceiptLength`; a
  receipt whose `not_after` bytes were altered fails the precompile. **Sabotage row:** `<=` to `<`
  in the deadline check must redden the boundary test.
- **The relay:** a store after a sweep's decision rewrites the file; a sidecar raised by a second
  store keeps the batch; a missing sidecar is never deleted; a second relay on one directory refuses
  to start; a failed `remove_file` stays tracked.
- **§4.3's argument as a test:** a relay restarted at genesis with an orphan whose deadline is
  past the record time of sequence 0 but not past the head's keeps it until its reader reaches the
  head.
- **The prune point:** a member admitted late does not hold `P` back; a removed member holds it
  until it acknowledges its removal or retention passes; `H` that does not move never moves `F`.
  **Sabotage row:** `>=` to `>` in `F`'s record-time comparison.
- **Readers (`chain_reader.rs`, validator group):** a participant joining after compaction reaches
  the head; a restarted synchronizer reaches the head over compacted batches; a participant behind
  a forced prune stops with `Pruned`, not `Unserved`, before its fetch timeout.
- **`ChainDomain` (seventh group):** an order made after its receipt expired is refused, and the
  domain keeps running over a swept orphan.

## 8. Questions for György

**Q1. Receipt deadline in the program (D1). Recommended: yes.** It is the only way to make orphan
deletion safe, and it is Canton's max sequencing time. The alternative, never deleting orphans,
lets any member grow the relay's disk without ordering anything. Cost: a program and fixture
change, and old receipts stop working.

**Q2. Default `--receipt-ttl-ms` of 120 s. Recommended: 120 s.** Twice a public cluster's
blockhash lifetime. Shorter deletes orphans sooner and refuses slow submitters more often; the
saving is small, because the sweep runs hourly anyway.

**Q3. Compact ordered batches now, and file Canton's onboarding snapshot as its own issue.
Recommended: yes, both.** Compaction removes every payload addressed to a member, which is nearly
all of the directory, and keeps the property that a node believes the chain, not the relay, about
what was ordered. What stays grows with topology changes and with one settlement notice per
request, which matters at Canton scale. The follow-up issue would persist the synchronizer's
topology (closing T9's accepted gap) and let a new participant start from a topology snapshot at
its admission, as Canton does, after which compacted batches below `P` can be deleted too. The
alternative is to build the snapshot first and delete outright, which is a bigger design and blocks
#312 for longer.

**Q4. Trust the relay's `pruned` answer. Recommended: trust it, as Canton trusts its sequencer.**
A reader could instead check the claim: read the counter's current record time and refuse a
`pruned` answer for a sequence younger than the retention period as `Lied`. That needs the
retention period to be a domain parameter in the topology rather than relay configuration, which
Canton does not do.

**Q5. Retention of 30 days and a pruning interval of 1 hour. Recommended: Canton's defaults.**
The demos are unaffected, because nothing they run is that old.

**Q6. Build this independently of participant pruning (#254). Recommended: yes.** The 2026-12-04
decision said to build it with #254. Canton prunes a sequencer and a participant independently, and
a participant prunes behind ACS commitments, which the relay has no part in. Keeping them apart
lets R1 to R4 start now.

**Q7. A participant left behind by a forced prune rejoins as a new participant. Recommended:
yes, Canton's "leave the network and join fresh".** Allowing it to rejoin under its old id with a
fresh store would need it to read only broadcast leaves for its own past, and it would then miss
contracts it was a stakeholder of, which only an ACS import could restore.

## 9. Acceptance criteria

- The program refuses an order whose record time is past the receipt's `not_after`, with
  `ReceiptExpired` declared last; LiteSVM tests pin the boundary and a sabotage row reddens it.
- The relay never deletes or compacts a batch that a sequence it has not yet seen could name: it
  waits until the chain's record time passes the root's durably recorded latest deadline.
- An orphan is deleted at the first sweep after that; a failed delete is retried; one relay holds a
  batch directory at a time.
- Members send signed acknowledgements; the relay persists them; the prune point follows §5.4,
  including the late-admitted and removed-member rules and the retention bound in chain record time.
- Behind the prune point an ordered batch keeps its broadcast leaf and proof only; a participant
  joining after compaction and a restarted synchronizer both read to the head.
- A member that needs a compacted batch's own leaf stops with `ReadError::Pruned` and an ERROR
  naming the sequence, not with `Unserved` after its fetch timeout.
- `--receipt-ttl-ms`, `--retention`, `--pruning-interval` and `--ack-interval-ms` exist with the
  defaults György chose, and the docs book's relay chapter states the rule.
- The validator groups pass, with output pasted in each PR that touches the chain path.
