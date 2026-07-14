# alt-canton — Layer 3 (3a): Multi-process node + transport skeleton with total-ordered sequencing

**Status:** In review (drafted 2026-07-14)
**Scope:** The first sub-project of **Layer 3 (consensus / multi-participant synchronization)**. Layer 3 is decomposed into ordered sub-projects (see §2); this spec is **3a — the multi-process node/transport/sequencing substrate**. Later sub-projects (per-participant storage, sequenced commit ordering + conflict resolution, confirmation/mediator) are out of scope here and get their own spec→plan→implementation cycles.

## 1. Purpose

Layer 1 answers "is transaction T a legal extension of committed state G?" and commits it against a *single authoritative graph*. Layer 3 owns the **transaction-request lifecycle** across **multiple independent participants** — request admission, global/commit ordering, cross-node causality, and conflict resolution — invoking Layer 1's rules rather than redefining them (Layer 1 §1).

Per the pilot's decisions (2026-07-14), Layer 3 targets the **real Canton topology**: participants and the synchronizer are **independent OS processes** communicating over a **real transport (gRPC)**. A profound consequence, endorsed explicitly: **there is no single authoritative Neo4j graph anymore.** Each participant will hold only its own parties' **projection** in its own store; the global ledger is *virtual* (the union of projections), exactly as the DA causality-graph theory frames it (`docs/theory/ledger-model-foundations.md` §0/§2). The graph-native "materialize the DAG, answer causality by reachability" bet now applies **per-participant**.

This sub-project (3a) stands up that multi-process substrate and proves the synchronizer's foundational service — **total-ordered broadcast** (the sequencer). It deliberately contains **no ledger logic**: no validation, no per-participant ledger storage, no confirmation/mediator, no conflict resolution. It is the transport + node-lifecycle foundation everything else runs on.

## 2. The system this fits into — Layer 3 decomposition

Layer 3 (multi-participant + synchronizer) is too large for one spec; it decomposes into ordered sub-projects, each its own spec→plan→implementation cycle:

- **3a — Node + transport skeleton + total-ordered sequencing** (no storage — see §5) — *this spec*.
- **3b — Partial per-participant views (projection as stored state).** Each participant stores only its parties' projection; introduces the per-participant **store port *and* its tech** (Neo4j-per-participant vs in-memory — the whole storage concern is **deferred from 3a to 3b**, where it first has a consumer) and the §1 projection-consistency + stakeholder-completeness invariants.
- **3c — Sequenced commit ordering + conflict resolution.** The synchronizer's total order drives commit order; double-spend among competing requests resolves by order (first-sequenced consumer wins).
- **3d — Confirmation protocol + mediator.** The Canton transaction flow: a confirmation request is sequenced and delivered to informee participants; each validates its projection (Layer 1 rules + Layer 2 conformance on its view) and confirms; the mediator aggregates per the confirmation policy and emits the commit/reject verdict.

**Single synchronizer.** Layer 3 uses **one synchronizer** for now. Per theory §2, privacy-aware vector clocks become load-bearing across *multiple* synchronizers / reassignment; with a single synchronizer the total order is the ordering authority and vector clocks stay deferred (revisited in 3b/3c, not 3a).

## 3. Deployment topology

- **Synchronizer process** (×1): a binary running a gRPC server. In Canton the synchronizer hosts the **sequencer** (total ordering + delivery) and the **mediator** (confirmation aggregation). 3a implements **only the sequencer**; the mediator is 3d. Whether sequencer and mediator are ultimately separate processes is a 3d decision — in 3a the synchronizer is one process exposing the sequencer service.
- **Participant processes** (×N): binaries that connect to the synchronizer as gRPC clients — submit requests and subscribe to the ordered delivery stream. Pure transport clients in 3a (no ledger state; see §5).

Transport: **gRPC via `tonic`/`prost`, local and minimal** — no TLS, no authentication, no service discovery, no reconnect/retry policy beyond surfacing gRPC errors. Plaintext localhost. The focus is the ledger protocol; the transport is real but not production-hardened.

## 4. The gRPC contract (`altcanton-proto`)

A `.proto` service compiled with `tonic-build` into `prost` types. Minimal `Sequencer` service:

```proto
service Sequencer {
  // A participant submits an opaque request payload for global ordering.
  rpc Submit(SubmitRequest) returns (SubmitResponse);
  // A participant subscribes to the totally-ordered delivery stream.
  rpc Subscribe(SubscribeRequest) returns (stream SequencedMessage);
}

message SubmitRequest   { string sender = 1; bytes payload = 2; }  // sender = participant/node id
message SubmitResponse  { uint64 sequence = 1; }                    // the assigned global sequence number
message SubscribeRequest{ string subscriber = 1; }                  // node id; (from-offset resume is 3b+)
message SequencedMessage{ uint64 sequence = 1; string sender = 2; bytes payload = 3; }
```

`payload` is **opaque bytes** in 3a (later sub-projects put the confirmation-request/transaction structures here). No interpretation of the payload occurs in 3a.

## 5. Components (new crates)

| Crate | Responsibility | Kind |
|-------|----------------|------|
| `altcanton-proto` | The `.proto` + generated gRPC/`prost` types; the shared wire contract. `tonic-build` in `build.rs`. | lib |
| `altcanton-sync` | Synchronizer node: a `tonic` server implementing `Sequencer` — assigns a monotonic global sequence number (from a counter) and fans each message out to all open subscriber streams **in sequence order**. **No payload log/retention in 3a** — a live subscriber receives messages sequenced after it registers; retention for replay/from-offset arrives with durability (3b+). | lib + `main.rs` binary |
| `altcanton-participant` | Participant node: connects to the synchronizer, `Submit`s, and consumes the `Subscribe` stream (logging the ordered messages it receives). A pure transport client in 3a — **no store**. | lib + `main.rs` binary |

**No store seam in 3a.** The participant does not read or write any ledger state in 3a, so it carries no storage abstraction — introducing a `ParticipantStore` port with a no-op impl now would be an abstraction with no consumer (YAGNI). Per-participant storage (the port *and* its tech choice) is introduced in **3b**, where it gains a real consumer.

Config: nodes take CLI args (via `std::env`/a tiny parser): synchronizer — `--listen <addr>`; participant — `--id <node-id> --parties <p1,p2,...> --synchronizer <addr>`. (`--parties` is carried now for node identity/wiring but unused by 3a's logic; it becomes meaningful in 3b/3d.)

## 6. Sequencing semantics (the core guarantee)

The core guarantee 3a proves is **total-order agreement**, not run-to-run determinism:

- **One global order (agreement):** a single serialization point (an actor task over an mpsc, or a `Mutex` over a monotonic counter + the subscriber set) assigns every submission a **strictly increasing, gap-free** `sequence`. Because that point is the only writer, there is exactly one global order, and **all subscribers observe that same order identically**.
- **Broadcast:** every open subscriber receives every message sequenced while it is subscribed, in `sequence` order, with no per-subscriber reordering. The **sender also receives its own submission** on its own subscribe stream if subscribed (the sequencer delivers to all recipients, Canton-style).
- **Registration-before-response (defines "connected"):** the `Subscribe` handler registers the subscriber's delivery channel at the serialization point **before** it returns the response stream to the client. So once a client's `Subscribe` call has returned, it is guaranteed registered and will receive every message sequenced *after* that point — this is precisely what lets a client reliably **subscribe, then submit** (criterion 1) with no lost-message race. "A subscriber connected at submit/sequence time" means "its `Subscribe` response has returned."
- **"Gap-free" is a property of the global assignment**, not of any one subscriber's view: sequence numbers have no holes globally; a subscriber that connects late sees a **contiguous suffix** (from its subscribe point onward), never a replay of earlier messages (live-only — Open Point #3).
- **What is *not* guaranteed:** the *specific* global order across runs. Which of two concurrently-submitted messages gets the lower `sequence` depends on their arrival order at the serialization point (network + scheduling), which is nondeterministic. The guarantee is that whatever order is chosen, every subscriber sees *that* order — not that a given pair of submissions always lands in the same relative order. (Tests must therefore assert *agreement* between subscribers, and control arrival order themselves if they need a specific order.)
- 3a does **not** deduplicate, validate, persist, or gate submissions — every submission is sequenced and delivered.

## 7. Error handling

- gRPC/connection failures surface as `tonic::Status` to the caller; the participant client treats a broken stream/submit as an error to log and (minimally) exit or reconnect — no elaborate retry policy in 3a.
- The synchronizer's serialization point is the single writer; a slow/dead subscriber must not stall ordering (bounded per-subscriber channel; a subscriber that can't keep up is dropped, logged — it does not block the global order). This "one slow subscriber can't stall the sequencer" property is a 3a design requirement.

## 8. Success criteria (3a)

1. **Total-order agreement:** with the synchronizer up and two participant clients **subscribed first** (before any submit — 3a is live-only, so late subscribers would legitimately see a different suffix), when both then submit, **both subscriber streams observe the identical total order** of all submissions. The test asserts the two received sequences are *equal*, not that they match a pre-chosen order (§6).
2. **Monotonic, gap-free sequencing:** assigned `sequence` numbers are strictly increasing and contiguous; `Submit` returns the same `sequence` the message is delivered under.
3. **Full broadcast:** every submitted message is delivered to every subscriber connected at submit time.
4. **Slow-subscriber isolation:** a subscriber that stops reading does not stall sequencing or delivery to other subscribers (it is dropped, others proceed).
5. **Real gRPC boundary (not a function-call shortcut):** the integration test starts the `tonic` server and connects real gRPC clients over localhost — the sequencing/broadcast is exercised through the actual wire contract (§4), not by calling a Rust function directly. (Server and clients run as tasks in one test process; that they *also* build as **separate binaries** is criterion 6 — the test does not spawn OS processes.)
6. **Builds as independent binaries:** `altcanton-sync` and `altcanton-participant` produce runnable binaries that connect over the configured address.

## 9. New dependencies

`tonic` (gRPC), `prost` (protobuf messages), `tonic-build` (build-dep, codegen). This is the project's **first networking stack**. Build requires `protoc` on the toolchain, or `tonic-build`/`prost-build`'s vendored/`protoc-bin` path — the plan pins the exact mechanism so the build is self-contained. Added to `[workspace.dependencies]`.

## 10. Charter update

`CLAUDE.md`'s project-goal sentence ("re-implements that model rather than the full Canton protocol/networking stack") is now stale. The plan will update it to reflect the endorsed direction: **independent-process, real-transport (gRPC) multi-participant, still focused on the ledger model — a minimal/local transport, not a production networking stack.** Exact wording proposed with the plan.

## 11. Non-Goals (3a — later sub-projects or out of scope)

- Any ledger validation, commit, or per-participant ledger **storage** (3b) — 3a has no store at all, not even a seam.
- Sequenced **commit ordering** and **conflict resolution** (3c).
- **Confirmation protocol / mediator** (3d).
- Persistence/durability of the sequencer log (in-memory in 3a).
- TLS, authentication, authorization of nodes, service discovery, multi-synchronizer, reconnect/retry policy, back-pressure tuning beyond slow-subscriber isolation.
- Vector clocks / causal summaries (deferred; see §2).

## 12. Open Points (to resolve in the implementation plan)

1. **`protoc` provisioning** — rely on a system `protoc`, or vendor via `protoc-bin-vendored` / `prost-build`'s bundled compiler, so `cargo build` is self-contained on the dev/CI toolchain. Plan picks one.
2. **Async runtime shape** — `tokio` multi-thread (already a workspace dep) for both binaries; confirm the sequencer serialization point is an actor task (mpsc) vs. a `tokio::sync::Mutex` over shared state. Plan picks the simpler correct one.
3. **Live-only delivery (decided; confirm)** — `Subscribe` delivers only messages sequenced after registration (no replay / no from-offset); "connected" is defined by the registration-before-response rule (§6). From-offset resume belongs with durable retention (3b+). This is settled for 3a; flagged only so the plan makes the live-only choice explicit in tests.
4. **Node identity** — a plain string id in 3a (`sender`/`subscriber`); richer identity (keys, party hosting maps) arrives with 3b/3d.
