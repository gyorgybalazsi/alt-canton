# alt-canton's dev tasks. `just` lists them, and `just <task>` runs one. just
# finds this file from any folder inside the repository and runs every recipe
# from the repository root.

# Recipes run in Nushell: one-line ones with `nu -c`, longer ones in
# scripts/tasks.nu, which `nu scripts/tasks.nu --help` lists.
set shell := ["nu", "--no-config-file", "-c"]

tasks := "nu --no-config-file " + quote(justfile_directory() / "scripts/tasks.nu")

# List the tasks
default:
    @just --list --unsorted

# --- SurrealDB and the demos ---

# Start a fresh local SurrealDB for every demo (ws://localhost:8000, namespace altcanton, databases ledger, alice and bob, each with a user of its name and password `password`)
surreal:
    @{{tasks}} surreal

# Stop the SurrealDB started by `surreal`, and its data with it
surreal-stop:
    @{{tasks}} surreal-stop

# Run the ledger demo (Layer 1: validate and commit transactions, no contracts or network) against an already-running SurrealDB (see `surreal`)
demo-ledger:
    cargo run -p altcanton-ledger --example demo

# One-shot: start SurrealDB, wait until it accepts connections, then run the ledger demo
demo-ledger-up: surreal demo-ledger

# Run the contracts demo (Layer 2: commands run through the WASM contracts) against an already-running SurrealDB, with the guest fixtures already built
demo-contracts:
    cargo run -p altcanton-execution --example demo

# One-shot: start SurrealDB, build the guest fixtures, then run the contracts demo
demo-contracts-up: surreal build-contracts demo-contracts

# Run the network demo (Layer 3: alice's and bob's participant processes and a synchronizer) against an already-running SurrealDB, with the guest fixtures already built
demo-network:
    cargo run -p altcanton-participant --example demo_network

# One-shot: start SurrealDB, open SurrealDB Explorer on alice's and bob's stores, then run the network demo; `ordering` is grpc or solana
demo-network-up ordering="grpc":
    @{{tasks}} demo-up demo_network {{ordering}}

# One-shot: start SurrealDB, open SurrealDB Explorer on alice's store, then run piece 2a's demo, one participant against two synchronizers; `ordering` is grpc or solana
demo-multidomain-up ordering="grpc":
    @{{tasks}} demo-up demo_multidomain {{ordering}}

# One-shot: start SurrealDB, open SurrealDB Explorer on p1's, p2's and p3's stores, then run piece 6's demo, one party on three hosts at 2 of 3 where one host rejects (gRPC only)
demo-multihost-up:
    @{{tasks}} demo-up demo_multihost grpc

# One-shot: start SurrealDB, open SurrealDB Explorer on the bank's, the organizer's and the buyer's stores, then run the ticket purchase demo, three purchases on three participants (gRPC only); `auth` runs it with TLS and tokens
demo-tickets-up mode="":
    @{{tasks}} demo-up demo_tickets grpc {{mode}}

# Stop a demo and everything it started: its processes, the explorer windows, SurrealDB and its data, and the Solana validator and its ledger
demo-stop:
    @{{tasks}} demo-stop

# --- SurrealDB Explorer ---

# Open SurrealDB Explorer's Canton view on one demo database (alice, bob or ledger) in the background, installing it into .demo/ on the first run
explorer db="alice":
    @{{tasks}} explorer {{db}}

# Close every explorer window that `explorer` opened
explorer-stop:
    @{{tasks}} explorer-stop

# --- Admin clients ---

# These two hand every argument over unchanged, through `sh` rather than a `nu -c` line, which would
# parse the arguments again: a value with a space would split, and `007` would arrive as 7.

# Order one topology transaction through a running synchronizer: `topology <url> add|remove member <id> [<key>]`, `... hosting <party> <host>[,<host>]... [--threshold <n>]`, `... party-key <party> <key>` or `... vet <participant> <module> <bundle-dir> [<package>] [--lineage <dir>]` or `... vet <participant> <module> <package-hex|component.wasm> <source-hex> <version>`, each with a `--sign <keypair>` per consenting key
[positional-arguments]
topology *args:
    #!/bin/sh
    exec nu --no-config-file "{{justfile_directory()}}/scripts/tasks.nu" topology "$@"

# An external party's wallet (piece 5-3): `party keygen [--scheme ed25519|ml-dsa-65] <file>`, `party id <name> <file>`, `party register <synchronizer-url> <name> <file> <participant> <participant-keypair>`, `party submit <participant-url> <file> <name> --create <module>:<template> [field=value]...` (or `--exercise <contract-id> <choice> [field=value]...`), or `party reassign <participant-url> <file> <name> <contract-id> <target-domain>`
[positional-arguments]
party *args:
    #!/bin/sh
    exec nu --no-config-file "{{justfile_directory()}}/scripts/tasks.nu" party "$@"

# Print an hour's bearer token for a node under `--auth unsafe-hmac256=<secret file>` (issue #317): `audience` is `https://daml.com/jwt/aud/participant/<id>` or `https://daml.com/jwt/aud/synchronizer/<domain>`
token secret user audience="":
    @{{tasks}} token {{secret}} {{user}} {{audience}}

# A participant's party management (issue #315), on its `--admin-listen` address: `parties allocate <admin-url> [<hint>] [--domain <id>]`, `parties list <admin-url> [--filter <prefix>]`, `parties get <admin-url> <party>...` or `parties id <admin-url>`; under `--auth`, `--token-file <path>` sends an admin's token
[positional-arguments]
parties *args:
    #!/bin/sh
    exec nu --no-config-file "{{justfile_directory()}}/scripts/tasks.nu" parties "$@"

# A participant's package management (issue #315), on its `--admin-listen` address: `packages upload <admin-url> <bundle-dir> [--domain <id>] [--no-vet]` (or `<component.wasm> <source-hex>` in place of the bundle), `packages validate <admin-url> <bundle-dir|component.wasm>`, `packages list <admin-url>`, or `packages vet|unvet <admin-url> <package-hex>... [--domain <id>]`; under `--auth`, `--token-file <path>` sends an admin's token
[positional-arguments]
packages *args:
    #!/bin/sh
    exec nu --no-config-file "{{justfile_directory()}}/scripts/tasks.nu" packages "$@"

# Prune a participant's history up to an offset (issue #254), on its `--listen` address: `prune <url> <offset> [--state match|match-mismatch|all]`
[positional-arguments]
prune *args:
    #!/bin/sh
    exec nu --no-config-file "{{justfile_directory()}}/scripts/tasks.nu" prune "$@"

# The largest offset a prune may reach (issue #254): `prune-safe <url> [<before-or-at-micros>] [--state ...]`
[positional-arguments]
prune-safe *args:
    #!/bin/sh
    exec nu --no-config-file "{{justfile_directory()}}/scripts/tasks.nu" prune-safe "$@"

# The counter-participants a prune does not wait for (issue #254): `prune-no-wait get <url>` or `prune-no-wait set|reset <url> <domain> <participant>...`
[positional-arguments]
prune-no-wait *args:
    #!/bin/sh
    exec nu --no-config-file "{{justfile_directory()}}/scripts/tasks.nu" prune-no-wait "$@"

# --- The Solana validator ---

# Start a local solana-test-validator for the Solana ordering demo (RPC: http://127.0.0.1:8899)
solana-validator:
    @{{tasks}} solana-validator

# Stop the validator started by `solana-validator` and delete its ledger
solana-validator-stop:
    @{{tasks}} solana-validator-stop

# --- Builds, tests and lints ---

# Run the full workspace test suite in one command (needs the `surreal` program; CLAUDE.md gives the seven groups that count)
test:
    cargo test --workspace

# Run the guest crates' own tests on the host target, alone
test-contracts:
    @{{tasks}} test-contracts

# Clippy over the workspace, the guests at -D warnings, and the Anchor programs
lint:
    @{{tasks}} lint

# Build the example-contract WASM components and copy them into the execution crate's test fixtures
build-contracts:
    @{{tasks}} build-contracts

# Build the ordering program and its test probe with Anchor, and copy both `.so` files into the chain crate's fixtures
build-program:
    @{{tasks}} build-program

# Run the Kani proofs (issue #474), or only those whose name contains `filter`; needs `cargo-kani` 0.68.0, installed with `cargo install --locked kani-verifier@0.68.0` then `cargo kani setup`
verify filter="":
    @{{tasks}} verify {{quote(filter)}}

# Check the Quint model of the confirmation protocol (issue #477): `ci` (default, about twenty-five minutes) or `full`; needs `bun` and Java 17 or newer
model set="ci":
    @{{tasks}} model {{quote(set)}}

# Replay the Quint model's traces against the mediator's aggregation and the participant's locks (issue #499); needs `bun`
model-conformance:
    @{{tasks}} model-conformance

# Build the documentation book into docs/book/book, or `just docs serve` to preview it at http://localhost:3000 (needs `mdbook` 0.4 on PATH)
docs mode="build":
    mdbook {{mode}} docs/book

# Check that every relative Markdown link, and every link to this repository's main branch, names a tracked file
check-links:
    nu --no-config-file scripts/check-doc-links.nu

# Check the scripts' own helpers (the loopback-listener parser behind `surreal`)
self-test:
    @{{tasks}} self-test
