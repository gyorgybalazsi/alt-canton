# Getting started

This page builds alt-canton and runs the smallest demo, which commits a few transactions to a SurrealDB graph you can query. The multi-participant demos are on [Running the demos](demos.md).

## Prerequisites

| Tool | Needed for |
|---|---|
| Rust 1.100.0 | Everything. `rust-toolchain.toml` pins it with the `wasm32-unknown-unknown` target, and rustup installs both on first use |
| [just](https://github.com/casey/just) and [Nushell](https://www.nushell.sh) 0.117 or newer | The tasks: a `justfile`, whose longer recipes live in `scripts/tasks.nu` |
| Docker | The demos, which run one `surrealdb/surrealdb:v4.1.0` container |
| The `surreal` program (SurrealDB 4) | Only the store tests, which start an in-memory server per test; on `PATH` or at `SURREAL_BIN` |
| `solana-test-validator` 4.2.2 | Only the demos and tests that order on Solana |

No system `protoc` is needed; the build brings its own.

## Build

```sh
git clone https://github.com/gyorgybalazsi/alt-canton
cd alt-canton
cargo build --workspace
```

Every other task is a `just` recipe, run from any folder inside the repository. `just` with no arguments lists them all. The ones to start with:

| Task | What it does |
|---|---|
| `just demo-ledger-up` | Start SurrealDB and run the ledger demo (Layer 1) |
| `just demo-contracts-up` | The same, with transactions produced by WASM contracts (Layer 2) |
| `just demo-network-up` | Two participants and a synchronizer, each participant with its own database (Layer 3) |
| `just demo-multidomain-up` | One participant on two synchronizers, with reassignments |
| `just demo-multihost-up` | One party on three participants, confirming at 2 of 3 |
| `just demo-tickets-up` | Three ticket purchases, with the bank, the organizer and the buyer each on its own participant |
| `just demo-stop` | Stop a demo and everything it started, SurrealDB and its data included |
| `just build-contracts` | Rebuild the example contracts into WASM components |

## Your first ledger

The ledger demo (Layer 1) checks a short story of transactions against the ledger model (a create, an exercise with a consequence, a fetch and an archive) and commits each to the graph:

```sh
just demo-ledger-up
```

It starts a SurrealDB container at `ws://localhost:8000`, namespace `altcanton`, and writes to the database `ledger`. Open a SurrealQL shell on it:

```sh
docker exec -it altcanton-surreal /surreal sql --endpoint http://localhost:8000 \
  -u root -p root --ns altcanton --db ledger --multi --pretty
```

and ask for the active contracts:

```sql
SELECT contract_id, template_name, create_arguments FROM created WHERE array::len(<-consumes) = 0;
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

Contracts are Rust crates compiled to WASM components. Eleven are committed, already built, under `crates/altcanton-execution/tests/fixtures/`: the nine `counter`, `iou`, `disclosure`, `token`, `market`, `ticket`, `asset` (an interface module), and `probes` and `iface_probe` (adversarial guests for the tests), plus `counter_unchecked`, the counter built without overflow checks, and `token_1_1`, a 1.1.0 build of `token` for the upgrade tests. Rebuild them after editing a contract with `just build-contracts`.

The build is reproducible: a rebuild of unchanged sources writes identical bytes, on Linux or a Mac, at any checkout path. The contracts, network, multi-synchronizer, multi-host and ticket demos run this step themselves. If `git status` then shows modified `.wasm` files, your toolchain or `Cargo.lock` differs from the commit's; `git checkout -- crates/altcanton-execution/tests/fixtures/` restores them.

## Tests

Run the suite in its groups, as CI does; [`CLAUDE.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/CLAUDE.md) explains why:

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
```

Two more groups need a Solana validator and run by hand. CI also rebuilds every guest fixture from a clean target, and fails if one differs from the committed bytes.

## Next steps

[Write your first contract](first-contract.md) walks you through a multi-party contract and its
tests, and [Running the demos](demos.md) runs the network.
