# Getting started

This page builds alt-canton and runs the smallest demo, which commits a few transactions to a SurrealDB graph you can query. The multi-participant demos are on [Running the demos](demos.md).

## Prerequisites

| Tool | Needed for |
|---|---|
| Rust 1.100.0 | Everything. `rust-toolchain.toml` pins it with the `wasm32-wasip3` target, and rustup installs both on first use |
| Docker | The demos, which run one `surrealdb/surrealdb:v4` container |
| The `surreal` program (SurrealDB 4) | Only the store tests, which start an in-memory server per test; on `PATH` or at `SURREAL_BIN` |
| `solana-test-validator` 4.2.2 | Only the demos and tests that order on Solana |

No system `protoc` is needed; the build brings its own.

## Build

```sh
git clone https://github.com/gyorgybalazsi/alt-canton
cd alt-canton
cargo build --workspace
```

Every other task runs through `cargo xtask` from inside the repository. Run it with no arguments to list them all. The ones to start with:

| Task | What it does |
|---|---|
| `cargo xtask demo-up` | Start SurrealDB and run the Layer 1 demo |
| `cargo xtask demo-layer2-up` | The same, with transactions produced by WASM contracts |
| `cargo xtask demo-layer3-up` | Two participants and a synchronizer, each participant with its own database |
| `cargo xtask demo-multidomain-up` | One participant on two synchronizers, with a reassignment |
| `cargo xtask build-contracts` | Rebuild the example contracts into WASM components |
| `cargo xtask surreal-stop` | Stop the demos' SurrealDB, and its data with it |

## Your first ledger

The Layer 1 demo checks a short story of transactions against the ledger model (a create, an exercise with a consequence, a fetch and an archive) and commits each to the graph:

```sh
cargo xtask demo-up
```

It starts a SurrealDB container at `ws://localhost:8000`, namespace `altcanton`, and writes to the database `ledger`. Open a SurrealQL shell on it:

```sh
docker exec -it altcanton-surreal /surreal sql --endpoint http://localhost:8000 \
  -u root -p root --ns altcanton --db ledger --multi --pretty
```

and ask for the active contracts:

```sql
SELECT contract_id, template_name, arguments FROM created WHERE array::len(<-consumes) = 0;
```

```text
 transaction ─action→ exercised ─consequence→ created
                         │
                       target
                         ↓
                      created ←consumes─ exercised   (a later archive)
```

Each transaction is a record, its actions hang below it as a tree, and each exercise points at the contract it acted on. [The ledger as a graph](../concepts/graph-store.md) describes every record and edge. To see the graph drawn rather than queried, see [Watching a running network](observing.md#seeing-the-graph).

## Example contracts

Contracts are Rust crates compiled to WASM components. Six are committed, already built, under `crates/altcanton-execution/tests/fixtures/`: `counter`, `iou`, `disclosure`, `token`, `market`, and `probes` (adversarial guests for the tests). Rebuild them after editing a contract with `cargo xtask build-contracts`.

The build is reproducible: a rebuild of unchanged sources writes identical bytes, on Linux or a Mac, at any checkout path. The Layer 2 and Layer 3 demos run this step themselves. If `git status` then shows modified `.wasm` files, your toolchain or `Cargo.lock` differs from the commit's; `git checkout -- crates/altcanton-execution/tests/fixtures/` restores them.

## Tests

Run the suite in its groups, as CI does; [`CLAUDE.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/CLAUDE.md) explains why:

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
```

Two more groups need a Solana validator and run by hand.
