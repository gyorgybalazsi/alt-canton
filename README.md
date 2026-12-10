# alt-canton

An alternative implementation of the [Canton](https://www.canton.network) ledger model, in **Rust**, with **SurrealDB** as a graph store and **Rust compiled to WebAssembly** as the smart-contract language.

> **Status: a work-in-progress proof of concept.** It is not audited and not meant for production. Its cryptography, networking and storage are written to study the ledger model, not to hold value. It is not affiliated with or endorsed by Digital Asset, the company behind Canton and Daml.

**Documentation.** [The alt-canton book](docs/book/src/SUMMARY.md) explains the ledger model, the architecture, each feature and the demos in more depth than this page. Preview it with `just docs serve` (needs `cargo install mdbook --version ^0.4`).

## Why this architecture

Canton is written in Scala on the JVM, stores a participant's ledger in relational tables, and runs contracts written in Daml. alt-canton keeps Canton's ledger model and changes those three choices. Each change has a reason:

### Rust instead of the JVM

- **A participant, the synchronizer and the contracts are native code.** There is no garbage collector to pause a node, no JVM to start and no JIT to warm up, and memory is freed when its owner goes out of scope rather than when a collector gets to it.
- **One language covers the node, the contracts, the client and the Solana ordering program.** A type defined once is used by all of them, with no serialization layer or code generator between them.
- **The compiler enforces what the JVM checks at run time.** Ownership rules out data races in the concurrent apply and confirmation pipelines, and a payload field of the wrong type fails to compile rather than failing on the ledger.

This repository has not been benchmarked against Canton, so it makes no claims about throughput numbers.

### A graph store that matches the event graph

The [Canton ledger model](https://docs.canton.network/overview/reference/ledger-model) describes a ledger as a graph:
- transactions are trees of actions;
- an exercise has consequences;
- a contract is created by one action and archived by at most one other;
- parties are linked to the actions they sign, observe or witness.

Canton itself keeps a participant's ledger in a relational database, PostgreSQL, so it has to flatten that graph into tables and rebuild it with joins. Here it is stored as it is drawn:

```text
transaction ─action→ created | exercised | fetched
exercised ─consequence→ created | exercised | fetched     (the transaction tree, in order)
exercised ─consumes→ created                             (archival: at most one, enforced by a unique index)
exercised | fetched ─target→ created
created ─signatory / observer→ party,   exercised ─acted / choice_observer→ party
```

The questions you ask of a ledger then become one-line graph queries:
- which contracts are active;
- what a transaction did, level by level;
- which party saw which event.

The demos print these queries, and [`docs/demo-surrealql.md`](docs/demo-surrealql.md) explains each one. Each participant stores only its own parties' projection of the ledger in a database of its own, as Canton's privacy model requires. No process holds the whole graph.

### Contracts in Rust instead of Daml

In Daml, contracts and the applications that use them are written in different languages. A Java, TypeScript or Rust client gets its types from a code generator that reads the compiled Daml package. Those generated types are a second copy of the contract's types, and that copy is only as current as the last time the generator ran.

Here a contract is a plain Rust crate. You write templates and choices against a small trait vocabulary (`Template`, `Choice`, `Ledger`) shaped like Daml's model layer. The client imports the **same crate**:

```rust
use altcanton_contract::create_args;
use token_lib::Token;                       // the contract's own type, not a generated copy

let create = create_args(
    &Token { issuer: "acme".into(), owner: "alice".into(), amount: 3 },
    |module, name, leaves| Command::Create { code_ref: CodeRef::new(module, name), args: leaves.into() },
);
```

Change a field, and every client that builds it stops compiling. The contract compiles to a WebAssembly component and runs sandboxed in Wasmtime. The host keeps control of every effect. The WIT boundary is language-neutral, but a contract may import nothing except the ledger interface (no WASI) and may not use floats, SIMD, threads or GC, so that every participant gets the same result and all its work stays inside the fuel meter. Contracts are therefore `no_std` Rust today: toolchains whose runtime imports WASI, such as those for JavaScript, Python or Go (TinyGo's WASI target), are refused, and languages such as C or Zig are untried. The [Polyglot Canton white paper](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf) argues for the same direction:

> If Canton were developed today, it would likely take advantage of Wasm from the outset, and trade off some safety for accessibility in its surface language.

[`docs/contract-language.md`](docs/contract-language.md) is the contract author's reference.

## What is built

- **Layer 1, the ledger model.**
  - The consistency, authorization and privacy-projection checks.
  - Commits to the graph store.
  - Contract ids derived from content.
- **Layer 2, contract execution.**
  - A Wasmtime host with an interpreter that runs a command through the contracts. Contracts are `no_std`, and the host links no WASI.
  - A load-time check that refuses any component that could be nondeterministic, and limits per transaction on fuel, memory and actions.
  - Package ids: every contract names the build of the code that created it.
  - The conformance check: a validator re-runs a view and compares the result with what was submitted.
  - Nested payload values, typed contract ids, and a choice body that knows its own contract id (Daml's `self`).
  - The first stages of smart contract upgrading: a build declares its version and must upgrade the builds of its module before it.
- **Layer 3, a distributed ledger.** Participants and a synchronizer run as separate processes over gRPC.
  - **Canton's confirmation protocol.** A transaction is split into views. Each participant receives only the views its parties may see. A mediator collects the confirmations and returns a verdict.
  - **Several synchronizers (domains).** A participant can connect to more than one, and contracts can be **reassigned** between them. A **router** picks the domain for each transaction, as Canton's does, and moves its inputs there first.
  - **A topology ledger per domain.** It records members, hosting relations, party keys, package vettings and domain parameters.
  - **Multi-host parties.** A party can be hosted on several participants, each with a permission, and confirms through a threshold of them.
  - **Party keys and external parties.** An external party signs its own transactions with a wallet.
  - **Order-time conflict detection.**
  - **Command deduplication.** A resent command cannot commit twice.
  - **Ledger time.** Each transaction carries a ledger time that contracts can read and the confirmers check against the record time.
  - **ACS commitments.** Participants periodically compare digests of the contracts they share and report a mismatch.
  - **A read API** in the shapes of Canton's Ledger API v2. A participant serves its parties' transactions and active contracts, and a submit-and-wait call returns its transaction with each exercise's result.
  - **Crypto agility, first stages.** Every key and signature names its scheme, a domain lists the signing schemes it accepts, the domain's topology key can rotate, and an external party can hold a key set with a threshold.
- **Pluggable ordering.** The synchronizer's sequencer can be the built-in gRPC service or an Anchor program on Solana.

## What's next

The [open issues](https://github.com/gyorgybalazsi/alt-canton/issues) are the backlog. The larger pieces on it:

- **Explicit disclosure** ([#316](https://github.com/gyorgybalazsi/alt-canton/issues/316)), as in Canton.
- **Runtime party allocation and package upload** ([#315](https://github.com/gyorgybalazsi/alt-canton/issues/315)), so a participant no longer needs them at startup.
- **Authentication and authorization** of the participant and admin APIs ([#317](https://github.com/gyorgybalazsi/alt-canton/issues/317)).
- **Interfaces** in the contract language, modelled on Daml's ([#264](https://github.com/gyorgybalazsi/alt-canton/issues/264)).
- **Pruning**, gated by ACS commitments ([#254](https://github.com/gyorgybalazsi/alt-canton/issues/254)).
- **The rest of smart contract upgrading** ([#332](https://github.com/gyorgybalazsi/alt-canton/issues/332)) and **of crypto agility** ([#306](https://github.com/gyorgybalazsi/alt-canton/issues/306)).
- **Event stream logs** for every node, as Canton writes them ([#363](https://github.com/gyorgybalazsi/alt-canton/issues/363)).

**Feature requests are welcome.** [Open an issue](https://github.com/gyorgybalazsi/alt-canton/issues/new) describing what you would like to see.

## Repository map

| Path | What it holds |
|---|---|
| `crates/altcanton-model` | The transaction tree, contract and party ids, topology |
| `crates/altcanton-validation` | Layer 1's checks, the view tree, hashes, signatures |
| `crates/altcanton-contract`, `-contract-macros` | The contract author's surface |
| `crates/altcanton-execution` | The Wasmtime host, the interpreter, the conformance check |
| `crates/altcanton-store`, `altcanton-view` | The SurrealDB store and a participant's apply pipeline |
| `crates/altcanton-sync`, `altcanton-participant` | The synchronizer and participant processes |
| `crates/altcanton-chain`, `solana-programs/` | The ordering interface and its Solana implementation |
| `crates/altcanton-bundle` | A package's source bundle and the pinned recipe that rebuilds it |
| `crates/altcanton-proto`, `altcanton-ledger`, `altcanton-testkit` | The protobuf wire, Layer 1's commit, test generators |
| `example-contracts/` | Example packages: `iou`, `counter`, `token`, `market`, `disclosure`, `ticket` |
| `docs/superpowers/specs/` | The design documents, one for each piece of work |

## Run the demos

You need the Rust toolchain that `rust-toolchain.toml` pins, which rustup installs by itself, Docker for the demos' SurrealDB, [just](https://github.com/casey/just) (`brew install just`) and [Nushell](https://www.nushell.sh) 0.117 or newer (`brew install nushell`): the tasks are a `justfile` whose longer recipes live in `scripts/tasks.nu`. `just` lists every task.

```sh
just demo-ledger-up       # Layer 1: commit a few transactions to the `ledger` database
just demo-contracts-up    # Layer 2: run commands through the WASM contracts
just demo-network-up      # Layer 3: alice's and bob's participants and a synchronizer
just demo-multidomain-up  # one participant, two synchronizers, reassignments between them
just demo-multihost-up    # one party on three participants, confirming at 2 of 3
just demo-tickets-up      # three ticket purchases, one participant per party
just demo-stop            # stop a demo and everything it started
```

Each `-up` task starts a fresh SurrealDB container first: `ws://localhost:8000`, namespace `altcanton`, databases `ledger`, `alice`, `bob`, `p1`, `p2` and `p3`. Each demo prints its queries when it finishes. To browse a database, open a SurrealQL shell:

```sh
docker exec -it altcanton-surreal /surreal sql --endpoint http://localhost:8000 \
  -u root -p root --ns altcanton --db alice --multi --pretty
```

### See the event graph

[SurrealDB Explorer](https://github.com/gyorgybalazsi/surrealdb-explorer) is a desktop app that draws a SurrealDB database as a graph. Its Canton view reads the tables and edges listed above: one column per transaction, the event tree indented under it, `consumes` and `target` arrows, archived contracts faded, and a filter for each party's projection.

`just demo-network-up` opens two explorer windows before the demo starts, one on alice's database and one on bob's, and each graph fills in as its participant applies transactions. Side by side, they show what a privacy-preserving ledger means in practice: the two databases hold different graphs, and neither holds the whole ledger. `just demo-multidomain-up` opens alice's, `just demo-multihost-up` opens `p1`'s, `p2`'s and `p3`'s, and `just demo-tickets-up` opens `bank`'s, `organizer`'s and `buyer`'s. `just explorer <database>` opens one by hand (`alice`, `bob`, `p1`, `p2`, `p3`, `bank`, `organizer`, `buyer`, or `ledger` for the Layer 1 and 2 demos), and `DEMO_EXPLORER=0` keeps the demos from opening any.

The first run installs the explorer's pinned release with `cargo install` into `.demo/`, which takes a few minutes. Each window's settings are written to `.demo/explorer/<database>/config.toml`, signing in as that database's own user, and `EXPLORER_PATH=<clone>` installs from a local clone instead.

`just demo-stop` stops the demo, the explorer windows and SurrealDB. Ctrl-C alone stops only the demo, since SurrealDB runs in a detached container. Add `solana` to the network or multi-domain task to order through a local `solana-test-validator`, which needs Agave 4.2.2; the multi-host demo runs on gRPC only. `just demo-stop` stops that too.

## Tests

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
```

The store tests start an in-memory `surreal` server of their own, so they need the [SurrealDB 4](https://github.com/surrealdb/surrealdb/releases) `surreal` program on `PATH` (or `SURREAL_BIN`), but no Docker. GitHub Actions runs these five groups on every pull request that changes code, and checks that the guest fixtures rebuild to the committed bytes. Two more groups need a Solana validator. [`CLAUDE.md`](CLAUDE.md) lists them, together with the rules this codebase is built under.

## Licence

Apache-2.0; see [`LICENSE`](LICENSE). Parts of this project reimplement logic from Canton, which is Apache-2.0 as well, and [`NOTICE`](NOTICE) credits it. The `surrealdb` crate this project depends on is under the Business Source License 1.1, which becomes Apache-2.0 on 2030-11-03.
