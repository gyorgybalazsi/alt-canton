# alt-canton — Layer 2 completion: Typed Payloads, Content-Addressed Identity, Conformance

**Status:** In review (drafted 2026-07-12)
**Scope:** The remaining Layer 2 sub-project. Finishes what the Layer 1 spec (§2, §12 #1) and the Layer 2 execution-boundary spec deferred: a designed payload encoding, content-addressed contract identity, and the conformance re-interpretation check. Consensus / multi-participant synchronization (Layer 3) remains out of scope — this sub-project *unblocks* it.

## 1. Purpose

Layer 1 stores payloads as opaque JSON strings and mints `contract_id`s as `"{offset}#{index}"` — identity derived from a per-node counter. Layer 2's execution boundary runs contract code but trusts the transaction it produces without re-checking it. Three gaps remain before the ledger can go multi-participant:

1. **Payload encoding.** Contract arguments are stored as an opaque `create_arguments` JSON blob. There is no designed, deterministic form, so payloads cannot be hashed consistently or queried natively in the graph.
2. **Contract identity.** `"{offset}#{index}"` is node-local: `offset` is a per-node counter, so two participants would mint colliding, meaningless ids. Multi-participant consensus needs a **globally stable, verifiable** contract identity — which requires a deterministic payload encoding to hash.
3. **Conformance.** The Canton ledger model's third integrity condition (consistency, **conformance**, authorization) is entirely deferred: nothing verifies that a transaction is a *valid interpretation* of the contract code. Layer 1 §8 defers this to Layer 2 explicitly. (Implemented 2026-07-13 — see §5 and `docs/superpowers/specs/2026-07-13-altcanton-conformance-design.md`.)

This sub-project closes all three. The through-line is **determinism**: a designed encoding makes payloads hashable and comparable; hashing makes identity global and verifiable; deterministic re-execution makes conformance checkable.

Why now, before Layer 3: content-addressed identity and deterministic encoding are *prerequisites* for consensus. You cannot name "the same active contract" two participants are competing over, nor agree on "what a transaction is" byte-for-byte, on top of a placeholder id scheme. This is unfinished Layer 2 work that removes a load-bearing Layer 3 dependency.

## 2. Design Principles (steers from brainstorming)

- **Not JSON-native.** JSON is an internal guest→host transport detail only. It is never the system's storage form or identity.
- **Real Rust structs in contract code.** The `altcanton-contract` authoring surface (`#[derive(Serialize)]` templates/choices) does not change.
- **Native typed values in Neo4j.** A `Created` node stores its fields as native Neo4j properties (integer, float, string, bool, arrays), not a serialized blob.
- **Determinism over convenience.** No floats in payloads (exact amounts as integers or decimal-strings); no randomness during interpretation (the id seed is an input, not drawn).

## 3. Payload Encoding & Storage

### 3.1 The typed field map

A payload (a template's create arguments, or a choice argument) is lowered by the **host** into a **typed field map**: an ordered set of `(dotted_path, typed_scalar)` leaves.

- The guest serializes its Rust struct with `serde_json` as today; the bytes cross the WASM boundary; the host decodes to `serde_json::Value` and flattens it to the field map. The blob is **never persisted**.
- **Scalar mapping** (JSON → Neo4j native): number → integer if the serde value is `i64`/`u64`, else float; string → string; bool → bool; scalar array → Neo4j homogeneous array; `null` → absent leaf (an `Optional::None` field contributes no property).
- **Nesting → dotted paths.** `Iou { issuer, amount, meta: { ref } }` → leaves `issuer`, `amount`, `meta.ref`. Lists of records use indexed paths: `items.0.sku`, `items.1.sku`.
- **Payload shape constraint (makes flattening invertible — see §3.2).** A payload value is restricted to **records, lists, scalars, and optionals** — no maps with dynamic/arbitrary string keys — and **field names contain no `.`** (naturally satisfied: contract payloads are Rust structs, whose field names are identifiers; `#[serde(rename = "…")]` must not introduce a dot). Under this constraint a path segment that is all-digits always denotes a **list index** and any other segment a **record field**, so the dotted form inverts without ambiguity.
- **Number rule.** Floats are rejected at the lowering boundary (a payload containing a JSON float fails with a typed error). Exact quantities are integers or decimal-strings. This keeps native i64 properties exact and removes the only real hazard of hashing numbers.

### 3.2 Storage

`Created` nodes carry the field-map leaves as **native properties with dotted names** (e.g. `create_arguments` blob is gone; the node has `amount: 100`, `meta.ref: "x"`). `Exercised` nodes carry the choice argument the same way, under a reserved prefix to avoid collision with existing structural properties (e.g. `arg.<path>`), decided in the plan. `Fetched` nodes carry no argument properties (a fetch only targets). Cypher queries dotted names with backticks: `WHERE c.\`meta.ref\` = "x"`.

**Round-trip requirement (load-bearing).** Reads must reconstruct the *exact* JSON the guest serialized, because the guest reads a contract's arguments back as JSON bytes and `serde_json`-deserializes them into its struct (via `altcanton-contract::fetch`, driven by the interpreter's `do_fetch`/`run_exercise`), and conformance re-interpretation (§5) does the same. So flattening must be **losslessly invertible**. Two read paths reconstruct it and both change: `Neo4jStore::resolve_contract` (`altcanton-store::reads`) and the `ContractReader` adapter over Neo4j (`altcanton-execution::neo4j`, producing `ResolvedContract`). Inversion uses the §3.1 convention (all-digit segment ⇒ list index, else record field). The one case the convention cannot carry — **an absent leaf is ambiguous between `Optional::None` and an empty list/record** (both contribute no property) — is resolved by rule: an absent leaf reconstructs as `None` for optional fields and as an empty collection for collection fields (so collection fields must be `serde` default-able). The exact framing (and whether a presence marker is needed for empty non-defaultable collections) is Open Point #4.

The `demo-cypher.md` doc and any queries touching `create_arguments` are updated to the native-property form.

### 3.3 Canonical form (for hashing and comparison)

The canonical byte form is the **sorted field map**, not canonical JSON: leaves sorted by dotted path, each encoded as `path-bytes ‖ type-tag ‖ value-bytes` with a length-prefixed framing, concatenated. This is the input to id hashing (§4) and to conformance comparison (§5). No JSON canonicalization is involved.

## 4. Content-Addressed Contract Identity

### 4.1 Derivation

Each `Create` gets an **authenticated, seed-based** id:

```
contract_id = SHA-256( DS ‖ tx_seed ‖ node_path ‖ canonical_contents )
```

- `DS` — a fixed domain-separation tag (`b"altcanton-cid-v1"`).
- `tx_seed` — a per-transaction 32-byte seed (§4.2).
- `create_index` — a **monotonic per-transaction create counter** (0, 1, 2, … in the order creates are recorded), resolving Open Point #1 in favor of the counter over a tree `node_path`. It distinguishes creates *within* one transaction, is trivially known at the moment the create is recorded (§4.3 — the builder already maintains this counter), and is stable under conformance replay (deterministic interpretation records creates in the same order). Encoded canonically as a fixed-width integer.
- `canonical_contents` — the canonical form (§3.3) of `code_ref` + create field map + signatory set + observer set (party sets order-normalized, since they are sets).

The id is rendered as a printable string (hex or base32 of the digest) since `ContractId` is a `String` newtype.

**Properties delivered:**
- **Globally unique** — collision requires a SHA-256 collision.
- **Distinct for legitimately-identical creates** — two identical IOUs differ by `tx_seed` (different submissions) or `node_path` (same submission, different tree position).
- **Authenticated** — the id binds its contents, so any participant can recompute and verify that an id matches the contract body. This is the property that directly serves Layer 3 trust.

**Hash function:** SHA-256 (Canton's choice; `sha2` crate).

### 4.2 The transaction seed

A new `seed: [u8; 32]` (or a `Seed` newtype) is added to the `Transaction` type and stored as a property on the `Transaction` node.

- It is an **input** to the transaction, not drawn during interpretation, so WASM execution stays deterministic and conformance can reproduce ids exactly.
- **Provenance:** for now the test/demo harness supplies it (a caller-provided value). In production the submitter / command layer generates it. This sub-project does not build that layer; it only threads the field through.
- It is recorded so conformance re-interpretation (§5) can reproduce every `contract_id`.
- **Uniqueness — a bounded, backstopped obligation (not a correctness/trust dependency).** The seed is generated by the submitter / command layer (a random value, exactly as one would mint a UUID; for now the harness supplies it). An id collision requires *all three* of `tx_seed`, `create_index`, and `contents` to coincide — i.e. the same submitter reusing a seed on a submission that creates a **byte-identical contract at the same create position**. When that happens the store's `contract_id_unique` constraint (schema) rejects the second create at commit: a bounded, benign failure (the submitter cannot create two identical contracts under a reused seed), never an accepted-and-corrupting write. It cannot forge or overwrite another party's contract — different signatory/observer sets are different `contents` → a different id, and creating a contract at all requires its signatories to authorize. And because validators recompute the hash over the visible `(seed, node_path, contents)`, a submitter-chosen seed cannot break authentication: it only yields a different but still-verifiable id. So system integrity does not rest on submitters generating distinct seeds — the unique constraint and authorization do; distinct seeds are merely what lets a submitter legitimately create identical contracts.

### 4.3 Where minting happens

Id assignment moves **out of the store commit path and into interpretation time**, and specifically to the **moment each create is recorded** — not a post-interpretation pass. This is forced by how the interpreter works: when a choice body calls `create(...)`, the host returns a contract-id string to the guest *immediately*, and the guest may then **embed that id inside a later create's arguments** (e.g. `let a = create(iou); create(wrapper { inner: a })`). If ids were assigned in a later pass, `wrapper`'s stored/hashed contents would contain the interim placeholder (`local:0`) rather than `a`'s real id, defeating both content-addressing and authentication. Minting at record time makes every embedded reference already correct.

- The transaction **builder** (`altcanton-execution::builder::PartialTx`) computes the content-addressed id when `record_create` runs. All inputs are available then: `tx_seed` (an interpreter input), `create_index` (the builder's existing monotonic create counter), and `canonical_contents` (the create's code_ref + field map + party sets). The id string is what the host hands back to the guest (replacing the `local:N` returned today).
- Because a real `ContractId` is minted at create time, the **`ContractRef::Local` variant, the `local:` wire prefix (`altcanton-execution::wire`), and the `"{offset}#{index}"` minting + `local_to_cid` map (`altcanton-store::commit`) are removed.** `ContractRef` collapses to always carrying a `ContractId`. The builder's in-transaction contract table (`PartialTx.locals`, today keyed by `LocalId` and consulted by `interp::resolve` to serve a freshly-created contract's args to a later same-transaction exercise/fetch) is **re-keyed by `ContractId`**. The transaction reaching the store carries real ids everywhere.
- Hashing itself is a pure function and lives in `altcanton-model` (the owner of contract identity); the builder calls it. `altcanton-model` gains a `sha2` dependency — consistent with "model is pure, no I/O" (hashing is pure).
- `offset` reverts to pure identifier duty (an assigned transaction number), consistent with Layer 1 §4 (it was never the ordering authority).

This is a larger builder/interpreter refactor than a "delete a variant" — the `LocalId` bookkeeping and the `local:`/`Local` resolution path are replaced by content-addressed ids throughout.

## 5. Conformance Re-Interpretation

**Implemented (2026-07-13).** This section is realized by `altcanton-execution::conformance` (`check_conformance`, `conformance_and_commit`), built on `Interpreter::run_commands`/`reinterpret`. See the Plan B spec `2026-07-13-altcanton-conformance-design.md` for the as-built design (comparator choice, error-mapping details, code-availability preconditions).

### 5.1 What it checks

Conformance is the ledger-model requirement that every action is a valid interpretation of the contract code (Layer 1 §8). The check **re-runs the WASM** for the transaction's root actions against committed state + the recorded `tx_seed`, and asserts the produced `Transaction` is **structurally equal** to the recorded one — same tree shape, same party-role sets, same field maps, same content-addressed ids. Equality is now well-defined precisely because of §3.3 (canonical field maps) and §4 (deterministic ids).

**The root actions are the trusted command boundary.** There is no stored "command" separate from the transaction's roots, so conformance treats each root action *as* the command: a root exercise's target/choice/actors and a root create's code_ref/args/party-edges are taken as given, and the check re-derives everything *below and about* them from the code — controllers, choice-observers, consuming flag, consequence subtree, party sets, and all content-addressed ids — and compares. (This is exactly Daml's notion: conformance validates that the actions are a valid *interpretation*; it does not second-guess which top-level command was submitted.)

- Root `Create`: the code's `signatories`/`observers`/`precond` are recomputed and must match the recorded party edges.
- Root `Exercise`: the choice body is re-run against the target contract's arguments; the produced consequence subtree must match the recorded subtree (including controllers, choice-observers, consuming flag, and all nested creates' ids).
- `Fetch`: target active + acting parties, as today.

Existing contracts referenced by exercises/fetches are read through the already-built `ContractReader` / `Neo4jReader` port (`altcanton-execution::reader`, `::neo4j`).

**Two-phase read soundness.** Conformance reads target contracts via `ContractReader` (fresh reads) while Layer 1's `validate_and_commit` reads its own `snapshot_for` — two reads at two times. This is sound only because `Created` nodes are **immutable** (Layer 1 §3): a contract's arguments (which feed choice bodies) cannot change between the two reads, and any archival in the gap is caught by Layer 1's consistency check. The design depends on this invariant.

**Code availability.** Re-interpretation loads each contract's WASM by its `code_ref` from the `ComponentRegistry` (`altcanton-execution::host`). Conformance therefore requires that the module for every `code_ref` referenced by the transaction (roots and any fetched/exercised existing contracts) is registered at check time; a missing module is a check-time error (not a `nonconformant` rejection — the code needed to *decide* conformance is absent). Populating the registry is the caller's responsibility, as it already is for interpretation.

### 5.2 Where it plugs in

Conformance runs WASM, so it **cannot** live in `altcanton-validation` (Layer 1 §1: "Layer 1 does not run contract code"). It is composed **above** Layer 1:

```
altcanton-execution::conformance_and_commit(tx, seed):
    1. re-interpret roots against committed state + seed  → produced_tx
    2. assert produced_tx ≡ recorded tx  (else Err: nonconformant, an execution-layer error)
    3. Layer 1 validate_and_commit(recorded tx)           → consistency + authorization + commit
```

This preserves the layer boundary: `altcanton-ledger`'s `validate_and_commit` is unchanged and WASM-free; the composition lives in the execution layer. **The nonconformance outcome is an execution-layer error, not a Layer 1 `RejectionReason`.** Layer 1's `RejectionReason` (`altcanton-validation::error`, today `Inconsistent`/`Unauthorized`) stays untouched — adding `Nonconformant` there would inject a Layer-2 concept into a Layer-1 type, the exact coupling this section avoids. Instead the execution orchestrator returns its own error type (a `nonconformant` variant alongside a `reject`/`store` pass-through, mirroring `altcanton-ledger::LedgerError`), distinguishing a conformance failure, a downstream Layer 1 rejection, and a missing-code/backend error.

### 5.3 Depth

**Full re-interpretation** (replay roots, compare whole tree), not a shallow id-authentication-only check. The pilot chose the complete finish; full re-interpretation is the actual conformance guarantee and is what makes the three-condition integrity story (Layer 1 §8) complete.

## 6. Architecture Impact

| Crate | Change |
|-------|--------|
| `altcanton-model` | Field-map type + JSON↔field-map lowering/inversion (float-reject; §3.1 shape constraint); canonical encoding; SHA-256 content-addressed id derivation (a pure fn the builder calls); `Transaction.seed`; `ContractRef` collapses to always-`ContractId` (remove `Local`). New dep: `sha2`. |
| `altcanton-store` | `commit`: drop `{offset}#{index}` minting + `local_to_cid`; write field-map leaves as native properties (dotted names) instead of the `create_arguments` blob; store `Transaction.seed`. `reads::resolve_contract`: reconstruct the exact JSON from native properties (invert the flattening, §3.2). |
| `altcanton-execution` | Mint content-addressed ids at `record_create` time in `builder::PartialTx` (re-key `locals` by `ContractId`); remove `local:` wire prefix and the `Local` resolution path in `interp`; `neo4j` `ContractReader` adapter also reconstructs JSON from native properties; new `conformance_and_commit` orchestration (re-interpret + structural-equal compare, then Layer 1 commit) with an execution-layer error type carrying a `nonconformant` variant. |
| `altcanton-contract` | Unchanged authoring surface; may gain a shared field-map helper if the guest side needs it (decided in plan). |
| `altcanton-validation` | **Unchanged** — stays WASM-free; `RejectionReason` is *not* extended (nonconformance is an execution-layer error, §5.2). |
| `altcanton-ledger` | `validate_and_commit` unchanged. |
| `example-contracts` | Audit for any float/decimal payload field; migrate to integer or decimal-string per the §3.1 number rule (prerequisite for §7 criterion 5). |
| docs | `demo-cypher.md` + `contract-language.md` updated for native properties / new id form / payload number+shape rules; `theory/ledger-model-foundations.md` updated where identity/conformance is now realized. |

## 7. Success Criteria

1. **Native-property round-trip** — a template with nested and array fields commits, and every leaf is queryable as a native Neo4j property (integer stays integer, decimal-string stays string); no `create_arguments` blob remains. **Lossless inversion:** fetching that contract back reconstructs byte-identical JSON to what the guest serialized (nested records, lists, optional-absent, empty collections all round-trip), so `fetch` and conformance re-interpretation see the original value.
2. **Identity determinism & authentication** — the same `(tx_seed, node_path, contents)` always yields the same `contract_id`; recomputing the id from a stored contract's contents reproduces its id (authentication); two identical creates in the same transaction get distinct ids; a payload containing a float is rejected.
3. **Local-ref elimination** — no `ContractRef::Local`, `local:`, or `{offset}#{index}` remains; a transaction with create-then-use resolves references to content-addressed ids before commit and commits correctly.
4. **Conformance accept/reject** — a faithfully-interpreted transaction passes; a hand-tampered transaction (wrong consequence, wrong party set, wrong id, wrong field value) is rejected with `nonconformant`, and this runs *before* Layer 1 validation.
5. **No Layer 1 regression** — the existing Layer 1 property/example/projection/graph-integrity suite (the current `cargo test --workspace` green baseline) stays green with the new id scheme and native-property storage.

## 8. Non-Goals

**Implemented (2026-07-13):** conformance re-interpretation (§5) is now built; it does not change the non-goals listed below (consensus/synchronization, the seed-generating submission layer, contract keys, client-facing API), which remain deferred — see §5's implementation note and `2026-07-13-altcanton-conformance-design.md`.

- Consensus, multi-participant synchronization, global total ordering, conflict resolution (Layer 3).
- The command/submission layer that will generate `tx_seed` in production (Layer 3/4). This sub-project only threads the seed as an input.
- Contract keys (excluded from the model, Layer 1 §10).
- A client-facing API (Layer 4).

## 9. Open Points (to resolve in the implementation plan)

1. **Create disambiguator — RESOLVED (§4.1):** the **monotonic per-transaction create counter** (`create_index`), chosen over a tree `node_path` for simplicity (no path bookkeeping at mint time) and stability under replay. Encoded as a fixed-width big-endian integer in the id preimage.
2. **Id string rendering** — hex vs. base32 of the SHA-256 digest; whether to prefix (e.g. `00…` version tag) for future scheme evolution.
3. **`Exercised` argument property namespace** — the reserved prefix (`arg.<path>`) that separates choice-argument leaves from structural properties on `Exercised` nodes.
4. **Field-map canonical framing + inversion edges** — exact type-tag set and length-prefix framing for `path ‖ tag ‖ value`; and the precise rule for the one ambiguous inversion case (§3.2): absent-leaf → `None` vs. empty collection, including whether a presence marker is needed for empty non-defaultable collections.
5. **Decimal-string vs. scaled-integer convention** — which the example contracts (IOU) adopt for amounts; documented in `contract-language.md`.
6. **Structural transaction equality** — whether to compare via canonical serialization of the whole transaction or a field-by-field walk; affects the shape of the conformance comparator.
