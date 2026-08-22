# alt-canton dev tasks. Run `just` (or `just --list`) to see all recipes.

neo4j_image := "neo4j:5"
neo4j_name := "altcanton-neo4j"
neo4j_auth := "neo4j/password"
# Layer 3 gives every participant its own database, so the demo needs two.
neo4j_alice := "altcanton-neo4j-alice"
neo4j_bob := "altcanton-neo4j-bob"
# The demo serves each browser its own guide from this port.
guide_port := "8474"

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

# Start the two per-participant Neo4j databases for the Layer 3 demo.
# Restart these for a clean run: bootstrap() never clears data, and a Created node
# written before the template_module/template_name split fails to read.
# alice: browser http://localhost:7474, bolt neo4j://localhost:7687
# bob:   browser http://localhost:7475, bolt neo4j://localhost:7688
# Stop `just neo4j` first — alice reuses its ports.
neo4j-layer3:
    docker run -d --rm --name {{neo4j_alice}} \
      -p 7474:7474 -p 7687:7687 \
      -e NEO4J_AUTH={{neo4j_auth}} \
      -e NEO4J_browser_post__connect__cmd="style http://localhost:{{guide_port}}/demo.grass; play http://localhost:{{guide_port}}/alice.html" \
      -e NEO4J_browser_remote__content__hostname__whitelist="http://localhost:{{guide_port}}" \
      {{neo4j_image}}
    docker run -d --rm --name {{neo4j_bob}} \
      -p 7475:7474 -p 7688:7687 \
      -e NEO4J_AUTH={{neo4j_auth}} \
      -e NEO4J_browser_post__connect__cmd="style http://localhost:{{guide_port}}/demo.grass; play http://localhost:{{guide_port}}/bob.html" \
      -e NEO4J_browser_remote__content__hostname__whitelist="http://localhost:{{guide_port}}" \
      {{neo4j_image}}

# Stop the two databases started by `just neo4j-layer3`
neo4j-layer3-stop:
    -docker rm -f {{neo4j_alice}}
    -docker rm -f {{neo4j_bob}}

# Run the Layer 3 demo against already-running databases (see `just neo4j-layer3`),
# with the guest contract fixtures already built (see `just build-contracts`)
demo-layer3:
    cargo run -p altcanton-participant --example demo_layer3

# One-shot: start both databases, wait until they accept connections, then run the Layer 3 demo
demo-layer3-up: neo4j-layer3
    @echo "Waiting for both Neo4j databases to accept connections..."
    @for i in $(seq 1 40); do \
        if docker exec {{neo4j_alice}} cypher-shell -u neo4j -p password 'RETURN 1' >/dev/null 2>&1 \
        && docker exec {{neo4j_bob}} cypher-shell -u neo4j -p password 'RETURN 1' >/dev/null 2>&1; \
        then echo "ready"; break; fi; \
        sleep 3; \
    done
    just build-contracts
    cargo run -p altcanton-participant --example demo_layer3

# Run the full workspace test suite (needs Docker for the integration tests)
test: test-contracts
    cargo test --workspace

# Run each example crate's own tests on the host target. They sit outside the workspace, so
# `cargo test --workspace` does not reach them. Each one pins the code refs the host registers.
# `token-lib` is a plain library rather than a component, and it is where the `token` package's
# templates live; `token` and `market` are the components that cross the package boundary.
test-contracts:
    cd example-contracts/counter && cargo test
    cd example-contracts/iou && cargo test
    cd example-contracts/disclosure && cargo test
    cd adversarial-guests/probes && cargo test
    cd example-contracts/token-lib && cargo test
    cd example-contracts/token && cargo test
    cd example-contracts/market && cargo test

# Format check + clippy (note: fmt is not enforced repo-wide; see README)
#
# The example crates need their own invocations. They sit outside the workspace, so
# `cargo clippy --workspace` never reaches them, and three unused imports once shipped because of
# that. All seven are clean, so they carry `-D warnings` and this recipe actually fails on a new one.
# `cargo clippy` exits 0 on warnings, so without that flag these lines would print and pass.
#
# The workspace line cannot carry it: seven warnings stand there on purpose, and the README says so.
lint:
    cargo clippy --workspace --all-targets
    cd example-contracts/counter && cargo clippy --all-targets -- -D warnings
    cd example-contracts/iou && cargo clippy --all-targets -- -D warnings
    cd example-contracts/disclosure && cargo clippy --all-targets -- -D warnings
    cd adversarial-guests/probes && cargo clippy --all-targets -- -D warnings
    cd example-contracts/token-lib && cargo clippy --all-targets -- -D warnings
    cd example-contracts/token && cargo clippy --all-targets -- -D warnings
    cd example-contracts/market && cargo clippy --all-targets -- -D warnings

# Build the example-contract WASM components and copy them into the execution crate's test fixtures.
build-contracts:
    rustup target add wasm32-wasip1
    cd example-contracts/counter && cargo component build --release
    mkdir -p crates/altcanton-execution/tests/fixtures
    cp example-contracts/counter/target/wasm32-wasip1/release/counter_guest.wasm crates/altcanton-execution/tests/fixtures/counter.wasm
    cd example-contracts/iou && cargo component build --release
    cp example-contracts/iou/target/wasm32-wasip1/release/iou_guest.wasm crates/altcanton-execution/tests/fixtures/iou.wasm
    cd adversarial-guests/probes && cargo component build --release
    cp adversarial-guests/probes/target/wasm32-wasip1/release/probes_guest.wasm crates/altcanton-execution/tests/fixtures/probes.wasm
    cd example-contracts/disclosure && cargo component build --release
    cp example-contracts/disclosure/target/wasm32-wasip1/release/disclosure_guest.wasm crates/altcanton-execution/tests/fixtures/disclosure.wasm
    cd example-contracts/token && cargo component build --release
    cp example-contracts/token/target/wasm32-wasip1/release/token_guest.wasm crates/altcanton-execution/tests/fixtures/token.wasm
    cd example-contracts/market && cargo component build --release
    cp example-contracts/market/target/wasm32-wasip1/release/market_guest.wasm crates/altcanton-execution/tests/fixtures/market.wasm

# Re-read the sabotage table in HANDOVER.md, "Evidence the tests can fail".
#
# Each sabotage breaks one promise `create_args` or `exercise_args` makes, then reports which tests
# go red in each crate. A cell that reads 0 where the table says otherwise means a test stopped
# guarding what it was written to guard.
#
# Run it whenever you add a test to either crate, and paste the output into the table. Three
# hand-taken readings in that section went stale as tests arrived, which is why this exists.
#
# **A 0 must mean "every test passed", never "nothing was measured."** Three ways it could have lied
# and no longer can: a sabotage whose pattern matches nothing is a no-op, so `subst` fails when the
# file does not change; a crate that fails to compile prints `did not compile` rather than 0; and
# `cargo test` stops at the first failing target, so every run passes `--no-fail-fast`.
#
# It edits `crates/altcanton-contract/src/lib.rs` in place and restores it with `git checkout`, so
# it refuses to start when that file has uncommitted changes.
sabotage:
    #!/usr/bin/env bash
    set -euo pipefail
    lib=crates/altcanton-contract/src/lib.rs
    if ! git diff --quiet -- "$lib" || ! git diff --cached --quiet -- "$lib"; then
      echo "refusing to run: $lib has uncommitted changes, and this recipe restores it with git checkout" >&2
      exit 1
    fi
    reds() {
      local args=(-q -p "$1" --no-fail-fast)
      shift
      local t; for t in "$@"; do args+=(--test "$t"); done
      if ! cargo test "${args[@]}" --no-run >/dev/null 2>&1; then
        echo "did not compile"
        return
      fi
      local out status red
      out=$(cargo test "${args[@]}" 2>&1) && status=0 || status=$?
      red=$(printf '%s\n' "$out" | grep 'FAILED$' \
        | sed -e 's/^test //' -e 's/^tests:://' -e 's/ *-* *FAILED$//' | paste -sd, -)
      if [ -z "$red" ] && [ "$status" -ne 0 ]; then
        # The run failed and named no test: an abort, a process::exit, a harness error. Reporting 0
        # here would say "measured, nothing caught it" about a run that measured nothing.
        echo "failed without naming a test (exit $status)"
        return
      fi
      echo "${red:-0}"
    }
    # Measure every altcanton-execution test target that names a helper, not a hardcoded one: a
    # helper assertion added to another target would otherwise never reach a cell.
    exec_targets=$(grep -rl 'create_args\|exercise_args' crates/altcanton-execution/tests/ \
      | xargs -n1 basename | sed 's/\.rs$//' | sort)
    if [ -z "$exec_targets" ]; then
      echo "no altcanton-execution test target names a helper; the table's second column is empty" >&2
      exit 1
    fi
    report() {
      echo "  $1"
      echo "    altcanton-contract:  $(reds altcanton-contract)"
      echo "    altcanton-execution: $(reds altcanton-execution $exec_targets)"
    }
    # `sed -i` differs between BSD and GNU, and getting it wrong leaves a stray `lib.rs-e` behind.
    # `sed` exits 0 when its pattern matches nothing, so check the file actually changed: a drifted
    # pattern would otherwise measure an unsabotaged tree and report a green suite as lost coverage.
    subst() {
      sed -e "$1" "$lib" > "$lib.tmp" && mv "$lib.tmp" "$lib"
      if git diff --quiet -- "$lib"; then
        echo "sabotage matched nothing, so nothing was measured: $1" >&2
        exit 1
      fi
      # The rustdoc quotes both helpers' shapes, so a drifted pattern can match a doc line and
      # change the file without sabotaging anything. Require at least one changed line to be code.
      if ! git diff -U0 -- "$lib" | grep '^+' | grep -v '^+++' | grep -qvE '^\+[[:space:]]*(///|//)'; then
        echo "sabotage only changed comment lines, so nothing was measured: $1" >&2
        exit 1
      fi
    }
    trap 'git checkout -- "$lib"; rm -f "$lib.tmp"' EXIT
    subst 's/Ok((code_ref(T::MODULE, T::NAME)/Ok((code_ref(T::NAME, T::MODULE)/'
    report "S1 hand T::NAME, T::MODULE to the constructor in create_args"
    git checkout -- "$lib"
    subst 's/Ok((<C as Choice>::NAME, serde_json::to_value(arg)?))/let _ = arg; Ok((<C as Choice>::NAME, serde_json::Value::Null))/'
    report "S2 discard arg in exercise_args, answer Value::Null"
    git checkout -- "$lib"
    subst 's/Ok((<C as Choice>::NAME, serde_json::to_value(arg)?))/Ok((<C as Choice>::Tpl::NAME, serde_json::to_value(arg)?))/'
    report "S3 read <C as Choice>::Tpl::NAME in exercise_args"
    git checkout -- "$lib"
    subst 's/serde_json::to_value(tpl)?))/serde_json::to_value(tpl).unwrap()))/'
    report "S4 replace create_args' ? with .unwrap()"
    git checkout -- "$lib"
    subst 's/serde_json::to_value(arg)?))/serde_json::to_value(arg).unwrap()))/'
    report "S5 replace exercise_args' ? with .unwrap()"
