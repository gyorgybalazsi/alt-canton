# alt-canton — Layer 2: WASM Execution Boundary + Interpreter

**Status:** In review (drafted 2026-07-11)
**Scope:** First sub-project of Layer 2 (command processing / WASM execution). Covers the host↔guest execution boundary, the interpreter that produces a Layer-1 `Transaction`, the pure/update metadata split, and the sandbox/determinism model. **Deferred to a follow-up sub-project:** canonical payload serialization, content-addressed `contract_id`s, and author-facing code-generation tooling (see Non-Goals).

This spec builds on the Layer 1 design (`docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md`) and takes its `Transaction` type and `validate_and_commit` entrypoint as the fixed interface to produce for. Its central choices are compared against Digital Asset's reference design in `docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md`.

## 1. Purpose

Layer 2 runs Rust→WASM smart-contract code and, by interpreting a choice body, produces the typed `Transaction` (`altcanton-model`) that Layer 1 validates and commits. It is the home of the ledger model's **conformance** condition, which Layer 1 explicitly defers here (Layer 1 §8): *every top-level action is the result of a valid interpretation of the contract code.* In alt-canton, "the contract model `M`" **is** the set of transactions the Rust→WASM code can emit, so conformance is exactly "interpret the code."

This sub-project delivers the **execution boundary and interpreter** — the mechanism by which contract code becomes a `Transaction`. It does **not** yet deliver the typed payload system or canonical serialization (those are a separable follow-up; §10).

Layer 2 sits above Layer 1 and below command processing: it answers *"given contract code, a target contract, a choice, and an argument, what transaction does the code produce?"* It does not decide *which* commands to run or in what order (that is the rest of command processing and, above it, consensus — Layer 3).

## 2. The Interface to Layer 1 (fixed)

Layer 2 produces the type Layer 1 already defines in `altcanton-model` (unchanged by this spec):

```
Transaction { submitters: Vec<PartyId>, roots: Vec<Action> }
Action = Create | Exercise | Fetch
ContractRef = Existing(ContractId) | Local(LocalId)
```

- A `Create` carries `code_ref`, `signatories`, `observers`, and opaque `arguments`.
- An `Exercise` carries `target: ContractRef`, `choice`, `actors`, `choice_observers`, `argument`, `consuming`, and `consequences: Vec<Action>` — the transaction tree.
- A `Fetch` carries `target` and `actors`.
- `ContractRef::Local(LocalId)` references a contract created **earlier in the same transaction** (create-then-use).

The interpreter's job is to build this value and hand it to `altcanton_ledger::validate_and_commit(store, tx)`. Party-role sets (`signatories`, `observers`, `actors`, `choice_observers`) are **computed by contract code** and recorded on the actions; Layer 1 trusts them, and *that they match what the code computes is conformance* (Layer 1 §5, §8).

## 3. Boundary Architecture: Bidirectional Host Imports on the Component Model

**Decision: the guest calls host-imported ledger functions mid-execution (Option A); the host accumulates the `Transaction`.** The guest is *not* a pure function that returns a finished transaction. This is the only boundary shape that lets a choice body branch on a value read from the ledger (`fetch` result, nested-`exercise` result) — the reason to run contract code at all. Digital Asset's Polyglot Canton whitepaper independently makes the same choice (see comparison doc).

We implement it on the **WebAssembly Component Model** with a **WIT contract**, using Wasmtime's `bindgen!` on the host and `cargo component` on the guest — the model proven in `/Users/gyorgybalazsi/wasm`. Typed values cross the boundary; there is no hand-written `(ptr, len)` marshalling.

### 3.1 The WIT world (shape, not final signatures)

A contract package is one WASM component implementing a fixed world. Host **imports** are the ledger operations; guest **exports** are the entry points the interpreter calls. Payloads (`args`, `contract-arg`, `choice-arg`, results) are **opaque bytes** (`list<u8>`, JSON for now — §7); parties and ids are strings.

```wit
world contract {
    import ledger: interface {
        create:   func(code-ref: string, args: list<u8>) -> string;                    // contract-id
        fetch:    func(cid: string) -> result<list<u8>, string>;                       // contract args
        exercise: func(cid: string, choice: string, arg: list<u8>) -> result<list<u8>, string>; // choice result
        log:      func(msg: string);
    }

    // Update expression: run a choice body, emitting consequences via the ledger imports.
    export exercise-choice: func(template: string, contract-arg: list<u8>,
                                 choice: string, choice-arg: list<u8>) -> result<list<u8>, string>;

    // Pure metadata expressions (see §5 — linked against a trapping ledger).
    export signatories:      func(template: string, contract-arg: list<u8>) -> list<string>;
    export observers:        func(template: string, contract-arg: list<u8>) -> list<string>;
    export controllers:      func(template: string, contract-arg: list<u8>,
                                  choice: string, choice-arg: list<u8>) -> list<string>;
    export choice-observers: func(template: string, contract-arg: list<u8>,
                                  choice: string, choice-arg: list<u8>) -> list<string>;
    export consuming:        func(template: string, choice: string) -> bool;
    export precond:          func(template: string, contract-arg: list<u8>) -> result<_, string>;
}
```

A package may define many templates and choices; rather than per-template exports (DA's naming convention, forced by the absence of a structured interface), the world is **fixed and generic** and the guest dispatches on the `template`/`choice` strings internally. Exact signatures are settled in the plan; this world is the shape.

### 3.2 The interpreter (host side)

The interpreter owns a **partial-transaction builder** and links the WASM component against a host that appends to it. **Resolving a contract** — an existing committed one *or* a `Local` one created earlier in this transaction — yields its `code_ref`, its stored create-`arguments`, and its `signatories`. The interpreter enforces **neither consistency nor authorization**: it produces a *candidate* `Transaction` that `validate_and_commit` re-checks against committed state (§8, Layer 1 §7). Its only job is faithful interpretation.

- **Entry.** A submitted command carries `(submitters, target, choice, choice-arg)` — or, for a create-only command, `(submitters, code-ref, create-args)`. The interpreter records `Transaction.submitters` from the command, then produces the root action by running the command's target through the **same `exercise` procedure below** (a root exercise is just a top-level one), or the **`create` procedure** for a create-only command.
- **`create(code-ref, args)`.** The host loads the `code-ref`'s **component** (which may differ from the caller's), evaluates its `precond` and aborts on failure, computes `signatories`/`observers` via that component's pure exports (§5) over `args`, assigns a fresh `LocalId`, records a `Create` action at the current tree position, and returns a `contract-id` string encoding the `LocalId`. Later `fetch`/`exercise` on that id resolve to `ContractRef::Local`.
- **`exercise(cid, choice, arg)`.** The host resolves `cid` to its `code_ref` + create-`arguments`, loads that component, computes `consuming`/`controllers`/`choice-observers` (the controllers become the action's `actors`), then **recursively interprets** the choice body — calling `exercise-choice(template, contract-arg = the target's create-arguments, choice, arg)` in a fresh instance — collecting its consequences as a subtree. It appends an `Exercise` action (target, `actors`, `choice_observers`, `consuming`, `argument = arg`, that subtree) as a consequence of the current node and returns the nested choice result to the caller. This recursion materializes the `CONSEQUENCE` tree.
- **`fetch(cid)`.** The host resolves `cid`, records a `Fetch` action (target + `actors`), and returns the target's stored `arguments` to the guest — the ledger read that enables value-dependent branching.
- **Ledger-op failure.** If a host import cannot proceed (target unresolvable, `precond` unmet), it returns `Err` to the guest. This cycle, the mid-level library propagates any such `Err` (via `?`), so the choice **aborts** and the interpreter treats an `Err` return from the root as a **discarded** transaction (all-or-nothing; §4). *Catching* a ledger error to continue — which would require rolling back the failed sub-action's partial subtree — is out of scope this cycle (§12 #6).
- **Completion.** When the root export returns `Ok`, the builder holds a complete candidate `Transaction`, which goes to `validate_and_commit`.

The interpreter reads existing contracts through Layer 1's `LedgerStore` port (or a Layer-1-provided read facade), against a **consistent snapshot** for the duration of one interpretation; it opens no Neo4j access of its own. Because a guest may `fetch`/`exercise` a contract chosen at run time, those reads occur *inside* synchronous host imports over an async store — how that is bridged (Wasmtime async host calls vs. bounded prefetch) is §12 #7.

## 4. The Contract-Author Model: Imperative Host Calls, No Explicit Monad

**Decision: a choice body is straight-line imperative Rust that calls the ledger imports; there is no reified `Update` monad type.** The Layer 1 spec (§3) requires two properties of a choice body — **bind** (one update's result feeds the next) and **all-or-nothing failure** — and both are satisfied without a monad type:

- **Bind** is the return value of a host call: `let cid = create(...); exercise(cid, ...)`, or `let iou = fetch(cid); if decode(iou).amount > k { ... }`.
- **All-or-nothing** is the guest returning `Err` (→ the host discards the partial transaction) plus the fresh sandbox per call (§6), so no partial effect survives a failure.

This is a **wording reconciliation** with Layer 1 §3, not a semantic weakening: typed imperative host calls are precisely *not* the "raw emit-graph-writes API" §3 warns against. A mid-level guest library (`Template`/`Choice` traits, typed wrappers over the raw imports) gives authors the ergonomic surface; the shape follows DA's mid-level library but over Component-Model bindings instead of hand-rolled bytestrings. *Pilot-confirmed 2026-07-11: drop the explicit monad.*

## 5. Pure vs. Update: Enforcing Metadata Purity

Party-role and precondition expressions (`signatories`, `observers`, `controllers`, `choice-observers`, `precond`, `consuming`) must be **pure functions of their arguments** — Layer 1 trusts their results as the authorization metadata on every action (Layer 1 §5). We *enforce* purity rather than trust it, adopting DA's split:

- **Update calls** (`exercise-choice`) are instantiated against the **real** `ledger` host, whose `create`/`exercise`/`fetch` append to the builder.
- **Metadata calls** are instantiated against a **trapping** `ledger` host, whose `create`/`exercise`/`fetch` immediately trap. A metadata expression that tries to cause a ledger effect fails loudly instead of silently corrupting the transaction.

Because each call gets a fresh instance (§6), the interpreter simply chooses which host to link per call.

## 6. Determinism & Sandbox

Conformance requires that re-interpreting the same code against the same state yields the same transaction, on any participant. The sandbox is the `/Users/gyorgybalazsi/wasm` model, hardened for determinism:

- **Fresh `Store`/instance per call** — for every pure and every update call, during both interpretation and re-interpretation. No global state crosses calls. This is not just hygiene: under Canton **projection**, a re-validating participant executes only *its* view of the transaction, so any mutable Wasm global carried between actions could diverge across participants (DA's globals-under-projection hazard). A fresh instance per call removes the hazard.
- **Fuel metering** — a runaway guest traps instead of pinning a core. The fuel limit is a **fixed protocol constant, identical on every participant**, so *whether* a guest traps is itself deterministic; a per-node limit would make trapping vary across participants and break conformance.
- **Memory ceiling** — via `StoreLimits`.
- **No ambient capabilities** — the guest gets only the `ledger` imports; no WASI, filesystem, network, or clock.
- **Nondeterminism sources disabled/handled** — threads and SIMD off; floating-point NaN handled (canonicalization or instrumentation) if floats are permitted at all.

## 7. Payloads (this cycle: opaque JSON)

Payloads (`create` arguments, `choice` arguments, choice results, fetched contract args) are **typed inside the guest** but cross the WIT boundary and are stored by Layer 1 as **opaque bytes** — JSON for this cycle, matching how Layer 1 already stores `arguments` (`serde_json::Value`). The guest serializes/deserializes with `serde_json`. Choosing a **canonical** encoding (a prerequisite for content-addressed `contract_id`s) is explicitly **out of scope here** and deferred to the payload/serialization sub-project (§10, Layer 1 §12 #1). DA's answer — a typed value IR plus a canonical protobuf encoding — is the template for that follow-up.

## 8. Conformance

With this boundary in place, **conformance is re-interpretation**: given a committed transaction and the committed state it was validated against, re-running the referenced contract code in the sandbox must reproduce the same `Transaction` (same tree, same party-role sets, same payloads — byte-identical under this cycle's JSON, and canonically encoded once §7's follow-up lands). This sub-project establishes the mechanism (deterministic interpreter + fresh sandbox) that makes re-interpretation well-defined; a full re-interpretation *check* wired into validation is completed once canonical serialization exists (§10). Party-role correctness — the specific fact Layer 1 trusts — is a conformance obligation discharged here: the metadata exports are the authority, run under the pure/update split (§5).

## 9. Crate Architecture (proposed — confirm before creating)

Following Layer 1's ports-and-adapters split. New crates are **proposed**, not created by this spec:

| Crate | Responsibility | Depends on |
|-------|----------------|------------|
| `altcanton-execution` (host) | The interpreter: Wasmtime host, WIT `bindgen!`, partial-transaction builder, pure/update host implementations, sandbox config. Produces a `Transaction`. | `model`, `wasmtime`, (Layer 1 read facade) |
| `altcanton-contract` (author model layer) | **In scope.** The contract-author surface — `Template`/`Choice` traits + typed `create`/`fetch`/`exercise` helpers — alt-canton's analogue of Daml's model layer, since the intended users *write their own smart contracts* (criterion §11 #6). Pure Rust (`serde` only), compiles native + `wasm32`; carries **no** WIT/bindings, so author logic is natively unit-testable. | `serde`, `serde_json` |
| example guest contracts (`counter`, `iou`, `probes`) | Contracts written on `altcanton-contract`, compiled to WASM component fixtures (§11). A guest cdylib adds only the generated bindings, a `HostLedger` forwarding impl, and a `(template, choice)`→type dispatch `match`. | `altcanton-contract`, `wit-bindgen-rt` |

The seam is the **WIT world** (§3.1): the host and each guest cdylib are generated from it, so neither hand-writes marshalling. Contract authors, however, never see the WIT — they work against `altcanton-contract`. This resolves §12 #3: the model-layer *types* are shared via `altcanton-contract`; the WIT *bindings* stay per-cdylib (each `cargo component` crate generates its own).

## 10. Non-Goals (deferred)

- **Canonical payload serialization and content-addressed `contract_id`s** (Layer 1 §12 #1) — the next Layer 2 sub-project. This cycle uses opaque JSON.
- **Author-facing code generation** — deriving the guest exports and typed codecs from a template/choice definition (DA's future-work ABI). Contracts are hand-written this cycle.
- **Command processing above the interpreter** — mapping client commands/DAML-style submissions to interpreter entry calls, batching, command dedup.
- **Cross-language / Daml interop** — alt-canton has no Speedy engine to interoperate with; single-language (Rust) contract model.
- **Contract keys** — excluded from the model at Layer 1; no key lookup imports.
- **A richer typed value system** beyond what JSON payloads need this cycle.

## 11. Success Criteria

This sub-project is done when all hold:

1. **Two hand-written Rust contracts** compile to WASM components and run through the interpreter: e.g. an `Iou` (issue → transfer/consuming exercise producing a new `Iou`) and a `Counter` (increment). Each produces a `Transaction` that `validate_and_commit` **accepts**, with correct tree shape and party-role edges.
2. **Value-dependent branching works** — a choice body that `fetch`es a contract and branches on a decoded field produces the branch-appropriate transaction, demonstrating real monadic bind across the boundary (the property pure-emit cannot provide).
3. **Nested exercise builds the tree** — a choice that exercises another contract yields the correct `CONSEQUENCE` subtree and threads the nested choice result back.
4. **Metadata purity is enforced** — a `signatories`/`controllers` export that attempts `create`/`exercise`/`fetch` **traps** (pure/update split, §5), verified by a test.
5. **Determinism** — interpreting the same command against the same state twice yields byte-identical `Transaction`s; a guest using a mutable global does not leak state across calls (fresh-instance guarantee, §6).
6. **Author model layer** — a smart contract is written using `altcanton-contract`'s `Template`/`Choice` traits and typed `create`/`fetch`/`exercise` helpers, with **no** reference to the WIT/WASM bindings in the author's code, and its choice logic is unit-tested **natively** against a mock `Ledger` (no WASM). This exercises the intended contract-author workflow — alt-canton's analogue of Daml's model layer, where users write their own smart contracts (§9). The example guests (criteria 1–5) are themselves written on this layer.

## 12. Open Points (to resolve in the plan)

1. **Contract read access.** Exact facade the interpreter uses to read existing contracts' `code_ref`/`arguments`/party sets — reuse Layer 1's `LedgerStore` port directly, or a narrower Layer-2 read trait. Affects the crate dependency direction.
2. **`contract-id` encoding for local refs.** How `create` returns an id the guest can pass back and the host resolves to `ContractRef::Local` — and how it coexists with existing `ContractId` strings (`"{offset}#{index}"`) before content-addressing lands (§7).
3. **Guest ↔ model type sharing — resolved (§9).** Contract authors depend on `altcanton-contract` (pure `serde`, compiles to `wasm32`), which is the shared type/trait surface; it does **not** reuse `altcanton-model` (which pulls host-only deps). The WIT bindings stay per-cdylib.
4. **Recursion/depth limits.** Bound on nested-exercise recursion in the interpreter (in addition to fuel) to keep re-interpretation well-behaved.
5. **Where `submitters`/authorization scope enters.** `Transaction.submitters` is set from the command (§3.2). The remaining subtlety is the interplay between command-supplied `submitters` (`REQUESTED`) and code-computed `actors` (`ACTED`) on the root exercise, so Layer 1 §7.2's scope is exactly right.
6. **Ledger-op failure catchability.** Whether a guest may *catch* a failed `fetch`/`exercise` and continue — which requires rolling back the failed sub-action's partial subtree from the builder — or whether such failures always abort the choice. This cycle assumes always-abort (§3.2).
7. **Async store reads under synchronous host imports.** How the interpreter services run-time-chosen `fetch`/`exercise` reads from the async `LedgerStore` inside synchronous WASM host imports — Wasmtime async host functions vs. bounded prefetch — without compromising fuel accounting or determinism.
