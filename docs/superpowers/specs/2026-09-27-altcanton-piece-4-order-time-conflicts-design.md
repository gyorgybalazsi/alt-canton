# Piece 4: conflict detection at order time

**Goal:** the ordering authority refuses to order a request that would consume a contract another
request in flight is already consuming. Each request declares one nullifier per contract it
consumes, the ordering layer holds the set of nullifiers in flight, and the verdict that settles a
request releases its nullifiers.

**Status:** approved by György on 2026-10-02, with every recommended default (N2, N3, N4, N5, N9,
N11, N12) and one addition, N15, which he asked for the same day. N9's `D` is fixed at
`initialize`; no instruction changes it later, and a new relay key is how a deployment changes it.
The rest are implementation details a plan builds on.

**Sources.**

- `2026-09-12-altcanton-solana-ordering-design.md`, lines 37-51, which name this piece.
- The 3d design's §5A rule 7 (lines 269-273), §11 (lines 1069-1100), §10's silent-mediator accept
  (line 1037), and the accept at lines 2444-2448 that a request whose tree never reaches the
  mediator holds every recipient's locks for ever.
- `2026-09-27-altcanton-2c-reassignment-design.md`, R3 and R10, for what an unassignment consumes.
- `2026-09-27-altcanton-topology-ledger-design.md` T6, which makes the synchronizer's chain keypair
  the key that orders the mediator's verdicts.
- `2026-09-26-altcanton-canton-reassignment-reading.md` section 3, for Canton's activeness checks.

**Every code reference below was read at `436c3dd`** (the working tree of 3-2, "wip 3-2").

---

## 1. What changes, in one paragraph

Today a conflict is found by each participant, after ordering. `LockRegistry`
(`crates/altcanton-validation/src/locks.rs:19-64`) holds, in memory, each contract that a request
in flight consumes and this participant holds (`consumed_and_held`, `locks.rs:69-79`). §9's
check 8 (`check_view_conflict`, `locks.rs:95-107`, called at
`crates/altcanton-participant/src/confirm.rs:108`) rejects a second request under
`ReasonCode::Conflict`, and the verdict releases the lock (`apply.rs:474`, `apply.rs:482`). After
this piece, the submitter puts one 32-byte nullifier per consumed contract beside its batch, and
the ordering authority refuses the order when any of them is already held. On gRPC the set lives in
the sequencer actor (`crates/altcanton-sync/src/sequencer.rs:142-227`), beside `next`. On Solana it
lives in the ordering program, one account per held nullifier, beside the `Counter`
(`solana-programs/ordering/programs/altcanton-ordering/src/lib.rs:92-98`). The mediator's verdict is
ordered together with the release of its request's nullifiers, in one order item.

---

## 2. What this piece is, and what it is not

**It is:**

- A nullifier: its preimage, its domain separator, and who computes it (N1, N2, N6).
- An in-flight lock set in both orderings, with take at order, release at verdict, and a
  sequence-bounded expiry (N3, N5, N8, N9; record-time-bounded since issue #310).
- A refusal at order time that the submitter reports under the existing `conflict` code (N4).
- A participant check that the ordered nullifiers cover every consumed contract it holds (N7).
- The program change: new `order` arguments, lock accounts, four new errors appended after
  `InitializerIsNotTheRelay` (N10, N11).

**It is not:**

- **A permanent spent set.** N3 recommends releasing on approve as well as on reject. The
  participants' check 4 (activeness against the store) already refuses a contract consumed by an
  approved transaction, so a permanent set would duplicate it at the cost of unbounded growth.
- **A change to the mediator's view of content.** The mediator reads nullifiers as opaque hashes,
  as it reads view hashes (§4 rule 4).
- **Durable pending state.** Participants still lose their pending entries on restart
  (`locks.rs:3-5`). What changes is that the order-time set survives a participant's restart.
- **Signatures for parties** (piece 5), **several relays**, or **a public chain**. The Solana
  design's bound to a local validator still holds.
- **Locks for fetches, non-consuming exercises or creates.** Only what `collect_consumed`
  (`locks.rs:81-87`) collects today, plus 2c's halves (N13).

---

## 3. Decisions

Each decision states its default, the alternatives with one consequence each, and a label.
**"György"** means the choice changes what he gets and waits for him. **"Detail"** means a plan can
build on the default.

### N1. The nullifier's preimage (Detail)

**Default:** `H(altcanton-nullifier-v1 ‖ domain ‖ contract id ‖ reassignment counter)`, through
`canon`'s length-prefixed writer like every hash here. The separator is the fourteenth in
`crates/altcanton-validation/src/hash.rs` (the thirteen sit at lines 20-37) and must pass
`no_domain_separator_is_a_prefix_of_another`. The counter is 2c's R3 counter, read from the store,
0 for a contract never reassigned.

- *Contract id alone:* the program then holds a value any holder of the id recognises without
  hashing, and a contract that moves A to B and back to A publishes the same value on A twice.
- *Without the counter:* one store read fewer, and a contract's return to a domain links publicly
  to its earlier residence there.
- *Without the domain:* two domains' sets would hold the same value for one contract, which links
  a reassignment across two counters.

### N2. The nullifier is unsalted (György)

**Default:** no salt. Rule 3 holds, because a contract id is itself a hash
(`altcanton-model`'s `derive_contract_id`) and the program sees only a hash of it.
**What leaks:** anyone who knows a contract id can compute its nullifier and see on the chain when
the contract was locked, and so when it was archived or unassigned. Every stakeholder learns that
anyway. **A party that learned the id only by witnessing a fetch did not**, and Canton does not
tell it.

- *Salted with a stakeholder-only secret:* closes that leak. It needs a per-contract secret that
  the store does not keep (2c section 10 already records that the store keeps no node seed), and
  that must not travel in an `InputContract`, because a fetch's view carries the whole contract to
  its witness. Roughly a store property, a view field and a new rule for who receives it.
- *Salted with a per-request random value:* the program can no longer compare two requests' values,
  so it detects nothing.

### N3. The set holds in-flight locks, released by the verdict either way (György)

**Default:** a nullifier is taken when its request is ordered and released when that request's
verdict is ordered, **approve or reject**. This is a direct replacement for §11's locks, which
release on every verdict (`apply.rs:482`).

- *Spent on approve, released on reject:* Canton's lock semantics plus a permanent spent set. It
  refuses a later consume of an archived contract at order time rather than at check 4. It grows by
  one account per contract ever consumed, never reclaims that rent on Solana, and needs the gRPC
  sequencer to persist a set whose counter it does not persist.
- *Spent at order, whatever the verdict:* §5A rule 7 read literally. A rejected request burns the
  contract for good, so a timeout, a conformance failure or any member that knows a contract id
  can destroy it. Not viable.

### N4. A conflicting request is refused, not ordered (György)

**Default:** the ordering authority refuses the whole order. No sequence is assigned, no
participant sees the request, and the submitter's `Submit` call fails. The submission service
answers its client with a status naming `conflict`, the code §5A rule 7 reserved for this
(`crates/altcanton-validation/src/reason.rs:22`). `OrderError` gains `Conflict { nullifier }`
(`crates/altcanton-chain/src/lib.rs:56-102`).

- *Ordered, marked rejected:* the batch takes a sequence, the mediator issues a reject verdict with
  `conflict`, and the client reads its outcome through the ordinary verdict path. It costs a
  sequence, a mediator round and a verdict per conflict. On Solana the transaction must succeed to
  take a sequence, so the program would publish a "conflicted" mark per order.

### N5. Both orderings enforce it, and on gRPC the set lives in the sequencer (György)

**Default:** the gRPC sequencer actor holds the set beside `next` (`sequencer.rs:143`), in memory.
`Command::Submit` (`sequencer.rs:32-36`) gains the nullifiers and an optional release, and its reply
becomes a `Result`, so a refusal takes no sequence (`sequencer.rs:154-155` then runs only on
success). Both orderings then give the same answer to the same traffic, and every test written
against the in-process sequencer also describes the chain.

- *gRPC keeps §11 only:* no sequencer change. The two orderings then disagree about when a
  conflict is found, and the demo's gRPC run shows behaviour the chain run does not.
- *The mediator holds the set:* it sees a request only after ordering, so this is N4's
  ordered-and-marked alternative in another place.

### N6. The submitter computes the nullifiers, and they travel beside the batch (Detail)

**Default:** `confirmation_request` (`crates/altcanton-participant/src/request.rs:183`) returns
the nullifiers with the envelopes. The submitter can compute every one: `contract_index`
(`submission.rs:550`) already fails for a consumed target the submitter's store cannot read, so it
holds every contract it consumes and its counter. The nullifiers travel in the order item, outside
the batch root: `SubmitRequest` (`crates/altcanton-proto/proto/sequencer.proto:17`) and
`SequencedMessage` (`:29`) gain `repeated bytes nullifiers`, and on Solana they are `order`'s
arguments, which the chain reader reads from the transaction (`reader.rs:124-137`). **The relay
cannot alter them**, because a reader takes them from the chain, not from `Relay.Fetch`.

- *Inside a broadcast envelope:* the program cannot read an envelope, so it could not check them.
- *Bound into the root hash:* adds nothing, because the ordered item is already the binding every
  reader sees, and it would change every pinned root-hash test.

### N7. Recipients check coverage, under a new code (Detail)

**Default:** a recipient recomputes the nullifier of each contract that `consumed_and_held`
returns for its views, and rejects a view whose nullifier the ordered item lacks, under a new
`ReasonCode::UndeclaredConsumption` (`"undeclared_consumption"`), appended after the last variant
so no code's position moves. **Without this check a submitter can omit a nullifier and the
order-time set sees nothing.** The check runs where check 4 runs, at the participants hosting the
consumed contract's signatories, which are informees of every consuming view.

- *Reuse `conflict`:* the client then cannot tell a race it lost from a request its own node built
  wrong.
- *No check, trust the submitter:* an omitted nullifier falls through to §11's locks (N12) or, if
  those go, to nothing.

### N8. The verdict carries the release, atomically (Detail)

**Default:** the mediator orders its verdict batch with `release = request sequence`, and the
ordering authority releases every nullifier that request holds, in the same order item. The
aggregator already knows the request's sequence (`Aggregator::request_sequence`,
`crates/altcanton-sync/src/mediator.rs:395`), and the nullifier list comes from the request's own
`SequencedMessage`. Both verdict paths carry it: `submit_addressed_verdict` (`mediator.rs:916`) and
`submit_verdict`'s `check_tree` rejection (`mediator.rs:972`). A replay from the settled-roots
record carries none.

- **Only the mediator may release.** On gRPC the sequencer compares `sender` with the configured
  mediator; `sender` is unauthenticated there, which §17 already accepts. On Solana the `Counter`
  gains `mediator: Pubkey`, set at `initialize`, and a release must be signed by it. Under T6 that
  is the synchronizer's chain keypair, which already orders verdicts (`crates/altcanton-sync/src/main.rs:148`).
- **A release names a lock its request no longer holds, and the order fails** (`StaleRelease`).
  That happens only after N9's expiry. The mediator then orders the same root as a `timeout`
  reject with no release, and remembers it as rejected. Today a failed verdict order stops the
  mediator (`mediator.rs:754-767`), so this one error gets its own arm.
- *Release in a separate order after the verdict:* two items, so a verdict can land and its
  release fail, or the reverse, and an approve can land after its lock expired.

**The atomicity is what makes an approve safe.** An approving verdict can be ordered only while its
request still holds every lock, so no second request consuming the same contract can have been
ordered in between.

### N9. A lock expires by sequence (György); by record time since issue #310

**Default:** a held nullifier may be taken over by a new order once the counter has advanced `D`
sequences past its holder: `next >= holder + D`. `D` is a domain parameter, set at `initialize` on
Solana and by a new `--lock-ttl` flag on the gRPC synchronizer, **defaulting to 40**, twice the
mediator's `deadline_offset` default of 20 (`crates/altcanton-sync/src/config.rs:71`). *Amended
2026-12-06:* issue #86 moved the mediator's deadline to record time, and `D` stays in sequences, so
the two are no longer in a fixed ratio. A lock taken over before the mediator times its request out
is safe: N8 turns that request's approve into a `timeout` reject. **It costs liveness, though:** `D`
sequences can now pass inside the confirmation timeout, under honest load or under junk traffic,
and a takeover then rejects a request the mediator would have approved. Moving `D` to record time
is a follow-up of its own (issue #310).

*Amended 2026-12-08 (issue #310): `D` is in record time.* A held nullifier may be taken over only by
an order whose record time is strictly past the record time the lock was taken at plus `D`:
`record_time > taken_at + D`, strictly past, as the mediator's deadline is. A takeover restarts
`taken_at`. The gRPC synchronizer's flag is `--lock-ttl-ms`, **default 60 000**, twice the default
confirmation timeout of 30 s, and it refuses a `D` that is not strictly above `--confirmation-timeout-ms`; the old
`--lock-ttl` is refused as unknown. On Solana the counter's `lock_ttl` holds `D` in microseconds,
each `Lock` account records `taken_at` after its bump, and a synchronizer starting against an existing
counter refuses one whose `lock_ttl` is not strictly above its confirmation timeout. So a lock
outlives its request's deadline, and no count of orders, honest or junk, can expire it first.
**One residual is accepted:** an approve decided on a response stamped near the deadline is ordered
later, by the verdict's own trip to the orderer (about 2.5 s on Solana), and a lock is safe only
while that trip ends within `D - T` of the deadline. `D - T` is the margin, 30 s by default; a
verdict slower than that falls back to N8's `timeout` reject, which is safe. Canton holds no locks at its sequencer;
its participants hold theirs until the verdict or the request's timeout, which is the outcome this
matches.

**Why expiry is not optional.** The 3d accept at lines 2444-2448 already names a request whose tree
never reaches the mediator: no aggregation starts, no verdict is ever issued, and its locks are held
for ever. Its only recovery today is restarting the participant, which clears the in-memory
registry. **An order-time lock does not live in the participant, so that recovery stops working.**
A mediator restarted under T9 settles no old request either. Without expiry, one submitter that
omits its tree wedges a contract on the chain permanently.

- *No expiry, and an admin call releases by hand:* the wedge becomes an operator task, with a new
  privileged instruction.
- *Wall-clock expiry:* §5A rule 6 says only the sequence rule (the ordered rule, since issue #86) is safe to decentralize, and the
  program reads no reliable clock of its own.

**What `D` costs.** A contract whose request dies holds for `D` further sequences. On a quiet
network the counter does not move, and a refused order does not move it either, so the lock waits
for other traffic. A live mediator's wall-clock backstop (`deadline_backstop_ms`, 30 s) still
issues a timeout verdict, which releases.

### N10. On Solana, one account per held nullifier (Detail)

**Default:** a PDA per nullifier, seeds `[b"lock", counter, nullifier]`, holding `holder: u64`,
`payer: Pubkey` and `bump`. `order` takes the lock accounts as remaining accounts, creates an absent
one through the system program, rewrites an expired one, and refuses a live one with
`NullifierHeld`. A release closes the account and returns its rent to the recorded payer, so a
submitter pays for a lock only while it holds it. **The account's existence is the check**, so no
account grows and no scan runs.

Rent, computed and not measured: 49 bytes of data plus the 128-byte account overhead, at Solana's
documented 3480 lamports per byte-year over the two exempt years, is about 1,232,000 lamports
(0.0012 SOL) per lock, refunded at release. The plan measures it with
`getMinimumBalanceForRentExemption`.

- *One fixed-capacity set account:* 32 bytes per nullifier in a transaction instead of 65, so
  about twice as many per request. It caps the in-flight set, so a member can fill it and stop
  every order, and each insert scans it.
- *A permanent PDA, never closed:* N3's rejected alternative, with rent never returned.

**The `Counter` gains `mediator` and `lock_ttl` after `bump`**, because the chain reader reads
`next` at a fixed offset (`crates/altcanton-chain/src/reader.rs:236`). A counter created before this
piece has the old size, so its program version cannot read it. **A new relay key is the
migration**, as the PDA's seeds already make it for every test and demo run.

### N11. A request consumes at most K contracts on the chain (György)

**Default:** keep the 1232-byte transaction the Solana design fixes, and refuse a request with more
than `K` nullifiers at the submitter, before `Relay.Store`, with a named `OrderError`. **An
estimate of `K` is 10**: today's `order` transaction holds about 526 bytes (one signature, six
account keys including the system program, the blockhash, the 176-byte ed25519 receipt, and
`order`'s discriminator, root and vector length), and each nullifier adds a 32-byte key, a
one-byte index and 32 bytes of data. The plan measures `K` in LiteSVM and pins it. gRPC has no cap.

- *The v1 transaction format (4096 bytes):* about 55 per request. It changes the Solana design's
  constraint and the client's transaction building.
- *Address lookup tables:* a fresh PDA per request would need a fresh table per request, which is a
  second transaction and a slot's wait before ordering.
- *Split the locks across transactions:* no longer atomic with the order, so a conflict can arrive
  between them.

### N12. §11's locks stay as a second check (György)

**Default:** keep `LockRegistry` and check 8 unchanged. The pending map it shares a key with stays
anyway, for the verdict phase and the duplicate guard (`apply.rs:144`). With order-time detection
on, check 8 fires in exactly one case: N9's expiry lets a second request take a lock while the
first's verdict is still coming, and the first then fails `StaleRelease`. The participant's own lock
rejects the second request meanwhile, so the network never has two approvable requests on one
contract. Canton's rule is the participant-side lock, so this keeps that rule where it was.

- *Remove them, as the Solana design's line 49 words it:* 60 lines go, check 8 becomes N7's
  coverage check alone, and the expiry race above then rests on the mediator's deadline being
  shorter than `D`, which is configuration rather than a check.

**The plan must show which check reddens for each case**, per the repository's rule that two guards
on one condition need a sabotage row each (see section 6).

### N13. Reassignment takes locks on both halves (Detail)

**Default:** an unassignment consumes on the source (2c R3 and R10), so it declares
`N(source, c, n − 1)`, the counter the contract holds there. An assignment declares
`N(target, c, n)`, which locks the contract on the target until its verdict, as Canton locks it
(`AssignmentProcessingSteps.computeActivenessSet`, the reassignment reading lines 210-212). A
transaction consuming `c` on the target while its assignment is in flight is then refused at order
time. The coverage check (N7) applies at every recipient holding the contract, which for an
assignment is the reassigning participants. `on_reassignment` keeps its §11 lock (`apply.rs:286`)
under N12's default.

- *Unassignment only:* an assignment can race a transaction on the target, and only a
  participant's own lock orders them.

### N14. Restart persists nothing new (Detail)

**Default:** each set lives exactly as long as the counter it sits beside. The gRPC sequencer's
counter starts at 0 in every process (`sequencer.rs:143`), so its set starting empty is consistent
with it. The program's set is on the chain with its counter, and survives every restart. A restarted
participant rebuilds nothing, and a restarted mediator leaves its old requests to N9's expiry.

- *Persist the gRPC set:* a gRPC sequencer that restarts already restarts its stream at 0, and a
  persisted set would outlive the sequences it names.

### N15. The mediator times out a lock no verdict will release (Detail, asked for by György)

**Default:** the mediator tracks every ordered item that carries nullifiers and was not sent by
itself, keyed by the item's sequence. A verdict ordered with `release = seq` clears the entry. An
entry still open at its deadline, which is §13's record-time deadline (the item's record time plus
the confirmation timeout, since issue #86) or its wall-clock backstop,
whichever fires first, makes the mediator order a **release-only item**: no envelopes and
`release = seq`. The ordering authority releases the item's locks exactly as N8 does, and the
order advances the counter.

**Why.** N9's expiry counts sequences, and a quiet network moves none, while a refused order moves
none either. Without this rule, an item whose tree never reached the mediator holds its contracts
until unrelated traffic arrives, and an honest retry on that contract is refused meanwhile. The
mediator's wall-clock backstop already settles every request it aggregates. This rule extends the
backstop to the items it does not aggregate. These are a tree-less item, a tree repeating a live
root, and a replay of a settled root, whose item takes locks of its own that N8 left to `D`.

**The mediator sees every such item.** The gRPC sequencer delivers every sequence to every
subscriber, with an empty envelope list where nothing is addressed to it
(`crates/altcanton-sync/src/sequencer.rs:166-176`, read at `4694d51`), and N6 puts the nullifiers in
the `SequencedMessage` itself rather than in an envelope. On the chain the reader takes them from
the `order` transaction, which every member reads. `D` stays the last resort, for a mediator that
is down.

- *A release-only item that names a lock already taken over:* it fails `StaleRelease` like N8's,
  and the mediator drops the entry with a warning, since nothing is left to release.
- *A restarted mediator* forgets its entries (N14), so its predecessor's items fall back to `D`.

---

## 4. The program

```rust
#[account] pub struct Counter { pub relay: Pubkey, pub next: u64, pub bump: u8,
                                pub mediator: Pubkey, pub lock_ttl: u64 }
#[account] pub struct Lock    { pub holder: u64, pub payer: Pubkey, pub bump: u8 }

pub fn initialize(ctx, relay: Pubkey, mediator: Pubkey, lock_ttl: u64) -> Result<()>;
pub fn order(ctx, batch_root: [u8; 32], nullifiers: Vec<[u8; 32]>, release: Option<u64>)
    -> Result<u64>;
```

**`order` keeps its four rules** (`lib.rs:34-63`) and adds three after rule 2, in this order:

5. **Release.** When `release` is present the submitter is `counter.mediator`, the remaining
   accounts begin with the locks to release, and each one's `holder` equals `release`. Each is
   closed to its `payer`, whose account follows it.
6. **Take.** For each nullifier, the next remaining account is its PDA. An absent one is created
   with the submitter as payer; one whose `holder + lock_ttl <= next` is rewritten (since issue
   #310: one whose `taken_at + lock_ttl < record_time`, in microseconds); any other is
   refused with `NullifierHeld`. A duplicate within one list is refused too.
7. **The sequence is assigned last**, so a refusal leaves `next` unchanged.

**Four errors, appended after `InitializerIsNotTheRelay`** (6011), because the tests pin the numbers
and a variant in the middle renumbers the rest: `NullifierHeld` (6012), `DuplicateNullifier`
(6013), `NotTheMediator` (6014), `StaleRelease` (6015). The Solana submitter maps a failed order
with custom error 6012 to `OrderError::Conflict` and 6015 to a new `OrderError::StaleRelease`.

**The CPI to the system program is outbound**, so rule 3, which bans calling `order` through CPI,
is untouched. Compute for ten account creations is not measured; the plan measures it against the
200,000-unit default and adds a compute-budget instruction before the receipt if needed, which rule
4 permits.

**The reader** (`parse_order`, `reader.rs:128`) accepts the new data layout and puts the
nullifiers and the release into the `SequencedMessage`. `order_instruction`
(`crates/altcanton-chain/src/solana.rs:61`) gains both arguments and the account list.
`the_three_copies_of_the_program_address_agree` is unaffected, because the address does not move.

---

## 5. Canton, and the repository's policy

**Canton's sequencer does not detect conflicts.** It orders and delivers batches of encrypted
views, and cannot read which contracts a request consumes. Each participant runs its own conflict
detection in the confirmation phase: an activeness check that locks the contracts a request
consumes, rejects a second request on a locked contract, and releases the locks when the mediator
rejects. The 2c reading, which read Canton at `c548c9b` on 2026-09-26, cites that check for
reassignment (`UnassignmentProcessingSteps.localRejectFromActivenessCheck`,
`AssignmentProcessingSteps.computeActivenessSet`). **Canton's transaction-side conflict detector was
not read for this design**, because no Canton checkout is available in this environment. The
sentences on the transaction path are **inferred** from Canton's public documentation and from 3d
§11, which followed Canton, and they name no symbol for that reason. A plan that adopts anything
from Canton's detector must read it first.

**This piece is a departure, not a derivation.** §2 of the 3d design governs derivations: each
names its Canton origin, and "naming an origin also covers departing from it". Its second rule, that
a decision whose reason is absent from Canton's code is not adopted, governs what this repository
takes from Canton. This piece takes nothing new from Canton. It moves the lock from the participant
to the ordering layer for reasons of this repository's own, which §5A rule 7 states and which the
pilot wrote. **So the policy is met by naming the origin** (Canton's participant-side activeness
lock), **what this does instead** (an in-flight lock at the ordering layer), **and what it costs**
(section 7). N12's default keeps Canton's rule in place as well.

**One inferred reason Canton has for its choice does not apply here.** Canton's sequencer sees
ciphertext and could not compute a nullifier. Here the submitter computes it and the program only
compares hashes, so rule 3 holds. This is an inference about Canton's design, not something read in
its code, and nothing here rests on it.

**Rule 7's reason is weaker than it reads, and this design says so.** It claims order-time
detection would "make a conflict's outcome deterministic". On one domain with one mediator, today's
outcome is already fixed by the order: every participant holding a consumed contract sees the two
requests in the same sequence, locks for the first and rejects the second. What order-time detection
adds is narrower:

1. **The conflict is found once**, before any participant validates or any mediator aggregates the
   second request.
2. **It survives a participant's restart**, which today empties the registry (`locks.rs:3-5`).
3. **It is enforced where the order is**, which every node already trusts, rather than at each
   holder separately.

---

## 6. Tests the plan should carry

**Both orderings, where the behaviour is shared.** A test module generic over `Orderer` runs against
`SequencerHandle` in the workspace group and against LiteSVM for the program. The validator group
gets one end-to-end conflict.

- **Two requests consuming one contract**: the second is refused, `next` did not move, and the
  client sees `conflict`.
- **A rejected request releases**: the second, sent after the reject, orders and commits.
- **An approved request releases** (pins N3): a third request consuming the archived contract
  orders, and the participants reject it under `consistency`. A permanent set would refuse it at
  order time instead.
- **A tree-less item releases on a quiet network** (pins N15): an item with nullifiers and no tree
  is ordered, nothing else is, and after the backstop the mediator's release-only item frees the
  contract, so a retry orders.
- **A replay's locks release** (N15): a settled root replayed in an item that takes locks gets them
  released without waiting for `D`.
- **Expiry at the boundary**: take-over refused at `next = holder + D − 1`, accepted at
  `holder + D`.
- **A stale release**: after a take-over, the first request's verdict fails `StaleRelease`, the
  mediator orders a `timeout` reject with no release, and the new holder's lock is intact.
- **Only the mediator releases**: another sender's release is refused (`NotTheMediator` on the
  chain).
- **An omitted nullifier**: the holding participant rejects under `undeclared_consumption`.
- **Reassignment**: an unassignment and a transaction consuming the same contract on the source;
  an assignment and a transaction consuming it on the target. The second of each is refused.
- **The rent returns to the payer** at release, measured as a balance.
- **The nullifier's hash**: a pinned vector; the domain and the counter each change it; the
  separator passes the prefix test.
- **The wire round trip with a non-empty nullifier list.** `repeated bytes` is not self-defending
  (a dropped field decodes as empty and `hash_of` runs zero times), so a fixture of one would hide
  nothing and a fixture of none would hide everything. Use three distinct values.
- **K**: the largest request that fits is measured and pinned, and one more nullifier is refused by
  the submitter before any relay call.
- **The error numbers** 6012 to 6015 are pinned, as the existing twelve are.

**Sabotage rows** (each run, listed with what it reddened in the PR body):

| Edit | Must redden |
|---|---|
| Skip the held check in the sequencer and in the program | two requests on one contract |
| `holder + D <= next` becomes `<` | expiry at the boundary (the comparison-boundary rule, issue #154) |
| Keep the lock on an approve | an approved request releases |
| Delete the coverage check | an omitted nullifier |
| Release without comparing `holder` | a stale release |
| Delete check 8 (N12's default) | the stale-release test's second request, which only the participant lock rejects |
| Drop the counter from the preimage | the counter changes it |
| Skip N15's release-only item at the deadline | a tree-less item releases on a quiet network |

**The row over check 8 settles N12's claim.** If deleting check 8 leaves every test green, then
N12's second check guards nothing a test can see, and issue #159's pattern applies.

---

## 7. What it costs, and accepted gaps

- **A new public event per consumed contract.** The chain now shows a nullifier per consume, beside
  the sender graph the Solana design accepted on 2026-09-11. N2's leak to fetch witnesses is part of
  it. Bounded to a local validator, as that accept is.
- **A member can hold a contract for `D` sequences** (`D` of record time since issue #310). Any member that knows a contract id and its
  counter can order a nullifier with no tree behind it. Today it can lock the same contract at each
  holder with a conflicting request, which N9 bounds more tightly than the 3d accept at line 2444.
- **A quiet network does not expire a lock by `D`** (N9), and a refused order does not advance the counter.
  N15's release-only item covers that while the mediator is up. With the mediator down, the lock
  waits for traffic. *Since issue #310* the order that takes a lock over is itself the only traffic
  expiry needs: its own record time is what passes `taken_at + D`.
- **More than `K` consumes cannot be ordered on the chain** (N11).
- **A `Counter` from before this piece is unreadable** (N10). A new relay key is the migration.
- **Coverage is checked only where the contract is held**, exactly as §11's locks are.

---

## 8. Answers

György answered on 2026-10-02. He accepted every recommended default: accept the leak (N2),
release on both verdicts (N3), refuse (N4), enforce on gRPC too (N5), `D = 40` (N9), cap at about
ten (N11), keep §11's locks (N12). He asked for N15. He was told that none of these locks the
design in, because N3 makes every lock transient. N2's published nullifiers are the one lasting
effect, and they stay on that chain's ledger.

---

## 9. Proposed PR split

- **4-1, the library.** `altcanton-validation::nullifier` (the preimage, the separator, the
  coverage check), `ReasonCode::UndeclaredConsumption`, the proto fields on `SubmitRequest` and
  `SequencedMessage` with their codec and round trips. Every list is empty in every caller, so
  nothing observable changes.
- **4-2, gRPC.** `Orderer::submit` takes an order item (envelopes, nullifiers, release), and every
  caller moves. The sequencer's set, take, release and expiry, `--lock-ttl`, `OrderError::Conflict`
  and `StaleRelease`, the submitter's nullifiers, the mediator's release and its stale-release arm,
  and the participant's coverage check, and N15's release-only item. The shared behaviour tests run here against
  `SequencerHandle`.
- **4-3, the chain.** The program (`Counter` fields, `Lock`, the three rules, four errors), the
  rebuilt `.so` fixtures through `cargo xtask build-program`, the LiteSVM half of the shared tests,
  `order_instruction`, `parse_order`, `initialize_if_absent`'s new arguments, one validator test,
  and the demo's conflict line. It needs Agave 4.2.2 and anchor-cli 1.2.0, as the constraints
  already fix.

Each PR that touches a crate gets a `CHANGELOG.md` entry naming the crates and the measurement
behind it. This design merges with none.
