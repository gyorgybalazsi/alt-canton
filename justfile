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
test:
    cargo test --workspace

# Run the guest crates' own tests on the host target, alone. The guests are root workspace
# members, so `cargo test --workspace` runs these tests too. Each one pins the code refs the host
# registers. `token-lib` and `disclosure-lib` are plain libraries rather than components, and they
# are where their packages' templates live; `token` and `market` are the components that cross the
# package boundary, and `disclosure` is the component the Layer 3 demo drives. A new guest needs its
# own `-p` here and in `lint`.
test-contracts:
    cargo test -p counter-guest -p iou-guest -p disclosure-lib -p disclosure-guest -p probes-guest -p token-lib -p token-guest -p market-guest

# Format check + clippy (note: fmt is not enforced repo-wide; see README)
#
# The workspace line reaches the eight guest crates, but it cannot carry `-D warnings`: seven
# warnings stand there on purpose, and the `altcanton-sync` clippy note in CLAUDE.md counts them.
# The second line holds the guests to `-D warnings`, so this recipe fails on a new guest warning.
# Three unused imports once shipped from a guest when no lint line reached the guests, and
# `cargo clippy` exits 0 on warnings. `--no-deps` keeps the flag off `altcanton-contract`, which the
# guests depend on and which the workspace line already lints.
# The third line lints the Anchor programs. They are a workspace of their own, so the first line
# never reaches them.
lint:
    cargo clippy --workspace --all-targets
    cargo clippy --no-deps -p counter-guest -p iou-guest -p disclosure-lib -p disclosure-guest -p probes-guest -p token-lib -p token-guest -p market-guest --all-targets -- -D warnings
    cargo clippy --manifest-path solana-programs/ordering/Cargo.toml --workspace --all-targets -- -D warnings

# Build the example-contract WASM components and copy them into the execution crate's test fixtures.
# The guests are root workspace members, so each build lands in the root `target/`.
build-contracts:
    rustup target add wasm32-wasip1
    cd example-contracts/counter && cargo component build --release
    mkdir -p crates/altcanton-execution/tests/fixtures
    cp target/wasm32-wasip1/release/counter_guest.wasm crates/altcanton-execution/tests/fixtures/counter.wasm
    cd example-contracts/iou && cargo component build --release
    cp target/wasm32-wasip1/release/iou_guest.wasm crates/altcanton-execution/tests/fixtures/iou.wasm
    cd adversarial-guests/probes && cargo component build --release
    cp target/wasm32-wasip1/release/probes_guest.wasm crates/altcanton-execution/tests/fixtures/probes.wasm
    cd example-contracts/disclosure && cargo component build --release
    cp target/wasm32-wasip1/release/disclosure_guest.wasm crates/altcanton-execution/tests/fixtures/disclosure.wasm
    cd example-contracts/token && cargo component build --release
    cp target/wasm32-wasip1/release/token_guest.wasm crates/altcanton-execution/tests/fixtures/token.wasm
    cd example-contracts/market && cargo component build --release
    cp target/wasm32-wasip1/release/market_guest.wasm crates/altcanton-execution/tests/fixtures/market.wasm

# Build the ordering program and its test probe with Anchor, and copy both `.so` files into the
# chain crate's fixtures.
#
# A recipe of its own: no other recipe runs this build, so no second silent fixture rewrite exists,
# and only this one needs avm's anchor-cli 1.2.0, Agave 4.2.2 and platform-tools v1.57. Both `.so`
# files are committed, because the build reproduces byte for byte (measured 2026-09-15).
#
# The PATH prefix is there because avm's `anchor` proxy calls `agave-install`, and a shell without
# Agave's bin directory fails the build. `--ignore-keys` silences a warning about the deploy keypair
# `anchor build` writes to `target/deploy`. Nothing deploys these programs: a test loads the `.so`.
build-program:
    cd solana-programs/ordering && PATH="$HOME/.local/share/solana/install/active_release/bin:$PATH" anchor build --ignore-keys
    mkdir -p crates/altcanton-chain/tests/fixtures
    cp solana-programs/ordering/target/deploy/altcanton_ordering.so crates/altcanton-chain/tests/fixtures/altcanton_ordering.so
    cp solana-programs/ordering/target/deploy/altcanton_ordering_probe.so crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so

# Re-read the sabotage table in HANDOVER.md, "Evidence the tests can fail".
#
# Each sabotage breaks one promise `create_args` or `exercise_args` makes, then reports which tests
# go red in each crate. A cell that reads 0 where the table says otherwise means a test stopped
# guarding what it was written to guard.
#
# Run it whenever you add a test to either crate. **It prints the table's rows as markdown**, so
# replace the whole block between the header row and the blank line after it. Do not edit a cell:
# three hand-taken readings in that section went stale as tests arrived, which is why this exists.
#
# **A 0 must mean "every test passed", never "nothing was measured."** Eight ways it could have lied
# and no longer can:
#
#   1. A sabotage whose pattern matches nothing is a no-op. `sed` exits 0 on no match, so `subst`
#      fails when the file does not change.
#   2. A pattern that drifts onto a `///` line changes the file without sabotaging anything, because
#      both helpers' rustdoc quotes their shapes. `subst` requires a changed line that is code.
#   3. A crate that fails to build prints `did not build` rather than 0, and the probe's own error
#      goes to stderr so the cause is visible rather than guessed at.
#   4. A run that fails without naming a test — an abort, a `process::exit`, a harness error —
#      prints `failed without naming a test`. It is reported even when another target did name one.
#   5. `cargo test` stops at the first failing target, so every run passes `--no-fail-fast`.
#   6. The crates and their test targets are discovered rather than hardcoded, so a helper assertion
#      added anywhere under `crates/` still reaches a cell. A crate whose only helper use is an
#      example gets a cell saying no test names a helper, which is a reading rather than a silence.
#   7. A crate that names a helper through a path that is not a target — `tests/common/mod.rs`, say —
#      would fall through to an unfiltered run of every target in it, reporting unrelated failures as
#      this sabotage's. The recipe refuses instead, naming the file.
#   8. The recipe exits non-zero when any cell is not a count, so a scripted freshness check can tell
#      an unmeasured row from a measured one without parsing the table.
#
# **The output is deterministic**, so a re-run that differs from the committed table means something
# changed. libtest reports failures in completion order, which varies under parallelism, so the
# names are sorted: unsorted, five runs of one row gave four distinct outputs.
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
    # Prints one table cell: a count and the tests that went red, or why the reading is not a count.
    reds() {
      local args=(-q -p "$1" --no-fail-fast)
      shift
      local t; for t in "$@"; do args+=(--test "$t"); done
      local probe
      if ! probe=$(cargo test "${args[@]}" --no-run 2>&1); then
        # Any cargo failure lands here, not only a compile error, so print it rather than name a
        # cause. A lock conflict and a type error must not read the same in the table.
        printf '%s\n' "$probe" | tail -3 >&2
        echo "did not build"
        return
      fi
      local out status red n failed_targets reported_targets
      out=$(cargo test "${args[@]}" 2>&1) && status=0 || status=$?
      n=$(printf '%s\n' "$out" | grep -c 'FAILED$' || true)
      # libtest reports failures in completion order, which varies run to run under parallelism, so
      # sort: an unsorted cell diffs against the committed table on every re-run, which is the false
      # signal this recipe exists to prevent. The sed strips both formatters' separators — terse
      # writes `name --- FAILED`, the default writes `test name ... FAILED` — so dropping the `-q`
      # below while debugging does not corrupt the names.
      # `-E`: `\|` is a GNU extension that BSD sed takes literally, so a BRE alternation silently
      # matches nothing here and leaves the separator in every name. Both seds support `-E`.
      # `LC_ALL=C sort`: collation of `_` differs between a developer's UTF-8 locale and a CI
      # container's C locale, which would reintroduce the spurious diff the sort removes.
      red=$(printf '%s\n' "$out" | grep 'FAILED$' \
        | sed -E -e 's/^test //' -e 's/^tests:://' -e 's/ (---|\.\.\.) FAILED$//' \
        | LC_ALL=C sort | sed 's/^/`/;s/$/`/' | paste -sd, - | sed 's/,/, /g')
      # A target that aborts prints `error: test failed` with no `test result: FAILED` of its own.
      # Comparing the two counts catches a target that died without naming a test, including when a
      # different target did name one — where counting only the named failures reads as a full pass.
      failed_targets=$(printf '%s\n' "$out" | grep -c '^error: test failed' || true)
      reported_targets=$(printf '%s\n' "$out" | grep -c '^test result: FAILED' || true)
      if [ "$failed_targets" -gt "$reported_targets" ]; then
        echo "a target failed without naming a test (exit $status)${red:+; others: $red}"
        return
      fi
      if [ "$status" -ne 0 ] && [ "$n" -eq 0 ]; then
        echo "failed without naming a test (exit $status)"
        return
      fi
      if [ "$n" -eq 0 ]; then echo 0; else echo "$n red: $red"; fi
    }
    # Measure every altcanton-execution test target that names a helper, not a hardcoded one: a
    # helper assertion added to another target would otherwise never reach a cell.
    # Discover which crates test the helpers, not just which targets. Pinning the crate list would
    # leave a helper test in a new crate outside the table while the table still read as complete —
    # once issue #45 splits `disclosure`, altcanton-participant is the obvious next one.
    # `|| true`: with no match `grep -l` exits 1, and under `set -euo pipefail` that would kill the
    # recipe at the assignment, before the guard below could say why.
    # `examples` too: issue #45's demo is the next helper caller and it lives there. A crate whose
    # only helper use is an example has no test to redden, and a 0 in its cell says exactly that.
    # The guest crates are out of scope, though `cargo test -p` now reaches them. The grep below,
    # `targets_of` and `mode_of` all read `crates/`, so no guest reaches a cell. `cut -d/ -f2` takes
    # the directory name as the package name. Every crate under `crates/` matches; one that did not
    # would read `did not build` with cargo's own "package not found" on stderr. Six of the eight
    # guests do not match: `example-contracts/counter` is the package `counter-guest`. No guest test
    # names a helper today. Adding one means changing all four places, and the grep would then also
    # match the `//!` mention in `disclosure-lib`.
    helper_crates=$(grep -rl --include='*.rs' 'create_args\|exercise_args' \
      crates/*/src crates/*/tests crates/*/examples 2>/dev/null \
      | cut -d/ -f2 | LC_ALL=C sort -u || true)
    if [ -z "$helper_crates" ]; then
      echo "no crate names a helper; there is nothing to measure" >&2
      exit 1
    fi
    # `-maxdepth 1` and `-name '*.rs'`: `tests/common/mod.rs` would yield `--test mod`, which is not
    # a target, and `tests/fixtures/*.wasm` are scanned by a recursive grep for no reason.
    targets_of() {
      find "crates/$1/tests" -maxdepth 1 -name '*.rs' \
        -exec grep -l 'create_args\|exercise_args' {} + 2>/dev/null \
        | xargs -n1 basename | sed 's/\.rs$//' | LC_ALL=C sort || true
    }
    # How to measure each crate, decided once. A crate whose helper use is under `tests/` is pinned
    # to the targets naming a helper. One whose use is in `src/` is measured whole, because its
    # helper tests are unit tests. One whose use is only an example has no test to redden, and its
    # cell says so — that is issue #45's state, and it belongs in the table rather than out of it.
    # Anything else matched through a path `targets_of` cannot turn into a target, `tests/common/
    # mod.rs` say, and an unfiltered run of every target would report unrelated failures as this
    # sabotage's. Refuse rather than measure that.
    mode_of() {
      local t; t=$(targets_of "$1")
      if [ -n "$t" ]; then echo "targets:$t"; return; fi
      if grep -rq --include='*.rs' 'create_args\|exercise_args' "crates/$1/src" 2>/dev/null; then
        echo whole; return
      fi
      if grep -rq --include='*.rs' 'create_args\|exercise_args' "crates/$1/examples" 2>/dev/null; then
        echo untested; return
      fi
      echo unmeasurable
    }
    for c in $helper_crates; do
      if [ "$(mode_of "$c")" = unmeasurable ]; then
        echo "crate $c names a helper, but not in src/, examples/, or a tests/*.rs target: $(
          grep -rl --include='*.rs' 'create_args\|exercise_args' "crates/$c" 2>/dev/null | paste -sd, -
        )" >&2
        echo "measuring every target in it would report unrelated failures as this sabotage's" >&2
        exit 1
      fi
    done
    # One markdown row, ready to paste over the matching row in HANDOVER.md. A cell that is not a
    # count sets `unmeasured`, so the recipe exits non-zero and a scripted check can tell.
    unmeasured=0
    report() {
      local row="| $1" c cell mode
      for c in $helper_crates; do
        mode=$(mode_of "$c")
        case "$mode" in
          untested) cell="no test names a helper" ;;
          whole)    cell=$(reds "$c") ;;
          *)        cell=$(reds "$c" ${mode#targets:}) ;;
        esac
        # "no test names a helper" is a reading, not a gap in the measurement: nothing guards it.
        case "$cell" in 0|*red:*|"no test names a helper") ;; *) unmeasured=1 ;; esac
        row="$row | $cell"
      done
      echo "$row |"
    }
    header="| Sabotage"; sep="|---"
    for c in $helper_crates; do header="$header | \`$c\`"; sep="$sep|---"; done
    echo "$header |"; echo "$sep|"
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
    # The two `?` sabotages are gone with the typed payload: `leaves()` is total, so
    # neither helper returns a `Result` any more and there is no `?` left to break.
    # Two leaf sabotages replace them, because the leaves are what the `Result` used
    # to carry.
    subst 's/make(T::MODULE, T::NAME, tpl.leaves())/make(T::NAME, T::MODULE, tpl.leaves())/'
    report "Hand \`T::NAME\`, \`T::MODULE\` to the constructor in \`create_args\`"
    git checkout -- "$lib"
    subst 's/make(T::MODULE, T::NAME, tpl.leaves())/make(T::MODULE, T::NAME, Vec::new())/'
    report "Discard the template's leaves in \`create_args\`"
    git checkout -- "$lib"
    subst 's/^        arg\.leaves(),$/        Vec::new(),/'
    report "Discard the choice's leaves in \`exercise_args\`"
    git checkout -- "$lib"
    subst 's/^        <C::Tpl as Template>::NAME,$/        <C as Choice>::NAME,/'
    report "Pass the choice's own name where \`exercise_args\` owes the template's"
    git checkout -- "$lib"
    subst 's/^        <C::Tpl as Template>::MODULE,$/        <C::Tpl as Template>::NAME,/'
    report "Pass the template's name where \`exercise_args\` owes its module"
    if [ "$unmeasured" -ne 0 ]; then
      echo "at least one cell is not a count, so the table is not a complete reading" >&2
      exit 1
    fi
