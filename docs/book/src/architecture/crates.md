# Code map

This appendix maps each part of the system to the crate that implements it, for a reader who
wants to find the code behind a concept. The other architecture pages explain the system itself;
this page only says where to look.

## Component to crate

| Component of the system | Crate (under `crates/`) |
|---|---|
| Transaction tree, contract ids, node seeds, party ids, payload values and their canonical bytes, the topology fold (members, multi-host hostings, party keys, vettings, synchronizer parameters), synchronizer names | `altcanton-model` |
| Layer 1 rules (consistency, authorization, projection); the view tree, its hashes, the spine and §9's checks; the mediator's informee tree; reason codes; signatures | `altcanton-validation` |
| The contract author's API (`Template`, `Choice`, `guest!`) compiled into every WASM guest, and its macros | `altcanton-contract`, `altcanton-contract-macros` |
| The WASM host and interpreter, the load-time admission check, per-transaction limits, package ids, re-interpretation for conformance, and the guest trust boundary | `altcanton-execution` |
| Source bundles: packing a guest's source and rebuilding it to a package id under the pinned recipe (binary `altcanton-bundle`) | `altcanton-bundle` |
| The SurrealDB connection, schema, the `Script` query layer, commit and snapshot reads | `altcanton-store` |
| Layer 1's single-graph `validate_and_commit` | `altcanton-ledger` |
| A participant's store and its project, validate and apply pipeline; the stored topology; the command deduplication table | `altcanton-view` |
| The protobuf wire and its untrusted decode path | `altcanton-proto` |
| The `Orderer` seam, the Solana submitter and chain reader, the relay's shared formats | `altcanton-chain` |
| The synchronizer: sequencer, mediator with per-party thresholds, relay, chain-synchronizer startup, topology admin (binaries `altcanton-sync`, `altcanton-topology`) | `altcanton-sync` |
| The participant: submission service with command deduplication and the synchronizer router, recipient checks, apply loop, read API, party and package management, pruning, users and rights, ACS commitments, external-party wallet (binaries `altcanton-participant`, `altcanton-wallet`, `altcanton-parties`, `altcanton-packages`, `altcanton-prune`) | `altcanton-participant` |
| API authentication: TLS listeners and clients, JWT verification, users and rights, the synchronizer's admin token | `altcanton-auth` |
| Property-test generators and a fake store for tests | `altcanton-testkit` |

## Dependency direction

Dependencies run from the processes down to the model, never sideways between the two process
crates. `altcanton-chain` exists so that both the synchronizer and the participant can share the
`Orderer` trait without depending on each other.

```text
 altcanton-participant               altcanton-sync
   |      |       \                  /    |    \
   |      |        altcanton-chain        |     altcanton-bundle
   |      |              |                |          |
   |  altcanton-view   altcanton-proto ---+          |
   |  altcanton-execution <--------------------------+
   |      |                  |
   |  altcanton-ledger       |
   |  altcanton-store        |
   |      \                  |
   +----> altcanton-validation
                 |
           altcanton-model ----> altcanton-contract ----> altcanton-contract-macros
```

Three edges are worth knowing. `altcanton-model` depends on `altcanton-contract`, not the reverse,
so that no WASM guest compiles the model (and its hashing) into its binary. `altcanton-proto`
depends on `altcanton-validation`, because the confirmation codec maps that crate's types. And
`altcanton-sync` depends on `altcanton-bundle` and `altcanton-execution`, because the
`altcanton-topology` admin client rebuilds a source bundle and loads the result before it orders a
vetting. `altcanton-auth`, left out of the drawing, depends on no other alt-canton crate; the
participant, the synchronizer and `altcanton-chain` use it.

## Outside `crates/`

- **Guest crates**: sixteen workspace members, thirteen under `example-contracts/` (counter, iou,
  disclosure, token, token-1-1, market, ticket, asset, four shared libraries, and tutorial-offer,
  the [tutorial](../guide/first-contract.md)'s contract) and three under
  `adversarial-guests/` (probes, iface-probe and its library). Ten of them build WASM components
  that the tests load as fixtures.
- **`justfile`** and **`scripts/tasks.nu`**: the dev tasks, as `just` recipes whose longer bodies are Nushell, for linting, building fixtures and running demos.
- **`solana-programs/ordering/`**: the Anchor ordering program and its test probe, a separate
  Cargo workspace on purpose.

## Further reading

- [Workspace `Cargo.toml`](https://github.com/gyorgybalazsi/alt-canton/blob/main/Cargo.toml)
- [`CLAUDE.md` Architecture Notes](https://github.com/gyorgybalazsi/alt-canton/blob/main/CLAUDE.md)
- [Architecture overview](overview.md)
