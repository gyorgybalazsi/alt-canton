# Smart contracts in WASM

This page explains how smart contracts work in alt-canton: they are ordinary Rust, compiled to WebAssembly components, and run in a sandbox that can affect the ledger only through a small set of host calls. It covers why WASM was chosen, what a template and a choice are, how a choice body behaves, what the sandbox guarantees, and how the host defends the ledger against what a contract sends it. For the full author's reference, see the [contract language reference](../reference/contract-language.md).

## Why WASM

Canton's own contract language is Daml. alt-canton instead runs contracts written in Rust and compiled to WebAssembly, following Digital Asset's Polyglot Canton whitepaper, which observes that a ledger designed today would likely use Wasm from the outset.

WASM gives the ledger three things it needs:

- **A sealed sandbox.** A contract has no ambient access to files, network, clocks or randomness. The only way it can touch the ledger is through functions the host chooses to provide.
- **Determinism.** Every participant that re-runs a contract must get the same transaction. A sandbox with no hidden inputs makes that achievable.
- **A typed, language-neutral boundary.** alt-canton uses the WebAssembly Component Model, so the interface between the ledger and a contract is declared once in a WIT file and checked on both sides. No one writes marshalling code by hand.

alt-canton's design converges with Digital Asset's own Wasm work on the decision that matters most: the contract **calls back into the host** for `create`, `exercise` and `fetch` while it runs, rather than returning a finished description. Only that shape lets a choice read a contract and branch on what it found. It diverges in using the Component Model instead of hand-marshalled byte buffers, which Digital Asset's runtime could not offer. The comparison is recorded in the WASM boundary design note listed below.

## Templates and choices

A contract package is a Rust crate written against the `altcanton-contract` vocabulary, which is deliberately shaped like Daml's:

| Concept | What the author writes | What it decides |
|---|---|---|
| **Template** | A struct of fields with `#[derive(Payload)]`, and an `impl Template` marked `#[template]` | The contract's data, its **signatories**, its **observers**, and a **precondition** that must hold on create |
| **Choice** | A struct of arguments with `#[derive(Payload)]`, and an `impl Choice` marked `#[choice]` | Which template it acts on, whether it is **consuming**, its **controllers** and **choice observers**, its result type, and its **body** |
| **Ledger** | Nothing: the host provides it | The only way a body can act: `create`, `fetch`, `exercise`, `log` |

Party rules (signatories, observers, controllers, choice observers) and the precondition are **pure functions of the contract's data**. They receive no ledger handle, so "who must sign this" is a deterministic function of the fields, and the host enforces that purity at run time (see the sandbox section).

Each package declares its name once with `module!`, and each template's identity is the pair (package, template name). The attributes derive those names from the types, so a name cannot drift from the type it names. A component lists everything it serves in one `guest!` invocation, which generates the dispatch code and rejects at compile time a table that could not dispatch, such as two templates with the same name.

## A complete example

The `Counter` package from `example-contracts/counter`, slightly abridged:

```rust
use altcanton_contract::{self as ac, Choice, ContractId, Ledger, Party, Payload, Template};

altcanton_contract::module!("counter");

#[derive(Payload)]
pub struct Counter { pub owner: Party, pub count: i64 }

#[altcanton_contract::template]
impl Template for Counter {
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    fn precond(&self) -> Result<(), String> {
        if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) }
    }
}

#[derive(Payload)]
pub struct Increment;

#[altcanton_contract::choice]
impl Choice for Increment {
    type Tpl = Counter;
    type Result = ContractId;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<ContractId, String> {
        let next = Counter { owner: t.owner, count: t.count + 1 };
        Ok(ContractId(ac::create(l, &next)))
    }
}

// IncrementOther and Recur, two more choices on Counter, are omitted here.

altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Increment, IncrementOther, Recur],
}
```

Exercising `Increment` produces the transaction tree from [The Canton ledger model](ledger-model.md): a consuming exercise on the old counter, with one consequence, the create of its successor. The owner signs the counter and controls the choice, so the owner alone can authorize both.

The other example packages each demonstrate one idea:

| Package | Demonstrates |
|---|---|
| `iou` | A body that **fetches** another contract and branches on its value |
| `disclosure` | Observers, choice observers and **divulgence**; the Layer 3 demo runs it |
| `token` | A template whose signatory (the issuer) differs from its controller (the owner) |
| `market` | A package that exercises **another package's** choice (`Resell` calls `token`'s `Transfer`) |

## How a choice body behaves

A body is straight-line Rust that calls the ledger. It has the properties of Daml's `Update` monad without a monad type:

- **Bind.** A host call returns a value the body can use next: `create` returns the new contract id, `fetch` returns the contract's data, `exercise` returns the choice's result.
- **Value-dependent logic.** A body can read the ledger and decide what to do. The `iou` package's `FetchAndFlag` fetches another IOU and creates a new one whose amount depends on what it read.
- **Nesting.** Exercising a choice from inside a body produces a nested sub-tree. The host assembles the full consequence tree.
- **All or nothing.** Returning an error (or propagating one with `?`) discards the entire transaction. There are no partial effects.
- **Describe, do not mutate.** `create`, `exercise` and `fetch` record effects into the transaction the host is building. Nothing is written to the ledger until the transaction is validated and committed.

The authority rules of the ledger model apply unchanged. Required authorizers come from the party functions: a create needs its template's signatories, an exercise or fetch needs the choice's controllers. Inside a body, the scope includes the target contract's signatories and the exercise's actors, which is what lets a choice create a contract its controller does not sign.

## What the sandbox guarantees

| Guarantee | How |
|---|---|
| No hidden inputs | The WASI environment grants nothing: no environment, arguments, standard streams, files or network |
| Nothing survives between calls | Every call into a contract gets a fresh sandbox instance |
| A runaway contract cannot hang a node | Each call is fuel-metered (100,000,000 units) and traps when the fuel runs out |
| A contract cannot exhaust memory | Each instance is capped at 16 MiB |
| Recursion is bounded | Nested exercises are limited to a depth of 100 |
| Party rules are pure | Signatories, observers, controllers, choice observers, consuming and the precondition run in a mode where `create`, `fetch` and `exercise` trap |

A fresh instance per call is not only hygiene. Under privacy, a participant re-running a transaction executes only the branches it can see, so any state a contract kept between actions could make two participants disagree.

A contract fault is a **rejection**, not a crash. A failed precondition, an empty signatory or controller list, a body that returns an error, or a guest that cannot answer all reject the transaction with a message naming the call and the template. A nested failure reads as the call chain, innermost cause last:

```text
Exercise on counter#Counter failed: Consuming on disclosure#Shared failed: no choice Increment
```

## The boundary: what crosses and what the host checks

The WIT file declares the whole interface. The host provides four imports (`create`, `fetch`, `exercise`, `log`), and a component exports seven functions: `exercise-choice`, `signatories`, `observers`, `controllers`, `choice-observers`, `consuming` and `precond`.

Data crosses as a **payload**: the template's identity (package and name), an optional choice name, and a flat list of named scalar **leaves**. A leaf holds a boolean, a 64-bit integer, a string, a timestamp, or a list of those. Payloads do not nest.

```text
payload {
  code:   { module: "counter", name: "Counter" }
  choice: none
  leaves: [ owner = "alice", count = 5 ]
}
```

What an author may put in a payload is checked **at compile time**. A field must be `bool`, `i64`, `String`, a party, a contract id, a timestamp, or a `Vec` or `Option` of one of those. Floats, `u64`, maps and nested structs do not compile. An `Option` that is `None` writes no leaf at all, while an empty `Vec` writes a present, empty list, so the two remain distinguishable.

A contract builds its own leaves, so the host does not trust them. Every payload a guest sends is checked before it can reach a transaction:

- A leaf name must be non-empty, contain no dot, appear only once, and not be one of the store's reserved property names (such as `contract_id`, `offset` or `domain`; see [The ledger as a graph](graph-store.md)).
- A timestamp must be one Neo4j can represent.
- A choice's result gets the same checks, because it comes from the same untrusted guest.

A client's command arguments go through the same rules before any contract runs.

### Identity checks

Every payload names the template it came from. Wherever the host also resolves that template independently, it compares the two:

- **A client command** naming one package's choice but aimed at another package's contract is rejected before any contract code runs.
- **A nested exercise** whose payload names a different template or choice than the one actually being called is rejected.
- **A typed `fetch`** checks that the contract is the template the body asked for. Without that check, a `Token { issuer, owner, amount }` would decode silently as an `Iou { owner, amount }`, because every field the IOU needs is present.

Two places correctly skip the comparison. `create` takes no separate template argument, because the payload is the only thing naming it, and a second argument could only invent a disagreement. And when the host calls an export, it built the payload itself from the identity it passes, so comparing them would compare a value with itself.

## Conformance: the contract code is the law

The third integrity condition of the ledger model is **conformance**: every action on the ledger must be what the contract code actually produces. alt-canton checks it by re-running the transaction's root commands in the interpreter, with the same transaction seed so that the content-addressed contract ids come out identical, and requiring the produced transaction to equal the recorded one exactly. A transaction whose party sets, payloads or consequences differ from what the code yields is rejected before it is committed.

In the multi-participant protocol each participant applies the same idea to the parts of a transaction it can see, re-running each view it receives.

## Testing and building contracts

Because a body depends only on the `Ledger` trait, a contract can be unit-tested natively against a mock ledger, with no WASM runtime and no database; the dispatch helper the WASM host calls is the same one a native test calls. To run a contract in the ledger, it is compiled with `cargo component` to a `wasm32-wasip1` component, and `cargo xtask build-contracts` builds the example packages. The [contract language reference](../reference/contract-language.md) covers testing, packaging across crates, and every rule a contract must follow.

## Further reading

- [Contract language reference](../reference/contract-language.md)
- [WASM boundary vs. Polyglot Canton (design note)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md)
- [Layer 2 execution boundary design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md)
- [Layer 2 payload, identity and conformance design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-12-altcanton-layer2-payload-identity-conformance-design.md)
- [Payload encoding design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-22-altcanton-payload-encoding-design.md)
- [Template identity design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md)
- [Cross-package design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-21-altcanton-cross-package-design.md)
- [Error channel design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-21-altcanton-error-channel-design.md)
- [`crates/altcanton-execution/wit/contract.wit`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/wit/contract.wit)
- [`crates/altcanton-contract/src/lib.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-contract/src/lib.rs)
- [`crates/altcanton-execution/src/wire.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/wire.rs)
- [`crates/altcanton-execution/src/host.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/host.rs)
- [`crates/altcanton-execution/src/conformance.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/conformance.rs)
- [`example-contracts/counter/src/lib.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/example-contracts/counter/src/lib.rs)
- [Polyglot Canton whitepaper (PDF)](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf)
