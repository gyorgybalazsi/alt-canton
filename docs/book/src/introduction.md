# alt-canton

alt-canton is an alternative implementation of the [Canton](https://www.canton.network) ledger model, written in Rust. It keeps each participant's ledger in [SurrealDB](https://surrealdb.com/) as an explicit graph, runs smart contracts written in Rust as sandboxed WebAssembly components, and runs participants and synchronizers as separate processes that talk over gRPC. A domain can also be ordered by alt-canton's own program on a local Solana validator.

> **A work-in-progress proof of concept.** It is not audited and not meant for production, and it is not affiliated with or endorsed by Digital Asset.

## What it does

Everything below is implemented and runs in the demos.

| Component | What it does |
|---|---|
| [Ledger model](concepts/ledger-model.md) | Checks every transaction for consistency and authorization, and computes what each party may see |
| [Graph store](concepts/graph-store.md) | Keeps each participant's part of the ledger in SurrealDB as an explicit event graph |
| [Smart contracts](concepts/contracts.md) | Contracts written in Rust, compiled to WebAssembly components and run in a sandboxed Wasmtime host |
| [Participants and synchronizers](architecture/overview.md) | Separate processes over gRPC: participants submit and validate, a synchronizer orders messages, and a mediator turns confirmations into one verdict |
| [Several synchronizers](pieces/several-synchronizers.md) | One participant connected to several domains at once, with a router that moves a transaction's inputs to the domain it picks |
| [Reassignment](pieces/reassignment.md) | Moving a contract from one domain to another |
| [Topology ledger](pieces/topology.md) | Membership, party hosting, party keys and the contract builds each participant runs, changed only by signed transactions each domain orders |
| [Order-time conflicts](pieces/order-time-conflicts.md) | A double spend refused by the ordering layer, before anyone validates it |
| [Party keys](pieces/party-keys.md) | Signed requests, responses and verdicts, and external parties that sign for themselves with their own wallet |
| [Multi-host parties](pieces/multi-host-parties.md) | A party hosted by several participants, confirming when a threshold of them agree |
| [Solana ordering](pieces/solana-ordering.md) | A domain whose message order lives on a Solana chain that every node reads for itself |

## How to read it

- **To run something now**, read [Getting started](guide/getting-started.md), then [Running the demos](guide/demos.md).
- **To understand the ideas**, read [The Canton ledger model](concepts/ledger-model.md) and [The ledger as a graph](concepts/graph-store.md).
- **To see how the parts fit**, read the [Overview](architecture/overview.md) and [Life of a transaction](architecture/transaction-lifecycle.md).
- **To write a contract**, read [Smart contracts in WASM](concepts/contracts.md) and the [Contract language](reference/contract-language.md).

Each feature page says what problem the feature solves, how it works, how it compares with Canton, and what it leaves out. The reasoning behind each decision is in the written designs under [`docs/superpowers/specs/`](https://github.com/gyorgybalazsi/alt-canton/tree/main/docs/superpowers/specs), one per piece of work.

## Rules the project follows

- **Reimplement, never port.** Where logic derives from Canton, the code names the Canton file and symbol it was read from, and the date. Canton is Apache-2.0, as is this repository, and its `NOTICE` file credits Canton.
- **The ledger model, not a production network.** The gRPC transport is plaintext on localhost by default. TLS is optional, and tokens, users and rights are being added (issue [#317](https://github.com/gyorgybalazsi/alt-canton/issues/317)); there is no service discovery.

## About this book

The book is the Markdown under [`docs/book/src/`](https://github.com/gyorgybalazsi/alt-canton/tree/main/docs/book/src), built with [mdBook](https://rust-lang.github.io/mdBook/) and published to GitHub Pages. Its links are plain relative Markdown links, so the same folder also opens as an [Obsidian](https://obsidian.md/) vault, with backlinks and a graph view. Preview the site with `just docs serve`. A page changes in the same pull request as the behaviour it describes.
