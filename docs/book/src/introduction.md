# alt-canton

alt-canton is an alternative implementation of the [Canton](https://docs.digitalasset.com/) ledger model, written in Rust. It keeps each participant's ledger in [SurrealDB](https://surrealdb.com/) as an explicit graph, runs smart contracts written in Rust as sandboxed WebAssembly components, and runs participants and synchronizers as separate processes that talk over gRPC. A domain can also be ordered by a program on a local Solana validator.

> **A work-in-progress proof of concept.** It is not audited and not meant for production, and it is not affiliated with or endorsed by Digital Asset.

## What is built

The project was built in three layers, then in numbered pieces on top of them. All of it is merged and runs.

| Part | What it adds |
|---|---|
| Layer 1 | The ledger model: consistency, authorization and privacy projection, and the graph store |
| Layer 2 | Contracts in Rust, compiled to WASM components and run by a Wasmtime host |
| Layer 3 | Participant and synchronizer processes, per-participant views, a submission service, and Canton's confirmation protocol with a mediator |
| [Several synchronizers](pieces/several-synchronizers.md) | One participant reading several domains at once |
| [Reassignment](pieces/reassignment.md) | Moving a contract from one domain to another |
| [Topology ledger](pieces/topology.md) | Members, hostings and party keys as signed transactions each domain orders |
| [Order-time conflicts](pieces/order-time-conflicts.md) | A double spend refused by the ordering layer, before validation |
| [Party keys](pieces/party-keys.md) | Signed requests, responses and verdicts, and external parties with their own wallet |
| [Solana ordering](pieces/solana-ordering.md) | A domain whose order lives on a chain every node reads for itself |

## How to read it

- **To run something now**, read [Getting started](guide/getting-started.md), then [Running the demos](guide/demos.md).
- **To understand the ideas**, read [The Canton ledger model](concepts/ledger-model.md) and [The ledger as a graph](concepts/graph-store.md).
- **To see how the parts fit**, read the [Overview](architecture/overview.md) and [Life of a transaction](architecture/transaction-lifecycle.md).
- **To write a contract**, read [Smart contracts in WASM](concepts/contracts.md) and the [Contract language](reference/contract-language.md).

Each feature page says what problem the feature solves, how it works, how it compares with Canton, and what it leaves out. The reasoning behind each decision is in the written designs under [`docs/superpowers/specs/`](https://github.com/gyorgybalazsi/alt-canton/tree/main/docs/superpowers/specs), one per piece of work.

## Rules the project follows

- **Reimplement, never port.** Where logic derives from Canton, the code names the Canton file and symbol it was read from, and the date. Canton is Apache-2.0, as is this repository, and its `NOTICE` file credits Canton.
- **The ledger model, not a production network.** The gRPC transport is plaintext on localhost, with no TLS, authentication or service discovery.

## About this book

The book is the Markdown under [`docs/book/src/`](https://github.com/gyorgybalazsi/alt-canton/tree/main/docs/book/src), built with [mdBook](https://rust-lang.github.io/mdBook/) and published to GitHub Pages. Its links are plain relative Markdown links, so the same folder also opens as an [Obsidian](https://obsidian.md/) vault, with backlinks and a graph view. Preview the site with `cargo xtask docs serve`. A page changes in the same pull request as the behaviour it describes.
