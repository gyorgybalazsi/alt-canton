# alt-canton Layer 2 WASM boundary vs. DA's Polyglot Canton whitepaper

**Status:** Design comparison (drafted 2026-07-11)
**Purpose:** Record how alt-canton's Layer 2 execution-boundary choice compares to Digital Asset's own reference design for Rust→WASM contracts, so the alignments and the deliberate divergences are explicit and revisitable.

This is a *comparison*, not a spec. The Layer 2 design it compares against is `docs/superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md`.

## Source

Digital Asset, **"Polyglot Canton: Towards an open language ecosystem and EVM compatibility with privacy on Canton Network"** (whitepaper, 2025), §4 *"Wasm-based Smart Contracts in Canton"* — §4.1 the interpreter integration, §4.2 the surface-language experience. The implementation work it references is [daml PR #20159](https://github.com/digital-asset/daml/pull/20159), integrating the [Chicory](https://github.com/dylibso/chicory) Wasm runtime.

Whitepaper index: <https://www.canton.network/whitepapers>.

## Why this matters

alt-canton reimplements the Canton ledger model in Rust + Neo4j. Layer 2 runs Rust→WASM contract code to produce the typed `Transaction` that Layer 1 validates. DA's whitepaper is the single most relevant external design: it solves *exactly* this problem — running non-Daml (Rust/AssemblyScript) contracts against the real Canton engine. Independent convergence on a decision is strong evidence it's right; a deliberate divergence is a decision we should be able to defend.

## The core alignment: both choose bidirectional host imports

The central architectural question is the shape of the host↔guest boundary: does the WASM guest **return a description** of a transaction (pure emit / reified AST), or does it **call back into the host** for ledger effects mid-execution?

**Both alt-canton and DA choose host imports (bidirectional).** In DA's design the interpreter (guest) calls host functions `createContract` and `exerciseChoice` for consequences (declared in a Scala trait `WasmHostFunctions`); the host records them into a *partial transaction builder*. alt-canton's Layer 2 does the same: the guest calls host-imported `create` / `exercise` / `fetch`, and the host interpreter accumulates the Layer-1 `Transaction`.

This is the decision that matters most, and we make the same call DA did. Neither of us uses pure-emit or a reified AST — both are rejected for the same reason: only host imports let a choice body **branch on a value read from the ledger** (`let x = fetch(cid); if x.amount > k { … }`), which is the whole point of running contract code rather than trusting a pre-formed transaction.

## The comparison, dimension by dimension

| Dimension | DA Polyglot Canton (§4) | alt-canton Layer 2 | Relationship |
|---|---|---|---|
| **Runtime** | Chicory (JVM-based Wasm interpreter) | Wasmtime (Rust) | **Forced divergence** — DA's host is the JVM Canton engine, so it needs a JVM runtime; alt-canton's host is Rust. |
| **Boundary shape** | Host imports: guest calls `createContract`/`exerciseChoice` | Host imports: guest calls `create`/`exercise`/`fetch` | **Aligned** — the load-bearing decision. |
| **ABI / marshalling** | Raw Wasm imports/exports; manual `(ptr:i32, len:i32)` bytestrings; guest exports `alloc`/`dealloc` | **WebAssembly Component Model + WIT**; typed values cross the boundary | **Deliberate divergence** — see below. |
| **Value encoding** | Daml-LF values, protobuf-serialized (`LfValueCoder`) | Opaque JSON now; canonical encoding deferred | **Divergence, deferred** — we have no LF; §12 #1 open. |
| **Choice-body model** | Imperative host calls; no explicit `Update` monad | Imperative host calls; no explicit `Update` monad | **Aligned** — see "The monad" below. |
| **Metadata purity** | Two host-fn sets: `PureWasmHostFunctions` (create/exercise **throw**) vs. `UpdateWasmHostFunctions` | Metadata exports linked against a host where `create`/`exercise`/`fetch` **trap** | **Aligned** — adopted from DA. |
| **Interface / dispatch** | Naming convention (`SimpleTemplate_signatories`, `SimpleTemplate_increment`, …) | Fixed generic WIT exports; guest dispatches by template/choice string internally | **Divergence** — DA flags a WIT-like "ABI description" as *future work*; we start there. |
| **Determinism** | Fresh interpreter per call; threads/SIMD off; NaN canonicalization; globals-under-projection hazard called out | Fresh `Store` per call; fuel; memory ceiling; threads/SIMD off; NaN handling | **Aligned**, and we import DA's globals-under-projection insight. |
| **Package identity** | Package id = hash of Wasm module bytes | Same intent; contract-instance content-addressing deferred (§12 #1) | **Aligned in principle**, instance-id deferred. |
| **Cross-language calls** | Rust↔Daml interop via shared LF values; engine builds tx + checks auth | Out of scope — single-language (Rust) contract model | **Divergence by scope** — no Daml/Speedy to interoperate with. |

## The three deliberate divergences, and why

### 1. Component Model + WIT instead of raw bytestrings

DA hand-rolls the boundary: `(ptr, len)` tuples, guest-exported `alloc`/`dealloc`, protobuf encode/decode on both sides, and dispatch by function-name convention. This is **not** a considered preference — it's forced. Chicory (their JVM runtime) did not offer the Component Model, so they had to marshal complex types over Wasm's primitive-only core ABI by hand. The whitepaper explicitly lists a WIT-like "ABI description similar to Ethereum's ABI JSON" as *future work*.

alt-canton runs on Wasmtime, which **does** support the Component Model. So we get DA's exact architecture (host imports, pure/update split, fresh instance per call) with typed values crossing a WIT-declared boundary and no hand-written marshalling. We adopt DA's *architecture* and skip DA's *plumbing*. Where DA wants to end up (a language-neutral ABI description), we start.

**Cost of the divergence:** the Component Model is newer and imposes its own toolchain (`cargo component`, `wasmtime::bindgen!`). We accept this — the `/Users/gyorgybalazsi/wasm` reference already proves the path in Rust.

### 2. No explicit `Update` monad — imperative host calls

The Layer 1 spec (§3) describes a choice body as a "do-block-style `Update` monad." DA's design shows the explicit monad type is **unnecessary**: a choice body is straight-line imperative Rust that calls host functions, and the monadic properties emerge from the environment, not from a type in the guest:

- **Bind** = the return value of a host call. `createContract(...)` returns a `ContractId`; `exerciseChoice(...)` returns the choice result. The guest feeds these into later calls like any Rust value.
- **All-or-nothing** = the guest returns an error → the host discards the partial transaction; and a fresh sandbox per call means no state survives a failed attempt.

alt-canton makes the same call: satisfy §3's two required properties (bind, all-or-nothing) without reifying a monad. In a non-functional language this is simpler to build and far nicer to write contracts against. This is a **wording reconciliation** with §3, not a semantic weakening — imperative typed host calls are exactly *not* the "raw emit-graph-writes API" §3 warns against.

### 3. Opaque JSON payloads now; canonical serialization deferred

DA reuses the mature Daml-LF value hierarchy and its protobuf codec for all data crossing the boundary and for content-addressing (package id = hash of module bytes). alt-canton has no LF. For this cycle we pass payloads as opaque JSON across the WIT boundary (matching how Layer 1 already stores `arguments`), and **defer** the canonical-serialization + content-addressed-`contract_id` decision (Layer 1 §12 #1) to a follow-up. DA's answer — *a typed value IR plus a canonical (protobuf) encoding* — is the template for that follow-up, not a commitment for this cycle.

## What we adopt directly from DA

- **The pure/update host-function split** to *enforce* (not merely trust) that signatory/observer/controller computation is side-effect-free. Layer 1 §5 says party roles are "pure functions over args"; DA shows how to make that a hard guarantee — link metadata exports against a host where the effectful imports trap.
- **Fresh instance per call**, in both interpretation and re-interpretation, with the **globals-under-projection** rationale: under Canton projection, a re-validating participant executes only *its* view of the transaction, so any mutable Wasm global carried between actions could diverge. This is the non-obvious reason a fresh sandbox is mandatory, not just hygienic — worth capturing in the conformance design.
- **Package id = hash of module bytes** as the model for code identity (the `code_ref` on a `Created` node), aligning with Layer 1 §12 #1.

## One-line summary

DA's production design **independently converges** on alt-canton's Option A (bidirectional host imports, fresh sandbox per call, pure/update split), which is strong validation of the core choice. alt-canton **deliberately diverges** at a lower level — Component Model + WIT instead of hand-rolled bytestrings, no explicit `Update` monad, and deferred canonical serialization — implementing DA's architecture at a higher, safer abstraction that DA itself names as its own future direction.

## References

- [Polyglot Canton whitepaper (PDF)](https://www.canton.network/hubfs/Canton%20Network%20Files/whitepapers/Polyglot_Canton_Whitepaper_11_02_25.pdf) — §4.
- [daml PR #20159 — Wasm engine integration](https://github.com/digital-asset/daml/pull/20159).
- [Chicory Wasm runtime](https://github.com/dylibso/chicory).
- alt-canton Layer 1 spec — `docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md` (§2 WASM boundary, §3 transaction/monad model, §5 party roles, §8 conformance, §12 open points).
- alt-canton Layer 2 execution-boundary spec — `docs/superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md`.
