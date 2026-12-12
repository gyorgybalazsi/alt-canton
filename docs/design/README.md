# Design documents

Every piece of alt-canton was designed in writing before it was built. A design states the
problem, reads how Canton solves it (naming the Canton file and revision), proposes a solution,
and lists the decisions it needs; the project's owner made each decision before the build began.
The documents are kept as records of why things are the way they are. The
[book](../book/src/SUMMARY.md) describes how they behave today: where a design and the book
disagree, the book and the code are current, and the design shows what was decided at the time.

The designs live in two folders. Since December 2026 a design is named after its GitHub issue,
`docs/design/<issue>-<short-name>.md`. Earlier ones are dated, under
[`docs/superpowers/specs/`](../superpowers/specs/), and their step-by-step build plans are under
[`docs/superpowers/plans/`](../superpowers/plans/).

**Section signs.** A bare `§N` anywhere in the repository, code comments included, names a section
of the [3d design](../superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md),
the confirmation protocol.

## By issue

| Design | Subject | Status | Book chapter |
|---|---|---|---|
| [#128](128-relay-retention.md) | When the Solana relay may delete a batch | Built | [Ordering on Solana](../book/src/pieces/solana-ordering.md) |
| [#245](245-assign-only-reassignment.md) | Finishing a contract stuck in transit | Built | [Reassignment](../book/src/pieces/reassignment.md) |
| [#254](254-pruning.md) | Pruning a participant's history, gated by ACS commitments | Built | [Pruning](../book/src/pieces/pruning.md) |
| [#260](260-read-api.md) | A read API and typed submission results | Built | [Reading the ledger](../book/src/pieces/read-api.md) |
| [#264](264-interfaces.md) | Interfaces in the contract language | Built | [Interfaces](../book/src/pieces/interfaces.md) |
| [#270](270-smart-contract-upgrading.md) | Smart contract upgrading | U1 to U5 built, except cross-package translation (#366); U6, U7 and consent are issue #332 | [Upgrading contract code](../book/src/pieces/upgrading.md) |
| [#284](284-choice-self.md) | A choice body that knows its own contract id | Built | [Smart contracts in WASM](../book/src/concepts/contracts.md) |
| [#285](285-crypto-agility.md) | Crypto agility and post-quantum readiness | Partly built; the rest is issue #306 | [Party keys and signing](../book/src/pieces/party-keys.md) |
| [#300](300-surrealdb-contracts.md) | SurrealDB functions as a contract language | Investigation report; not adopted | none |
| [#315](315-runtime-party-allocation.md) | Allocating parties and uploading packages at runtime | Mostly built; issue #315 is open | [Allocating parties](../book/src/pieces/party-allocation.md), [Uploading packages](../book/src/pieces/package-upload.md) |
| [#316](316-explicit-disclosure.md) | Explicit disclosure | Built | [Using a contract you do not see](../book/src/pieces/explicit-disclosure.md) |
| [#317](317-api-auth.md) | Authenticating the participant and admin APIs | Built | [Authentication](../book/src/pieces/authentication.md) |
| [#372](372-party-expressions.md) | Expressions in the party shorthands | Stage S1 built; issue #372 is open | [Contract language](../book/src/reference/contract-language.md) |

[`2026-07-11-wasm-boundary-vs-polyglot-canton.md`](2026-07-11-wasm-boundary-vs-polyglot-canton.md)
compares the WebAssembly boundary with Digital Asset's Polyglot Canton white paper.

## Earlier designs, by date

All of these are built.

| Design | Subject | Book chapter |
|---|---|---|
| [Layer 1](../superpowers/specs/2026-07-04-altcanton-layer1-design.md) | The core ledger model and the graph store | [The Canton ledger model](../book/src/concepts/ledger-model.md) |
| [Layer 2](../superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md), [payloads and conformance](../superpowers/specs/2026-07-12-altcanton-layer2-payload-identity-conformance-design.md), [conformance](../superpowers/specs/2026-07-13-altcanton-conformance-design.md) | The WebAssembly boundary and the interpreter | [Smart contracts in WASM](../book/src/concepts/contracts.md) |
| [3a](../superpowers/specs/2026-07-14-altcanton-layer3-node-transport-skeleton-design.md), [3b](../superpowers/specs/2026-07-14-altcanton-layer3-3b-per-participant-views-design.md), [3c](../superpowers/specs/2026-08-23-altcanton-3c-submission-service-design.md), [3d](../superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md) | Separate processes, per-participant stores, the submission service, and the confirmation protocol | [Life of a transaction](../book/src/architecture/transaction-lifecycle.md) |
| [Verdict privacy](../superpowers/specs/2026-09-08-altcanton-verdict-privacy-design.md), [tolerated inputs](../superpowers/specs/2026-09-10-altcanton-tolerated-inputs-after-verdict-design.md) | Refinements of 3d | [Life of a transaction](../book/src/architecture/transaction-lifecycle.md) |
| [Payload encoding](../superpowers/specs/2026-08-22-altcanton-payload-encoding-design.md), [nested values](../superpowers/specs/2026-12-01-altcanton-nested-payload-values-design.md) | Values across the WebAssembly boundary | [Smart contracts in WASM](../book/src/concepts/contracts.md) |
| [Party sets](../superpowers/specs/2026-08-19-altcanton-nonempty-party-sets-design.md), [dispatch codegen](../superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md), [typed code ref](../superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md), [template identity](../superpowers/specs/2026-08-21-altcanton-template-identity-design.md), [cross-package](../superpowers/specs/2026-08-21-altcanton-cross-package-design.md), [error channel](../superpowers/specs/2026-08-21-altcanton-error-channel-design.md), [guest workspace](../superpowers/specs/2026-09-13-altcanton-guests-in-root-workspace-design.md), [boilerplate](../superpowers/specs/2026-12-04-altcanton-contract-boilerplate-design.md), [Daml-LF gaps](../superpowers/specs/2026-12-04-altcanton-daml-lf-authorization-gaps-design.md), [overflow](../superpowers/specs/2026-12-02-altcanton-overflow-guarantee-design.md) | The contract language | [Contract language](../book/src/reference/contract-language.md) |
| [Solana ordering](../superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md) | A synchronizer's order on a Solana chain | [Ordering on Solana](../book/src/pieces/solana-ordering.md) |
| [2a](../superpowers/specs/2026-09-26-altcanton-2a-plural-ordering-authority-design.md), [router](../superpowers/specs/2026-12-03-altcanton-synchronizer-router-design.md) | Several synchronizers, and the router | [Several synchronizers](../book/src/pieces/several-synchronizers.md) |
| [2c](../superpowers/specs/2026-09-27-altcanton-2c-reassignment-design.md) | Reassignment | [Reassignment](../book/src/pieces/reassignment.md) |
| [Piece 3](../superpowers/specs/2026-09-27-altcanton-topology-ledger-design.md) | The topology ledger | [The topology ledger](../book/src/pieces/topology.md) |
| [Piece 4](../superpowers/specs/2026-09-27-altcanton-piece-4-order-time-conflicts-design.md) | Conflict detection at order time | [Order-time conflicts](../book/src/pieces/order-time-conflicts.md) |
| [Piece 5](../superpowers/specs/2026-09-27-altcanton-piece-5-party-keys-design.md) | Keys and signatures for parties | [Party keys and signing](../book/src/pieces/party-keys.md) |
| [Piece 6](../superpowers/specs/2026-11-30-altcanton-multi-host-parties-design.md) | Multi-host parties and thresholds | [Multi-host parties](../book/src/pieces/multi-host-parties.md) |
| [ACS commitments](../superpowers/specs/2026-11-14-altcanton-acs-commitments-design.md) | Fork detection between participants | [ACS commitments](../book/src/pieces/acs-commitments.md) |
| [Ledger time](../superpowers/specs/2026-12-02-altcanton-ledger-time-design.md) | A time contracts can read | [How contracts tell the time](../book/src/theory/ledger-time.md) |

## Readings of Canton

Before a design adopted a part of Canton, we read Canton's code and wrote down what it does:
[reassignment](../superpowers/specs/2026-09-26-altcanton-canton-reassignment-reading.md),
[topology management](../superpowers/specs/2026-09-27-altcanton-canton-topology-reading.md) and
[signatures and party keys](../superpowers/specs/2026-10-02-altcanton-canton-party-keys-reading.md).
The [multi-domain review](../superpowers/specs/2026-09-20-altcanton-multi-domain-review.md) checks
the high-level design against the code.
