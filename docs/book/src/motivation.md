# Motivation

## Contracts in WebAssembly

The external prompt came from the Canton Network's [Polyglot Canton white paper](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf), which says: "If Canton were developed today, it would likely take advantage of Wasm from the outset." That suggested a question: what would Daml-style contracts look like if WebAssembly were their only runtime?

alt-canton answers it with contracts written in Rust. Rust macros (`#[template]`, `#[choice]`, `#[derive(Payload)]`) give a template the shape of a Daml template, with signatories, observers and choices, and the crate compiles to a WebAssembly component that a Wasmtime host runs in a sandbox.

The white paper takes a related path from the other side. It keeps Canton and Daml, and adds a Wasm runtime, Chicory, chosen because it runs on the JVM that Canton already uses. Contracts written in languages such as Rust are compiled to Wasm and can call Daml contracts, and the paper also looks at Solidity. alt-canton instead re-implements the ledger model itself in Rust, so WebAssembly is the only contract runtime and no Daml is involved.

## The ledger as a graph

The internal motivation is an observation about the data. A Canton ledger is an event graph: transactions hold trees of create, exercise and fetch events, and edges link each contract to the event that created it, the events that used it and the one that archived it. The natural place to keep a graph is a graph database. That idea came first in [canton-event-graph-syncer](https://github.com/gyorgybalazsi/canton-event-graph-syncer), which streams a real Canton ledger into SurrealDB and is explored with [SurrealDB Explorer](https://github.com/gyorgybalazsi/surrealdb-explorer). alt-canton is the next step: instead of copying a ledger into a graph, it keeps the ledger in one.

## What this gives

- **No gap between the contract language and the client language.** In Daml, a Java, TypeScript or Rust client gets the contract's types from a code generator, a second copy that is only as current as its last run. Here a client imports the contract's own crate, so a changed field breaks the client at compile time and no code generator exists. Rust serves both sides today. Since the host speaks the WebAssembly component model, a contract could in principle come from any language that targets it, though a client in that language would need its own equivalent of the Rust macros.
- **A ledger you read the way you think about it.** Each participant's store is its part of the event graph, so the questions people ask ("who created this contract?", "what consumed it?", "what can bob see?") are graph traversals, and a graph viewer shows the ledger as the model describes it.

## What remains open

The approach brings hard problems of its own. The largest is equivalence: once contracts can be written in several languages, how does anyone know that two implementations of the same contract logic behave the same? Daml gives one answer by having one language. A polyglot ledger needs another, and the Polyglot Canton white paper faces the same question.

That problem and others, such as upgrading a contract's code, are not solved here. They are left for further work.
