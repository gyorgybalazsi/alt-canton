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

## Future use cases: AI decisions and ontologies

Canton is used today mostly for financial workflows: assets, settlement and the obligations between institutions. The same ledger model fits a wider class of problems, and two directions look especially promising. Neither is built here yet.

### Choices decided by an LLM

A choice can be exercised on the strength of a language model's decision: approve this claim, pick this supplier, flag this payment. The ledger model sets one hard rule for this. Every participant that hosts an informee re-runs the choice and must reach the same result, so a choice body cannot call a model, whose answer may differ from run to run. The decision therefore happens outside the ledger, before submission, and enters the choice as an argument:

1. An agent acting for a party calls the model and gets its answer.
2. The party submits the choice with that answer as an argument, and can record evidence beside it, such as the model's name and hashes of the prompt and the output.
3. The choice body checks the answer against the rules the contract states, such as bounds, allowed values and required signatories, and every participant re-runs that check deterministically.

The ledger model then works as the guardrail an AI agent needs. An agent can exercise only the choices its party controls, every effect needs the authority of the contract's signatories, and every decision stays in the event graph, linked to the contracts it used and the ones it created.

### Ontology use cases

The second direction is the class of problems Palantir addresses with its [Ontology](https://www.palantir.com/docs/foundry/architecture-center/ontology-system). Palantir puts the idea this way:

> The data objects, or "nouns", however, must be complemented by "verbs" in order to model decisions; semantics must be paired with kinetics. The Ontology is designed to model the full range of actions, from simple transactions to complex multi-step updates that must be written back to operational and edge systems in real time.

Canton was built on the same pairing. Its nouns are contracts and their payloads; its verbs are choices, the only way a contract changes. This holds for Canton and for alt-canton alike. Palantir's actions are the verbs most directly: each is one transaction over one or more objects, as a choice is. Its functions supply the logic behind actions, as a choice body does, and its automations act on conditions from outside, as a Canton client does when it exercises choices for its party.

The difference is who the model serves. The Ontology is one organization's model, on one platform: its objects are edited in place, and access is filtered in a shared store. Canton is a model several organizations share without a common operator: contracts never change but are replaced, every edit needs the authority of the parties involved, and each party holds only its own part. The opportunity is to bring ontology-style operational models to that setting, and alt-canton's graph store fits it naturally, because its ledger is already a graph of linked objects.
