# #128 — When the relay may delete a batch

**Issue:** [#128](https://github.com/gyorgybalazsi/alt-canton/issues/128), the relay's batch
directory grows for ever.

**Status:** design, 2026-12-07. **György chose every recommendation on 2026-12-07**: Q1 to Q9 in
§8 are decided as recommended. Draft PR #312 (orphan deletion) is rebuilt on §4 as R2.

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
- **A joining node does not replay history; it starts from the topology store.** The reference
  says topology state "is not yet pruned": that is the topology *store*, from which onboarding
  snapshots are served. The sequencer's event log, topology broadcasts included, is pruned like any
  other event. A sequencer's snapshot holds "past topology snapshots up to time t", and a member
  being onboarded downloads its initial topology snapshot (`TopologyStateForInitializationService`:
  the state up to the effective time of the trust certificate that names it), rather than reading
  the sequencer's history from the start.
- **Once pruned to t, a sequencer "will not be able to serve events that precede t."**

## 3. Decisions proposed

| # | Decision | Canton precedent |
|---|---|---|
| D1 | The relay signs a deadline into each receipt, and the program refuses an order whose record time is past it. | `maxSequencingTime` |
| D2 | All deletion is judged in **chain record time**, the time the relay has seen the chain stamp, never the relay's wall clock. | sequencer time |
| D3 | An orphan is deleted once the chain's record time has passed its latest deadline and no sequence names it. | a request past its max sequencing time is dropped |
| D4 | Members sign acknowledgements of their read position; the relay persists the latest per member. | signed acknowledgements |
| D5 | An ordered batch is **compacted** to its broadcast leaf behind the prune point, never deleted outright, in this piece. | none directly: it stands in for Canton's topology store and onboarding snapshot, which alt-canton lacks (§5.3) |
| D6 | The prune point is the earliest acknowledgement, forced forward after a retention period of 30 days in chain record time, keeping a minimum number of sequences. | retention period, minimum blocks to keep |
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
`SolanaOrderer` maps to a new `OrderError::ReceiptExpired`. `SubmitCommands` answers it as it
answers `OrderedTooLate`, with `ABORTED` and "submit again" (`submission.rs`), because a resubmit
fixes it, and `may_have_landed` is false for it. The mediator's own verdict and release orders use
the same submitter, and it treats `ReceiptExpired` as it treats an expired blockhash: it stops, as
it does today on any order it could not place but a stale release (corrected in R1, which found
that an earlier draft of this sentence promised a retry the mediator does not make).

**Batches stored before R1 have no sidecar.** Once the upgraded program is deployed, no 64-byte
receipt can order anything, so at its first start the R1 relay adopts every sidecar-less batch
with `not_after = max(wall clock, H) + receipt_ttl`, as if it had just been stored. That is safe
only if the program it orders on is already upgraded. The local validator preloads the program at
every start, so the demos and tests meet it by construction; an operator of a long-lived cluster
upgrades the program before the relay.

### 4.3 Why this makes orphan deletion safe

Let `H` be the record time of the latest sequence the relay's reader has delivered. If
`H > not_after(r)`, then every order of root `r` has record time `<= not_after(r) < H`. Record time
never decreases with sequence (L1), so each such order has a sequence below the one that stamped
`H`, and the reader delivers in order, so the relay has already seen it. **The relay therefore
knows every sequence that will ever name `r`**, and if there is none, `r` is an orphan no reader
will ever ask for.

**The relay needs the root of every ordered sequence, not just its envelopes.** Today
`Delivery` carries none, and for an order whose submitter is no member the reader never calls
`Fetch`. R2 adds `root` to `Delivery` (draft #312 already does), and one hook at the reader's
output, on both the catch-up and the live path of `pump`, records `sequence → root` and the record
time, index first and `H` second, so `H` never runs ahead of the index.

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
| A restarted synchronizer's mediator | genesis (T9) | the broadcast leaf only below the live head: it folds topology there and settles no old request (`altcanton-sync/src/lib.rs`, `pump`) |
| A participant re-created on an empty store under an existing member id | genesis | its own old leaves, which retention may have dropped |

**Every reader that starts from genesis needs only broadcast leaves**, which carry the topology
transactions (`Envelope::broadcast` in `altcanton-sync/src/topology.rs`; the fold refuses one that
is not a broadcast), and also the mediator's settlement notices and `check_tree` rejection verdicts
(`mediator.rs`) and the 3a `--submit` payload (`altcanton-participant/src/main.rs`). That is what
makes compaction enough for this piece.

### 5.2 Acknowledgements (D4)

`Relay` gains `Acknowledge(member, next, signature)`, signed by the member's key over
`altcanton-relay-ack-v1 ‖ counter ‖ member ‖ next`. It means "I will never need my own leaf of a
sequence below `next`". It does not promise never to read below `next`: the mediator re-reads from
genesis at every start, for broadcast leaves only. **The counter's address binds the ack to one
domain**: one participant key can serve two chain domains (`chain_multidomain.rs`), and an ack
without it could be replayed from one domain's relay to the other's, move its prune point past
where that participant is, and stop it. The relay verifies the signature under the member's key as
of the topology at `next - 1`, the last sequence the ack covers, so a member whose key was
replaced, or who was removed since, can still acknowledge. It keeps the maximum per member in
`<batch-dir>/acks`, written atomically. A replay on the same domain is harmless, because only a
larger value counts, and a member acknowledging beyond what it read harms only itself, as in Canton.

The relay's separators (`altcanton-relay-store-v1`, `-fetch-v1`, and now `-ack-v1`) live in
`altcanton-chain`, which `no_domain_separator_is_a_prefix_of_another` in `altcanton-validation`
cannot see. R3 adds the same check in `altcanton-chain`, over all three.

A participant acknowledges `applied_seq + 1` for each chain domain, every `--ack-interval-ms`
(default 60 000, Canton's once a minute), and only after the store write that made the watermark
durable. A gRPC-ordered domain has no relay and sends none. **The mediator sends nothing**: it runs
in the relay's own process, and its `next` is its reader's position, which already bounds `H`.

**Who counts.** Every member of the topology at the head, and every member removed since its last
acknowledgement. A member admitted at `a` with no acknowledgement counts as `next = a`, because it
has no leaf in an earlier batch; a member re-admitted counts as `max(stored, a)`. A genesis member
therefore starts at `next = 0`.

**A removed member stops counting once its `next` passes its removal `r`.** A batch ordered after
`r` may still carry its leaf, because a submitter may build at an older topology sequence (T8). The
member may therefore meet `pruned` if it keeps reading past its own removal; it has nothing left to
do on the domain by then, and this design accepts that.

A participant run without a store reports no watermark and never acknowledges, so it holds `P`
back until the retention period passes it. That mode is the 3a test path, not a deployment.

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

`P = max(min over counted members of next, F)`, where `F` is the smaller of the first sequence
whose record time is at least `H - retention`, and `head - min_keep`, with `head` the last
sequence the relay has read. `--retention` defaults to **30 days** and `--pruning-interval` to
**1 hour**, Canton's Super Validator defaults. `--retention-min-sequences` (`min_keep`) is Canton's
"minimum amount of blocks to keep". The sweep for orphans and for compaction runs on the same
interval.

**A long outage of the whole domain is the case `min_keep` exists for.** `H` stands still while
nothing is ordered, but the first order after a 40-day outage moves it to the present, and `F`
then passes everything from before the outage. Without `min_keep`, the next sweep would compact
every batch a member that is still catching up has not acknowledged. §8 Q8 asks for its default.
The relay also skips forced pruning until its reader has reached the live head it read at start,
so a restart alone never forces anything.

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

A reader from before R4 that receives a compacted answer sees no own leaf and stops with `Lied`, so
the relay and every reader upgrade together; inside this repository they always do.

## 6. What changes, by crate

| Where | Change |
|---|---|
| `solana-programs/ordering` | 72-byte receipt, `record_time` before `check_receipt`, `ReceiptExpired` last; rebuilt `.so` fixtures (`just build-program`). The program's address does not change. |
| `altcanton-chain` | `relay::receipt_message` takes `not_after`; `relay::ack_message` binds the counter; `Delivery.root`; a separator test over the relay's three; the submitter verifies 72 bytes and maps `ReceiptExpired`; the reader's `pruned` arm, `own_leaves_from`, `ReadError::Pruned`. |
| `altcanton-proto` | `StoreResponse.not_after`, `FetchResponse.pruned`, `Acknowledge`. |
| `altcanton-sync` | Sidecars and the adoption of old batches, directory lock, per-root locks, the `sequence → root` index fed from `pump`, the acknowledgement store, the sweep (orphans and compaction), `--receipt-ttl-ms`, `--retention`, `--retention-min-sequences`, `--pruning-interval`; the mediator's reader position counts as its acknowledgement; `ReceiptExpired` in the mediator. |
| `altcanton-participant` | Acknowledges `applied_seq + 1` for each chain domain every `--ack-interval-ms`; maps `ReceiptExpired` to `ABORTED`. |
| `docs/book` | `solana-ordering.md` states the retention rule. |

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
- **§4.3's argument as a test:** a relay restarted at genesis keeps a root that is ordered above
  its reader's position, with a deadline below the head's record time, until its reader passes that
  sequence; a true orphan with the same deadline goes at the first sweep after `H` passes it.
- **Acknowledgements:** an ack signed for another counter is refused; an ack from a removed member
  verifies under its key at `next - 1`. The `altcanton-chain` separator test covers all three
  relay separators.
- **The prune point:** a member admitted late does not hold `P` back; a removed member holds it
  until its `next` passes its removal or retention passes; `H` that does not move never moves `F`;
  after a jump in `H`, the last `min_keep` sequences stay.
  **Sabotage row:** `>=` to `>` in `F`'s record-time comparison.
- **Readers (`chain_reader.rs`, validator group):** a participant joining after compaction reaches
  the head; a restarted synchronizer reaches the head over compacted batches; a participant behind
  a forced prune stops with `Pruned`, not `Unserved`, before its fetch timeout.
- **`ChainDomain` (seventh group):** an order made after its receipt expired is refused, and the
  domain keeps running over a swept orphan.

## 8. Questions for György, decided 2026-12-07 as recommended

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
what was ordered. What stays grows with topology changes and with one settlement notice (or
rejection verdict) per request, which matters at Canton scale. **Weigh one more cost:** a reader
from genesis also pages `getSignaturesForAddress` from the first order, and stops with `LedgerGone`
once its RPC node has dropped that history. The local validator keeps it, but public RPC nodes are
not archival, so on a real cluster joining from genesis fails sooner or later whatever the relay
keeps. That makes the snapshot the lasting fix, and compaction the step that unblocks #312 now. The follow-up issue would persist the synchronizer's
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

**Q8. `--retention-min-sequences` defaults to 100 000. Recommended: 100 000.** It bounds what a
domain-wide outage can force-compact to whatever is older than the last 100 000 sequences, and
costs at most that many batches of disk. Canton exposes the setting without a documented default.
Setting it to 0 gives up the protection.

**Q9. `ReceiptExpired` answers `ABORTED`. Recommended: yes**, as `OrderedTooLate` does, because
the caller fixes it by submitting again. `UNAVAILABLE` would tell a client to retry the same call.

## 9. Acceptance criteria

- The program refuses an order whose record time is past the receipt's `not_after`, with
  `ReceiptExpired` declared last; LiteSVM tests pin the boundary and a sabotage row reddens it.
- The relay never deletes or compacts a batch that a sequence it has not yet seen could name: it
  waits until the chain's record time passes the root's durably recorded latest deadline.
- An orphan is deleted at the first sweep after that; a failed delete is retried; one relay holds a
  batch directory at a time.
- Members send signed acknowledgements bound to the domain's counter; the relay persists them; the
  prune point follows §5.4, including the late-admitted and removed-member rules, the retention
  bound in chain record time and `min_keep`.
- Batches stored before the deadline existed are adopted at first start and become deletable.
- Behind the prune point an ordered batch keeps its broadcast leaf and proof only; a participant
  joining after compaction and a restarted synchronizer both read to the head.
- A member that needs a compacted batch's own leaf stops with `ReadError::Pruned` and an ERROR
  naming the sequence, not with `Unserved` after its fetch timeout.
- `--receipt-ttl-ms`, `--retention`, `--retention-min-sequences`, `--pruning-interval` and
  `--ack-interval-ms` exist with the
  defaults György chose, and the docs book's Solana ordering chapter states the rule.
- The validator groups pass, with output pasted in each PR that touches the chain path.
