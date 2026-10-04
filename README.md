# alt-canton

An alternative implementation of the Canton ledger model, in **Rust**, with **Neo4j** as the authoritative store and **Rust→WASM** modules as smart contracts.

The Canton ledger is fundamentally a causal, privacy-aware event graph — contracts, their creation and archival, exercise trees, and the happens-before relationships between them. `alt-canton` represents that graph *directly* in Neo4j rather than encoding it into relational tables, and treats a ledger update as an append-only addition of event nodes and relationships.

## Documentation

The book under [`docs/book/`](docs/book/src/SUMMARY.md) explains the system: the ledger model, the architecture, every feature, and how to run the demos. Preview it with `cargo xtask docs serve` (needs `cargo install mdbook --version ^0.4`).

## Why WASM

Smart contracts are Rust compiled to WebAssembly, run as sandboxed guests over the WASM Component Model. The motivation:

> If Canton were developed today, it would likely take advantage of Wasm from the outset, and trade off some safety for accessibility in its surface language.
>
> — [*Polyglot Canton White Paper*](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf)

WASM gives a typed, language-agnostic, air-tight host/guest boundary with fast startup and no GC pauses — letting contract authors write ordinary Rust (or any Component-Model language) while the ledger host retains full control over I/O and the security policy.

## Stack

- **Rust** — the whole stack, host and guest, for consistency and safety.
- **Neo4j** (`neo4rs` + a typed query layer) — the authoritative event graph.
- **WASM Component Model** (WIT contracts, `cargo component`, Wasmtime) — the smart-contract execution boundary.

## Architecture (layered)

The ledger is built in layers, each with its own spec/plan/implementation cycle:

1. **Core ledger model + graph store** — validate and commit ledger updates against the Neo4j event graph. *(Implemented — see the [spec](docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md); try the [demo](#run-the-demo).)*
2. **Command processing / WASM execution** — run Rust→WASM smart contracts to produce ledger updates; home of the conformance check.
3. **Multi-participant synchronization** — global/commit ordering and cross-node causality.
4. **Client API** — a Ledger-API-like submission/streaming surface.

## Run the demo

See Layer 1 populate a real Neo4j you can click around in.

One command starts Neo4j, waits for it, and runs the demo. `cargo xtask` alone lists every task:

```sh
cargo xtask demo-up      # then open http://localhost:7474 (neo4j / password)
cargo xtask neo4j-stop   # tear the container down when done
```

Or manually:

```sh
# 1. Start Neo4j (matching the demo's default credentials)
docker run --rm -p 7474:7474 -p 7687:7687 -e NEO4J_AUTH=neo4j/password neo4j:5

# 2. Commit a few transactions (create → non-consuming exercise w/ consequence → fetch → archive)
cargo run -p altcanton-ledger --example demo

# 3. Open http://localhost:7474 (neo4j / password) and run the Cypher the demo prints, e.g.
#    MATCH p=()-->() RETURN p                                    // the event graph
#    MATCH (c:Created) WHERE NOT (c)<-[:CONSUMES]-() RETURN c     // active contracts
```

Override the connection with `NEO4J_URI` / `NEO4J_USER` / `NEO4J_PASSWORD`. The ledger is append-only, so re-running mints fresh contracts each time. (The integration test suite uses ephemeral testcontainers Neo4j instead, so `cargo test` leaves nothing to browse.)

## Roadmap

- **Solana sync for the alt-Canton Network.** Eventually, sync the ledger with Solana. Solana was chosen for its high TPS and for stack consistency — it is also a Rust ecosystem, keeping the whole platform in one language.
