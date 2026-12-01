# alt-canton — Layer 1: Core Ledger Model + Graph Store

**Status:** In review (drafted 2026-07-04)
**Scope:** First sub-project of the alt-canton ledger. Later layers are out of scope (see Non-Goals).

## 1. Purpose

`alt-canton` is an alternative implementation of the Canton ledger model, written in Rust with Neo4j as the authoritative store and Rust→WASM modules as smart contracts.

It is built to eventually become a **real, usable ledger that runs actual workloads** — not a throwaway prototype or a research demo. That intent sets the bar: design decisions are made for production-grade rigor (clear component boundaries, atomic commits, an explicit validation engine, a load-bearing correctness suite) and follow a layered roadmap toward a full ledger. It does *not* mean the current code is production-ready — this spec is Layer 1 of four — and it does not commit to specific scale or SLAs. The Neo4j-as-authoritative-store and WASM-contract choices are still bets that the early layers are meant to prove out.

This spec covers **Layer 1: the core ledger model and graph store**. Layer 1 defines the ledger-model rules and can answer, deterministically, one question: *given a committed graph state G, is transaction T a legal extension of it?* — and, if so, commit T. It is the foundation every later layer builds on, and it is where the graph-database bet is proven: the Canton ledger's causal partial order is represented directly as a Neo4j graph rather than encoded into tables.

**Layer 1 does not own the transaction-request lifecycle.** Deciding request admission and ordering, and — critically — resolving *conflicts* (two individually-valid requests that both consume the same active contract, where consensus must pick a winner) is the job of the **consensus / multi-participant synchronization layer** (Layer 3). That layer *invokes* Layer 1's rules; the rules are defined once, here, not duplicated. The clean line is concurrency: Layer 1 validates against a *given* state deterministically; it cannot and does not decide *which* state, or which of two competing transactions wins.

Layer 1 also does **not** execute smart contracts and does **not** model contract state. It receives a pre-formed, typed ledger update, checks it against a given committed graph, and applies it atomically.

## 2. The System This Fits Into

The full ledger decomposes into layers, each its own spec/plan/implementation cycle:

1. **Core ledger model + graph store** — *this spec*.
2. **Command processing / WASM execution** — runs Rust→WASM smart contract code to produce ledger updates; home of the deferred *conformance* check. Owns the **typed payload model** (templates/choices define typed fields and arguments) and must choose the **canonical serialization** of payloads — JSON is adequate for Layer 1 storage, but a deterministic/canonical encoding will likely be wanted here and is a prerequisite for content-addressed `contract_id`s (§12 #1). Layer 1 only stores the serialized bytes opaquely (§3).
3. **Consensus / multi-participant synchronization** — owns the transaction-request lifecycle: request admission, global/commit ordering, cross-node causality, and conflict resolution among competing requests. Invokes Layer 1's ledger-model rules rather than redefining them.
4. **Client API** — a Ledger-API-like submission/streaming surface.

### WASM host/guest communication model

Layer 2 runs smart contract code as sandboxed WASM guests. The **host↔guest communication model is the one implemented in `/Users/gyorgybalazsi/wasm`** and is adopted as-is:

- **WebAssembly Component Model** with a **WIT contract** (`.wit`) declaring the typed host/guest interface once. `cargo component` generates the guest-side glue; Wasmtime's `bindgen!` macro generates the host-side glue. Rich, typed data crosses the boundary with no hand-written marshalling — there is no passing of raw pointers/lengths.
- **Sandbox per invocation:** no ambient capabilities (a guest gets only the imports the host explicitly links), fuel metering (a runaway guest traps instead of pinning a core), a memory ceiling via `StoreLimits`, and a fresh `Store` per call so no state leaks between invocations.
- **Guests are interchangeable:** any component honoring the WIT contract is a valid smart contract, regardless of source language.

This matters to Layer 1 because the guest's output — the typed transaction (§3) — must be expressible across this Component-Model boundary. The concrete WIT signature for a smart contract (what a guest exports to emit a transaction) is defined with the Layer 2 spec; Layer 1 only requires that its transaction type round-trips through it.

### Relationship to `event-graph-indexer`

The `canton-toolbox/event-graph-indexer` tool is an **observer**: it streams already-validated transactions out of a real Canton ledger and materializes them as a Neo4j event graph. `alt-canton` reuses that **event-graph representation** but inverts the role — it is the *authoritative* ledger, so it must validate an update before writing it, and it mints its own identifiers rather than receiving them from Canton.

**Decision:** reuse the indexer's graph schema and Cypher patterns as the authoritative reference, but implement `alt-canton` fresh in its own crates. There is no cross-repo code dependency.

## 3. Core Model

The model is **append-only**. There is no mutable state anywhere.

- **A contract is an immutable event.** A contract *is* a `Created` event node. Once written it never changes. There is no separate "contract state" to store, mutate, or serialize.
- **Archival is a relationship, not a mutation.** A contract becomes archived when a `CONSUMES` edge is added from an `Exercised` node to its `Created` node. An **active contract** is a `Created` node with no incoming `CONSUMES` edge. The entire contract lifecycle is: *node exists* (created) → *edge added* (archived).
- **Contract *code* is not a contract *instance*.** A contract instance is the `Created` event above. Smart contract **code** — templates and the choices defined on them — is a separate Rust→WASM artifact that lives in Layer 2. The `template_name` / code-reference on a `Created` node is the pointer from an instance back to the code that produced it.
- **A choice body is a monad-like ledger-update computation, not a pure function.** Following Daml's `Update` monad (Haskell `do`-notation), a choice body *composes* ledger operations — create, exercise, fetch — sequentially into a *description* of ledger effects; building that description is pure, and the engine interprets it against ledger state to yield a transaction. Rust is not a functional language, so a firm Layer 2 design requirement is that the Rust smart-contract API give choice bodies this same **composable, `do`-block-style sequencing of ledger updates** — not a raw "emit graph writes" API — with the two properties that make it monadic:
  - **Bind (data dependency):** the return value of one update can be fed into a subsequent update — e.g. `let cid = create(...); exercise(cid, ...)` — so updates chain, not merely accumulate.
  - **All-or-nothing failure:** if any update in the chain fails, the whole composed update fails; there is no partial transaction.

  Interpreting a choice body (Layer 2) is what produces the transaction — the typed graph additions defined below. Layer 1 never runs contract code; it only receives the interpreted transaction, validates it against a given state, and applies it.
- **Arguments are typed at Layer 2, opaque-serialized at Layer 1.** `create_arguments` (on `Created`) and `choice_argument` (on `Exercised`) are *typed* values in the smart contract code — a template is a Rust struct with typed fields, and a choice takes a typed argument. Layer 1 receives them already serialized and stores them opaquely as node properties (the Layer-1 implementation uses a JSON string — a storage detail, **not** a claim that payloads are untyped). Layer 1 never looks inside them: the validation checks read only the relationship structure — including the party-role edges (§5, `SIGNATORY`/`OBSERVER`/`ACTED`/`CHOICE_OBSERVER`) — never the argument contents. The typed payload model and the canonical serialization format belong to Layer 2 (see §2).

### The transaction (central artifact)

A **ledger update** is a typed value describing graph additions:

- New `Created`, `Exercised`, and `Fetched` event nodes (with their properties).
- `ACTION` edges from the new `Transaction` to its root events.
- `CONSEQUENCE` edges among the new events (parent `Exercised` → child event) — these carry the transaction-tree structure directly.
- `TARGET` edges (from a new `Exercised` or `Fetched`) and `CONSUMES` edges (from a consuming `Exercised`) onto `Created` nodes that are either **pre-existing** (from earlier transactions) or **created earlier within this same transaction** (create-then-use).
- `REQUESTED` edges from each submitting `Party` to the new `Transaction` — the transaction carries its requesters/submitters, which Layer 1 trusts (like the party-role edges).

This typed representation is simultaneously (a) what Layer 2 produces by interpreting a choice body, (b) what Layer 1 validates, and (c) the input to the neo4rs typed query layer that commits it. It is the single most important type in the system. Because Layer 2 produces it in a WASM guest, the type must round-trip across the Component-Model boundary described in §2. Its all-or-nothing nature is honored end-to-end: the `Update` chain fails atomically in Layer 2, and Layer 1's commit (§9) is a single atomic write.

## 4. Ordering: Partial-Order Causality DAG

Layer 1 models a **partial order**, not a single global sequence. Causality emerges from the graph: an `Exercised` or `Fetched` node's `TARGET`/`CONSUMES` edge points to a `Created` node written by some earlier `Transaction`; that establishes a happens-before edge between transactions. The committed ledger is therefore a causal DAG.

`offset` remains as an assigned **identifier** on `Transaction` nodes (carried over from the indexer schema), but it is *not* the ordering authority — the causal edges are. A single global total order is deferred to the multi-participant synchronization layer.

> **Terminology — "causal DAG".** *Directed Acyclic Graph of causal (happens-before) dependencies.*
> - **Directed:** edges mean "A must come before B." An `Exercised` event depends on the `Created` node it targets/consumes, which was written by an earlier transaction — *the exercise depends on the create*.
> - **Causal:** an edge is causal precedence — a later event could only happen because an earlier one did (a contract must exist before it is exercised or archived).
> - **Acyclic:** following the arrows never loops back. A transaction cannot depend on a contract that does not yet exist, and a create cannot come from a transaction that depends on that create — a cycle would make "happens-before" self-contradictory. This is the acyclicity check in §7.1.
> - **DAG, not a sequence:** two transactions with no shared history are **concurrent** — incomparable in the partial order; nothing forces one before the other. A total order would invent an ordering that the ledger does not actually require.
> - **DAG, not a tree:** a transaction may depend on many prior contracts, and a contract may feed many later transactions — nodes have multiple parents and children, which a tree forbids.
>
> Note there are **two** structures layered in the graph: the *within-transaction tree* (`ACTION`/`CONSEQUENCE` edges — one transaction's action hierarchy) and the *cross-transaction causal DAG* (dependencies through shared contracts). "The ledger is a causal DAG" refers to the second.

## 5. Graph Schema

Reused from `event-graph-indexer`, implemented fresh. The transaction-tree preorder encoding (`node_id`, `last_descendant_node_id`) is **dropped** — in a graph-native ledger the tree is the `CONSEQUENCE` edges.

### Nodes

| Label | Key properties |
|-------|----------------|
| `Transaction` | `offset` (the assigned transaction identifier — semantics per §12 #1) |
| `Created` | `contract_id`, `template_name` (WASM code reference), `create_arguments` (typed data), `offset` |
| `Exercised` | `choice_name`, `choice_argument` (typed data), `offset` |
| `Fetched` | `offset` |
| `Party` | `party_id` |

`template_name` becomes a **code reference** (WASM module id / code hash) identifying the contract code that emitted the event, so Layer 2 can locate it. (The property name is retained from the indexer schema; it now holds a code reference, not a template name — a rename to `code_ref` is a candidate, deferred to keep schema churn low.)

**`Fetch` actions are first-class events.** A fetch reads a contract without archiving it, modeled as a `Fetched` node with a `TARGET` to the fetched `Created` and `ACTED` edges to the fetching parties (no `CONSUMES`, no consequences). This makes **fetch consistency** (a fetch targets an active contract) and **fetch divulgence** (the fetched contract is disclosed to the fetch's informees) enforced/recorded at Layer 1. Key-lookup (`NoSuchKey`) actions remain out of scope, since keys are excluded (§10).

**Edges are the single source of truth for links.** An event's target contract is the `TARGET` edge — there is no duplicated `target_contract_id` property — and an exercise is consuming *iff* it has a `CONSUMES` edge, so there is no separate `consuming` flag. This mirrors the party-set decision: relationships, not properties, carry structure. **Within-transaction action order** (needed to make "created *earlier* in the same transaction" meaningful, since Neo4j relationships are unordered) is carried by the `index` property on `ACTION` and `CONSEQUENCE` edges; the ledger-model action order is the tree preorder under those indices.

### Relationships

| Type | From → To | Meaning |
|------|-----------|---------|
| `ACTION` | `Transaction` → `Created`/`Exercised`/`Fetched` | Root-level events of the transaction; carries an `index` property giving root-action order |
| `CONSEQUENCE` | `Exercised` → `Created`/`Exercised`/`Fetched` | Child event produced by an exercise (the tree); carries an `index` property giving child order |
| `TARGET` | `Exercised`/`Fetched` → `Created` | The contract being exercised or fetched |
| `CONSUMES` | `Exercised` → `Created` | The contract archived by a consuming exercise |
| `REQUESTED` | `Party` → `Transaction` | Party that requested the transaction |
| `SIGNATORY` | `Created` → `Party` | Signatory of the contract (authorizes create/archive; stakeholder) |
| `OBSERVER` | `Created` → `Party` | Observer of the contract (non-authorizing stakeholder) |
| `ACTED` | `Exercised`/`Fetched` → `Party` | Acting party of the exercise or fetch (required authorizer) |
| `CHOICE_OBSERVER` | `Exercised` → `Party` | Observer of the exercise (witness, non-controlling) |

### Party roles: signatories, observers, and controllers

**Semantics.** *Signatories* authorize a contract's creation and its archival, and are stakeholders (required authorizers of `Create`). *Observers* are stakeholders who only see the contract; they authorize nothing. *Choice controllers* are the actors who may exercise a choice (required authorizers of `Exercise`). *Choice observers* witness an exercise without controlling it.

**Required-authorizer sets are non-empty.** A create carries at least one signatory. An exercise and a
fetch each carry at least one actor. `docs/theory/ledger-model-foundations.md` §1 states the signatory
half as a premise. Its covering argument uses that premise: a contract with no signatory lies inside no
party's projection. The rule is enforced by the type `altcanton_model::NonEmpty`, not by a validation
check. It therefore holds at every construction boundary. Observers and choice observers may be empty,
because a contract with no observer is normal.

**Computed by Layer 2, trusted by Layer 1.** In Daml these are expressions over the contract's `Party`-typed fields (and, for controllers, the choice argument) — e.g. `signatory issuer`, `controller newOwner`. In alt-canton they are computed by **Layer 2 contract code**: the WASM module exposes pure functions the interpreter calls while producing a transaction —

- per template: `signatories(args) -> {Party}`, `observers(args) -> {Party}`
- per choice: `controllers(args, choice_arg) -> {Party}`, optionally `choice_observers(args, choice_arg) -> {Party}`

Their results are **recorded on the emitted transaction as party-role edges** (`SIGNATORY`/`OBSERVER` from `Created`→`Party`; `ACTED` = the acting controllers and `CHOICE_OBSERVER` from `Exercised`→`Party`). Layer 1 does not run WASM, so it **consumes these party sets as trusted data**; that they *match what the code computes* is **conformance**, which is Layer 2's responsibility (§8). This resolves open point §12 #2: the party sets travel on the transaction and Layer 1 trusts them.

**How Layer 1 uses them.**
- *Authorization (§7.2):* required authorizers of a `Create` = its `SIGNATORY` parties; of an `Exercise` = its `ACTED` parties.
- *Projection (§7.3):* **stakeholders = `SIGNATORY` ∪ `OBSERVER`**; informees of a create = its stakeholders, of an exercise = stakeholders(target) ∪ actors (`ACTED`) ∪ choice-observers (`CHOICE_OBSERVER`), with witnesses propagating down the tree. Layer 1 **derives** informees by following these edges — nothing extra to store.

**Representation — edges to `Party` nodes (decided).** Party sets are stored as relationships — `SIGNATORY`/`OBSERVER` from `Created`→`Party`, and `ACTED` (the exercise's actors) and `CHOICE_OBSERVER` from `Exercised`→`Party` (see the relationships table above) — not as string-list properties. Projection and "every contract where P is a stakeholder" are then edge traversals, matching the graph-native bet. This diverges deliberately from the `event-graph-indexer`, which stores these as display properties; alt-canton needs them traversable for the projection check (§7.3).

## 6. Crate Architecture (ports & adapters)

The hybrid validation strategy maps onto a ports-and-adapters split, which keeps the rule engine testable without a database.

| Crate | Responsibility | Depends on |
|-------|----------------|------------|
| `altcanton-model` | Typed transaction (graph-mutation) types, event and relationship types, identifiers. Pure; no I/O. | — |
| `altcanton-validation` | Rule engine: consistency, authorization, projection. Defines the `LedgerStore` **port trait** for the graph facts it needs. No neo4rs. | `model` |
| `altcanton-store` | neo4rs-backed typed query layer; **implements `LedgerStore`**; Cypher reachability queries and the atomic commit. | `model`, `neo4rs` |
| `altcanton-ledger` | Orchestration: `validate_and_commit(transaction) -> Result<Committed, Rejection>` — check the transaction against the *current* committed state and, if valid, commit atomically. This is the local check+commit path (used by Layer 1's conformance tests and, later, by a participant after consensus); it is **not** the request-admission gate, which is the consensus layer. | all above |
| `altcanton-testkit` | Shared proptest generators + ledger-model example fixtures; an in-memory fake `LedgerStore`. | `model` |

The key seam is the **`LedgerStore` port trait**, defined in `validation` and implemented in `store`. It exposes the graph-native operations validation needs (active-contract lookup, causal reachability, witness/stakeholder closure) as Cypher behind the trait. Property tests drive `validation` against the in-memory fake; the real Cypher traversals are exercised in `store` integration tests.

## 7. Validation (hybrid: Cypher reachability + Rust rules)

Given a proposed transaction **and a given committed graph state**, Layer 1 runs two **validity checks** — consistency (§7.1) and authorization (§7.2) — and **computes** each party's **projection** (§7.3), the privacy view. Reachability/causality facts are gathered via Cypher through the `LedgerStore` port; the decision logic runs in Rust over the returned facts and the typed transaction. All are deterministic functions of the transaction and the committed state — they do not resolve concurrency between competing transactions, which is the consensus layer's job (§1, §10). **Validity (accept/reject) rests on consistency and authorization only; projection is a disclosure computation, not a rejection gate** (§7.3).

### 7.1 Consistency

- Every `TARGET` and `CONSUMES` edge must reference a `Created` node that is **active** — either in the given committed state, or created **earlier in this transaction's action preorder** (§4) and not yet consumed within it (no incoming `CONSUMES`). `TARGET` covers both exercises and fetches, so a **fetch** also requires an active target.
- No contract is consumed more than once — neither against the given committed graph nor twice within the same transaction.
- **Acyclicity** of the cross-transaction causal DAG is structurally guaranteed (a transaction references only already-committed contracts and its own new ones, so no cycle can form); it is asserted as a post-commit invariant (§11 #4) rather than a check that well-formed input could fail.

This detects a transaction that is invalid against the given state. It does **not** resolve the case of two *individually-valid* transactions that both consume the same active contract — picking a winner requires cross-participant agreement and belongs to the consensus layer.

### 7.2 Authorization

A Rust walk over the transaction's `CONSEQUENCE` tree:

- Root events are authorized by the requesting parties (`REQUESTED`).
- A consequence event is authorized by the `SIGNATORY` parties of its parent's target contract together with the exercising `ACTED` parties.
- Each event's **required authorizers must be present** among the authorizers in scope at that point in the tree. Precisely (Canton's rule): the authorization context of a root is the `REQUESTED` parties; the context of an exercise's consequences is `SIGNATORY`(target) ∪ `ACTED`(exercise), **and nothing inherited from above**; an action is well-authorized iff its required authorizers (`Create` → `SIGNATORY`; `Exercise`/`Fetch` → `ACTED`) are a subset of the context in force at that node.

  **Amended 2026-11-30.** This sentence used to say that descending into an exercise *adds* `SIGNATORY`(target) ∪ `ACTED`(exercise) to the scope, which made the scope cumulative, and it called that the Daml rule. It was not, and it contradicted the two bullets above it. Canton's ledger model (docs.canton.network, "Integrity", "Authorization context", read 2026-11-30) gives a consequence the context of its parent alone. The 3d design's §19, point 20, records the change.

The source of each event's *required* authorizers (supplied by Layer 2 vs. derived) is an open point for the plan — see §12.

### 7.3 Privacy / Projection

Projection is a **disclosure computation**, not a validity gate — a well-formed transaction is never *rejected* for projection reasons (privacy concerns what each party sees, not whether the transaction is legal).

- For each party, compute its **projection** via graph traversal: the informees of a create are its stakeholders (`SIGNATORY` ∪ `OBSERVER`); of an exercise, `SIGNATORY`(target) ∪ `ACTED` ∪ `CHOICE_OBSERVER`; of a **fetch**, `SIGNATORY`(target) ∪ `ACTED`. A party **witnesses** an action if it is an informee of that action or of an ancestor in the `CONSEQUENCE` tree — this is where divulgence arises, and a fetch is a primary divulgence source (it discloses the fetched contract to its informees and to witnesses up the tree).
- That each party's computed view matches the ledger-model P-reduction (including divulgence) is asserted as a **soundness property** verified by tests (§11 #3), not enforced as a commit-time rejection.

## 8. Conformance to the Canton Ledger Model Requirements

The Daml/Canton ledger model defines a valid shared ledger by three integrity conditions — **consistency**, **conformance**, and **authorization** — plus a **privacy** property expressed as per-party **projection** (local ledgers). This section states each requirement (per the ledger-model spec) and exactly how alt-canton fulfills it, so the mapping is explicit rather than implied by §7.

| Ledger-model requirement | Definition (paraphrased from the spec) | How alt-canton Layer 1 fulfills it |
|--------------------------|----------------------------------------|------------------------------------|
| **Consistency — per contract** | For every action on a contract `c`: `c` is created before (or by) the action; no action happens before `c`'s create; no action happens after a consuming exercise of `c`. (Prevents double-spend / use-after-archive.) | **§7.1.** Every `TARGET`/`CONSUMES` must reference a `Created` that **exists** and is **active** (no incoming `CONSUMES`); no contract consumed twice; the causal DAG stays **acyclic** so "before/after" is well-defined. Answered by graph reachability. **Fulfilled.** |
| **Conformance** | Every top-level action on the ledger is a member of the contract model `M` — i.e., the transaction is the result of a *valid interpretation* of the contract code. | **Deferred to Layer 2.** Here `M` is the set of actions the Rust→WASM contract code can produce; conformance = interpreting that code. Layer 1 does not run contract code (§1), so it trusts the transaction's structure and defers conformance to the WASM execution layer. |
| **Authorization** | Required authorizers: a **Create** needs the contract's **signatories**; an **Exercise** or **Fetch** needs its **actors**. A commit is **well-authorized** iff every subaction is authorized by at least its required authorizers — top-level actions by the requesters, and every exercise consequence by the signatories of the target contract *and* the actors of the exercise. | **§7.2.** Rust walk over the `CONSEQUENCE` tree: root events authorized by `REQUESTED` parties; each consequence authorized by the target `Created`'s `SIGNATORY` parties + the exercising `ACTED` parties; every event's required authorizers must be present. Create→signatories and Exercise→actors map to `SIGNATORY` / `ACTED` edges directly. **Fulfilled** (the *source* of required-authorizer metadata is an open point — §12). |
| **Privacy — projection / local ledger** | A party sees only its projection (the *P-reduction*) of the shared causality graph: keep actions where the party is a stakeholder-informee, drop the rest. Non-stakeholder witnesses need not order those actions. | **§7.3.** Per-party projection computed by graph traversal (informees = stakeholders + witnesses per event); the materialized causal DAG (§4) is the shared causality graph, and projection is a graph reduction over it. **Fulfilled.** |

Two model-level notes:

- **Causality is structural, not clock-based.** Canton's protocol tracks this same causality with privacy-aware **vector clocks** because its participants each hold only a *partial* view and lack the global causality graph. alt-canton **materializes the full causal DAG** in Neo4j, so causality is answered by reachability queries and vector clocks are unnecessary at Layer 1. (They may re-appear as a design option at Layer 3, where partial per-participant views coordinate across synchronizers.)
- **Validity vs. agreement.** The three integrity conditions are deterministic functions of a transaction and a *given* committed state — which is exactly Layer 1's remit. Choosing *which* committed state / resolving conflicts between individually-valid transactions is agreement, and belongs to the consensus layer (§1).

Requirements sourced from the Daml/Canton ledger model — Integrity ([ledger-integrity](https://docs.daml.com/2.3.6/concepts/ledger-model/ledger-integrity.html)) and Causality & Local Ledgers ([local-ledger](https://docs.daml.com/1.18.1/concepts/local-ledger.html)).

## 9. Commit

Read-validate-write runs as **one serializable neo4rs transaction**, so validation and the write see the same state:

- On any validity failure, **nothing is written** and a typed `Rejection` (reason `inconsistent` or `unauthorized`, plus detail) is returned. Projection is not a rejection reason (§7.3).
- On success, the new nodes and **all** edges (`ACTION`, `CONSEQUENCE`, `TARGET`, `CONSUMES`, `REQUESTED`, `SIGNATORY`, `OBSERVER`, `ACTED`, `CHOICE_OBSERVER`) are added in that transaction, and a `Committed` result (assigned identifiers) is returned.

**Intra-node concurrency (decided; as built).** Validation reads a prefetched snapshot before the commit transaction opens, so the commit re-establishes safety under locks rather than relying on the snapshot. When linking any `TARGET` edge (exercise or fetch) or a `CONSUMES` edge, `commit` takes a **write lock on the target `Created`** (via a `SET`) and creates the edge only if the contract is still **active** (no incoming `CONSUMES`); otherwise the whole commit fails and rolls back. This serializes concurrent archival/use of the same contract and rejects the loser, so two `validate_and_commit` calls cannot both archive — or use-after-archive — the same contract. (There is deliberately **no** relationship-uniqueness constraint: those require Neo4j Enterprise and would not by themselves close the snapshot→commit window; the in-commit lock+guard does, and works on Community Edition.) This is intra-node safety only; cross-participant conflict resolution remains the consensus layer's job (§1).

Store/infrastructure errors (Neo4j connectivity, transient deadlocks) are distinct from validation `Rejection`s; transient errors may be retried, validation rejections never are.

## 10. Non-Goals (deferred to later layers)

- Executing Rust→WASM smart contract code and the **conformance** check (Layer 2).
- Command processing (commands → interpreted transaction).
- Contract keys — deliberately excluded from the model (no keys, hence no key-uniqueness, `NoSuchKey`, or maintainers).
- The transaction-request lifecycle: request admission/ordering, conflict resolution among competing requests, and cross-participant agreement (Layer 3, consensus). Layer 1 validates only against a given committed state.
- Multi-participant synchronization and global total ordering (Layer 3).
- A client-facing API (Layer 4).
- Solana sync for the alt-Canton Network (future roadmap; Solana chosen for high TPS and Rust stack consistency).

## 11. Success Criteria

Layer 1 is correct and complete when all four hold:

1. **Property-based invariants** — generated transactions preserve the ledger-model invariants (consistency, authorization soundness, projection soundness), tested against the in-memory fake `LedgerStore`, with a subset also run against a real Neo4j (testcontainers) so the fake cannot silently diverge from the Cypher store.
2. **Ledger-model example conformance** — the worked examples from the Canton/Daml ledger-model spec are reproduced: valid ones accepted, invalid ones rejected with the correct reason.
3. **Projection round-trip** — for each committed transaction, every party's computed projection matches the ledger-model definition (witnesses/divulgence correct).
4. **Graph-integrity assertions** — after each commit, Neo4j graph invariants hold (no dangling `TARGET`/`CONSUMES`, causal DAG acyclicity, active-contract-set consistency).

## 12. Open Points (to resolve in the implementation plan)

1. **Identifier assignment.** How `contract_id` is minted (content-addressed / hash vs. assigned counter) and what `offset` means under a partial order (monotonic counter vs. per-causal-chain sequence). This affects how consistency checks look contracts up.
2. **Authorization authority source — resolved (§5).** Signatories, observers, and controllers are computed by Layer 2 contract code and recorded on the emitted event nodes; Layer 1 trusts them (their correctness is conformance, a Layer 2 concern). The remaining sub-decision is the exact WIT/serialization shape of that metadata, settled with the Layer 2 boundary.
3. **Party-set representation — resolved (§5).** Stored as `Party`-node edges (`SIGNATORY`/`OBSERVER`/`ACTED`/`CHOICE_OBSERVER`), not string-list properties.
4. **`Transaction` metadata provenance — resolved (§5).** Trimmed to the minimum Layer 1 needs: an assigned transaction identifier (`offset`) plus the causal edges. `synchronizer_id`, `command_id`, `update_id`, `effective_at`, and `record_time` are dropped from Layer 1 and arrive with the layers that produce them (command processing, consensus/synchronizer). (`offset`'s exact minting/semantics under the partial order is #1.)
5. **Decisions recorded from the design review:**
   - `Fetch` actions are **modeled as first-class `Fetched` events** (§5), so fetch consistency and fetch divulgence are enforced (key-lookup remains out of scope). *Pilot-confirmed.*
   - Projection is a **derived computation + tested soundness property**, not a rejection gate (§7, §7.3). *Pilot-confirmed.*
   - Intra-node concurrency uses an **in-commit write-lock + active-status guard** on the target `Created` when linking `TARGET`/`CONSUMES` edges (no DB relationship-uniqueness constraint — that needs Enterprise) (§9). *Pilot-confirmed; as built.*
