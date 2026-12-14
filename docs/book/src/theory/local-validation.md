# Why local validation is enough

No node in Canton, or in alt-canton, holds the whole ledger. Each participant stores and checks only its own parties' part of it. This chapter answers one question: **if every participant checks only its own part, is the ledger as a whole valid?**

> **The short answer.** Yes, for every contract that an honest party signs, and that is the part of the ledger that matters to honest parties. Canton's ledger model documentation states this result and sketches its proof: if every signatory's projection is consistent, the ledger is consistent. The argument is short, and it rests on one rule of the privacy model: **a contract's signatories see every action on it.** It is an argument on paper, not a machine-checked proof, and it holds only under Canton's trust assumptions, which are set out below.

The sources are the Canton ledger model reference on docs.canton.network: [Integrity](https://docs.canton.network/overview/reference/ledger-model/integrity), [Privacy](https://docs.canton.network/overview/reference/ledger-model/privacy) and [Causality](https://docs.canton.network/overview/reference/ledger-model/causality), read on 2026-12-02.

## The claim in the Canton Network white paper

The [Canton Network white paper](https://www.canton.network/hubfs/Canton/Canton%20Network%20-%20White%20Paper.pdf) makes the same claim in its section on the ledger model. Because no party stores the whole ledger, it asks how any party can "know whether their smart contract is accurate", and answers that Daml "solves this problem by ensuring that each party's view is a subset of a single global, virtual ledger", one that "does not exist in any one data store". Its essential claim follows:

> **"The Canton protocol, described below, is the mechanism that ensures that the views of all properly functioning nodes in the network are consistent subsets of a single valid, global, virtual ledger."**

Earlier, it says each party's view "is always a valid ledger that can be verified locally by the party's node", checked for consistency, conformance and authorization.

### Does the white paper argue for it?

The claim itself is stated, not proven. But a later passage, written around the atomic swap of the white paper's Figure 5 (redrawn [as an event graph](method.md#clearer-diagrams)), can be read as an argument for it:

> "Not all parties involved in the transaction can determine if it is valid, but every party can determine that the sub-transaction they are allowed to see is valid. For example, Issuer2 is only entitled to see assets that it has issued and not assets issued by Issuer1 or the bilateral SwapAgreement between Alice and Bob. And, Issuer1 should only accept the transaction if it is sure that Alice authorized the transfer. To ensure resilience against malicious participants, Canton achieves consensus by processing transactions in two steps. First, the submitter sends a confirmation request to every other signatory, attaching only the part of the transaction the other signatory should see, encrypted. Each signatory decrypts their sub-transaction, checks whether the request is valid, and responds with a signed confirmation response. Their checks ensure two things: First, they ensure that the Daml authorization model is respected and that the correct parties are notified of the transaction, thwarting any malicious behavior by the submitter. Second, they prevent double-spending. […] The sync domain's total ordering and Daml's determinism allow everyone to resolve conflicts in the same way. This way, the transaction is applied atomically across all signatories or rejected; while each party has a different view of the ledger, consensus is maintained."

Read as an argument, the passage has four steps:

| Step | What it says | Does it hold? |
|---|---|---|
| 1 | Each signatory checks the part of the transaction it may see. | Yes. This is the local validation the chapter asks about. |
| 2 | The checks cover authorization, the right informees, and double spending. | Yes. These are authorization and consistency; conformance is inside "checks whether the request is valid". |
| 3 | Total ordering and determinism make everyone resolve conflicts the same way. | Yes. Every honest participant applies the same verdicts in the same order. |
| 4 | So the transaction is applied atomically across all signatories, or rejected. | Yes, given steps 1 to 3. |

These steps prove **agreement**: every honest participant reaches the same outcome for every transaction, and each checked its own part. That is real, and it is what the passage's last sentence calls consensus ([the precise meaning of "agree"](method.md#agree)).

The thesis needs one more step: that **valid parts make a valid whole**. The passage's first sentence names exactly this gap: no party can determine whether the whole transaction is valid. It then does not close it. The step it leaves out is the covering argument of the next sections: each validity condition is about one contract or one action, and **a contract's signatories see every action on it**, so some signatory's part holds each contract's whole history. The passage comes close. It sends the request to "every other signatory", and Issuer1 checks that Alice authorized the transfer of the asset Issuer1 signed. But it never says why a signatory's part holds every action on its contract, or why that is enough. Its own wording, "every party can determine that the sub-transaction they are allowed to see is valid", holds for an observer too, and an observer's valid part, as shown below, proves nothing about the contract.

The passage also guards against two threats only: a malicious submitter and conflicting concurrent workflows. It does not consider signatories who cheat together, or a participant that fails the party it hosts. Those are the limits listed under [What it does not promise](#what-it-does-not-promise).

**So the passage is an argument, and a sound one for agreement. For validity, it is a sketch with the central step left implicit.** That is a fair choice for a white paper, which refers the reader to the Daml ledger model documentation for the definitions. The ledger model reference supplies the missing step, and the rest of this chapter follows it.

## The terms

- **The ledger** is the list of all committed transactions, in order. Canton calls it the *Virtual Global Ledger*: it exists only as an idea, because privacy keeps any node from holding all of it.
- **A projection** is the part of the ledger one party is allowed to see: the actions it is an *informee* of. Each participant stores the projections of the parties it hosts.
- **A valid ledger** passes three checks:
  - **consistency**: no contract is used before it is created or after it is archived;
  - **conformance**: every action is one the contract's template allows;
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

- **Conformance.** An action conforms if the template's code produces it. Any informee can check that by re-running the action from the data in its view. Canton's documentation notes that "witnesses, informees, and third parties can independently check conformance of an action".
- **Authorization.** An action is authorized if the parties it binds consented. Each party whose consent is needed is an informee of the action, so its participant checks it in its own view and refuses to confirm if consent is missing.

## What it does not promise

The result is about honest parties, and Canton says so plainly. Honest means that the parties, and the nodes they use, follow the protocol.

- **Signatories who cheat together can break their own contract.** If every signatory of a contract colludes to spend it twice, nobody honest checks that contract's history, and the Virtual Global Ledger holds both spends. Canton's documentation puts it bluntly: "this is their decision". It harms no honest party's own contracts.
- **What no honest party sees is not checked.** An action that no honest party is an informee of may be invalid. That is acceptable, because such an action changes nothing an honest party relies on.
- **A party trusts the participant that hosts it.** The participant does the checking on the party's behalf. Parties hosted on several participants with a confirmation threshold, which remove that single point of trust, were built in piece 6: such a party then trusts that fewer than its threshold of hosts are dishonest. [Who stands behind a party id](parties.md) describes the roles behind a party.

So the precise claim is: **the ledger is valid for the honest parties, and each of them sees its own projection of it.**

## Is it proven?

- **For consistency**, Canton's documentation gives the result with a short proof sketch, and the argument above is a complete version of it. It is a simple covering argument and easy to check by hand. It is not a formal, machine-checked proof.
- **For full validity**, the documentation goes further but is more careful. It uses a weaker notion of validity that ignores who submitted each commit, because projections drop that information. Under that notion, if the projections to several groups of parties are each valid, the projection to all of them together is valid too.
- **The Canton Network white paper** states the result, and its passage on the atomic swap argues for part of it: it shows that honest participants agree on every outcome, and leaves implicit the step from valid parts to a valid whole. For the definitions it refers to the ledger model documentation.
- **For alt-canton**, nothing is formally verified. The design follows the same informee rules, and the tests check projections and validation case by case.

## Where the causality graph fits

Canton's documentation makes this argument over a **causality graph**, whose nodes are whole transactions. Each party's view of it is its *local ledger*, and the shared graph that all local ledgers are projections of "exists only as a concept". In alt-canton each participant's database is one local ledger, stored as an event graph, and no database holds the shared one. [Why we call it an event graph](event-graph.md) compares the two graphs.

## Where alt-canton does the checking

Each participant receives only the views its hosted parties are informees of, and checks each one before it confirms. It re-runs the view's actions to check conformance, checks each action's authorization, and checks that every input contract is active in its own store. The mediator collects the confirmations and commits the transaction only when every required party has approved, each through its threshold of hosts. [The transaction lifecycle](../architecture/transaction-lifecycle.md) walks through those checks in order, and [The ledger model](../concepts/ledger-model.md) covers the informee rules they rely on.
