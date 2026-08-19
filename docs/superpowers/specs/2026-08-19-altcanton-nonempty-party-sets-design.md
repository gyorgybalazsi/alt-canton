# alt-canton — Non-empty party sets (make an unwitnessed contract unrepresentable)

**Status:** In review (drafted 2026-08-19)
**Scope:** A correctness fix in `altcanton-model`, with the consequent changes in `altcanton-execution`, `altcanton-proto`, and the test suites. It closes [#18](https://github.com/gyorgybalazsi/alt-canton/issues/18). It changes a public type that every crate depends on. It does not add a validation check, a `RejectionReason` variant, or a new integrity condition.

## 1. Purpose

`docs/theory/ledger-model-foundations.md` §2 states a premise and then uses it:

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

**A create with no signatory has no informee.** `projection.rs` computes a create's informees as `signatories ∪ observers`. Both empty yields nobody.

**A transaction nobody witnesses is stored nowhere.** `crates/altcanton-view/src/pipeline.rs` sees an empty witness set, records the watermark, and returns `Skipped`.

So a zero-signatory create passes validation, is witnessed by no participant, and lands in no store. The union of the projections loses it. That contradicts the claim Layer 3 rests on: the global ledger *is* that union.

**Conformance cannot catch it.** Re-interpretation re-runs the same Wasm through the same guest dispatch table, deterministically. It reproduces the identical answer, so the recorded transaction matches. Conformance detects a lying submitter, not a contract that computes an empty set.

## 3. Approach: unrepresentable, not checked

A runtime guard was the alternative. It was rejected because the rule must hold at more than one place, and a guard placed per-path can be forgotten by the next path.

Three paths already exist. `validate()` runs the strict Layer 1 checks. Layer 3's apply path runs `check_consistency_tolerant` plus `check_root_authorization` instead, and never calls `validate()`. Hostile input arrives through a third place, the proto codec. A per-path guard is exactly the shape CLAUDE.md warns about: several paths converge on one rule, and a check per outcome leaves a whole path silent.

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

`Deref<Target = [T]>` is load-bearing for cost. Every **read** site compiles unchanged: `&c.signatories`, `.iter()`, `.contains()`, `.clone()`, and the `require_subset(&c.signatories, ..)` call sites. Only **construction** sites move.

Derives: `Clone`, `Debug`, `PartialEq`. `Serialize` derives. `Deserialize` is hand-written and rejects an empty sequence.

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

These are the only three. Verified: nothing in the workspace deserializes a `Transaction`, and neither `altcanton-store` nor `altcanton-view` reconstructs a `Create` or an `Exercise` from the graph.

### 6.1 The interpreter — a contract computes an empty set

`party_list_export` (`crates/altcanton-execution/src/interp.rs`) returns the list the guest's metadata export computed. An empty list becomes `ExErr::Reject`, naming the export and the template.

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

### 6.3 Test construction sites

80 `signatories:` and 57 `actors:` sites across the workspace, almost all in tests. `NonEmpty::one(party)` covers the single-party majority. A `nonempty![a, b]` macro, exported from `altcanton-model`, covers the rest.

This churn is the bulk of the work and the bulk of the review burden. The design is small; the diff is not.

## 7. What this removes

`require_subset` needs no guard, because no caller can hand it an empty slice. No new `RejectionReason` variant. The public interface of `altcanton-validation` does not move, so Layer 1's three integrity conditions stay as the spec states them.

The rule is well-formedness, not authorization. Encoding it in the type keeps it out of the integrity conditions, which is where it belongs.

## 8. Testing

- **The type.** `new(vec![])` rejects. `new(vec![a])` and `one(a)` succeed. `Deref`, `iter`, and `len` behave as the underlying slice.
- **Deserialization.** An empty sequence fails to deserialize. Defence in depth: nothing deserializes a `Transaction` today, and this test is what keeps that true if something starts.
- **The codec.** Three cases, each asserting the field path: empty `Create.signatories`, empty `Exercise.actors`, empty `Fetch.actors`.
- **The interpreter.** A guest whose `signatories` export returns an empty list yields `ExErr::Reject`. This needs a new template in `example-contracts/probes`, which is that crate's purpose — it already hosts the determinism probe and its mutable static.
- **The dispatch-omission path.** A guest that answers `exercise_choice` for a choice but returns `vec![]` from `controllers` now rejects. This is the fault that motivated [#18](https://github.com/gyorgybalazsi/alt-canton/issues/18), and it needs its own test rather than being assumed covered by the export test above.
- **Projection.** Every create has at least one informee. This turns the theorem's premise into an assertion.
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
2. **Whether `EmptySet` carries the field name.** As written it is a unit struct, and the caller supplies context. Carrying a `&'static str` would remove that duplication at the three model boundaries.
3. **Existing stored data.** No zero-signatory contract can exist in any current store, because none has ever been authored. Worth confirming against the demo databases before merge rather than assuming.
