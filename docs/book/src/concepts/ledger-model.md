# The Canton ledger model

This page explains the ledger model that alt-canton reimplements: transactions as trees of actions, the parties that authorize and see them, and the three rules (consistency, authorization, privacy) that decide whether a transaction is legal and who learns about it. It closes with what alt-canton adds on top of the textbook model: content-addressed contract ids, a strict split between rejecting a transaction and failing to judge it, and validation over partial views.

## A ledger of contracts, not of balances

A Canton ledger does not store accounts or mutable state. It stores **contracts**: immutable records created by one transaction and, at most once, archived by a later one. A contract is an instance of a **template** (the code that defines its fields and its rules), and it lists the **parties** who have a stake in it.

The model is append-only. In alt-canton's words (Layer 1 spec, section 3):

- **A contract is an immutable event.** It is created once and never changes.
- **Archival is a relationship, not a mutation.** A contract becomes archived when a later consuming exercise points at it.
- An **active contract** is one that has been created and not yet archived.

"Updating" a contract therefore means archiving it and creating a successor. The `Counter` example contract does exactly that: its `Increment` choice consumes the old counter and creates a new one with `count + 1`.

## Transactions are trees of actions

A transaction is a list of **root actions**, and an exercise can have **consequences**, which are actions of their own. So a transaction is a forest of action trees. There are three kinds of action:

| Action | What it does | Effect on the target |
|---|---|---|
| **Create** | Makes a new contract from a template and its arguments | none (it has no target) |
| **Exercise** | Runs a choice on an existing contract, possibly producing consequences | archives the target if the choice is **consuming**; leaves it active if **non-consuming** |
| **Fetch** | Reads an existing contract without changing it | none, but the target must be active |

Here is the shape of a transaction that exercises a consuming choice whose body creates a successor contract, followed by an independent create:

```text
Transaction (submitters: [alice])
 |
 +-- root 0: Exercise Increment on #c1  (consuming, actors: [alice])
 |      |
 |      +-- consequence 0: Create Counter {owner: alice, count: 5}
 |
 +-- root 1: Create Iou {owner: alice, amount: 10}
```

The **action order** within a transaction is the preorder walk of that forest: a node, then its consequences depth-first, then its next sibling. "Created earlier in this transaction" means "earlier in preorder".

Contract keys (and the key-lookup action) are deliberately excluded from the model (Layer 1 spec, section 10).

## Parties and their roles

Every action names parties in specific roles. The roles come from the contract code: a template computes its **signatories** and **observers** from its fields, and a choice computes its **controllers** (the actors) and optional **choice observers**.

| Role | Attached to | Meaning |
|---|---|---|
| Signatory | a contract | Must authorize its creation and its archival. A stakeholder. |
| Observer | a contract | Sees the contract, authorizes nothing. A stakeholder. |
| Actor (controller) | an exercise or a fetch | The parties performing it; they must authorize it. |
| Choice observer | an exercise | Sees the exercise without controlling it. |
| Submitter (requester) | a transaction | The parties who asked for it; they authorize the root actions. |

The **stakeholders** of a contract are its signatories plus its observers.

alt-canton adds one structural guarantee: a create always has at least one signatory, and an exercise or fetch always has at least one actor. A transaction violating this cannot even be constructed, and a contract whose code returns an empty signatory list is rejected when it runs. The reason is the privacy argument below: a contract with no signatory would lie inside no party's view at all.

## Informees, witnesses and projections

Privacy in Canton is expressed per party. Each action has a set of **informees**, the parties entitled to learn about it. alt-canton uses these rules:

| Action | Informees |
|---|---|
| Create | the new contract's signatories and observers |
| Exercise, non-consuming | signatories of the target, actors, choice observers |
| Exercise, consuming | as above, plus observers of the target |
| Fetch | signatories of the target, actors |

The consuming case includes the target's observers on purpose. A consuming exercise ends a contract's life, so every stakeholder must see it; otherwise an observer would keep the contract active in its own view forever, and the union of all views would hold one contract that is both active and archived.

A party **witnesses** an action if it is an informee of that action or of any ancestor in the tree. The party's **projection** of a transaction is the set of actions it witnesses. Witnessing through an ancestor is how **divulgence** arises: a party that is a choice observer of an exercise learns about the consequences of that exercise, including contracts it is not a stakeholder of.

```text
Exercise Reveal on #private   informees: alice (signatory, actor), bob (choice observer)
 |
 +-- Create Revealed {owner: alice}   informees: alice
                                       witnesses: alice, bob   <- bob by divulgence
```

This is the scenario the `disclosure` example contracts and the Layer 3 demo play out: bob ends up holding the `Revealed` contract without being a stakeholder of it, and he never learns about the `Private` contract that was consumed.

## The three integrity conditions

The Daml/Canton ledger model calls a ledger valid when three conditions hold, plus the privacy property above. alt-canton checks all three:

| Condition | Rule | How alt-canton checks it |
|---|---|---|
| **Consistency** | A contract is created before it is used, nothing uses it after a consuming exercise, and it is consumed at most once. | Against the store, before anything is written |
| **Authorization** | Every action's required authorizers are in scope where it occurs. | A walk over the action tree |
| **Conformance** | Every action is what the contract code actually produces. | Re-running the contract code and comparing the result |

Consistency and authorization depend only on the transaction and the ledger state. Conformance needs the contract code itself; see [Smart contracts in WASM](contracts.md).

### Consistency

Validation walks the transaction in preorder. It tracks the contract ids created and consumed so far inside the transaction and asks the store about everything else. Each exercise or fetch target must be either active in the committed state, or created earlier in this transaction and not yet consumed within it. A duplicate contract id in one transaction is also rejected.

Acyclicity of the causal graph is not checked, because it holds by construction: a transaction can only reference contracts that already exist or that it creates itself.

### Authorization

Authorization follows the Daml rule:

- The **scope** at the roots is the set of submitters.
- Descending into an exercise's consequences adds the target contract's signatories and the exercise's actors to the scope.
- Each action's **required authorizers** must be a subset of the scope in force at that node: a create needs its signatories, an exercise or fetch needs its actors.

This is what lets a choice body create a contract signed by someone who did not submit the transaction: the target's signatories lend their authority to the consequences of a choice they agreed to when they signed. The `Transfer` choice in `example-contracts/token-lib` shows it. A `Token` is signed by its issuer and controlled by its owner, and transferring it creates a successor the issuer signs:

```text
scope = {alice}                                          (submitters)
Exercise Transfer on Token{issuer: bank, owner: alice}   needs {alice}   ok
  scope = {alice} + signatories(target) {bank} + actors {alice} = {alice, bank}
  Create Token{issuer: bank, owner: bob}                 needs {bank}    ok
```

### What validation does not decide

Both checks are deterministic functions of a transaction and a **given** committed state. Choosing which of two individually valid transactions wins (two transactions consuming the same contract) is agreement, not validity, and belongs to the synchronization layer (Layer 1 spec, section 1).

## Why per-party views are enough

`docs/theory/ledger-model-foundations.md` records the argument that makes a privacy-preserving design sound: the whole ledger is consistent if and only if every party's projection is consistent. The hinge is **stakeholder completeness**: a contract's signatories are informees of every action on it, so each contract's entire history sits inside at least one party's view. Per-contract consistency can then be checked from that one view, with no cross-party stitching.

This is why the participant stores (Layer 3) can each hold only their parties' projection and still add up to a consistent ledger. See [The ledger as a graph](graph-store.md).

## What alt-canton adds

The model above is Canton's. alt-canton keeps it intact and makes a few concrete choices on top.

### Contract ids are content-addressed

A contract id is not a counter or a sequence number. It is a SHA-256 hash, rendered as 64 hex characters, over the contract's template, its arguments, its signatories and observers, and a **node seed** that encodes where the create sits in its transaction tree. The node seed derives from the parent's seed and the create's position among its siblings, with a per-transaction seed at the top.

Two consequences follow:

- **An id cannot be forged.** Claiming a contract id means reproducing every input it was hashed from, so a participant can check that a contract's stored data matches its id.
- **A subtree is self-contained.** A participant that sees only one branch of a transaction can still re-derive every id inside that branch, without knowing anything about the rest of the tree. This matters because, under privacy, most participants see only branches.

### Payloads are flat and typed

A contract's arguments are a flat map from field names to scalars: integers, booleans, strings, timestamps, and lists of those. Payloads do not nest. The map has one canonical byte form, and that form is what the contract id hashes, so every participant computes the same id from the same data. See [Smart contracts in WASM](contracts.md) for what a contract author can put in a payload.

### Rejecting is not the same as failing to judge

Validation has two different failure outcomes, and alt-canton keeps them apart:

- A **rejection** is a verdict on the transaction: it is inconsistent or unauthorized, with a reason. The transaction is not applied, and the node carries on.
- A **store failure** means the node could not read its own ledger state. That says nothing about the transaction, so it is never reported as a rejection. The node stops instead of guessing.

Privacy (projection) is never a reason to reject. It decides who sees what, not whether a transaction is legal.

### Validation over partial views

Once each participant holds only its own projection (see [The ledger as a graph](graph-store.md)), it cannot judge everything, and alt-canton is explicit about what it concedes:

- **Consistency tolerates contracts the participant has never seen.** A participant legitimately witnesses divulged actions on contracts it does not hold, so an unknown target is accepted. A contract it does hold is still checked strictly: an archived one cannot be used.
- **Authorization is judged at the roots.** Each root action's required authorizers must be among the submitters. Authority for nested actions accrues down an ancestor chain a participant may not have witnessed.

The confirmation protocol closes those gaps: the transaction is split into views, one per group of informees, each participant checks the views it receives, and a mediator aggregates the answers into a verdict. That protocol has its own chapters.

### What is deliberately left out

- **Contract keys** (and key lookups) are excluded from the model.
- **Conflict resolution** is not validation. When two individually valid transactions consume the same contract, choosing the winner is the job of the ordering layer; validation only judges a transaction against a given ledger state.

## Further reading

- [Ledger-model foundations (theory notes)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/theory/ledger-model-foundations.md)
- [Layer 1 design spec](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md)
- [Non-empty party sets design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-19-altcanton-nonempty-party-sets-design.md)
- [`crates/altcanton-model/src/transaction.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-model/src/transaction.rs)
- [`crates/altcanton-model/src/ids.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-model/src/ids.rs)
- [`crates/altcanton-validation/src/consistency.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/consistency.rs)
- [`crates/altcanton-validation/src/authorization.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/authorization.rs)
- [`crates/altcanton-validation/src/projection.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/projection.rs)
- [`crates/altcanton-validation/src/partial.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/partial.rs)
- [`crates/altcanton-ledger/src/lib.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-ledger/src/lib.rs)
- Daml documentation: [Integrity](https://docs.daml.com/concepts/ledger-model/ledger-integrity.html) and [Causality and Local Ledgers](https://docs.daml.com/1.18.1/concepts/local-ledger.html)
