# Smart contracts in WASM

Contracts in alt-canton are ordinary Rust crates, compiled to WebAssembly components and run in a sandbox that can touch the ledger only through the calls the host provides. This page covers why, what a template and a choice are, how a choice body behaves, and how the host defends the ledger against what a contract sends it. The [contract language reference](../reference/contract-language.md) is the author's full guide.

## Why Rust and WASM instead of Daml

In Daml, contracts and the applications that use them are written in different languages. A Java, TypeScript or Rust client gets its types from a code generator that reads the compiled Daml package. Those generated types are a second copy of the contract's types, only as current as the last time the generator ran.

Here a contract is a plain Rust crate, and **a client imports the same crate**:

```rust
use altcanton_contract::{create_args, Int};
use token_lib::Token;                 // the contract's own type, not a generated copy

let create = create_args(
    &Token { issuer: "acme".into(), owner: "alice".into(), amount: Int::new(3) },
    |module, name, leaves| Command::Create { code_ref: CodeRef::new(module, name), args: leaves.into() },
);
```

Change a field, and every client that builds it stops compiling. The demos build every command this way, so no template or choice name is written by hand.

WebAssembly gives the ledger what it needs from a contract language:

- **A sealed sandbox.** A contract has no files, network, wall clock or randomness. It reaches the ledger, and the transaction's [ledger time](../theory/ledger-time.md), only through functions the host provides.
- **Determinism.** Every participant that re-runs a contract must get the same transaction. A sandbox with no hidden inputs makes that achievable, and the host checks each component for it before running it.
- **A typed, language-neutral boundary.** The WebAssembly Component Model declares the interface once, in a WIT file, and checks it on both sides. The boundary is language-neutral, but a contract is not free to use any language: it may import only the ledger interface (no WASI, the WebAssembly System Interface) and may not use floats, SIMD, threads or GC, so that it stays deterministic and all its work runs inside the fuel meter. In practice that means a language whose output imports nothing else, which today is `no_std` Rust; [Motivation](../motivation.md#contracts-in-webassembly) says which other languages could and could not work.

Digital Asset's [Polyglot Canton white paper](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf) argues for the same direction. We agree with its Wasm work on the decision that matters most: a contract **calls back into the host** for `create`, `fetch` and `exercise` while it runs, so a choice can read a contract and branch on what it found.

## Templates and choices

The `altcanton-contract` vocabulary is shaped like Daml's:

| Concept | What the author writes | What it decides |
|---|---|---|
| **Template** | A struct with one `#[template(signatory(..), observer(..), ensure(..), agreement(..))]` attribute | The contract's data, signatories, observers, a precondition checked on create, and an optional agreement text |
| **Choice** | A struct with `#[derive(Payload)]`, and an `impl Choice` holding only its body, marked `#[choice(controller(..))]` | Its template and result (read from the body's signature), whether it is consuming (yes, unless marked `nonconsuming`), its controllers and choice observers, and its body |
| **Ledger** | Nothing; the host provides it | What a body can do: `l.create`, `l.fetch`, `l.exercise`, `l.archive`, `log`, and read the ledger time with `time` and `time_before` |

The party functions, the precondition and the agreement are **pure functions of the contract's data**. They get no ledger handle, and the host enforces that at run time. The agreement, after Daml's `agreement` clause, states in words what the signatories agree to. The host evaluates it on every create, so a body that panics aborts the create, but records nothing: any participant holding the contract can recompute it. A package names itself once, in `guest!`'s `module:` or with `module!`, and one `guest!` invocation lists everything a component serves; it rejects at compile time a table that could not dispatch.

```rust
use altcanton_contract::prelude::*;

#[template(signatory(owner), ensure(count >= 0, "count must be >= 0"))]
pub struct Counter { pub owner: Party, pub count: Int }

#[derive(Payload)]
pub struct Increment;

#[choice(controller(owner))]
impl Choice for Increment {
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Update<ContractId<Counter>> {
        l.create(&Counter { count: t.count + 1, ..t })
    }
}

altcanton_contract::guest! {
    module:    "counter",
    templates: [Counter],
    choices:   [Increment, IncrementOther, Recur],
}
```

A template must name a signatory, or it does not compile. `Update<T>` is `Result<T, String>`.

A template's `signatory(..)` and `observer(..)` each take a comma-separated list, as Daml's clauses do. An item is a field (`owner`), a path into one (`terms.issuer`), or any Rust expression over the template's fields whose value is a party or a collection of them: a `Party`, a `Vec`, an `Option` or a `BTreeSet` of parties, a reference to one, or an array. Inside an expression a field is named bare, as in `ensure`, or through `this`, Daml's name for the contract's data. So a bond its owner co-signs is written

```rust
#[template(
    signatory(if co_signed { vec![issuer.clone(), owner.clone()] } else { vec![issuer.clone()] }),
    observer(regulator, [&this.auditor, &owner]),
)]
pub struct Bond { pub issuer: Party, pub owner: Party, pub auditor: Party, pub regulator: Party, pub co_signed: bool }
```

A bare name alone is read as a field, so `signatory(ADMIN)` means a field `ADMIN`; write `signatory((ADMIN))` for a constant. `self` is refused in a template's party clauses, because in a choice's party clauses `self` is the choice's argument, and a template has none. The clauses are pure: they get no ledger, and a panic aborts the transaction. An expression that yields no signatory compiles and is refused when the contract is created, as Canton refuses it. A choice's `controller(..)` and `observer(..)` still take fields and paths only; expressions there are the next stage of issue #372.

A party list is a set, as in Daml. The host sorts each list the party functions return and drops repeats, so a party named twice, such as an issuer who is also the owner, is one stakeholder, and the contract's id is derived over that set. `disclosure`'s `Joint` is that case. Unlike Canton, a party that is both a signatory and an observer stays in both lists.

Every template also gets an implicit consuming choice named `Archive`, controlled by its signatories, with no argument and an empty body, as Daml's compiler gives every template one; `guest!` refuses a choice of your own by that name. The other examples each show one idea: `iou` fetches a contract and branches on its value, `disclosure` shows observers and divulgence, `token` has a signatory (the issuer) who is not its controller (the owner), and `market` exercises another package's choice.

An **interface** lets code act on any template that implements it, as Daml's does: `asset`'s `Asset` declares a view, methods and the choice `Give`, `token` and `iou` implement it with `#[implements(Asset)]`, and `market`'s `Settle` gives either through `ContractId<dyn Asset>` without naming a template. The contract language reference's "Interfaces" section has the rules.

## How a choice body behaves

A body is straight-line Rust with the properties of Daml's `Update`:

- **Bind.** `create` returns the new id, `fetch` the contract's data, `exercise` the choice's result.
- **`self`.** A body may take a fourth parameter, `self_id: ContractId<YourTemplate>`, the id of the contract it is exercised on, as Daml's `self`; `#[choice]` adds it when a body leaves it out. `l.archive(&self_id)` is Daml's `archive self`. A consuming choice's contract is gone before its body runs, so a consuming body that uses `self_id` is rejected.
- **Value-dependent logic.** A body can read the ledger and decide what to do next.
- **Nesting.** An exercise inside a body becomes a sub-tree; the host assembles the whole tree.
- **Authorized as it goes.** The interpreter checks a create once its signatories are known, an exercise before its body runs, and a fetch when it reads, as Canton's does. A fetch needs the authority of one of the fetched contract's stakeholders.
- **One time.** `time()` returns the transaction's ledger time, which the submitter picks and every confirmer re-runs with, so every run reads the same value.
- **All or nothing.** An error, or `?`, discards the whole transaction.
- **Describe, do not mutate.** Nothing is written until the transaction is validated and committed.

## What the sandbox guarantees

| Guarantee | How |
|---|---|
| No hidden inputs | The host links no WASI, so a contract has no wall clock, randomness, environment, files or network; the only time it reads is the transaction's ledger time |
| Nothing nondeterministic runs | Every participant checks a component when it loads it, and refuses one that imports anything but the ledger interface, or uses floats, SIMD, threads, GC or async builtins |
| Arithmetic does not wrap | A payload integer is `Int`, whose arithmetic is checked in its own code, so an overflow or a division by zero fails the transaction whatever flags built the contract, as Daml's `Int` overflow does |
| Nothing survives between calls | Every call gets a fresh instance |
| A runaway contract cannot hang a node | 100,000,000 units of fuel per call, ten calls' worth per transaction, and a 60 s deadline as a backstop |
| A contract cannot exhaust memory | 16 MiB per instance, 256 MiB across a transaction's live instances |
| A transaction stays bounded | At most 1,000 actions, and nested exercises stop at depth 100 |
| Party rules are pure | They run in a mode where `create`, `fetch`, `exercise` and the ledger-time calls trap |

A fresh instance per call matters for privacy too: a participant re-runs only the branches it can see, so state kept between actions could make two participants disagree. A contract fault is a **rejection**, not a crash, and its message names the call chain, innermost cause last. A panic reaches the host as its message, through the `abort` import, so an overflow reads `contract aborted: Int overflow: add of 9223372036854775807 and 1`. The deadline is the exception: wall time differs between participants, so passing it is a local fault, never a verdict.

The load-time check is what makes these rules hold for every contract, not only for an author who keeps them. A guest built with Rust's `std` imports WASI, so it is refused, whoever compiled it.

The host is asynchronous, so a guest's `fetch` waits on the store without holding a runtime thread.

## The boundary

The host provides `create`, `fetch`, `exercise`, `log`, `abort`, `ledger-time` and `ledger-time-before`, and for [interfaces](../pieces/interfaces.md) `fetch-interface`, `exercise-interface`, `interface-view`, `call-method` and `cast-interface`. A component exports `exercise-choice`, `signatories`, `observers`, `controllers`, `choice-observers`, `consuming`, `precond` and `agreement`; `module`, `version` and `schema`, which name the module it serves, its version and its types; and the `instance-*` and `interface-*` exports an interface instance or an interface module needs. [`contract.wit`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/wit/contract.wit) is the full list. Data crosses as a **payload**: the template's identity, an optional choice name, and its fields as one **value**. A choice's result crosses as a value too. WIT has no recursive types, so a value crosses as an **arena**: a list of nodes, the root first, where a record, a list, a map, an optional or a variant names its children by their index. The client's protobuf `Value` uses the same arena, because a recursive protobuf message would meet prost's decoder at its recursion limit of 100, the same as the value's depth limit.

What a payload may hold is checked **at compile time**: `()`, `bool`, `Int`, `Numeric<S>`, `String`, `Timestamp`, `Date`, a party, a contract id `ContractId<T>`, and `Vec`, `Option`, `BTreeMap`, `Box` and tuples of them, nested to any shape, along with any type that derives `Payload`. A struct crosses as a record, an enum whose variants carry nothing as an enum, and any other enum as a variant; generic types derive too. A `BTreeMap` keyed by `String` is a text map, and one keyed by any other type a gen map. Floats, `u64`, a bare `i64` and `HashMap` do not compile, and the error names the field and says why. The order book in [`example-contracts/market`](https://github.com/gyorgybalazsi/alt-canton/blob/main/example-contracts/market/src/lib.rs) is a worked example: a template holding a list of order records, each with an enum and a variant, which a choice appends to and another searches.

A contract id names its template, as Daml's `ContractId a` does: `create` answers a `ContractId<T>`, `fetch::<T>` and `archive::<T>` take one, and `exercise` takes an id of its choice's template, so passing a `Token`'s id where a `Counter`'s is meant does not compile. The template exists only at compile time. On the ledger an id is one kind carrying no template, so `fetch` still checks the template the host resolved, and `coerce`, Daml's `coerceContractId`, claims another template for an id without checking anything.

Reading is strict, as Daml's type check is. A field the type does not have, a missing field (even an `Option`'s, because absence is not `None`), an unknown constructor and a value of another kind are each refused, at every level, naming the field.

A guest builds its own arena, so the host trusts none of it. It rejects a child that does not come after its parent, which rules out a cycle, a node named twice or never, a key twice, nesting deeper than 100, and a payload whose root is not a record. Then it applies the value rules: every name an identifier, at most 1 MiB and 100,000 nodes, and every timestamp and date one the store can hold, in a choice's result as well as in a payload, at every depth. A payload's top-level names must not be reserved. Wherever it can resolve a template independently, it compares that with the name the payload claims: on a client command, a nested exercise and a typed `fetch`. Without the `fetch` check, a `Token` would decode quietly as an `Iou`, since it has every field an IOU needs.

## Which build created a contract

Two participants may run different builds of a module under the same name. To tell them apart, each component has a **package id**: the SHA-256 of its bytes. The host hashes a component's file once, compiles those same bytes, and records the package id on every contract it creates. The package id is part of the contract id and of the view hash, so a contract names exactly the build that created it. An existing contract always runs that build, and a node may load several builds of one module side by side. A component names its own module through its `module()` export, and the host refuses one loaded under another name.

Clients and contracts still name a template by module and name. Which build a new create runs is a fact on the synchronizer's [topology ledger](../pieces/topology.md): a participant **vets** a package for a module, and a create runs the build its submitting participant vetted most recently. A view whose code some informee's host has not vetted is rejected, after Canton's package vetting.

Every vetting also names the **source bundle** its package was built from: the guest's source, its lockfile, its vendored dependencies and the toolchain pin, named by a hash of their contents. The operator's tool, [`altcanton-bundle`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-bundle/src/lib.rs), packs and rebuilds a bundle under the same recipe as the repository's own build. Vetting from a bundle rebuilds it, vets the package the rebuild produced, refuses a rebuild to any package but one the operator names, and orders nothing when the rebuild fails. An operator who checked the source some other way can still vet a package with a source id by hand. Either way, anyone can rebuild the named bundle and check that it produces the vetted package.

## Conformance: the code is the law

Every action on the ledger must be what the template's code produces. A validator re-runs the commands with the same transaction seed, so the content-addressed ids come out the same, and requires the result to equal what was submitted. In the confirmation protocol each participant does this for each [view](../architecture/transaction-lifecycle.md) it receives.

## Building and testing

A body depends only on the `Ledger` trait, so a contract can be unit-tested natively, with no WASM and no database. `altcanton_contract::testing::MockLedger` runs a contract's choice bodies, nested exercises included, and applies the interpreter's authorization and precondition rules at each step; a test in the execution crate runs the same scenarios through the mock and the real interpreter and requires the same outcome. A contract is a `no_std` crate: it opens with `#![cfg_attr(not(test), no_std)]` and `use altcanton_contract::prelude::*;`, `altcanton-contract` supplies the heap, and `guest!` defines the panic handler that sends a panic's message to the host. To run in the ledger it compiles for `wasm32-unknown-unknown` into a component with a plain `cargo build`; `just build-contracts` builds the examples, with overflow checks on, and CI checks that they rebuild to the committed bytes.

## Further reading

- [Contract language reference](../reference/contract-language.md)
- [How the contract language meets the Daml paper](../theory/daml-paper.md)
- [`contract.wit`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/wit/contract.wit), [`wire.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/wire.rs) (the trust boundary), [`host.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/host.rs)
- [WASM boundary vs. Polyglot Canton](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md)
- [Layer 2 design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md)
