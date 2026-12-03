# Why local validation is enough

No node in Canton, or in alt-canton, holds the whole ledger. Each participant stores and checks only its own parties' part of it. This chapter answers one question: **if every participant checks only its own part, is the ledger as a whole valid?**

> **The short answer.** Yes, for every contract that an honest party signs, and that is the part of the ledger that matters to honest parties. Canton's ledger model documentation states this result and sketches its proof: if every signatory's projection is consistent, the ledger is consistent. The argument is short, and it rests on one rule of the privacy model: **a contract's signatories see every action on it.** It is an argument on paper, not a machine-checked proof, and it holds only under Canton's trust assumptions, which are set out below.

The sources are the Canton ledger model reference on docs.canton.network: [Integrity](https://docs.canton.network/overview/reference/ledger-model/integrity), [Privacy](https://docs.canton.network/overview/reference/ledger-model/privacy) and [Causality](https://docs.canton.network/overview/reference/ledger-model/causality), read on 2026-12-02.

## The claim in the Canton Network white paper

The [Canton Network white paper](https://www.canton.network/hubfs/Canton/Canton%20Network%20-%20White%20Paper.pdf) makes the same claim in its section on the ledger model. Because no party stores the whole ledger, it asks how any party can "know whether their smart contract is accurate", and answers that Daml "solves this problem by ensuring that each party's view is a subset of a single global, virtual ledger", one that "does not exist in any one data store". Its essential claim follows:

> **"The Canton protocol, described below, is the mechanism that ensures that the views of all properly functioning nodes in the network are consistent subsets of a single valid, global, virtual ledger."**

Earlier, it says each party's view "is always a valid ledger that can be verified locally by the party's node", checked for consistency, conformance and authorization.

**The white paper states the result; it does not prove it.** It describes what each node checks and how the protocol orders and commits transactions, and for the formal definitions it refers the reader to the Daml ledger model documentation. That is a fair choice for a white paper. The argument itself lives in the ledger model reference, and the rest of this chapter follows it.

## The terms

- **The ledger** is the list of all committed transactions, in order. Canton calls it the *Virtual Global Ledger*: it exists only as an idea, because privacy keeps any node from holding all of it.
- **A projection** is the part of the ledger one party is allowed to see: the actions it is an *informee* of. Each participant stores the projections of the parties it hosts.
- **A valid ledger** passes three checks:
  - **consistency**: no contract is used before it is created or after it is archived;
  - **conformance**: every action is one the contract's code allows;
  - **authorization**: every action carries the consent of the parties it binds.

The question is whether checking these three on the projections is as good as checking them on the whole ledger.

## Consistency: the central argument

Consistency is a property of one contract at a time. "Created before use, archived at most once, nothing after the archive" talks about the actions on a single contract, and never about two contracts together. So the whole ledger is consistent exactly when it is consistent for every contract.

Now take any contract and one of its signatories. The privacy rules make that signatory an informee of **every** action on the contract: the create, every exercise and every fetch. So the contract's whole history sits inside that one signatory's projection, in the same order as on the ledger.

Put the two together:

1. The signatory's participant checks its projection and finds it consistent.
2. That projection holds the contract's entire history, in ledger order.
3. So the contract is consistent on the ledger itself.

Every contract has at least one signatory, so every contract is covered by some projection. No party has to see another party's data, and no participant has to merge its view with anyone else's. Canton's documentation states this as *reflection*: "If the projection … to a set of parties P is (internally) consistent for a set of contracts C where each contract has at least one signatory in P, then so is the (trans)action or ledger itself."

**Why the signatory matters.** The argument fails for an observer. An observer can be left out of some actions on a contract, such as a non-consuming exercise it is not told about, so its projection can look consistent while the ledger is not. Canton's documentation gives exactly this example. Only signatories see everything, and that one rule of the privacy model carries the whole result.

## Conformance and authorization

These two need less argument, because they are checked action by action.

- **Conformance.** An action conforms if the contract's code produces it. Any informee can check that by re-running the action from the data in its view. Canton's documentation notes that "witnesses, informees, and third parties can independently check conformance of an action".
- **Authorization.** An action is authorized if the parties it binds consented. Each party whose consent is needed is an informee of the action, so its participant checks it in its own view and refuses to confirm if consent is missing.

## What it does not promise

The result is about honest parties, and Canton says so plainly. Honest means that the parties, and the nodes they use, follow the protocol.

- **Signatories who cheat together can break their own contract.** If every signatory of a contract colludes to spend it twice, nobody honest checks that contract's history, and the Virtual Global Ledger holds both spends. Canton's documentation puts it bluntly: "this is their decision". It harms no honest party's own contracts.
- **What no honest party sees is not checked.** An action that no honest party is an informee of may be invalid. That is acceptable, because such an action changes nothing an honest party relies on.
- **A party trusts the participant that hosts it.** The participant does the checking on the party's behalf. Parties hosted on several participants with a confirmation threshold, which remove that single point of trust, are being built in piece 6. [Who stands behind a party id](parties.md) describes the roles behind a party.

So the precise claim is: **the ledger is valid for the honest parties, and each of them sees its own projection of it.**

## Is it proven?

- **For consistency**, Canton's documentation gives the result with a short proof sketch, and the argument above is a complete version of it. It is a simple covering argument and easy to check by hand. It is not a formal, machine-checked proof.
- **For full validity**, the documentation goes further but is more careful. It uses a weaker notion of validity that ignores who submitted each commit, because projections drop that information. Under that notion, if the projections to several groups of parties are each valid, the projection to all of them together is valid too.
- **The Canton Network white paper** states the result and refers to the ledger model documentation for the definitions. It gives no argument of its own.
- **For alt-canton**, nothing is formally verified. The design follows the same informee rules, and the tests check projections and validation case by case.

## Where the causality graph fits

Canton's documentation makes this argument over a **causality graph**, whose nodes are whole transactions. Each party's view of it is its *local ledger*, and the shared graph that all local ledgers are projections of "exists only as a concept". In alt-canton each participant's database is one local ledger, stored as an event graph, and no database holds the shared one. [Why we call it an event graph](event-graph.md) compares the two graphs.

## Where alt-canton does the checking

Each participant receives only the views its hosted parties are informees of, and checks each one before it confirms. It re-runs the view's actions to check conformance, checks each action's authorization, and checks that every input contract is active in its own store. The mediator collects the confirmations and commits the transaction only when every required party has approved. [The transaction lifecycle](../architecture/transaction-lifecycle.md) walks through those checks in order, and [The ledger model](../concepts/ledger-model.md) covers the informee rules they rely on.
