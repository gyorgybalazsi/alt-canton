# alt-canton — Non-empty party sets (make an unwitnessed contract unrepresentable)

**Status:** In review (drafted 2026-08-19)
**Scope:** A correctness fix in `altcanton-model`, with the consequent changes in `altcanton-execution`, `altcanton-proto`, `altcanton-validation`, and the test suites. It closes [#18](https://github.com/gyorgybalazsi/alt-canton/issues/18). It makes two public-interface changes: the `Create`/`Exercise`/`Fetch` party fields (§5) and the two `PartialTx` recording methods (§6.1). It does not add a validation check, a `RejectionReason` variant, or a new integrity condition.

## 1. Purpose

`docs/theory/ledger-model-foundations.md` §1 states a premise and then uses it. The premise is fact 2 of the section's "Proof (covering argument)":

> a contract's **signatories are stakeholder-informees of *every* action on it** (create/exercise/fetch), and **every contract has ≥1 signatory**

The local-to-global consistency proof depends on that premise. Its ⇐ direction opens "pick any contract `c` and a signatory `s`". A contract with no signatory admits no such `s`, so its action set lies inside no cover member, and the covering argument fails.

Nothing enforces the premise. This spec makes it hold by construction.

## 2. The defect

Three facts compose into a silent fault.

**Authorization accepts an empty set.** `check_authorization` decides every action through one helper (`crates/altcanton-validation/src/authorization.rs`):

```rust
fn require_subset(required: &[PartyId], scope: &HashSet<PartyId>, what: &str) -> Result<(), Rejection> {
    for party in required {
        if !scope.contains(party) { return Err(reject(...)) }
    }
    Ok(())
}
```

An empty `required` slice never enters the loop. All three call sites — `Create.signatories`, `Exercise.actors`, `Fetch.actors` — therefore pass **vacuously**.

**Both validation paths have the fault, independently.** Layer 3 does not use `require_subset`. It uses `check_root_authorization` (`crates/altcanton-validation/src/partial.rs`), which reaches the same result through its own loop:

```rust
let (needed, what): (&[PartyId], &str) = match root {
    Action::Create(c) => (&c.signatories, "signatory"),
    ...
};
for p in needed { if !submitters.contains(p) { return Err(...) } }
```

Two separate implementations of the same rule, both vacuous on an empty set. That is the evidence for §3's choice of a type over a guard: the duplication already happened once.

**A create with no signatory has no informee.** `projection.rs` computes a create's informees as `signatories ∪ observers`. Both empty yields nobody.

**A transaction nobody witnesses is stored nowhere.** `crates/altcanton-view/src/pipeline.rs` sees an empty witness set, records the watermark, and returns `Skipped`.

So a zero-signatory create passes validation, is witnessed by no participant, and lands in no store. The union of the projections loses it. That contradicts the claim Layer 3 rests on: the global ledger *is* that union.

**Conformance cannot catch it.** Re-interpretation re-runs the same Wasm through the same guest dispatch table, deterministically. It reproduces the identical answer, so the recorded transaction matches. Conformance detects a lying submitter, not a contract that computes an empty set.

## 3. Approach: unrepresentable, not checked

A runtime guard was the alternative. It was rejected because the rule must hold at more than one place, and a guard placed per-path can be forgotten by the next path.

Two validation paths already exist, and they share no code. `validate()` runs the strict Layer 1 checks. Layer 3's apply path runs `check_consistency_tolerant` plus `check_root_authorization` instead, and never calls `validate()`. A guard added to one is absent from the other.

A guard in either place is also too late for the input that most needs it. A peer's transaction arrives through the proto codec, which builds the model types before any check sees them.

A per-path guard is exactly the shape CLAUDE.md warns about: several paths converge on one rule, and a check per outcome leaves a whole path silent.

Making the empty set unconstructable moves the obligation to the type, so every path enforces it whether its author remembered to or not.

## 4. The type

New module `crates/altcanton-model/src/nonempty.rs`.

```rust
pub struct EmptySet;

pub struct NonEmpty<T>(Vec<T>);

impl<T> NonEmpty<T> {
    pub fn new(v: Vec<T>) -> Result<Self, EmptySet>;
    pub fn one(x: T) -> Self;
    pub fn into_vec(self) -> Vec<T>;
}

impl<T> Deref for NonEmpty<T> { type Target = [T]; }
impl<T> IntoIterator for NonEmpty<T> { ... }
impl<T> AsRef<[T]> for NonEmpty<T> { ... }
```

`new` is the only fallible constructor. `one` is infallible and serves the common single-party case.

`Deref<Target = [T]>` covers the **borrow** sites, and those are the majority: `&c.signatories`, `.iter()`, `.contains()`, `.len()`, and every `require_subset(&c.signatories, ..)` call. Deref coercion also satisfies `derive_contract_id`, which takes `&[PartyId]`.

**`Deref` does not cover `.clone()`.** Method resolution finds the inherent `NonEmpty::clone` before it derefs, so `c.signatories.clone()` yields a `NonEmpty<PartyId>` rather than a `Vec<PartyId>`.

Grep finds twelve `signatories.clone()` or `actors.clone()` calls. **Eight need editing and fail to compile until they are.** The other four are safe: three clone a value this change does not touch, such as `HostState.current_actors` and `ResolvedContract.signatories`, and one feeds `parties.extend(..)`, which `IntoIterator` satisfies.

Two of the eight fail in a way worth showing, because the error names arrays rather than party sets:

```rust
// projection.rs:74 and :75 — an array literal needs one element type
dedup([c.signatories.clone(), c.observers.clone()].concat())   // NonEmpty vs Vec
```

The idiom for those sites is `.to_vec()`, which reaches `[T]::to_vec` through `Deref`. `parties.extend(ex.actors.clone())` keeps working, because `IntoIterator` covers it.

How many of the twelve need editing depends on §6.4, which decides whether validation's internal carriers change type.

Derives: `Clone`, `Debug`, `PartialEq`. `Serialize` derives too, and a newtype struct serializes transparently, so the serialized shape of a party set does not change. `Deserialize` is hand-written and rejects an empty sequence.

Neither serde direction has a caller today. Both must still compile, because `Transaction` derives both.

### 4.1 No normalization

`NonEmpty` does not sort and does not deduplicate. It preserves the order it is given.

Party sets are semantically sets, so normalizing here is tempting. It is out of scope for a reason. `derive_contract_id` already sorts the party sets when it hashes them, and `projection::dedup` already handles duplicates. Normalizing at construction would change stored order, and it would feed a new input into content-addressed ids and into conformance comparison. That is a larger change than this one, and it should be decided on its own.

## 5. The model change

```rust
pub struct Create {
    pub signatories: NonEmpty<PartyId>,
    pub observers: Vec<PartyId>,
    ...
}
pub struct Exercise {
    pub actors: NonEmpty<PartyId>,
    pub choice_observers: Vec<PartyId>,
    ...
}
pub struct Fetch {
    pub actors: NonEmpty<PartyId>,
    ...
}
```

Observers and choice observers stay `Vec`. A template with no observer is normal: `Private` in the `disclosure` guest is exactly that, and the demo depends on it.

All three required-authorizer sets become `NonEmpty`, so `require_subset` cannot receive an empty slice from any call site.

The model's own `Fetch.actors` rule is a decision this spec makes rather than one the theory doc states. The theory doc names the signatory premise. A fetch with no actor is meaningless by the same reasoning that gives an exercise a controller, and making it non-empty costs nothing extra here. Recorded as a decision, not as a citation.

## 6. The three construction boundaries

These three are the only places an `Action` is built. Verified: nothing in the workspace deserializes a `Transaction`, and neither `altcanton-store` nor `altcanton-view` reconstructs a `Create` or an `Exercise` from the graph.

A **fourth** place produces party data without building an action, and §6.3 disposes of it: the store reads signatory sets back out of the graph as `ContractInfo.signatories`.

### 6.1 The interpreter — a contract computes an empty set

`party_list_export` (`crates/altcanton-execution/src/interp.rs`) serves all four metadata exports, and two of them — `observers` and `choice_observers` — may legitimately return nothing. So it keeps returning `Result<Vec<PartyId>, ExErr>`.

A new sibling wraps it for the three required sets:

```rust
fn required_parties(ctx: &InterpCtx, code_ref: &str, which: PartyExport, ...)
    -> Result<NonEmpty<PartyId>, ExErr>;
```

It calls `party_list_export` and maps an empty result to `ExErr::Reject`, naming the export and the template. Writing the message once is the point. `do_create`, `run_exercise`, and `do_fetch` call it for signatories, actors, and fetch actors respectively.

The builder's two recording methods then take the stronger type:

```rust
pub fn record_create(&mut self, code_ref: CodeRef, arguments: serde_json::Value,
    signatories: NonEmpty<PartyId>, observers: Vec<PartyId>) -> Result<ContractId, LoweringError>;
pub fn record_exercise(&mut self, target: ContractId, choice: String, actors: NonEmpty<PartyId>,
    choice_observers: Vec<PartyId>, ...);
```

These are public signatures on `PartialTx`, so this is a second public-interface change beyond the model types. `record_create` keeps `LoweringError` as its only error: the empty case is already rejected upstream, so the builder gains no new failure mode.

**Reject, not Trap.** An empty computed set is a contract logic error: deterministic, reproducible, and the author's to fix. It belongs in the same class as a failed `precond`, which also rejects. `ExErr::Trap` is for host faults, and using it would kill the guest for an author's mistake.

This is also the path that catches a guest whose hand-written dispatch table omits an arm. `controllers` falls through to `vec![]`, which now rejects instead of committing an exercise with no actor.

### 6.2 The proto codec — a peer sends an empty set

`crates/altcanton-proto/src/codec.rs` gains one variant:

```rust
pub enum CodecError {
    Decode(prost::DecodeError),
    BadSeedLength(usize),
    MissingField(&'static str),
    EmptyPartySet(&'static str),   // field path, e.g. "Create.signatories"
}
```

It carries a field path, matching the existing `MissingField(&'static str)`.

The `Display` impl in `codec.rs` matches its variants exhaustively, so it gains one arm. `crates/altcanton-participant/src/run.rs` needs no change: it formats any decode failure through `Display` and skips the transaction (`run.rs:68`). That is already the behaviour 3b spec §7 requires.

### 6.3 What stays `Vec` — the store, and why it must

`ContractInfo.signatories` (`crates/altcanton-validation/src/store.rs`) stays `Vec<PartyId>`. It must, because `ContractStatus::Unknown` exists: a participant asked about a contract it has never witnessed answers `Unknown` with empty party sets, and 3b depends on that tolerance. Making `ContractInfo` non-empty would break the divulged-contract path.

That forces the invariant to be stated precisely, because it is narrower than "party sets are never empty":

> **A transaction's own required-authorizer sets are non-empty. Party sets read back from a store are not guaranteed to be.**

The design is sound under that narrower invariant, and the reason is worth writing down. Every action's informee set now contains at least one party **from the action itself**, never from the store:

| action | informees | non-empty because |
|---|---|---|
| `Create` | `signatories ∪ observers` | `signatories` is `NonEmpty` |
| `Exercise` | `target signatories ∪ … ∪ actors ∪ choice observers` | `actors` is `NonEmpty` |
| `Fetch` | `target signatories ∪ actors` | `actors` is `NonEmpty` |

So an action can never again be witnessed by nobody, whatever the store returns for its target. The store's contribution is additive and may be empty. This is the assumption the whole fix rests on, and §8 tests it rather than trusting it.

### 6.4 What stays `Vec` — validation's internal carriers

For the same reason, these keep `Vec<PartyId>` and convert at the boundary with `.to_vec()`:

- `target_signatories` in both `authorization.rs` and `projection.rs` — each merges an in-transaction lookup with a store lookup, and the store half may be empty
- `intx_sigs: HashMap<String, Vec<PartyId>>` (`authorization.rs`)
- `LocalStakeholders.signatories` (`projection.rs`)
- `LocalContract.signatories` and `ResolvedContract.signatories` (`builder.rs`, `reader.rs`) — caches of a create's recorded set and of a store read
- `Command::Fetch.actors` (`interp.rs:154`) — a replay command, reconstructed from a recorded action

The interpreter side needs the same line drawn, because `required_parties` returns `NonEmpty` and that value then flows onward. It stops at the sandbox. `do_fetch`, `run_choice_body`, and `fresh_store` keep `actors: Vec<PartyId>`, and the call sites convert with `.to_vec()`. `HostState.current_actors` is context handed to the guest, not a required-authorizer set, so it carries no non-empty obligation and should not pretend to.

Deciding this here is what makes §4's edit count knowable. Left open, two implementers would resolve it differently: one propagating `NonEmpty` through validation, the other converting at the edge.

### 6.5 Test construction sites

80 `signatories:` and 57 `actors:` sites across the workspace, almost all in tests. `NonEmpty::one(party)` covers the single-party majority. A `nonempty![a, b]` macro, exported from `altcanton-model`, covers the rest.

This churn is the bulk of the work and the bulk of the review burden. The design is small; the diff is not.

## 7. What this removes

Neither implementation needs a guard. `require_subset` and `check_root_authorization` both become safe without either one changing, because no caller can hand them an empty slice. Both keep compiling untouched: each borrows the field, and `Deref` coercion turns `&NonEmpty<PartyId>` into the `&[PartyId]` they already take.

That is the argument for this approach in one sentence. One type change fixes two duplicated implementations, and a third implementation added later inherits the fix.

No new `RejectionReason` variant. The public interface of `altcanton-validation` does not move, so Layer 1's three integrity conditions stay as the spec states them.

The rule is well-formedness, not authorization. Encoding it in the type keeps it out of the integrity conditions, which is where it belongs.

## 8. Testing

- **The type.** `new(vec![])` rejects. `new(vec![a])` and `one(a)` succeed. `Deref`, `iter`, and `len` behave as the underlying slice. `to_vec` yields a plain `Vec`, since §4 makes that the conversion idiom.
- **Deserialization.** An empty sequence fails to deserialize. Defence in depth: nothing deserializes a `Transaction` today, and this test is what keeps that true if something starts.
- **The codec.** Three cases, each asserting the field path: empty `Create.signatories`, empty `Exercise.actors`, empty `Fetch.actors`.
- **`required_parties`, once per call site.** Three paths converge on that one helper (§6.1), so a test per outcome would leave paths silent. One test each for an empty `signatories`, an empty `controllers`, and an empty fetch-actor set, each asserting `ExErr::Reject` and that the message names the export. The guest side needs a new template in `example-contracts/probes`, which is that crate's purpose — it already hosts the determinism probe and its mutable static.
- **The dispatch-omission path.** A guest that answers `exercise_choice` for a choice but returns `vec![]` from `controllers` now rejects. This is the fault that motivated [#18](https://github.com/gyorgybalazsi/alt-canton/issues/18). It is a distinct path from a template that *computes* an empty set, so it gets its own test rather than leaning on the `required_parties` case above.
- **The §6.3 assumption.** With the store answering `ContractStatus::Unknown` and empty party sets, an exercise on that unknown target still has at least one informee. This is the test that keeps `ContractInfo.signatories` a plain `Vec` honest — without it, §6.3's table is an argument rather than a fact.
- **Projection.** Every action, not only every create, has at least one informee. This turns the theorem's premise into an assertion across all three action kinds.
- **Regression.** All 163 existing tests stay green.

## 9. Dependencies

No new external dependency. `NonEmpty` is hand-written rather than taken from a crate, because the surface is three constructors plus `Deref` and the hand-written `Deserialize` is the whole point.

## 10. Docs

- `docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md` — state the rule, and cite the theory-doc premise it enforces
- `docs/contract-language.md` — tell authors that a computed empty signatory or controller set rejects the transaction
- `CHANGELOG.md`

## 11. Non-goals

- **Set semantics for party lists.** Sorting and deduplication stay where they are (§4.1).
- **A well-formedness pass.** Rejected in favour of the type (§3).
- **Guest dispatch codegen.** It would remove the omission class at its source, and it is the natural sequel. This spec's interpreter rejection is the safety net that does not depend on it.
- **Any change to the three integrity conditions.**

## 12. Open points

1. **The `nonempty!` macro's home and name.** Exported from `altcanton-model` is the assumption. If the macro earns no use outside tests, `NonEmpty::new(..).unwrap()` in tests is the cheaper answer.
2. **Whether `EmptySet` carries the field name.** As written it is a unit struct, and each caller supplies its own context. Both callers that need context already have it: `required_parties` names the export (§6.1), and `CodecError::EmptyPartySet` carries a field path (§6.2). So a unit struct is probably right, and this point exists to be closed rather than debated.
3. **Existing stored data.** No zero-signatory contract can exist in any current store, because none has ever been authored. Worth confirming against the demo databases before merge rather than assuming.
