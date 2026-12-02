# Why local validation is enough

No node in Canton, or in alt-canton, holds the whole ledger. Each participant stores and checks only its own parties' part of it. This chapter answers one question: **if every participant checks only its own part, is the ledger as a whole valid?**

> **The short answer.** Yes, for every contract that an honest party signs, and that is the part of the ledger that matters to honest parties. Canton's ledger model documentation states this result and sketches its proof: if every signatory's projection is consistent, the ledger is consistent. The argument is short, and it rests on one rule of the privacy model: **a contract's signatories see every action on it.** It is an argument on paper, not a machine-checked proof, and it holds only under Canton's trust assumptions, which are set out below.

The sources are the Canton ledger model reference on docs.canton.network: [Integrity](https://docs.canton.network/overview/reference/ledger-model/integrity), [Privacy](https://docs.canton.network/overview/reference/ledger-model/privacy) and [Causality](https://docs.canton.network/overview/reference/ledger-model/causality), read on 2026-12-02.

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
- **A party trusts the participant that hosts it.** The participant does the checking on the party's behalf. alt-canton has one host per party today. Parties hosted on several participants with a confirmation threshold are the multi-host design, which removes that single point of trust.

So the precise claim is: **the ledger is valid for the honest parties, and each of them sees its own projection of it.**

## Is it proven?

- **For consistency**, Canton's documentation gives the result with a short proof sketch, and the argument above is a complete version of it. It is a simple covering argument and easy to check by hand. It is not a formal, machine-checked proof.
- **For full validity**, the documentation goes further but is more careful. It uses a weaker notion of validity that ignores who submitted each commit, because projections drop that information. Under that notion, if the projections to several groups of parties are each valid, the projection to all of them together is valid too.
- **For alt-canton**, nothing is formally verified. The design follows the same informee rules, and the tests check projections and validation case by case.

## Where the causality graph fits

Canton's documentation makes this argument over a **causality graph**. Its nodes are whole transactions, and an edge from one transaction to another means the first must come before the second. Each party's view of that graph is its *local ledger*. Canton states that "all the local ledgers can in theory be combined into a consistent single causality graph of which they are projections", and that this shared graph "exists only as a concept, to reason about Canton ledger guarantees".

alt-canton's event graph is a different kind of object. Its nodes are individual events (creates, exercises and fetches), not whole transactions, so the two do not compare node for node. What alt-canton does give is a working picture of Canton's reasoning:

- **Each participant's database is one local ledger**, stored as a graph.
- **The order between transactions can be read off it.** A transaction comes after another when one of its events uses a contract the other created, and the `target` and `consumes` edges hold exactly that.
- **No database holds the shared graph.** The network demo runs alice's and bob's participants side by side, with an explorer window on each. Each window shows one local ledger, they differ, and neither shows everything. The virtual shared ledger is the thing both are projections of, as in Canton.

## Where alt-canton does the checking

Each participant receives only the views its hosted parties are informees of, and checks each one before it confirms. It re-runs the view's actions to check conformance, checks each action's authorization, and checks that every input contract is active in its own store. The mediator collects the confirmations and commits the transaction only when every required party has approved. [The transaction lifecycle](../architecture/transaction-lifecycle.md) walks through those checks in order, and [The ledger model](../concepts/ledger-model.md) covers the informee rules they rely on.
