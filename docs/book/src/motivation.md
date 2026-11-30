# Motivation

## Contracts in WebAssembly

The first inspiration came from Digital Asset's [Polyglot Canton white paper](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf) (February 2025), which says: "If Canton were developed today, it would likely take advantage of Wasm from the outset, and trade off some safety for accessibility in its surface language." That suggested a question: what would Daml-style contracts look like if WebAssembly were their only runtime?

alt-canton answers it with contracts written in Rust. Rust macros (`#[template]`, `#[choice]`, `#[derive(Payload)]`) give a template the shape of a Daml template, with signatories, observers and choices, and the crate compiles to a WebAssembly component that a Wasmtime host runs in a sandbox. Rust is not the only possible choice: the host sees only a component's interface, so in principle any language that compiles to a WebAssembly component could implement contracts. Rust's macro system makes it an especially good fit, though, and alt-canton does not explore the alternatives.

Beyond the shared idea of WebAssembly as the contract runtime, alt-canton takes a different route from the one the white paper suggests. The paper keeps Canton and Daml, and adds a Wasm interpreter (Chicory, on the JVM) beside Daml's, so Rust contracts can live next to Daml ones and call them. alt-canton re-implements the ledger model itself in Rust, so WebAssembly is the only contract runtime and there is no Daml at all. The paper's aim is many languages side by side on one Canton; alt-canton gives that up for a single runtime, and is polyglot only in principle.

Two things the paper leaves for later are already here. The paper writes its contracts' data conversions and host-facing functions by hand and names code generation as the fix; in alt-canton the macros generate them from the template. The paper calls for a common interface description shared by every contract language; alt-canton's is a WIT file, the WebAssembly component model's own interface language.

## The ledger as a graph

The second came from the data itself. A Canton ledger is an event graph: transactions hold trees of create, exercise and fetch events, and edges link each contract to the event that created it, the events that used it and the one that archived it. The natural place to keep a graph is a graph database. That idea came first in the author's earlier project, [canton-event-graph-syncer](https://github.com/gyorgybalazsi/canton-event-graph-syncer), which streams a real Canton ledger into SurrealDB and is explored with [SurrealDB Explorer](https://github.com/gyorgybalazsi/surrealdb-explorer). alt-canton is the next step: instead of copying a ledger into a graph, it keeps the ledger in one.

## What this gives

- **No gap between the contract language and the client language.** In Daml, a Java, TypeScript or Rust client gets the contract's types from a code generator, a second copy that is only as current as its last run. Here a client imports the contract's own crate, so a changed field breaks the client at compile time and no code generator exists. The same would hold for any other language used on both sides, given its own equivalent of the Rust macros.
- **A ledger you read the way you think about it.** Each participant's store is its part of the event graph, so the questions people ask ("who created this contract?", "what consumed it?", "what can bob see?") are graph traversals, and a graph viewer shows the ledger as the model describes it.

## What remains open

The approach brings hard problems of its own. The largest is equivalence: once contracts can be written in several languages, how does anyone know that two implementations of the same contract logic behave the same? Daml sidesteps the question by having one language, and one compiler whose deterministic output lets anyone check a package id against its sources. The white paper does not raise it. It gives a Wasm package the hash of its module's bytes as its id, as Daml does, but a hash names one build of one implementation. It says nothing about whether a Rust template and an AssemblyScript template do the same thing, and its proposed interface description would make their signatures match, not their behaviour.

That problem and others, such as upgrading a contract's code, are not solved here either. They are left for further work.
