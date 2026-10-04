# Design documents

Every feature in alt-canton went through a written design before any code, and those designs live in the repository. This page indexes them. The chapters of this book summarise how things work now; the designs record why, what alternatives were weighed, and which Canton behaviour each decision follows or departs from. Where a design and the code disagree, the code is current and the design records the intent at the time.

Every `§N` reference in the code and in this book names a section of the [3d confirmation and mediator design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md).

## Layer 1: the core ledger model and graph store

- [Layer 1: Core Ledger Model + Graph Store](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md) (2026-07-04)

## Layer 2: WASM execution

- [Layer 2: WASM Execution Boundary + Interpreter](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md) (2026-07-11)
- [Layer 2 completion: Typed Payloads, Content-Addressed Identity, Conformance](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-12-altcanton-layer2-payload-identity-conformance-design.md) (2026-07-12)
- [Layer 2 conformance: re-interpretation check (Plan B)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-13-altcanton-conformance-design.md) (2026-07-13)
- [Non-empty party sets (make an unwitnessed contract unrepresentable)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-19-altcanton-nonempty-party-sets-design.md) (2026-08-19)
- [Guest dispatch codegen (derive the table from the types)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md) (2026-08-20)
- [A typed `CodeRef` (one string becomes two fields)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md) (2026-08-20)
- [The cross-package authoring pattern — design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-21-altcanton-cross-package-design.md) (2026-08-21)
- [The error channel on the guest exports — design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-21-altcanton-error-channel-design.md) (2026-08-21)
- [Declare a package's module once, derive every name](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md) (2026-08-21)
- [The payload encoding — typed values across the WIT boundary](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-22-altcanton-payload-encoding-design.md) (2026-08-22)
- [Guest Crates in the Root Workspace — Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-13-altcanton-guests-in-root-workspace-design.md) (2026-09-13)

## Layer 3: participants, synchronizer and confirmation

- [Layer 3 (3a): Multi-process node + transport skeleton with total-ordered sequencing](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-14-altcanton-layer3-node-transport-skeleton-design.md) (2026-07-14)
- [Layer 3 (3b): Partial per-participant views (projection as stored state)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-14-altcanton-layer3-3b-per-participant-views-design.md) (2026-07-14)
- [Layer 3, sub-project 3c — the participant submission service](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-23-altcanton-3c-submission-service-design.md) (2026-08-23)
- [Layer 3, sub-project 3d — the confirmation protocol and the mediator](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md) (2026-08-24)
- [Verdict Privacy Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-08-altcanton-verdict-privacy-design.md) (2026-09-08)
- [Tolerated Inputs After the Verdict — Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-10-altcanton-tolerated-inputs-after-verdict-design.md) (2026-09-10)

## Ordering on Solana

- [Solana ordering design — the synchronizer's order moves onto a chain](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md) (2026-09-12)

## Pieces 2 to 5

- [Multi-domain review — the high-level design against the code](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-20-altcanton-multi-domain-review.md) (2026-09-20)
- [Piece 2a — the ordering authority becomes plural](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-26-altcanton-2a-plural-ordering-authority-design.md) (2026-09-26)
- [Canton's reassignment protocol — a reading for 2c](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-26-altcanton-canton-reassignment-reading.md) (2026-09-26)
- [Piece 2c — reassignment between domains](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-2c-reassignment-design.md) (2026-09-27)
- [Canton's topology management — a reading for piece 3](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-canton-topology-reading.md) (2026-09-27)
- [Piece 3 — the topology ledger](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-topology-ledger-design.md) (2026-09-27)
- [Piece 4: conflict detection at order time](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-4-order-time-conflicts-design.md) (2026-09-27)
- [Canton's signatures and party keys — a reading for piece 5](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-10-02-altcanton-canton-party-keys-reading.md) (2026-10-02)
- [Piece 5: keys and signatures for parties](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-5-party-keys-design.md) (2026-09-27)

## Background notes

- [Ledger-Model Foundations (living notes)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/theory/ledger-model-foundations.md)
- [alt-canton Layer 2 WASM boundary vs. DA's Polyglot Canton whitepaper](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md)
- [Cypher queries for the Layer 2 demo](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/demo-cypher.md)
- [Sabotage table](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/sabotage.md)

## Implementation plans

Each design was built from one or more plans, kept under [`docs/superpowers/plans/`](https://github.com/gyorgybalazsi/alt-canton/tree/main/docs/superpowers/plans). A plan breaks a design into numbered tasks; `Task N` in a commit or comment names a plan's task. The history of what each change did, and the measurements behind it, is in [`CHANGELOG.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/CHANGELOG.md) and in each pull request's description.
