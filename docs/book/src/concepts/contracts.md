# Smart contracts in WASM

Contracts in alt-canton are ordinary Rust crates, compiled to WebAssembly components and run in a sandbox that can touch the ledger only through four host calls. This page covers why, what a template and a choice are, how a choice body behaves, and how the host defends the ledger against what a contract sends it. The [contract language reference](../reference/contract-language.md) is the author's full guide.

## Why Rust and WASM instead of Daml

In Daml, contracts and the applications that use them are written in different languages. A Java, TypeScript or Rust client gets its types from a code generator that reads the compiled Daml package. Those generated types are a second copy of the contract's types, only as current as the last time the generator ran.

Here a contract is a plain Rust crate, and **a client imports the same crate**:

```rust
use altcanton_contract::create_args;
use token_lib::Token;                 // the contract's own type, not a generated copy

let create = create_args(
    &Token { issuer: "acme".into(), owner: "alice".into(), amount: 3 },
    |module, name, leaves| Command::Create { code_ref: CodeRef::new(module, name), args: leaves.into() },
);
```

Change a field, and every client that builds it stops compiling. The demos build every command this way, so no template or choice name is written by hand.

WebAssembly gives the ledger what it needs from a contract language:

- **A sealed sandbox.** A contract has no files, network, clock or randomness. It reaches the ledger only through functions the host provides.
- **Determinism.** Every participant that re-runs a contract must get the same transaction, and a sandbox with no hidden inputs makes that achievable.
- **A typed, language-neutral boundary.** The WebAssembly Component Model declares the interface once, in a WIT file, and checks it on both sides. Another Component Model language could write contracts too.

Digital Asset's [Polyglot Canton white paper](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf) argues for the same direction. alt-canton agrees with its Wasm work on the decision that matters most: a contract **calls back into the host** for `create`, `fetch` and `exercise` while it runs, so a choice can read a contract and branch on what it found.

## Templates and choices

The `altcanton-contract` vocabulary is shaped like Daml's:

| Concept | What the author writes | What it decides |
|---|---|---|
| **Template** | A struct with `#[derive(Payload)]` and an `impl Template` marked `#[template]` | The contract's data, signatories, observers, and a precondition checked on create |
| **Choice** | A struct with `#[derive(Payload)]` and an `impl Choice` marked `#[choice]` | Its template, whether it is consuming, its controllers and choice observers, its result, and its body |
| **Ledger** | Nothing; the host provides it | What a body can do: `create`, `fetch`, `exercise`, `log` |

The party functions and the precondition are **pure functions of the contract's data**. They get no ledger handle, and the host enforces that at run time. A package names itself once with `module!`, and one `guest!` invocation lists everything a component serves; it rejects at compile time a table that could not dispatch.

```rust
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
        Ok(ContractId(ac::create(l, &Counter { owner: t.owner, count: t.count + 1 })))
    }
}

altcanton_contract::guest! { templates: [Counter], choices: [Increment, IncrementOther, Recur] }
```

The other examples each show one idea: `iou` fetches a contract and branches on its value, `disclosure` shows observers and divulgence, `token` has a signatory (the issuer) who is not its controller (the owner), and `market` exercises another package's choice.

## How a choice body behaves

A body is straight-line Rust with the properties of Daml's `Update`:

- **Bind.** `create` returns the new id, `fetch` the contract's data, `exercise` the choice's result.
- **Value-dependent logic.** A body can read the ledger and decide what to do next.
- **Nesting.** An exercise inside a body becomes a sub-tree; the host assembles the whole tree.
- **All or nothing.** An error, or `?`, discards the whole transaction.
- **Describe, do not mutate.** Nothing is written until the transaction is validated and committed.

## What the sandbox guarantees

| Guarantee | How |
|---|---|
| No hidden inputs | WASI grants no environment, arguments, streams, files or network |
| Nothing survives between calls | Every call gets a fresh instance |
| A runaway contract cannot hang a node | 100,000,000 units of fuel per call |
| A contract cannot exhaust memory | 16 MiB per instance |
| Recursion is bounded | Nested exercises stop at depth 100 |
| Party rules are pure | They run in a mode where `create`, `fetch` and `exercise` trap |

A fresh instance per call matters for privacy too: a participant re-runs only the branches it can see, so state kept between actions could make two participants disagree. A contract fault is a **rejection**, not a crash, and its message names the call chain, innermost cause last.

The host runs on WASI 0.3 and is asynchronous, so a guest's `fetch` waits on the store without holding a runtime thread.

## The boundary

The host provides `create`, `fetch`, `exercise` and `log`. A component exports `exercise-choice`, `signatories`, `observers`, `controllers`, `choice-observers`, `consuming` and `precond`. Data crosses as a **payload**: the template's identity, an optional choice name, and a flat list of named scalar **leaves**.

What a payload may hold is checked **at compile time**: `bool`, `i64`, `String`, a party, a contract id, a timestamp, or a `Vec` or `Option` of one. Floats, `u64`, maps and nested structs do not compile.

A guest builds its own leaves, so the host trusts none of them. It rejects an empty leaf name, a dot, a duplicate, a reserved name, and a timestamp the store cannot hold, in a choice's result as well as in a payload. Wherever it can resolve a template independently, it compares that with the name the payload claims: on a client command, a nested exercise and a typed `fetch`. Without the `fetch` check, a `Token` would decode quietly as an `Iou`, since it has every field an IOU needs.

## Conformance: the code is the law

Every action on the ledger must be what the contract code produces. A validator re-runs the commands with the same seed, so the content-addressed ids come out the same, and requires the result to equal what was submitted. In the confirmation protocol each participant does this for each [view](../architecture/transaction-lifecycle.md) it receives.

## Building and testing

A body depends only on the `Ledger` trait, so a contract can be unit-tested natively against a mock ledger, with no WASM and no database. To run in the ledger it compiles to a `wasm32-wasip3` component with a plain `cargo build`; `cargo xtask build-contracts` builds the examples.

## Further reading

- [Contract language reference](../reference/contract-language.md)
- [`contract.wit`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/wit/contract.wit), [`wire.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/wire.rs) (the trust boundary), [`host.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/host.rs)
- [WASM boundary vs. Polyglot Canton](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md)
- [Layer 2 design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md)
