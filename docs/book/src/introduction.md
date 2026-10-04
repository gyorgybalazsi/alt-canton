# alt-canton

alt-canton is an alternative implementation of the [Canton](https://docs.digitalasset.com/) ledger model, written in Rust. It keeps the ledger in [Neo4j](https://neo4j.com/) as an explicit graph, runs smart contracts as sandboxed WebAssembly components, and runs participants and synchronizers as nodes that talk to each other over gRPC, each able to run as its own process. Ordering can also run on a Solana chain.

This book explains how it works and how to use it. It is built from the Markdown files in [`docs/book/`](https://github.com/gyorgybalazsi/alt-canton/tree/main/docs/book) of the repository, so it changes in the same pull requests as the code it describes.

## What is in it

The Canton ledger model describes a multi-party, privacy-aware distributed ledger: contracts, parties, transactions made of nested actions, and the rules about who must authorize an action and who may see it. alt-canton re-implements that model rather than porting Canton's code. Every place that derives logic from Canton names the Canton file and symbol it was read from.

The project was built in layers, and then in numbered pieces on top of them:

| Part | What it adds |
|---|---|
| Layer 1 | The ledger model itself (consistency, authorization, projection) and the Neo4j graph store |
| Layer 2 | Contracts written in Rust, compiled to WASM components, and run by a Wasmtime host |
| Layer 3 | Participant and synchronizer processes over gRPC, per-participant views, the submission service, and the confirmation protocol with a mediator |
| Solana ordering | The synchronizer's ordering moved onto a Solana program, behind the same `Orderer` trait |
| Piece 2a | A participant connected to several synchronizers (domains) at once |
| Piece 2c | Moving a contract from one domain to another (reassignment) |
| Piece 3 | A topology ledger: which members exist, which participant hosts which party, and which keys they use |
| Piece 4 | Conflict detection at order time, so a double spend is caught by the ordering layer |
| Piece 5 | Keys and signatures for parties, external parties with their own wallet, and signed verdicts |

All of these are merged and working. Piece 2b (vector clocks) was dropped by decision. The [ledger explorer](tools/explorer.md), an interactive graph view of a participant's store, is in review.

## How to read this book

- **To run something now**, start with [Getting started](guide/getting-started.md) and then [Running the demos](solana/demos.md).
- **To understand the ideas**, read [The Canton ledger model](concepts/ledger-model.md), then [The ledger as a graph](concepts/graph-store.md).
- **To see how the pieces fit**, read the [Architecture overview](architecture/overview.md) and [Life of a transaction](architecture/transaction-lifecycle.md).
- **To write a contract**, read [Smart contracts in WASM](concepts/contracts.md) and the [Contract language](reference/contract-language.md) reference.
- **To learn one feature**, each page under *Features* covers the problem, how it works, how to use it, how it compares with Canton, and its known limits.

The chapters describe the system as it is. The reasoning behind each decision, and the alternatives that were weighed, are in the written designs listed under [Design documents](reference/design-documents.md).

## Scope

alt-canton is a study of the ledger model, not a production system. Its gRPC transport is deliberately minimal: plaintext on localhost, with no TLS, authentication or service discovery. The repository is licensed Apache-2.0, and its `NOTICE` file credits Canton, which is Apache-2.0 too.
