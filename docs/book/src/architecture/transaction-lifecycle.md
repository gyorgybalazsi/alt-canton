# Life of a transaction

A transaction starts as commands sent to one participant, becomes a tree of views that each
recipient sees only in part, and commits only when a mediator has collected an approval from every
party whose authority the transaction uses. No participant ever holds enough state to judge the
whole transaction, so the verdict combines partial judgements; the 3d design puts it as "the vote
is the price of privacy, not a consequence of distribution" ([3d §2][3d]). This page follows one
transaction through the twelve steps of [3d §8][3d], and says what each check guarantees and why.

## The protocol at a glance

```text
 client        submitting participant     sequencer        mediator      recipient participants
   |                    |                     |               |                  |
 1 |-- SubmitCommands ->|                     |               |                  |
   |                 2  | interpret (WASM)    |               |                  |
   |                 3  | decompose into views|               |                  |
   |                 4  | build request       |               |                  |
   |                 5  |-- one batch ------->|               |                  |
   |                    |                  6  |-- informee tree ->|              |
   |                    |                     |-- view envelope (each its own) ->|
   |                    |                     |               |              7   | check, lock
   |                    |                     |<-- confirmation responses ----8--|
   |                    |                     |-------------->| 9 aggregate      |
   |                    |                     |<-- verdict ---| 10               |
   |                    |<--------------------+-- verdict (addressed) ----------->|
   |                 11 | audit, apply        |               |              11  | audit, apply
   |<- verdict ------12-|                     |               |                  |
```

Every arrow between processes goes through the sequencer. That gives the mediator and every
participant one total order, and it means no second transport is needed ([3d §8][3d]).

## Steps 1 and 2: commands become a transaction

A client calls `SubmitCommands` on its participant, naming the parties it acts as, a 32-byte seed,
and one or more create, exercise or fetch commands. This is the submission service that 3c added
([3c][3c]).

The participant checks first that it hosts every acting party, then interprets the commands
against its own store. Contracts are WASM components, so interpretation
runs the guest code under Wasmtime and records every action the guest performs, including nested
exercises, as a Layer 1 transaction tree. The client's seed becomes the transaction seed that every
contract id derives from.

**An external party never hands its key to a participant.** For such a party the client calls
`Prepare` instead, which runs steps 2 to 4 and returns the root views and root hash. The party's
wallet recomputes the root hash from those views, signs it with the party's own key, and calls
`Execute`, which continues at step 5 ([piece 5][p5]).

## Step 3: decomposition into a view tree

The participant splits the transaction into **views**, which are the unit of privacy and of
confirmation ([3d §6][3d]).

- **One view per action, merged by informee role.** A view's core holds an action without its
  consequences, and its subviews are the views of those consequences. A child folds into its
  parent's core when the two have exactly the same informees with the same roles (§6.1).
- **Confirming parties are the parties with authority.** A create is confirmed by its signatories,
  an exercise or fetch by the target's signatories together with the actors. Every other informee
  of a view is a plain informee, which receives and checks the view but never votes (§6.2).
- **The threshold is all of them.** Every confirming party must approve. Canton supports weights
  and lower thresholds; this project does not.
- **A view carries what a stranger needs to check it**: one node seed per core action, its input
  contracts (so a non-stakeholder actor can re-run the choice), its informees with their roles, its
  threshold, its subviews, and explicit anchors saying where each piece hangs (§6.3).

**Node seeds make contract ids checkable from inside a view.** A node's seed is derived from its
parent's seed and its position among the parent's consequences, and a create derives its id from
its own node seed. With no transaction-wide counter, a participant that sees only one subtree can
re-derive every id in it (§6.4).

To decompose, the participant reads each input contract from its own store. It also computes one
**nullifier** per contract the transaction consumes, which piece 4 uses at ordering time.

## Step 4: the confirmation request

The request is one batch of **addressed envelopes**:

- one **informee tree** for the mediator, holding hashes and informee data but never content;
- one **view envelope** per recipient participant, holding the maximal views whose informees
  include a party that participant hosts. Subviews travel inside their parents, so no view is sent
  twice (§6.5).

Each top view in an envelope carries its own **spine**: the field hashes and subview hashes of
every ancestor up to the root, which is exactly what the recipient needs to prove where the view
sits without learning anything about the ancestors' content (see
[Hashes, views and the wire](hashing.md)).

The submitter resolves every informee, plain as well as confirming, to its hosting participant
using the topology. **An informee it cannot place rejects the command locally**, before anything
is ordered, because otherwise a plain informee would silently receive nothing while the transaction
committed (§8 step 4). The submitting participant signs the root hash with its member key, and
every envelope and the informee tree carry that signature ([piece 5][p5]).

## Steps 5 and 6: ordering and delivery

The participant submits the batch to its domain's ordering authority. **The whole batch gets one
sequence**, so no two recipients can see its parts in different orders (§7.1).

Before assigning a sequence, the ordering authority checks the declared nullifiers. If any
contract is already being consumed by a request in flight, the order is refused whole and no
sequence is assigned. The verdict that settles a request releases its nullifiers ([piece 4][p4]).

The sequencer then delivers the sequence to every subscriber, each receiving only the envelopes
addressed to it. The mediator receives the informee tree.

## Step 7: what each recipient checks

A recipient first runs **check 0**, added by piece 5: the request signature must verify against the
sender's member key, and the sender must host every submitter, both as of the request's own
sequence. After it, the submitter list on the envelope is the sender's own authenticated claim.

It then runs [3d §9][3d]'s eight checks on every view it received. **A recipient always sees a
whole subtree, never a fragment**, so it can always compare a core against everything that core
produced.

| # | Check | What it guarantees | Reason code |
|---|---|---|---|
| 1 | **Hash** | Recompute each view hash from content, then walk the spine to the envelope's root hash. This is an inclusion proof: the view really belongs to this transaction, at this place. | `view_hash` |
| 2 | **Contract ids and node seeds** | Every create's id re-derives from its node seed, and every node seed re-derives from its parent's wherever the parent is held. Only the topmost seed of a received subtree is taken as given, bound by its view hash. | `contract_id` |
| 3 | **Conformance** | Re-interpret the core in WASM and compare with the subtree. The claimed consequences really are what the contract code produces. | `conformance` |
| 4 | **Consistency** | Against the participant's own store: inputs are active, nothing is consumed twice. | `consistency` |
| 5 | **Root authorization** | At a root view, every required authorizer is a submitter. The base case of authorization. | `root_authorization` |
| 6 | **Grounding** | For each action and each required authorizer, the party is a submitter or confirms a strict action-ancestor. The inductive case of authorization. | `grounding` |
| 7 | **Informees** | Recompute the view's informees and roles from its core and inputs, and compare with what it declares. | `informees` |
| 8 | **Conflict** | Reject a view consuming a contract already locked for another request in flight. | `conflict` |

Three more checks sit beside these. **The ninth runs check 4 over every top view together**,
because two tops of one transaction could each consume the same contract and each pass check 4
alone (§9). Piece 2a's **domain check** rejects a view whose held contract sits on a different
domain from the one that delivered the request (`wrong_domain`). Piece 4's **coverage check**
rejects a consume of a held contract that the request did not declare as a nullifier.

### Why these checks are enough

**Conformance decomposes and authorization does not** (§9). Running a choice is a pure function of
the target, the actors and the argument, so a nested core can be re-interpreted with no ancestor.
Authority, though, accrues down the ancestor chain, so a participant holding a pruned subtree
cannot judge it from the root. Check 6 closes that gap, and it rests on one identity: an exercise
grows the authorization scope by exactly the parties that confirm its view. A party's authority
therefore always comes from a view that party is an informee of, which §6.5 has already delivered
to the participant hosting it. §18.6 proves this.

**The order matters.** Check 7 runs before check 6, because grounding reads the declared informees
of ancestor views, and check 7 is the only check that recomputes them. Check 6 runs only for a top
whose other checks all passed.

**Not every check is decisive for every recipient.** Check 4 passes a contract the store does not
hold, so it is vacuous for a non-stakeholder actor. Only a contract's signatories, who both confirm
and hold the contract, make it decisive (§9, §18.1).

**A store failure is not a rejection.** If the participant's own database fails during validation,
the node answers nothing and stops, so no local fault ever reaches the wire as a verdict on the
transaction (§11).

Having checked, the participant **locks** each contract consumed by views it would apply and that it
holds, and records the request as pending, keyed by its root hash. A second in-flight request with
the same root hash is rejected as `duplicate_request`.

## Step 8: confirmation responses

A participant that hosts a confirming party of any view it received sends **one batched response**
to the mediator through the sequencer, with an entry per view it confirms, approving or rejecting
with a reason code. The response is signed with the participant's member key. A participant that
hosts no confirming party sends nothing; it still validates, and it will filter what it writes.

## Steps 9 and 10: the mediator's verdict

The mediator learns the transaction from the informee tree, and checks it before aggregating
([3d §10][3d]):

1. **The request signature** must verify against the submitting participant's key.
2. **Every view hash is recomputed** from the three opaque field hashes and the informee data in
   the clear. This is what stops a submitter declaring one confirming set to the mediator and
   another to the recipients.
3. **The tree's shape**: not empty, no repeated view hash, every parent commits to its children,
   and the declared root hash is the one the hashes compute.
4. **Answerability**: every view has a confirming party, its threshold equals the number of
   confirming parties, and the topology resolves every confirming party to a host as of the
   request's own sequence.

Topology is always read **at the request's sequence, never later**, so a submitter cannot move the
expected set of voters by waiting.

It then aggregates. A view approves when every confirming party has approved, counting a vote only
from the participant the topology says hosts that party. The transaction approves when every view
approves. **One rejection settles a reject at once**, which releases everybody's locks sooner. A
deadline, configured on the synchronizer as a sequence offset with a wall-clock backstop, turns
silence into a `timeout` reject. The mediator remembers the verdict of every recent root, so a
replayed tree cannot draw a second, contradictory verdict.

The verdict is signed with the domain's topology key and ordered through the sequencer.

### Verdict privacy

A broadcast verdict would tell every subscriber which parties confirmed which views. So the
mediator **addresses** each verdict only to the participants that received views, and **narrows**
each copy to the counted responses for the views that participant holds. The free-text reason is
kept only for a recipient that holds the rejecting view; everyone else still gets the reason code,
from a closed set that names no party ([verdict privacy][vp]). All copies go out as one batch, so
every recipient reads the verdict at the same sequence. A broadcast **settlement notice** beside it
lets any other node holding a pending request for that root release its locks.

## Step 11: audit and apply

Each recipient **audits the verdict** against what it knows before acting on it (§11). On an
approve: no counted entry rejects; every confirming party of every view it holds and the verdict
mentions appears, approving; and its own answers are present and unaltered. If the narrowed
verdict does not mention a held view at all, the top view containing it is not written, and the participant warns that its party
map and the synchronizer's disagree. On a reject only the first check applies, because
the mediator stops reading at the first rejection. The own-answer check is what detects a response
the mediator dropped or altered. A verdict that fails the audit is treated as a reject
(`verdict_evidence`).

**On approve**, the participant writes the views that passed its own checks and discards the rest,
with a warning per discarded view. A discarded view takes its subviews with it, a conservative
approximation of Canton's valid-subtransaction rule that never keeps anything this participant
rejected. If a kept view consumes a contract a discarded view created, the participant names that
contract in a warning of its own ([tolerated inputs][ti]). The write is one Neo4j transaction that
records the root hash and the signatures as evidence on the `Transaction` node and advances the
domain's watermark. **On reject**, it writes nothing. Either way it releases its locks.

A participant that received nothing in a sequence still advances its watermark, so a gap in the
sequence numbers always means a missed message, and a node that misses one stops rather than run
on quietly wrong. A failed write after an approve also stops the node: it is behind a transaction
the network committed and has no way to catch up.

## Step 12: the answer

The submitting participant's apply loop reports its outcome for the root hash, and
`SubmitCommands` returns it to the client: the request's sequence, the verdict's sequence, the root
hash, the domain, and whether the transaction was applied, partly applied, or rejected with a
reason ([3d §7.3][3d]).

## Further reading

- [3d design: the confirmation protocol and the mediator][3d], especially §6, §8, §9, §10, §11 and §18
- [3c design: the submission service][3c]
- [Verdict privacy design][vp]
- [Tolerated inputs after the verdict][ti]
- [Piece 4: conflict detection at order time][p4]
- [Piece 5: keys and signatures for parties][p5]
- Source: [`confirm.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/confirm.rs) (the recipient's checks), [`mediator.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-sync/src/mediator.rs), [`apply.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/apply.rs) (pending state and the verdict audit), [`submission.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/submission.rs)
- [Hashes, views and the wire](hashing.md)

[3c]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-23-altcanton-3c-submission-service-design.md
[3d]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md
[vp]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-08-altcanton-verdict-privacy-design.md
[ti]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-10-altcanton-tolerated-inputs-after-verdict-design.md
[p4]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-4-order-time-conflicts-design.md
[p5]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-5-party-keys-design.md
