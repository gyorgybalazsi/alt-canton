# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Layer 2 contract-author model layer (`altcanton-contract`): `Template`/`Choice` traits with typed `create`/`fetch`/`exercise`, so authors write smart contracts without touching the WASM/WIT bindings (alt-canton's analogue of Daml's model layer); author logic is unit-testable natively.
- Layer 2 WASM execution boundary (`altcanton-execution`): a Wasmtime host interpreter that runs Rust→WASM contract components via host-imported `create`/`fetch`/`exercise` (Component Model) and produces the Layer 1 `Transaction`. Includes the pure/update metadata split, re-entrant nested exercise, per-call fresh-sandbox determinism (fuel + memory limits), a `ContractReader` port with in-memory and Neo4j (`resolve_contract`) adapters, and example guest contracts (`counter`, `iou`, `probes`) built on `altcanton-contract`.
- Layer 2 payload identity + native storage (`altcanton-model`, `altcanton-store`): typed field-map encoding (`fieldmap::lower`/`to_json`/`canonical_bytes`) that lowers a contract's payload JSON into a sorted, dotted-path field map — rejecting floats and out-of-`i64`-range integers — with a deterministic canonical byte encoding for hashing (dynamic-key maps and dotted field names are unenforced authoring conventions, not rejected by `lower`). Contract payloads are now stored as native, dotted-path Neo4j properties on `Created`/`Exercised` nodes (choice arguments under an `arg.` prefix) instead of an opaque `create_arguments` JSON blob. Contract ids are now content-addressed and authenticated: `derive_contract_id` SHA-256-hashes the transaction's `seed`, the create's index, its `code_ref`, the canonical field-map bytes, and the sorted signatory/observer sets into a 64-char hex `contract_id`, replacing the old `"{offset}#{index}"` scheme.
