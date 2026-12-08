# Layer 3, sub-project 3d — the confirmation protocol and the mediator

**Date:** 2026-08-24
**Branch:** `feature/layer3-3d-confirmation-mediator`
**Baseline:** `main` at `703c1ee` (the merge of PR #60, structured logging). Every code
reference below was read at that commit.
**Status:** design agreed with the pilot on 2026-08-24. The five points §19 left open closed
on 2026-08-29, so §19 now records decisions and §20 records what stays open. Nothing blocks
implementation.

**Amended on 2026-09-06, before PR B2, over three passes.** A verification pass over B2's half
against the code found two load-bearing claims the code did not support. A three-agent review then
found fourteen defects in the amendment itself, so it was reverted and rewritten. A second review
of the rewrite found that two of its mechanisms did not work: §19's seventeenth point was withdrawn
outright, and §19's fourteenth point gained the accept its check cannot close.

**Amended again on 2026-11-30: authorization follows Canton's one-level rule.** §19's twentieth
point records the decision. §9's check 6, §16's authorization tests and §18.3, §18.5 and §18.6
change with it. Every code reference this amendment adds was read at `b358a64`.

**Amended again on 2026-12-04: check 6 keeps only the gap rule.** The interpreter now checks
authorization as it builds a transaction (design note
`2026-12-04-altcanton-daml-lf-authorization-gaps-design.md`, A1), so conformance, check 3,
rejects every internally unauthorized edge before check 6 reads the top. Check 6's internal half
judged exactly those edges, and is gone, as Canton's `AuthorizationValidator` holds only
`checkAuthorizersAreNotHosted`. §9's check 6, §16's authorization tests and §18.5 and §18.6 change
with it.

**Amended again on 2026-12-06: §13's deadline is measured in record time** (issue #86, decided
by the pilot on 2026-12-04). A sequence-count deadline let any sender time out every live request
by submitting cheap messages. The deadline is now the request's record time plus a confirmation
timeout, as Canton's mediator times a request out by sequencer time. §10, §13 and §5A's sixth
point change with it.

**Both reviews found their sharpest defects in the code, not in the prose** — a detached
`tokio::spawn`, an optional flag, a truncated `counted` list. §20's note about a gap-finding pass
applies to this amendment too, and the remaining questions want a spike rather than a fourth round.

§19 gains points 14 to 18, and §3A, §7.1, §7.2, §8, §10, §11, §13, §14, §15, §16, §18 and §20
change with them. **Every code reference added by this amendment was read at `5a5837d`**, the
merge of PR #104, not at the baseline below.

**3d is the last sub-project of Layer 3.** 3a built the transport and the sequencer. 3b gave
each participant a persistent partial view. 3c gave a participant a submission service. Each
of those three stopped at the same line: a participant decides locally, and no global verdict
exists. 3d draws that verdict.

---

## 1. Purpose

**A participant's accept-or-reject decision becomes global.** Today two participants that
witness different parts of one conflicting transaction can reach different answers, and both
are locally correct. 3b §6 recorded that as a known limitation and named the mediator as
its resolution. 3d builds the mediator.

Four things follow from that one change, and 3d owes all four.

1. **A submitter sends a confirmation request, not a transaction.** The request carries a
   view tree, and each recipient receives only the views it may see.
2. **Every recipient re-interprets what it receives.** Layer 2 conformance moves onto the
   apply path, which 3b and 3c both deferred to here.
3. **A contract id gets re-derived rather than trusted.** 3b §12.3 deferred that here.
4. **Authorization stops being best-effort.** 3b §6 could not claim a global authorization
   verdict over partial views. §18 states the property 3d claims and the condition it holds
   under.

**Issue #74 closes.** Today every participant receives the whole transaction, so privacy holds
at the store and not on the wire. Addressed envelopes fix that, and §16 says what evidence
closes the issue. **Issue #56 asked only that the gap be recorded, and the pilot closed it on
2026-08-30**; #74 is the tracker for the gap itself, and it may not close without §16's
measurement.

---

## 2. What 3d is, and what it is not

**The confirmation round exists because privacy partitions validation.** No participant holds
enough state to judge a whole transaction. So the verdict must combine partial judgements.
Under full replication the total order alone would be enough, because every node would run the
same transaction and reach the same answer. 3d's sequencer already supplies that order.
**So the vote is the price of privacy, not a consequence of distribution.** A reviewer who asks
why 3d does not simply order and execute has the answer here.

**3d follows Canton's confirmation protocol, without cryptography.** Canton blinds a view by
encrypting it and by distributing the view key to that view's informee participants. 3d
blinds a view by sending it only to those participants. The ledger model is the same; the
threat model is not, and §4 says exactly what that costs.

**3d reads Canton's source, and reimplements rather than ports.** Canton is Apache-2.0 and so
is this repository, so deriving logic from it is permitted. The rule is that a derivation names
its origin. Each one states the Canton file, the symbol, and the date the source was read, in
the section that adopts it. §11 does this for the valid-subtransaction rule, and the repository
root carries a `NOTICE` naming Canton. **Naming an origin also covers departing from it.** §11
takes Canton's valid-subtransaction rule as the target and implements a conservative
approximation of it, so it states the Canton symbol, the reading date, what 3d does instead, and
what the difference costs.

**A ported pipeline would import Canton's engineering rather than its model.**
`TransactionProcessingSteps` runs to 1735 lines of phase machinery, and this project is twelve
small crates by choice. So 3d adopts named decisions and leaves the structure alone. The
project exists to model Canton's ledger semantics, which is what a decision carries and a
pipeline does not.

**A decision whose reason is absent from the code does not get adopted silently.** Canton
carries a `commitAfterFailedActivenessCheck` parameter beside the code §11 cites, and nobody
here knows why it exists. §19's fifth point therefore weighed three candidates rather than
copying Canton's answer, and §20 says what reopens it.

**Layer 3's transport stays plaintext and local.** That decision is 3a's and 3d does not
revisit it. Views are a ledger-model concern rather than a transport concern, so the
plaintext transport does not excuse sending every participant everything.

**3d does not build the topology ledger.** Canton derives its party-to-participant map from
sequenced topology transactions. 3d reads a static map from the synchronizer's configuration.
§5 gives the three rules that keep the ledger addable.

**3d does not add durable catch-up.** Delivery stays live-only, as it has since 3a. Pending
state and locks therefore live in memory, and §11 explains why persisting them would buy
nothing yet.

---

## 3. What already exists

Most of what 3d needs is in the tree. **This section was written on 2026-08-24, before any of 3d
shipped, and it calls the view tree, the mediator, addressed delivery and the Layer 1 change
"the new work". All four are built. §3A says what landed, and a plan reads that first.**

| Piece | Where it lives |
|---|---|
| Per-action informee sets | `altcanton-validation`, `projection.rs:20`, `informees` |
| The witness rule, ancestor-inclusive | `altcanton-validation`, `projection.rs:45`, `walk_indexed` |
| Tolerant consistency | `altcanton-validation`, `check_consistency_tolerant` |
| Root authorization | `altcanton-validation`, `check_root_authorization` |
| Conformance by re-interpretation | `altcanton-execution`, `conformance.rs`, `check_conformance` |
| The interpreter | `altcanton-execution`, `interp.rs` |
| Contract-id derivation | `altcanton-model`, `ids.rs:58`, `derive_contract_id` |
| The apply pipeline | `altcanton-view`, `pipeline.rs` |
| The watermark guard | `altcanton-view`, `check_watermark` |
| Total-ordered broadcast | `altcanton-sync`, `sequencer.rs` |
| The submission service | `altcanton-participant`, `submission.rs` |

**`informees` already implements the rule 3d needs.** `action_informees` gives a create's
signatories and observers, and a fetch's target signatories and actors. For an exercise it
gives the target's signatories, the actors and the choice observers. A consuming exercise
adds the target's observers. 3d reuses the function unchanged.

**`walk_indexed` already implements the propagation rule.** Its `ancestor_witnessed` flag
passes down the tree, so a party that is an informee of an action witnesses that action's
whole subtree. §6.5 depends on exactly that.

---

## 3A. What 3d has already landed

Four pull requests have merged since §3 was written. Every reader of this document after
2026-09-03 should treat §3 as history and this table as the state.

| Landed | Where it lives | PR |
|---|---|---|
| The node seed tree, and id derivation from it | `altcanton-model`, `ids.rs` | #65 |
| The view tree and the split | `altcanton-validation`, `view.rs`, `decompose.rs`, `seeds.rs` | #67 |
| One-core re-interpretation | `altcanton-execution`, `run_core`, `check_view_conformance` | #67 |
| The wasm compilation cache | `altcanton-execution`, `host.rs` | #67 |
| The canonical byte convention | `altcanton-model`, `canon.rs` | #70 |
| The field hashes, the view hash and the root hash | `altcanton-validation`, `hash.rs` | #70 |
| The spine, grounding, the view checks and the locks | `altcanton-validation`, `spine.rs`, `grounding.rs`, `checks.rs`, `locks.rs` | #70 |
| The informee tree, the closed reason-code set | `altcanton-validation`, `informee.rs`, `reason.rs` | #70 |
| The mediator's checks, aggregation, deadlines and verdict | `altcanton-sync`, `mediator.rs` | #70 |
| Addressed envelopes on the sequencer | `altcanton-sync`, `sequencer.rs` | #73 |
| `confirmation.proto` and its codec | `altcanton-proto` | #73 |

**All eight of §9's checks have an implementation.** Check 1 is `check_inclusion`
(`spine.rs:109`), check 2 `check_seeds_and_ids` (`seeds.rs:36`), check 3
`check_view_conformance` (`conformance.rs:94`), check 4 `check_view_consistency`
(`checks.rs:66`), check 5 `check_view_root_authorization` (`checks.rs:76`), check 6
`check_envelope_grounding` (`grounding.rs`), check 7 `check_view_informees`
(`checks.rs:91`) and check 8 `check_view_conflict` (`locks.rs:91`).

**None of the eight had a caller outside its own crate's tests when this section was written, on
2026-09-03.** PR B1 became that caller: `validate_envelope` (`altcanton-participant`) runs them in
§9's order, and §9 has since added a ninth check that no per-view list contains. So PR B's second
item was a wiring problem and not a missing-algorithm one, and B1 did the wiring. §9 fixes the order a recipient runs them in, and
that order is neither a type nor a runtime guard today: nothing stops a caller running check 6
before check 3, or starting an aggregation before `check_tree`.

**Nothing sends a view envelope yet.** The submission service still broadcasts one envelope
carrying the whole `Transaction`, so every participant still receives every action in plaintext.
Issue #74 tracks that gap, and §16's privacy test is what closes it.

---

## 4. The four rules that keep cryptography addable

3d ships no keys, no signatures and no encryption. Adding them later must not rewrite the
wire. Four rules keep that true, and each one is checkable in review.

1. **A view's payload is an opaque byte string.** Today those bytes hold a serialized
   plaintext view. Encryption later replaces the bytes and leaves every message shape
   unchanged. 3a proved the technique on the sequencer's payload.
2. **The sequencer delivers to named recipients.** If 3d broadcast instead, and asked a
   recipient to ignore what is not its own, then encryption would change routing as well as
   content. Addressed delivery makes encryption a payload concern alone.
3. **A view hash covers the serialized plaintext view, never a ciphertext.** The mediator
   identifies a view by that hash. A hash over ciphertext would change every identifier the
   mediator holds on the day keys arrive.
4. **The mediator never reads view content.** Letting it read content now, and hiding that
   content later, is a protocol change rather than an encryption change.

**Signatures are naturally additive**, because protobuf accepts a new field at any time.

**The expensive half of cryptography is not the wire.** Keys need a topology subsystem, and
§5 covers it. None of the four rules above depends on that subsystem.

**A third set of rules sits in §5A**, for the chain-ordered multi-domain phase the pilot
intends after this one.

---

## 5. The three rules that keep the topology ledger addable

3d reads the party-to-participant map from the synchronizer's configuration. Canton derives
it from sequenced topology transactions, and this project intends to as well.

1. **The lookup takes a sequence from the first line of code.** Write it as
   `hosts(party, seq)` and let the implementation ignore `seq`. Canton judges a confirmation
   request against topology as of the request's sequencing time. Without the argument, adding
   versioning later edits every call site.
2. **The accessor lives in a shared crate.** Participants will need the same map, to learn
   who else is an informee. The synchronizer must not be the only place that can answer.
3. **No caller caches the answer for the process lifetime.** Call it per request. A cached
   map is correct only while topology never changes, which is what the topology ledger ends.

**The stopgap has one weakness, and the ledger removes it.** A static map can disagree with
what the participants themselves believe, because each participant also takes `--parties`.
§13 says how configuration keeps the two in step. Once topology is sequenced, the map is
ordered against the request and the disagreement becomes impossible.

---

## 5A. The rules that keep a chain-ordered multi-domain future addable

**The pilot intends a later phase.** It is a Canton-Network-style topology of several
synchronizers, with Solana in place of the BFT ordering layer Canton Network runs. 3d does
not build it, and nine rules keep 3d from foreclosing it.

**Four facts about Solana shape the rules.** Each comes from Solana's own documentation,
read on 2026-08-24, and each should be re-verified when that phase begins.

- **A transaction is at most 1232 bytes.** That is the IPv6 minimum MTU of 1280 less 48
  bytes of headers, and it covers the signatures as well as the message.
- **A public chain publishes everything it orders.**
- **Commitment has three levels**: processed, confirmed and finalized. Only finalized is
  rooted and irreversible.
- **Two transactions writing one account run sequentially.** Read-only accounts run in
  parallel. A single counter account therefore serializes its writers, which is what total
  order needs anyway, and which also caps throughput.

**1. Ordering and delivery are separate concerns.** `Sequencer.Submit` today assigns a
sequence and delivers the payload in one call. A chain can order and it cannot deliver. So
the unit that gets ordered must be small, and payload delivery must be able to move
elsewhere. 3d keeps both inside one service, and the interface must let them part.

**2. What gets ordered is a fixed-size commitment.** A root hash is 32 bytes and a
recipient-set digest is another 32. Both fit a 1232-byte transaction easily. A view payload
does not, so a payload must never be what the ordering layer carries.

**3. The ordering layer sees hashes and never content.** §4's third rule already puts the
view hash over plaintext. This rule adds that the hash is the only thing allowed to leave
the private path.

**4. A sequence is a token the ordering authority issues.** Never compute it as the previous
one plus one outside the sequencer. A Solana program can hold a consecutive counter in one
account, so consecutiveness survives the move. The arithmetic must not be spread across the
participants.

**5. Observing an order is not the same as its being final.** 3d treats a delivery as final,
which is true while one sequencer decides. Keep that assumption inside the sequencer client,
so a later finality gate has exactly one place to sit.

**6. Only the ordered deadline is safe to decentralize.** §10 gives the mediator a
wall-clock backstop. That is sound while exactly one mediator decides. Several mediators
reading their own clocks could reach different verdicts, so a decentralized phase drops the
clock and keeps the ordered rule. Since issue #86 that rule reads the record time the ordering
authority stamps on every message, which every mediator sees alike.

**7. Conflict detection may move to order time.** A transaction may publish one blinded
nullifier per contract it consumes, and the ordering layer may hold the set and reject a
repeat. That would remove §11's in-memory locks and make a conflict's outcome deterministic.
A nullifier is a hash, so rule 3 still holds. 3d keeps a conflict's reject reason as a code of
its own, so an order-time detector can raise the same one.

**8. The ordering layer may verify signatures, and only against a digest.** A program can hold
a 32-byte digest of a view's expected responder set and count signatures against it. It must
never hold named parties, because a public chain publishes what it orders. So a responder set
reaches the ordering layer as a digest and never as a list.

**9. A recipient identifier stays opaque.** §7.1 addresses a recipient with a string, and that
string may later hold a public key. No code parses it, and no code assumes a human configured
it. Then a move to key-based addressing changes no message shape.

**This reversed the recommendation in §19's first point**, and §19 records why.

**Responses still cost, and the batch caps the cost.** §7.2 sends one batched response per
participant rather than one per view. On a chain each is an ordered item with a fee, so the
count follows the participant count rather than the participant count times the view count.
The later phase should still ask whether responses need ordering at all, or may go straight to
the mediator. 3d does not pre-empt that.

**The root hash as transaction identity is already right for it.** A transaction that later
spans two synchronizers needs an identity no single sequencer owns, and §6.6 gives it one.

---

## 6. The view tree

### 6.1 One view per action, merged by informee role

**A view corresponds to an action.** Its core holds the action without its consequences. Its
subviews are the views of those consequences.

**A child folds into its parent's core when their informee roles match exactly.** The
predicate compares a map from party to role, where a role is either confirming or plain. Two
actions can share an informee set while differing in who confirms, and folding those together
would give one core two answers about its confirmers. The fold is transitive: a grandchild
folds in when it matches too.

**So a core is a set of action indices, not a single index.** The one-to-one mapping between
a preorder index and a view ends here. The decomposition step and the view-to-indices map are
both new code in `altcanton-validation`.

**This follows Canton.** The pilot chose fidelity over the simpler unmerged tree on
2026-08-24, and the reason is that 3d exists to model Canton's ledger semantics.

### 6.2 Who confirms a view

**Confirming parties are the parties with authority over the core's actions.**

| Core action | Confirming parties |
|---|---|
| Create | its signatories |
| Exercise | the target's signatories, together with the actors |
| Fetch | the target's signatories, together with the actors |

A view's confirming parties are the union over its core's actions. Every other informee of
the view is a plain informee.

**Confirming is about authority, and not about holding the contract.** A confirming party has
authority over the core's actions, which is what the table lists. It is not necessarily a
stakeholder of the target. An actor that is neither a signatory nor an observer confirms the
view and holds no copy of that contract, so it cannot judge whether the contract is active.
§6.3 already relies on this, which is why a view carries its core's input contracts. Canton
draws the same line and calls the narrower role a stakeholder informee.

**The two roles overlap in the signatories, and §18.1 rests on that overlap.** A signatory both
confirms and holds the contract. An observer holds the contract and does not confirm. A
non-stakeholder actor confirms and holds nothing. Only a signatory carries both roles at once.

**The threshold is all of them.** Every confirming party must approve for the view to
approve. Canton supports weights and a lower threshold, and 3d does not: §17 records the
deferral, because no configuration in this project supplies a weight.

**A plain informee never votes.** It receives the view and it checks the view, and §11 says
what it does when it disagrees.

### 6.3 What a view holds

A view carries eight things, and the envelope carries a ninth.

1. **One node seed per core action**, per §6.4. A merged core holds several original tree
   nodes, and each keeps its own seed. A single seed per view would be wrong the moment
   §6.1 folds a child in.
2. **Its core**, as actions without consequences.
3. **Its core's input contracts.** Re-interpretation needs the target contract, and a
   recipient is often an informee through `actors` or `choice_observers` without being a
   stakeholder. Such a participant has never stored that contract. Canton puts core inputs in
   the view for the same reason, and the privacy cost is the divulgence the ledger model
   already describes.
4. **Its informees, each marked confirming or plain.**
5. **Its threshold.**
6. **Its subviews.**
7. **Each subview's anchor**: the core action it hangs from, and its position among that
   action's consequences.
8. **Each core action's parent anchor**: the core action it hangs from, and its position among
   that action's consequences. The core's topmost action carries none.
9. **The transaction's submitters**, carried once on the envelope rather than once per view.
   §9's checks 5 and 6 both ask whether a party is a submitter, and no other field answers them.

**The submitters travel on the envelope and the root hash covers them**, per §6.6. A per-view copy
would repeat one transaction-wide list once per view, and it would hand the mediator a field it has
no use for. The root hash binds them, so a submitter cannot tell two recipients different submitter
lists. That is the attack §6.6 closes for the informee set, closed the same way.

**Both anchors are explicit rather than positional.** A recipient reassembles a tree by reading
two numbers, so a wrong anchor is detectable. Ordered holes would make a reordering undetectable
and would shift every later subview when one goes missing.

**The core's parent anchors carry the core's own shape**, which §6.1 takes away when it folds a
child in. §9's checks 2, 3 and 6 all need it: a node seed derives from its parent's seed,
re-interpreting a merged core needs the core's tree, and a grounding witness may be an ancestor
inside the same core.

### 6.4 The node seed tree, and why Layer 1 changes

**This section shipped ahead of the rest of 3d, as PR #65.** It is written from before that, so
"today" below means the tree before PR #65. `crates/altcanton-model/src/ids.rs` and
`crates/altcanton-execution/src/builder.rs` are the authority on what landed.

**A contract id is not re-derivable inside a view today.** `derive_contract_id`
(`ids.rs:54`, the line before PR #65) hashes the transaction seed together with a
`create_index`, and
`PartialTx::record_create` (`builder.rs:35`) assigns that index from a counter running over
the whole transaction. A participant seeing a subset does not know the global index, so it
cannot check an id it was handed.

**3d replaces the counter with a seed tree.** A node's seed derives from its parent's seed
and its position among that parent's consequences. A create derives its id from its own node
seed, with no global index anywhere. A view then carries everything its own ids depend on.

**This changes `altcanton-model` and `altcanton-execution`.** `derive_contract_id` loses its
`create_index` parameter and gains a node seed. `PartialTx` loses `next_local`. Both are
Layer 1 and Layer 2 surfaces, and 3d reaches into them deliberately. **§19's second point
ships this change ahead of 3d, in its own pull request**, so the moved ids land where a reviewer
can see nothing else moved with them.

**A node's seed is `SHA-256(DS ‖ parent ‖ position)`**, with `DS` the byte string
`altcanton-node-seed-v1`, `parent` the parent's 32-byte seed, and `position` a big-endian `u32`.
The transaction's own seed stands as the parent of every root action. The pilot chose this on
2026-08-29 over two alternatives. A keyed construction was refused, because §2 forbids adopting a
decision whose reason is absent from Canton's code and nobody has read one there. Hashing the
whole path at once was refused too. It would stop a recipient holding only a parent seed from
deriving a child, and §9's check 2 needs exactly that.

**Existing ids change.** Every derived contract id moves. **The demo records no hash**, so it
needs no edit. PR #65 measured that. One literal in the tree recorded an id, in `ids.rs`'s
byte-format test, and that pin is updated rather than suppressed.

### 6.5 Who receives what

**A party that is an informee of a view receives that view and every subview below it.**
`walk_indexed` (`projection.rs:45`) already computes exactly this set, through its
`ancestor_witnessed` flag.

**An envelope for participant P carries the maximal views whose informees meet P's parties.**
The subviews travel inside them, so no view is sent twice.

**Each top view carries its own blinded spine, and the spine is an inclusion path.** For every
ancestor above that view, up to the root, the recipient receives that ancestor's four field
hashes and its full list of subview hashes. §6.6 makes those exactly what
recomputing an ancestor's view hash needs. So the recipient walks from its own view hash to the
root, recomputing each step.

**A spine belongs to a view and not to an envelope.** A participant often receives several
maximal views, and two of them have different ancestor chains. One spine per envelope could not
describe both.

**The spine costs one piece of structural metadata.** A recipient learns how many subviews each
of its ancestors has, because it receives their hashes. It learns nothing about their content,
their informees or their parties, all of which reach it as opaque hashes. Canton pays the same
price for the same reason.

### 6.6 The view hash

```
view_hash = H(DS ‖ H(core) ‖ H(inputs) ‖ H(informees ‖ threshold) ‖ H(anchors)
            ‖ n ‖ subview_hash_1 ‖ … ‖ subview_hash_n)

H(core)    = H(DS_core    ‖ canonical(core, each action with its node seed and parent anchor))
H(inputs)  = H(DS_inputs  ‖ canonical(inputs))
H(anchors) = H(DS_anchors ‖ canonical(subview anchors))
```

**The view hashes four field hashes rather than four fields.** Each field hash is a leaf that a
holder computes and a non-holder receives whole. So any party can recompute `view_hash` while
reading only the fields it is entitled to, and that single property is what closes the three
gaps below.

**The mediator recomputes the view hash it is given.** It receives `H(core)`, `H(inputs)` and
`H(anchors)` as opaque values, together with the informee data in the clear, which it needs
anyway. **Without this a submitter could tell the mediator one informee set and the recipients
another**, and §10 would aggregate over the smaller one and discard an honest veto. §18.2's
unanimity rests on this.

**A recipient recomputes each ancestor's view hash.** §6.5's spine hands it every ancestor's
four field hashes and subview-hash list, which is the whole preimage. So §9's check 1
is a real inclusion proof rather than a walk over opaque values.

**§4's fourth rule survives unchanged.** The mediator still reads no view content. It reads
hashes and the informee data, and the informee data was always its input.

**The hash covers the informee data, not only the core.** §18's third accept depends on that
field being inside the hash.

**The hash covers the subview hashes**, so the tree is a Merkle tree and nobody can graft a
subview onto a different parent. **`n` is the subview count, and it is part of the preimage.**
`view_hash_from_parts` writes it, the root hash below writes its own count for the same reason,
and a reimplementation that drops it computes a different view hash from the same view.

**Each field hash takes its own domain separator.** Without one, a core and an input list that
serialize alike would hash alike, and a submitter could move bytes between fields.

**The domain separator follows the convention `derive_contract_id` already uses**, documented
at `ids.rs:49`.

**`canonical` is defined, and PR #70 defined it.** `altcanton-model`'s `canon` module holds the
length-prefixed writers — `put_str`, `put_bytes`, `put_parties`, `put_field_map` and the rest —
and `hash.rs`'s `put_core_action` composes them into one action's bytes. **Two implementations
that disagree here compute different view hashes**, and every participant then rejects every
view. That is why the convention sits in one module and every hash in the project goes through
it. The same definition serves `H(core)`, `H(inputs)` and `H(anchors)`.

**The root hash is the transaction's global identity, and it is a flat list over the root views.**
3b §5 deferred that question here and this answers it. §11 puts the root hash on the `Transaction`
node in the store.

    root_hash = H(DS_root ‖ H(submitters) ‖ n ‖ root_view_hash_1 ‖ … ‖ root_view_hash_n)

`n` is the number of root views, which is the number of root actions, because §6.1 gives one view
per root action. The order is the roots' own order in the transaction.

**The root hash covers the submitters**, which is how §9's checks 5 and 6 get a submitter list they
can trust. A recipient recomputes this hash from the submitters and the root view hashes its
envelope carries, so a lie about either shows up as a root hash that does not match.

**It costs one further piece of structural metadata.** A recipient learns how many root actions the
transaction has. §6.5 already pays that class of cost for subview counts, and for the same reason: an
inclusion proof names the siblings it hashes beside.

**A binary tree over the root hashes was refused.** It hides the sibling hashes and hides nothing
else, because the path length publishes the count. No transaction in this project has enough roots
for the proof size to matter.

---

## 7. The wire

### 7.1 The sequencer gains addressed envelopes

A confirmation request is one sequenced event carrying different bytes for different
recipients, so one payload per submit no longer works.

```proto
message SubmitRequest    { string sender = 1; repeated Envelope envelopes = 2; }
message Envelope         { repeated string recipients = 1; bytes payload = 2; }
message SubmitResponse   { uint64 sequence = 1; }
// parties is the declaration of section 19 point 14. The synchronizer compares
// it, as a set, against what its own configured map assigns this subscriber, and
// refuses a mismatch. The map itself does NOT travel on this wire: each
// participant reads it from its own configuration, for the reasons point 14 gives.
message SubscribeRequest { string subscriber = 1; repeated string parties = 2; }
message SequencedMessage { uint64 sequence = 1; string sender = 2; repeated Envelope envelopes = 3; }
```

**The sequencer assigns one sequence to the whole batch.** A confirmation request must be one
atomic sequenced event, or two recipients could see its parts in different orders.

**It delivers every sequence to every subscriber, carrying only that subscriber's envelopes.**
A subscriber that is party to nothing in a sequence receives the message with an empty envelope
list. Filtering the envelopes is the mechanism issue #74 needs, and PR #73 built it. **It does
not close #74 on its own**, because the submission service still broadcasts one envelope holding
the whole transaction: the filter has nothing narrower to filter yet. Delivering the sequence
anyway is what keeps `check_watermark` meaning what it means today, and §11 says why that
matters.

**An empty recipient list reaches every subscriber.** 3a's messages are broadcasts, and its
tests keep their meaning. The fan-out carries one documented special case.

**The mediator needs a recipient identifier, and it is not a party.** §8's fourth step addresses
the informee tree to the mediator, and §10 has the mediator subscribe like any other member.
`hosts(party, seq)` maps parties to participants and never names the mediator, so the identifier
is reserved rather than derived. §13 carries it as configuration, so a test fixture and the demo
agree on one spelling. **§5A's ninth rule applies to it unchanged**: no code parses it, so it
can become a public key later.

**Every subscriber therefore learns how many transactions the network carries.** That is a
metadata leak, and it is the price of the decision in §19's first point. No party's data
travels in it, which is why §16's privacy test still closes issue #74.

**`SequencedMessage` is final.** §19's first point rejected a per-subscriber counter, so no
further field is coming.

**The mediator is dropped like any other subscriber, and §10's accept is what covers it.** §7's
slow-subscriber isolation removes a subscriber whose bounded channel answers `Full` or `Closed`,
and the mediator is not exempt. Dropping it ends `mediator::run` while the sequencer task lives
on, so the network keeps ordering transactions that can no longer draw a verdict, and every
recipient goes on locking contracts for them. **That is §10's silent mediator**, reached by
backpressure rather than by a crash, and §10 already accepts it: the mediator is trusted for
liveness, the blast radius is bounded by memory, and the recovery is operational.

**An exemption was designed and withdrawn on 2026-09-06**, and §19's seventeenth point records why
in full. The short reason is that "stop the synchronizer" had no mechanism behind it.

**The word is "drop", not "reap".** The actor's own event says `dropping subscriber`, so the prose
and the log agree. §19's sixteenth point carries the rename.

### 7.2 A new `confirmation.proto`

```proto
// What the mediator receives. It holds hashes and the informee data, never content.
// core_hash, inputs_hash and anchors_hash are opaque to it, and it recomputes
// view_hash from all six fields, per §6.6.
message InformeeTree { bytes root_hash = 1; bytes submitters_hash = 2;
                       repeated bytes root_view_hashes = 3; repeated InformeeView views = 4; }
message InformeeView { bytes view_hash = 1;
                       bytes core_hash = 2; bytes inputs_hash = 3; bytes anchors_hash = 4;
                       repeated Informee informees = 5; uint32 threshold = 6;
                       repeated bytes subview_hashes = 7; }
message Informee     { string party = 1; bool confirming = 2; }

// What a recipient participant receives. One TopView per maximal view, each with
// its own spine, because two maximal views have different ancestor chains.
// submitters and root_view_hashes are the whole preimage of root_hash beside
// H(submitters), so a recipient recomputes it. §6.6.
message ViewEnvelope { bytes root_hash = 1; repeated string submitters = 2;
                       repeated bytes root_view_hashes = 3; repeated TopView tops = 4; }
message TopView      { repeated AncestorStep spine = 1; FullView view = 2; }

// One ancestor, root-first. These five fields are the whole preimage of that
// ancestor's view hash, so a recipient recomputes it. Its own child's hash
// appears in subview_hashes. There is no threshold field: §6.6 folds the
// threshold into informee_hash, and a recipient needs only the hash.
message AncestorStep { bytes core_hash = 1; bytes inputs_hash = 2; bytes informee_hash = 3;
                       bytes anchors_hash = 4; repeated bytes subview_hashes = 5; }

// A view carries no hash of its own. §6.6 computes a view hash from content, and
// §9's check 1 recomputes every one of them, so a declared hash would be a field
// nothing reads. Contrast InformeeView above, whose view_hash the mediator does
// recompute and compare: that one is load-bearing.
message FullView     { repeated CoreAction core = 1; repeated InputContract inputs = 2;
                       repeated Informee informees = 3; uint32 threshold = 4;
                       repeated Subview subviews = 5; }
message Subview      { uint32 anchor_core_index = 1; uint32 anchor_position = 2; FullView view = 3; }

// An action without its consequences. A transaction.Action nests them, and a view's
// unfolded children are subviews rather than consequences.
// Each core action carries its own node seed, because a merged core holds several
// original tree nodes. parent_index and parent_position give the core's own tree
// shape, which §6.1's fold takes away. The core's topmost action sets has_parent
// false. §6.3 item 8.
//
// create and fetch name transaction.Create and transaction.Fetch rather than
// core-local copies, because neither carries consequences already. Only the
// exercise needs one. An earlier draft asked for a CoreCreate; it would have been
// field-for-field identical to transaction.Create, and a duplicate that must stay
// identical is a duplicate that will drift. PR A settled this.
message CoreAction   { bytes node_seed = 1;
                       bool has_parent = 5; uint32 parent_index = 6; uint32 parent_position = 7;
                       oneof kind { altcanton.transaction.Create create = 2;
                                    CoreExercise exercise = 3;
                                    altcanton.transaction.Fetch fetch = 4; } }

// An exercise with the consequences removed. transaction.Exercise carries them in
// field 7; a core's children are subviews or later core actions instead.
message CoreExercise { string target = 1; string choice = 2;
                       repeated string actors = 3; repeated string choice_observers = 4;
                       repeated altcanton.transaction.FieldEntry argument = 5;
                       bool consuming = 6; }

message InputContract { string contract_id = 1; altcanton.transaction.CodeRef code_ref = 2;
                        repeated string signatories = 3; repeated string observers = 4;
                        repeated altcanton.transaction.FieldEntry arguments = 5; }

// A response batches every view a participant answers at once. The sender is not a
// field: the sequencer's SequencedMessage carries it, and a second copy inside the
// body could disagree with it. decode_confirmation_response takes it as an
// argument instead, and every mediator warning names it from there.
message ConfirmationResponse { bytes root_hash = 1; repeated ViewResponse views = 2; }
message ViewResponse         { bytes view_hash = 1; repeated string parties = 2;
                               bool approve = 3; RejectReason reason = 4; }
message Verdict              { bytes root_hash = 1; bool approve = 2; RejectReason reason = 3;
                               repeated CountedResponse counted = 4; }
message CountedResponse      { bytes view_hash = 1; string party = 2; bool approve = 3; }
message RejectReason         { string code = 1; string detail = 2; }
```

**The mediator receives `submitters_hash` and not the submitters.** It checks the root hash and it
never reads a submitter name, so §4's fourth rule stands unchanged.

**A response batches every view a participant answers at once.** One message carries the root
hash and one `ViewResponse` per view. The mediator still aggregates per view, so the batch and
the per-view form mean the same thing. A participant still answers incrementally, by sending a
second batch holding the views it had not judged yet.

**This reverses the pilot's choice of 2026-08-24, and the pilot made the reversal on
2026-08-29.** The per-view form sent one sequenced message per view, which multiplied sequencer
traffic by the view count. The batch sends one sequenced message per participant instead.

**A verdict carries what the mediator counted.** The `counted` field names every view, party
and answer the aggregation used. A participant then applies §11's three checks to it rather than
trusting the mediator to have applied §10's rule. **Those three are not §10's rule in full**, and
§19's fifteenth point is the accept: a recipient cannot enumerate views it does not hold. An
earlier revision claimed the full check here. §18's second accept records what that
does and does not detect.

**A rejection carries a code and free text.** The code is a closed set, so the mediator can
aggregate on it. **The set is closed and therefore it is written down here.** Four literals
exist today at `pipeline.rs:159-182`, and 3d adds twelve: eleven that PRs #67 and #70 landed, and
`reassembly`, which B1 adds. `reason.rs` holds fifteen today and sixteen once B1 lands.

| Code | Raised by | New |
|---|---|---|
| `view_hash` | §9 check 1 | yes |
| `contract_id` | §9 check 2 | yes |
| `conformance` | §9 check 3 | yes |
| `consistency` | §9 check 4 | no |
| `root_authorization` | §9 check 5 | no |
| `grounding` | §9 check 6 | yes |
| `informees` | §9 check 7 | yes |
| `conflict` | §9 check 8 | yes |
| `payload` | an undecodable envelope | no |
| `duplicate_contract` | the apply path | no |
| `malformed_tree` | §10's shape check | yes |
| `unanswerable_view` | §10's answerability check | yes |
| `timeout` | §10's deadline | yes |
| `verdict_evidence` | §11's verdict audit | yes |
| `duplicate_request` | §11's pending-key collision | yes |
| `reassembly` | a view whose core does not reassemble into a subtree | yes |
| `wrong_domain` | piece 2a's domain check, beside §9's check 4 | yes |
| `input_contract` | the input check, before §9's check 3 (issue #71) | yes |
| `unvetted_package` | the vetting check, before the input check and §9's check 3 | yes |
| `ledger_time` | the ledger time design's tolerance check (L5), with check 1 | yes |
| `input_from_the_future` | the ledger time design's input check (L5), after §9's check 2 | yes |
| `mediator_overloaded` | the mediator's live limits (issue #95), after §10's shape check | yes |
| `upgrade_validation` | the smart contract upgrading design's U4 and U5, inside §9's check 3 | yes |

**`wrong_domain` is piece 2a's row, added 2026-09-26**, and it makes seventeen. A recipient raises
it when a view targets a contract its store holds on a domain other than the one that delivered
the request. `docs/superpowers/specs/2026-09-26-altcanton-2a-plural-ordering-authority-design.md`
carries the check and why it exists.

**`input_contract` is code identity's row, added 2026-12-02.** A recipient raises it when a
contract a view declares as an input differs from its own store's record of that contract, in
package, code ref, arguments or party sets. It closes the first of issue #71's two ways for every
recipient that holds the contract; one that does not concedes, as it does under check 4. The check
runs before check 3, because check 3 re-interprets on the declared copies.

**`unvetted_package` is code identity's second row, added 2026-12-02** (part 3, C5). A recipient
raises it when a package a view's subtree runs, a create's own or an input contract's recorded
one, is not vetted, at the request's sequence, by a participant hosting one of the view's
informees. It follows Canton's `ModelConformanceChecker.checkTxPackageVetting` and its
`UnvettedPackages`, and like it runs before conformance, so a package a node never loaded because
it never vetted it is reported as unvetted, not as missing code. The submitter runs the same check
before it orders.

**`ledger_time` is the ledger time design's row, added 2026-12-04**
(`2026-12-02-altcanton-ledger-time-design.md`, L5). A recipient raises it, for every view of the
request, when the request's ledger time is more than the domain's tolerance (a `DomainParameters`
topology transaction, 60 s by default) from the record time the request was ordered at. It
follows Canton's `TimeValidator.checkTimestamps`. The check reads only ordered data, so every
recipient reaches the same answer.

**`input_from_the_future` is the ledger time design's second row, added 2026-12-04** (L5, stage
T3). A recipient raises it when an input contract a view or any of its subviews declares was
created after the request's ledger time. It follows Canton's
`ContractConsistencyChecker.assertInputContractsInPast` and its `ReferenceToFutureContractError`.
It runs right after check 2, beside the input id check L4 adds there: every declared copy's id
must derive from its own salt, creation time and fields, or the view is refused as `contract_id`,
and only an authentic copy's creation time is compared. Since that id check, issue #71's
`input_contract` comparison can fire only where a participant's own record disagrees with an
authentic copy, because both derive the same id.

**`mediator_overloaded` is issue #95's row, added 2026-12-07.** The mediator, not a recipient,
raises it, for a well-formed tree that arrives while it already runs `--max-live-requests`
aggregations, or whose encoded bytes would take its live trees past `--max-live-bytes`. It names
the mediator's load rather than the transaction, so a client may resubmit. The tree is already
ordered, so the mediator rejects rather than drops it: a verdict is what releases its recipients'
pending requests and locks at once. Canton's nearest is the sequencer's `Overloaded` refusal,
which comes before ordering.

**`upgrade_validation` is the smart contract upgrading design's row, added 2026-12-08**
(`docs/design/270-smart-contract-upgrading.md`, U4 and U5). A recipient raises it when
re-interpretation runs a contract under a build other than its creation build and the contract
cannot run there: its argument does not translate to the build's types (a field holding a value
the build lacks, a constructor it lacks), or the build gives it other signatories, other
non-signatory observers, or a failing precondition. It follows Canton's
`checkContractUpgradable`, without keys. It is raised inside check 3, in place of `conformance`,
so a client can tell an upgrade it cannot make from a nonconformant view.

**`reassembly` is the row the pilot added on 2026-09-04**, and §19's twelfth point carries the
decision. Two places raise it and they disagreed before: `grounding.rs`'s `check_view` reported `conformance`
and B1's recipient pipeline reported `view_hash`, for one condition. Neither is honest. A view that
does not reassemble failed neither check, because neither ran — the hash checked out, which is how
the view reached this far, and the conformance check needs a subtree it has not got. So the set
gains a row rather than borrowing the nearest one, which is what §19's eighth point did for the
store failure.

**A code is added by editing this table and nowhere else.** A reason code that reaches the wire
without a row here is a bug, because the mediator's aggregation keys on it.

**The apply path does not key on these codes yet, and B1 converts it.** An earlier revision of
this document said §11's warnings key on the reason code; they do not. `pipeline.rs` writes four
free string literals at lines 159, 164, 169 and 182, and `ApplyOutcome::Rejected` carries a
`String`. §19's ninth point settles it: those become `ReasonCode`, so the sentence above is true
of the whole system rather than of the wire alone.

**The set has no row for a store failure, and it needs none.** `check_view_conflict`
(`locks.rs:91`) reads the store to learn which consumed contracts this participant holds, and it
reports `conflict` when that read fails. Nothing collided; the store broke. §19's eighth point
settles it: a store failure stops the node instead, so no local fault reaches the wire and the
set stays about the transaction.

**The free text is never parsed.** It is attacker-influenced, and treating it as data would
repeat the fault that logging's twelfth review round found on the submission path.

### 7.3 The submission response

`SubmitCommandsResponse` reports the verdict rather than a local outcome. It gains the root
hash and the verdict's sequence, and it keeps the request's sequence. Nothing outside this
repository consumes the interface, so the change is an ordinary edit.

---

## 8. The protocol, step by step

1. A client calls `SubmitCommands` on its participant, unchanged from 3c.
2. The participant interprets the commands against its own store and produces a transaction,
   unchanged from 3c.
3. The participant decomposes that transaction into a view tree, per §6. **It first builds the
   `ContractIndex` that decomposition needs, reading each input contract from its own store**, per
   §19's nineteenth point. Nothing in production builds one today.
4. The participant builds a confirmation request: an informee tree for the mediator, plus one
   envelope per recipient participant. **It resolves a recipient through its own configured
   party map**, per §19's fourteenth point. **Every informee must resolve, plain as well as
   confirming.** §10 checks only the confirming ones, so a plain informee the map does not
   resolve would otherwise receive nothing while the transaction commits. The submitter
   therefore rejects the command locally, before submitting, naming the party it cannot place.
5. The participant submits the request to the sequencer.
6. The sequencer assigns one sequence and delivers it to every subscriber, carrying only that
   subscriber's envelopes. A subscriber addressed nothing receives an empty envelope list, per
   §19's first point. The mediator receives the informee tree.
7. Each recipient validates every view it received, per §9. It then locks the contracts
   consumed by the views it would apply, and that it holds.
8. Each recipient that hosts a confirming party sends one batched response to the mediator,
   through the sequencer, with an entry per view it confirms. **A recipient hosting no confirming
   party for any view it received sends nothing.** That is not the same as a recipient whose
   views all failed its checks: that one hosts a confirming party and sends a reject, per §11.
   Routing responses through the sequencer gives the mediator a total order and needs no second
   transport.
9. The mediator aggregates per view, per §10.
10. The verdict goes through the sequencer, which delivers it like any other sequence.
11. Each participant checks the verdict against its counted responses, per §11. On approve it
    applies the views that passed its own checks, discards the rest, and releases its locks. On
    reject it releases the locks and writes nothing.
12. The submitting participant returns the verdict from `SubmitCommands`.

---

## 9. What a recipient validates

**A recipient sees a subtree, never a fragment**, by §6.5. So it can always compare a view's
core against everything that core produced.

Per view, it runs eight checks.

1. **Hash.** Recompute the view hash from the received content, per §6.6. Then walk the spine:
   at each ancestor, check this view's hash appears among that ancestor's subview hashes, and
   recompute the ancestor's own hash from the five fields the step carries. The last recomputed
   hash must equal the envelope's `root_hash`. **This is an inclusion proof**, so it establishes
   where the view sits and not only what the transaction is called.
2. **Contract ids and node seeds.** Re-derive every create in the core from that action's node
   seed, per §6.4, and compare against the ids the view claims. **Also re-derive each node seed
   from its parent's seed and its position**, wherever this participant holds that parent —
   §6.3's eighth item gives the parent inside a core, and §6.5's subtree gives it across views.
   **The topmost seed of the received subtree cannot be checked**, because its parent sits in a
   view this participant does not hold and the spine carries hashes rather than seeds. That one
   seed is taken as given, bound only by the view hash it sits inside.
3. **Conformance.** Re-interpret the core and compare the result against the subtree.
4. **Consistency.** Check against this participant's own store, with
   `check_consistency_tolerant`.
5. **Authorization at a root view.** A root action's required authorizers must be submitters,
   which `check_root_authorization` (`partial.rs:14`) already checks. A nested action's
   authority is judged by conformance, check 3 (amended 2026-12-04).
6. **Grounding.** Canton's gap rule, per top (§19, point 20): for a top below the root, no
   required authorizer of the top's own action is a party this participant hosts. A root top's
   own action is check 5's. Until 2026-12-04 check 6 had a second half, **internal
   well-authorization**: every consequence of an exercise `e` in the top's subtree needed only
   `e`'s target signatories and actors. Conformance now judges that, because the interpreter
   checks each action as it re-runs the subtree, nothing from above `e` counting, the submitters
   included.
7. **Informees.** Recompute the view's informee set, and each informee's role, from the core
   and the view's input contracts. Compare the result against the set the view declares. §6.6
   puts the declared set inside the view hash, so a submitter cannot tell two recipients
   different stories about it.
8. **Conflict.** Reject a view consuming a contract this participant has already locked for
   another request in flight, under its own reason code. §11 owns the lock, and this is the
   check that reads it.

**Check 4 runs once more, across the tops.** The eight checks above are per view, so none of
them compares one top of an envelope against another. Two tops of one transaction can each
consume contract X and each pass check 4: it judges one subtree at a time, and the recipient's
store says X is active when either is judged alone. Check 8 does not close it, because it
compares against *other* requests in flight and exempts the envelope's own root hash. So a
recipient would approve a transaction that spends X twice.

**The ninth check is check 4 over every top the recipient holds, together.**
`check_consistency_tolerant` already refuses a transaction consuming one contract twice, so
handing it every top at once is the whole fix; it catches two tops creating one contract id for
the same reason. It runs last, after the per-top pass, so a fault belonging to one top still
answers under that top. Its failure applies to every view, because the fault belongs to no
single one. A recipient holding a strict subset of the tops still gets a sound answer:
consuming X twice inside the subset is a contradiction whatever the rest of the transaction
does.

**PR B1 added it, and it was latent until then.** The submitter broadcast the whole transaction,
so `altcanton_view::apply_sequenced` ran Layer 1's consistency over all of it and caught the
double spend at apply time. B2 sends per-recipient view envelopes and that second reading goes
away. **It inherits check 4's store handling**, which issue #78 settled: a `StoreError` leaves as
itself and stops the node rather than reading as an inconsistent transaction.

**Checks 7 and 8 were implicit until now.** §18's third accept rests on the informee
recomputation, and §18.1 lists informee-set correctness among the properties the theorem claims.
§11 rejects a second request touching a locked contract. Neither appeared in this list, so
neither had a home, an order, or a reason code. **Check 7 is what makes accept 3's condition
mean anything**, because a condition on a check nobody runs is not a condition.

**Check 8 reads in-flight state and check 4 reads committed state.** They stay apart because
their reason codes must, and because `check_consistency_tolerant` knows nothing about locks.

**Check 4 is vacuous for a recipient that holds none of the core's contracts.**
`check_consistency_tolerant` (`consistency.rs:23`) passes a contract the store does not hold,
so a non-stakeholder actor's consistency check always succeeds. §6.2 says why: such an actor
confirms without being a stakeholder, and §18.1 shows that only a contract's signatories make
the check decisive. **The eight checks are not eight equal checks for every recipient.** A passing
check 4 does not mean this recipient covered consistency.

**Authorization decomposes too, under Canton's rule.** Until 2026-11-30 the scope here was
cumulative: a consequence carried every ancestor's context and the submitters, so whether an action
was authorized depended on its whole ancestor path, and check 6 had to search the ancestors a
participant held. Canton's ledger model gives a consequence the context of its **parent alone**:
"The requesters of a commit authorize every top-level action of the commit. For an Exercise
action, the signatories of the input contract and the actors of the action jointly authorize
every consequence of the action." (docs.canton.network, ledger model, "Integrity", read
2026-11-30.) So each parent-child edge is judged from the parent and the child alone, and a
participant holding the parent holds the edge.

**Internal well-authorization is common knowledge, so it has no concession.** Canton's term for
a subtree whose every edge meets the rule is *internally well-authorized*, and it calls the
property common knowledge. A recipient holds its top and every subview below it in full, by
§6.5, so it judges every edge in that subtree for every party, whether it hosts that party or
not. The check before 2026-11-30 conceded a party this participant did not host. That concession
is gone, because nothing about an edge is hidden from a participant that holds both its ends.

**The top's own action is the one edge a recipient cannot see**, because its parent sits in a
view this participant was not sent. A root top's action has no parent, and check 5 judges it
against the submitters. For a top below the root Canton applies the **gap rule**: no required
authorizer of that action may be a party this participant hosts. §18.6's identity is the reason.
A party `q` in the parent exercise's context is a confirming party of the parent's view, so §6.5
delivers that view to `q`'s participant, and there the action is not a top at all. Receiving it
as a top while hosting `q` is therefore the evidence of a gap. A required authorizer hosted
elsewhere is judged by its own participant, which runs the same rule. The rule reimplements
`checkAuthorizersAreNotHosted` in Canton's
`community/participant/src/main/scala/com/digitalasset/canton/participant/protocol/validation/AuthorizationValidator.scala`,
read on 2026-11-30 at canton `3694e3f`, whose comment says: "If this participant hosts an
authorizer, it should also have received the parent view."

**Canton checks the internal half inside its engine**, during model conformance. Since
2026-12-04 the interpreter here does too, so check 6 holds the gap rule alone. The paragraphs
below that speak of edges describe what conformance now judges.

**Check 6 quantifies over required authorizers, and not over confirming parties.** The two
differ by the target's signatories, which §6.2 makes confirming parties and which the model
never requires of the exercise itself. **An exercise gives them to its consequences precisely
because they are not required of it**, so a check over confirming parties would reject almost
every nested exercise. §16 carries the positive test that pins this.

**The parent relation runs on actions, not on views.** A parent action folded into `v`'s own
core is `v`'s parent like any other, and §6.3's eighth item carries each core action's parent
anchor. A subview's topmost action names its parent through its own anchor into the parent
view's core. **Check 6 reads no spine step and no declared informee list.** Every party set it
compares comes from the views' content and their input contracts, so it does not rest on check 7.

**A view that is not the parent cannot authorize an action**, and it is not reachable either.
Each edge is judged against its own parent, so a sibling branch, or an ancestor above the
parent, never becomes a candidate.

**A recipient resolves a target's stakeholders from the view's inputs first, then its own
store.** `informees` (`projection.rs:20`) reads target signatories through a `LedgerStore`, and
a recipient recomputing a view's informee set is often not a stakeholder of that target. The
view's input contracts are what make the recomputation possible, and §18's third accept
depends on it succeeding.

**A recipient re-interprets every view it receives**, including views it only witnesses
through divulgence and confirms nothing about. So a participant never writes to its own store
anything it has not itself checked. The pilot chose this on 2026-08-24 over the cheaper rule
of checking only what it confirms. **§11 makes the sentence exact**, by discarding a view this
participant rejected rather than writing it.

**That interface exists, and PR #67 added it.** `Interpreter::reinterpret` (`interp.rs:301`)
runs a whole transaction's roots as commands, and a view core is not a transaction's roots. So
the crate gained `Interpreter::run_core` (`interp.rs:326`), which runs one core with that core's
node seed and its input contracts, and `check_view_conformance` (`conformance.rs:94`) beside
`check_conformance`. **Check 3 needs no new code in `altcanton-execution`.** It needs a caller,
which is PR B's work and not this crate's.

---

## 10. The mediator

**The mediator runs inside the synchronizer binary, as a second service.** 3a §3 left the
choice to 3d. Separate processes would buy isolation that 3d cannot use without keys, and
they would add a process to the demo.

**It learns a transaction when the sequencer delivers the informee tree.** From each view's
confirming parties it builds the set of participants it expects to hear from, through
`hosts(party, seq)`. **The `seq` is the request's own sequence, and never a later one.** §5's
first rule takes the argument for this reason, and Canton judges a request against topology as
of its sequencing time. A mediator that read topology as of the response would let a submitter
move the expected set by waiting.

**It recomputes every view hash it is given.** §7.2 hands it each view's opaque `core_hash`,
`inputs_hash` and `anchors_hash` beside the informee data in the clear, which §6.6 makes the
whole preimage. A tree whose informee data does not produce the `view_hash` beside it is
rejected. **This is what stops a submitter declaring one confirming set to the mediator and
another to the recipients**, and §18.2's unanimity rests on it.

**It checks the tree's shape next.** A tree with no views is rejected first: an empty tree's
root hash verifies, and the aggregation would then settle an approve on zero confirmations.
No view hash may repeat. Every parent hash must commit to its children's hashes, no subview may
be claimed by two parents, and the `root_hash` the tree declares must equal the one those hashes
compute to. A malformed tree is rejected at once, which shortens how long every recipient holds
its locks. **It does not save the interpretation work, and an earlier revision claimed it did.**
§8's sixth step delivers the tree and the view envelopes in one sequence, and its seventh has each
recipient validate on delivery, so the reject verdict is a later sequence and arrives after that
work is spent. **A declared root that does not match its own tree would otherwise pass**, and
every response would then name a view the mediator does not know.

**A tree naming a root already aggregating is dropped, and that check runs before the shape
checks.** The order is the guard. Reject first, and any sender ends a live transaction
negatively for everyone by naming its root in a tree that fails a shape check; an empty view
list is enough.

**A root draws one verdict, and the mediator remembers it (issue #84).** A malformed tree naming
a root that is *not* yet live draws a reject verdict for that root. A valid tree for the same
root could then aggregate and produce a second, contradictory verdict. So the mediator keeps
every root it has sent a verdict for. A later tree naming a rejected root draws the same reject
batch again, at a new sequence. A later tree naming an approved root draws that root's settlement
notice again. The pilot chose this on 2026-09-19. **The rule holds for a window, and across a
restart on the chain** (issue #165, 2026-12-08). A root is kept for twice the ledger time tolerance
in record time, from the later of the record time it settled at and the ledger time its tree
binds, as Canton's mediator keeps a request's UUID for its `mediatorDeduplicationTimeout`. Past
that, an honest confirmer rejects any tree for the root on its ledger time. A tree that binds no
ledger time, a reassignment's or a misstated one, is kept from its record time alone. A raised
tolerance stretches every kept root's window, but a root forgotten before the raise can be
approved under it. `--max-settled-roots` (100,000) and `--max-settled-bytes` (256 MiB) cap the
record, because any sender can add a root with a malformed tree; past either, the root settled
first is forgotten early. A chain mediator reads its own verdicts back from the chain's history at
start, and from the live path for one its predecessor ordered after the live head, so a restart
forgets nothing still in its window, within the same caps.

**A reject is sent again, and an approve is not.** The later tree's view envelopes still reach
their recipients. Each recipient records a request and locks the contracts it consumes, and only a
verdict releases them. A reject sent again settles those requests with the root's one outcome, and
a recipient that has already settled the root ignores it. §11's checks 2 and 3 apply only to an
approve, so a reject sent again cannot fail them. An approve sent again would fail check 3. A
replayed request re-validates against a store that already holds its effects, so a recipient
answers reject. Check 3 then finds the approve without that answer, and reports
`verdict_evidence` on honest traffic. **So an approved root's batch is remembered by its broadcast
alone**, which is its settlement notice. The notice carries no answer to audit. It is also what
releases a replay's pending request and its locks, because `on_settlement_notice` is the other
caller of `LockRegistry::release`. A mediator that dropped the replay instead would strand both
for the recipient's life.

**Total order no longer makes the reverse order unreachable.** Under the synchronizer's
sequencer, a tree naming root R can precede the honest tree only if its sender knew R first. R
is a hash over the root view hashes and the submitters hash, so knowing it means holding the
honest tree already. Under the Solana ordering design, the relay holds a batch before the chain
orders it. A relay that colludes with a member can then order a malformed tree for R first. Each
verdict also orders in a task of its own, under either orderer, so two verdicts for one root can
land in either order. The record closes both cases, and a replay at two sequences that straddle a hosting
change also draws one answer. **The record does not stop the censorship itself.** A relay that
orders the forged tree first turns an honest transaction into a final `MalformedTree` reject. That
reason names the forged tree, not the relay that ordered it.

**A retry path must still not reuse a rejected root.** A submitter whose tree is corrupted in
transit draws the reject, then retries the same transaction. The retry carries the same R,
because R commits to the views and the submitters rather than to the attempt. It then draws the
first reject again. §17 lists retry among the non-goals and issue #54 holds it, so the
constraint is recorded here for whoever builds it.

**It then checks that every view can be answered.** The mediator rejects a view with no
confirming party. It also rejects a view whose threshold is not the count of its confirming
parties, because §6.2 gives 3d no weights and no lower threshold. **It counts each party once**,
and rejects a view naming one party twice in its informee list. `Aggregator::start` builds the
awaited set from that same list as a set, so a count that admitted a repeat would await fewer
parties than the threshold it just approved.

**The counts run against declared data, and that is why they exist.** §6.2 guarantees a
confirming party from a view's true content, and §4 keeps the mediator away from content. A view
that nobody must answer for is a view that nobody checks, and §18's theorem loses its coverage at
exactly that view.

**A count is not answerability, so the mediator also asks who hosts each confirming party.** It
rejects a view naming a confirming party the topology does not resolve, as of the request's own
sequence. §5 makes the party map the mediator's own, so this reads the mediator's state rather
than anything the tree declares, and §4's fourth rule still holds: topology is not view content.

**Without that check the tree costs a deadline.** §10 counts a vote only from the participant the
topology names, so no response can ever cover a party it does not resolve. The awaited set keeps
that name and never empties, the root stays live until §13's wall-clock backstop fires, and the
verdict then blames the recipients' silence rather than the tree that caused it. It fails closed,
so the cost is a wasted deadline rather than a wrong commit.

**No rejection the mediator returns here may name a party.** §7.1 delivers a verdict to every
subscriber, not to the transaction's informees, so a detail naming a party makes the mediator an
oracle for topology: a sender names P, reads the broadcast, and learns whether anyone hosts P.
Every detail names the view index and the sequence, both of which the subscriber already has.

**A view approves when every confirming party has approved.** The transaction approves when
every view approves.

**One rejection settles the verdict.** The mediator emits a reject immediately and stops
waiting, which releases every participant's locks sooner. The verdict then names one reason
from one participant, even where several would have rejected.

**The deadline comes from the synchronizer's configuration**, as a confirmation timeout in
record time and a wall-clock backstop. Canton keeps it as a domain parameter. A submitter that
named its own deadline could hold locks across the network for as long as it liked.

**The record-time rule is deterministic and the timer covers the quiet network** (issue #86). A
request times out at the first message whose record time is strictly past the request's own
record time plus the timeout, so a response stamped exactly at the deadline still counts. Canton
does the same: `MediatorState.pendingTimedoutRequest` times out the deadlines strictly before an
event's timestamp, and `ConfirmationRequestAndResponseProcessor` accepts a response while
`ts <= participantResponseDeadline` (canton `3694e3f`, read 2026-12-06). Junk traffic cannot hurry
it, because record time runs at the ordering authority's clock however many messages are ordered.
An earlier revision counted sequences instead, and twenty one-byte submits timed out every live
request. A test drives the rule exactly. On a network with no further traffic it would never
fire, so the timer exists for that case alone.

**A timeout is a reject**, carrying its own reason code.

**A silent mediator stalls every participant, and nothing here prevents it.** §15's seventh
criterion covers a silent *participant*, whom the mediator times out. Nobody times out the
mediator. A participant holds its locks and its pending state until a verdict arrives, so a
mediator that stops answering blocks every contract it locked.

**3d accepts that, because the mediator is trusted for liveness.** Canton makes the same
assumption and says mediators are assumed highly available. **The blast radius is bounded by
memory**, since §11 keeps pending state and locks in memory and a restart clears both. So the
recovery is operational rather than protocol-level: restart the participant. §17 records that
durable catch-up, which would make this worse, stays out of scope.

**Four response entries it ignores, each with a warning event.** A duplicate. One naming a
view it does not know. One naming a party the sender may not answer for — a party the view
gives no confirming role, or a party topology says the sender does not host. And one naming
another transaction's root hash, which a real inbox produces. Each is a fault worth reporting,
and none may change a verdict.

**The third fires on a partly ignorable entry too.** A sender may name one confirming party it
hosts and one it does not. The mediator counts the party it hosts. It also warns about the
party the sender may not answer for. A stale topology produces exactly that shape. Without the
warning the mediator drops that vote in silence, and the transaction then times out with
nothing saying why. The warning is one per entry and not one per party, because a sender
chooses how many parties it names.

**The rule applies per entry, not per batch, for three of the four.** §7.2 batches a
participant's answers, so one bad entry must not discard the good ones beside it. A batch that a
participant sends twice is a duplicate of every entry it holds. **The wrong root hash is the
exception**, because it condemns the batch rather than an entry inside it: a response for
another transaction names nothing this aggregation knows.

---

## 11. The participant's apply path

**The loop becomes two-phase.** On a delivered confirmation request it decodes its envelope and
runs §9's checks over every view it received — the eight per-view ones and the ninth §9 adds
across the tops together. It then takes its locks, and answers the
mediator. On a delivered verdict it either writes the views that passed and releases the locks,
or releases them and writes nothing.

**It answers only for views where it hosts a confirming party.** A view it witnesses as a plain
informee alone gets no response entry. §10 ignores a response from a participant hosting none of
that view's confirming parties, and warns on it, so answering for such a view would make the
mediator warn on every well-behaved participant.

**It locks for the views it would apply, and not for the ones it rejected.** The checks run
before the locks, so the participant already knows which views failed. Locking a contract
consumed only by a view it will discard would block a second request for nothing.

**Pending state and locks live in memory**, keyed by root hash. Delivery is live-only, so a
restart already loses everything in flight. Persisting pending state buys nothing until
durable catch-up exists, and §17 keeps that out of scope.

**Two in-flight requests can share a root hash, and the key then collides.** §6.6 makes the root
hash the transaction's identity, and it is content-addressed. A submitter that reuses its
submission seed on the same commands produces the same hash twice. **The apply loop rejects the
second request rather than overwriting the first**, under the duplicate reason code. Issue #54
holds the command id and the deduplication story that would give a submitter a better answer
than a rejection.

**A lock covers each contract the transaction consumes and this participant holds.** A second
request that would consume a locked contract is rejected at confirmation time, under its own
reason code. Locking is what makes the verdict mean something. Without it two conflicting
requests both confirm, and the conflict appears only after the mediator has approved one.

**The `Transaction` node in Neo4j gains the root hash.** `commit.rs:92` writes that node
today with an offset and a seed.

**`ApplyOutcome` loses one case and gains another.** A non-informee receives no envelope, so
`Skipped`'s "did not witness it" cause disappears. The undecodable-payload cause stays, and
`record_skipped`'s watermark bookkeeping stays with it. A transaction this participant applied
in part is neither applied whole nor skipped, so the outcome names that case and its event
reports how many views the participant discarded.

**`check_watermark` keeps its meaning, because §7.1 keeps delivering every sequence.** The
guard at `pipeline.rs:220` treats `seq > applied + 1` as a fatal gap. It is right to do so,
because delivery is live-only and a hole means this node missed a message it can never recover.
**Addressed envelopes would have ended that** if the sequencer had stopped delivering the
sequences a participant is not party to. A participant would then see sequence 10 and then
sequence 14, and the guard would stop the node on the first transaction it did not witness.

**So an empty delivery calls `record_skipped`.** The apply loop advances its watermark and
writes nothing, which is the bookkeeping `record_skipped` already does. §19's first point
records the decision and the metadata it costs.

**A participant that rejects a view discards it and applies the rest.** It writes one warning
per discarded view, naming that view's failed gate, then applies the views that passed. One
warning per transaction would hide how much of it went. **A descendant discarded by the fold
below names the gate it inherited**, which is its ancestor's, because no check ran against the
descendant on its own. This is Canton's rule: an approved
request may carry bogus views, and each participant filters out the bogus views it can see. So
a participant never writes what its own checks rejected, which is what §9 already claims.

**A discarded view takes its subviews with it, for six of the eight checks.** This is a
deliberate, bounded divergence from Canton, and §19's eleventh point carries the decision.

**Canton's rule is the one 3d aims at.** Canton descends into a failed view's subviews and keeps
the ones that pass. Its `ModelConformanceChecker.findValidSubtransactions` does this, and it
calls the result the valid subtransaction. So Canton keeps the maximal set of views that passed,
and a bogus parent costs it no valid child. **This was read in Canton's source on 2026-08-29**,
not inferred from the prose.

**3d implements a conservative approximation of it.** Checks 2, 3, 4, 5, 6 and 8 each answer for
a whole subtree, so `validate_envelope` runs each once per top view and folds one answer into
every view below it. A parent that fails one of them therefore discards its descendants too, and
this participant's store holds less than Canton's would.

**The approximation is sound and incomplete, in that order.** It never keeps a view this
participant's own checks rejected, so §18.1's local soundness holds and is in fact strengthened.
It loses only completeness: a child that would have passed alone is discarded with its parent.

**Asking the Canton question needs work 3d does not do.** "Did this subview pass check 3 on its
own" means re-running a subtree check with that subview as its own root, which is a different
run against a different core, not a filter over an answer already computed. Reporting one
subtree's failure per view instead would report one failure many times, which §19's eleventh
point refused for that reason.

**Check 7 is the carve-out, and Canton's sentence stays literally true of it.** Check 7 answers
per view and folds nothing, so a subview failing its own informee check leaves its descendants
untouched.

**What the divergence costs.** The two rules differ only where the mediator approved *and* this
participant discarded a parent whose children would have passed alone. §18.1's contrapositive
makes any discard an alarm rather than routine, and §18's first accept already concedes that an
honest participant's store can hold less than the approved transaction. An honest run folds
nothing, so global agreement is untouched.

**A confirming participant holding no valid view rejects instead.** Canton gives the reason in
one line: no participant will commit a subtransaction, so a rejection violates no transparency.
3d follows it, and the rejection is the ordinary confirmation rejection of §10.

**A participant that confirms nothing has nothing to reject with.** It discards what failed, it
applies what passed, and it warns. That is the whole of its recourse, and §18's first accept is
where it is named.

**A kept view can consume a contract a discarded view created.** 3d follows Canton and treats
that contract as an input this participant does not hold, so `check_consistency_tolerant`
(`consistency.rs:23`) passes it. **The apply path names every contract it tolerated this way, in
a warning of its own.** Silence here would hide the one case where that tolerance stops being a
partial-view convenience. §19's fifth point records the decision and the two candidates it
rejected.

**A rejection still costs the transaction its commit, wherever the rejecting party confirms.**
Filtering is what a plain informee does, and a plain informee casts no vote. A confirming party
rejects instead, and §10 turns one rejection into a reject verdict for everybody. **The two are
not alternatives.** A participant hosting both a confirming and a plain informee of one
transaction rejects for the first and filters for the second.

**A participant audits the verdict before acting on it, and the audit is partial.** §7.2 puts
the counted responses inside the verdict. **All three checks apply to an approve verdict, and
only the first applies to a reject.** No counted entry rejects while the verdict approves. Every
confirming party of every view **this participant holds** appears in the counted set, approving.
Its own answers are present and unchanged. **A verdict that fails a check that applies to it is a
reject**, under its own reason code, and the participant writes nothing.

**Scoping checks 2 and 3 to an approve verdict is not tidiness; without it they fire on every
honest reject.** §10 settles on the first rejection and stops reading, so a reject verdict's
`counted` is truncated by construction: views after the rejecting entry have no parties in it, and
this participant's own later answers are legitimately absent. Checks 2 and 3 would fail on both
counts, and `verdict_evidence` would become the reason code on ordinary rejections — burying the
dropped-response detector §18.4's fourth item depends on.

**It cannot check the fourth thing, and §19's fifteenth point is the accept.** Recomputing §10's
rule in full needs the confirming parties of *every* view. A recipient holds informee data only
for the views it is an informee of. Every other view reaches it as a hash — on an ancestor's
spine, or in `root_view_hashes` — and nothing reads a party out of a hash. So it cannot enumerate
the transaction's views, and it cannot tell whether the counted set is complete. **A fabricated
approve for a view this participant does not hold is undetectable here**, and §18's second accept
is written to that bound rather than the wider one it used to claim.

**The own-answer check is the one §18.4's fourth item rests on, and it is unaffected.** A response
that never reached the mediator, or reached it altered, shows up as a counted set that disagrees
with what this participant sent. **That detects a dropped or altered response**, which is more
than the arithmetic gives.

**A rejected batch's later entries are legitimately absent.** §10 settles on the first rejection
and stops reading, so entries after it in the same batch were never used and never counted. The
own-answer check must not read their absence as a dropped response.

**A request whose informee tree never reaches the mediator leaves these locks held.** No
aggregation starts, so neither §13's record-time deadline nor its wall-clock backstop exists to fire.
**This is §10's silent mediator reached by another route**, and §10's recovery — restart the
participant — is the only one that applies. §19's seventeenth point records why B2 builds no
second answer, and §20 carries the gap.

**A store failure during validation sends nothing at all.** `validate_envelope` propagates the
`StoreError` and discards the verdicts it had already computed for earlier top views. The
participant answers the mediator for no view of that request, and stops. §19's eighteenth point
carries the decision and the alternative it refuses.

**A failed write after an approve stops the apply loop.** The node is behind a transaction
the network committed, and live-only delivery gives it no way to catch up. Stopping matches
how the loop already treats a store error, and it shows a supervisor a dead node rather than
a quietly wrong one.

---

## 12. Where the interpreter lives

**3d puts re-interpretation on the apply path**, so a participant builds an interpreter per
delivered confirmation request. One interpreter serves every view in that request.

**Measured at `703c1ee`**, on the six committed fixtures, in the dev profile that `cargo run`
and `cargo test` both use:

| | compile all six |
|---|---|
| no cache | 1346 ms |
| wasmtime's compilation cache, cold | 1440 ms |
| wasmtime's compilation cache, warm, in a new process | 55 ms |
| the same, a third process | 55 ms |

The release profile compiles all six in 114 ms and 152 ms across two runs. The dev column is
the one that decides, because the demo runs `cargo run`.

**So 3d enables wasmtime's compilation cache and keeps 3c's ownership.**
`submission.rs:247` builds the interpreter inside `block_in_place` and drops it with no await
in between. That shape keeps the surrounding future `Send` while `InterpCtx` stays
`Rc`-based. The apply loop does the same. The cost falls from 1346 ms to 55 ms per delivered
request, and the submission service gets the same cut.

**This retires the interpreter thread the 2026-08-22 draft chose**, which 3c §6.1 asked 3d to
price against caching. The measurement answers it.

**It also avoids falsifying a written safety argument.** Sharing one interpreter across tasks
would need `Arc` in `InterpCtx`. The `unsafe impl Send for HostState` at `host.rs:39` rests
on the words "never moved to, shared with, or cloned across another OS thread". **3d amends
that argument once and no further.** PR #67 recorded the compilation cache's worker thread,
spawned by `Cache::new`, as the one exception: it runs on the compilation side and touches no
`HostState` or `InterpCtx`, so it does not bear on the claim.

**Two caveats the plan must handle.** The cache directory is shared across concurrently
running tests. Wasmtime builds its cache for concurrent access, and the plan verifies that
rather than assuming it. And the first run after a fixture rebuild pays the cold cost.

---

## 13. Configuration

**The synchronizer gains four settings.** The party-to-participant map, the deadline's
confirmation timeout (`--confirmation-timeout-ms`, 30 s by default as in Canton, in record time
since issue #86; it was a sequence offset before), the deadline's wall-clock backstop, and the
mediator's recipient identifier.

**Issue #95 adds three limits, on 2026-12-07.** `--max-live-requests` (10,000) bounds how many
aggregations the mediator runs at once, `--max-live-bytes` (256 MiB) the encoded trees they were
started from, summed, and `--max-tree-views` (1,000, a guest transaction's whole action budget)
the views one tree may declare. A tree past the view limit is `malformed_tree`; one past either
live limit is `mediator_overloaded` (§7.2). Each must be at least 1.

**The map's flag is `--party-map`, in both binaries.** §19's fourteenth point renames the
synchronizer's `--parties` to it. The participant's `--parties` already names the parties that
node hosts, so the old name served two concepts.

**The mediator's identifier is configuration and not a constant.** A submitter addresses the
informee tree to it and the mediator subscribes under it, so one misspelling between the two
sends every informee tree nowhere and every transaction to a timeout. §7.1 says why the
identifier cannot be derived from the party map.

**The map is one source of truth, expressed once.** Each participant also takes `--parties`
(`altcanton-participant/src/config.rs:53`), so a test fixture and the demo both derive the two
from one declaration rather than writing it twice.

**An earlier revision of this section said the synchronizer reports a mismatch at startup. It
could not, and B2 makes it able to.** The sentence was withdrawn because the two processes
exchanged no configuration: a participant subscribed by identifier, and
`SequencerHandle::subscribe` learned a name and nothing else. **B2 closes that gap, and the pilot
chose it on 2026-09-06.** §19's fourteenth point carries the design.

**The participant gains two settings and declares neither.** What it declares is `--parties`,
which it already had and which still names the parties it hosts. It takes `--party-map`, the same
party-to-participant map the synchronizer takes, and `--mediator`, the mediator's identifier, both
from its own configuration. It declares its hosted parties when it subscribes, and the synchronizer refuses a
subscription whose declared set does not match what its own map assigns that identifier.

**The map still travels by configuration and not on the wire**, so it is written twice and checked
once. That is deliberate: §19's fourteenth point records why a `Topology` call returning the map
was designed, reviewed, and refused.

---

## 14. The demo

**The demo stays at two participants and one synchronizer.** Addressed delivery is already
visible with alice and bob. A third participant would add a Neo4j container to a suite where
`altcanton-participant` already runs at one thread.

**Its narration gains a verdict per transaction**, so the byte-identical comparison that the
logging branch relied on ends here. That comparison was a property of an observability-only
change, and 3d changes behaviour.

**Its contract ids change**, because §6.4 changes id derivation. The demo records none of them,
so nothing in it needs editing. It does read a Neo4j database that outlives a run, and
`bootstrap()` never clears one. Run `just neo4j-layer3-stop` before the first demo run after that
change.

**The demo must run the mediator, and it does not today.** `examples/demo_layer3.rs` spawns its
own sequencer and never calls `mediator::run`; only `altcanton-sync/src/main.rs` does. B2 wires
the mediator and a `MediatorConfig` into the demo, or the narration above has no verdict to
report.

**The demo must also gain a party map, and without one every subscription is refused.**
`demo_layer3.rs` builds `SequencerHandle::spawn(1024)` and `SequencerService::new(handle)` with no
configuration at all, and its participants subscribe through `run::subscribe`, which sends an
identifier alone. §19's fourteenth point makes both of those a refusal on the first B2 run. The
demo declares alice and bob once and derives both nodes' `--party-map` and each participant's
`--parties` from that declaration, which is what §13 asks for.

**A spike measured that refusal on 2026-09-06.** Given the map, the demo starts, both nodes
subscribe, and all five transactions commit. Given a map that places alice on bob's node, the demo
exits 1 at subscribe and names the disagreement. So this paragraph states a measured behaviour
rather than a prediction.

**The fifth transaction changes its reason, and the narration states the old one.** The demo
archives one contract twice. Layer 1 rejects the replay at apply time today, and the line says so.
Under B2 the submitter's own check 4 rejects it at confirmation time, and the mediator broadcasts
a reject verdict. That sentence gets rewritten rather than kept.

**§15's second criterion is a test, not a demo step.** A conflicting pair needs two concurrent
requests, and the demo's five transactions run in sequence, so no lock is ever contended. §16
already lists it among the participant's tests.

---

## 15. Success criteria

1. The demo runs end to end, with a mediator verdict for each of its transactions.
2. A conflicting pair of transactions produces one commit and one reject, and **both
   participants agree on which**. That is the limitation 3b §6 recorded.
3. A participant receives no view outside the subtrees its parties are informees of, proved on
   the delivered envelopes. **The criterion is the subtree, not the single view**: §6.5 sends a
   maximal view with its subviews inside it, and §9 has a recipient re-interpret views it holds
   by divulgence alone. An earlier revision said "no view it is not an informee of", which
   contradicted both.
4. A tampered view fails its recipient's hash check.
5. A tampered core fails conformance.
6. A contract id that does not re-derive from its node seed is rejected.
7. A participant that never answers causes a timeout reject rather than a stall.
8. A nested action that no ancestor authorizes is rejected, and the participant that rejects
   it holds authority over that action. §1 item 4 promised this, and §18 gives the theorem
   behind it.
9. A participant that rejects a view does not write it, writes the views that passed, and
   warns. That is Canton's local filter, and §18's first accept names it.
10. Every group of the six-group suite is green, with counts stated at the commit measured.

---

## 16. Testing

**Decomposition and hashing.** The merge predicate over the informee-role map, including two
actions with equal informees and different confirmers. The core-and-subview split with its
anchors. A view hash that changes when the informee set changes, which pins §18's third
accept. A wrong subview anchor that a recipient detects. **A wrong core parent anchor that a
recipient detects**, which §6.3's eighth item adds and which checks 2, 3 and 6 all read.

**Domain separation between the field hashes.** A view whose core and input list serialize to
the same bytes, asserted to produce different field hashes, because §6.6 gives each field its
own separator. Without the separators a submitter could move bytes between fields and keep the
view hash, and this is the only test that would notice.

**Seeds and ids.** A node seed that does not derive from its parent's seed and position,
asserted rejected by check 2 where the participant holds the parent. The topmost seed of a
received subtree, asserted **not** to be rejected, because nothing can check it — the test that
would otherwise pass by rejecting everything. A contract id re-derived inside a view matches the
submitter's. A create
moved to a different position derives a different id.

**The sequencer.** A submitter that addresses the informee tree to a name the mediator does not
subscribe under, **asserted to stall rather than to reject**. An earlier revision asserted a
timeout reject, and §10 is why that was wrong: a mediator that never receives a tree starts no
aggregation, so neither the record-time deadline nor the wall-clock backstop exists to fire, and
nobody times out the mediator. The test pins the stall so that whoever closes it has to change
this line deliberately. §20 carries the gap. **The four delivery tests
below already exist**, added by PR #73 in `altcanton-sync/tests/sequencer_core.rs`: one sequence
per batch (`one_sequence_covers_a_whole_batch`), a recipient receives only its own envelopes
(`a_subscriber_receives_only_the_envelopes_addressed_to_it`), a subscriber that is party to
nothing in a sequence still receives that sequence with an empty envelope list
(`a_subscriber_addressed_nothing_still_receives_the_sequence`), and an empty recipient list
reaches every subscriber (`an_empty_recipient_list_reaches_every_subscriber`).

**The submitter's contract index.** A transaction exercising a contract this participant's store
holds, asserted to decompose. One exercising a contract the store does not hold, asserted to fail
before submitting, naming the contract. One whose exercise targets a contract the same transaction
creates, asserted to decompose without the store being read for that target. The three cover
§19's nineteenth point. The second one matters most. An index built by skipping a missing row
decomposes against a contract nobody holds.

**Declared parties.** A participant declaring a party the synchronizer's map assigns to another
participant, asserted refused at subscribe. One declaring a subset of its own mapped parties,
refused the same way, because a subset is the silent-witness failure §13 names. One declaring
exactly its mapped parties, asserted to subscribe. **One declaring them in another order, and one
naming the same party twice, both asserted to subscribe**, because the comparison is over sets and
`--parties` is a comma-split string that neither sorts nor deduplicates. **A node declaring no
parties, asserted to subscribe**, which is 3a's transport-only mode and which §19's fourteenth
point keeps on purpose. **A configuration whose mediator identifier also appears as a map value,
asserted refused at startup.** And the one that proves §13's gap closed: a node started with a
misspelled `--parties` fails at startup rather than reaching a timeout.

**No test asserts anything about the mediator's own subscription.** It subscribes on the actor
directly, so it never reaches the check, and §19's fourteenth point states that as a branch. An
assertion that it subscribes would exercise a path it does not take, and pin nothing.

**The accept in §19's fourteenth point gets a test that proves it is an accept.** A participant
whose configured map places another participant's party wrongly, asserted to subscribe clean and
to address that party's view to the wrong recipient. It pins the concession, and a reader who
later closes the gap turns it red on purpose.

**The watermark against addressed delivery.** A participant that receives empty deliveries for
a run of sequences keeps applying, and does not stop. Its watermark advances across them, so a
later real delivery is not read as a gap. This is the test that would have caught the defect
§11 records, and §19's first point is what makes it the right test. **It exists**, as
`empty_deliveries_do_not_read_as_a_gap` in `altcanton-participant/tests/apply_loop.rs`.

**Informees, and the conflict check.** A view whose declared informee set omits a party the
core implies, asserted rejected by check 7 at a confirming participant. A view whose declared
roles differ from the recomputed ones, asserted rejected the same way. **These are what §18's
third accept assumes somebody runs.** A second request consuming a contract locked by a first,
asserted rejected by check 8 under its own reason code, and not by check 4.

**Consistency at a recipient.** A view consuming a contract this participant holds and knows
archived, asserted rejected by check 4. A view consuming a contract this participant does not
hold, asserted to pass by tolerance, which is the vacuous case §9 names.

**Conformance.** A nested core re-interprets with no ancestor available. A core whose input
contract is absent from the recipient's store still re-interprets, because the view carries
it. A tampered core fails.

**Authorization and grounding.** The set identity of §18.3: each exercise's context equals its
own view's confirming parties. Since 2026-12-04 one function,
`altcanton_validation::projection::exercise_authority`, computes both an exercise's confirmers
and the context the interpreter gives its body, so the identity holds by construction rather
than by a test. A party ungrounded at the view it is asked to confirm, which check 6 rejects and
which §15 criterion 8 names.

**A positive case, and it is the one that catches an authorization check that is too strict.** A
valid nested action authorized by its parent's target signatory, who is no actor, asserted to be
**accepted**. Since 2026-12-04 it is `cross_package.rs`'s
`a_package_exercises_another_packages_choice`.
An ungrounded-party test alone cannot see the defect §18.6 found, because a check that rejects
everything passes it. A grounding test needs both polarities, and only the positive one pins
§9's quantifier.

**Canton's rule has its own four tests, each a case the cumulative check accepted** (§19, point
20). A submitter's authority does not reach a nested action. A grandparent's target signatory does
not authorize a grandchild. An unauthorized edge is rejected for a party this participant does not
host. A top below the root whose required authorizer is hosted here is rejected by the gap rule,
and the same top with its authorizer hosted elsewhere is the gap rule's control. Layer 1's
`authorization.rs` carries the first two as unit tests over whole transactions. Since
2026-12-04 the first three run at the interpreter and at conformance
(`authorization_as_it_goes.rs`, `confirm.rs`), and `tests/grounding.rs` keeps the gap rule's
two.

**A view that is not an ancestor must not ground a party.** The participant holds two
disjoint top views, and the party confirms only the first. Conformance rejects the second
(check 6 did until 2026-12-04), since each top re-runs on its own,
because each edge is judged against its own parent alone, and the first view is never the
second's parent. Under Canton's one-level rule no view other than an action's own parent is a
candidate to authorize it, sibling or ancestor. **That is the attack of reusing authority from
a sibling branch, and judging each edge against its own parent is what forecloses it.** A recipient holds sibling subtrees routinely, by §6.5,
so the case is ordinary rather than contrived.

**Identity and collision.** A tree whose declared `root_hash` does not match the hashes below
it, asserted rejected by §10's shape check. A second in-flight request carrying a root hash
already pending on this participant, asserted rejected and asserted not to disturb the first
request's pending state.

**The informee tree against the envelopes.** An informee tree declaring a smaller confirming
set than the matching view declares, asserted rejected by the mediator when it recomputes the
view hash. **This is the test for §18.2's unanimity**, and it fails without §6.6's field-wise
hash, so it is the one that proves the redesign did something.

**The spine as an inclusion proof.** A view whose hash is absent from its parent step's subview
hashes, asserted rejected by check 1. An ancestor step whose field hashes do not recompute to
the hash the step below expects, asserted rejected. An envelope holding two maximal views on
different branches, asserted to carry a spine each and to verify both.

**The verdict's evidence, and the three checks §11 keeps.** A verdict whose counted responses
omit this participant's own rejection, asserted detected and rejected, which is the
dropped-response case §18.4 names. A verdict that approves while a counted entry rejects, asserted
rejected. A verdict omitting a confirming party of a view **this participant holds**, asserted
rejected. A verdict that agrees with its evidence, asserted to apply. This is what §18's second
accept claims the `counted` field buys, and nothing else pins it.

**A rejected batch's later entries are absent, and that is not a dropped response.** This
participant sends [reject v1, approve v0]; §10 counts v1 alone and settles. The audit is asserted
to accept that verdict rather than to read v0's absence as tampering. Without this test the
own-answer check rejects every verdict it caused.

**The accept in §19's fifteenth point gets a test that proves it is an accept.** A verdict
fabricating an approve for a view this participant does not hold, asserted to pass the audit and
apply. It pins the concession rather than the guarantee, and a reader who later closes the gap
turns this test red on purpose.

**The mediator.** A tree whose parent hash does not commit to its children's hashes, asserted
rejected before the mediator waits for any response. That is §10's first check and it gates
every later one. A rejection whose free text carries a reason code from the closed set, asserted
not to change how the mediator aggregates, because §7.2 says the free text is never parsed and
it is attacker-influenced. Approve when every confirming party approves. Reject on the first
rejection. A sequence timeout. A clock timeout. Each of the three responses it must ignore,
each asserted to leave the verdict unchanged and to write its warning. A declared view with
no confirming party, rejected before any participant interprets it. A declared view whose
threshold is not the count of its confirming parties, rejected the same way. A declared view
naming a confirming party no participant hosts, rejected the same way, because the count alone
leaves a name the awaited set can never drop. A declared view naming one party twice in its
informee list, rejected the same way, because the count and the awaited set would otherwise
disagree. **Every arm of that check together, asserted to name no party in its detail**, since
the verdict broadcasts and a detail naming a party answers a topology question one probe at a
time — an arm's own test pins only that arm. A batch carrying one ignorable entry beside valid
ones, asserted to keep the valid ones and to warn once.

**The participant.** A second request touching a locked contract is rejected. A plain informee
that rejects a view discards it, applies the views that passed, and warns once per discarded
view. **A view failing check 7, asserted to keep its subviews**, which is Canton's valid
subtransaction and the one carve-out §11 keeps. **A view failing check 4, asserted to discard its
subviews with it**, which is §11's fold and §19's eleventh point. An earlier revision asserted the
first behaviour for a rejected view generally, which contradicted the fold for six of the eight
checks. A confirming participant holding no valid view at all, asserted to reject.
**A participant that confirms nothing and holds no valid view, asserted to warn and not to
reject**, because it has no vote to reject with. A participant that witnesses a view as a plain
informee alone, asserted to send no response entry for it, so the mediator writes no warning. A
contract locked only by a view this participant rejected, asserted to be free for a second
request. A failed write after an approve stops the loop, and the filter does not trigger it. A
kept view consuming a contract a discarded view created, asserted to apply and to name that
contract in a warning, which is §19's fifth point.

**Privacy, on the wire.** A test captures what the sequencer delivers to each participant and
asserts that a party's data appears in no envelope addressed elsewhere. **That is the
evidence that closes issue #74**, because the issue is about the wire and not the store. **The
observation seam exists.** `Sequencer::subscribe` hands back the delivery channel, and
`a_subscriber_receives_only_the_envelopes_addressed_to_it` already reads it. What is missing is
content worth measuring: nothing puts a view envelope on the wire until PR B addresses one, so
the submission service still broadcasts one envelope holding the whole transaction.

**Every assertion is proved able to fail before it is trusted**, and each must turn its own
assertion red rather than a neighbouring one. That discipline found the tenth review round's
bug on the logging branch, where a test had been arranged so the defect could not show.

**Every reason code in §7.2's table has a test above, and four rely on older ones.**
`root_authorization` is raised by §9's check 5, which calls `check_root_authorization`
(`partial.rs:14`) unchanged, and Layer 1 already tests that function. **`consistency`,
`payload` and `duplicate_contract` are likewise older gates** the logging work pinned. The
other twelve are new here and each is named above, `reassembly` included — a view whose core does
not reassemble, asserted to raise it rather than `conformance`, per §19's twelfth point. An
earlier revision counted eleven, which left the table's sixteenth row with no test while claiming
every row had one. A code with no test is a code nothing proves reachable.

**`just sabotage` is regenerated**, and no cell is edited by hand.

---

## 17. Non-goals

- **Encryption, signatures and keys.** §4 keeps them addable.
- **The topology ledger.** §5 keeps it addable.
- **Multiple synchronizers, reassignment and vector clocks.** A later layer, as 3b §11
  recorded. **§5A carries the rules that keep the Solana-ordered form of it addable.**
- **Durable catch-up.** Delivery stays live-only, so persisted pending state and lock
  recovery stay out with it.
- **Weighted confirmation thresholds.** Canton supports them and no configuration here
  supplies a weight.
- **A command id, deduplication or a retry story.** Issue #54 holds them.
- **The `leaf` and `path` rename.** Issue #50 holds it, still behind issue #30.
- **Validity proofs in place of votes.** A succinct proof of conformance would let a recipient
  verify rather than re-interpret, and the confirmation round would shrink to one verification
  per recipient. §9's `check_conformance` sibling is the seam it would use. Nobody has measured
  the proving cost here, and that cost decides.
- **The single-participant fast path.** A transaction whose confirming parties all sit on one
  participant needs no aggregation for safety, because no other participant can consume its
  contracts. It still needs ordering and conflict detection. 3d runs the full protocol for it.
- **The signed dissent message.** §11 discards a view a participant rejected, and the discard
  reaches a local warning event and nothing else. So **reporting is not built**: nothing tells
  the network that a submitter sent a view an honest participant threw away. A dissent that
  reached the network would, and §18's first accept says why safety does not wait for it.

**Issue #62 gets worse, and 3d does not fix it.** The mediator adds events inside the
synchronizer process, on the same path that already writes to stderr synchronously from
inside the ordering actor. The fix is a non-blocking writer, which trades dropped events for
the block and deserves its own decision.

---

## 18. Three accepts, and the theorem 3d owes

**A conceded gap needs a disposition.** These three get a named accept rather than silence.

**1. An honest participant's store can hold less than the approved transaction.** §11 discards
a view this participant rejected. So an approved transaction can be applied in part, and two
participants can hold different parts of one transaction. The accept is the pilot's, on
2026-08-29.

**The ledger is the valid views, not everything the mediator approved.** Canton states it that
way: an approved request may carry bogus views, and each participant filters out the bogus views
it can see. A discarded view was never part of the ledger, so discarding it is not divergence
from the ledger.

**This replaces the accept of 2026-08-24**, which let a plain informee write what its own checks
rejected. §9 already claimed that a participant writes nothing it has not checked, and the old
accept contradicted that claim. The old reason was right about the vote and wrong about the
write: a party with no authority has no vote, and it still has a store to protect.

**Nothing tells the network that a participant discarded a view.** The discard reaches a local
warning event and nothing else, so a misbehaving submitter is visible only to whoever reads that
node's log. §17 defers the signed dissent message and records that reporting is not built. **The
accept no longer depends on that reporting**, because the participant has already protected its
own store.

**2. Nothing authenticates a confirmation.** Any participant can confirm for any party,
because 3d ships no signatures and no topology ledger. §4 and §5 close this together, and
neither belongs to 3d. **The theorem below assumes what this accept concedes**, and §18.4
says so again.

**The verdict is partly auditable even so.** §7.2 puts the counted responses inside the verdict,
so a participant applies §11's three checks to them. **That detects a mediator that miscounts a
view this participant holds**, and it detects this participant's own answer being dropped or
altered. It detects neither a miscount confined to views this participant does not hold — §19's
fifteenth point is that accept — nor a participant answering for a party it does not host, which
is what this accept concedes. An earlier revision claimed the wider check, before §19's fifteenth
point measured what a recipient actually holds.

**3. A dishonest submitter can omit an informee, and detection has a condition.** Any
confirming participant recomputes a view's informees from its core and compares them against
the declared set, which §6.6 puts inside the view hash. So the omission is caught **if at
least one confirming participant of that view is honest.**

**That condition covers an omitted informee and not a false input contract.** A recipient
recomputes the informee set from the core and the view's input contracts. Nothing checks those
contracts against its own store. §9's layered store answers from the view's inputs first, and
on a hit it never consults the store. A submitter that declares false signatories for an input
contract therefore makes every recipient recompute the set it wants, honest ones included. §6.6
binds the declared inputs into the view hash, which stops the submitter telling two recipients
different stories. It does not make one story true.

**3d does not close that, and accept 2 already concedes more.** Nothing authenticates a
confirmation at all, so any participant can confirm for any party. This vector adds nothing to
that threat model, and it becomes real at the layer that adds §4's signatures and §5's topology
ledger. Issue #71 carries the two checks that would close it, and the pilot decides which.

**The first of the two landed on 2026-12-02**, with code identity's second part. A recipient that
holds an input contract now compares the declared copy with its own record and rejects a
difference under `input_contract` (§7.2). The condition narrows to recipients that hold none of
the inputs, which still recompute from the declared copy; carrying each input's creation seed is
the second check, and it is not built.

---

### 18.1 The theorem

3b §6 deferred global authorization soundness to here. Canton's local filter splits the claim
in two, and the first half needs no assumption at all.

> **Local soundness.** An honest participant's store holds only views that passed that
> participant's own §9 checks. §11's filter gives this directly, and it assumes nothing about
> any other participant.

> **Global agreement.** Let the mediator approve a transaction T, and assume every view of T
> has at least one confirming party whose participant follows the protocol. Then every view of
> T satisfies the four properties 3d validates: conformance, contract-id derivation,
> informee-set correctness, and authorization. So no honest participant discards any view of T,
> and every honest participant applies T whole.

**The second claim's contrapositive is the useful one.** A participant that discards a view has
evidence that the condition failed. Every confirming participant of that view answered
dishonestly, or the submitter reached none of them. **A discard is therefore an alarm rather
than routine**, which is why §11 warns on it.

**Two terms need pinning.** A participant *follows the protocol* when it runs §9's checks — the
eight per-view ones **and the ninth, across the tops together**, without which §9 says a recipient
approves a transaction that spends one contract twice — 
and rejects on a failure. It need not hold correct data and it need not stay online, because a
silent participant produces a timeout reject. The mediator *approves* when every confirming
party of every view has approved.

**Consistency runs on a different mechanism, and it deserves its own paragraph.** Conformance
and authorization are properties of one transaction. Consistency is a property of the ledger
over time, because a contract's activeness depends on every earlier commit. No participant
holds the ledger, so the confirmation round cannot establish consistency the way it establishes
the other two.

**Consistency decomposes per contract rather than per view.** A contract's signatories witness
every action on it, which is the projection rule `walk_indexed` implements. So for each
contract some participant holds that contract's whole history, and global consistency is the
conjunction of the per-contract checks those participants run.

**Signatories, and not stakeholders.** §3 records the informee rule: a fetch names the target's
signatories and actors, and a non-consuming exercise names the signatories, the actors and the
choice observers. Neither names the target's observers. So an observer misses a fetch and a
non-consuming exercise on its own contract, and only the signatories see the complete history.

**The signatories are what make those checks decisive**, and §6.2 says why. A signatory holds
the contract and confirms, so its rejection ends the transaction. An observer holds the
contract and only filters, by §11, so it protects its own store and nobody else's. A
non-stakeholder actor confirms and holds nothing, so its consistency check passes by tolerance
and settles nothing. **Each contract's conjunct therefore rests on that contract's
signatories.** §6.2 puts every signatory among the confirming parties of every action on the
contract: a create names them, and an exercise or fetch names the target's.

**That is why `check_consistency_tolerant` is sound.** Tolerating a contract this participant
does not hold is safe, because the contract's signatories do hold it and confirm the same
action. For every other role the tolerance is a partial-view convenience, and §19's fifth point
covers the one case where it would otherwise hide something.

**Two further ingredients finish it.** The sequencer's total order makes every signatory
resolve a conflict the same way. §11's locks cover the window between a request and its verdict,
where the order alone does not decide. Live-only delivery adds the assumption that a signatory's
store is current, and §11's stop-on-gap rule preserves it.

### 18.2 The three properties the argument stands on

**The rest of §18 argues the global claim.** Local soundness needs no argument beyond §11's
filter, so the three properties below carry the second claim alone.

1. **Coverage.** Every view has at least one confirming party. §6.2 gives it, because every
   create has signatories and every exercise and fetch has a target with signatories. §10
   rejects a declared tree that breaks this.
2. **Binding.** A view hash covers the core, the inputs, the informees, the threshold, the
   anchors and the subview hashes, by §6.6. The tree is therefore a Merkle tree over content.
   A submitter cannot show two participants different content under one root hash, and it
   cannot graft a subview onto a different parent.
3. **Unanimity.** A view approves only when every confirming party approves, by §6.2 and §10.
   One honest rejection is therefore fatal. **The confirming set the mediator aggregates over
   is the one the recipients see**, because §6.6 hashes the informee data as its own field and
   §10 recomputes each view hash from it. Without that, unanimity would be a property of the
   submitter's declaration rather than of the transaction.

**Coverage says a participant checks every view. Binding says those views belong to one
transaction. Unanimity says one honest check decides.**

### 18.3 Conformance, and then authorization

**Conformance follows at once.** Re-interpreting a core is a pure function of the target, the
actors and the argument, per §9. Each view's confirmers re-interpret their own core, and
coverage leaves no view unchecked. Contract-id derivation and the informee recomputation
follow the same way, because §9 gives each of them to the same participants.

**Authorization needs one further step, and since 2026-11-30 it is a short one.** `authorize`
(`authorization.rs`) gives an exercise's consequences the context `sigs(target) ∪ actors` of
that exercise alone, by Canton's rule. So whether an action is authorized depends on the action
and its parent, and on nothing above the parent.

**Each edge is checked by every holder of its parent.** Take an exercise `e` and a consequence
`v`. Any participant holding `view(e)` holds `view(v)` as well, by §6.5, so it holds the edge,
and conformance judges it (check 6's internal half did until 2026-12-04). Coverage puts an honest confirmer on `view(e)`, and
unanimity makes its rejection fatal. **A root action** has no parent, and check 5 judges it
against the submitters at every root view's confirmers.

**Check 5 is the base case only for an honest submitter** (issue #92, settled 2026-12-06). A
recipient takes a top to be a root when its spine is empty, and the spine is the submitter's.
A submitter can invent an ancestor step above a real root view: it chooses the step's field
hashes (the informees hash must recompute, at the mediator, from a list the mediator accepts,
such as the submitter's own party; the other three are free), its subview hashes name the real
view, and the root view hashes and the root hash are recomputed from it. Check 1 then passes, because every value it compares is the
submitter's, and no recipient runs check 5 on the real view. **No hash closes this.** A flag
in the view hash marking it a root would be the submitter's too, and it would mark the view
"not a root". Every recipient and the mediator see one consistent tree, and the lie concerns
a part no honest participant holds. **The gap rule carries the induction instead.** A party
`q` the real root's action needs is not a submitter, or check 5 would not matter. `q`'s
participant receives the view as a top below the root and rejects it under the gap rule, and
`q` confirms the view, so every honest confirming host of `q` rejects, and `q` settles as
rejecting unless `t` of its hosts approve, which is the trust `q` already places in its hosts
(piece 6: checks 5 and 6 are overrulable by an approving verdict). **One defence is lost, and
a real parent loses it too.** At an honest root, check 5 also fires at a co-confirmer that is
not a required authorizer, so that co-confirmer could block even when every host of `q` is
compromised. Below a parent, fabricated or real, it does not. **The fabrication gains the submitter
nothing a real parent would not.** A contract of its own whose choice performs the same action
yields the same tree, with the action's authority drawn from the submitter's own parties. Canton stands
in the same place: `TransactionViewTree.isTopLevel` reads the view's position from the tree
the submitter built, and `AuthorizationValidator` covers a view that is not top-level with
`checkAuthorizersAreNotHosted` alone (canton main at 3694e3f, read 2026-12-06).
`confirm.rs`'s `a_fabricated_parent_switches_check_five_off_and_check_six_rejects_at_the_authorizers_host`
pins both halves.

**The gap rule adds a second checker for the parties an edge needs.** Take a party `q` that
must authorize `v`. If `q` is in `e`'s context, then `q` confirms `view(e)` by the identity of
§18.6, so `q`'s participant holds the edge and judges it. If `q` is not, `q`'s participant either
holds `view(e)` anyway and rejects the edge, or receives `view(v)` as a top and rejects it under
the gap rule. **Either way an honest participant hosting a required authorizer rejects an
unauthorized action**, whoever else confirms.

**Before 2026-11-30 the scope was cumulative**, the step was an identity between the scope and
the union of every ancestor view's confirming parties, and check 6 searched a participant's held
ancestors for a witness. Canton has no such scope. §19's twentieth point records the change.

### 18.4 Five things a reviewer should know before attacking it

1. **The global claim's condition is sufficient and it is not tight.** A root view's confirming parties
   receive the whole transaction, by §6.5, so one honest root confirmer covers every view
   below it. The per-view form is the right one to state, because a transaction may carry
   several roots and an attacker chooses which participants to corrupt.
2. **Different participants discharge different properties.** A view's conformance, contract
   ids and informee set fall to that view's own confirmers. An action's authorization falls to
   every holder of its parent, and to each party the action requires, through the gap rule. **A view's own confirmers
   are not its only checker.** An ancestor view's confirmers receive that subview as well, by
   §6.5, so they recompute its declared informee and confirming sets too. That second checker
   is what saves accept 3 when a nested view's declared confirmers are all dishonest.
3. **Accepts 2 and 3 join here.** The global claim assumes a confirming party's own participant
   answers for it, and accept 2 concedes that nothing checks that assumption. So 3d holds the
   structural half of that claim and not the authentication half. §4 and §5 carry the rest.
   **Local soundness is untouched by this**, because it assumes nothing about who answers.
4. **The sequencer is trusted, and 3a is where that was decided.** The theorem assumes every
   response reaches the mediator in order. A sequencer that dropped one honest rejection would
   break unanimity without breaking coverage. **§11's own-response check catches exactly that
   case**, because the dropping is visible to the participant whose response went missing. It
   catches it after the verdict rather than before, so it bounds the damage to what that
   participant writes and does not prevent a wrong global verdict.
5. **Three parts deserve the attack first.** They are the set identity in §18.3, check 6's use
   of the spine in §9, and §10's rejection of a view that nobody must answer for. Each one
   removes the global claim's coverage if it is wrong.

### 18.5 The same argument in graph terms, as eight obligations and one hypothesis

**§18.1 to §18.4 argue in prose. This subsection states the same argument as obligations about
graphs**, so a reviewer attacks one numbered item rather than a paragraph.

**An obligation here is a proof obligation, in the sense program verification uses.** It is a
claim that the theorem needs, that nobody has proved yet, and that somebody can prove or refute
on its own. Proving one discharges it, and the theorem holds once every one is discharged.
Different obligations discharge in different currencies: a proof, a test, a citation, or a
construction.

**Item 5 below is not an obligation, and it is marked.** It is the theorem's hypothesis, and no
proof can reach it. §18's second accept says why.

**Two graphs carry the three criteria, and they are not the same graph.** The transaction is a
forest `T = (V, E)`, where a node is an action and an edge is a consequence. Conformance and
authorization live on `T`. The ledger is a directed acyclic graph `G`, where a vertex is a
transaction and an edge is causal order. **Consistency lives on `G` alone.** Canton calls `G` a
causality graph.

**The view tree is a quotient of the transaction tree.** §6.1 folds a child into its parent's
core, so a core is a connected block of `T`. The blocks partition `V` into connected subtrees,
and contracting them gives the view tree `W = T / ~`. A quotient of a tree by connected blocks
is again a tree, which is why `W` is one.

**A participant holds complete subtrees, never an arbitrary set of views.** For a participant
`p`, write `Vis(p)` for the views it receives. §6.5 makes `Vis(p)` descendant-closed: if `p`
sees a view, it sees every view below that one. Everything below depends on this.

**All three criteria share one proof shape.** Let `φ` be the property, `W` the structure, and
`Vis(p)` the substructures.

- **Coverage.** Every element `φ` quantifies over lies in some `Vis(p)` with `p` honest.
- **Locality.** `φ` restricted to `Vis(p)` is decidable from `Vis(p)` alone.
- **Binding.** Every `Vis(p)` is a substructure of one `W`.
- **Veto.** The aggregation accepts only when every checker accepts.

Together these give `⋀ φ|Vis(p) ⟹ φ|W`. §18.2 names coverage, binding and unanimity. **It does
not name locality, and locality is the premise that fails.** It fails differently for each
criterion, and each needs its own repair.

**Conformance gets locality for free.** `conf(w)` is decidable from `w` alone, so the obligation
reduces to covering `W`'s vertices with the honest participants' visibility sets.

**Authorization is local under Canton's rule.** Since 2026-11-30, `authorize`
(`authorization.rs`) gives a consequence `v` of an exercise `e` the context
`C(e) = sigs(target(e)) ∪ actors(e)` and nothing else, and a root action the submitters. So
`R(v) ⊆ C(parent(v))` is decidable from the edge `(parent(v), v)` alone. `Vis` is
descendant-closed, so a participant holding `view(parent(v))` holds the edge, and locality holds
for every edge whose parent the participant holds.

**The one edge a participant cannot hold is the one above its top**, and the gap rule covers it
for the parties that participant hosts. If `q ∈ C(e)` then `q` is a confirming party of
`view(e)`, by obligation 3, so `q`'s participant holds `view(e)` and the edge with it. A
participant that hosts `q` and holds `view(v)` only as a top therefore knows `q ∉ C(e)`.

**Before 2026-11-30 the scope was cumulative**, `scope(v)` depended on `v`'s whole ancestor path,
and locality failed. The set identity restored it by turning `R(v) ⊆ scope(v)` into a search for
a witness among the held ancestors. Under the one-level rule no search is needed.

**Consistency runs on `G`, and it decomposes per contract.** For a contract `c`, let `A(c)` be
the actions touching `c`. Consistency demands that `G` order `A(c)` linearly, and that the
order match `create`, then any number of fetches and non-consuming exercises, then at most one
consuming exercise. Global consistency is a conjunction indexed by contracts rather than by
views.

**Its covering obligation is about signatories, and it fails for observers.** For each `c`,
`A(c)` must lie inside `proj_P(G)` for some signatory `P` of `c`. §18.1 records why an observer
does not qualify. A second obligation makes the local orders compatible: they must extend to one
linear order, which the sequencer supplies.

**Binding is a statement about an authenticated tree.** `W` carries the labelling
`λ(w) = H(content(w), λ(children(w)))` of §6.6. A participant holds a subtree and the spine,
which is the root-to-subtree path of labels. The obligation is that `λ` separates distinct
subtrees, so the spine certifies where a subtree sits in `W`. **This is the one part with
existing machine-checked work**, in the Isabelle/HOL formalization of authenticated data
structures that §20 cites.

**Coverage's premise is not a graph fact.** "`p` is an honest checker of view `w`" assumes `p`
answers only for parties it hosts, and §18's second accept concedes that nothing enforces that.
So an adversary attacks coverage from outside the graph, by making a dishonest participant count
as a checker. No argument in this subsection reaches that, and §4 and §5 are what would.

**The eight obligations, and the hypothesis they rest on.** The numbering runs to nine, because
the hypothesis keeps its place in the argument rather than moving out of it.

1. `W = T / ~` is a tree, because each core is a connected block of `T`.
2. `Vis(p)` is descendant-closed.
3. `C(view(e))` equals the context `e` gives its consequences, for every exercise `e`.
4. For every edge `(e, v)` of `T`, the edge lies in `Vis` of every participant holding
   `view(e)`, and a required party of `v` that is in `e`'s context has its participant among
   them. Follows from 2 and 3. **The parent relation here is on `T` and not on `W`**, so a parent
   folded into the same core is a parent like any other. §9's check 6 says the same.
5. **Hypothesis, not an obligation.** The visibility sets of the honest participants cover `W`'s
   vertices. No proof reaches this, because "honest" is not a graph property, and §18's second
   accept concedes that nothing enforces which participant answers for which party. A reader
   who goes looking for a proof of item 5 is looking for something that cannot exist.
6. Consistency on `G` decomposes into the per-contract conditions on each `A(c)`.
7. `A(c)` lies inside `proj_P(G)` for some signatory `P` of `c`.
8. The local orders extend to one linear order.
9. `λ` separates distinct subtrees, and each ancestor's preimage reaches the party that must
   recompute it. §6.6's field-wise form is what gives the second half; a single opaque hash per
   view would give only the first.

**Items 3, 4 and 7 are the ones §18 argues in prose today.** §16 tests item 3 directly, and it
is the weakest of the eight: a two-line set equality that changes meaning if anybody edits §6.2
or `authorize`'s `child_scope` in `authorization.rs`.

### 18.6 Obligation 3, discharged

**Obligation 3 is the only one of the eight with a proof.** It is also the one check 6's gap
rule consumes, so it is written out here. Since 2026-11-30 the internal judgement of an edge needs
no identity at all, because each edge is judged from its parent directly, by conformance since
2026-12-04.

**Claim.** For every exercise `e`, `C(view(e))` equals the context `e` gives its consequences.

**The definitions.** `authorization.rs` gives `increment(e) = sigs(target(e)) ∪ actors(e)`, and
since 2026-11-30 that increment is the whole context, not an increment on the parent's.
§6.2 gives `conf(a)` per action — a create's signatories, and for an exercise or a fetch the
target's signatories together with the actors — and defines a view's confirming parties as
`C(w) = ⋃ { conf(a) : a ∈ core(w) }`.

**The union is what needs an argument.** §6.1 folds children into a parent's core, so `core(w)`
is not `{e}` in general. Without a further hypothesis `C(view(e))` is only a superset of
`increment(e)`, and the claim fails.

**Lemma A. A fold preserves the confirming set.** §6.1's predicate compares a map from party to
role, where a role is confirming or plain. For one action `a` that map sends `conf(a)` to
confirming and the rest of `a`'s informees to plain. It is well formed because `conf(a) ⊆ I(a)`,
which §3's informee rule gives for all three action kinds. If `a` folds into the core holding
`b` then their maps are equal, so the preimages of "confirming" are equal, so `conf(a) =
conf(b)`.

**§6.1 states this as the predicate's purpose.** Folding actions with different confirmers
"would give one core two answers about its confirmers." **The predicate exists to make Lemma A
true**, which is why the claim holds at all.

**Lemma B. Every action in a core shares one confirming set.** The fold is transitive, by §6.1.
Induct along the fold chain from Lemma A.

**Proof of the claim.** `C(view(e))` is the union of `conf(a)` over `core(view(e))`, by §6.2.
Lemma B collapses that union to `conf(e)`. §6.2's table gives `conf(e) = sigs(target(e)) ∪
actors(e)`, which is `increment(e)`.

**One side condition, and §6.6 discharges it.** The identity is definitional, so at runtime both
sides must resolve `sigs(target(e))` from the same data. A submitter reads its store and a
recipient reads the view's input contracts, per §9. §6.6 puts those inputs inside the view hash,
which is what forces the two readings to agree. Without that the identity still holds and the
two computed sets still differ.

**What proving it found.** Check 6 was stated over confirming parties rather than required
authorizers, and its ancestor relation ran on `W` rather than on `T`. §9 now carries both
corrections. **The lemma was true and its consumer was wrong**, which is a distinction the
obligation's name is what made expressible.

---

**The spec states the argument; the plan must defend it.** Writing it down is not the same as
proving it, and a reviewer should attack it rather than accept it.

---

## 19. Decisions

**Five points here were open on 2026-08-24 and the pilot closed all five on 2026-08-29. The
sixth was found while planning branch three, and the pilot closed it on 2026-08-30.** Each one
records the option taken, the options refused, and what the choice costs. Nothing in this
section still blocks implementation.

1. **The watermark takes option (a): the sequencer delivers every sequence to every
   subscriber**, carrying an empty envelope list where nothing is addressed to that subscriber.
   §7.1 states the fan-out and §11 states the guard.

   **Refused: a per-subscriber consecutive counter beside the global sequence.** That is
   Canton's design, and read on its own it is the better one. It protects the global
   transaction count, which option (a) publishes.

   **§5A is what reversed it.** A chain-ordered phase publishes that count regardless, because
   a public chain publishes what it orders. A per-member counter would also need per-member
   state in the on-chain program, which puts recipient metadata on the chain. So the privacy
   the counter buys does not survive the phase the pilot intends, and its cost does.

   **The cost is a metadata leak, and §7.1 names it.** Every subscriber learns how many
   transactions the network carries. No party's data travels in an empty delivery, so §16's
   privacy test still closes issue #74.

2. **The seed tree ships ahead of 3d, in its own pull request.** It changes `altcanton-model`
   and `altcanton-execution`, which are Layer 1 and Layer 2 surfaces, and it moves every derived
   contract id with the demo's recorded hashes behind them.

   **The reason is that id churn must not look like protocol churn.** Inside a Layer 3 protocol
   branch, every moved hash would have to be read twice: once to see that it moved, and again to
   see that nothing else did. On its own the change is independently reviewable and it gives 3d
   a stable base, which §6.4 already observed.

3. **3d ships as four branches, not the three this point first named.** The order was
   conformance and the new one-core entry point (#67); then the mediator and the verdict (#70);
   then views on the wire. **The third split in two.** PR #73 took the sequencer's addressed
   envelopes and the confirmation codec, and changed no participant decision. The remaining
   branch — PR B — carries the submitter, the recipient's pipeline, the mediator in the
   synchronizer, and the two-phase apply path.

   **The reason is that this repository has no CI, so every quality claim rests on a local run
   somebody reads.** A single branch carrying the view tree, the mediator, addressed delivery
   and a Layer 1 id change would be unreviewable at that standard. The logging work took twelve
   review rounds and PR #43 took nine, both on far smaller diffs.

   **Issue #74 closes on the last branch and not before**, because privacy on the wire needs a
   view envelope actually sent, which is PR B's first item, and the measurement in §16, which is
   its tenth.

4. **3d precedes issue #30 and issue #50.** The queue that put #50 behind #30 and 3d behind
   both was `HANDOVER.md`'s, and that file is rewritten per piece of work. 3d touches no fixture, so nothing in that queue is a real dependency. The seed tree
   changes `derive_contract_id` rather than `altcanton-contract`, so no guest recompiles and no
   fixture moves.

5. **A kept view consuming a contract a discarded view created takes option (c): follow Canton,
   and warn.** The participant treats the contract as an input it does not hold, so
   `check_consistency_tolerant` (`consistency.rs:23`) passes it. The apply path then names every
   contract it tolerated that way, in a warning of its own. §11 states the behaviour.

   **Refused (a), follow Canton silently.** It matches Canton's behaviour and hides the one case
   where tolerance stops being a partial-view convenience and starts covering a real hole.

   **Refused (b), close the filter over dependencies.** It keeps a participant's store
   self-contained, and it discards more than Canton does. §11's filter was wrong in exactly this
   direction once already — an error, not the deliberate approximation §11 now records, which is
   bounded, argued sound, and reversible — and a second divergence from Canton needs a stronger
   reason than tidiness.

   **What the accepted option costs.** A participant's store can hold an exercise without its
   create, and the same absence strands every later transaction touching that contract. The
   warning makes that visible and does not repair it. **Durable catch-up is what would repair
   it**, and §17 keeps that out of scope.

   **The reason for (c) over (a) is this repository's own rule.** A conceded gap needs a
   disposition, and a silent tolerance is a gap with none.

6. **`FullView` carries no `view_hash`.** §7.2 gave it one until 2026-08-30. The model's `View`
   has no such field, because §6.6 computes a view hash from content, and §9's check 1 recomputes
   every view hash it receives. So a decode had nowhere to put the declared value and no reader
   ever compared it.

   **Refused: keep the field and ignore it on decode.** It matches the message shape §7.2 carried
   through fifteen review rounds, and it costs one edit less.

   **A field nothing reads is a field that can lie.** A later reader finds `view_hash` on the wire
   and reasonably assumes something checks it. That assumption is how a check gets skipped: the
   next person to add a fast path reaches for the declared hash rather than recomputing. The
   design's own policy says a conceded gap needs a disposition, and "the field travels and nobody
   looks at it" is a gap with none.

   **The contrast is `InformeeView.view_hash`, and it stays.** The mediator recomputes that one
   from the six fields beside it and rejects a tree where the two disagree. §10 names the check
   and §18.2's unanimity rests on it. The two fields have the same name and opposite standing,
   which is why the removal names both.

   **What it costs.** `FullView`'s five remaining fields renumber, from 2..6 down to 1..5. No code
   exists for the message yet, so nothing on the wire moves.

7. **PR B ships as two pull requests, and the pilot chose this on 2026-09-04.** B1 wires the
   recipient's eight checks and runs the mediator inside the synchronizer, and changes nothing on
   the wire. B2 flips the protocol: the submitter sends view envelopes, the apply path goes
   two-phase, the demo narrates verdicts, and §16's privacy test measures the result.

   **The flip stays atomic, and that is the reason.** Issue #74 may not close without the
   measurement that backs it, so the PR that stops the broadcast is the PR that proves it stopped.
   Splitting those two apart would leave #74 closable on an assertion.

   **Refused: three PRs, with the mediator as its own.** The mediator has no caller until the
   wire flips, so that middle PR ships code nothing runs, and a reviewer cannot exercise it.

8. **A store failure stops the node, wherever it happens, and raises no reason code.** The pilot
   chose this on 2026-09-04. A broken store is not a reason to reject a transaction: nothing
   conflicted, and the participant cannot do its job. §11 already stops the apply loop on a failed
   write after an approve, and this is the same fault at an earlier point.

   **So §7.2's table stays closed as it is**, and it stays about the transaction rather than about
   the node. `check_view_conflict`'s signature changes: a `StoreError` propagates rather than
   becoming a `ViewRejection`, and `locks.rs:91`'s comment about borrowing `conflict` goes with it.

   **The rule reaches every check that reads a store, not check 8 alone.** PR B1 gave checks 6, 7
   and 8 the `Result<Result<(), Rejection>, StoreError>` shape, and issue #78 closed the rest:
   check 4, the envelope-wide consistency check, and Layer 1's `check_consistency`,
   `check_consistency_tolerant`, `check_authorization` and `validate`. **Check 4 is the one that
   mattered**, because §9 runs it first and it reads the raw store, so a store broken from the
   first lookup used to answer `consistency` for every view. Check 5 reads no store and does not
   change.

   **Refused: a `store_error` row.** It puts a local fault on the wire, where the mediator would
   aggregate it and a submitter would read it. Refused too: accepting the imprecision, because a
   verdict that misnames its cause sends an operator looking for a competing request that never
   existed.

9. **The apply path converts to `ReasonCode`.** The pilot chose this on 2026-09-04.
   `pipeline.rs`'s four free string literals and `ApplyOutcome::Rejected`'s `String` become the
   closed set, so an operator reads one vocabulary across the local log and the wire, and §7.2's
   rule that a code is added in one place becomes true rather than aspirational.

   **B1 carries it**, and its Task 2 is the whole change. The reason is not that B1 wires the
   checks there: the recipient's pipeline lives in `altcanton-participant`, for the dependency
   reason the B1 plan gives. B1 touches `altcanton-view` because `ApplyOutcome::Rejected` is
   the type Task 3's callers read.

10. **The root hash goes on `pipeline.rs`'s `Transaction` node alone.** The pilot chose this on
    2026-09-04. `commit.rs:92` serves `altcanton-ledger`'s `validate_and_commit`, which runs no
    confirmation and has no root hash to write.

    **This leaves two `Transaction` node shapes in the schema, and that is deliberate.** The
    participant's node carries a root hash; Layer 1 and 2's does not. Adding a nullable field to
    the older path would put a field there that nothing can ever fill. `docs/demo-cypher.md`
    records the schema, so it changes with B2.

11. **A recipient answers per view, and not per top view.** The pilot chose this on 2026-09-04,
    after a plan-verification round found that the two sides disagreed. `informee_tree`
    (`informee.rs:41`) makes every view appear, subviews included, and `Aggregator::start` builds
    its awaited set from that list. A recipient answering per top view would leave every subview
    hash unanswered, and every transaction carrying a subview would settle as a `timeout` naming
    the recipient's silence rather than anything about the transaction.

    **So B1's `validate_envelope` walks the view tree** and returns one verdict per view, in
    `informee_tree`'s order, so the two lists agree by construction. **Check 7 runs per view**,
    because `check_view_informees` does not recurse and a subview's declared informee set would
    otherwise never be recomputed — which §18's third accept rests on. The checks that already
    cover a whole subtree — 2, 3, 4, 5, 6 and 8 — run once and fold their answer into every view
    below, because running them per view would report one failure many times.

    **The fold is what makes §11 a conservative approximation of Canton's rule, and issue #80 is
    where that was settled.** §11 read from Canton, whose `findValidSubtransactions` keeps a
    failed view's passing children. The fold discards them instead. The two sections contradicted
    each other until 2026-09-05, and §11 now carries the divergence, its soundness argument, and
    check 7's carve-out.

    **The verdict list is the only per-view data an apply path has.** `validate_envelope` returns
    one `ViewVerdict` per view and nothing re-derives a per-view answer, so an apply path written
    from Canton's rule would have to re-run the subtree checks with each subview as its own root.
    That is a different run against a different core, not a filter, and it is what closing the gap
    would cost.

    **Refused: narrowing the informee tree to top views.** It would change §6 and §10 rather than
    the recipient, and it gives up the per-view verdicts §11 reads. Those verdicts keep a failed
    view's passing *siblings*, which survive the fold because it writes only within one top view;
    a failed view's own descendants do not survive it.

12. **`reassembly` joins §7.2's closed set.** The pilot chose this on 2026-09-04. §7.2's table
    carries the row and the reason. `grounding.rs`'s `check_view` changes from `conformance` to it, so one
    condition has one code wherever it is raised.

13. **The mediator's loop calls `on_clock` on a timer.** The pilot chose this on 2026-09-04.
    §13's wall-clock backstop exists for a network with no further traffic, and a loop that wakes
    only on `inbox.recv()` never reaches it — `deadline_backstop_ms` would be a setting nothing
    reads. The loop selects over the inbox and an interval derived from the backstop, and a test
    with a low backstop proves the timeout fires with no traffic at all.

    **`altcanton-sync` gains its first clock.** The crate names no `SystemTime`, `Instant` or
    `tokio::time` today, and `Aggregator` takes `now` and `backstop` as opaque `u64`s it only adds
    and compares. One `now_ms()` in `mediator.rs` feeds both `Aggregator::start` and the tick, so
    `deadline_at` and the timer cannot come from two different clocks.

14. **The participant declares its parties when it subscribes, and reads the party map from its
    own configuration. The pilot chose this on 2026-09-06.** §8's fourth step has the submitter
    build one envelope per recipient participant, and nothing gave the participant a
    party-to-participant map. `ParticipantConfig` carried its own hosted parties alone, and §13
    assigned the map to the synchronizer. The two sections contradicted each other, and the
    submitter could not address a single envelope.

    **Two halves, deliberately separated.** The participant takes the same map the synchronizer
    takes, plus the mediator's identifier, from its own configuration. Separately,
    `SubscribeRequest` gains `repeated string parties`, and the synchronizer refuses a
    subscription whose declaration disagrees with its own map. The map is therefore written twice
    and checked once, which beats writing it once and checking nothing.

    **The comparison is over sets.** `--parties` is a comma-split string that neither sorts nor
    deduplicates, while `Topology` holds a `BTreeMap`, so a list comparison would refuse a
    correctly configured node that wrote its parties in another order. The check refuses a
    declared set that differs from the assigned set, and a subset of it.

    **A node that declares no parties is admitted, and that is deliberate.** `--parties` is
    optional and defaults to empty, which is what keeps 3a's transport-only mode available
    (`altcanton-participant/src/config.rs`). **Refusing an identifier the map does not know was
    designed and dropped on 2026-09-06**: §17 ships no signatures and no authentication, so
    nothing stops a stranger subscribing under a *known* identifier instead, and impersonating a
    real participant is the worse of the two. An arm that refuses only the honest stranger is
    access control in appearance alone.

    **Accepted: only the declaring participant's own row is checked. The pilot took this on
    2026-09-06.** Subscribe compares the parties assigned to that subscriber. **Addressing reads
    every other row**, so a participant whose configured map places bob wrongly still subscribes
    clean and still misroutes bob's views — and for a *plain* informee §10 checks nothing either.
    **Neither mechanism closes this.** A `Topology` RPC makes every participant's map agree by
    making it one map, at the price of trusting the synchronizer for addressing; configuration
    removes that trust and guarantees no agreement. The accept takes the second, because a wrong
    row is an operator error that one declaration in a fixture prevents, while the trust would be
    structural and permanent. §20 carries it, and the topology ledger is what closes it.

    **The mediator's identifier must appear in no map value, and a startup check enforces it.**
    §7.1 calls the identifier reserved and nothing reserved it. A participant whose identifier
    collides with it passes this check on its own row and then receives every informee tree.

    **The mediator is exempt, and the exemption is a branch rather than a test.** It subscribes on
    the actor directly (`altcanton-sync/src/main.rs`), not through `SequencerService` where this
    check lives, so no assertion about it can exercise the checked path. An earlier revision
    claimed the mediator needed no exemption because the map assigns it no parties. That was true
    and irrelevant: the check it would have passed is one it never reaches.

    **`Topology` needs a reverse accessor.** It exposes `hosts(party, seq)` alone, and this check
    reads the parties assigned to a participant. That is a new method on an existing type.

    **§5's rules hold the same way they already hold for the synchronizer.** The participant reads
    a static map from configuration and calls `hosts(party, seq)` per request. Rule 3 forbids
    caching an answer for the process lifetime, and a configured map is not a cached answer — it
    is the same standing this design already gives the synchronizer's own copy.

    **Refused: a `Topology` RPC returning the map.** It was designed and reviewed on 2026-09-06
    and it failed on two grounds. It hands the whole party map to any caller, which is the
    topology oracle §10 rations one party at a time — and a caller declaring no parties passes the
    subscribe check. And it makes a participant trust the synchronizer for confidentiality
    routing: a map naming an attacker as alice's host sends alice's plaintext views there, which
    extends a component trusted for ordering into one trusted for addressing, and §4 keeps
    encryption addable on the assumption a sender picks its own recipient.

    **Refused: the topology ledger itself.** The pilot confirmed on 2026-09-06 that it stays
    deferred. Sequenced topology events would never reach a participant that subscribed after they
    were ordered, and §17 keeps durable catch-up out of scope.

    **Every informee must resolve, not only the confirming ones.** §8's fourth step carries the
    rule. §10 checks confirming parties alone, so a plain informee the map cannot place would
    receive nothing while the transaction committed, and no check anywhere would notice.

    **The participant's map flag is `--party-map`, and the synchronizer's `--parties` is renamed
    to match. The pilot chose this on 2026-09-06, after a spike found the collision.** This point
    said the participant takes the same map the synchronizer takes. The synchronizer spells that
    map `--parties`. The participant's `--parties` already names the parties it hosts, so one name
    served two concepts.

    **The rename lands in two files.** `altcanton-sync/src/config.rs` carries three of its lines
    and `altcanton-sync/tests/config.rs` carries seven, measured at `5a5837d`. Neither the justfile
    nor the demo passes the flag. The participant then reads `--parties` for its hosted set and
    `--party-map` for the map, and the synchronizer reads `--party-map` for the same map.

    **Three plans name the old flag and stay as they are.** `git grep -l SyncConfig::parse` finds
    them under `docs/superpowers/plans/`, at `5a5837d`. A plan records work already done and goes
    stale by design, so editing one would misrepresent what that work built.

    **Refused: renaming the participant's `--parties` to `--hosted`.** It matches this point's
    original wording, and it moves a flag 3a introduced and 3b made load-bearing. It reaches three files and twelve lines. The
    synchronizer's flag reaches two files and ten, so it is the cheaper move as well as the safer
    one.

    **Refused: leaving the asymmetry.** The participant would take `--party-map` while the
    synchronizer kept `--parties` for the same map. Nothing breaks. One concept then carries two
    names across two binaries, against this design's own rule that one term serves one concept.

    **The startup check this point asks for already exists.** `SyncConfig::parse` refuses a
    `--mediator` value equal to a participant name, and it has since PR #70. The participant needs
    its own copy of that check, because it now holds a map of its own.

    **Blast radius, corrected by the spike of 2026-09-06.** The first measurement counted two
    symbols and missed two. `SequencerService::new` has 8 call sites and `SubscribeRequest`
    literals number 8, both as first stated. **`altcanton_participant::run::subscribe` has 9, and
    `SubmissionService::new` has 4.** All four counts come from `git grep` over `crates/*/src`,
    `crates/*/tests` and `crates/*/examples` at `5a5837d`.

    **The two missed symbols are missed for two different reasons.** `run::subscribe` is not
    `SequencerHandle::subscribe`. This point named the actor's method and said its 28 sites stay
    untouched, which still holds. `run::subscribe` is the function that builds the literal, so it
    takes a `parties` argument and its 9 callers pass one. `SubmissionService::new` was missed
    because this point measured the declaration alone. The submitter needs the map as well, so
    that service takes the map and the mediator's identifier.

    **Putting the check in the service rather than the actor still leaves `SequencerHandle::spawn`'s
    22 sites and `SequencerHandle::subscribe`'s 28 untouched.**

    **A spike ran this point end to end on 2026-09-06, and nothing in it contradicted the design.**
    Six tests drive the check over a real gRPC service. Two sabotages measure those tests. Deleting the set
    comparison reddens three of the six. Comparing the declared set against the assigned set as
    lists reddens exactly one test, the one that writes a node's parties in two orders.
    The demo starts, both nodes subscribe, and all five transactions commit. With the map placing
    alice on bob-node, the demo exits 1 at subscribe and names the disagreement.

15. **The verdict audit is partial, and the gap is an accept. The pilot chose this on
    2026-09-06.** An earlier revision of §11 said the participant recomputes §10's rule over the
    counted responses. It cannot. §10's rule quantifies over every view, and a recipient holds
    informee data only for the views it is an informee of. Every other view reaches it as a hash,
    and nothing reads a party out of a hash.

    **§11 now promises three checks and concedes the fourth**, and §18's second accept is rewritten
    to the same bound. The concession is that a fabricated approve for a view this participant does
    not hold is undetectable. §18.4's fourth item is unaffected, because it rests on the own-answer
    check alone.

    **Refused: sending the informee tree to recipients.** It hands every recipient the informee
    list of every view, which is exactly what §6.5 withholds and what issue #74 is about. It also
    collapses a deliberate asymmetry: §4's fourth rule keeps the mediator away from content, and
    the tree is safe to give it *because* it carries none.

    **Deferred rather than refused: per-view expected counts in the verdict.** A count per view
    hash would let a participant check the arithmetic in full while naming no party. It catches a
    mediator that miscounts and not a dishonest one, which authors the counts too. **Issue #106
    tracks it**, and records that it is worth doing after #105 rather than before, because #105 may
    change the verdict's delivery model and with it this trade.

16. **The word is "drop", not "reap". The pilot chose this on 2026-09-06.** The rule against a
    metaphor for an abstract thing decides it: removing an entry from a list is not a harvest. The
    actor's own event says `dropping subscriber`, so the prose and the log agree, and one term
    serves one concept. The rename is a comment pass over `sequencer.rs`, `run.rs` and
    `sequencer_events.rs`.

17. **The mediator stays droppable, and §10's existing accept covers it. The pilot chose this on
    2026-09-06, after choosing the opposite earlier the same day.** The first decision made the
    mediator unreapable and stopped the synchronizer on a failed delivery to it. A review of that
    decision found it had no mechanism.

    **"Stop the synchronizer" stops nothing.** `SequencerHandle::spawn` detaches the actor with a
    bare `tokio::spawn` and drops the join handle, and `main` awaits `Server::serve` alone. An
    actor that returns leaves tonic listening; each later submit panics on its
    `expect("sequencer task alive")` inside a request task, and the process never exits. The rule
    therefore produced exactly the live-process-doing-nothing state it was written to replace.

    **Building the missing shutdown path was refused as out of proportion.** It needs the actor to
    signal `main`, `main` to select over that signal and the server, and a shutdown ordering for
    the mediator and the tonic server. §10 already accepts this fault: the mediator is trusted for
    liveness, the blast radius is bounded by memory because §11 keeps locks in memory, and the
    recovery is operational. B2 does not buy a second answer to a question §10 has answered.

    **Three refusals stand, so nobody re-proposes them.** Blocking the actor on a full mediator
    channel deadlocks: the mediator awaits the actor's reply inside `submit_verdict`, and an actor
    blocked on the mediator's inbox never reaches the mediator's own `Submit`. An unbounded
    mediator channel trades one node's bounded failure for unbounded growth in the process every
    node depends on, and needs two channel types in the actor. Releasing a participant's locks on
    a deadline of its own costs the guarantee that an approved transaction is written, because a
    verdict arriving after the release would have to be ignored.

    **What the withdrawal leaves open is what §10 already accepted**, plus two details §20 now
    names: detection is submit-driven, so a dropped mediator on a quiet network is noticed only at
    the next submit; and a participant whose subscription ends exits 0, which issue #61 says no
    supervisor restarts.

    **Nothing in the sequencer changes.** The withdrawal is what keeps `SequencerHandle::spawn`
    and its 22 call sites, `SequencerHandle::subscribe`'s 28, and `Subscriber`'s single channel
    type exactly as they are. **The name is written in full here deliberately**: §19's fourteenth
    point undercounted its own blast radius by reading the same shorthand as
    `altcanton_participant::run::subscribe`.

18. **A participant whose store fails during validation answers for no view. The pilot chose this
    on 2026-09-06.** `validate_envelope` (`crates/altcanton-participant/src/confirm.rs`) builds one
    verdict per view as it walks the tops. A `StoreError` from any check leaves through `?` at
    `confirm.rs:78` and the verdicts already computed for earlier tops go with it. The question was
    whether the mediator should see those earlier answers or see nothing. **It sees nothing.**

    **A partial answer would be a vote the participant cannot stand behind.** An approve tells the
    mediator this participant validated the view. A participant that approved the first two tops
    and never reached the third has not validated the request, and §10 counts its approves all the
    same. The views it never checked are exactly the ones that might have rejected.

    **There is nothing to reject with either.** Nothing conflicted and nothing failed a check; the
    store broke. §19's eighth point already refuses turning that local fault into a rejection, and
    `reason.rs` holds sixteen codes of which none names a store — measured 2026-09-06.

    **So the participant is silent, and the mediator times it out.** §13's deadline settles the
    request and the verdict blames the recipient's silence. **That attribution is accurate here**,
    unlike the case §19's eighth point was written about: this recipient really did say nothing.

    **Refused: a "cannot validate" signal to the mediator.** It would settle the request faster
    than a deadline. It needs a new wire message or a seventeenth reason code, and §19's eighth
    point refuses exactly that — a local fault does not belong on the wire, where the mediator
    aggregates it and a submitter reads it.

    **This is what the code already does**, so the decision records a behaviour rather than
    changing one. It is recorded because no production caller exists yet, and the next person to
    write one would otherwise have to re-derive it.

19. **The submitter builds its own `ContractIndex`, reading each input contract from its own
    store. The spike of 2026-09-06 found the gap, and the pilot closed it the same day.** §8's
    fourth step has the submitter decompose the transaction. `decompose` takes a `ContractIndex`
    and nothing in production builds one: every caller today is a test that fills it by hand.

    **The store already answers the question.** `Neo4jStore::resolve_contract` returns a code ref,
    the create arguments, the signatories and the observers. Those are every field `InputContract`
    holds. The submitter walks the transaction's preorder, collects each exercise and fetch target
    the transaction does not itself create, and reads one row per target.

    **A missing row is a fault, not an absent entry.** `require_inputs` (`decompose.rs:116`)
    answers `MissingInput` for a target the index cannot place. **That guard is the only thing that catches it.**
    `ContractIndex`'s own `LedgerStore` arm (`view.rs:123`) is the reason. For an id it does not
    hold, it answers `Ok` with an empty signatory list and an empty observer list. Nothing
    downstream errors.

    **So a submitter that skipped a missing target would build a view that omits that contract's
    stakeholders.** `action_roles` would read the empty answer and record no informee for it. The view would then address
    nobody on that contract's behalf. §9's checks run at the recipient, and a recipient never
    receives the envelope it was left out of.

    **Only the targets it does not create.** A transaction's own creates reach `decompose` through
    the tree, and `require_inputs` skips a target the transaction creates locally. Reading those
    from the store would fail, because the store has never heard of them.

    **The gap is a function and not a missing capability**, which is why this point closes rather
    than defers it. The spike wrote it in about thirty lines and addressed five real submissions
    against a real store. B2's plan carries it as a task of its own. §8's fourth step does not
    mention it, so a plan written from §8 alone would omit it.

20. **Authorization follows Canton's one-level rule. The pilot chose this on 2026-11-30.** An
    exercise's consequences are authorized by the target's signatories and the exercise's
    actors, and by nobody else. The submitters authorize the root actions and nothing below
    them. Until then the scope was cumulative, which the Layer 1 spec had called "the Daml rule".
    It is not Canton's: Canton's integrity page (docs.canton.network, read 2026-11-30) gives
    node ⑥ of its own example only its parent's input-contract signatory and its parent's actor.

    **Why it matters.** Under the cumulative scope, template code two levels down acted with
    authority its own signatories never delegated to it. A contract signed by bob, whose choice
    exercises a choice on a contract from another package, handed bob's authority to that other
    package's code. A second submitter's authority reached every nested body.

    **What changed.** `authorization.rs` drops the inherited scope. Check 6 becomes Canton's
    internal well-authorization over each top's subtree, plus the gap rule from Canton's
    `AuthorizationValidator.checkAuthorizersAreNotHosted` for a top below the root. Its old
    concession for a party this participant does not host goes away for the internal half,
    because internal well-authorization is common knowledge.

    **What it broke.** Nothing in the repository depended on the cumulative rule. With only
    `authorization.rs` changed, every test in validation, execution, testkit, ledger and view
    passed, which also meant no test could tell the two rules apart. Six sabotage rows now do:
    see the pull request.

21. **A fabricated parent is check 6's, not check 5's. The pilot chose this on 2026-12-06**
    (issue #92), replacing his choice of 2026-12-04 to bind a root flag into the view hash.
    Root-ness stays a reading of the spine, as Canton's `isTopLevel` is a reading of the
    view's tree position, and no separator or hash changes. A flag would be written by the
    submitter, who could set it false on the real root, so it would bind nothing that the
    spine does not. §18.3 gives the argument: check 5 is the base case for an honest
    submitter, and check 6's gap rule at a required authorizer's own host is the base case
    against a dishonest one.

---

## 20. What is still not decided

**Nothing blocks implementation. Two questions stay open by design, one large piece of the design
is newly written and unbuilt, and the 2026-09-06 amendment left six gaps it names but does not
close.** The six sit at the end of this section, after the older entries.

- **§18's theorem is stated and not proved.** §18.4 names the three parts a reviewer should
  attack first, and §18.5 states the same argument as eight obligations and one hypothesis
  about graphs.

  **Canton does not publish a proof of the equivalent claim either.** Its architecture pages
  state the guarantee in prose and cite nothing, which §2's policy is the reason to record
  rather than to copy. Read on 2026-08-29 at
  `docs.daml.com/2.2.0/canton/architecture/overview.html` and at
  `docs.canton.network/overview/reference/ledger-causality`. The second page states the
  equivalence between ledger consistency and consistency of a causality graph, and marks it
  with the word "fortunately" rather than with a proof.

  **One obligation has machine-checked work behind it.** §18.5's ninth, that the hash labelling
  separates distinct subtrees, is the subject of Lochbihler, *Authenticated Data Structures as
  Functors in Isabelle/HOL*, FMBC 2020. It describes itself as a first step towards formalizing
  the Canton protocol. The other seven obligations have none, and §18.5's item 5 is the
  hypothesis that no proof reaches.
- **The §6.6 redesign of 2026-08-29 closed four gaps, and PR #70 built it.** The field-wise view
  hash, the per-view inclusion spine, and the core's parent anchors were added to the design
  after nine review rounds found that one hash design caused four separate defects. `hash.rs`
  and `spine.rs` carry it, and §3A gives the rest. This entry stays because the argument it
  records is what a reviewer of PR B checks the wire against, not because the code is missing.

- **Canton's `commitAfterFailedActivenessCheck` is unexplained here.** §2 forbids adopting a
  decision whose reason is absent from the code, so 3d does not carry the parameter. If the
  reason turns out to bear on point 5 above, that decision reopens.

- **A store failure inside check 8 is settled**, by §19's eighth point: it stops the node and
  raises no reason code. Check 8's algorithm was never in question; only the code it reported
  under, and now it reports none.

**The six the 2026-09-06 amendment opened.** Each came from a review of that amendment. The pilot
took the two decisions behind them on 2026-09-06 — §19's fourteenth and seventeenth points — and
these are what those decisions leave standing. None blocks the rest of B2.

- **A verdict broadcasts party names to every subscriber, and no section disposes of it.**
  `CountedResponse` carries `{view_hash, party, approve}`, `Verdict.counted` repeats it, and the
  mediator sends the verdict with `Envelope::broadcast`. So every subscriber learns which parties
  confirmed which views of every transaction, including subscribers with no part in it and views
  §6.5 deliberately withheld. **This is not the §19.1 metadata leak**, which is a transaction
  count carrying no party's data. §11's audit reads `counted`, so the field cannot simply go.
  **Issue #105 tracks it**, with the three candidate fixes and why none is a one-line change. It
  predates the amendment; the amendment is only what found it.

- **A request whose informee tree never reaches the mediator holds every recipient's locks for
  ever.** No aggregation starts, so neither deadline applies. A submitter that simply omits the
  tree is enough, and §19's seventeenth point refuses a participant-side deadline, so no other
  path exists. This is §10's silent-mediator accept reached by a different route, and §10's
  recovery — restart the participant — is the only one that applies.

- **A dropped mediator on a quiet network is undetected until the next submit**, because
  `subs.retain` runs inside `Command::Submit` alone. The latency is unbounded. §19's seventeenth
  point withdrew the rule that would have reported it, so nothing reports it today.

- **A participant whose subscription ends exits 0**, which issue #61 records as an exit code no
  supervisor restarts. So a network that loses its synchronizer loses its participants silently
  as well, whatever restarts the synchronizer.

- **Each participant's copy of the party map is checked on one row only.** §19's fourteenth point
  carries the accept and the reason both mechanisms leave it open. A wrong row for another
  participant's party misroutes that party's view, and for a plain informee no check anywhere
  notices. The topology ledger is what closes it.

- **The mediator's identifier is configured twice, in two processes, and nothing compares them.**
  `SyncConfig` takes `--mediator` and §19's fourteenth point gives the participant its own copy. A
  disagreement addresses every informee tree to nobody, and the transaction then stalls with locks
  held, per the first gap above. One declaration feeding both is the guarantee, as §13 says of the
  party map, and no check enforces it.
