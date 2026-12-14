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

A client calls `SubmitCommands` on its participant, naming the parties it acts as, a command id,
a 32-byte seed, and one or more create, exercise or fetch commands. This is the submission service that 3c added
([3c][3c]).

The participant checks first that it hosts every acting party, a local party with submission
permission, and that the command is not a duplicate (see [command deduplication](#command-deduplication)
below), then interprets the commands against its own store. Contracts are WASM components, so
interpretation runs the guest code under Wasmtime and records every action the guest performs,
including nested exercises, as a Layer 1 transaction tree. It checks authorization as it goes, so a
choice body never runs on authority it was not given. A new contract runs the build of its module
that this participant vetted most recently on the synchronizer's topology; an existing one runs the build
that created it.

The participant also picks the transaction's **ledger time**, the only time a contract can read.
It is the synchronizer's current time: the wall clock on a gRPC synchronizer, as in Canton, and the latest
finalized block's time on a Solana synchronizer. If routing (step 3) lands on a synchronizer whose time has
moved more than half the tolerance away, the participant interprets again at that synchronizer's time, up
to three interpretations in all. The ledger time is never earlier than the creation time of any input
contract (a contract the transaction exercises or fetches): the participant raises it to the latest
one, waits until the synchronizer's time is within half the tolerance of it, and refuses the command as
`unavailable` if it lies more than a whole tolerance ahead
([How contracts tell the time](../theory/ledger-time.md)).

The participant derives the transaction seed, which every contract id derives from, by hashing
32 bytes of fresh randomness from the operating system with its own id and the client's seed. A client that reuses a seed still gets new contract ids, and nobody
can guess a seed to test candidate contents against a contract id. Canton's participant draws its
submission seed the same way.

**An external party never hands its key to a participant.** For such a party the client calls
`Prepare` instead, which runs steps 2 to 4 and returns the root views and root hash. The party's
wallet recomputes the root hash from those views, signs it with the party's own key, and calls
`Execute`, which continues at step 5 ([party keys][p5]).

## Step 3: decomposition into a view tree

The participant splits the transaction into **views**, which are the unit of privacy and of
confirmation ([3d §6][3d]).

- **One view per action, merged by informee role.** A view's core holds an action without its
  consequences, and its subviews are the views of those consequences. A child folds into its
  parent's core when the two have exactly the same informees with the same roles (§6.1).
- **Confirming parties are the parties with authority.** A create is confirmed by its signatories,
  an exercise or fetch by the target's signatories together with the actors. Every other informee
  of a view is a plain informee, which receives and checks the view but never votes (§6.2).
- **Every confirming party must approve.** A view's threshold is the number of its confirming
  parties; Canton's decomposition sets the same unanimous threshold. A party hosted on several
  participants approves through its own **host threshold** from the topology: approve when that
  many of its confirming hosts approve, as in Canton ([multi-host parties](../pieces/multi-host-parties.md)).
- **A view carries what a stranger needs to check it**: one node seed per core action, its input
  contracts (so a non-stakeholder actor can re-run the choice), its informees with their roles, its
  threshold, its subviews, and explicit anchors saying where each piece hangs (§6.3).

To decompose, the participant reads each input contract from its own store.

**Then it routes**, as Canton's synchronizer router does. A synchronizer is admissible when it hosts
every submitter on this node and every informee somewhere, and every recipient there has vetted the
code the views run. A synchronizer the client names is used, or the command is refused if it is not
admissible. Otherwise, when every input sits on one synchronizer that can serve every informee, that
synchronizer is used; failing that, the router ranks the admissible synchronizers by a configured priority,
then by the fewest batches of reassignments it needs (Canton's count), then by the fewest
contracts moved, then by synchronizer id. Every input not on the chosen synchronizer is
reassigned there first, each in its own earlier commit, so a failed move fails the call before the
transaction is ordered ([several synchronizers](../pieces/several-synchronizers.md)). `Prepare`
routes, and `Execute` runs the moves. After the moves the participant computes one **nullifier** per contract the transaction consumes, which the
ordering layer uses to refuse a double spend.

## Step 4: the confirmation request

The request is one batch of **addressed envelopes**:

- one **informee tree** for the mediator, holding hashes and informee data but never content;
- one **view envelope** per recipient participant, holding the maximal views whose informees
  include a party that participant hosts. Subviews travel inside their parents, so no view is sent
  twice (§6.5).

Each top view carries a **spine**, which proves where it sits in the tree without revealing the
ancestors' content ([Hashes, views and the wire](hashing.md)).

The submitter resolves every informee, plain as well as confirming, to every participant that hosts
it, using the topology. **An informee it cannot place rejects the command locally**, before anything
is ordered, because otherwise a plain informee would silently receive nothing while the transaction
committed (§8 step 4). The root hash covers the ledger time, which every envelope and the informee
tree carry. The submitting participant signs the root hash with its member key, and every envelope and
the informee tree carry that signature ([party keys][p5]).

## Steps 5 and 6: ordering and delivery

The participant submits the batch to the routed synchronizer's ordering authority. **The whole batch gets
one sequence**, so no two recipients can see its parts in different orders (§7.1). It also gets a
**record time**, which never goes backwards: the gRPC sequencer stamps its own clock, and the Solana
ordering program the cluster's `Clock`.

Before assigning a sequence, the ordering authority checks the declared nullifiers. If any
contract is already being consumed by a request in flight, the order is refused whole and no
sequence is assigned. The verdict that settles a request releases its nullifiers (the contract ids it declares it will consume; see [order-time conflicts][p4]).
A request also carries its latest acceptable record time, its ledger time plus the tolerance, and
the ordering authority refuses to order it past that (`OrderedTooLate`).

The sequencer then delivers the sequence to every subscriber, each receiving only the envelopes
addressed to it. The mediator receives the informee tree.

## Step 7: what each recipient checks

A recipient first runs **check 0**, added with party keys: the request signature must verify against the
sender's member key, and the sender must host every submitter, both as of the request's own
sequence. A local submitter's host must hold submission permission; an external submitter may be
sent by any of its hosts, since its own signature authorizes it. After it, the submitter list on
the envelope is the sender's own authenticated claim.

Next, after check 1 (the root hash is what binds the ledger time to the views), comes the
**ledger time check**, after Canton's: the request's ledger time must lie within the
synchronizer's tolerance of its record time, either side. The tolerance is a parameter on the synchronizer's
topology ledger, 60 seconds by default as in Canton. A request that fails it fails every view, with
`ledger_time`. A view whose input contract was created after the ledger time is rejected as
`input_from_the_future`, Canton's happened-before rule: nothing is used before it exists.

It then runs the rest of [3d §9][3d]'s eight checks on every view it received. **A recipient always sees a
whole subtree, never a fragment**, so it can always compare a core against everything that core
produced.

| # | Check | What it guarantees | Reason code |
|---|---|---|---|
| 1 | **Hash** | Recompute each view hash from content, then walk the spine to the envelope's root hash. This is an inclusion proof: the view really belongs to this transaction, at this place. | `view_hash` |
| 2 | **Contract ids and node seeds** | Every create's id re-derives from its node seed, and every node seed re-derives from its parent's wherever the parent is held. Only the topmost seed of a received subtree is taken as given, bound by its view hash. | `contract_id` |
| 3 | **Conformance** | Re-interpret the core in WASM, at the envelope's ledger time and with the top's required authorizers as its authority, and compare with the subtree. The claimed consequences really are what the template's choice produces, and every edge inside is authorized. | `conformance` |
| 4 | **Consistency** | Against the participant's own store: inputs are active, nothing is consumed twice. | `consistency` |
| 5 | **Root authorization** | At a root view, every required authorizer is a submitter. The base case of authorization. | `root_authorization` |
| 6 | **Grounding** | Canton's gap rule. For a top view below the root, whose parent this participant was not sent, none of its action's required authorizers is hosted here. | `grounding` |
| 7 | **Informees** | Recompute the view's informees and roles from its core and inputs, and compare with what it declares. | `informees` |
| 8 | **Conflict** | Reject a view consuming a contract already locked for another request in flight. | `conflict` |

More checks sit beside these. Before conformance, the **vetting check** rejects a view whose
subtree runs a package, a create's or an input's, that some host of one of its informees has not
vetted (`unvetted_package`), as Canton's `checkTxPackageVetting` does; and the **input check**
compares every input contract the view declares with this participant's own record of it, package,
code ref, arguments and parties (`input_contract`). Interpretation and conformance can also run an existing contract under
another build of its module, translating its stored arguments and rerunning that build's
precondition, signatories and observers, and a mismatch is `upgrade_validation`; until a request
names the build each module runs (issue #332), every node runs a contract under the build that
created it ([The topology ledger](../pieces/topology.md)). **Check 4 runs again over every top view
together**, because two tops of one transaction could each consume the same contract and each pass
check 4 alone (§9). The **synchronizer check** of [several synchronizers](../pieces/several-synchronizers.md) rejects a view whose held contract sits on a different
synchronizer from the one that delivered the request (`wrong_domain`). The **coverage check** of [order-time conflicts](../pieces/order-time-conflicts.md)
rejects a consume of a held contract that the request did not declare as a nullifier. Last,
the **inactive-input check** is Canton's `InactiveContracts` rule: a contract the transaction uses,
which a view exercises or fetches (an input contract), created in no received view, that this participant does not hold as active rejects that
view (`consistency`) when a stakeholder of it is a confirming party of the view hosted here with
confirming permission. The view carries a copy of each such contract, written by the submitter, and
the copy's id proves only that the copy is intact, since anyone can pick a
fresh salt (a recipient never sees the transaction that created the contract, so it cannot tell
a real salt from an invented one); this check is what proves the contract exists, because a stakeholder's confirming host
stored it from its creation on.

### Why these checks are enough

**Authorization goes down one level**, as in Canton: a consequence is authorized by its parent's
target signatories and actors alone, so every step can be checked where both its ends are visible.
A recipient holds each view it received together with everything below it, and conformance re-runs
it with an interpreter that checks each step as it goes, so it checks every step inside. The one
step it cannot see is a top view's link to its parent. Had this participant hosted
one of that action's required authorizers, the party would have confirmed the parent and the
participant would have been sent it, so receiving the view without its parent shows the party is
hosted elsewhere, where its own participant judges it. That is Canton's
`checkAuthorizersAreNotHosted` rule, and since 2026-12-04 it is all check 6 holds, as it is all
Canton's `AuthorizationValidator` holds. Check 6 runs last, and only for a top that passed every
other check.

**Check 5 trusts the spine to say which view is a root, and the submitter builds the spine.** A
submitter can invent a parent above a real root view, and every recipient then skips check 5 on
it. The same rule still catches it: a party the action needs is not a submitter, its participant
receives the view without a parent, and check 6 rejects there if that participant is honest. Canton
reads a view's position from the submitter's tree in the same way ([3d §18.3][3d], issue #92).

Check 4 is decisive only at a contract's signatories, who both confirm and hold it (§18.1).

**A store failure is not a rejection.** If the participant's own database fails during validation,
the node answers nothing and stops, so no local fault ever reaches the wire as a verdict on the
transaction (§11).

Having checked, the participant **locks** each contract consumed by views it would apply and that it
holds, and records the request as pending, keyed by its root hash. A second in-flight request with
the same root hash is rejected as `duplicate_request`.

### Command deduplication

A client that gets no answer may send its command again, and without a guard the command could
commit twice. Each request carries a **command id**, and a *change* is that id together with the set
of parties it acts as, as in Canton's command deduplication. The submitting participant keeps a
`dedup` table in its own database, outside the event graph:

- While one submission of a change is in flight, another is refused with `ABORTED`.
- Once a change is accepted, every resend is refused with `ALREADY_EXISTS` for the deduplication
  window, seven days by default from the acceptance.
- Only a rejection, or a failure that shows nothing was ordered, frees the change for a retry. A
  submission that may have been ordered and was never answered keeps it refused, since it may have
  committed.

The acceptance is written in the same database transaction that commits the transaction itself, so
a participant that stops between applying a transaction and answering its client still refuses the
resend after a restart. `Prepare` and `Execute` go through the same table. Reassignments carry no
command id and are not deduplicated.

## Step 8: confirmation responses

A participant that hosts a confirming party of any view it received, with a permission to confirm,
sends **one batched response** to the mediator through the sequencer, with an entry per view it
confirms, approving or rejecting with a reason code. Every such host of a party answers for it. The
response is signed with the participant's member key. A participant that hosts no confirming party
that way sends nothing; it still validates, and it will filter what it writes.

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
   confirming parties, and every confirming party has at least its host threshold of confirming
   hosts as of the request's own sequence.
5. **Its limits** (issue #95): a tree with more views than `--max-tree-views` (1,000 by default,
   a guest transaction's whole action budget) is `malformed_tree`, checked before steps 2 to 4.
   A well-formed tree that arrives while the mediator already runs `--max-live-requests`
   aggregations (10,000), or whose bytes would take the live trees past `--max-live-bytes`
   (256 MiB), is rejected at once as `mediator_overloaded`. Canton's mediator keeps no such count,
   and bounds the same memory through its request size limit and the sequencer's traffic
   control, which this transport does not have.

Topology is always read **at the request's sequence, never later**, so a submitter cannot move the
expected set of voters by waiting.

It then aggregates, keeping one vote per view and confirming party, with the party's threshold and
confirming hosts fixed at the request's sequence. It counts a vote only from one of those hosts, and
a host's first vote stands. A party approves a view when its threshold of hosts approve, and rejects
when its threshold reject or approval becomes unreachable, as in Canton. A view approves when every
confirming party has approved, and the transaction when every view approves. **A party that can no
longer approve settles a reject at once**, which releases everybody's locks sooner. A
deadline, the request's record time plus a confirmation timeout (30 s by default, as in Canton),
with a wall-clock backstop for a quiet network, turns silence into a `timeout` reject. Counting
record time rather than messages means junk traffic cannot hurry it.

**The mediator remembers every root it settles, for twice the ledger time tolerance** (issue
#165), counted in record time from the later of the record time it settled at and the ledger time
its tree binds: 120 s at the default tolerance. A tree replayed in that window draws the same
reject again, or an approved root's settlement notice. Past it, every honest confirmer rejects a
tree for that root on its ledger time anyway, so a replay cannot draw an approve that contradicts
the first verdict. This is Canton's `mediatorDeduplicationTimeout`, which must be at least twice
its time tolerance. A raised tolerance stretches the window of every root still kept.

Three cases fall outside that. A tree whose root binds no ledger time, a reassignment's or one
that misstates its time, is kept from its record time alone, and a reassignment is held to its
contract's activeness instead. A root forgotten before the tolerance is raised can be approved
under the new one, a raise Canton refuses without a `force` flag. And `--max-settled-roots`
(100,000) and `--max-settled-bytes` (256 MiB) cap the record against a flood: past either, the
root settled first is forgotten early, with a warning.

On a Solana synchronizer the mediator reads the chain from genesis, and it reads its own verdicts back
from that history, with each tree's ledger time, so a restart keeps every root whose window is
still open, within the same caps. A gRPC synchronizer's order lives in the `altcanton-sync` process's memory, so its
restart is a new history.

The verdict is signed with the synchronizer's topology key and ordered through the sequencer.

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
approve: a counted rejection stands only for a party that still reached its threshold; every
confirming party of every view it holds and the verdict mentions reached its threshold in approvals
from distinct confirming hosts; and every counted entry in its own name is its own answer,
unaltered. If the narrowed verdict does not mention a held view at all, the top view containing it
is not written, and the participant warns that its party map and the synchronizer's disagree. A
reject is not audited, because it writes nothing. The own-answer check is what detects a response
the mediator altered, or dropped for a party this participant settles alone. A verdict that fails the audit is treated as a reject (`verdict_evidence`).

**On approve**, the participant writes the views that passed its own checks and discards the rest,
with a warning per discarded view. A host its co-hosts outvoted also writes a top it rejected only
at check 5 or 6, with an `outvoted` warning naming the check, so the hosts of one party hold the
same contracts; a view that failed any other check is never written. A discarded view takes its
subviews with it, a conservative approximation of Canton's valid-subtransaction rule that never
keeps anything this participant rejected on a check that blocks. If a kept view consumes a contract
a discarded view created, the participant names that contract in a warning of its own
([tolerated inputs][ti]). The write is one SurrealDB script that records the root hash and the
signatures as evidence on the `transaction` record and advances the
synchronizer's watermark. **On reject**, it writes nothing. Either way it releases its locks.

A participant that received nothing in a sequence still advances its watermark, so a gap always
means a missed message, and the node stops rather than run on quietly wrong. So does a failed write
after an approve.

## Step 12: the answer

The submitting participant's apply loop reports its outcome for the root hash, and
`SubmitCommands` returns it to the client: the request's sequence, the verdict's sequence, the root
hash, the synchronizer, and whether the transaction was applied, partly applied, or rejected with a
reason ([3d §7.3][3d]).

## Further reading

- [3d design: the confirmation protocol and the mediator][3d], especially §6, §8, §9, §10, §11 and §18
- [3c design: the submission service][3c]
- [Verdict privacy design][vp]
- [Tolerated inputs after the verdict][ti]
- [Piece 4: conflict detection at order time][p4]
- [Piece 5: keys and signatures for parties][p5]
- [Multi-host parties design][mh]
- [Synchronizer router design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-12-03-altcanton-synchronizer-router-design.md)
- [Ledger time design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-12-02-altcanton-ledger-time-design.md)
- Source: [`confirm.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/confirm.rs) (the recipient's checks), [`mediator.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-sync/src/mediator.rs), [`apply.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/apply.rs) (pending state and the verdict audit), [`submission.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/submission.rs)
- [Hashes, views and the wire](hashing.md)

[3c]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-23-altcanton-3c-submission-service-design.md
[3d]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md
[vp]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-08-altcanton-verdict-privacy-design.md
[ti]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-10-altcanton-tolerated-inputs-after-verdict-design.md
[p4]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-4-order-time-conflicts-design.md
[p5]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-5-party-keys-design.md
[mh]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-11-30-altcanton-multi-host-parties-design.md
