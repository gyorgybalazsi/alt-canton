# alt-canton — Layer 2 completion: Typed Payloads, Content-Addressed Identity, Conformance

**Status:** In review (drafted 2026-07-12)
**Scope:** The remaining Layer 2 sub-project. Finishes what the Layer 1 spec (§2, §12 #1) and the Layer 2 execution-boundary spec deferred: a designed payload encoding, content-addressed contract identity, and the conformance re-interpretation check. Consensus / multi-participant synchronization (Layer 3) remains out of scope — this sub-project *unblocks* it.

## 1. Purpose

Layer 1 stores payloads as opaque JSON strings and mints `contract_id`s as `"{offset}#{index}"` — identity derived from a per-node counter. Layer 2's execution boundary runs contract code but trusts the transaction it produces without re-checking it. Three gaps remain before the ledger can go multi-participant:

1. **Payload encoding.** Contract arguments are stored as an opaque `create_arguments` JSON blob. There is no designed, deterministic form, so payloads cannot be hashed consistently or queried natively in the graph.
2. **Contract identity.** `"{offset}#{index}"` is node-local: `offset` is a per-node counter, so two participants would mint colliding, meaningless ids. Multi-participant consensus needs a **globally stable, verifiable** contract identity — which requires a deterministic payload encoding to hash.
3. **Conformance.** The Canton ledger model's third integrity condition (consistency, **conformance**, authorization) is entirely deferred: nothing verifies that a transaction is a *valid interpretation* of the contract code. Layer 1 §8 defers this to Layer 2 explicitly.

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
- **Number rule.** Floats are rejected at the lowering boundary (a payload containing a JSON float fails with a typed error). Exact quantities are integers or decimal-strings. This keeps native i64 properties exact and removes the only real hazard of hashing numbers.

### 3.2 Storage

`Created` nodes carry the field-map leaves as **native properties with dotted names** (e.g. `create_arguments` blob is gone; the node has `amount: 100`, `meta.ref: "x"`). `Exercised` nodes carry the choice argument the same way, under a reserved prefix to avoid collision with existing structural properties (e.g. `arg.<path>`), decided in the plan. Cypher queries dotted names with backticks: `WHERE c.\`meta.ref\` = "x"`.

The `demo-cypher.md` doc and any queries touching `create_arguments` are updated to the native-property form.

### 3.3 Canonical form (for hashing and comparison)

The canonical byte form is the **sorted field map**, not canonical JSON: leaves sorted by dotted path, each encoded as `path-bytes ‖ type-tag ‖ value-bytes` with a length-prefixed framing, concatenated. This is the input to id hashing (§4) and to conformance comparison (§6). No JSON canonicalization is involved.

## 4. Content-Addressed Contract Identity

### 4.1 Derivation

Each `Create` gets an **authenticated, seed-based** id:

```
contract_id = SHA-256( DS ‖ tx_seed ‖ node_path ‖ canonical_contents )
```

- `DS` — a fixed domain-separation tag (`b"altcanton-cid-v1"`).
- `tx_seed` — a per-transaction 32-byte seed (§4.2).
- `node_path` — the create's child-position path from the transaction root (e.g. `[0, 2, 1]`), canonically encoded. Distinguishes creates *within* one transaction.
- `canonical_contents` — the canonical form (§3.3) of `code_ref` + create field map + signatory set + observer set.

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
- It is recorded so conformance re-interpretation (§6) can reproduce every `contract_id`.

### 4.3 Where minting happens

Id assignment moves **out of the store commit path and into interpretation time** as a pure pass in `altcanton-model`:

- A pure function walks the transaction in preorder, computes each `Create`'s content-addressed id, and resolves every `ContractRef::Local` to its real `ContractId`. Preorder guarantees a create is visited before anything that references it, so all references resolve without cycles.
- Consequently the `ContractRef::Local` variant, the `local:` wire prefix (`altcanton-execution::wire`), and the `"{offset}#{index}"` minting + `local_to_cid` map in `altcanton-store::commit` are **removed**. The transaction reaching the store already carries real ids everywhere.
- `offset` reverts to pure identifier duty (an assigned transaction number), consistent with Layer 1 §4 (it was never the ordering authority).

Model gains a dependency on `sha2` for the pure hashing; this stays consistent with "model is pure, no I/O" (hashing is pure).

## 5. Conformance Re-Interpretation

### 5.1 What it checks

Conformance is the ledger-model requirement that every action is a valid interpretation of the contract code (Layer 1 §8). The check **re-runs the WASM** for the transaction's root actions against committed state + the recorded `tx_seed`, and asserts the produced `Transaction` is **structurally equal** to the recorded one — same tree shape, same party-role sets, same field maps, same content-addressed ids. Equality is now well-defined precisely because of §3.3 (canonical field maps) and §4 (deterministic ids).

- Root `Create`: the code's `signatories`/`observers`/`precond` are recomputed and must match the recorded party edges.
- Root `Exercise`: the choice body is re-run against the target contract's arguments; the produced consequence subtree must match the recorded subtree (including controllers, choice-observers, consuming flag, and all nested creates' ids).
- `Fetch`: target active + acting parties, as today.

Existing contracts referenced by exercises/fetches are read through the already-built `ContractReader` / `Neo4jReader` port (`altcanton-execution::reader`, `::neo4j`).

### 5.2 Where it plugs in

Conformance runs WASM, so it **cannot** live in `altcanton-validation` (Layer 1 §1: "Layer 1 does not run contract code"). It is composed **above** Layer 1:

```
altcanton-execution::conformance_and_commit(tx, seed):
    1. re-interpret roots against committed state + seed  → produced_tx
    2. assert produced_tx ≡ recorded tx  (else Rejection::nonconformant)
    3. Layer 1 validate_and_commit(recorded tx)           → consistency + authorization + commit
```

This preserves the layer boundary: `altcanton-ledger`'s `validate_and_commit` is unchanged and WASM-free; the composition lives in the execution layer. `Rejection` gains a `nonconformant` reason (distinct from `inconsistent` / `unauthorized`).

### 5.3 Depth

**Full re-interpretation** (replay roots, compare whole tree), not a shallow id-authentication-only check. The pilot chose the complete finish; full re-interpretation is the actual conformance guarantee and is what makes the three-condition integrity story (Layer 1 §8) complete.

## 6. Architecture Impact

| Crate | Change |
|-------|--------|
| `altcanton-model` | Field-map type + JSON→field-map lowering (float-reject); canonical encoding; SHA-256 content-addressed id derivation; `Transaction.seed`; pure preorder id-assignment pass; remove `ContractRef::Local`. New dep: `sha2`. |
| `altcanton-store` | `commit`: drop `{offset}#{index}` minting + `local_to_cid`; write field-map leaves as native properties instead of `create_arguments` blob; store `Transaction.seed`. `reads`/`resolve_contract`: read native properties back into a field map. |
| `altcanton-execution` | Remove `local:` wire prefix; `conformance_and_commit` orchestration (re-interpret + compare, then Layer 1 commit); structural transaction equality. |
| `altcanton-contract` | Unchanged authoring surface; may gain a shared field-map helper if the guest side needs it (decided in plan). |
| `altcanton-validation` | Unchanged (stays WASM-free); `Rejection` reason enum gains `nonconformant` (lives wherever `Rejection` is defined). |
| `altcanton-ledger` | `validate_and_commit` unchanged. |
| docs | `demo-cypher.md` + `contract-language.md` updated for native properties / new id form; `theory/ledger-model-foundations.md` updated where identity/conformance is now realized. |

## 7. Success Criteria

1. **Native-property round-trip** — a template with nested and array fields commits, and every leaf is queryable as a native Neo4j property (integer stays integer, decimal-string stays string); no `create_arguments` blob remains.
2. **Identity determinism & authentication** — the same `(tx_seed, node_path, contents)` always yields the same `contract_id`; recomputing the id from a stored contract's contents reproduces its id (authentication); two identical creates in the same transaction get distinct ids; a payload containing a float is rejected.
3. **Local-ref elimination** — no `ContractRef::Local`, `local:`, or `{offset}#{index}` remains; a transaction with create-then-use resolves references to content-addressed ids before commit and commits correctly.
4. **Conformance accept/reject** — a faithfully-interpreted transaction passes; a hand-tampered transaction (wrong consequence, wrong party set, wrong id, wrong field value) is rejected with `nonconformant`, and this runs *before* Layer 1 validation.
5. **No Layer 1 regression** — the existing Layer 1 property/example/projection/graph-integrity suite (62 tests) stays green with the new id scheme and native-property storage.

## 8. Non-Goals

- Consensus, multi-participant synchronization, global total ordering, conflict resolution (Layer 3).
- The command/submission layer that will generate `tx_seed` in production (Layer 3/4). This sub-project only threads the seed as an input.
- Contract keys (excluded from the model, Layer 1 §10).
- A client-facing API (Layer 4).

## 9. Open Points (to resolve in the implementation plan)

1. **`node_path` encoding** — child-position path vs. preorder index in the id preimage. Path is position-stable; the plan picks and documents the exact byte encoding.
2. **Id string rendering** — hex vs. base32 of the SHA-256 digest; whether to prefix (e.g. `00…` version tag) for future scheme evolution.
3. **`Exercised` argument property namespace** — the reserved prefix (`arg.<path>`) that separates choice-argument leaves from structural properties on `Exercised` nodes.
4. **Field-map canonical framing** — exact type-tag set and length-prefix framing for `path ‖ tag ‖ value`.
5. **Decimal-string vs. scaled-integer convention** — which the example contracts (IOU) adopt for amounts; documented in `contract-language.md`.
6. **Structural transaction equality** — whether to compare via canonical serialization of the whole transaction or a field-by-field walk; affects the shape of the conformance comparator.
