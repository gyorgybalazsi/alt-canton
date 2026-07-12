# alt-canton dev tasks. Run `just` (or `just --list`) to see all recipes.

neo4j_image := "neo4j:5"
neo4j_name := "altcanton-neo4j"
neo4j_auth := "neo4j/password"

# List available recipes
default:
    @just --list

# Start a local Neo4j for the demo (browser: http://localhost:7474, login neo4j/password)
neo4j:
    docker run -d --rm --name {{neo4j_name}} \
      -p 7474:7474 -p 7687:7687 \
      -e NEO4J_AUTH={{neo4j_auth}} {{neo4j_image}}

# Stop the local Neo4j started by `just neo4j`
neo4j-stop:
    -docker rm -f {{neo4j_name}}

# Run the demo against an already-running Neo4j (see `just neo4j`)
demo:
    cargo run -p altcanton-ledger --example demo

# One-shot: start Neo4j, wait until it accepts connections, then run the demo
demo-up: neo4j
    @echo "Waiting for Neo4j to accept connections..."
    @for i in $(seq 1 40); do \
        if docker exec {{neo4j_name}} cypher-shell -u neo4j -p password 'RETURN 1' >/dev/null 2>&1; then echo "ready"; break; fi; \
        sleep 3; \
    done
    cargo run -p altcanton-ledger --example demo

# Run the Layer 2 (WASM execution) demo against an already-running Neo4j with fixtures already built
demo-layer2:
    cargo run -p altcanton-execution --example demo

# One-shot: start Neo4j, wait until it accepts connections, build the guest fixtures, then run the Layer 2 demo
demo-layer2-up: neo4j
    @echo "Waiting for Neo4j to accept connections..."
    @for i in $(seq 1 40); do \
        if docker exec {{neo4j_name}} cypher-shell -u neo4j -p password 'RETURN 1' >/dev/null 2>&1; then echo "ready"; break; fi; \
        sleep 3; \
    done
    just build-contracts
    cargo run -p altcanton-execution --example demo

# Run the full workspace test suite (needs Docker for the integration tests)
test:
    cargo test --workspace

# Format check + clippy (note: fmt is not enforced repo-wide; see README)
lint:
    cargo clippy --workspace --all-targets

# Build the example-contract WASM components and copy them into the execution crate's test fixtures.
build-contracts:
    rustup target add wasm32-wasip1
    cd example-contracts/counter && cargo component build --release
    mkdir -p crates/altcanton-execution/tests/fixtures
    cp example-contracts/counter/target/wasm32-wasip1/release/counter_guest.wasm crates/altcanton-execution/tests/fixtures/counter.wasm
    cd example-contracts/iou && cargo component build --release
    cp example-contracts/iou/target/wasm32-wasip1/release/iou_guest.wasm crates/altcanton-execution/tests/fixtures/iou.wasm
    cd example-contracts/probes && cargo component build --release
    cp example-contracts/probes/target/wasm32-wasip1/release/probes_guest.wasm crates/altcanton-execution/tests/fixtures/probes.wasm
