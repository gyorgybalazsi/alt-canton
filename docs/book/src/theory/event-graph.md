# Why we call it an event graph

This book calls a Canton ledger an **event graph**. Canton's own documentation never uses that name. It speaks of a ledger, a transaction graph and a causality graph, and the Canton Network white paper draws a transaction graph of its own. This chapter sets out what each of those names means, explains why the white paper's picture is misleading, and gives our reasons for choosing a name of our own.

> **The short answer.** A ledger changes through events: a contract is created, a choice is exercised on it, it is fetched. Those events, not the contracts, are what refer to earlier contracts. So we draw the events as the nodes of the graph. Canton's documentation has the same picture, but it gives it no name of its own, and the name it uses also covers a picture that leaves the events out.

## The graphs in Canton's vocabulary

Canton's ledger model reference ([Structure](https://docs.canton.network/overview/reference/ledger-model/structure), [Causality](https://docs.canton.network/overview/reference/ledger-model/causality), [Privacy](https://docs.canton.network/overview/reference/ledger-model/privacy), read 2026-12-03) and the [Canton Network white paper](https://www.canton.network/hubfs/Canton/Canton%20Network%20-%20White%20Paper.pdf) use these structures:

| Name | Where | Nodes | Edges |
|---|---|---|---|
| **Action tree** | Structure: "hierarchical action structure" | the action nodes of one transaction: creates, exercises, fetches | from an exercise to its consequences |
| **Ledger** | Structure: "a directed acyclic graph (DAG) where the vertices are commits" | commits | an order between commits |
| **Transaction graph** (documentation) | Structure: arrows over the ledger that "link each Exercise and Fetch action to the Create action of the input contract", so that "the ledger forms a transaction graph in the sense of a UTXO blockchain" | actions | from an exercise or fetch to the create of the contract it uses |
| **Causality graph** | Causality: "a finite directed acyclic graph of transactions that is transitively closed" | whole transactions | one transaction must come before another |
| **Transaction graph** (white paper) | Figure 1, "Example transaction graph with sub-transaction privacy" | contracts | from a contract to another contract, an "archiving" or a "non-archiving reference" |

The name *transaction graph* covers two different objects. In the documentation its nodes are actions; in the white paper they are contracts. The Privacy page also speaks of "the overall transaction graph" without saying which it means. The causality graph is a third object, whose nodes are whole transactions. That is one reason to use a name of our own.

## What the white paper's picture shows

Figure 1 of the white paper shows a small ledger seen by Alice and by Bob. Each box is a contract, coloured as active or archived. Arrows run from a newer contract to an older one: a solid arrow is an "archiving reference", and a dashed arrow is a "non-archiving reference". In short:

```text
initial contracts         transaction 1

  [A] <──── archiving ────── [X]
  [S] <─ ─ non-archiving ─ ─ ┘
```

**A contract never refers to another contract.** A contract is data: a template and its arguments. What refers to an existing contract is an **event**:

- an **exercise** names the contract it acts on, and if the choice is consuming, it archives that contract;
- a **fetch** reads a contract and leaves it active;
- a **create** brings a new contract into being, as a consequence of the exercise that ran it, or as a root action of its transaction.

So an "archiving reference" is really a consuming exercise pointing at the event that created its target, and a "non-archiving reference" is a fetch or a non-consuming exercise doing the same. The new contract does not refer to anything. It was created by the exercise, which is its parent in the action tree. Figure 1 leaves out the exercises altogether, yet **the exercises are what record each change on the ledger**: who acted, which choice, with which argument, and what followed.

**In fairness to the authors**, the figure is meant to be as simple as possible, and in one special case it reads correctly as a shorthand. If a template has a single choice, and that choice archives its target and creates one successor, then "the new contract archives the old one" abbreviates "the choice on the old contract archived it and created the new one". That is a contract update in its simplest form.

**The shorthand breaks in any richer transaction.** A choice can create several contracts, and it can exercise further choices, which can create contracts and exercise choices in turn, to any depth. Once one transaction archives two contracts and creates two, an arrow from contract to contract cannot say which exercise did what. It cannot show that the changes belong to one decision. It also cannot tell a fetch from a non-consuming exercise, though only the second runs a choice with consequences.

## The ticket purchase, both ways

The demo in [canton-event-graph-demo](https://github.com/gyorgybalazsi/canton-event-graph-demo) buys a ticket on a Canton sandbox. Its Daml model has three templates:

- `Cash`, issued by a bank, with a non-consuming `Transfer` choice that creates the new holding and archives the old one;
- `TicketOffer`, from an organizer to a buyer, with a consuming `Accept` choice;
- `TicketAgreement`, signed by both.

Alice accepts the offer in one transaction. Her `Accept` fetches her cash and checks its amount against the price, exercises `Transfer` on it to pay the organizer, and creates the ticket agreement. As an event graph:

```text
transaction
  └─ exercised Accept ─────target, consumes──> created TicketOffer   (an earlier transaction)
       ├─ fetched ─────────target────────────> created Cash (Alice)  (an earlier transaction)
       ├─ exercised Transfer ──target────────> created Cash (Alice)
       │    ├─ created Cash (TicketWizard)
       │    └─ exercised Archive ──target, consumes──> created Cash (Alice)
       └─ created TicketAgreement
```

Every node is an event. The tree edges (`consequence` in the stored graph) say what each choice did. The `target` and `consumes` edges say which earlier contract each event used. Every question about the purchase is a walk over this graph. Who paid whom? What did the agreement cost? Which decision created it? The demo's `just tickets` answers the second question this way, by walking from each agreement up to its `Accept` and across to the offer.

The same transaction as contracts alone:

```text
[TicketOffer]   archived       [TicketAgreement]   created
[Cash (Alice)]  archived       [Cash (TicketWizard)] created
```

Here any arrow between the two columns is a guess. Did the agreement archive the offer, or the cash? Did the new cash archive the old cash? It did not: `Transfer` archived it through a separate `Archive` exercise. The fetch that checked the price, the `Accept` that tied the payment to the agreement, and Alice as the acting party are all gone.

## Where the right picture already is

**Canton's documentation draws it.** The ledger diagrams on the Structure page show each commit's action trees and blue arrows from every exercise and fetch to the create of its input contract. That is the event graph. The documentation calls it a transaction graph "in the sense of a UTXO blockchain", the same name the white paper gives its contract-level figure.

**Daml Studio shows it too.** The transaction view of a Daml Script's results lists each transaction's events as an indented tree, names the contract each exercise acted on, and notes for every contract which transaction consumed or referenced it. The information is complete, but it is text, not a picture of the links.

Neither place calls it an event graph.

## An extended UTXO model?

Canton's documentation and white papers often describe the ledger model as an **extended UTXO model**. The Structure page, for example, places the ledger model "in the category of (extended) UTxO-style ledgers" and says the ledger forms "a transaction graph in the sense of a UTXO blockchain". The comparison is a helpful first step. In Bitcoin's UTXO model, a transaction consumes unspent outputs and produces new ones, and every output is spent at most once. A Canton contract behaves the same way: it is created once, archived at most once, and never edited. The model is called *extended* because a Canton action need not consume what it uses: a fetch or a non-consuming exercise leaves its contract active.

The analogy fits Bitcoin well, because there a transaction does essentially one kind of thing: it moves value, splitting and merging coins along the way. It fits Canton less closely, because a Canton transaction can do much more. A choice runs code. It can create several contracts, fetch others, and exercise further choices, which do the same in turn, so one transaction is a tree of decisions rather than one transfer. A UTXO picture records which contracts went in and which came out. It leaves out the exercises that connect them, and those exercises carry most of what a Canton transaction means: who acted, which choice they made, and what followed from it. The Structure page itself lists this hierarchical structure as one of the two ways Canton extends the UTXO model. We therefore read "extended UTXO" as a useful simplification and draw the events themselves.

## Why "event graph"

- **The nodes are events.** Canton's Ledger API delivers a transaction as events: `CreatedEvent`, `ExercisedEvent` and `ArchivedEvent`. The ledger model's "action nodes" are the same thing.
- **The other names are taken.** *Transaction graph* already names two different objects, one at the level of actions and one at the level of contracts. *Causality graph* names a graph whose nodes are whole transactions.
- **It says what we store.** canton-event-graph-syncer copies a real Canton ledger into SurrealDB in exactly this shape, and alt-canton keeps its ledger in it. [The ledger as a graph](../concepts/graph-store.md) lists the records and edges.

## The event graph and the causality graph

Canton reasons about ordering over the causality graph. Its nodes are whole transactions, and an edge from one transaction to another means the first must come before the second. Each party's view of that graph is its *local ledger*. Canton states that "all the local ledgers can in theory be combined into a consistent single causality graph of which they are projections", and that this shared graph "exists only as a concept, to reason about Canton ledger guarantees".

The two graphs do not compare node for node, because one has events as nodes and the other whole transactions. They are related, though:

- **Create-before-use is in the event graph.** A transaction must come after another when one of its events uses a contract the other created, and the `target` and `consumes` edges record exactly those uses. The rest of the order Canton's consistency needs, such as a fetch before a later archive of the same contract, follows from each synchronizer's offsets.
- **Each participant's database is one local ledger**, stored as an event graph. It holds only its parties' events.
- **No database holds the shared graph.** The network demo runs alice's and bob's participants side by side, with an explorer window on each. Each window shows one local ledger, and the two differ. The shared ledger is the object both are projections of, as in Canton. [Why local validation is enough](local-validation.md) explains why checking each projection is enough.
