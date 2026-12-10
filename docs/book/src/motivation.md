# Motivation

We built alt-canton from two ideas: writing Daml-style contracts for WebAssembly, and keeping the ledger in a graph database. This chapter explains where each idea came from, what the two give together, what they leave open, and where they could lead.

> The source code is on GitHub: [github.com/gyorgybalazsi/alt-canton](https://github.com/gyorgybalazsi/alt-canton).

## Contracts in WebAssembly

The starting point is a sentence in Digital Asset's [Canton Network white paper](https://www.canton.network/hubfs/Canton/Canton%20Network%20-%20White%20Paper.pdf) (updated January 2024):

> Canton implements Daml's ledger model as described above. Canton currently supports the Daml language, though it can support any language with a similar hierarchical sub-transaction privacy model.

The earlier [Canton white paper](https://www.digitalasset.com/hubfs/Canton/canton-whitepaper.pdf) makes the same allowance:

> The code, written in Daml – though Canton can support any other language with the same transaction model – precisely describes the allowed interactions between the different parties of a business workflow.

It also names what any other language must keep:

> The secret sauce of Canton are Daml, Canton's smart contract programming language, and the hierarchical transactions that Daml produces. Canton can in general be used with any deterministic language that produces transactions of the same form.

The ledger model, not Daml, is the core; the contract language is replaceable. A concrete direction for replacing it came from Digital Asset's [Polyglot Canton white paper](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf) (February 2025), which says: "If Canton were developed today, it would likely take advantage of Wasm from the outset, and trade off some safety for accessibility in its surface language." That suggested a question: what would Daml-style contracts look like if WebAssembly were their only runtime?

We answer it with contracts written in Rust. Rust macros (`#[template]`, `#[choice]`, `#[derive(Payload)]`) give a template the shape of a Daml template, with signatories, observers and choices, and the crate compiles to a WebAssembly component that a Wasmtime host runs in a sandbox. Rust's macro system makes it an especially good fit, and it is the only contract language today.

Not every language that compiles to WebAssembly could take its place. A contract component may import nothing but the ledger interface, `alt:contract/ledger`, and may not use floats, SIMD (vector instructions), threads or garbage-collected (GC) WebAssembly; every participant checks a component for this when it loads it and refuses one that breaks a rule. There are two reasons. The first is determinism: every participant re-runs a contract and must get the same transaction, so a contract may have no hidden inputs, such as a clock, randomness, the environment, files or the network, and those reach a WebAssembly program only through host imports such as WASI (the WebAssembly System Interface, the standard imports a runtime offers a program). Floats and SIMD go too: some of their results, such as the bits of a NaN or relaxed SIMD's per-platform answers, may differ between machines, and Daml has no floating-point type either. The second is metering: all of a contract's work must run inside the host's fuel meter (its count of the work a contract may do), and threads, async waits and GC collections run outside it. So a contract is written in a language whose output imports nothing but the ledger interface, which means any runtime it carries lives in its own linear memory, as the heap that `altcanton-contract` supplies does. Today that is `no_std` Rust (Rust without its standard library). That rules out toolchains whose runtime imports WASI, such as JavaScript and TypeScript (ComponentizeJS), Python (componentize-py) and Go (TinyGo's WASI target), and toolchains that rely on GC WebAssembly, such as Kotlin/Wasm and Dart. Languages such as C, Zig or AssemblyScript (with its default host imports removed) could work in principle, if their output also avoids floats, but we have not tried one.

Beyond the shared idea of WebAssembly as the contract runtime, we take a different route from the one the white paper suggests. The paper keeps Canton and Daml, and adds a Wasm interpreter (Chicory, on the JVM) beside Daml's, so Rust contracts can live next to Daml ones and call them. We re-implement the ledger model itself in Rust, so WebAssembly is the only contract runtime and there is no Daml at all. The paper's aim is many languages side by side on one Canton; we give that up for a single runtime, so alt-canton is polyglot only in principle, and only among languages that meet the rules above.

Two things the paper leaves for later are already here. The paper writes its contracts' data conversions and host-facing functions by hand and names code generation as the fix; in alt-canton the macros generate them from the template. The paper calls for a common interface description shared by every contract language; alt-canton's is a WIT file, the WebAssembly component model's own interface language.

## The ledger as a graph

The second came from the data itself. A Canton ledger is an event graph: transactions hold trees of create, exercise and fetch events, and edges link each contract to the event that created it, the events that used it and the one that archived it. The natural place to keep a graph is a graph database. The idea came first in our earlier project, [canton-event-graph-syncer](https://github.com/gyorgybalazsi/canton-event-graph-syncer), which streams a real Canton ledger into SurrealDB and is explored with [SurrealDB Explorer](https://github.com/gyorgybalazsi/surrealdb-explorer). alt-canton is the next step: instead of copying a ledger into a graph, it keeps the ledger in one.

## What this gives

- **No gap between the contract language and the client language.** In Daml, a Java, TypeScript or Rust client gets the contract's types from a code generator, a second copy that is only as current as its last run. Here a Rust client imports the contract's own crate, so a changed field breaks the client at compile time and no code generator exists. That benefit is Rust's alone, because contracts are `no_std` Rust today; another contract language would get it only with its own equivalent of the Rust macros. A client in any other language uses the gRPC API and the [read API](pieces/read-api.md), building values by field name, so it keeps a second copy of the contract's types and is no worse off than with Daml, where it needs a code generator; alt-canton has no generator yet.
- **A ledger you read the way you think about it.** Each participant's store is its part of the event graph, so the questions people ask ("who created this contract?", "what consumed it?", "what can bob see?") are graph traversals, and a graph viewer shows the ledger as the model describes it.

## What remains open

The approach brings hard problems of its own. The largest is equivalence: if contracts could be written in several languages, as the white paper intends, how would anyone know that two implementations of the same contract logic behave the same? Daml sidesteps the question by having one language, and one compiler whose deterministic output lets anyone check a package id against its sources. The white paper does not raise it. It gives a Wasm package the hash of its module's bytes as its id, as Daml does, but a hash names one build of one implementation. It says nothing about whether a Rust template and an AssemblyScript template do the same thing, and its proposed interface description would make their signatures match, not their behaviour.

alt-canton now gives its own builds the check Daml's compiler gives: a package id is the SHA-256 of a component's bytes, a source bundle rebuilds to exactly those bytes, and every vetting of a package names its source bundle. That ties a build to its source. It still says nothing about whether two implementations behave the same.

We have not solved that problem, or others such as upgrading a contract's code, either. We leave them for further work.

## Future use cases: AI decisions and ontologies

Canton is used today mostly for financial workflows: assets, settlement and the obligations between institutions. The same ledger model fits a wider class of problems, and two directions look especially promising. We have built neither yet.

### Choices decided by an LLM

Canton can already act on a language model's decision, but only from outside the ledger: a client calls the model and submits a choice with the answer as an argument. The ledger then trusts that one party's word for what the model said. The new idea is to make the model's decision part of validation itself, so that it stands only if every confirming party's own model agrees.

The obstacle is determinism. Every participant that hosts an informee re-runs a choice and must reach the same result, and a model can answer differently from run to run. The way around it is to split the exact part from the judgement:

1. **The answer is recorded once.** The submitter calls the model and puts its answer into the transaction. Re-running the choice uses that recorded answer, so the contracts it creates, and the hashes over them, stay identical everywhere.
2. **Each confirmer judges it.** Every confirming participant calls the same model, which the contract pins together with the prompt. It approves only if its own answer is equivalent to the recorded one under a rule the template declares, such as the same label, a number within a tolerance or a similarity threshold, instead of byte equality.
3. **The vote decides.** The mediator combines the votes as for any other check. A decision that confirmers' models do not reproduce is rejected, atomically and with a reason.

Canton's confirmation protocol, which alt-canton follows, already has the shape this needs: per-view votes combined by a mediator. What neither system has today is a check that accepts "equivalent" instead of "identical". The open problems are real: equivalence is easy for labels and numbers but hard for free text; a model must be pinned by its weights, and even then may differ across hardware; every confirmer pays for inference; and the prompt's data reaches whoever runs the model.

### Ontology use cases

The second direction is the class of problems Palantir addresses with its [Ontology](https://www.palantir.com/docs/foundry/architecture-center/ontology-system). Palantir puts the idea this way:

> The data objects, or "nouns", […] must be complemented by "verbs" in order to model decisions; semantics must be paired with kinetics. The Ontology is designed to model the full range of actions, from simple transactions to complex multi-step updates that must be written back to operational and edge systems in real time.

Canton was built on the same pairing, and we keep it:

- **Nouns** are contracts and their payloads.
- **Verbs** are choices, the only way a contract changes.

Palantir's other building blocks map onto these:

- **Actions** are the verbs most directly: each is one transaction over one or more objects, as a choice is.
- **Functions** supply the logic behind an action, as a choice body does.
- **Automations** act on conditions from outside, as a Canton client does when it exercises choices for its party.

What Canton adds is a second dimension: several organizations. The model stays the same, nouns and verbs, but it no longer has to belong to one of them:

- **The Ontology** is one organization's model on one platform. Its objects are edited in place, and access is filtered in a shared store.
- **Canton** extends that model across organizations with no common operator. Contracts are replaced, never edited, every change needs the authority of the parties involved, and each party holds only its own part.

The opportunity is to bring ontology-style operational models to that multi-party setting. alt-canton's graph store fits it naturally, because its ledger is already a graph of linked objects.
