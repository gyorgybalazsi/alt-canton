# What the protocol guarantees

The [confirmation protocol](../architecture/transaction-lifecycle.md) is how a transaction commits
across participants that each see only part of it. This chapter states what that protocol
promises, under which assumptions, and how each promise compares with the guarantees Canton
lists for its own protocol. It is the reference for anything that checks the promises: tests, the
[proofs](formal-verification.md), and the Quint model of the protocol
([#477](https://github.com/gyorgybalazsi/alt-canton/issues/477)).

A few words recur. A **view** is a part of a transaction that some parties must see: one
action, such as an exercise of a choice on a contract, with everything that action led to. Its
**informees** are the parties that must see it, chiefly the contract's stakeholders (its
signatories and observers) and the choice's actors. A participant receives only the views whose
informees include a party it hosts, so it never sees the rest of the transaction. View is
Canton's word too; the ledger model calls what a party sees its
[projection](../concepts/ledger-model.md). A transaction's **root hash** names it on the wire. **Record time** is the
time the sequencer stamps on each item it orders. The **informee tree** is what the mediator
receives: each view's hash and the parties that must confirm it. A request **settles** when the
mediator orders its verdict.

## Who we trust

A promise only means something together with what it assumes. alt-canton assumes:

- **The ordering is honest.** On a gRPC synchronizer, one sequencer orders every item it accepts
  once, stamps a record time that never goes backwards, and delivers each item, in order, to the
  members it is addressed to (a broadcast to all of them). It keeps no state across a restart,
  so a restarted gRPC synchronizer starts a new history, numbered from 0. On a
  [Solana synchronizer](../pieces/solana-ordering.md) the chain orders and every node reads the
  order for itself; the relay that carries the batches is trusted only to deliver them.
- **The mediator is honest.** It counts the votes as the rules say and orders one verdict per
  request. The synchronizer's topology key, which signs topology changes and verdicts, is held
  by the synchronizer.
- **Participants are not trusted.** A submitter may lie about what a transaction contains, and a
  confirming participant may vote anything. Each participant protects its own store by its own
  checks.
- **Each view has a confirming party that dishonest hosts cannot speak for.** For every view, at
  least one confirming party (a party whose approval the view needs) has fewer dishonest
  confirming hosts than its threshold, so dishonest hosts cannot approve for it on their own. For
  a party with one host, that host is honest. This is Canton's bound
  ([multi-host parties](../pieces/multi-host-parties.md)), and global agreement below rests on
  it.
- **Hashes and signatures hold.** Nobody finds two contents with one hash or forges a signature.

**Trusting a single sequencer and a single mediator is a temporary gap with Canton.** Canton
trusts less: its ordering layer is fault-tolerant (it makes progress while fewer than a third of
its ordering nodes are faulty), and its mediator can be a group whose verdict needs a threshold of
its members. alt-canton runs one sequencer and one mediator per synchronizer. We intend to close
this gap: [#490](https://github.com/gyorgybalazsi/alt-canton/issues/490).

## The two guarantees

### Local soundness

**An honest participant's store holds only views that passed its own checks.** For every view
it receives, the participant runs the view's action itself and checks that it gives exactly the
result the submitter recorded (Canton calls this model conformance). It also runs the other
[checks of step 7](../architecture/transaction-lifecycle.md#step-7-what-each-recipient-checks). On an
approving verdict it writes the views that passed and discards the rest, with a warning. This
needs no assumption about any other participant.

**One exception is deliberate.** Under an approving verdict, a participant also writes a view it
rejected **only** at the authorization checks (checks 5 and 6), trusting the verdict on
authorization, and logs `outvoted`. This keeps the hosts of one party in agreement where honest
hosts can disagree: whether a party is hosted here, for example, differs from host to host. A view
that failed any other check, such as the re-run or the contract's activeness, is never
written.

### Global agreement

**When the mediator approves a transaction, every honest participant agrees on what it is, and
writes every view it checks to be valid.** Approval means every confirming party of every view
approved, so under the hypothesis above at least one honest participant re-ran each view and
found it valid in the ways that do not depend on its own store: re-running its action produced
exactly this view, the contract ids derive correctly, the informees are the right ones, and every action is
authorized. Those results are the same at every honest participant.

Three properties carry the argument:

- **Coverage.** Every view has at least one confirming party, because every action names its
  contract's signatories (the parties whose consent created it). The mediator refuses a tree
  with a view nobody confirms.
- **Binding.** The views form a Merkle tree over their content (each view's hash covers its
  content and its children's hashes), so a submitter cannot show two participants different
  content under one transaction ([Hashes, views and the wire](../architecture/hashing.md)).
- **Unanimity.** A view approves only when every confirming party approves, so one honest
  rejection stops the transaction.

**An honest participant can still write less than the approved transaction.** The checks that
read a participant's own state can fail at one honest participant and pass at another: whether
an input contract is still active here, whether this participant loaded and vetted the package,
whether this participant already holds a conflicting request. Such a participant discards the
view, with a warning, and so does one whose verdict, narrowed for privacy, does not mention a
view it holds. The multi-host demo shows it: `p3` has not loaded the package's WebAssembly component, rejects, is
outvoted and discards. **A discard is an alarm, not routine:** either the hypothesis failed, or
this participant's state or configuration differs from its co-hosts'.

## Canton's five properties, and ours

Canton's protocol specification lists five guarantees
([Key Properties](https://docs.canton.network/overview/reference/canton-protocol-specification#key-properties),
read 2026-12-13). Each has an alt-canton counterpart.

| Property | Canton | alt-canton | Same or different |
|---|---|---|---|
| [Privacy](#privacy) | Each party sees only the parts of a transaction relevant to it; sequencers and mediators cannot read payloads. | Each participant receives only the views its parties are informees of. | **Different**: views are not encrypted yet, so the synchronizer can read them ([#491](https://github.com/gyorgybalazsi/alt-canton/issues/491)). |
| [Integrity](#integrity) | A transaction commits only if all required stakeholders confirm and the contract logic passes for every signatory. | Every confirming party must reach its threshold of approvals, each after re-running the view's action. | Same rule; **differs** on what an outvoted host writes. |
| [Consistency](#consistency) | One global order per synchronizer prevents double spends. | The same order, plus locks at the ordering layer and at each participant. | Same result; the order-time lock is our addition. |
| [Finality](#finality) | Once a commit verdict is sequenced, the result is final: no forks. | The same within one history of the synchronizer. | Same on Solana; **different** across a gRPC synchronizer's restart. |
| [Liveness](#liveness) | Progress while fewer than a third of the ordering nodes are faulty. | Progress while the synchronizer's processes (and, on Solana, the chain) run. | **Different**: no fault tolerance yet ([#490](https://github.com/gyorgybalazsi/alt-canton/issues/490)), and known gaps. |

### Privacy

**Each participant receives only the views its hosted parties are informees of**,
and their [projection](../concepts/ledger-model.md) is all it stores.
The mediator's informee tree carries view hashes and who must confirm each view, not the contract
data. Verdicts are addressed only to the participants that received views, and each copy is
narrowed to the views that participant holds
([verdict privacy](../architecture/transaction-lifecycle.md#verdict-privacy)).

**Unencrypted views are a temporary gap with Canton.** Canton encrypts each view for its
recipients, so its sequencers and mediators cannot read payloads. alt-canton does not encrypt
views yet, so:

- the sequencer reads every envelope it orders, and the mediator runs in the same synchronizer
  process;
- a confirmer's free-text rejection reason can quote contract data, and it travels to the
  mediator;
- members do not yet authenticate to the sequencer, so anyone who reaches it can subscribe as a
  participant and read that participant's views
  ([#387](https://github.com/gyorgybalazsi/alt-canton/issues/387)).

We intend to close it by encrypting each view for its recipients, as Canton does
([#491](https://github.com/gyorgybalazsi/alt-canton/issues/491)).

### Integrity

**A transaction commits only if every confirming party of every view approves**, and a party
approves only when its threshold of hosts approve. Each confirming host re-runs the view's action
before it votes. This is Canton's rule, including the
[multi-host thresholds](../pieces/multi-host-parties.md).

**Where we differ, a temporary gap with Canton.** An outvoted host writes a view it rejected
only on authorization grounds (see [local soundness](#local-soundness)). A host can also reject because its own store disagrees
with the others' about an input contract: in that host's store the contract is already archived,
or was never created. Canton's outvoted host writes such a view all the same, because the
verdict wins over its local state, and its store follows the other hosts. alt-canton's host
discards it: writing it would archive, in that host's store, a contract the store already shows
as archived or does not hold at all, and the store refuses both. Neither system archives a contract twice on the ledger;
the two differ only in how a host whose store has already drifted from its peers responds. We
intend to follow Canton here
([#493](https://github.com/gyorgybalazsi/alt-canton/issues/493)).

### Consistency

**No contract is spent twice.** The synchronizer's single order makes every participant resolve a
conflict the same way: the transaction ordered first wins. Between a request and its verdict,
when the order has not yet decided which of two requests commits, two kinds of lock hold the
contracts a request consumes:

- **At the ordering layer**, the sequencer refuses a second request that consumes a contract an
  undecided request already consumes ([order-time conflicts](../pieces/order-time-conflicts.md)).
  It compares hashes the submitter declares (nullifiers), and a lock can be taken over once it is
  older than a set age (60 s by default). Canton detects these conflicts only at the participants;
  this lock is our addition.
- **At each participant**, check 8 refuses a view whose contract another pending request locks,
  as Canton's participants do.

**Why one signatory's check is enough.** A contract's signatories see every action on it, so if
one of them is hosted by an honest participant, that participant's store holds the contract's
whole history and its check decides for everyone
([Why local validation is enough](local-validation.md)).

### Finality

**A verdict, once ordered, is final within the synchronizer's history.** On a Solana synchronizer
that history is the chain's, and nothing undoes it. A gRPC synchronizer keeps its order in memory,
so a restart starts a new history from sequence 0; the participants stop on the gap rather than
mix the two.

**A replay gets the same answer.** If the same transaction is submitted again, the mediator
answers with the outcome it gave the first time, for twice the ledger time tolerance (120 s by
default), counted from the later of the record time it settled at and the transaction's ledger
time. After that every honest confirmer rejects it anyway, because its ledger time is too old.
The mediator can forget a root sooner: when its record of settled roots reaches its caps, and on
a gRPC synchronizer's restart. A Solana synchronizer's mediator reads them back from the chain.
[ACS commitments](../pieces/acs-commitments.md) detect after the fact any participants whose
shared contracts diverged.

### Liveness

**A request does not wait for ever on a silent participant.** The mediator rejects it with
`timeout` once the confirmation timeout has passed (30 s of record time by default, with a
wall-clock backstop for a quiet network), and every participant releases the locks it held when
it reads that verdict. A party that can no longer reach its threshold is rejected at once.

**Where we differ.** Canton's liveness survives faulty ordering nodes; alt-canton's needs its
synchronizer's processes to run: the sequencer and mediator on gRPC, and on Solana the chain, the
relay and the mediator. That gap is temporary
([#490](https://github.com/gyorgybalazsi/alt-canton/issues/490)). In both systems a party also
needs enough of its confirming hosts to answer.

## What is proved, and what is only argued

**Global agreement is argued on paper, not proved.** Canton states the equivalent guarantee in
prose and publishes no proof either. What we have:

- **Kani proofs** of individual functions: contract arithmetic, the canonical encoding, the
  ledger time check and the bounds of a payload's numbers
  ([What the proofs prove](formal-verification.md)). They say nothing about several processes at
  once.
- **A Quint model** of the confirmation protocol, which checks integrity, consistency,
  finality, liveness, local soundness and global agreement over every order of events on small
  networks ([What the model checks](protocol-model.md)). Its first stage assumes one host per
  party, honest submitters and no crashes. Privacy is outside it: the model holds no transaction
  content.
- **Proofs for every network size**, from the same model, are a research item
  ([#489](https://github.com/gyorgybalazsi/alt-canton/issues/489)).

## Known gaps

- One sequencer and one mediator per synchronizer, with no fault tolerance; temporary
  ([#490](https://github.com/gyorgybalazsi/alt-canton/issues/490)).
- Views are not encrypted yet; temporary ([#491](https://github.com/gyorgybalazsi/alt-canton/issues/491)).
- Members do not yet authenticate to the sequencer
  ([#387](https://github.com/gyorgybalazsi/alt-canton/issues/387)).
- Locks held by a request whose informee tree never reaches the mediator
  ([#484](https://github.com/gyorgybalazsi/alt-canton/issues/484)).
- An outvoted host whose store has drifted discards a view it rejected on activeness, where
  Canton's writes it; temporary ([#493](https://github.com/gyorgybalazsi/alt-canton/issues/493)).
- A dropped mediator on a quiet network ([#485](https://github.com/gyorgybalazsi/alt-canton/issues/485)).
- The mediator's name is configured in each process and never compared; a mismatch stalls every
  transaction the participant submits ([#486](https://github.com/gyorgybalazsi/alt-canton/issues/486)).
- A recipient that holds none of a view's input contracts checks the informees against the
  submitter's declared copy of those contracts, which nothing authenticates yet.
- An approved transaction can be written by none of its participants, when a replay's
  settlement notice is ordered before the transaction's verdict; found by the model
  ([#496](https://github.com/gyorgybalazsi/alt-canton/issues/496)).
- Anyone who resends an in-flight request can get it rejected: a participant's refusal of the
  copy can be ordered before its own approve of the original
  ([#497](https://github.com/gyorgybalazsi/alt-canton/issues/497)).
- Two suspected gaps, found by reading the code, which the model's later stages are to confirm
  or refute: a participant that restarts between a request and its verdict may silently never
  write a committed transaction ([#494](https://github.com/gyorgybalazsi/alt-canton/issues/494)),
  and a replay during one narrow fallback may be told "approved" for a transaction that was
  rejected ([#495](https://github.com/gyorgybalazsi/alt-canton/issues/495)).

## Further reading

- [Life of a transaction](../architecture/transaction-lifecycle.md): every step and check the
  guarantees rest on.
- [Why local validation is enough](local-validation.md): the per-contract consistency argument.
- Canton: [protocol specification](https://docs.canton.network/overview/reference/canton-protocol-specification),
  [ledger integrity](https://docs.canton.network/overview/reference/ledger-model/integrity).
