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
| `altcanton-view` | **new crate** | The per-participant **store port** (trait) + its **Neo4j-per-participant** implementation, plus the **project → validate → apply** logic. Depends on `altcanton-store` (schema + neo4rs plumbing + `SnapshotStore` + `snapshot_for`), `altcanton-validation` (projection, Layer-1 rules, the `LedgerStore` trait, `ContractInfo`), `altcanton-model`. gRPC-free and unit/integration-testable on its own. |
| `altcanton-participant` | **extend** | Add the subscribe loop that decodes each `SequencedMessage` → `Transaction` and drives `altcanton-view`. `--parties` becomes load-bearing (it *is* the hosted-party set P). Gains per-participant Neo4j connection config. |

**Reuse, don't reinvent:**
- The projection informee/divulgence rules already exist in `altcanton-validation::projection` (create → signatories∪observers; exercise → signatories(target)∪actors∪choice-observers; fetch → signatories(target)∪actors; witnessing an ancestor witnesses descendants). 3b consumes them to decide *what* a participant stores.
- The read-side `LedgerStore` trait (`altcanton-validation`) is **synchronous**; Neo4j reads are **async**. So — exactly as Layer 1 does in `validate_and_commit` — the view does **not** implement `LedgerStore` on live Neo4j. Instead it **prefetches** the `ContractInfo` for the ids a projection references (async) into a `SnapshotStore` (the sync `LedgerStore` impl) and runs the sync validators against that snapshot. 3b reuses that prefetch pattern; the validators themselves are reused, but the consistency check needs an **`Unknown`-tolerant mode** (see §6) — that is new logic in `altcanton-view`, not unmodified reuse.
- The Neo4j graph schema (`altcanton-store::schema`, nodes `Created`/`Exercised`/`Fetched`/`Transaction`/`Party`, edges `TARGET`/`CONSUMES`/`CONSEQUENCE`/`ACTION`/role-edges) is reused; a participant's store is the **same schema, but holds only the projected sub-graph**.

## 5. Store port + Neo4j-per-participant

A **port (trait)** — call it `ParticipantView` — with (all `async`, since Neo4j is async):
- **Snapshot (read):** `snapshot_for(&self, ids: &[ContractId]) -> Result<SnapshotStore, ViewError>` — prefetch the `ContractInfo` for the given ids from P's store into a `SnapshotStore`. `SnapshotStore` is the existing sync `LedgerStore` impl, so the sync validators run against it (no sync-trait-on-async-Neo4j). Absent ids resolve to `Unknown` in the snapshot.
- **Write:** `apply(&self, seq: u64, projection: &ProjectedTransaction) -> Result<(), ViewError>` — materialize the projected sub-graph (created contracts as `Created`, exercised/fetched as `Exercised`/`Fetched`, consumed contracts P holds marked archived via `CONSUMES`, plus the witnessed edges + party-roles), watermarked by the global `sequence`. Idempotent per `sequence` **via that watermark** (§12.7) — the reused Layer-1 writer, which MERGEs a monotonic counter and CREATEs nodes, is not idempotent on its own.

The **Neo4j-per-participant** implementation reuses `altcanton-store`'s connection + schema + write primitives and its `snapshot_for`/`contract_info_async` reads. Each participant process owns its **own** Neo4j database (its own connection). There is **no shared graph** across participants — the whole point of Layer 3. Because the participant is the **sole serial writer** of its store (§6), no re-read/lock is needed between snapshot and apply.

**Amendment (2026-08-18): the demo authors through Layer 2 execution.** §11 lists a production
transaction-authoring path as a non-goal, and it stays one — no participant authors anything, and
the tests still build transactions directly. The **demo** now does author through the Layer 2
interpreter: its submitter runs the `disclosure` example contracts in WASM against an in-memory
reader and submits the transactions they produce. The reason is that the demo is the one place
anybody looks at this system, and showing fabricated `code_ref` strings and `"c0"` contract ids
there teaches the wrong shape. It now shows the settled contract structure — `Template` and `Choice`
with party sets the contract computes, and content-addressed ids. The submitter needs no store: it
is the only author, so an in-memory map of what it created is complete by construction. That is what
keeps this short of the production path, which needs a submitter that reads committed state.

**Amendment (2026-08-17): a consuming exercise informs the target's observers.** As first built,
`projection.rs` made the informees of an exercise `signatories(target) ∪ actors ∪ choice-observers`,
and §8.4 accepted the consequence: an *observer* of a contract never learned it was archived, so its
Active status could be stale for ever. That is weaker than the DA ledger model, which makes the
target's **stakeholders** — signatories ∪ observers — informees of a *consuming* exercise, precisely
so every stakeholder sees a contract's whole life. The weaker rule also broke this spec's headline
claim: if one participant holds a contract active and another holds it archived, the union of the
projections contains that contract in two states, and a union like that is not a ledger. A consuming
exercise now informs the target's observers as well. A non-consuming one does not — it leaves the
contract alive, so an observer learns nothing from it. This is a **Layer 1** change: it is the
ledger model's rule, not a Layer 3 workaround. Consequences: stakeholder-completeness (§8.4) now
holds for observers as well as signatories, and the divergence note in §6 narrows — every
stakeholder of a contested contract now witnesses the conflict and rejects the loser alike, so
participants disagree only about transactions they witness merely in part.

**Amendment (2026-08-16): a per-participant `Transaction` node.** As first built, a participant
stored only event nodes and their induced edges, with no transaction node — the reasoning being that
a transaction node stands for the whole transaction, which the participant did not witness. In
practice that made a store unreadable: events from different transactions sit side by side with
nothing to separate them, and a reader infers a parent-child relationship that does not exist. Each
**applied** transaction now gets a `Transaction {offset, seed}` node holding **only this
participant's slice**. Its `ACTION` edges point at the roots of the *pruned sub-forest* — every
witnessed action whose parent this participant did not witness — and each edge's `index` is the
action's preorder position in the **original** transaction, so pruning never renumbers where an
action really sat. Submitters get `REQUESTED` edges, because root authorization is judged against
them. A transaction the participant witnessed nothing of, or rejected, stores no node at all, so
counting these nodes counts what the participant actually saw. This keeps the node shape identical
to Layer 1's, so `altcanton-store`'s readers work against either store. **3d supersedes the identity
question**: once the mediator gives a transaction a global identity, that identity belongs on this
node, and `offset` (the sequencer's sequence) becomes the local name for it.

**What the store materializes (graph-native — the reason we chose Neo4j over a flat map):** the participant's **projected sub-DAG** — exactly the events its parties witness, their `TARGET`/`CONSUMES`/`CONSEQUENCE` edges, and the party-role edges — so **causality is answerable by reachability over the participant's own subgraph**, per-participant, just as Layer 1 did over the single graph.

## 6. Project → validate → apply (per sequenced transaction, in order)

**Draining vs. processing (backpressure) [§12.10].** 3a's sequencer *drops* a subscriber whose bounded channel fills (slow-subscriber isolation) — and with live-only delivery, a dropped participant silently loses the rest of the stream, truncating its projection. Since 3b adds Neo4j work per message, the participant must **not** process inline in the receive path: it **drains the gRPC stream promptly into a local FIFO**, and a **single worker processes that queue serially in `sequence` order**. Overrunning the local queue is a durability/replay concern (deferred, §11); the plan sizes buffers for the test scenarios.

For each `SequencedMessage` (serially, in `sequence` order), a participant P hosting party-set `parties`. Note the ordering: the snapshot must precede projection, because the projection function itself reads the store to resolve target signatories (and is synchronous — it cannot call async Neo4j).

1. **Decode** `payload` → model `Transaction` (via the `altcanton-proto` codec). Undecodable → log + skip (§7).
2. **Referenced-existing ids** (structural, store-free): walk `tx` for the target/consumed contract ids **not** created within `tx`. This mirrors `altcanton-ledger`'s `referenced_existing` helper (private there — `altcanton-view` lifts or re-implements it; §12.8). No store access.
3. **Snapshot**: `snapshot_for` those ids from P's store (§5) → a `SnapshotStore` (the sync `LedgerStore`); ids P does not hold resolve to `Unknown`.
4. **Project** against the snapshot: compute `projP(tx)` (the `ProjectedTransaction` value passed to `apply` in §5) = the **union over each party in `parties`** of that party's witnessed sub-actions (`altcanton-validation::projection`, which takes a `&dyn LedgerStore` and reads the snapshot to resolve target signatories; per-`PartyId`, unioned across the hosted set). `Unknown` targets are handled best-effort (§12.8). Empty → no-op.
5. **Validate** the projection against the **same** snapshot:
   - **Consistency** — `check_consistency` in an **`Unknown`-tolerant** mode: a contract P **holds** (Active/Archived) used inconsistently (e.g. consuming one it holds as Archived) is a violation → reject. A contract **absent** from P's view (`Unknown`) is **tolerated**, not "does not exist" — P may legitimately witness a divulged action on a contract it isn't a stakeholder of. (Stock `check_consistency` rejects `Unknown`; 3b needs the tolerant variant — §12.9.)
   - **Authorization** — a reject gate **only where P can judge it definitively**: actions P witnesses **as roots** (authorizers = the tx's `submitters`, carried in the tx). A globally-nested action *pruned to a root* in P's sub-forest has unknown ancestor authority, so authorization is **not** a reject gate there (running stock `check_authorization` on the pruned forest would falsely reject it) — best-effort only.
6. **Apply or reject** (atomic, like Layer-1 commit):
   - Valid → `apply(seq, projP(tx))`: write the **full witnessed projection** to P's store; archive the consumed contracts P holds. (How a witnessed action on a *divulged* target P does not hold is represented in the graph — dangling `TARGET`, placeholder node, or edge omitted — is a §12.8 representation detail; note the reused `link_target`/`link_consumes` primitives fail on an absent target, §12.5.)
   - Violation on a contract P **holds** → **reject** the whole transaction (store nothing from it; log). This keeps P's view **locally** consistent; global soundness holds only for contracts P is a **signatory** of (an *observer*-held Active status can be stale — §8.4). A losing double-spend on a contract P holds lands here.

**Honesty note on authorization over a partial view [§12.2].** Per-participant validation is inherently *partial*: P validates only what it witnesses. **Consistency** decomposes cleanly per the §1 theorem, so 3b's consistency verdict is sound for contracts P holds. **Authorization does not decompose**: the authority for an action accrues *down the ancestor chain* (`authorization.rs` builds scope from `submitters ∪ ancestor-exercise actors ∪ ancestor target-signatories`), so P can judge it definitively only when it witnesses the action's **full ancestor chain** — cleanest for **root** actions (authority = `submitters`). A globally-nested action that is pruned to a root in P's view has lost its ancestors' authority contribution, so a naive check would *falsely reject* it — hence authorization is a reject gate only at roots and best-effort elsewhere. **Global authorization soundness is completed by the confirmation/mediator aggregation in 3d** (each informee confirms its part; the mediator aggregates per the confirmation policy). 3b does not claim a global authorization verdict.

**Divergence without a mediator [known limitation].** With no global verdict in 3b, two participants that only *partially* witness a *conflicting* transaction can reach **different** accept/reject decisions — a stakeholder of the contested contract rejects the loser, while a participant witnessing only an unrelated part of it (target `Unknown`) applies its piece. Each participant's own view stays locally consistent, but participants need not agree on a rejected transaction. Reconciling that into one global verdict is exactly the mediator's role in **3d**; 3b deliberately stops short. (Consequence for testing: cross-participant agreement is asserted only where participants share the relevant contract — see §8.5.)

**The projection is a pruned sub-forest, not necessarily a single-rooted tree [§12.8].** DA projection keeps the actions P is a stakeholder-informee of with *induced* edges, so P can witness a nested action without its ancestor, and can reference a contract whose creation it never saw. The Layer-1 validators were written for a full transaction against a complete store, so the plan must define (a) how the projection is represented for validation (a sub-`Transaction` / action-set), and (b) their behavior when an ancestor or a referenced contract's info is absent from P's view — treat absent contract-info as `Unknown` and validate **best-effort**, consistent with the local framing above. Consistency stays *sound* for contracts P is a **signatory** of, because stakeholder-completeness guarantees P saw their full history (create through archival).

**Sole-writer simplification.** Each participant is the **only** writer of its own store and applies transactions **strictly serially in delivery order** (= `sequence` order, since 3a delivers gap-free in order). Nothing can mutate P's store between its validate-read and its apply-write, so 3b needs **none** of Layer-1's cross-transaction target-active re-lock (`_lock`) — that window cannot occur here.

## 7. Error handling

- **Undecodable payload** (not a valid `Transaction`) → log + skip. 3b is not the wire's gatekeeper; the sequencer already delivered it, and 3a guarantees the same bytes to all subscribers.
- **Locally-invalid projection** → reject (do not apply), log the reason. Per-participant and local; there is no global verdict in 3b (that is 3d).
- **Store/Neo4j failure** on `apply` → surface as `ViewError`; the participant logs and (minimally) continues or exits. Apply is atomic per transaction (single Neo4j txn, as in Layer-1 commit) so a failure leaves no partial projection.
- **Ordering**: transactions are applied strictly in `sequence` order; `apply` is idempotent per `sequence` via the §12.7 watermark guard (the reused writer is not idempotent by itself) — guards against any re-delivery, though 3a is live-only.
- **Never be dropped mid-stream**: the participant must drain the sequencer stream promptly (§6) so 3a's slow-subscriber isolation never drops it — a dropped live-only subscriber loses the rest of the stream and cannot recover (replay is deferred, §11). Local-queue overrun surfaces as an error, not silent loss.

## 8. Success criteria (3b)

1. **Payload round-trips**: a Layer-1 `Transaction` encodes to protobuf, is delivered by the real sequencer, and decodes back to an equal `Transaction` (model↔proto codec is faithful, including field-map arguments).
2. **Projection correctness**: for a transaction and a hosted-party set, a participant's stored sub-graph equals `projP(tx)` — no events it should not witness (privacy), all events it should (completeness for its parties).
3. **Projection-consistency**: feeding a *consistent* transaction stream yields a consistent per-participant store for **every** participant (the §1 ⇐ direction, operationalized) — verified via each store's own reachability/consistency.
4. **Stakeholder-completeness**: every **signatory** of a contract sees **every** action on it — a signatory's store reflects the create and the later archival; a non-stakeholder participant's store never does (privacy holds).
5. **First-sequenced-wins (consistency rejection)**: two competing consuming transactions → at the participants that are **stakeholders of the target contract** (they saw its `Created`, so hold it Active), the first-sequenced applies and the second is rejected (target now Archived in their store). (At participants that only partially witness the loser, the divergence note in §6 applies — no cross-participant agreement is claimed there.)
6. **Local authorization rejection**: a transaction whose **root** action requires an authorizer not in the transaction's `submitters` (e.g. a create with signatory `alice` submitted only by `bob`) is **rejected** by a participant that witnesses that root and not applied — exercising the authorization half of the validate/reject scope. (Authorization is judged only at roots, §6.)
7. **Union = virtual ledger**: for a **conflict-free** stream (no transaction any stakeholder rejects — distinct from the §8.5 conflict case, whose loser fragments would otherwise pollute the union), the union of all participants' stored projections reconstructs the full transaction set (modulo projection), **provided every action's informees include a party hosted by some participant in the test** (an action no participant witnesses is legitimately absent — the test wires hosting to cover all actions).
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
5. **Projected-sub-DAG write path** — reuse `altcanton-store`'s commit primitives (node/edge writers) for the projection, or a dedicated projection-writer in `altcanton-view` that shares the schema module. Pick the DRY-but-clean option. Two forces on this: (a) the sole-writer simplification (§6) means the write path need **not** carry Layer-1's target-active `_lock` re-check; (b) but the reused `link_target`/`link_consumes` primitives `MATCH` the target `Created` node and **fail/roll back when it is absent** — which is precisely the divulged-target case (§6 step 6 / §12.8) — so they **cannot** be reused unmodified there (create a placeholder `Created` stub, or omit the `TARGET`/`CONSUMES` edge for unheld targets).
6. **Participant Neo4j config** — CLI/config shape for a participant's own store connection (uri/user/pass), and how the multi-participant test wires each participant to its own container.
7. **Participant store watermark** — how P records "applied through `sequence` N" (a `Counter`-style node vs. per-event `sequence` property) and how that interacts with the reused Layer-1 `offset` counter.
8. **Projection representation + `referenced_existing`** — how a (possibly pruned, multi-rooted) projection is represented as an input the Layer-1 validators accept (a sub-`Transaction`/action-set), and their behavior when an ancestor or referenced contract's info is absent from P's view (absent → `Unknown`, best-effort — see §6). The `referenced_existing(tx)` helper (§6 step 2) is **private to `altcanton-ledger`** — `altcanton-view` must lift it to a shared location or re-implement it. And: is a party-witnessed *sub-tree* extracted or just the *set* of witnessed actions? Note the projection function reads the snapshot to resolve target signatories, so `Unknown` targets there are also best-effort.
9. **`Unknown`-tolerant consistency** — the one genuine change to reused validation logic (§4/§6): either add a tolerant mode/flag to `check_consistency` (absent/`Unknown` targets tolerated instead of rejected) or pre-restrict the consistency check to the contracts P holds. Pick one; keep the stock Layer-1 behavior intact for Layer 1.
10. **Backpressure / draining** — the participant drains the gRPC stream into a local FIFO and processes serially (§6). Decide the buffer discipline (unbounded vs. bounded-with-explicit-error) and the overrun behavior (surface as error now; durable catch-up is deferred, §11), so a live-but-busy participant is never silently dropped by the sequencer mid-stream.
