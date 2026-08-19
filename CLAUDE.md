# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Goal

`alt-canton` is an **alternative implementation of the Canton ledger model** built in **Rust**, using **Neo4j** as the underlying store. The Canton ledger model describes a multi-party, privacy-aware distributed ledger: contracts, parties, sub-transactions, and the causality/authorization rules that govern how transactions commit across participants. This project re-implements that model. From Layer 3 onward it runs as **independent OS processes** — participant nodes and a synchronizer — communicating over a **real gRPC transport**; that transport is deliberately minimal and local (plaintext localhost, no TLS/auth/service-discovery/production hardening). The focus remains the Canton **ledger model**, not a production networking stack.

The graph database choice is central: Canton's data (contracts, their creation/archival, exercise trees, and the causal ordering between them) is naturally a directed graph, and Neo4j is intended to make that structure explicit rather than encoding it in relational tables.

## Key Decisions

- **Multi-crate Cargo workspace** — the codebase is split into focused crates (domain model, graph store, etc.) rather than a single crate. See Architecture Notes as the split solidifies.
- **`neo4rs` with a typed query layer** — Neo4j access goes through the `neo4rs` async driver, wrapped in a typed query layer so callers work with domain types rather than raw Cypher strings and untyped rows. Cypher is confined to that layer.

## Status

**Greenfield — no code exists yet.** This CLAUDE.md is a starting point. As the project takes shape, update the sections below with real commands and architecture; do not leave stale placeholders.

## Commands

_To be filled in once the Cargo workspace and Neo4j setup exist. Expected shape:_

- Build: `cargo build`
- Test (all): `cargo test`
- Test (single): `cargo test <test_name>` (add `-- --nocapture` to see stdout)
- Lint: `cargo clippy --all-targets` and `cargo fmt`
- Neo4j: likely run via `docker` / `docker compose` for local development

When these are established, replace this section with the exact, verified commands.

## Architecture Notes

As the design solidifies, document here the "big picture" that spans multiple files — in particular:

- **Ledger model mapping**: how Canton concepts (contracts, parties, transactions, sub-transactions/exercise nodes, keys) map onto Neo4j nodes, relationships, and properties.
- **Causality & authorization**: where the rules that determine valid transaction commit ordering and authorization live, and how they are enforced against the graph.
- **Rust ↔ Neo4j boundary**: the crate(s) that own the graph connection, query construction (Cypher), and the domain types that wrap raw graph results.
- **Workspace layout**: the responsibility of each crate once the workspace is split.

**Storage topology (settled in Layer 3, 3b).** No single authoritative graph
exists. Each participant process owns its own Neo4j database. It stores only the
sub-DAG its hosted parties witness, which is its parties' projection of the
ledger. The global ledger is the union of those projections, and no process holds
it. Layers 1 and 2 assumed one shared graph, so read their docs with that in
mind.

`altcanton-view` owns a participant's store and the project → validate → apply
pipeline. It reuses `altcanton-store` for the Neo4j connection, the graph schema,
and snapshot reads, so both layers write the same node and edge shapes.

## Reference

For Canton ledger model semantics, the authoritative source is the Daml/Canton documentation and the Canton ledger model spec. Prefer grounding domain decisions in those definitions over ad hoc interpretations.
