# alt-canton

An alternative implementation of the [Canton](https://docs.canton.network) ledger model, in
**Rust**, with **SurrealDB** as a graph store and **Rust compiled to WebAssembly** as the
smart-contract language.

> **Status: a proof of concept for studying the ledger model.** It is not audited and not meant
> for production: its cryptography, networking and storage are written to study the model, not to
> hold value. It is not affiliated with or endorsed by Digital Asset, the company behind Canton and
> Daml.

**Documentation:** [the alt-canton book](https://gyorgybalazsi.github.io/alt-canton/) explains the
ledger model, the architecture, every feature and the demos. Its source is under
[`docs/book/src/`](docs/book/src/SUMMARY.md). If you know Canton, start with
[alt-canton and Canton](docs/book/src/concepts/canton.md).

## Quick start

You need the Rust toolchain that `rust-toolchain.toml` pins (rustup installs it), Docker,
[just](https://github.com/casey/just) and [Nushell](https://www.nushell.sh) 0.117 or newer.

```sh
git clone https://github.com/gyorgybalazsi/alt-canton && cd alt-canton
just demo-network-up    # two participants and a synchronizer, each participant with its own database
just demo-stop          # stop the demo, its SurrealDB container and its explorer windows
```

The demo opens a [SurrealDB Explorer](https://github.com/gyorgybalazsi/surrealdb-explorer) window
on each participant's database. Side by side they show what a privacy-preserving ledger means in
practice: the two databases hold different graphs, and neither holds the whole ledger.
[Running the demos](docs/book/src/guide/demos.md) walks through every demo, and
[Write your first contract](docs/book/src/guide/first-contract.md) is a twenty-minute tutorial
that needs nothing but Rust.

## Why this architecture

Canton is written in Scala on the JVM, stores a participant's ledger in relational tables, and runs
contracts written in Daml. alt-canton keeps Canton's ledger model and changes those three choices.

### Rust instead of the JVM

- **The nodes and the contracts are native code.** There is no garbage collector to pause a node
  and no JIT to warm up.
- **One language covers the nodes, the contracts, the clients and the Solana ordering program.** A
  type defined once is used by all of them, with no serialization layer or code generator between
  them.
- **The compiler checks what the JVM checks at run time.** Ownership rules out data races in the
  concurrent apply and confirmation pipelines, and a payload field of the wrong type fails to
  compile rather than failing on the ledger.

We have not benchmarked alt-canton against Canton, so we make no claims about throughput.

### A graph store that matches the event graph

The [Canton ledger model](https://docs.canton.network/overview/reference/ledger-model/structure)
describes a ledger as a graph: transactions are trees of actions, an exercise has consequences, a
contract is created by one action and archived by at most one other, and parties are linked to the
actions they sign, observe or witness. Canton keeps a participant's ledger in PostgreSQL, so it
flattens that graph into tables and rebuilds it with joins. alt-canton stores it as it is drawn:

```text
transaction ─action→ created | exercised | fetched
exercised ─consequence→ created | exercised | fetched     (the transaction tree, in order)
exercised ─consumes→ created                             (archival: at most one, enforced by a unique index)
exercised | fetched ─target→ created
created ─signatory / observer→ party,   exercised ─acted / choice_observer→ party
```

The questions you ask of a ledger then become graph queries: which contracts are active, what a
transaction did level by level, which party saw which event.
[`docs/demo-surrealql.md`](docs/demo-surrealql.md) explains the queries the demos print. Each
participant stores only its own parties' projection of the ledger, in a database of its own, as
Canton's privacy model requires.

### Contracts in Rust instead of Daml

In Daml, contracts and the applications that use them are written in different languages. A Java,
TypeScript or Rust client gets its types from a code generator that reads the compiled Daml
package, a second copy of the contract's types that is only as current as the generator's last run.

Here a contract is a plain Rust crate. You write templates and choices with macros shaped like
Daml's (`#[template]`, `#[choice]`), and a client imports the **same crate**:

```rust
use altcanton_contract::create_args;
use token_lib::Token;                       // the contract's own type, not a generated copy

let create = create_args(
    &Token { issuer: "acme".into(), owner: "alice".into(), amount: 3 },
    |module, name, leaves| Command::Create { code_ref: CodeRef::new(module, name), args: leaves.into() },
);
```

Change a field, and every client that builds it stops compiling. The contract compiles to a
WebAssembly component that runs sandboxed in Wasmtime. A component may import nothing but the
ledger interface (no WASI) and may not use floats, SIMD, threads or garbage collection, so every
participant gets the same result and all its work stays inside the fuel meter. Contracts are
therefore `no_std` Rust today. Digital Asset's
[Polyglot Canton white paper](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf)
argues for the same direction:

> If Canton were developed today, it would likely take advantage of Wasm from the outset, and trade
> off some safety for accessibility in its surface language.

[The contract language reference](docs/contract-language.md) is the contract author's guide.

## What is built

- **The ledger model.** Consistency, authorization and privacy projection; contract ids that
  authenticate their contents; commits to the graph store.
- **Contract execution.** A Wasmtime host that refuses any component that could be
  nondeterministic, with limits per transaction on fuel, memory and actions. Nested payload values,
  typed contract ids, Daml-style interfaces, and a ledger time contracts can read. Package ids name
  the exact build of the code, and a source bundle rebuilds to the same bytes.
- **Canton's confirmation protocol** between separate processes over gRPC: a transaction is split
  into views, each participant receives only the views its parties may see and re-runs the
  contracts, and a mediator turns the confirmations into one verdict.
- **Several synchronizers**, with a router that picks one per transaction and reassignment of
  contracts between them.
- **A topology ledger per synchronizer**: members, multi-host parties with thresholds, party keys,
  package vetting and synchronizer parameters.
- **External parties** that sign their own transactions with a wallet, and crypto agility: every
  key names its scheme, Ed25519 or ML-DSA-65 (post-quantum).
- **The participant's Ledger API, in Canton's shapes**: command submission with deduplication,
  transactions and active contracts at any offset, explicit disclosure, runtime party allocation
  and package upload, users and rights with JWT tokens, TLS, and pruning gated by ACS commitments.
- **Pluggable ordering**: the built-in gRPC sequencer or an Anchor program on Solana, with
  double spends refused at order time.
- **Operations**: each node writes a JSON event log in Canton's layout, a file plus warnings on stderr, rolled daily with Canton's rolling values.

[alt-canton and Canton](docs/book/src/concepts/canton.md) lists what is the same as in Canton,
what we changed, and what is missing.

## What's next

The [open issues](https://github.com/gyorgybalazsi/alt-canton/issues) are the backlog. The larger
open pieces:

- **The rest of smart contract upgrading** ([#332](https://github.com/gyorgybalazsi/alt-canton/issues/332)):
  requests that name the build each module runs.
- **The rest of crypto agility** ([#306](https://github.com/gyorgybalazsi/alt-canton/issues/306)).
- **Member authentication** at the synchronizer, as Canton's
  ([#387](https://github.com/gyorgybalazsi/alt-canton/issues/387)).
- **Onboarding a participant from a topology snapshot**
  ([#331](https://github.com/gyorgybalazsi/alt-canton/issues/331)).

**Feature requests are welcome.** [Open an issue](https://github.com/gyorgybalazsi/alt-canton/issues/new)
describing what you would like to see.

## Repository map

| Path | What it holds |
|---|---|
| `crates/altcanton-model` | The transaction tree, contract and party ids, values, topology, keys |
| `crates/altcanton-validation` | The ledger model's checks, the view tree, hashes, signatures, ACS commitments |
| `crates/altcanton-contract`, `-contract-macros` | The contract author's API |
| `crates/altcanton-execution` | The Wasmtime host, the interpreter, the conformance check |
| `crates/altcanton-store`, `altcanton-view` | The SurrealDB store and a participant's apply pipeline |
| `crates/altcanton-sync`, `altcanton-participant` | The synchronizer and participant processes, their admin tools and the demos |
| `crates/altcanton-auth` | TLS, JWT verification, users and rights |
| `crates/altcanton-chain`, `solana-programs/` | The ordering interface and its Solana implementation |
| `crates/altcanton-bundle` | A package's source bundle and the pinned recipe that rebuilds it |
| `crates/altcanton-proto`, `altcanton-ledger`, `altcanton-testkit` | The protobuf wire, the single-store commit, test generators |
| `example-contracts/` | Example packages: `iou`, `counter`, `token`, `market`, `disclosure`, `ticket`, `asset` |
| `docs/book/` | The alt-canton book |
| `docs/design/`, `docs/superpowers/specs/` | The design documents, one for each piece of work |

The [code map](docs/book/src/architecture/crates.md) goes into more detail.

## Run the demos

```sh
just demo-ledger-up       # the ledger model alone: commit a few transactions to one database
just demo-contracts-up    # the same, with transactions produced by WebAssembly contracts
just demo-network-up      # alice's and bob's participants and a synchronizer
just demo-multidomain-up  # one participant, two synchronizers, reassignments between them
just demo-multihost-up    # one party on three participants, confirming at 2 of 3
just demo-tickets-up      # four ticket purchases, one participant per party (add `auth` for TLS and tokens)
just demo-stop            # stop a demo and everything it started
```

Each `-up` task starts a fresh SurrealDB container at `ws://localhost:8000`, namespace
`altcanton`, and prints its queries when it finishes. Add `solana` to the network or multi-synchronizer
task to order through a local `solana-test-validator` (Agave 4.2.2). `just` lists every task.

## Tests

The suite runs in seven groups, five of which GitHub Actions runs on every pull request that
changes code. [`CLAUDE.md`](CLAUDE.md) lists them and explains the split. The store tests start an
in-memory server of their own, so they need the SurrealDB 4 `surreal` program on `PATH` (or at
`SURREAL_BIN`) but no Docker. The two Solana groups need a validator.

## Bug reports and feature requests

Bug reports and feature requests are welcome as [issues](https://github.com/gyorgybalazsi/alt-canton/issues);
we do not accept outside pull requests. [CONTRIBUTING.md](CONTRIBUTING.md) says what a good report
holds and how the documentation is written.

## Licence

Apache-2.0; see [`LICENSE`](LICENSE). Parts of this project reimplement logic from Canton, which is
Apache-2.0 as well, and [`NOTICE`](NOTICE) credits it. The `surrealdb` crate this project depends
on is under the Business Source License 1.1, which becomes Apache-2.0 on 2030-11-03.
