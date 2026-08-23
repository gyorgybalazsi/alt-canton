# Layer 3, sub-project 3d — the confirmation protocol and the mediator

**Date:** 2026-08-24
**Branch:** `feature/layer3-3d-confirmation-mediator`
**Baseline:** `main` at `703c1ee` (the merge of PR #60, structured logging). Every code
reference below was read at that commit.
**Status:** design agreed with the pilot on 2026-08-24. The delivery shape is still open:
see §19.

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

**Issue #56 closes.** Today every participant receives the whole transaction, so privacy
holds at the store and not on the wire. Addressed envelopes fix that, and §16 says what
evidence closes the issue.

---

## 2. What 3d is, and what it is not

**3d follows Canton's confirmation protocol, without cryptography.** Canton blinds a view by
encrypting it and by distributing the view key to that view's informee participants. 3d
blinds a view by sending it only to those participants. The ledger model is the same; the
threat model is not, and §4 says exactly what that costs.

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

Most of what 3d needs is in the tree. The new work is the view tree, the mediator, addressed
delivery, and one change in Layer 1.

| Piece | Where it lives |
|---|---|
| Per-action informee sets | `altcanton-validation`, `projection.rs:19`, `informees` |
| The witness rule, ancestor-inclusive | `altcanton-validation`, `projection.rs:44`, `walk_indexed` |
| Tolerant consistency | `altcanton-validation`, `check_consistency_tolerant` |
| Root authorization | `altcanton-validation`, `check_root_authorization` |
| Conformance by re-interpretation | `altcanton-execution`, `conformance.rs`, `check_conformance` |
| The interpreter | `altcanton-execution`, `interp.rs` |
| Contract-id derivation | `altcanton-model`, `ids.rs:54`, `derive_contract_id` |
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
not build it, and six rules keep 3d from foreclosing it.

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

**6. Only the sequence-based deadline is safe to decentralize.** §10 gives the mediator a
wall-clock backstop. That is sound while exactly one mediator decides. Several mediators
reading their own clocks could reach different verdicts, so a decentralized phase drops the
clock and keeps the sequence rule.

**This reverses the recommendation in §19's first open point**, and §19 records why.

**Per-view responses get expensive, and 3d keeps them anyway.** §7.2 routes one response per
view through the sequencer. On a chain each is an ordered item with a fee, multiplied by the
view count and by the participant count. The later phase should ask whether responses need
ordering at all, or may go straight to the mediator. 3d does not pre-empt that.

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

**The threshold is all of them.** Every confirming party must approve for the view to
approve. Canton supports weights and a lower threshold, and 3d does not: §17 records the
deferral, because no configuration in this project supplies a weight.

**A plain informee never votes.** It receives the view and it checks the view, and §11 says
what it does when it disagrees.

### 6.3 What a view holds

A view carries seven things.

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

**The anchor is explicit rather than positional.** A recipient reassembles the subtree by
reading two numbers, so a wrong anchor is detectable. Ordered holes would make a reordering
undetectable and would shift every later subview when one goes missing.

### 6.4 The node seed tree, and why Layer 1 changes

**A contract id is not re-derivable inside a view today.** `derive_contract_id`
(`ids.rs:54`) hashes the transaction seed together with a `create_index`, and
`PartialTx::record_create` (`builder.rs:35`) assigns that index from a counter running over
the whole transaction. A participant seeing a subset does not know the global index, so it
cannot check an id it was handed.

**3d replaces the counter with a seed tree.** A node's seed derives from its parent's seed
and its position among that parent's consequences. A create derives its id from its own node
seed, with no global index anywhere. A view then carries everything its own ids depend on.

**This changes `altcanton-model` and `altcanton-execution`.** `derive_contract_id` loses its
`create_index` parameter and gains a node seed. `PartialTx` loses `next_local`. Both are
Layer 1 and Layer 2 surfaces, and 3d reaches into them deliberately. §19 asks whether that
change ships inside 3d or ahead of it.

**Existing ids change.** Every derived contract id moves, so the demo's recorded hashes move
with them. That is expected and the demo's assertions are updated in one commit, not
suppressed.

### 6.5 Who receives what

**A party that is an informee of a view receives that view and every subview below it.**
`walk_indexed` (`projection.rs:44`) already computes exactly this set, through its
`ancestor_witnessed` flag.

**An envelope for participant P carries the maximal views whose informees meet P's parties.**
The subviews travel inside them, so no view is sent twice.

**An envelope also carries the blinded spine.** Alongside its own views, a recipient receives
the hashes of the ancestors above them, up to the root. Without the spine a recipient cannot
compute the transaction's root hash, and it has no identity to confirm against.

### 6.6 The view hash

```
view_hash = H(DS ‖ canonical(core, with each action's node seed) ‖ inputs ‖ informees
            ‖ threshold ‖ anchors ‖ subview_hashes)
```

**The hash covers the informee data, not only the core.** Without that a submitter could tell
the mediator one informee set and a recipient another, and neither could detect it. §18's
third accept depends on this field being inside the hash.

**The hash covers the subview hashes**, so the tree is a Merkle tree and nobody can graft a
subview onto a different parent.

**The domain separator follows the convention `derive_contract_id` already uses**, documented
at `ids.rs:49`.

**The root hash is the transaction's global identity.** 3b §5 deferred that question here
and this answers it. §11 puts the root hash on the `Transaction` node in the store.

---

## 7. The wire

### 7.1 The sequencer gains addressed envelopes

A confirmation request is one sequenced event carrying different bytes for different
recipients, so one payload per submit no longer works.

```proto
message SubmitRequest    { string sender = 1; repeated Envelope envelopes = 2; }
message Envelope         { repeated string recipients = 1; bytes payload = 2; }
message SubmitResponse   { uint64 sequence = 1; }
message SubscribeRequest { string subscriber = 1; }
message SequencedMessage { uint64 sequence = 1; string sender = 2; repeated Envelope envelopes = 3; }
```

**The sequencer assigns one sequence to the whole batch.** A confirmation request must be one
atomic sequenced event, or two recipients could see its parts in different orders.

**It then delivers each subscriber only the envelopes addressed to it.** That is the change
that closes issue #56.

**An empty recipient list reaches every subscriber.** 3a's messages are broadcasts, and its
tests keep their meaning. The fan-out carries one documented special case.

**`SequencedMessage` may gain one more field.** §19's first open point asks whether each
subscriber gets its own consecutive counter beside the global sequence. The answer decides
that field, so this message is not final.

### 7.2 A new `confirmation.proto`

```proto
// What the mediator receives. It holds structure and never content.
message InformeeTree { bytes root_hash = 1; repeated InformeeView views = 2; }
message InformeeView { bytes view_hash = 1; repeated Informee informees = 2;
                       uint32 threshold = 3; repeated bytes subview_hashes = 4; }
message Informee     { string party = 1; bool confirming = 2; }

// What a recipient participant receives.
message ViewEnvelope { bytes root_hash = 1; repeated bytes spine = 2; repeated FullView views = 3; }
message FullView     { bytes view_hash = 1;
                       repeated CoreAction core = 2; repeated InputContract inputs = 3;
                       repeated Informee informees = 4; uint32 threshold = 5;
                       repeated Subview subviews = 6; }
message Subview      { uint32 anchor_core_index = 1; uint32 anchor_position = 2; FullView view = 3; }

// An action without its consequences. A transaction.Action nests them, and a view's
// unfolded children are subviews rather than consequences.
// Each core action carries its own node seed, because a merged core holds several
// original tree nodes. CoreCreate and CoreExercise mirror transaction.Create and
// transaction.Exercise with the consequences removed; the plan defines both.
message CoreAction   { bytes node_seed = 1;
                       oneof kind { CoreCreate create = 2; CoreExercise exercise = 3;
                                    altcanton.transaction.Fetch fetch = 4; } }

message InputContract { string contract_id = 1; altcanton.transaction.CodeRef code_ref = 2;
                        repeated string signatories = 3; repeated string observers = 4;
                        repeated altcanton.transaction.FieldEntry arguments = 5; }

message ConfirmationResponse { bytes root_hash = 1; bytes view_hash = 2;
                               repeated string parties = 3; bool approve = 4;
                               RejectReason reason = 5; }
message Verdict              { bytes root_hash = 1; bool approve = 2; RejectReason reason = 3; }
message RejectReason         { string code = 1; string detail = 2; }
```

**A response is per view.** It names the view hash and the parties this participant answers
for. This multiplies sequencer traffic by the view count, and the demo will show that
plainly. The pilot chose it on 2026-08-24, because it matches the mediator's per-view
aggregation directly and lets a participant answer incrementally.

**A rejection carries a code and free text.** The code is a closed set, and it reuses the
gate literals the logging work already pins, so the mediator can aggregate on it. **The free
text is never parsed.** It is attacker-influenced, and treating it as data would repeat the
fault that logging's twelfth review round found on the submission path.

### 7.3 The submission response

`SubmitCommandsResponse` reports the verdict rather than a local outcome. It gains the root
hash and the verdict's sequence, and it keeps the request's sequence. Nothing outside this
repository consumes the interface, so the change is an ordinary edit.

---

## 8. The protocol, step by step

1. A client calls `SubmitCommands` on its participant, unchanged from 3c.
2. The participant interprets the commands against its own store and produces a transaction,
   unchanged from 3c.
3. The participant decomposes that transaction into a view tree, per §6.
4. The participant builds a confirmation request: an informee tree for the mediator, plus one
   envelope per recipient participant.
5. The participant submits the request to the sequencer.
6. The sequencer assigns one sequence and delivers each envelope to its named recipient. The
   mediator receives the informee tree.
7. Each recipient validates every view it received, per §9, then locks the contracts the
   transaction consumes and that it holds.
8. Each recipient sends one response per view to the mediator, through the sequencer.
   Routing responses through the sequencer gives the mediator a total order and needs no
   second transport.
9. The mediator aggregates per view, per §10.
10. The verdict goes through the sequencer to every participant that received an envelope.
11. On approve each participant applies its views and releases its locks. On reject it
    releases the locks and writes nothing.
12. The submitting participant returns the verdict from `SubmitCommands`.

---

## 9. What a recipient validates

**A recipient sees a subtree, never a fragment**, by §6.5. So it can always compare a view's
core against everything that core produced.

Per view, it runs five checks.

1. **Hash.** Recompute the view hash from the received content. Match it against the parent's
   subview hash, then follow the blinded spine to the root hash.
2. **Contract ids.** Re-derive every create in the core from that action's node seed, per
   §6.4, and compare against the ids the view claims.
3. **Conformance.** Re-interpret the core and compare the result against the subtree.
4. **Consistency.** Check against this participant's own store, with
   `check_consistency_tolerant`.
5. **Authorization.** Check it where this participant sees the ancestors. At a root view the
   authority is the submitters, which `check_root_authorization` already handles.

**Conformance decomposes and authorization does not.** Running a choice on a target, with
given actors and a given argument, is a pure function of those three. So a nested core needs
no ancestor. Authority accrues down the ancestor chain, which 3b §6 established, so a
participant seeing a pruned root cannot judge it. §18 states how the union of confirmations
covers the difference.

**A recipient resolves a target's stakeholders from the view's inputs first, then its own
store.** `informees` (`projection.rs:19`) reads target signatories through a `LedgerStore`, and
a recipient recomputing a view's informee set is often not a stakeholder of that target. The
view's input contracts are what make the recomputation possible, and §18's third accept
depends on it succeeding.

**A recipient re-interprets every view it receives**, including views it only witnesses
through divulgence and confirms nothing about. So a participant never writes to its own store
anything it has not itself checked. The pilot chose this on 2026-08-24 over the cheaper rule
of checking only what it confirms.

**One new interface in `altcanton-execution`.** `Interpreter::reinterpret` (`interp.rs:292`)
runs a whole transaction's roots as commands, and a view core is not a transaction's roots.
Views need an entry point that runs one core, with the core's node seeds and its input
contracts. That is new code rather than a rename, and `check_conformance` gains a sibling
that takes a view.

---

## 10. The mediator

**The mediator runs inside the synchronizer binary, as a second service.** 3a §3 left the
choice to 3d. Separate processes would buy isolation that 3d cannot use without keys, and
they would add a process to the demo.

**It learns a transaction when the sequencer delivers the informee tree.** From each view's
confirming parties it builds the set of participants it expects to hear from, through
`hosts(party, seq)`.

**It checks the tree's shape first.** Every parent hash must commit to its children's hashes.
A malformed tree is rejected at once, so no participant spends interpretation work on it.

**A view approves when every confirming party has approved.** The transaction approves when
every view approves.

**One rejection settles the verdict.** The mediator emits a reject immediately and stops
waiting, which releases every participant's locks sooner. The verdict then names one reason
from one participant, even where several would have rejected.

**The deadline comes from the synchronizer's configuration**, as a sequence offset and a
wall-clock backstop. Canton keeps it as a domain parameter. A submitter that named its own
deadline could hold locks across the network for as long as it liked.

**The sequence rule is deterministic and the timer covers the quiet network.** A
sequence-based deadline fires when the sequencer has assigned N further sequences, which a
test drives exactly. On a network with no further traffic it would never fire, so the timer
exists for that case alone.

**A timeout is a reject**, carrying its own reason code.

**Three responses it ignores, each with a warning event.** A duplicate. One naming a view it
does not know. One from a participant hosting none of that view's confirming parties. Each is
a fault worth reporting, and none may change a verdict.

---

## 11. The participant's apply path

**The loop becomes two-phase.** On a delivered confirmation request it decodes its envelope,
runs §9's five checks, takes its locks, and answers the mediator. On a delivered verdict it
either writes the views to its store and releases the locks, or releases them and writes
nothing.

**Pending state and locks live in memory**, keyed by root hash. Delivery is live-only, so a
restart already loses everything in flight. Persisting pending state buys nothing until
durable catch-up exists, and §17 keeps that out of scope.

**A lock covers each contract the transaction consumes and this participant holds.** A second
request that would consume a locked contract is rejected at confirmation time, under its own
reason code. Locking is what makes the verdict mean something. Without it two conflicting
requests both confirm, and the conflict appears only after the mediator has approved one.

**The `Transaction` node in Neo4j gains the root hash.** `commit.rs:92` writes that node
today with an offset and a seed.

**`ApplyOutcome::Skipped` narrows to one cause.** A non-informee receives no envelope, so the
"did not witness it" case disappears. The undecodable-payload case stays, and
`record_skipped`'s watermark bookkeeping stays with it.

**`check_watermark` cannot stay as it is, and §19 asks you to choose the fix.** The guard at
`pipeline.rs:208` treats `seq > applied + 1` as a fatal gap. It is right to do so, because
delivery is live-only and a hole means this node missed a message it can never recover. The
guard works today because the sequencer broadcasts, so every participant sees every sequence.
**Addressed delivery ends that.** A confirmation response is addressed to the mediator alone,
and a confirmation request reaches only its informees. So a participant will routinely see
sequence 10 and then sequence 14. The guard then stops the node on the first transaction it
is not party to. This spec does not pick the fix, because both candidates change something
the pilot has already decided.

**A plain informee that disagrees reports and complies.** It writes a warning naming the
failed gate, then applies the verdict. A party with no authority over an action has no vote
on it, which is Canton's model. **This means a participant can knowingly write something its
own checks rejected**, and §18 records it as an accept rather than burying it.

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
would need `Arc` in `InterpCtx`. The `unsafe impl Send for HostState` at `host.rs:37` rests
on the words "never moved to, shared with, or cloned across another OS thread". 3d does not
touch that argument.

**Two caveats the plan must handle.** The cache directory is shared across concurrently
running tests. Wasmtime builds its cache for concurrent access, and the plan verifies that
rather than assuming it. And the first run after a fixture rebuild pays the cold cost.

---

## 13. Configuration

**The synchronizer gains three settings.** The party-to-participant map, the deadline's
sequence offset, and the deadline's wall-clock backstop.

**The map is one source of truth, expressed once.** Each participant also takes `--parties`,
so a test fixture and the demo both derive the two from one declaration rather than writing
it twice. A mismatch between them is a misconfiguration the synchronizer reports at startup,
because §5's stopgap cannot detect it later.

---

## 14. The demo

**The demo stays at two participants and one synchronizer.** Addressed delivery is already
visible with alice and bob. A third participant would add a Neo4j container to a suite where
`altcanton-participant` already runs at one thread.

**Its narration gains a verdict per transaction**, so the byte-identical comparison that the
logging branch relied on ends here. That comparison was a property of an observability-only
change, and 3d changes behaviour.

**Its recorded contract-id hashes change**, because §6.4 changes id derivation.

---

## 15. Success criteria

1. The demo runs end to end, with a mediator verdict for each of its transactions.
2. A conflicting pair of transactions produces one commit and one reject, and **both
   participants agree on which**. That is the limitation 3b §6 recorded.
3. A participant receives no view it is not an informee of, proved on the delivered
   envelopes.
4. A tampered view fails its recipient's hash check.
5. A tampered core fails conformance.
6. A contract id that does not re-derive from its node seed is rejected.
7. A participant that never answers causes a timeout reject rather than a stall.
8. Every group of the six-group suite is green, with counts stated at the commit measured.

---

## 16. Testing

**Decomposition and hashing.** The merge predicate over the informee-role map, including two
actions with equal informees and different confirmers. The core-and-subview split with its
anchors. A view hash that changes when the informee set changes, which pins §18's third
accept. A wrong anchor that a recipient detects.

**Seeds and ids.** A contract id re-derived inside a view matches the submitter's. A create
moved to a different position derives a different id.

**The sequencer.** One sequence per batch. A recipient receives only its own envelopes. An
empty recipient list reaches every subscriber.

**The watermark against addressed delivery.** A participant that receives nothing for a run
of sequences keeps applying, and does not stop. This test exists whichever fix §19's first
open point takes, and it is the one that would have caught the defect §11 records.

**Conformance.** A nested core re-interprets with no ancestor available. A core whose input
contract is absent from the recipient's store still re-interprets, because the view carries
it. A tampered core fails.

**The mediator.** Approve when every confirming party approves. Reject on the first
rejection. A sequence timeout. A clock timeout. Each of the three responses it must ignore,
each asserted to leave the verdict unchanged and to write its warning.

**The participant.** A second request touching a locked contract is rejected. A plain
informee applies despite its own failed check, and warns. A failed write after an approve
stops the loop.

**Privacy, on the wire.** A test captures what the sequencer delivers to each participant and
asserts that a party's data appears in no envelope addressed elsewhere. **That is the
evidence that closes issue #56**, because the issue is about the wire and not the store. It
needs an observation seam on delivery, which the sequencer does not expose today.

**Every assertion is proved able to fail before it is trusted**, and each must turn its own
assertion red rather than a neighbouring one. That discipline found the tenth review round's
bug on the logging branch, where a test had been arranged so the defect could not show.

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

**Issue #62 gets worse, and 3d does not fix it.** The mediator adds events inside the
synchronizer process, on the same path that already writes to stderr synchronously from
inside the ordering actor. The fix is a non-blocking writer, which trades dropped events for
the block and deserves its own decision.

---

## 18. Three accepts, and the theorem 3d owes

**A conceded gap needs a disposition.** These three get a named accept rather than silence.

**1. A plain informee applies what its own checks rejected.** §11 states the behaviour. The
accept is the pilot's, on 2026-08-24. The reason is Canton's model: a party with no authority
over an action has no vote on it.

**2. Nothing authenticates a confirmation.** Any participant can confirm for any party,
because 3d ships no signatures and no topology ledger. §4 and §5 close this together, and
neither belongs to 3d.

**3. A dishonest submitter can omit an informee, and detection has a condition.** Any
confirming participant recomputes a view's informees from its core and compares them against
the declared set, which §6.6 puts inside the view hash. So the omission is caught **if at
least one confirming participant of that view is honest.**

**That condition is the theorem 3d owes.** 3b §6 deferred global authorization soundness to
here, and the argument runs like this. A view's hash commits to its core and to its subview
hashes, so nobody can graft a subview onto a different parent. Every view has at least one
confirming party, by §6.2, because every action has signatories. A confirming party's
participant sees that view, re-interprets its core, recomputes its informees and checks its
authorization where it sees the ancestors. So each view is checked by somebody with authority
over it, and the union of those checks covers the transaction.

**The spec states the argument; the plan must defend it.** Writing it down is not the same as
proving it, and a reviewer should attack it rather than accept it.

---

## 19. Open points

1. **The watermark against addressed delivery. This blocks implementation.** §11 states the
   defect. There are two ways out, and each disturbs a decision already made.

   **(a) The sequencer delivers every sequence to every subscriber**, with an empty envelope
   list where nothing is addressed to that subscriber. The guard keeps its exact meaning, and
   the apply loop calls `record_skipped` for an empty delivery. It also tells every
   participant how many transactions the network carries, which returns part of the privacy
   §1 sets out to win.

   **(b) Each subscriber gets its own consecutive counter**, carried beside the global
   sequence. The guard runs on the counter and nothing leaks. This is Canton's design, which
   pairs a global timestamp with a per-member counter. It costs a second number on the wire
   and in the store, and `SubmitCommandsResponse` must say which of the two it reports.

   **I recommend (a), and §5A is what reversed that.** Read on its own, (b) protects the
   global transaction count and (a) publishes it. A chain-ordered phase publishes that count
   regardless, because a public chain publishes what it orders. Option (b) would also need
   per-member state in the on-chain program, which puts recipient metadata on the chain. So
   the privacy (b) buys does not survive the phase the pilot intends, and its cost does.

2. **The delivery shape.** The pilot chose "spec 3d whole, then decide" on 2026-08-24. This
   document is the whole design. The question now is whether it ships as one branch or as three.
   Those three are conformance and seeds, then the mediator and the verdict, then views on
   the wire.
   §6.4's Layer 1 change is the natural first piece either way.
3. **Does the seed tree ship inside 3d or ahead of it?** It changes `altcanton-model` and
   `altcanton-execution`, it moves every derived contract id, and it is independently
   reviewable. Shipping it first would give 3d a stable base.
4. **The queue order.** `CLAUDE.md` puts issue #50 behind issue #30, and 3d after both. 3d
   touches no fixture, so it can precede them. The pilot decides.
