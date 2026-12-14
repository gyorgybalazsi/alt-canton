# alt-canton

alt-canton is an alternative implementation of the [Canton](https://docs.canton.network) ledger
model, written in Rust. It keeps each participant's ledger in [SurrealDB](https://surrealdb.com/)
as an explicit graph, runs smart contracts written in Rust as sandboxed WebAssembly components, and
runs participants and synchronizers as separate processes that talk over gRPC. A synchronizer can
order its messages itself or through alt-canton's own program on a Solana validator.

> **A proof of concept for studying the ledger model.** It is not audited and not meant for
> production, and it is not affiliated with or endorsed by Digital Asset, the company behind Canton
> and Daml.

## Who this book is for

- **Readers who know Canton** and want to see its ledger model built a second time, from the
  model's rules up. Start with [alt-canton and Canton](concepts/canton.md), which says what is the
  same, what we changed and what is missing.
- **Rust developers** who want to write a multi-party contract, or to see how a privacy-preserving
  ledger works inside. Start with [Getting started](guide/getting-started.md), then
  [Write your first contract](guide/first-contract.md).
- **Anyone curious about the ideas**: contracts in WebAssembly, and a ledger kept as a graph. Start
  with [Motivation](motivation.md).

## How the book is organized

| Part | What it gives you | Start with |
|---|---|---|
| **Guide** | Build the code, write and test a first contract, run the demos, and watch the ledger fill in | [Write your first contract](guide/first-contract.md) |
| **Concepts** | The ideas: how alt-canton relates to Canton, the ledger model, the graph store, contracts in WebAssembly | [alt-canton and Canton](concepts/canton.md) |
| **Architecture** | How the processes fit together, one transaction from command to commit, and the hashes that bind it | [Life of a transaction](architecture/transaction-lifecycle.md) |
| **Features** | One chapter per feature: the problem, how it works, how it compares with Canton, and its limits | the table below |
| **Theory** | Why the design holds: the event graph, local validation, parties, the Update monad, ledger time | [Why local validation is enough](theory/local-validation.md) |
| **Reference** | The contract language, every command-line flag, the glossary and a map of the code | [Command line](reference/command-line.md) |

## What it does

Everything below is built and tested, and the demos show most of it.

| Feature | What it does |
|---|---|
| [Ledger model](concepts/ledger-model.md) | Checks every transaction for consistency and authorization, and computes what each party may see |
| [Graph store](concepts/graph-store.md) | Keeps each participant's part of the ledger in SurrealDB as an explicit event graph |
| [Smart contracts](concepts/contracts.md) | Contracts written in Rust, compiled to WebAssembly components and run in a sandboxed Wasmtime host, with Daml-style [interfaces](pieces/interfaces.md) |
| [Participants and synchronizers](architecture/overview.md) | Canton's confirmation protocol between separate processes: participants submit and validate, a sequencer orders, a mediator turns confirmations into one verdict |
| [Several synchronizers](pieces/several-synchronizers.md) | One participant connected to several synchronizers at once, with a router that picks one for each transaction |
| [Reassignment](pieces/reassignment.md) | Moving a contract from one synchronizer to another |
| [Topology ledger](pieces/topology.md) | Membership, party hosting, party keys and package vetting (a participant's agreement to run a package), changed only by signed transactions that each synchronizer orders |
| [Party allocation](pieces/party-allocation.md) and [package upload](pieces/package-upload.md) | Adding parties and contract packages to a running participant |
| [Order-time conflicts](pieces/order-time-conflicts.md) | A double spend refused by the ordering layer, before anyone validates it |
| [Party keys](pieces/party-keys.md) | Signed requests, responses and verdicts, and external parties that sign for themselves with their own wallet |
| [Multi-host parties](pieces/multi-host-parties.md) | A party hosted by several participants, confirming when a threshold of them agree |
| [Solana ordering](pieces/solana-ordering.md) | A synchronizer whose message order lives on a Solana chain that every node reads for itself |
| [Read API](pieces/read-api.md) | Transactions, updates and active contracts, served in the shapes of Canton's Ledger API v2 |
| [ACS commitments](pieces/acs-commitments.md) | Participants that share contracts exchange signed digests of them each period, and report a mismatch |
| [Pruning](pieces/pruning.md) | Removing a participant's old history once ACS commitments show its peers agree |
| [Explicit disclosure](pieces/explicit-disclosure.md) | Using a contract the submitting party does not see, from a copy its stakeholder shared |
| [Authentication](pieces/authentication.md) | Optional TLS on the participant and synchronizer listeners, and JWT tokens with Canton's users and rights |
| [Upgrading](pieces/upgrading.md) | Versioned builds of a module, checked for compatibility under Canton's rules (partly built) |
| [Ledger time](theory/ledger-time.md) | A time contracts can read, chosen by the submitter and checked against the record time |

## Rules the project follows

- **Follow Canton where it has a precedent.** Each feature chapter's "Compared with Canton" section
  names what we adopted, what we changed and why, and the Canton revision we read.
- **Reimplement, never port.** Where logic derives from Canton, the code names the Canton file and
  symbol it was read from, and the date. Canton is Apache-2.0, as is this repository, and its
  `NOTICE` file credits Canton.
- **The ledger model, not a production network.** The transport is gRPC, plaintext on localhost by
  default, with optional TLS and tokens. There is no service discovery and no encryption of views.

## About this book

The book is the Markdown under
[`docs/book/src/`](https://github.com/gyorgybalazsi/alt-canton/tree/main/docs/book/src), built
with [mdBook](https://rust-lang.github.io/mdBook/) and published to GitHub Pages. A page changes in
the same pull request as the behaviour it describes, and CI checks every link. The links are plain
relative Markdown links, so the same folder also opens as an [Obsidian](https://obsidian.md/)
vault. The book uses Canton 3's word **synchronizer**; the code still says domain (`--domain`,
`DomainId`), the name Canton used before version 3, as the [glossary](reference/glossary.md) notes.
Preview the site with `just docs serve`. [Contributing](https://github.com/gyorgybalazsi/alt-canton/blob/main/CONTRIBUTING.md)
says how to report a bug or request a feature, and the reasoning behind each decision is in the
[design documents](https://github.com/gyorgybalazsi/alt-canton/tree/main/docs/design).
