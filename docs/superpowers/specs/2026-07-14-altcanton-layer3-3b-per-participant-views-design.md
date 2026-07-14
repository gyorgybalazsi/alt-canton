# alt-canton — Layer 3 (3b): Partial per-participant views (projection as stored state)

**Status:** In review (drafted 2026-07-14)
**Scope:** The second sub-project of **Layer 3 (consensus / multi-participant synchronization)**. 3a stood up the multi-process transport + total-ordered sequencer with **opaque** payloads and **no ledger state**. 3b gives the payload meaning (a serialized transaction) and gives each participant a **persistent, self-validating partial view** of the ledger. Confirmation/mediator (the global commit verdict) remains out of scope (3d).

## 1. Purpose

Layer 1 answered "is transaction T a legal extension of committed state G?" against a *single authoritative graph*. Layer 3 discards that single graph (topology decision): each participant holds only its own parties' **projection** of the ledger, and the global ledger is *virtual* — the union of those projections (`docs/theory/ledger-model-foundations.md` §0–§2).

3b realizes that per-participant world. On each totally-ordered transaction delivered by the 3a sequencer, a participant:
1. decodes it into a Layer-1 `Transaction`,
2. computes the **projection** to its hosted parties (the sub-actions its parties are stakeholder-informees of),
3. **validates** that projection under Layer-1 rules against its own current view, and
4. **applies** it — materializing the projected sub-graph into its **own** per-participant Neo4j store — in `sequence` order.

This operationalizes the DA theory's load-bearing result (§1): *G is consistent iff it is P-consistent for every party P*. The ⇐ direction — local per-participant consistency implies global (virtual) consistency — is exactly what makes a union-of-projections ledger sound, and 3b is where alt-canton first depends on it.

## 2. The system this fits into — decomposition update

Layer 3 decomposes into 3a → 3b → 3c → 3d (see the Layer 3 handover). **3b's chosen scope shifts the 3b/3c line** and this spec adopts that shift:

- Because 3b validates **full Layer-1 consistency** on each projection and **applies in `sequence` order**, a transaction whose target is already archived (a losing double-spend) fails validation and is rejected. **"First-sequenced consumer wins" therefore emerges per-participant inside 3b** — the mechanism that was tentatively assigned to 3c.
- **3c consequently narrows.** What remains genuinely separate is the **cross-participant** story: a single global commit/reject **verdict** when different participants, seeing different subsets, must agree. That is the mediator's job and folds into **3d** (confirmation protocol + mediator). 3c may collapse into 3d, or be re-tasked to the submission/authoring path (a Layer-2-execution → submit producer). This spec does not decide 3c's fate; it only records that 3b subsumes the consistency-driven conflict resolution. **[CONFIRMED by pilot 2026-07-14.]**

**Single synchronizer, still.** The one sequencer's total order remains the ordering authority; **vector clocks stay deferred** (needed only for multiple synchronizers / reassignment — the end-goal multi-domain layer, after 3d).

## 3. The payload gains meaning — transactions on the wire

In 3a the sequencer's `payload` was **opaque bytes**. In 3b those bytes carry a **protobuf-encoded Layer-1 `Transaction`**:

- `altcanton-proto` gains a `Transaction` message tree mirroring the Layer-1 model: the recursive action tree (`Create` / `Exercise{consequences: repeated Action}` / `Fetch`), contract ids, template/choice identifiers, party sets (signatories, observers, actors, choice-observers), and per-node arguments.
- **Contract arguments ride as the existing field-map representation** — a repeated list of `{dotted_key, typed_value}` — **not** arbitrary JSON. protobuf has no native arbitrary-JSON type, and the field-map is already the canonical form `altcanton-store` persists (dotted-path properties) and that `altcanton-model::fieldmap` produces. Reusing it keeps one authenticated encoding end-to-end and avoids a second schema.
- A **codec** provides `Transaction (model) ↔ Transaction (proto)` conversions. It lives in `altcanton-proto` (which gains a dependency on `altcanton-model`; no cycle — `altcanton-model` depends on neither). Both the submitter and the participant use it.

The `Sequencer` gRPC service itself is **unchanged** from 3a (`Submit`/`Subscribe`, `payload` still `bytes`); only the *meaning* of the bytes is fixed by 3b.

## 4. Components

| Crate | Change | Responsibility |
|-------|--------|----------------|
| `altcanton-proto` | **extend** | Add the `Transaction` message tree + the model↔proto codec (new dep on `altcanton-model`). The wire encoding of a transaction. |
| `altcanton-view` | **new crate** | The per-participant **store port** (trait) + its **Neo4j-per-participant** implementation, plus the **project → validate → apply** logic. Depends on `altcanton-store` (schema + neo4rs plumbing + `ContractInfo`), `altcanton-validation` (projection + Layer-1 rules), `altcanton-model`. gRPC-free and unit/integration-testable on its own. |
| `altcanton-participant` | **extend** | Add the subscribe loop that decodes each `SequencedMessage` → `Transaction` and drives `altcanton-view`. `--parties` becomes load-bearing (it *is* the hosted-party set P). Gains per-participant Neo4j connection config. |

**Reuse, don't reinvent:**
- The projection informee/divulgence rules already exist in `altcanton-validation::projection` (create → signatories∪observers; exercise → signatories(target)∪actors∪choice-observers; fetch → signatories(target)∪actors; witnessing an ancestor witnesses descendants). 3b consumes them to decide *what* a participant stores.
- The read-side `LedgerStore` trait already exists (`altcanton-validation`) and is backend-agnostic. The per-participant Neo4j store **implements `LedgerStore`**, so Layer-1 rules run against a participant's own view with no new coupling.
- The Neo4j graph schema (`altcanton-store::schema`, nodes `Created`/`Exercised`/`Fetched`/`Transaction`/`Party`, edges `TARGET`/`CONSUMES`/`CONSEQUENCE`/`ACTION`/role-edges) is reused; a participant's store is the **same schema, but holds only the projected sub-graph**.

## 5. Store port + Neo4j-per-participant

A **port (trait)** — call it `ParticipantView` — with:
- **Write:** `apply(&self, seq: u64, projection: &ProjectedTransaction) -> Result<Applied, ViewError>` — materialize the projected sub-graph (created contracts as `Created`, consumed ones marked archived via `CONSUMES`, with the witnessed events/edges/party-roles), keyed/watermarked by the global `sequence`. Idempotent per `sequence`.
- **Read:** implements `LedgerStore` (`contract_info(id) -> status/signatories/observers`) so the validator can run against the view.

The **Neo4j-per-participant** implementation reuses `altcanton-store`'s connection + schema + write primitives. Each participant process owns its **own** Neo4j database (its own connection). There is **no shared graph** across participants — the whole point of Layer 3.

**What the store materializes (graph-native — the reason we chose Neo4j over a flat map):** the participant's **projected sub-DAG** — exactly the events its parties witness, their `TARGET`/`CONSUMES`/`CONSEQUENCE` edges, and the party-role edges — so **causality is answerable by reachability over the participant's own subgraph**, per-participant, just as Layer 1 did over the single graph.

## 6. Project → validate → apply (per sequenced transaction, in order)

For each `SequencedMessage` in `sequence` order, a participant P (hosting party-set `parties`):

1. **Decode** `payload` → model `Transaction` (via the `altcanton-proto` codec). Undecodable → log + skip (§7).
2. **Project**: compute `projP(tx)` — the witnessed sub-actions/contracts for `parties` (reusing `altcanton-validation::projection`). If empty (P witnesses nothing), it is a no-op.
3. **Validate** the projection under Layer-1 rules against P's current view (P's store as `LedgerStore`):
   - **Consistency** (`check_consistency`): targets active, no double-archival, created-before-used. This is the theorem-backed check (§1) and the one that yields first-sequenced-wins.
   - **Authorization** (`check_authorization`): the authorizers of each witnessed action are present, expanded via signatories P knows. See the honesty note below.
4. **Apply or reject**:
   - Valid → `apply(seq, projection)`: write the projected sub-graph to P's Neo4j store atomically; mark consumed contracts archived.
   - Invalid → **reject** (do not apply; log the reason). A losing double-spend lands here.

**Honesty note on authorization over a partial view [§12.2].** Per-participant validation is inherently *partial*: P validates only what it witnesses. **Consistency** decomposes cleanly per the §1 theorem, so 3b's consistency verdict is sound locally and globally. **Authorization** does not fully decompose — P may not see every authorizer/contract needed to judge global authorization. So in 3b, authorization is a **local, best-effort** check (what P can verify from its view); **global authorization soundness is completed by the confirmation/mediator aggregation in 3d**, exactly as in Canton (each informee confirms its part; the mediator aggregates per the confirmation policy). 3b does not claim a global authorization verdict.

**The projection is a pruned sub-forest, not necessarily a single-rooted tree [§12.8].** DA projection keeps the actions P is a stakeholder-informee of with *induced* edges, so P can witness a nested action without its ancestor, and can reference a contract whose creation it never saw. The Layer-1 validators were written for a full transaction against a complete store, so the plan must define (a) how the projection is represented for validation (a sub-`Transaction` / action-set), and (b) their behavior when an ancestor or a referenced contract's info is absent from P's view — treat absent contract-info as `Unknown` and validate **best-effort**, consistent with the local framing above. Consistency stays *sound* for contracts P is a **signatory** of, because stakeholder-completeness guarantees P saw their full history (create through archival).

**Sole-writer simplification.** Each participant is the **only** writer of its own store and applies transactions **strictly serially in delivery order** (= `sequence` order, since 3a delivers gap-free in order). Nothing can mutate P's store between its validate-read and its apply-write, so 3b needs **none** of Layer-1's cross-transaction target-active re-lock (`_lock`) — that window cannot occur here.

## 7. Error handling

- **Undecodable payload** (not a valid `Transaction`) → log + skip. 3b is not the wire's gatekeeper; the sequencer already delivered it, and 3a guarantees the same bytes to all subscribers.
- **Locally-invalid projection** → reject (do not apply), log the reason. Per-participant and local; there is no global verdict in 3b (that is 3d).
- **Store/Neo4j failure** on `apply` → surface as `ViewError`; the participant logs and (minimally) continues or exits. Apply is atomic per transaction (single Neo4j txn, as in Layer-1 commit) so a failure leaves no partial projection.
- **Ordering**: transactions are applied strictly in `sequence` order; `apply` is idempotent per `sequence` (guards against any re-delivery, though 3a is live-only).

## 8. Success criteria (3b)

1. **Payload round-trips**: a Layer-1 `Transaction` encodes to protobuf, is delivered by the real sequencer, and decodes back to an equal `Transaction` (model↔proto codec is faithful, including field-map arguments).
2. **Projection correctness**: for a transaction and a hosted-party set, a participant's stored sub-graph equals `projP(tx)` — no events it should not witness (privacy), all events it should (completeness for its parties).
3. **Projection-consistency**: feeding a *consistent* transaction stream yields a consistent per-participant store for **every** participant (the §1 ⇐ direction, operationalized) — verified via each store's own reachability/consistency.
4. **Stakeholder-completeness**: every **signatory** of a contract sees **every** action on it — a signatory's store reflects the create and the later archival; a non-stakeholder participant's store never does (privacy holds).
5. **First-sequenced-wins (consistency rejection)**: two competing consuming transactions → at the participants that witness the target, the first-sequenced applies and the second is rejected (target already archived).
6. **Local authorization rejection**: a transaction carrying an action that a participant can *fully* judge (P is a signatory of the affected contract, so it holds the full info) but whose required authorizers are absent is **rejected** by that participant and not applied — exercising the authorization half of the validate/reject scope (§6).
7. **Union = virtual ledger**: the union of all participants' stored projections reconstructs the full consistent transaction set (modulo projection).
8. **Real end-to-end**: the integration test runs the real `tonic` sequencer + N participant nodes **each with its own Neo4j store** (Docker), submits a multi-party scenario, and asserts 2–7 against the live per-participant stores.

## 9. Dependencies & testing

- No major new external deps: `prost`/`tonic` (3a), `neo4rs` + `testcontainers`/`testcontainers-modules` (Layers 1–2), `serde`/`serde_json` (model) are already in the workspace. `altcanton-proto` gains an internal dep on `altcanton-model`; `altcanton-view` is a new internal crate.
- **Tests are Docker-backed**: per-participant Neo4j means **N containers** for an N-participant test; run with `-- --test-threads=1` (testcontainer contention), matching the Layer 1–2 store/commit test discipline. Pure-logic pieces (projection computation, codec round-trip) are unit-tested without Docker.

## 10. Charter / docs

`CLAUDE.md`'s architecture notes (the "single authoritative Neo4j graph" framing from Layers 1–2, and the "per-participant" note added for Layer 3) should be updated to reflect that per-participant projection stores now exist. `CHANGELOG.md` gains a 3b entry. Exact wording proposed with the plan.

## 11. Non-goals (3b — later sub-projects or out of scope)

- **Global commit verdict / confirmation aggregation / mediator** (3d). 3b's accept/reject is per-participant and local.
- **Global authorization soundness** across participants (3d, via the mediator) — see §6 honesty note.
- **In-memory per-participant store** — the store tech decision is **Neo4j-per-participant** (behind a port); an in-memory impl is not built in 3b.
- **A production transaction-authoring path** (Layer-2 execution producing the `Transaction` and submitting it). 3b tests build transactions via `altcanton-testkit` and submit the encoded bytes; wiring execution → submit is later.
- **Durable replay / from-offset resume** — still deferred (as in 3a; delivery is live-only). **Consequence:** a participant's projection is complete only for transactions sequenced **after it subscribes** — a late-joining participant has an incomplete view. So the invariants below (§8.3/§8.4) hold **relative to the live window**; 3b's tests subscribe all participants before any submit. Durable catch-up / snapshot bootstrap is a later concern.
- **Multi-domain / multiple synchronizers / contract reassignment / vector clocks** — the end-goal topology, a future layer after 3d.
- **Subscriber lifecycle / reaping** beyond what 3a documented (still deferred), and the 3a `Arc<SequencedMessage>` fan-out optimization (now worthwhile since payloads carry real transactions) — fold into the plan opportunistically, not a 3b requirement.

## 12. Open points (to resolve in the plan / at review)

1. **3b/3c boundary [CONFIRMED 2026-07-14]** — 3b subsumes consistency-driven conflict resolution (first-sequenced-wins), 3c narrows toward 3d. Settled.
2. **Authorization-on-projection [CONFIRMED 2026-07-14]** — 3b authorization is local/best-effort; global soundness deferred to 3d's mediator (§6). Settled.
3. **Proto `Transaction` schema** — exact message shapes and the typed field-map value encoding (mirror `altcanton-model::fieldmap`'s value types: string / i64 / bool / nested map / list). Also: content-addressed `contract_id`s are **carried explicitly** in the proto (the submitter already derived them) and trusted in 3b — NOT re-derived (re-derivation/authentication is conformance, deferred to 3d). The codec round-trip (§8.1) must therefore preserve them exactly.
4. **Codec location** — `altcanton-proto` gains an `altcanton-model` dependency and hosts the `From`/`TryFrom` conversions. Confirm (vs. a separate codec module in `altcanton-view`).
5. **Projected-sub-DAG write path** — reuse `altcanton-store`'s commit primitives (node/edge writers) for the projection, or a dedicated projection-writer in `altcanton-view` that shares the schema module. Pick the DRY-but-clean option. Note the sole-writer simplification (§6): the participant is the only, serial writer of its store, so the write path need **not** carry Layer-1's target-active `_lock` re-check.
6. **Participant Neo4j config** — CLI/config shape for a participant's own store connection (uri/user/pass), and how the multi-participant test wires each participant to its own container.
7. **Participant store watermark** — how P records "applied through `sequence` N" (a `Counter`-style node vs. per-event `sequence` property) and how that interacts with the reused Layer-1 `offset` counter.
8. **Projection representation for validation** — how a (possibly pruned, multi-rooted) projection is represented as an input the Layer-1 validators accept (a sub-`Transaction`/action-set), and their behavior when an ancestor or referenced contract's info is absent from P's view (absent → `Unknown`, best-effort — see §6). Also: does the projection compute directly from the decoded `Transaction` + hosted parties (reusing `altcanton-validation::projection`), and is a party-witnessed *sub-tree* extracted or just the *set* of witnessed actions?
