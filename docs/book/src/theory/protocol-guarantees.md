# What the protocol guarantees

The [confirmation protocol](../architecture/transaction-lifecycle.md) is how a transaction commits
across participants that each see only part of it. This chapter states what that protocol
promises, under which assumptions, and how each promise compares with the guarantees Canton
lists for its own protocol. It is the reference for anything that checks the promises: tests, the
[proofs](formal-verification.md), and the Quint model of the protocol
([#477](https://github.com/gyorgybalazsi/alt-canton/issues/477)).

## Who we trust

A promise only means something together with what it assumes. alt-canton assumes:

- **The sequencer is honest.** It orders every item it accepts once, stamps it with a record time
  that never goes backwards, and delivers it to every subscribed member in that order. On a
  [Solana synchronizer](../pieces/solana-ordering.md) the chain plays this part, and every node
  reads the order for itself.
- **The mediator is honest.** It counts the votes as the rules say and orders one verdict per
  request.
- **Participants are not trusted.** A submitter may lie about what a transaction contains, and a
  confirming participant may vote anything. Each participant protects its own store by its own
  checks.
- **Each view has an honest confirmer.** For every view of a transaction, at least one confirming
  party (a party whose approval the view needs) is hosted by participants that follow the
  protocol, enough of them to reach that party's threshold on a
  [multi-host party](../pieces/multi-host-parties.md). This is the hypothesis behind global
  agreement below.

**Canton trusts less.** Its sequencer and mediator can each be a group that tolerates some faulty
members (fewer than a third, by its BFT ordering), where alt-canton runs one of each per
synchronizer ([alt-canton and Canton](../concepts/canton.md#what-alt-canton-does-not-have)).
Closing this gap is [#490](https://github.com/gyorgybalazsi/alt-canton/issues/490).

## The two guarantees

### Local soundness

**An honest participant's store holds only views that passed its own checks.** The participant
re-runs the contract code of every view it receives and runs the
[checks of step 7](../architecture/transaction-lifecycle.md#step-7-what-each-recipient-checks). On an
approving verdict it writes the views that passed and discards the rest, with a warning. This
needs no assumption about any other participant.

One exception is deliberate: a host that its co-hosts outvoted writes a view it rejected **only**
at the authorization checks (checks 5 and 6), so that every host of one party holds the same
contracts. A view that failed any other check is never written.

### Global agreement

**When the mediator approves a transaction, every honest participant applies it whole**,
provided each view has an honest confirmer. Approval means every confirming party of every view
approved, so for each view at least one honest participant re-ran it and found it valid: the code
produced exactly this view, the contract ids derive correctly, the informees are the right ones,
and every action is authorized. A view one honest participant finds valid is valid for every
honest participant, so none of them discards anything.

Three properties carry the argument:

- **Coverage.** Every view has at least one confirming party, because every action names its
  contract's signatories (the parties whose consent created it). The mediator refuses a tree
  with a view nobody confirms.
- **Binding.** The views form a Merkle tree over their content (each view's hash covers its
  content and its children's hashes), so a submitter cannot show two participants different
  content under one transaction ([Hashes, views and the wire](../architecture/hashing.md)).
- **Unanimity.** A view approves only when every confirming party approves, so one honest
  rejection stops the transaction.

**The contrapositive is the useful part.** A participant that discards a view under an approving
verdict has evidence that the hypothesis failed: every confirmer of that view answered
dishonestly, or none was reached. A discard is an alarm, not routine, which is why it is logged as
a warning.

**An honest participant can still hold less than the approved transaction**, when it discards a
view it rejected. Canton states it the same way: the ledger is the valid views, and each
participant filters out the invalid views it can see.

## Canton's five properties, and ours

Canton's protocol specification lists five guarantees
([Key Properties](https://docs.canton.network/overview/reference/canton-protocol-specification#key-properties),
read 2026-12-13). Each has an alt-canton counterpart.

| Property | Canton | alt-canton | Same or different |
|---|---|---|---|
| [Privacy](#privacy) | Each party sees only the parts of a transaction relevant to it; sequencers and mediators cannot read payloads. | Each participant receives only the views its parties are informees of; the mediator receives hashes and informee lists, no payloads. | Same for parties and the mediator. **Different for the sequencer**, which reads every envelope. |
| [Integrity](#integrity) | A transaction commits only if all required stakeholders confirm and the contract logic passes for every signatory. | Local soundness and unanimity: every confirming party must reach its threshold of approvals, each after re-running the code. | Same rule. |
| [Consistency](#consistency) | One global order per synchronizer prevents double spends. | The same order, plus locks at the ordering layer and at each participant. | Same result; the order-time lock is our addition. |
| [Finality](#finality) | Once a commit verdict is sequenced, the result is final: no forks. | The same, and a replayed transaction draws the same outcome. | Same, with a stated window. |
| [Liveness](#liveness) | Progress while fewer than a third of the ordering nodes are faulty. | Progress while the one sequencer and the one mediator run. | **Different**: no fault tolerance in ordering, and two known gaps. |

### Privacy

**Each participant receives only the views its hosted parties are informees of** (the parties a
view must be shown to), and their [projection](../concepts/ledger-model.md) is all it stores. The
mediator learns a transaction from its informee tree: the view hashes and who must confirm each
view, never the contract data. Verdicts are addressed only to the participants that received
views, and each copy is narrowed to the views that participant holds
([verdict privacy](../architecture/transaction-lifecycle.md#verdict-privacy)).

**Where we differ.** Canton encrypts each view for its recipients, so its sequencer orders what it
cannot read. alt-canton does not encrypt views yet, so its sequencer reads every envelope. TLS
protects the connection only.

### Integrity

**A transaction commits only if every confirming party of every view approves**, and a party
approves only when its threshold of hosts approve. Each confirming host re-runs the contract code
before it votes, and local soundness keeps any view a participant itself rejected out of its
store. This is Canton's rule, including the
[multi-host thresholds](../pieces/multi-host-parties.md).

### Consistency

**No contract is spent twice.** The synchronizer's single order makes every participant resolve a
conflict the same way: the transaction ordered first wins. Between a request and its verdict,
where the order alone does not decide, two kinds of lock hold the contracts it consumes:

- **At the ordering layer**, the sequencer refuses a second request that consumes a contract an
  undecided request already consumes ([order-time conflicts](../pieces/order-time-conflicts.md)).
  It compares hashes the submitter declares, without seeing any contract. Canton detects these
  conflicts only at the participants; this lock is our addition.
- **At each participant**, check 8 refuses a view whose contract another pending request locks,
  as Canton's participants do.

**Why one signatory's check is enough.** A contract's signatories see every action on it, so each
contract's whole history sits in some honest participant's store, and that participant's check
decides for everyone ([Why local validation is enough](local-validation.md)).

### Finality

**A verdict, once ordered, is final.** There is one order and no reorganization of it, so no
participant ever undoes a committed transaction. If the same transaction is submitted again, the
mediator answers with the outcome it gave the first time, for twice the ledger time tolerance
(120 s by default). After that window every honest confirmer rejects the transaction anyway,
because its ledger time is too old.

The window is also its limit. The mediator forgets a root early when its record of settled roots
reaches its caps, and a gRPC synchronizer's mediator forgets them all when it restarts (its order
lives in memory); a Solana synchronizer's mediator reads them back from the chain.
[ACS commitments](../pieces/acs-commitments.md) detect after the fact any participants whose
shared contracts diverged.

### Liveness

**A request does not wait for ever on a silent participant.** The mediator rejects it with
`timeout` once the confirmation timeout (30 s of record time by default) has passed, and the
rejection releases every lock it held. A party that can no longer reach its threshold settles a
rejection at once.

**Where we differ.** Canton's liveness survives faulty ordering nodes; alt-canton's needs its one
sequencer and its one mediator to run. Two gaps are known:

- A request whose informee tree never reaches the mediator holds the participants' locks until
  they restart ([#484](https://github.com/gyorgybalazsi/alt-canton/issues/484)).
- A mediator whose subscription drops on a quiet network goes unnoticed until the next submit
  ([#485](https://github.com/gyorgybalazsi/alt-canton/issues/485)).

## What is proved, and what is only argued

**Global agreement is argued on paper, not proved.** Canton states the equivalent guarantee in
prose and publishes no proof either. What we have:

- **Kani proofs** of individual functions: contract arithmetic, the canonical encoding and the
  checks a peer's input reaches ([What the proofs prove](formal-verification.md)). They say nothing about several
  processes at once.
- **A Quint model** of the confirmation protocol ([#477](https://github.com/gyorgybalazsi/alt-canton/issues/477)),
  which will check integrity, consistency, finality, liveness and local soundness over every order
  of events on a small network. Privacy is outside it: the model holds no transaction content.
- **Proofs for every network size**, from the same model, are a research item
  ([#489](https://github.com/gyorgybalazsi/alt-canton/issues/489)).

## Known gaps

- Locks held by a request whose informee tree never reaches the mediator
  ([#484](https://github.com/gyorgybalazsi/alt-canton/issues/484)).
- A dropped mediator on a quiet network ([#485](https://github.com/gyorgybalazsi/alt-canton/issues/485)).
- The mediator's name is configured in each process and never compared; a mismatch stalls every
  transaction the participant submits ([#486](https://github.com/gyorgybalazsi/alt-canton/issues/486)).
- Views are not encrypted, so the sequencer reads them (see [Privacy](#privacy)).
- One sequencer and one mediator per synchronizer, with no fault tolerance
  ([#490](https://github.com/gyorgybalazsi/alt-canton/issues/490)).

## Further reading

- [Life of a transaction](../architecture/transaction-lifecycle.md): every step and check the
  guarantees rest on.
- [Why local validation is enough](local-validation.md): the per-contract consistency argument.
- Canton: [protocol specification](https://docs.canton.network/overview/reference/canton-protocol-specification),
  [ledger integrity](https://docs.canton.network/overview/reference/ledger-model/integrity).
