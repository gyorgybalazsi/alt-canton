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

The second direction is the class of problems Palantir addresses with its [Ontology](https://www.palantir.com/docs/foundry/architecture-center/ontology-system), which it describes as designed "to represent the complex, interconnected decisions of an enterprise, not simply the data". It pairs the "nouns" (objects, properties and links) with "verbs" (actions), and integrates data, logic, action and security. The two models line up closely:

| Palantir Ontology | Canton ledger model |
|---|---|
| Object type | Template |
| Object, with its properties | Contract, with its arguments |
| Link between objects | A contract id held in another contract's arguments, and the edges of the event graph |
| Action: a typed, parameterized edit of one or more objects, applied as one transaction | Choice: a typed, parameterized operation that archives and creates contracts in one atomic transaction |
| Submission criteria on an action | The choice's controllers, and the checks in its body |
| Function backing an action | The choice body |
| Read-only function | A non-consuming choice, or a query over the ledger |
| Action log | The ledger itself: every transaction, its actors and its effects |
| Automation | Client-side automation: an application that watches the transaction stream and exercises choices |

**Functions** compare to two things in Canton. A function that only reads objects and computes from them is like a non-consuming choice, or a query a participant runs over its store. A function that backs an action holds the logic of the edit, which is exactly what a choice body is. The difference is where the logic sits by default: an action is usually declarative rules, with code added when needed, while a choice is always code.

**Actions** are the closest match. Palantir defines an action as "a single transaction that changes the properties of one or more objects, based on a user-defined logic", which describes a choice just as well. Both are named operations with typed parameters, and both are checked before they apply. Palantir also names "an LLM-driven function" among the kinds of logic behind an action, which is the first direction again.

**Automations** are the equivalent of client-side automation in Canton. An automation watches for a condition, such as an object entering a set or a schedule firing, and runs an action as its owner. A Canton client does the same: it reads its party's transaction stream, and when a condition holds it exercises a choice as that party. Neither lives inside the ledger, and in both the automation can do only what its owner is allowed to do. One of an automation's effects is running an AIP Logic function, Palantir's LLM-backed logic.

#### Where they differ

- **One owner, or many.** The Ontology serves one organization, on one platform, with permissions its administrators grant. Canton is built for parties that do not trust a common operator: each party's participant validates what it sees, and an edit needs the authority of every signatory.
- **Mutable or immutable.** An Ontology object is edited in place. A Canton contract never changes: a choice archives it and creates its successor, and the history is part of the ledger.
- **Freedom or determinism.** An Ontology function can call external systems and language models. A choice must give the same result wherever it runs.
- **Access control or data minimization.** The Ontology keeps all objects in one store and filters who may see them. In Canton a party's data exists only on the participants of the parties entitled to it.
- **View or record.** Ontology objects are mostly a model mapped onto datasets that other systems own. Canton contracts are the record itself.

The opportunity is the combination: ontology-style operational models shared across organizations, where no one owns the database and each organization sees only its part. alt-canton's graph store makes that combination concrete, because its ledger is already a graph of linked objects.
