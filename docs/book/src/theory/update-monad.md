# What Daml's `Update` monad guarantees

This chapter is about Daml, not alt-canton. It asks what a contract author gets from the fact that Daml's ledger updates are a monad, and it answers from the Daml 3.x documentation and the Daml standard library's source. alt-canton's own contract language makes different choices, which [Smart contracts in WASM](../concepts/contracts.md) describes.

## `Update` is a monad, which Daml calls `Action`

Daml's monad class is named `Action`. The standard library documentation says so directly: "`Action` (called `Monad` in Haskell)", and "The really important Actions in Daml are `Update` and `Script`." `Update` also has `Functor` and `Applicative` instances, as every `Action` must. In the standard library's source, `pure` and `>>=` for `Update` are engine primitives, `UPure` and `UBind`, so the engine itself decides what binding two updates means.

A choice body is an `Update` expression. A `do` block chains updates with `>>=`, and each `<-` names a result that later steps can use.

```daml
choice Split : (ContractId Iou, ContractId Iou)
  with amount : Decimal
  controller owner
  do
    first  <- create this with amount = amount
    second <- create this with amount = this.amount - amount
    return (first, second)
```

## The guarantees

### 1. Effects show up in the type

Daml expressions are pure: the documentation says "Expressions in Daml are pure in the sense that they have no side-effects". A function whose type is `Int -> Int` cannot create, fetch or archive a contract, because those operations return an `Update`, and nothing turns an `Update a` back into a plain `a`. A signature therefore tells the reader whether a function can touch the ledger.

`Update` is not the only effect type. `Script`, the type of Daml's test and client scripts, is an `Action` too, and its `submit` sends commands to a ledger. Inside a template, though, `Update` is the only way to act on the ledger.

### 2. Only ledger effects are possible

The documentation's update reference lists what an `Update` can do: `create`, `exercise`, `exerciseByKey`, `fetch`, `fetchByKey`, `visibleByKey`, `lookupByKey`, `archive`, `abort`, `assert` and `getTime`. Interfaces add `fetchFromInterface`, and the standard library adds helpers such as `assertMsg`, `failWithStatus`, `debug`, and the ledger-time checks in the next section. In Daml 3.x, contract keys need the `--target=2.3` build option.

No update reads a file, opens a connection, draws a random number or reads the machine's clock. The documentation does not state this as a rule; it follows from the list, because the standard library offers no such operation in `Update` and pure code cannot perform one. Two participants that run the same choice on the same inputs therefore produce the same result, which is what lets a participant validate a transaction by running it again.

### 3. Time is the ledger's time

`getTime` does not read a clock. "When you call `getTime`, it is the LT that is returned": the transaction's **ledger time**, which the submitting participant determines and which travels with the transaction, so every participant that validates it sees the same value. Each ledger bounds the difference between ledger time and record time, the time the transaction is persisted, with a **skew** policy, and rejects a transaction outside it.

Daml 3.x adds a second way to reason about time. `isLedgerTimeLT`, `isLedgerTimeLE`, `isLedgerTimeGT`, `isLedgerTimeGE`, `assertWithinDeadline` and `assertDeadlineExceeded` compare ledger time with a bound instead of returning it. The documentation recommends them where a transaction is prepared long before it is submitted, as with external signing, because a `getTime` call limits the gap between preparation and submission to one minute by default. [How contracts tell the time](ledger-time.md) explains how Canton chooses and checks the ledger time, and how other systems compare.

### 4. Order is explicit, and the result is a tree

In a `do` block the updates run in the order written, and a later step sees an earlier one's result, such as the id of a contract created two lines above. The order is also the shape of the outcome. Every `create`, `fetch`, `exercise` and key lookup becomes a node of the transaction, and an exercise's own body becomes that node's children. The result is the tree of actions that the Canton ledger model validates ([The Canton ledger model](../concepts/ledger-model.md)). `getTime` adds no node; it binds the transaction to its ledger time.

### 5. It is all or nothing

An `abort`, a failed `assert`, or a `fetch` of a contract that is no longer active fails the whole transaction. For `abort` the reference says "nothing in it will be committed to the ledger", and in general "A transaction is committed as a whole … or it fails". No transaction commits halfway.

Daml did allow one way around this. User-defined exceptions caught with `try … catch` roll back only the effects inside the `try`, which the transaction records as a rollback node. Daml 3.x deprecates them: the standard library says "Exceptions are deprecated, prefer `failWithStatus`, and avoid using catch". Code that avoids them gets all or nothing holds without qualification.

### 6. Nothing runs until it is submitted

An `Update` is a value that describes effects; it does not perform them. "Actions only have an effect when they are performed." Pure code can build updates, put them in lists, pass them to functions and combine them with `mapA` or `forA` without any effect taking place. The engine runs an `Update` only when a command is submitted or a choice is exercised, and then in the context of the ledger.

## What the monad does not give

The monad says how effects combine. It says nothing about who may cause them or whether the result is a legal ledger state.

- **Authorization** comes from the template's declarations: its signatories, the choices' controllers, and a key's maintainers. The ledger checks it when the transaction is validated, and a `create` without its signatories' authority fails then, not at compile time.
- **Consistency**, that a contract is active when it is used and is consumed at most once, is checked against the ledger. A `fetch` fails on an archived contract, but only when the update runs.
- **Privacy**, who sees which part of a transaction, comes from the ledger model's informee and witness rules.

Some updates carry part of these rules with them. `lookupByKey`, for example, needs the authority of every maintainer of the key and aborts without it. Those checks still happen when the update runs.

## Sources

Read 2026-12-01, documentation for Canton 3.x (examples use SDK 3.5.1):

- [Daml language reference](https://docs.canton.network/appdev/reference/daml-language-reference.md): choice bodies, the update list, `abort`, `fetch`, exceptions
- [The standard library](https://docs.canton.network/appdev/modules/m3-standard-library.md): `Action`, `Functor`, `Applicative`
- [Working with time](https://docs.canton.network/appdev/modules/m3-working-with-time.md): purity, ledger time, skew, the ledger-time checks, `failWithStatus`
- [Design patterns](https://docs.canton.network/appdev/modules/m3-design-patterns.md): the execution model, transaction trees, privacy
- [Contract keys](https://docs.canton.network/appdev/modules/m3-contract-keys.md): key lookups and their authorization
- [`DA/Internal/LF.daml`](https://github.com/digital-asset/daml/blob/main/sdk/compiler/damlc/daml-stdlib-src/DA/Internal/LF.daml): the `Update` instances, `HasTime`, the exceptions deprecation
