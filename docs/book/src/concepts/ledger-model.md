# The Canton ledger model

This page explains the model alt-canton reimplements: transactions as trees of actions, the parties who authorize and see them, and the rules that decide whether a transaction is legal and who learns of it. It ends with the choices alt-canton makes on top of the textbook model.

## Contracts, not balances

A Canton ledger stores **contracts**: immutable records created by one transaction and archived, at most once, by a later one. A contract is an instance of a **template**, the code that defines its fields and rules, and it names the **parties** with a stake in it. An **active** contract is one created and not yet archived. "Updating" a contract means archiving it and creating a successor; the `Counter` example's `Increment` choice consumes the old counter and creates one with `count + 1`. Every template also has an `Archive` choice, consuming and controlled by its signatories, which archives the contract and does nothing else. Daml's compiler gives every template the same choice, and alt-canton's `guest!` macro generates it.

## Transactions are trees of actions

A transaction is a list of root actions, and an exercise can have **consequences**, which are actions of their own.

| Action | What it does | Effect on its target |
|---|---|---|
| **Create** | Makes a contract from a template and its arguments | none |
| **Exercise** | Runs a choice on a contract, possibly with consequences | archives it if the choice is **consuming** |
| **Fetch** | Reads a contract | none, but it must be active |

```text
Transaction (submitters: [alice])
 +-- root 0: Exercise Increment on #c1  (consuming, actors: [alice])
 |      +-- consequence 0: Create Counter {owner: alice, count: 5}
 +-- root 1: Create Iou {owner: alice, amount: 10}
```

Action order is the preorder walk: a node, its consequences depth-first, then its next sibling. Contract keys are left out of the model.

## Parties and their roles

Every role is computed from the contract's data. A template computes **signatories** and **observers** from its fields; a choice computes its **controllers** (the actors) and optional **choice observers**.

| Role | On | Meaning |
|---|---|---|
| Signatory | a contract | Authorizes its creation and archival. A stakeholder |
| Observer | a contract | Sees it, authorizes nothing. A stakeholder |
| Actor | an exercise or fetch | Performs it, and must authorize it. A fetch's actors are the parties in scope who are stakeholders of its target |
| Choice observer | an exercise | Sees it without controlling it |
| Submitter | a transaction | Asked for it, and authorizes its roots |

A create always has at least one signatory, and an exercise or fetch at least one actor. A transaction that breaks this cannot be built, and a contract whose code returns no signatory is rejected when it runs: a contract with no signatory would sit in no party's view.

## Informees, witnesses and divulgence

Each action has **informees**, the parties entitled to learn of it:

| Action | Informees |
|---|---|
| Create | the contract's signatories and observers |
| Exercise, non-consuming | the target's signatories, the actors, the choice observers |
| Exercise, consuming | as above, plus the target's observers |
| Fetch | the target's signatories, the actors |

A consuming exercise informs observers too, because it ends the contract's life. Otherwise an observer would keep the contract active in its own view forever.

A party **witnesses** an action if it is an informee of that action or of any ancestor. Its **projection** of a transaction is everything it witnesses. Witnessing through an ancestor is **divulgence**: a choice observer of an exercise learns that exercise's consequences, including contracts it has no stake in.

```text
Exercise Reveal on #private     informees: alice (signatory, actor), bob (choice observer)
 +-- Create Revealed {owner: alice}   informees: alice;  witnesses: alice, bob (divulgence)
```

The network demo plays this out: bob holds `Revealed` without being its stakeholder, and never learns of `Private`.

## The integrity conditions

| Condition | Rule | How it is checked |
|---|---|---|
| **Consistency** | A contract is created before use, unused after a consuming exercise, and consumed at most once | Against the store, before anything is written |
| **Authorization** | Every action's required authorizers are in scope where it occurs | As the interpreter builds the tree, and again by a walk over it |
| **Conformance** | Every action is what the choice code produces | Re-running the choice code and comparing ([Smart contracts](contracts.md)) |

**Authorization** follows Canton's rule. The submitters authorize the root actions. An exercise's consequences are authorized by the target's signatories and the exercise's actors, and by no one else: authority goes down one level and is not inherited from further up. A create needs its signatories in scope, and an exercise its actors. A fetch needs at least one stakeholder of its target in scope, and the stakeholders in scope become its actors, as in Canton. That is how a choice body can create a contract someone else signs: the signatories lent their authority when they signed the target.

```text
scope = {alice}                                          (the submitter)
Exercise Transfer on Token{issuer: bank, owner: alice}   needs {alice}   ok
  scope = {bank} + {alice} = {alice, bank}               (target's signatory + actor)
  Create Token{issuer: bank, owner: bob}                 needs {bank}    ok
```

Because the scope is not inherited, code two levels down cannot act with authority that its own target's signatories never gave it. Until 2026-11-30 alt-canton inherited the scope, which let it do exactly that.

The interpreter checks authorization as it goes, as Canton's does: a create once its signatories are known, an exercise before its body runs, and a fetch as it reads. So a choice body never runs on authority it was not given, and an authorization failure aborts the whole transaction, even inside a body that ignores the error. Layer 1 walks the finished tree again with the same rule.

Validation judges a transaction against a **given** ledger state. Choosing which of two valid transactions wins a contract is agreement, not validity, and belongs to ordering.

## Why per-party views are enough

If every signatory's projection is consistent, the whole ledger is consistent. The hinge is that a contract's signatories are informees of every action on it, so each contract's whole history sits inside at least one party's view, and can be checked there. The guarantee holds for honest parties: signatories who collude can still break their own contracts. That is why each participant can store only its parties' projection and the projections still add up to one consistent ledger ([Why local validation is enough](../theory/local-validation.md)).

## What alt-canton adds

**Contract ids are one hash, not two.** Canton builds an id in two parts: a discriminator hashed from the create's node seed, the submission time and the stakeholders, and a suffix the submitting participant computes over the contract's contents, which authenticates the id. alt-canton folds both into a single SHA-256 over a salt derived from the node seed, the creation (ledger) time, the package id of the code that created it, the template, the arguments, the signatories and the observers. Every recipient of an input contract recomputes its id, so the id authenticates the contents. As in Canton, a node seed derives from its parent's seed and its position in the tree, and the transaction's own seed mixes in fresh randomness from the submitting participant, so an id cannot be forged, and a participant that sees only one branch of a transaction can still re-derive every id in it.

**Payloads are typed, and the ledger's values can nest.** A contract's arguments are named values of Daml's serializable kinds, except `Uint256`: scalars, and records, variants, enums, lists, optionals and maps of them, with one self-describing canonical byte form that the id hashes. Every path a payload arrives by is decoded strictly and checked against limits on depth and size. A contract's own types reach every kind: a struct, an enum, a generic type, a map and a tuple each derive `Payload`, and a client command carries the same values.

**Rejecting is not failing to judge.** A rejection is a verdict: the transaction is inconsistent or unauthorized, and the node carries on. A store failure says nothing about the transaction, so it is never reported as a rejection; the node stops instead.

**Validation works on partial views.** A participant concedes what it cannot see. A contract it has never held is accepted as a target, since divulgence makes that legitimate. Authorization inside the parts it can see is judged by re-running them, since the interpreter checks each edge as it goes, and a view whose parent it cannot see is accepted only if none of the action's required authorizers is hosted here, as in Canton. The [confirmation protocol](../architecture/transaction-lifecycle.md) closes both gaps: each participant checks the views it receives, and a mediator combines the answers into one verdict.

## Further reading

- [Layer 1 design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md)
- [`consistency.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/consistency.rs), [`authorization.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/authorization.rs), [`projection.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/projection.rs), [`ids.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-model/src/ids.rs)
- Daml documentation: [Integrity](https://docs.daml.com/concepts/ledger-model/ledger-integrity.html)
