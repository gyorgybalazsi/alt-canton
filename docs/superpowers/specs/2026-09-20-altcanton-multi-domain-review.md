# Multi-domain review — the high-level design against the code

**Goal:** say which of the multi-domain design's forward-looking claims the code
now supports, so piece 2 argues from what exists rather than from what was
intended.

**Status:** review, 2026-09-20. It decides nothing. It names what piece 2 must
decide.

**Two lens rounds ran over it, and both changed its conclusions.** Round one
moved six of the ten claims this review first passed, and showed the
decomposition cut in the wrong place. Round two showed that the root-hash
binding, which round one's repair left as 2a's most expensive item, stops no
replay at all. **The `scope` rule allows two rounds, and this document has had
them.** Three numbers and two sentences in it were wrong before those rounds, and
each correction is recorded where the error was rather than silently fixed.

**Every citation was read at `cb42416`**, the merge of Solana ordering branch
3.3b. Piece 1 finished during this review, and three line numbers moved while it
was being written. A reader checking a citation against a later commit should
search for the symbol rather than trust the line.

**Every `§N` names the 3d design**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`.

---

## 1. What this review checked, and how

The multi-domain design is not one document. Its claims live in four places:

- **§5A**, "The rules that keep a chain-ordered multi-domain future addable" —
  nine rules and four Solana facts.
- **The memory `alt-canton-endgoal-multidomain`** — three guardrails, and an
  argument that multi-domain is additive rather than a rewrite.
- **`docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`** —
  its five-piece decomposition and its piece-2 statements.
- **`docs/theory/ledger-model-foundations.md` §2** — structural causality
  against vector clocks.

**The method was to read the code each claim names.** The repository's own rule
drove it: verify a design against the code it describes, not against itself. A
design's prose can be internally consistent, survive many review rounds, and
still be false, because the rounds compared the prose to the prose.

**What was read:** `altcanton-chain` in full, `altcanton-view`,
`altcanton-store/src/commit.rs`, `altcanton-model`'s `topology`, `ids` and
`transaction`, `altcanton-validation`'s `projection`, `locks` and `hash`,
`altcanton-proto`'s `sequencer.proto` and `confirmation.proto`,
`altcanton-sync`'s `sequencer.rs` and `mediator.rs`, and
`altcanton-participant`'s `config.rs` and `run.rs`.

**The pilot decided the reorganising question on 2026-09-20.** Across domains, a
causal summary on the wire relates two transactions that different counters
ordered. Vector clocks are in. Section 6 records what that costs.

---

## 2. The result in one table

| | Count |
|---|---|
| Claims that hold as written | 4 |
| Claims worded too strongly, guarantee intact | 2 |
| Claims true today that do not suffice for multi-domain | 4 |
| Claims that are false or overstated | 5 |
| Subjects the design does not mention at all | 8 |

**Read the third row first.** Those four are the ones a reader would otherwise
bank. Each is true of the code, each was written as a guardrail that holds, and
each leaves work the design records nowhere.

**The pattern in the failures is sharp.** Claims about **the shape of a
transaction** — projection, contract identity, the informee rules — survive.
Claims about **who decided an order, and when** fail. **Six mechanisms assume
one ordering authority**, and section 6 lists them. Four fail loudly, by
stopping a node or misjudging one. Two fail quietly, and those two are where the
risk sits.

**A lens pass produced rows one to three.** The first draft of this review put
all ten claims in row one. The second question — is the named thing
*sufficient* — moved six of them.

---

## 3. Ten claims, graded twice

**A first pass asked only whether each claim names a real thing.** All ten do,
and none was found to name something that does not exist.

**A second pass asked the harder question: is the named thing *sufficient* for
the multi-domain future the claim says it keeps open?** Six of the ten failed
that question, or failed the wording of the first. **The second question is the
one reviewers skip, and it changed this section's conclusion.**

### 3.1 Four hold as written

1. **§5A rule 1 — ordering and delivery are separate concerns.** The Solana path
   split them. `order_instruction` orders a root
   (`crates/altcanton-chain/src/solana.rs:61`), and the relay delivers payloads
   (`crates/altcanton-chain/src/reader.rs:439`). The gRPC path still does both in
   one call (`crates/altcanton-sync/src/sequencer.rs:146`), and both sit behind
   `Orderer`.
2. **§5A rule 2 — what gets ordered is a fixed-size commitment.** The
   instruction data is an 8-byte discriminator and a 32-byte root
   (`solana.rs:61`).
3. **§5A rule 3 — the ordering layer sees hashes and never content.** The chain
   instruction carries the root alone (`solana.rs:61`). Payloads travel to the
   relay in a `StoreRequest` (`solana.rs:228`) and come back through `fetch`
   (`reader.rs:439`).
6. **§5A rule 9 — a recipient identifier stays opaque.** `Envelope.recipients`
   is `repeated string` (`crates/altcanton-proto/proto/sequencer.proto:20`), and
   no code parses one: the fan-out filters on `r == subscriber`
   (`crates/altcanton-sync/src/sequencer.rs:130`). **A domain-qualified name is
   still an opaque string**, so the rule survives untouched. **The insufficiency
   is one level up, in the map that produces the name**, and silence 2 carries
   it.

### 3.2 Two are worded too strongly; the guarantee survives by another route

4. **§5A rule 4 — a sequence is a token the ordering authority issues.** The
   rule holds on the chain path: `sequence_from_return_data` reads the program's
   eight bytes (`solana.rs:345`). **The review's first wording, "nothing computes
   a sequence off-chain", is false.** The in-memory sequencer does exactly that:
   `let sequence = next; next += 1`
   (`crates/altcanton-sync/src/sequencer.rs:147`). The rule constrains the chain
   path, and the gRPC path remains the default.
5. **§5A rule 5 — observing an order is not the same as its being final.** The
   gate holds, and not by the mechanism first claimed. `resolve` calls
   `get_signature_statuses_with_history` with **no commitment argument**
   (`solana.rs:287`). What enforces finality is the explicit test
   `confirmation_status == Some(Finalized)` on the next line (`solana.rs:289`).
   **So "every chain call uses `CommitmentConfig::finalized()`" is false**, and
   the single place the rule asked for is still single.

### 3.3 Four hold today and do not suffice for multi-domain

**These four are the section's real output.** Each is true of the code and each
leaves work for piece 2 that the design records nowhere.

7. **Projection is domain-independent, and it is store-dependent.**
   `projection_for` takes a party, a transaction and a store
   (`crates/altcanton-validation/src/projection.rs:35`), with no sequence and no
   domain. **The qualification:** it resolves a target's stakeholders through the
   store, so a contract this participant does not hold silently shrinks the
   informee set. Under several domains a participant may hold a contract on one
   domain and not another, so the same party's projection can differ by domain
   for a reason that is not a privacy rule.
8. **Contract identity is domain-free. That is necessary for reassignment and
   not sufficient.** `derive_contract_id` hashes the node seed, the code ref, the
   canonical arguments and the two party sets
   (`crates/altcanton-model/src/ids.rs:58`), so an id survives a move. A lens
   checked the two places that might have blocked one and cleared both: §9's
   check 2 re-derives an id only for a `CoreKind::Create`
   (`crates/altcanton-validation/src/seeds.rs:48`), and conformance resolves its
   target from `inputs_deep`
   (`crates/altcanton-execution/src/conformance.rs:95`). A reassigned contract
   arrives as an input, so both pass. **What is missing is the status.**
   `ContractStatus` is `Unknown | Active | Archived`
   (`crates/altcanton-validation/src/store.rs:5`), and the Neo4j read matches
   `(c:Created {contract_id: $cid})` with no domain property
   (`crates/altcanton-store/src/reads.rs:25`). **No store can say "active here"
   against "assigned away".** 2c needs a fourth status and a domain column.
9. **The topology guardrail reserved one scalar, and a domain needs two.**
   `Topology::hosts(&self, party, _seq)` (`topology.rs:27`) reserves a sequence
   for the topology ledger. Under two counters that reserved `u64` is itself
   domain-relative: sequence 7 on two counters names two different moments.
   **The reservation is the same single scalar 4.2 and 4.4 condemn elsewhere**,
   so the guardrail is half-built rather than held.
10. **Locks are domain-free, and there is one lock registry per delivery
    stream.** `LockRegistry` keys on contract id and root hash
    (`crates/altcanton-validation/src/locks.rs:20`), which needs no domain
    column — **but only if one registry spans every domain, and the code gives
    one per stream.** `ApplyState` owns it
    (`crates/altcanton-participant/src/apply.rs:81`), and `ApplyState::new()` is
    called inside the per-stream worker, whose comment says "The worker owns it,
    and it is not shared" (`crates/altcanton-participant/src/run.rs:150`). **A
    participant reading two domains runs two workers and gets two registries.**
    Both can lock the same contract at once, and neither sees the other. This is
    the conflict-detection hole under reassignment, and it is 2a's problem, not
    2c's.

---

## 4. Five claims that are false or overstated

Each names what it costs and the decision it forces. **A false claim about a
check is reported as a decision, not a typo:** either the design changes so the
check can run, or the guarantee shrinks and becomes an accept.

### 4.1 The root hash does not identify a domain

**This is the safety finding, so it comes first.** A wrong sentence about a
convenience costs a reader an hour. A wrong sentence about what a check rejects
costs a guarantee.

**The claim has three homes, and a reader should know all three.** Attributing
it to one of them sends the next reviewer to the wrong file.

1. **§5A, line 292**, a standalone paragraph and not one of the nine rules:
   "The root hash as transaction identity is already right for it. A transaction
   that later spans two synchronizers needs an identity no single sequencer
   owns, and §6.6 gives it one."
2. **The memory `alt-canton-endgoal-multidomain`, line 17:** "a domain id +
   causal summary are backward-compatible field additions."
3. **§7.1, quoted by the Solana ordering design at line 634:**
   `SequencedMessage` keeps its three fields, and no further field is coming.

**The code says:** `root_hash_from_parts` covers the submitters hash and the
root view hashes, and nothing else
(`crates/altcanton-validation/src/hash.rs:210`).

**Half the claim is true.** No sequencer owns the identity, because it is
content-addressed. That half is what makes a cross-domain transaction
expressible.

**The other half is what the sentence hides.** Because the identity carries no
domain, **one confirmation request is valid on every domain**. A submitter can
order the identical request on two counters. Every recipient recomputes the same
root hash and accepts both. Two mediators settle it independently, and no check
compares their verdicts.

**Why nobody has seen it, and what actually prevents it today.** One domain
makes it unreachable. **The load-bearing guard is one configured string**, not
the store: `let from_mediator = msg.sender == mediator`
(`crates/altcanton-participant/src/run.rs:173`). A participant honours a verdict
from its one configured mediator identifier and ignores every other sender. That
single scalar is the same shape as 4.2's finding, and it is what makes the
two-mediator replay unreachable.

**Three weaker guards catch part of it by accident.** None is the protocol
noticing.

- `ApplyState::on_envelope` refuses a root already in flight, **before
  validation** (`crates/altcanton-participant/src/apply.rs:117`).
  `LockRegistry::take`'s own duplicate arm is documented as unreachable on that
  path (`apply.rs:158`).
- `on_verdict` does `self.pending.remove(&v.root_hash)?`
  (`apply.rs:375`), so a second mediator's verdict for an unknown root is
  silently dropped.
- `apply_views` refuses a contract id the store already holds
  (`crates/altcanton-view/src/pipeline.rs:300`).

**One replay none of them catches, and piece 2a must close it.** A transaction
with no creates, carrying only fetches or non-consuming exercises, applies
twice. `check_consistency_tolerant` checks a `Create` against `created_in_tx`
alone and never against the store
(`crates/altcanton-validation/src/consistency.rs:47`), so §9's check 4 catches
only a consuming replay. The duplicate-contract gate catches only a creating
one. A fetch-only replay passes both.

**A fourth place, newer than the design, makes it worse.** Branch 3.3a gave the
mediator a record of settled roots, bounded at 10,000
(`crates/altcanton-sync/src/mediator.rs:651`). `Settled` keys on the root hash
alone (`mediator.rs:667`), and a tree naming a settled root draws the remembered
outcome instead of aggregating afresh (`mediator.rs:808`). **One mediator serving
two domains would answer a domain's honest request with the other domain's
verdict.** Two mediator processes, one per domain, hold separate records and do
not. So this is a constraint on 2a's design rather than an unconditional fault,
and 2a must decide it deliberately.

**The decision this forces, and an earlier draft got it wrong.** That draft
concluded "§6.6 gains a domain id, bound into the root hash", and called it a
wire break. **A round-two lens showed the narrow binding stops no replay at
all.** Three facts, each checked:

- **`ViewEnvelope` carries its own preimage in the clear.** Its documentation
  says `submitters` and `root_view_hashes` "are the whole preimage of
  `root_hash`" (`crates/altcanton-validation/src/spine.rs:42`).
- **Nothing signs it.** `rg -i 'signature|signed'` over
  `crates/altcanton-proto/proto/confirmation.proto` returns nothing at
  `cb42416`.
- **So a replayer recomputes it.** Holding one envelope from domain A, it
  computes `root_hash(root_view_hashes, submitters, domain = B)`, leaves every
  view hash, spine and informee tree untouched, and passes every check on B,
  `check_tree` included. **A value bound into an unsigned content hash whose
  preimage travels beside it constrains nobody.**

**What the narrow binding does buy is a distinct identity**, so two domains'
copies stop colliding in the mediator's `Settled`, in `ApplyState.pending` and
in the lock registry. **Keying those three on `(domain, root)` buys exactly that,
with no wire change.** And uniqueness was never the hash's job anyway:
`LockRegistry`'s own comment concedes that two in-flight requests on one domain
can already share a root hash (`crates/altcanton-validation/src/locks.rs:36`).

**What each option actually stops:**

| Option | Stops | Cost |
|---|---|---|
| A wire check: the delivery's domain against this node's configured counter | misdelivery and misconfiguration | free — `ReaderConfig` already derives `counter` from `relay_key` (`reader.rs:158`) |
| `(domain, root)` keys on `Settled`, `pending` and the lock registry | the three collisions above | three map keys |
| The contract-to-domain column, with a check that reads it | the cross-domain replay outright, **including the fetch-only case** | a store column and a widened read |
| Narrow binding in the root hash | nothing the first two miss | a wire break |
| Wide binding, a domain in every view hash | forged sibling view hashes | a wire break across four classes of code |

**The recommendation is to cut the hash binding from 2a.** Take the wire check,
the `(domain, root)` keys and the column. **The wide form has teeth only when a
view could legitimately move between domains, which is 2c.**

**What the wide form would cost, if 2c wants it.** Four classes of code
recompute these hashes: the submitter builds them; the mediator recomputes every
view hash and the root hash it is given (`check_tree`, §10); every recipient
recomputes them under §9's check 1; and the settled record keys on one. Every
test fixture carrying a hash moves with them. `altcanton-validation` owns the
hash and `altcanton-model`'s `canon` owns the byte convention under it, and
CLAUDE.md records what happens if the two disagree: every participant rejects
every view.

**Piece 1 never considered binding a domain id anywhere.** Measured at
`f1c145c`: `rg -i 'domain id|per-domain|synchronizer id'` over
`docs/superpowers/plans/*.md` returns nothing, and the Solana ordering design
names a domain id only as piece 2's wire work. The nearest decision taken is
branch two's decision 5, the counter PDA's seeds, which weighed the relay key
against a fixed address with an update instruction. A domain id was not among
its alternatives. **So this is an omission, not a rejected option**, and no
reason needs recovering.

### 4.2 Guardrail 2 was not honored: the store's ordering is a baked-in scalar

**The memory says:** "Keep the store's ordering as an *input*, not a baked-in
scalar-global assumption."

**The code says otherwise, in four places.**

- `check_watermark` reads one `Counter{name:'applied_seq'}` and demands strict
  consecutiveness (`crates/altcanton-view/src/pipeline.rs:333`). A sequence at or
  below the watermark is skipped. A sequence above `applied + 1` raises a
  `StoreError` that stops the node.
- `write_projection` writes the sequence into every event node's `offset`.
- `set_applied` writes one `c.last_signature` beside the one watermark
  (`pipeline.rs:402`), so a second counter has nowhere to record where it
  stopped.
- `ChainOptions` holds one `rpc_url`, one `relay`, one `relay_key` and one
  `member_keys` (`crates/altcanton-chain/src/config.rs`). A node runs exactly one
  ordering authority, now at flag level as well as at store level.

**What it costs.** Two counters interleaved into that guard stop the node on the
second delivery. This is not a refactor away. It is the first change piece 2a
makes, and every other change waits behind it.

**One consolation.** `ChainOptions` is already the one shared flag parser both
binaries read, so it is the right place for a domain id. Branch 3.3b put it
there for an unrelated reason.

### 4.3 The wire is forward-compatible and the code that reads it is not

**The memory says:** the wire message is forward-compatible, and a domain id
plus a causal summary are backward-compatible field additions.

**True of protobuf.** `SequencedMessage` uses fields 1 to 3, so 4 and 5 are free.

**False of what consumes it.** `Delivery` carries a message and a cursor
(`crates/altcanton-chain/src/lib.rs:31`). `apply_stream` bounds its input as
`M: Into<Delivery>` (`crates/altcanton-participant/src/run.rs:97`). And
`check_watermark` takes a sequence and nothing else. A domain id needs a path
through all three before the field addition means anything.

**The decision this forces.** None, beyond correcting the memory. The claim
understated the work rather than misdescribing a check.

### 4.4 The mediator's sequence deadline does not survive two counters

**§5A rule 6 says:** several mediators reading their own clocks could reach
different verdicts, so a decentralized phase drops the clock and keeps the
sequence rule.

**The clock is still there.** `on_clock` runs on every tick
(`crates/altcanton-sync/src/mediator.rs:623`). That is expected: the rule
describes a later phase.

**The sequence rule is the larger problem, and the rule does not mention it.**
`deadline_seq = seq + offset` (`mediator.rs:378`), and `on_sequence` runs for
every delivery the mediator sees (`mediator.rs:594`).

**The condition, stated exactly.** This bites only if one `mediator::run` reads
two counters. `run` takes one `mpsc::Receiver<SequencedMessage>` and applies
every sequence to every live aggregation. Two mediator processes, one per
domain, are unaffected.

**Where it bites, it is worse than a late deadline.** `on_sequence` compares
bare `u64`s against `deadline_seq` (`mediator.rs:487`). Two independent counters
sit at different heights, so a delivery from the taller counter settles **every
foreign aggregation as `Timeout` on its first arrival**. That is not a deadline
firing early. It is every in-flight request on the other domain rejected at
once.

**The decision this forces.** Either a deadline counts sequences on the domain
that ordered the request, or a mediator process serves exactly one domain. Piece
2a takes it, together with 4.2, and 4.1's settled-roots record pushes the same
choice.

### 4.5 Theory §2's escape clause has half closed

**§2 says:** vector clocks may reappear at Layer 3, *unless* alt-canton keeps a
single authoritative shared graph. It calls that an open Layer-3 architecture
decision.

**3b closed it.** `ParticipantStore`'s own documentation says there is no shared
graph across participants, and each store is its own database
(`crates/altcanton-view/src/store.rs:3`).

**One half of the condition closed, not both.** §2's trigger is a conjunction:
partial per-node views **and** coordination across synchronizers. 3b closed the
shared-graph half. The across-synchronizers half is not met at one synchronizer,
so the honest statement is that §2 is half stale rather than wrong. **This still
supports the pilot's answer of 2026-09-20**, because piece 2 closes the second
half by definition.

**The disposition survives the correction.** §3 of that document reads "If
partial per-participant views are adopted", and they were adopted in 3b. That
sentence is now false whatever piece 2 does.

**The disposition.** §2's "Layer 3 (future)" bullet is now wrong and its
maintenance note already asks for this update. Piece 2b rewrites it, and records
that vector clocks were adopted and why.

---

## 5. Eight subjects the design does not mention

1. **No domain concept exists anywhere.** `rg -n 'domain_id|DomainId|--domain'`
   over `crates/` and `xtask/`, at `cb42416`, returns nothing. The word "domain"
   appears in two files in the hash-separator sense alone.
2. **`--party-map` has no domain column, and neither has the store.**
   `Topology::parse` reads one flat `alice=p1,bob=p2` map per process
   (`crates/altcanton-model/src/topology.rs:41`). **A party hosted by different
   participants on two domains cannot be expressed at all**, which is what makes
   claim 6's opaque recipient insufficient. Canton also needs a
   **contract-to-domain assignment**, and nothing holds one: `ContractStatus` is
   `Unknown | Active | Archived` (`crates/altcanton-validation/src/store.rs:5`).
   Reassignment is the operation that changes that assignment, so today it has
   nothing to change. **Section 7 moves this column into 2a**, because 2a cannot
   demonstrate anything without it.
3. **The counter PDA conflates the relay with the domain.** `counter_address`
   seeds are `["counter", relay_key]` (`solana.rs:41`). One relay is one domain.
   Rotating a relay key silently starts a second domain, which the Solana
   design's open question 2 already records as a hazard for a different reason.
   A domain id belongs in those seeds.
4. **Reassignment needs a fourth action kind, and that is not additive.**
   `Action` has three variants (`crates/altcanton-model/src/transaction.rs:31`)
   and `CoreKind` three
   (`crates/altcanton-validation/src/view.rs:38`). **Fifty-nine files name a
   variant of one of them.**

   *How that number was derived, at `cb42416`:* the union of
   `rg -l 'Action::(Create|Exercise|Fetch)' crates/` and
   `rg -l 'CoreKind::(Create|Exercise|Fetch)' crates/` is **59 files**.
   **Some of those mentions construct rather than match**, so 59 bounds the set
   a compiler visits rather than counting exhaustive matches.

   **An earlier draft of this line said 22, and that number was wrong.** It
   searched `crates/*/src` and so dropped every `tests/` directory. A compiler
   visits a test target too, and this repository's fixtures build transactions
   by hand throughout. **The error is the one CLAUDE.md names: a count whose
   method is not stated hides the mistake inside it.** The corrected figure is
   nearly three times the first, and it changes how expensive 2c looks.

5. **The batch commitment binds a member list, and nothing says whose.** A
   batch root commits to the whole configured member list
   (`crates/altcanton-validation/src/batch.rs:79`), and a node whose
   `--member-keys` differs fails every delivery it reads. With several domains
   the member list becomes per-domain, and so does the relay, because
   `RelayService` refuses a `Store` from a key its map does not name. **2a must
   decide whether one relay serves several domains or each domain runs its
   own.** The counter PDA's seeds already force part of the answer: they are
   `["counter", relay_key]`, so one relay is one counter today. The relay's
   signed messages carry no domain either: `store_message` signs a root and
   `fetch_message` signs a root and a member id
   (`crates/altcanton-chain/src/relay.rs:21`).

6. **A second authority is a database error, not a node stop.** `schema.rs`
   declares `tx_offset_unique`, `FOR (t:Transaction) REQUIRE t.offset IS UNIQUE`
   (`crates/altcanton-store/src/schema.rs:9`), and `bootstrap` applies it. Every
   authority starts its sequences at 0, so two of them collide on the very first
   transaction. **4.2 describes a node stop, and the real failure is a
   constraint violation inside the apply transaction.** The same column fixes
   both.

7. **The verdict discriminator is a bare name, and both binaries default it to
   the same string.** `let from_mediator = msg.sender == mediator`
   (`crates/altcanton-participant/src/run.rs:173`) is the whole guard, and
   `"mediator"` is the default in `participant/src/config.rs` and in
   `sync/src/config.rs` alike. The existing collision checks compare that name
   against the local party map and this node's own id, and against nothing else.
   **Two domains started from the defaults give a participant two mediators it
   cannot tell apart.**

8. **Nothing routes a submitter to a domain.** `SubmissionService` holds one
   `orderer`, one `mediator` and one `party_map`
   (`crates/altcanton-participant/src/submission.rs:168`), and
   `SubmitCommandsRequest` carries `act_as`, `seed` and `commands` and nothing
   else (`crates/altcanton-proto/proto/participant.proto:13`). `wait_for_outcome`
   keys on the root hash alone (`submission.rs:29`), which 4.1 makes ambiguous
   across domains. **This review read `sequencer.proto` and not the client wire**,
   and the client wire is where a domain choice has to live.

---

## 6. What this implies for piece 2

**The "additive, not a rewrite" argument is weaker than it reads, and it is not
empty.** Projection, contract identity and the informee rules need no change,
and that was not luck: each was an explicit guardrail. **But three of the four
guardrail claims hold only in the narrow sense that no domain appears in a
signature.** Each still needs work piece 2 must do, and section 3.3 names it.

**The failure concentrates on ordering.** Six mechanisms assume one ordering
authority, and they fail in two different ways.

**Four fail loudly, and stop or misjudge a node:**

1. the store's watermark, cursor and event offset (4.2),
2. the mediator's sequence deadline (4.4),
3. the mediator's settled-roots record, keyed on the root hash alone (4.1),
4. the lock registry, one per delivery stream (3.3, claim 10).

**Two fail quietly, and this is where the risk sits:**

5. **the root hash's silence about which authority ordered a request** (4.1).
   It accepts a request no domain was asked to order.
6. **the single configured mediator identifier** (`run.rs:173`). It is what
   makes the replay in 4.1 unreachable today, and nothing records that it is
   load-bearing.

**Rank the work by the second group.** A node that stops is a bug a test finds.
A node that accepts a request the network never ordered is a guarantee lost, and
the only thing standing between the two is a string comparison nobody documented
as a safety check.

**The pilot's choice of a causal summary raises the cost and keeps the model
honest.** The cheaper answer — every node reads every counter and merges by
chain position — was available, and it was refused for two stated reasons: it
contradicts the 2026-07-14 end-goal line "no single global total order", and it
tells every participant each domain's transaction rate. The consequence is that
piece 2b is real new machinery, which the end-goal memory already calls the hard
part of Canton.

---

## 7. Proposed decomposition

**Three specs, not one.** Each is independently reviewable, and the first
unblocks the other two.

**2a is too big for one branch, and section 4.1 cut its most expensive part.**
Two measurements, both at `cb42416`:

- **2a as first scoped spans 64 files across 10 crates.**
  `rg -l 'root_hash|watermark|cursor|applied_seq|LockRegistry|contract_info|deadline_seq|counter_address' crates/ solana-programs/ --glob '*.rs' --glob '*.proto' | wc -l`.
- **A merged branch here spans 3 to 4 crates and 10 to 21 files.** Measured over
  `3b5f6ea`, `f1c145c` and `cb42416` with
  `git show --format= --name-only <c> | grep '^crates/'`.

**So 2a is two to four branches**, and the plan skill will cut it. The review
names the work and the split below; the exact task boundaries belong to `plan`.

**2a — the ordering authority becomes plural.** A domain id on the wire and a
wire check against this node's configured counter. `(domain, root)` keys on the
mediator's `Settled`, on `ApplyState.pending` and on the lock registry. A
watermark, a cursor and an event offset per authority. A mediator deadline
counted on the domain that ordered the request. Plural configuration and a
domain-qualified client answer. **The store's contract-to-domain column, a
widened read, and the check that consumes it.** Testable on one validator,
because one Solana cluster hosts two counters.

**2a cuts cleanly in two, and the seam is the wire.**

**2a-i, the plural reader. No wire field at all.** A watermark, a cursor and an
event offset per authority; the contract-to-domain column with its widened read
and its check; the per-domain mediator deadline; one apply worker over a merged
stream. **The authority's identity is the counter address the reader already
derives** (`crates/altcanton-chain/src/reader.rs:158`), and two relay keys
already give two counters. *It demonstrates on its own:* two counters on one
validator, one participant reading and applying both, and **refusing a request
on B whose input contract the store assigns to A**. That is the multi-domain
claim, minus reassignment.

**2a-ii, the domain on the wire.** The proto field, a delivery check against
this node's configured counter, and `(domain, root)` keys on `Settled`, on
`ApplyState.pending` and on the lock registry. *It demonstrates on its own:* a
request built for A and delivered on B is refused, and one mediator serving both
domains answers each honestly. **It is small once 2a-i exists**, and it needs
2a-i's per-domain state to have anywhere to put the key.

**"One lock registry spanning every stream" is a refactor, not a restructure.**
The registry is owned by `ApplyState` (`apply.rs:80`), and `apply_stream` builds
one channel, one worker and one `ApplyState` per call (`run.rs:113`). Sharing a
registry between two workers would lose the premise stated at `run.rs:148`, that
a single serial task is what makes check-then-lock race-free. **The cheap
version keeps one worker and merges the streams into it.** `apply_stream`
already accepts any `S: Stream<Item = Result<M, E>>` (`run.rs:97`), so 2a needs
one drain task per stream writing into the single sender, plus a domain tag on
`Delivery`. Check-then-lock stays inside the synchronous `on_envelope`, so no
mutex and no `Send` work, and `LockRegistry` itself does not change. **2a should
say "one worker over every stream" rather than "one shared registry".**

**The reason to merge is the store, not the locks.** With the contract-to-domain
column in place, no contract is named on two streams, so nothing collides in the
registry until 2c moves one. **What does collide immediately is the offset**:
`schema.rs:9` declares `tx_offset_unique` over `t.offset IS UNIQUE`, and two
workers writing offsets drawn from two independent sequence spaces meet on the
same integer at once. That is silence 6, and it is a 2a-i fault with or without
locks.

**Two things an earlier draft put in 2a and this one removes.**

- **The root-hash binding.** Section 4.1 shows it stops no replay while the
  envelope carries its own unsigned preimage. The wide form is 2c's call.
- **The counter PDA seed change is dead work, unless one relay must serve
  several domains.** `counter_address` seeds are `["counter", relay_key]`
  (`crates/altcanton-chain/src/solana.rs:41`), and the Solana design's second
  accept already records that a new relay key starts a new counter at 0. **Two
  relay keys are two ordering authorities today**, with no program change and no
  redeploy. **So this is a deployment decision to name and probably decline, not
  a task.** It makes silence 5's question — one relay per domain, or one shared
  — a prerequisite rather than a detail.

**The contract-to-domain column moved here, and an earlier draft had it in 2c.**
That draft said 2a runs two domains with no contract crossing between them.
**Nothing can enforce that sentence, and 2a as first scoped added nothing that
could.** The two cases are both bad:

- **Disjoint parties on the two domains.** Then no participant reads two
  streams, so 2a's per-authority watermark, cursor and offset are never
  exercised. 2a would demonstrate nothing.
- **A participant hosting parties on both.** Then a request on domain B can name
  a contract created on domain A, and no check refuses it. `contract_index`
  reads this participant's store with no domain filter
  (`crates/altcanton-participant/src/request.rs:55`), and `LockRegistry` keys on
  contract id and root hash alone (`locks.rs:20`).

**2a already needs that column for a second reason**, so the move costs little:
qualifying `Transaction.offset` by authority is the same column. 2c keeps the
fourth action kind, the unassign and assign steps, and the protocol.

**A column is not a check, and an earlier draft of this section stopped at the
column.** Writing a contract's domain refuses nothing. The refusing check needs
the domain on the *read*, and the read has no room for it: `contract_info`
returns `ContractInfo { status, signatories, observers }`
(`crates/altcanton-validation/src/store.rs:12`), and **`LedgerStore` has 15
implementors** at `cb42416`, test fakes included
(`rg -n 'impl .*LedgerStore for' crates/ --glob '*.rs' | wc -l`). **So 2a owes
three things, not one:** the column, a widened `ContractInfo` or a second read,
and the named check that consumes it. **Without the third, 2a stores the fact
and keeps the hole**, which is exactly the failure this repair was meant to fix.

**Who writes the column, with no reassignment in sight.** The apply path knows
which stream delivered a transaction, so a create's domain is the ordering
domain of its creating transaction, written where the `Created` node is written
(`crates/altcanton-view/src/pipeline.rs:471`). **No action kind is needed**, so
2a does not borrow from 2c. One gap: `commit.rs:162` writes `Created` on the
Layer-1 path with no domain in scope, and 2a must say what that path writes.

**Three more things 2a's demo needs that the list above omits.** The smallest
demo is one validator, two counters, two synchronizer processes, and one
participant hosting a party on each.

- **Plural configuration.** `ParticipantConfig` holds one `synchronizer`, one
  `mediator` and one chain block
  (`crates/altcanton-participant/src/config.rs:30`), and `SubmissionService`
  holds one `orderer` and one `mediator` (`submission.rs:177`).
- **A domain-qualified client answer.** `SubmitCommandsResponse.sequence` and
  `verdict_sequence` are bare `uint64`
  (`crates/altcanton-proto/proto/participant.proto:53`), and a bare sequence
  names nothing once two counters exist.
- **A decision on whether `InputContract` carries a domain.** §6.6 hashes the
  input list (`crates/altcanton-validation/src/view.rs:104`), so this is part of
  the same wire break. **Section 8's first question asks only about the root
  hash, and this widens it.**

**Section 3's claim 10 rests on this.** "A contract lives on one domain at a
time" is an assumption until the assignment exists, not a property.

**Why 2a needs nothing from 2b, measured rather than argued.** The obvious
objection is that a store holding two authorities' transactions must order them
against each other, which would drag the causal summary into 2a. **It does not,
and the reason is that no consistency check reads a sequence as an order.**

**An earlier draft of this paragraph said "nothing in production reads a
sequence as an order", and that is false.** Two places compare sequences:
`check_watermark` tests `seq <= applied` and `seq > applied + 1`
(`crates/altcanton-view/src/pipeline.rs:336`), and the mediator's deadline
compares against `deadline_seq` (`crates/altcanton-sync/src/mediator.rs:346`).
**Both are per-stream bookkeeping and both are already 2a items**, so the
independence claim survives the correction. **The error was the same one that
produced the wrong file count in section 5:** the search pattern
(`ORDER BY|offset >|offset <`) could not match `seq <= applied`, and a broad
conclusion was drawn from a narrow pattern.

- **`offset` is an identifier, not an ordering authority.** Theory §2 says so in
  as many words (`docs/theory/ledger-model-foundations.md:67`), and the code
  agrees. `rg -n 'ORDER BY|offset >|offset <' crates/ --glob '*.rs'` at
  `cb42416` returns three hits, **all of them in tests** and none in a crate's
  `src/`. That command answers a question about `offset` alone, and not about
  sequences generally.
- **The reads that decide activity use no order at all.** `reads.rs` answers
  activity with `EXISTS { (c)<-[:CONSUMES]-() }`
  (`crates/altcanton-store/src/reads.rs:24`), and `consistency.rs` walks
  `tx.preorder()` against a store status and compares no sequences
  (`crates/altcanton-validation/src/consistency.rs:40`).
- **Causality is answered by reachability, not by comparison.** The graph
  carries `TARGET`, `CONSUMES` and `CONSEQUENCE` edges, and a Cypher traversal
  answers happens-before. That is the graph-native bet theory §2 describes.
- **Consistency decomposes per contract** (theory §1), and with no reassignment
  every action on a contract is ordered by that contract's own domain. **So one
  authority's order is always sufficient for the checks that read it.**

**One test's premise breaks, and 2a owes it a rewrite.**
`crates/altcanton-ledger/tests/success_criteria.rs:58` asserts DAG acyclicity
with `WHERE creator.offset > user.offset`, reasoning that a transaction
references only already-committed contracts at a lower offset. **Two authorities
make two offsets incomparable**, so the assertion must become a reachability
query or become per-domain. It is the one place a single global order is baked
into a check rather than into bookkeeping.

**2b — the causal summary.** Vector clocks on the wire, per the pilot's answer
of 2026-09-20. It needs 2a's domain id, and it rewrites theory §2.

**Why 2c needs 2b, when reachability was enough for 2a.** The objection is fair:
if the materialized DAG answers happens-before, a reassignment is just two more
edges, and no clock is needed. **The answer turns on which participant is
asking**, and it is the same argument theory §2 makes for Canton.

- **A participant holding both domains' transactions needs no clock.** It holds
  the unassign on domain A and the assign on domain B, and an edge between them
  answers the question by reachability. This is the case 2a already relies on.
- **A participant holding only domain B cannot reach the unassign at all**, and
  **the code does not refuse what it cannot see — it tolerates it.** An absent
  contract reads as `ContractStatus::Unknown`
  (`crates/altcanton-store/src/reads.rs:36`), and `check_consistency_tolerant`
  returns `Ok(())` for `Unknown` when `tolerate_unknown` is set
  (`crates/altcanton-validation/src/consistency.rs:96`). So such a participant
  **silently accepts an action on the far side of a reassignment it never
  witnessed.**

**That second case is the normal one**, because a participant replicates only
what its parties witness. **So the reachability argument does not generalise,
and it fails exactly where 2c lives.**

**State the trigger precisely, because the obvious version is wrong.** The
causal summary is not triggered by a second ordering authority. It is triggered
by **a partial view across authorities** — a node asked to judge an action whose
predecessor it cannot reach. That is why 2a is safe without it (with no
reassignment, every action on a contract is ordered by that contract's own
domain) and why 2c is not. Theory §2 says the same: a causal summary substitutes
for not having the graph on hand, and a cross-domain recipient is the first
party in this project that genuinely does not have it.

**2c — contract reassignment.** The fourth action kind, the unassign and assign
steps, and the protocol that moves a contract between two domains. **The store's
contract-to-domain column is not here; 2a writes it.** 2c is what changes a
value 2a already holds. It needs 2a and 2b.

**The submitter-graph decision is a deployment gate, not a fourth spec.** The
Solana design defers it until an ordering account reaches a public chain. None of
2a to 2c reaches one, so it stays a gate on deployment.

---

## 8. Open questions and accepted gaps

**Five questions, and two of them were already answered elsewhere.** This review
says so rather than leaving a false version to be inherited. Each names who must
answer it.

1. **How far down does a domain id bind — the root hash, every view hash, or
   every input contract?** The narrow form binds it at the root alone, and a
   view then carries no domain. The wide form binds it in every view hash, and
   may leave a subview graftable across domains otherwise. **A third level exists
   and an earlier draft of this question missed it:** §6.6 hashes the input list
   (`crates/altcanton-validation/src/view.rs:104`), so `InputContract` may need a
   domain too — which is how a recipient would tell "this input is active on my
   domain" from "active somewhere". **2a must decide all three, and it must read
   §6.6 and §9's check 1 before it does.**
2. **What does Canton's reassignment protocol actually require?** This review
   did not read Canton's documentation. **The repository rule is reimplement,
   never port**, and §2 of the 3d design carries the policy: every derivation
   names the Canton file, the symbol and the date its source was read. **2c owes
   that reading before it designs anything.**
3. **Is the within-slot order a guarantee or an observation?** **An earlier
   draft of this review said nobody had read the RPC guarantee. That was wrong,
   and it was inherited rather than checked.** The Solana design's facts table
   carries two rows: the documented behaviour, read on 2026-09-11, is that
   `getSignaturesForAddress` pages newest first and **defines no order within a
   slot** (design line 970); and branch 3.2 measured on 2026-09-19 that Agave
   4.2.2 does keep the counter's order within a slot (line 995). **So the
   cross-slot order is documented and the within-slot order is Agave's behaviour
   alone**, which the design itself says at line 1007. The reader already sorts
   by sequence and stops on a gap rather than trusting it. **Nothing is owed
   here**, and the question stays only to stop the false version being inherited
   again.
4. **~~What does one counter account's serialized writes cost?~~ Answered on
   2026-09-20, while this review was being written.** Branch 3.3b's throughput
   probe measured **1001 orders in 19.62 s on this machine, in waves of 200
   concurrent submits, with zero failures** (design line 999). That is about 51
   orders a second through one counter. **The number weakens the case for
   several counters on throughput grounds**, and it leaves the case resting on
   the other three: privacy, independent failure domains, and the ledger model
   itself. **2a should say which of those it is buying**, because "one counter
   caps throughput" is no longer the argument.

**One measurement that bears on a decision already taken, recorded because the
pilot should not learn it later.** The pilot chose the causal summary on
2026-09-20 over "every node reads every counter", for two stated reasons: it
contradicts the 2026-07-14 line "no single global total order", and it would
tell every participant each domain's transaction rate. **The second reason does
not survive measurement.**

- **A counter is an ordinary program-owned account.** `Counter { relay, next,
  bump }`
  (`solana-programs/ordering/programs/altcanton-ordering/src/lib.rs:94`), with
  no gate on reading it.
- **Counter addresses are enumerable.** Every `order` instruction carries its
  counter at account index 1
  (`crates/altcanton-chain/src/reader.rs:140`), and every one of them is a
  public transaction against one known program id.
- **So a node that reads another domain's counter learns exactly what any
  outside observer already learns**: that domain's `next` over time, and hence
  its order count and rate. **The privacy delta between the two designs is zero
  on rate.** Payloads are unaffected either way, because they sit behind the
  relay's member-gated `Fetch`.

**The decision stands on its first reason**, which is a ledger-model choice and
is untouched by this. **2b should rest on that reason alone**, and no design
should repeat the rate argument.

**A fifth question, which 2a hits on day one.** **Does one mediator process
serve several domains, or does each domain run its own?** Three findings push
the same choice: the settled-roots record keys on the root hash alone (4.1), the
sequence deadline compares bare `u64`s across counters (4.4), and the verdict
discriminator is one configured name (silence 7). **Answering it once disposes
of all three**, and answering it late means fixing all three separately.

**One gap this review accepts.** It read the code and not the tests. A claim
about what the code does is therefore a claim about the source, not about
measured behaviour. Every finding above is structural — a signature, a field, a
guard — and each one names the file, so a reader can check it. **No finding here
rests on a test that was not run.**
