# Precise models over analogies

This chapter states the method behind the rest of the Theory section. When we explain the Canton ledger, **we prefer a precise mental model to a familiar analogy**. That is why this book speaks of an event graph, of projections and of ledger time, where Canton's documentation and white papers often reach for object-oriented programming, SQL schemas, the UTXO model or the consensus mechanisms of public blockchains.

> **The short answer.** An analogy helps a newcomer take the first step, and Canton's material uses analogies for exactly that reason. But an analogy also carries over properties that do not hold, and a reader who reasons from it can reach wrong conclusions. A precise model is one you can reason from: it names the real objects and the real rules, so its answers are the ledger's answers. We use an analogy only to introduce a precise model, and we always say where the analogy stops fitting.

## The analogies in Canton's material

The quotes below are from the [Canton Network white paper](https://www.canton.network/hubfs/Canton/Canton%20Network%20-%20White%20Paper.pdf) and from Canton's documentation on docs.canton.network, read on 2026-12-03.

### Object-oriented programming

The white paper introduces templates and choices through classes and methods:

> "Developers define the data schema, workflow semantics, and transaction execution in contract templates. These are equivalent to object-oriented programming language class definitions and SQL database schemas."

> "Choices are equivalent to methods in object-oriented programming classes or stored procedures in databases."

The documentation's [guide for Ethereum developers](https://docs.canton.network/appdev/modules/m2-canton-for-ethereum-devs) maps "Smart Contract" to "Template" and "Function" to "Choice" in the same spirit.

**Where it stops fitting.** An object has an identity that lasts and a state that its methods change. A Canton contract has neither. It is immutable: a consuming choice archives it, and any "new state" is a new contract with a new id. A method runs with the caller's privileges, while a choice runs with the authority of the target's signatories and the exercise's actors, and that authority reaches exactly one level down. A method call leaves no trace, while a choice exercise is itself recorded on the ledger, with its consequences beneath it. The documentation corrects the analogy itself, in the same Ethereum guide: "Unlike Solidity's `transfer()` function, exercising a Daml choice such as `ChangeOwner` doesn't mutate the existing contract."

### SQL schemas and stored procedures

The same two sentences compare templates to "SQL database schemas" and choices to "stored procedures in databases".

**Where it stops fitting.** A schema describes rows that are updated in place, in one database that its administrator controls. A template describes contracts that are never updated, stored in many databases, each holding only its own parties' share. A schema says nothing about who must consent to a row or who may see it; a template's signatories and observers say exactly that, and the ledger enforces it. A stored procedure runs inside one database's transaction, while a choice may span several participants that each validate their own part.

### The UTXO model

The white paper writes that "the ACS is equivalent to bitcoin's UTXO set", and that the model "is similar to the UTXO transaction model used in bitcoin and other public blockchains, with two notable differences". The documentation's [Structure page](https://docs.canton.network/overview/reference/ledger-model/structure) places the ledger model "in the category of (extended) UTxO-style ledgers".

**Where it stops fitting.** The UTXO view captures what goes in and what comes out of a transaction, and it is right that a contract, like an output, is created once and consumed at most once. It leaves out the exercises that connect the inputs to the outputs, and in Canton those carry most of what a transaction means. The Structure page itself lists the hierarchical structure of transactions as one of the two ways Canton extends the UTXO model. [Why we call it an event graph](event-graph.md) takes this up in detail.

### Proof-of-stakeholder

The white paper names Canton's consensus protocol after the consensus mechanisms of public blockchains:

> "Instead, Canton's proof-of-stakeholder consensus protocol is split into two layers of consensus. To achieve consistency along with privacy, the first consensus layer is a two-phase commit protocol that replicates each contract to the contract's stakeholders while concurrently enabling each stakeholder to validate the transaction."

The second layer, it continues, "is a sequencing protocol that receives encrypted transactions and determines a timestamp for each transaction".

**Where it stops fitting.** The name invites a comparison with proof of work and proof of stake. Those mechanisms decide which of many anonymous nodes may extend a single shared chain: a node proves that it spent computation, or that it locked up value it would lose by cheating. Nothing in Canton works that way. A stakeholder is a party with an interest in a contract, not a holder of staked value, and no one proves anything to win the right to order. The participants involved are known by their keys on the topology ledger. The sequencer orders requests, and the stakeholders' participants validate their views and confirm or reject them. A mediator then combines the answers into one verdict. The white paper's own description, a two-phase commit together with a sequencer, is the precise one, and [Life of a transaction](../architecture/transaction-lifecycle.md) follows it step by step. The name is best read as "consensus among the stakeholders", not as a relative of proof of work or proof of stake.

### "Agree"

The white paper uses the verb *agree* for several different things. In everyday language, agreeing means that people compare positions and settle on one. In Canton, almost none of these steps involves a comparison between parties. Each sense has a precise meaning:

| The white paper says | What actually happens |
|---|---|
| "a mechanism by which the different parties agree on the order of transactions" | **Nobody votes on the order.** The sequencer gives each request a place in one total order, and every participant reads the same stream. On a distributed synchronizer, the sequencer nodes reach consensus among themselves; the parties do not take part. |
| "the various parties who see it must always agree on whether it is active or archived" | **Each participant reaches the same state on its own.** It applies the same verdicts in the same order, and its checks are deterministic, so every participant that holds a contract records the same status for it. No message compares their states. |
| "Signatories can jointly agree to archive, upgrade, or create new contract instances" | **Consent is authorization.** A signatory consents by authorizing an action: by submitting it, or by having signed a contract whose choice performs it. The ledger checks that every required authorizer is in scope. |
| "The asset swap will succeed only if the signatories agree" | **Approval is a confirmation.** Each confirming party's participant validates its view and sends an approving or rejecting response. The mediator commits the transaction only if every required party approved. |

Read this way, "consensus is maintained" means that every participant that sees a contract holds the same, valid history for it, because all of them applied one ordered stream of verdicts. That is a precise property, and [Why local validation is enough](local-validation.md) explains why it holds.

### Canton's own mental models

The documentation has a page called [Mental Models for Canton](https://docs.canton.network/appdev/modules/m1-mental-models). It, too, works through analogies: a network of private databases, a synchronizer as "a post office" that orders sealed letters, an observer as someone "CC'd on an email". Some of its models come close to precise ones. "Think of contracts not as code that executes, but as **facts** that exist", with each change archiving old facts and creating new ones, is very near to how the ledger model defines contracts.

## Why the difference matters

An analogy is judged by how familiar it feels. A model is judged by whether its answers are right. Three examples from this book show the gap:

- **Who did what?** Under the UTXO or the class-and-method picture, a transaction is a set of consumed and created contracts. Under the event graph, it is a tree of exercises, fetches and creates. Only the second can say that Alice's `Accept` both paid for the ticket and created the agreement ([Why we call it an event graph](event-graph.md)).
- **Is the ledger valid if nobody holds all of it?** No analogy answers this. The answer comes from a precise rule of the privacy model, that a contract's signatories see every action on it, and a short argument built on it ([Why local validation is enough](local-validation.md)).
- **What time does a contract see?** "The contract reads the clock" is the familiar answer and the wrong one. The precise model has two times, ledger time and record time, and a tolerance between them ([How contracts tell the time](ledger-time.md)).

## Clearer diagrams

A precise model also gives clearer pictures. When the nodes of a diagram are the model's real objects, every box and every arrow has one meaning, and a reader can check the picture against the ledger.

Figure 5 of the [Canton Network white paper](https://www.canton.network/hubfs/Canton/Canton%20Network%20-%20White%20Paper.pdf), "Atomic asset swap transaction", shows Bob accepting Alice's offer to swap two assets. It draws five contracts as boxes: Alice's `SwapOffer` with its `Swap` choice for Bob, Alice's asset issued by Issuer1, Bob's asset issued by Issuer2, and the two new assets with their owners exchanged. Numbered arrows connect them:

1. "Bob exercises choice Swap"
2. "archive SwapOffer"
3. (3a, 3b) "Alice & Bob exercise choice Transfer"
4. (4a, 4b) "archive Asset1", "archive Asset2"
5. (5a, 5b) "Issuer1 & Bob create new AssetType1 contract", and the same for Issuer2 and Alice

Shaded regions show that Alice and Bob see the whole transaction, while each issuer sees only its own asset's part.

The figure carries the right information, and it is a fair summary of the swap. It is harder to read than it needs to be, because it mixes two kinds of object:

- **Contracts and events share one picture.** The boxes are contracts, but the arrows are events, written as labels. An exercise has no box of its own, so nothing can point at it or hang its consequences from it.
- **An archive is drawn as a step of its own**, an arrow from a contract back to itself. On the ledger, the archive is the consuming exercise: `Swap` archives the offer by being exercised on it. Nothing else happens to the contract.
- **The numbers suggest a sequence.** Steps 1 to 5 read as five actions one after another. The transaction is one atomic tree: `Swap` has two `Transfer` exercises as its consequences, and each `Transfer` has a create as its own consequence.
- **"Issuer1 & Bob create" names the new contract's signatories, not someone who acts.** The create is a consequence of the `Transfer` exercise, and the authority for it comes from that exercise.

Drawn as an event graph, the same transaction is:

```text
transaction (submitted by Bob)
  └─ exercised Swap (Bob) ──target, consumes──> created SwapOffer (Alice; observer Bob)
       ├─ exercised Transfer (Alice) ──target, consumes──> created AssetType1 (Issuer1; owner Alice)
       │    └─ created AssetType1 (Issuer1; owner Bob)
       └─ exercised Transfer (Bob) ──target, consumes──> created AssetType2 (Issuer2; owner Bob)
            └─ created AssetType2 (Issuer2; owner Alice)
```

Every node is an event, and every edge has one meaning. The tree edges say what each choice did; the `target, consumes` edges say which earlier contract each exercise used and archived. The three archives of the figure are the three `consumes` edges, and the order of the figure's numbers is the depth-first order of the tree.

The privacy regions also become simple to state. Each party sees a subtree, its projection:

- **Issuer1** sees the first `Transfer` and what lies under it, but not the `Swap` above it or the other asset.
- **Issuer2** sees the second `Transfer` and what lies under it.
- **Alice and Bob** see the whole tree, because they are stakeholders of the offer that the root exercise consumes.

The figure's shaded regions draw the same thing; the event graph says it with one rule that holds for every transaction.

**The earlier picture was closer.** The original [Canton white paper](https://www.digitalasset.com/hubfs/Canton/canton-whitepaper.pdf) draws the same swap in its Figure 2, "A sample Daml transaction", and there it is a tree of actions:

```text
Bob exercises swap on #1: SwapOffer $Alice Bob                 visible to Alice, Bob
  ├─> Alice exercises transfer on #2: Asset $Issuer1 Alice      also visible to Issuer1
  │     └─> create #4: Asset $Issuer1 Bob
  └─> Bob exercises transfer on #3: Asset $Issuer2 Bob          also visible to Issuer2
        └─> create #5: Asset $Issuer2 Alice
```

Its caption states the rule the later figure lost: "Outgoing arrows point to the consequences of an action." The nodes are actions, each with its actor; the arrows mean one thing; and the nested regions are the projections. It also settles who acts in each `Transfer`: Alice on her asset, Bob on his, rather than "Alice & Bob" together. This is the action tree of the event graph, and the diagram above follows it.

What the event graph adds is the second kind of edge. In Figure 2 the contract an exercise acts on appears only as an id in its label, such as `#2`, and the transactions that created `#1`, `#2` and `#3` are not in the picture. The event graph draws those references as `target` and `consumes` edges to the earlier `created` events, so a reader can follow a contract from the transaction that created it to the one that archived it. Between the two white papers, the picture moved from this tree to boxes of contracts; the precise model is the reason to move back.

## Atomic commitment

The event graph also explains why a transaction commits atomically: all of it, or none of it. A transaction is one tree. Its consuming exercises archive existing contracts, and its creates bring new contracts into being as consequences of those same exercises. The tree is added to the ledger as a whole or not at all. So in the swap above, no ledger holds the archived offer without the two new assets, or Alice's asset moved without Bob's.

Under the contract-only picture, atomicity is a rule to remember about a list of archives and creates. Under the event graph, it follows from what a transaction is. The archives and the creates are parts of one tree, and a commit adds the tree.

The tree says *what* is committed atomically. The protocol says *how*, since no participant holds the whole tree. Each participant receives only its own views, and every one of them waits for the same verdict. The mediator commits the transaction once every confirming party has approved, and rejects it on a refusal or when its deadline passes. Each participant then adds its own projection of the tree, or none of it. In alt-canton a participant writes its part as one SurrealDB transaction, so its own store, too, takes its projection whole or not at all. [Life of a transaction](../architecture/transaction-lifecycle.md) walks through the steps.

**What Canton's material says.** It states atomicity clearly and names the mechanism. None of the pages we could read, on 2026-12-03, walks through the mechanism in detail:

- The [Structure](https://docs.canton.network/overview/reference/ledger-model/structure) page defines it: "A **transaction** is a list of actions that are executed atomically." That is a definition, with no mechanism; the page is about the abstract ledger model.
- The [architecture overview](https://docs.canton.network/overview/learn/architecture) sketches the flow in three steps: participants "Send confirmation/rejection verdict to mediator", the mediator "Aggregates verdicts, determines outcome", and all participants "Apply transaction to local ledger shard". It does not say that this makes the commit all or nothing, or what happens when a confirmation never arrives.
- The [Canton Network white paper](https://www.canton.network/hubfs/Canton/Canton%20Network%20-%20White%20Paper.pdf) says that "new transactions are atomic changes appended to the end of the transaction graph", and calls its first consensus layer "a two-phase commit protocol", "similar to the atomic commit protocols of sharded databases". Figure 5's caption says the swap "will succeed only if the signatories agree to both sub-transactions", and the swap passage ends "the transaction is applied atomically across all signatories or rejected". It also explains why a transaction across sync domains needs one domain that all its participants share. For the protocol itself, it refers the reader to the Canton protocol white paper, which we could not reach.

The material therefore says *that* a transaction commits atomically, and *by what* in outline. The event graph adds *what* the unit is, a tree whose archives and creates cannot come apart.

## How this book uses analogies

We still use analogies, because they help. The rule is that each one introduces a precise model and comes with its limits stated:

- [Who stands behind a party id](parties.md) compares a party id with an email address, and then says where the comparison ends: a namespace points to a key, not to servers, and the topology ledger answers as of a point in the order, not "now".
- [Why we call it an event graph](event-graph.md) credits the white paper's contract-to-contract figure as a shorthand for the simplest update, and then shows where it no longer holds.

An analogy that is followed by its limits teaches the model. An analogy that stands alone can replace it.
