# Getting started

This page gets alt-canton built and running on your machine. It lists what to install, builds the
workspace once, and runs the smallest demo, which commits a few transactions to a Neo4j graph you
can browse. The multi-participant demos have a page of their own.

## Prerequisites

| Tool | Needed for |
|---|---|
| Rust 1.98.1 | Everything. The version is pinned in `rust-toolchain.toml`, and rustup installs it, with the `wasm32-wasip1` target, on first use |
| Docker | Every demo: each participant's ledger lives in a `neo4j:5` container |
| `cargo-component` | Only to rebuild the example contracts; compiled copies are committed |
| `solana-test-validator` 4.2.2 | Only for the demos that order transactions on Solana |

No system `protoc` is needed; the build brings its own.

## Build

```sh
git clone https://github.com/gyorgybalazsi/alt-canton
cd alt-canton
cargo build --workspace
```

Every task beyond a plain build runs through `cargo xtask`, from inside the repository. Run it with
no arguments to list the tasks; the ones you will use first are:

| Task | What it does |
|---|---|
| `cargo xtask demo-up` | Start one Neo4j and run the Layer 1 demo |
| `cargo xtask demo-layer2-up` | The same, with transactions produced by WASM contracts |
| `cargo xtask demo-layer3-up` | Two participants and a synchronizer, each participant with its own database |
| `cargo xtask demo-multidomain-up` | One participant connected to two synchronizers |
| `cargo xtask build-contracts` | Rebuild the six example contracts into WASM components |

## Your first ledger

The Layer 1 demo exercises the core ledger model on its own: it validates a short story of
transactions (a create, a non-consuming exercise with a consequence, a fetch, and an archive) and
commits each to the event graph.

```sh
cargo xtask demo-up      # starts Neo4j, waits for it, runs the demo
```

Open http://localhost:7474 and log in as `neo4j` / `password`. The demo prints Cypher to paste,
for example:

```text
MATCH p=()-->() RETURN p                                    // the event graph
MATCH (c:Created) WHERE NOT (c)<-[:CONSUMES]-() RETURN c     // active contracts
```

```text
 Transaction ──ACTION──▶ Exercised ──CONSEQUENCE──▶ Created
                            │
                          TARGET
                            ▼
                         Created ◀──CONSUMES── Exercised (a later archive)
```

Each transaction is a root node, its actions hang below it as a tree, and each exercise points at
the contract it acted on. The ledger is append-only, so running the demo again adds fresh
contracts beside the old ones. Remove the container when you are done:

```sh
cargo xtask neo4j-stop
```

To run against another Neo4j, set `NEO4J_URI`, `NEO4J_USER` and `NEO4J_PASSWORD`. Without xtask, the
same demo is `cargo run -p altcanton-ledger --example demo` against any Neo4j 5.

## Example contracts

Contracts are Rust crates compiled to WASM components. Six ship with the repository, already
compiled under `crates/altcanton-execution/tests/fixtures/`: `counter`, `iou`, `disclosure`,
`token`, `market`, and `probes` (adversarial guests for the tests). To rebuild them after editing
a contract:

```sh
cargo xtask build-contracts
```

The build is reproducible, so a rebuild of unchanged sources writes identical bytes. The Layer 2
and Layer 3 demos run this step themselves; if `git status` then shows modified `.wasm` files,
your toolchain or checkout path differs from the committed build, and
`git checkout -- crates/altcanton-execution/tests/fixtures/` restores them.

## Where to go next

- [Running the demos](../solana/demos.md): the Layer 3 demo with two participants and a
  synchronizer (over gRPC or Solana), and the multi-domain demo.
- [Watching a running network](observing.md): reading each node's events and each participant's
  ledger.
- [Ledger explorer](../tools/explorer.md): browse a participant's ledger as an interactive graph
  and exercise choices from the browser.

## Further reading

- [README.md](https://github.com/gyorgybalazsi/alt-canton/blob/main/README.md)
- [rust-toolchain.toml](https://github.com/gyorgybalazsi/alt-canton/blob/main/rust-toolchain.toml)
- [xtask/src/main.rs](https://github.com/gyorgybalazsi/alt-canton/blob/main/xtask/src/main.rs)
- [crates/altcanton-ledger/examples/demo.rs](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-ledger/examples/demo.rs)
