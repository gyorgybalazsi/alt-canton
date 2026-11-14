# alt-canton

An alternative implementation of the Canton ledger model, in **Rust**, with **SurrealDB** as the authoritative store and **Rust→WASM** modules as smart contracts.

The Canton ledger is fundamentally a causal, privacy-aware event graph — contracts, their creation and archival, exercise trees, and the happens-before relationships between them. `alt-canton` represents that graph *directly* in SurrealDB, as records joined by graph edges, rather than encoding it into relational tables, and treats a ledger update as an append-only addition of event records and edges.

## Why WASM

Smart contracts are Rust compiled to WebAssembly, run as sandboxed guests over the WASM Component Model. The motivation:

> If Canton were developed today, it would likely take advantage of Wasm from the outset, and trade off some safety for accessibility in its surface language.
>
> — [*Polyglot Canton White Paper*](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf)

WASM gives a typed, language-agnostic, air-tight host/guest boundary with fast startup and no GC pauses — letting contract authors write ordinary Rust (or any Component-Model language) while the ledger host retains full control over I/O and the security policy.

## Stack

- **Rust** — the whole stack, host and guest, for consistency and safety.
- **SurrealDB** (the `surrealdb` client + a typed query layer) — the authoritative event graph.
- **WASM Component Model** (WIT contracts, `wit-bindgen`, Wasmtime, WASI 0.3) — the smart-contract execution boundary.

## Architecture (layered)

The ledger is built in layers, each with its own spec/plan/implementation cycle:

1. **Core ledger model + graph store** — validate and commit ledger updates against the SurrealDB event graph. *(Implemented — see the [spec](docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md); try the [demo](#run-the-demo).)*
2. **Command processing / WASM execution** — run Rust→WASM smart contracts to produce ledger updates; home of the conformance check.
3. **Multi-participant synchronization** — global/commit ordering and cross-node causality.
4. **Client API** — a Ledger-API-like submission/streaming surface.

## Run the demo

See Layer 1 populate a real SurrealDB you can query.

One command starts SurrealDB, waits for it, and runs the demo. `cargo xtask` alone lists every task:

```sh
cargo xtask demo-up        # then query ws://localhost:8000, namespace altcanton, database ledger
cargo xtask surreal-stop   # tear the container down when done
```

Or manually:

```sh
# 1. Start SurrealDB, with the namespace, databases and users the demos sign in as
cargo xtask surreal

# 2. Commit a few transactions (create → non-consuming exercise w/ consequence → fetch → archive)
cargo run -p altcanton-ledger --example demo

# 3. Open a SurrealQL shell and run the queries the demo prints, e.g.
docker exec -it altcanton-surreal /surreal sql --endpoint http://localhost:8000 \
  -u root -p root --ns altcanton --db ledger --multi --pretty
#    SELECT id, ->action->? AS actions FROM transaction           -- each transaction's roots
#    SELECT * FROM created WHERE array::len(<-consumes) = 0       -- active contracts
```

Override the connection with `SURREAL_URL`, `SURREAL_NAMESPACE`, `SURREAL_DATABASE`, `SURREAL_USERNAME` and `SURREAL_PASSWORD`. [`docs/demo-surrealql.md`](docs/demo-surrealql.md) holds more queries. The ledger is append-only, so re-running mints fresh contracts each time. (The integration test suite starts its own in-memory `surreal` server per test instead, so `cargo test` leaves nothing to browse.)

## Roadmap

- **Solana sync for the alt-Canton Network.** Eventually, sync the ledger with Solana. Solana was chosen for its high TPS and for stack consistency — it is also a Rust ecosystem, keeping the whole platform in one language.
