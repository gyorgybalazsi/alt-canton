# Non-empty party sets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make a party set that authorization treats as required authorizers impossible to construct empty, so an unwitnessed contract cannot exist.

**Architecture:** A `NonEmpty<T>` newtype in `altcanton-model` replaces `Vec<PartyId>` on `Create.signatories`, `Exercise.actors`, and `Fetch.actors`. Three boundaries construct those types — the interpreter, the proto codec, and test code — and each is forced to prove non-emptiness. No validation check is added: `require_subset` and `check_root_authorization` become safe without changing, because no caller can hand them an empty slice.

**Tech Stack:** Rust 2024 edition, `serde`, `prost`/`tonic` (proto codec), `wasmtime` (execution), `neo4rs` (store). No new external dependency.

**Spec:** `docs/superpowers/specs/2026-08-19-altcanton-nonempty-party-sets-design.md`

**Issue:** [#18](https://github.com/gyorgybalazsi/alt-canton/issues/18)

## Global Constraints

- **`NonEmpty` does not sort and does not deduplicate.** It preserves the order given (spec §4.1). Sorting already happens inside `derive_contract_id`; deduplication already happens in `projection::dedup`. Changing either would alter content-addressed ids.
- **Observers stay `Vec`.** `Create.observers` and `Exercise.choice_observers` may legitimately be empty. The `Private` template in the `disclosure` guest has no observer and the Layer 3 demo depends on it.
- **`ContractInfo.signatories` stays `Vec`.** `ContractStatus::Unknown` makes an empty answer legitimate for a contract a participant has never witnessed (spec §6.3).
- **The invariant is narrow.** A transaction's own required-authorizer sets are non-empty. Party sets read back from a store are not guaranteed to be.
- **These carriers stay `Vec<PartyId>`** (spec §6.4), converting at the boundary with `.to_vec()`: `target_signatories` in `authorization.rs` and `projection.rs`, `intx_sigs`, `LocalStakeholders.signatories`, `LocalContract.signatories`, `ResolvedContract.signatories`, `Command::Fetch.actors`, `do_fetch`'s `actors` parameter, `run_choice_body`'s `actors` parameter, and `fresh_store`'s `current_actors`.
- **Commit style:** `<=50`-char imperative summary, body wrapped at 72 explaining why. Stage named files, never `git add .`.
- **Never `git commit --no-verify`.** Fix the hook failure instead.
- **Branch:** `feature/nonempty-party-sets` already exists and carries the spec. Work on it.

---

### Task 1: The `NonEmpty` type

Self-contained. Nothing else changes, so the workspace stays green.

**Files:**
- Create: `crates/altcanton-model/src/nonempty.rs`
- Modify: `crates/altcanton-model/src/lib.rs:1-6` (add `pub mod nonempty;` and re-export)

**Interfaces:**
- Consumes: nothing
- Produces: `altcanton_model::NonEmpty<T>` with `NonEmpty::new(Vec<T>) -> Result<Self, EmptySet>`, `NonEmpty::one(T) -> Self`, `NonEmpty::into_vec(self) -> Vec<T>`, `Deref<Target = [T]>`, `IntoIterator<Item = T>`, `AsRef<[T]>`. Also `altcanton_model::EmptySet` (unit struct, implements `std::error::Error`). Tasks 2, 3, and 4 all use these.

- [ ] **Step 1: Write the failing tests**

Create `crates/altcanton-model/src/nonempty.rs` containing only the test module for now:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_rejects_an_empty_vec() {
        assert!(NonEmpty::new(Vec::<i32>::new()).is_err());
    }

    #[test]
    fn new_accepts_a_populated_vec() {
        let n = NonEmpty::new(vec![1, 2]).unwrap();
        assert_eq!(&*n, &[1, 2]);
    }

    #[test]
    fn one_is_infallible_and_holds_a_single_item() {
        let n = NonEmpty::one(7);
        assert_eq!(n.len(), 1);
        assert_eq!(n.first(), Some(&7));
    }

    #[test]
    fn deref_exposes_the_slice_api() {
        let n = NonEmpty::new(vec![1, 2, 3]).unwrap();
        assert_eq!(n.len(), 3);
        assert!(n.contains(&2));
        assert_eq!(n.iter().sum::<i32>(), 6);
    }

    #[test]
    fn to_vec_yields_a_plain_vec() {
        // `.to_vec()` is the conversion idiom every call site uses (spec §4),
        // so it is worth pinning that it reaches the slice method.
        let n = NonEmpty::new(vec![1, 2]).unwrap();
        let v: Vec<i32> = n.to_vec();
        assert_eq!(v, vec![1, 2]);
    }

    #[test]
    fn into_vec_unwraps_without_cloning() {
        assert_eq!(NonEmpty::new(vec![1, 2]).unwrap().into_vec(), vec![1, 2]);
    }

    #[test]
    fn into_iterator_yields_owned_items() {
        let n = NonEmpty::new(vec![1, 2]).unwrap();
        assert_eq!(n.into_iter().collect::<Vec<i32>>(), vec![1, 2]);
    }

    #[test]
    fn serializes_transparently_as_a_sequence() {
        let n = NonEmpty::new(vec![1, 2]).unwrap();
        assert_eq!(serde_json::to_string(&n).unwrap(), "[1,2]");
    }

    #[test]
    fn deserializes_a_populated_sequence() {
        let n: NonEmpty<i32> = serde_json::from_str("[1,2]").unwrap();
        assert_eq!(&*n, &[1, 2]);
    }

    #[test]
    fn deserializing_an_empty_sequence_fails() {
        // Nothing deserializes a Transaction today. This test is what keeps
        // the empty case rejected if something starts (spec §8).
        assert!(serde_json::from_str::<NonEmpty<i32>>("[]").is_err());
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p altcanton-model --lib nonempty`
Expected: FAIL to compile, `cannot find type NonEmpty in this scope`.

- [ ] **Step 3: Write the implementation**

Put this above the test module in `crates/altcanton-model/src/nonempty.rs`:

```rust
//! A vector that cannot be empty.
//!
//! `Create.signatories`, `Exercise.actors`, and `Fetch.actors` are the required
//! authorizers of their actions. An empty set of them passes authorization
//! vacuously and leaves the action witnessed by nobody, so the union of the
//! participants' projections silently loses it. This type removes the
//! representation rather than adding a check, because two separate
//! implementations of that check already exist and a third could be added.
//!
//! It deliberately does NOT sort or deduplicate. `derive_contract_id` sorts
//! party sets when it hashes them, and `projection::dedup` handles duplicates.

use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;
use std::ops::Deref;

/// A `NonEmpty` was asked to hold nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EmptySet;

impl fmt::Display for EmptySet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "party set must not be empty")
    }
}

impl std::error::Error for EmptySet {}

/// A `Vec<T>` carrying the guarantee that it holds at least one item.
///
/// The inner field is private: that privacy is the guarantee.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct NonEmpty<T>(Vec<T>);

impl<T> NonEmpty<T> {
    /// The only fallible constructor.
    pub fn new(v: Vec<T>) -> Result<Self, EmptySet> {
        if v.is_empty() { Err(EmptySet) } else { Ok(Self(v)) }
    }

    /// The single-item case, which cannot fail.
    pub fn one(x: T) -> Self {
        Self(vec![x])
    }

    /// Unwrap without cloning. Prefer `.to_vec()` (via `Deref`) when you only
    /// have a borrow.
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}

impl<T> Deref for NonEmpty<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> AsRef<[T]> for NonEmpty<T> {
    fn as_ref(&self) -> &[T] {
        &self.0
    }
}

impl<T> IntoIterator for NonEmpty<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, T> IntoIterator for &'a NonEmpty<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

// Hand-written so the empty case is rejected on the way in. A derive would
// accept `[]` and break the guarantee the private field exists to hold.
impl<'de, T: Deserialize<'de>> Deserialize<'de> for NonEmpty<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Vec::<T>::deserialize(d)?;
        NonEmpty::new(v).map_err(serde::de::Error::custom)
    }
}
```

- [ ] **Step 4: Register the module**

In `crates/altcanton-model/src/lib.rs`, add the module after `pub mod fieldmap;` and extend the re-export block:

```rust
pub mod ids;
pub mod transaction;
pub mod fieldmap;
pub mod nonempty;

pub use ids::{CodeRef, ContractId, Offset, PartyId, Seed, derive_contract_id};
pub use fieldmap::{FieldMap, LoweringError, Scalar};
pub use nonempty::{EmptySet, NonEmpty};
```

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cargo test -p altcanton-model --lib nonempty`
Expected: PASS, 10 tests.

- [ ] **Step 6: Confirm the workspace is still green**

Run: `cargo build --workspace --all-targets`
Expected: success. Nothing consumes `NonEmpty` yet, so nothing else moves.

- [ ] **Step 7: Commit**

```bash
git add crates/altcanton-model/src/nonempty.rs crates/altcanton-model/src/lib.rs
git commit -m "feat(model): add a NonEmpty vector type

Create.signatories, Exercise.actors and Fetch.actors are required
authorizers. An empty set of them passes authorization vacuously and
leaves the action witnessed by nobody. Remove the representation rather
than add a check, because two implementations of that check already
exist and a third could be added later.

Deserialize is hand-written so the empty case is rejected on the way in.

Refs #18."
```

---

### Task 2: `Create.signatories` becomes `NonEmpty`

One field at a time, so each task compiles and tests on its own. This is the largest of the three because creates dominate the test fixtures.

The workspace does not compile between Steps 2 and 8. That is expected: a field's type cannot change separately from its callers. Work crate by crate with `cargo check -p <crate>` and make one commit at the end.

**Files:**
- Modify: `crates/altcanton-model/src/transaction.rs:4-11` (the field), plus its inline test fixtures
- Modify: `crates/altcanton-execution/src/interp.rs` (`party_list_export` gains a sibling; `do_create` uses it)
- Modify: `crates/altcanton-execution/src/builder.rs:30-42` (`record_create` signature, `LocalContract` fill)
- Modify: `crates/altcanton-proto/src/codec.rs:113-121` (`proto_to_action` create arm), `:19-27` (`CodecError`), and its `Display` impl
- Modify: `crates/altcanton-validation/src/projection.rs:74`, `:104`
- Modify: `crates/altcanton-validation/src/authorization.rs:31`
- Modify: `example-contracts/probes/src/lib.rs` (a template that returns no signatory)
- Modify: `crates/altcanton-execution/tests/fixtures/probes.wasm` (rebuilt artifact)
- Test: `crates/altcanton-proto/tests/codec_round_trip.rs`, `crates/altcanton-execution/tests/error_kinds.rs`, `crates/altcanton-validation/tests/partial_view.rs`
- Modify: every remaining `Create` literal — 68 of them across 14 targets, mapped in Step 8

**Interfaces:**
- Consumes: `NonEmpty`, `NonEmpty::new`, `NonEmpty::one`, `EmptySet` from Task 1
- Produces: `Create.signatories: NonEmpty<PartyId>`; `PartialTx::record_create(&mut self, code_ref: CodeRef, arguments: serde_json::Value, signatories: NonEmpty<PartyId>, observers: Vec<PartyId>) -> Result<ContractId, LoweringError>`; `interp::required_parties(ctx: &InterpCtx, code_ref: &str, which: PartyExport, contract_arg: &[u8], choice: &str, choice_arg: &[u8]) -> Result<NonEmpty<PartyId>, ExErr>`; `CodecError::EmptyPartySet(&'static str)`. Tasks 3 and 4 reuse `required_parties` and `EmptyPartySet`.

- [ ] **Step 1: Write the three failing tests**

Append to `crates/altcanton-proto/tests/codec_round_trip.rs`:

```rust
#[test]
fn a_create_with_no_signatory_is_rejected_on_decode() {
    // A peer's transaction reaches the model types through this codec, before
    // any validation sees it. Empty signatories must not get that far.
    // This file already imports `altcanton_proto::transaction as pb` and `CodecError`.
    let mut p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Create(pb::Create {
                contract_id: "c0".into(),
                code_ref: "mod#Iou".into(),
                signatories: vec![],            // the fault under test
                observers: vec![],
                arguments: vec![],
            })),
        }],
    };
    let err = altcanton_proto::codec::decode(&p).unwrap_err();
    assert!(
        matches!(err, CodecError::EmptyPartySet("Create.signatories")),
        "expected EmptyPartySet(Create.signatories), got {err:?}"
    );

    // Control: the same message with one signatory decodes.
    if let Some(pb::action::Kind::Create(c)) = p.roots[0].kind.as_mut() {
        c.signatories = vec!["alice".to_string()];
    }
    assert!(altcanton_proto::codec::decode(&p).is_ok());
}
```

Append to `crates/altcanton-execution/tests/error_kinds.rs`:

```rust
#[test]
fn a_template_computing_no_signatory_is_rejected() {
    // The `Silent` probe's signatories export returns an empty list. The
    // interpreter must reject rather than record an unwitnessed create.
    let interp = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap();
    let err = interp
        .run_create_command(
            vec![PartyId("alice".into())],
            altcanton_model::Seed::ZERO,
            "probes#Silent",
            json!({"owner": "alice"}),
        )
        .unwrap_err();
    match err {
        ExErr::Reject(msg) => {
            // `{which:?}` prints the variant name, so the case matters here.
            assert!(msg.contains("Signatories"), "message should name the export, got: {msg}");
            assert!(msg.contains("Silent"), "message should name the template, got: {msg}");
        }
        other => panic!("expected Reject, got {other:?}"),
    }
}
```

Append to `crates/altcanton-validation/tests/partial_view.rs`:

```rust
#[test]
fn every_create_has_at_least_one_informee() {
    // The premise of the covering argument in
    // docs/theory/ledger-model-foundations.md §1: every contract has >=1
    // signatory, so every create is witnessed by somebody.
    // The file already imports Action, Create, Transaction, CodeRef,
    // ContractId, PartyId and Seed. Add NonEmpty to that top-level import
    // rather than shadowing it here.
    use altcanton_model::NonEmpty;

    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef("mod#Iou".into()),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],   // no observer: signatories alone must carry it
            arguments: serde_json::json!({}),
        })],
    };
    let store = FakeStore::new();   // knows no contracts, so it answers Unknown
    for projected in altcanton_validation::projection::informees(&tx, &store).unwrap() {
        assert!(
            !projected.informees.is_empty(),
            "action {} has no informee",
            projected.preorder_index
        );
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p altcanton-proto --test codec_round_trip a_create_with_no_signatory`
Expected: FAIL to compile, `no variant named EmptyPartySet`.

Run: `cargo test -p altcanton-execution --test error_kinds a_template_computing_no_signatory`
Expected: FAIL — the `Silent` template does not exist, so the run errors with an unknown template rather than a `Reject` naming `signatories`.

Run: `cargo test -p altcanton-validation --test partial_view every_create_has_at_least_one_informee`
Expected: FAIL to compile, `NonEmpty` is not a field type yet.

- [ ] **Step 3: Change the field**

In `crates/altcanton-model/src/transaction.rs`, add `NonEmpty` to the imports and change one field:

```rust
use crate::{CodeRef, ContractId, NonEmpty, PartyId};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Create {
    pub contract_id: ContractId,
    pub code_ref: CodeRef,
    pub signatories: NonEmpty<PartyId>,
    pub observers: Vec<PartyId>,
    pub arguments: serde_json::Value,
}
```

Then fix this crate's own inline fixture at `transaction.rs`, in `mod tests`:

```rust
    fn create(local: u32) -> Action {
        Action::Create(Create {
            contract_id: ContractId(format!("c{local}")),
            code_ref: CodeRef("mod#Iou".into()),
            signatories: crate::NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: json!({"amount": 1}),
        })
    }
```

Run: `cargo test -p altcanton-model`
Expected: PASS. Fix any remaining fixture in this crate the same way before moving on.

- [ ] **Step 4: Fix `altcanton-validation`**

`projection.rs:74` — the array literal needs one element type, so convert:

```rust
        Action::Create(c) => dedup([c.signatories.to_vec(), c.observers.clone()].concat()),
```

`projection.rs:104` — `LocalStakeholders.signatories` stays `Vec<PartyId>` per the global constraints:

```rust
                    out.insert(c.contract_id.0.clone(), LocalStakeholders {
                        signatories: c.signatories.to_vec(),
                        observers: c.observers.clone(),
                    });
```

`authorization.rs:31` — `intx_sigs` stays `HashMap<String, Vec<PartyId>>`:

```rust
            Action::Create(c) => { out.insert(c.contract_id.0.clone(), c.signatories.to_vec()); }
```

Leave `require_subset` and `check_root_authorization` alone. Both borrow the field, and `Deref` coercion turns `&NonEmpty<PartyId>` into the `&[PartyId]` they already take.

Run: `cargo check -p altcanton-validation --all-targets`, then fix every `signatories:` construction site the compiler names in this crate's tests, using `NonEmpty::one(..)` for the single-party case and `NonEmpty::new(vec![..]).unwrap()` otherwise.

- [ ] **Step 5: Fix `altcanton-execution`**

In `crates/altcanton-execution/src/interp.rs`, add the sibling helper directly below `party_list_export`:

```rust
/// `party_list_export` for a set that must not be empty. Signatories and
/// controllers are required authorizers; observers and choice observers are
/// not, so they keep using `party_list_export` directly.
///
/// An empty answer is a contract logic error: deterministic, reproducible, and
/// the author's to fix. So it rejects, like a failed precondition, rather than
/// trapping the guest.
pub fn required_parties(ctx: &InterpCtx, code_ref: &str, which: PartyExport,
    contract_arg: &[u8], choice: &str, choice_arg: &[u8]) -> Result<NonEmpty<PartyId>, ExErr> {
    let parties = party_list_export(ctx, code_ref, which, contract_arg, choice, choice_arg)?;
    let (_, template) = split_code_ref(code_ref);
    NonEmpty::new(parties).map_err(|_| {
        ExErr::Reject(format!("{which:?} on {template} returned no parties"))
    })
}
```

Add `NonEmpty` to the crate's `altcanton_model` imports in `interp.rs`. `PartyExport` derives only `Clone, Copy` today (`interp.rs:34`), so add `Debug` — `{which:?}` needs it, and the message must name the export:

```rust
#[derive(Clone, Copy, Debug)]
pub enum PartyExport { Signatories, Observers, Controllers, ChoiceObservers }
```

In `do_create`, call it for signatories only:

```rust
    let sigs = required_parties(ctx, code_ref, PartyExport::Signatories, args, "", &[])?;
    let obs = party_list_export(ctx, code_ref, PartyExport::Observers, args, "", &[])?;
```

In `crates/altcanton-execution/src/builder.rs`, widen the signature and convert into the cache:

```rust
    pub fn record_create(&mut self, code_ref: CodeRef, arguments: serde_json::Value,
        signatories: NonEmpty<PartyId>, observers: Vec<PartyId>) -> Result<ContractId, LoweringError> {
        let create_index = self.next_local;
        self.next_local += 1;
        let canon = canonical_bytes(&lower(&arguments)?);
        let cid = derive_contract_id(&self.seed, create_index, &code_ref, &canon, &signatories, &observers);
        self.locals.insert(cid.0.clone(), LocalContract {
            code_ref: code_ref.clone(), arguments: arguments.clone(),
            signatories: signatories.to_vec(), observers: observers.clone(),
        });
        self.top().push(Action::Create(Create {
            contract_id: cid.clone(), code_ref, signatories, observers, arguments }));
        Ok(cid)
    }
```

`derive_contract_id` takes `&[PartyId]`, and `&signatories` reaches it by `Deref` coercion, so that line does not change. `LocalContract.signatories` stays `Vec<PartyId>`.

`builder.rs` has its own `mod tests` calling both methods — at lines 71, 83, 85, 100, 107, and 115 — each passing `vec![p("alice")]`. They sit in the file you are already editing, so fix them here rather than waiting for the workspace build: `NonEmpty::one(p("alice"))`.

`record_create` is a public method, so this is a second public-interface change beyond the model fields. Its blast radius is small: `PartialTx` is named only inside `altcanton-execution` — by `interp.rs`, `builder.rs`, and the `metadata` and `purity` test targets. No other crate references it.

Run: `cargo check -p altcanton-execution --all-targets` and fix the construction sites it names.

- [ ] **Step 6: Fix `altcanton-proto`**

Add the variant to `CodecError` in `crates/altcanton-proto/src/codec.rs`:

```rust
pub enum CodecError {
    /// The bytes are not a well-formed protobuf message.
    Decode(prost::DecodeError),
    /// `seed` must be exactly 32 bytes. Carries the length that arrived.
    BadSeedLength(usize),
    /// A `oneof` or message field the model requires was not set. Carries the
    /// field's path, for example `Action.kind`.
    MissingField(&'static str),
    /// A required-authorizer set arrived empty. Carries the field's path, for
    /// example `Create.signatories`.
    EmptyPartySet(&'static str),
}
```

Add the matching `Display` arm next to the existing ones:

```rust
            CodecError::EmptyPartySet(path) => write!(f, "party set {path} must not be empty"),
```

Add a helper beside `sp`, then use it in the create arm:

```rust
fn sp_required(v: &[String], path: &'static str) -> Result<NonEmpty<PartyId>, CodecError> {
    NonEmpty::new(sp(v)).map_err(|_| CodecError::EmptyPartySet(path))
}
```

```rust
        tx::action::Kind::Create(c) => Action::Create(Create {
            contract_id: ContractId(c.contract_id.clone()),
            code_ref: CodeRef(c.code_ref.clone()),
            signatories: sp_required(&c.signatories, "Create.signatories")?,
            observers: sp(&c.observers),
            arguments: proto_to_args(&c.arguments)?,
        }),
```

`action_to_proto` needs no change: `ps(&c.signatories)` takes `&[PartyId]` and reaches it by `Deref` coercion.

Run: `cargo check -p altcanton-proto --all-targets` and fix the construction sites it names.

- [ ] **Step 7: Add the `Silent` probe and rebuild the fixture**

In `example-contracts/probes/src/lib.rs`, add the template beside `Ticker`:

```rust
/// A template whose signatories export computes nothing. The host MUST reject
/// a create of it: an unwitnessed contract would vanish from every projection.
#[derive(Serialize, Deserialize)]
pub struct Silent { pub owner: String }
impl Template for Silent {
    const CODE_REF: &'static str = "probes#Silent";
    fn signatories(&self) -> Vec<String> { Vec::new() }
}
```

Add its arms to the two exports that dispatch on template name:

```rust
    fn signatories(t: String, ca: Vec<u8>) -> Vec<String> {
        match t.as_str() {
            "Ticker" => ac::tpl_signatories::<Ticker>(&ca),
            "Silent" => ac::tpl_signatories::<Silent>(&ca),
            // Adversarial: bypass the trait and cause a ledger effect from a pure export. The host MUST trap this.
            "Naughty" => { let _ = imports::create("probes#Naughty", &ca); vec!["alice".into()] }
            _ => vec![],
        }
    }
```

```rust
    fn precond(t: String, ca: Vec<u8>) -> Result<(), String> {
        match t.as_str() {
            "Ticker" => ac::tpl_precond::<Ticker>(&ca),
            "Silent" => ac::tpl_precond::<Silent>(&ca),
            _ => Ok(()),
        }
    }
```

Rebuild and copy the artifact, using absolute paths so a persisted shell directory cannot mislead you:

```bash
cd /Users/gyorgybalazsi/alt-canton/example-contracts/probes && cargo component build --release
cp /Users/gyorgybalazsi/alt-canton/example-contracts/probes/target/wasm32-wasip1/release/probes_guest.wasm \
   /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/probes.wasm
```

- [ ] **Step 8: Fix the remaining crates**

Run: `cargo build --workspace --all-targets`

`Create` literals live in 14 targets. Work down this list so each target's errors are its own. It also keeps the `examples` targets in view: `--all-targets` compiles them, but they are easy to overlook when reading errors.

| target | `Create` literals |
|---|---|
| `altcanton-store/tests` | 12 |
| `altcanton-validation/src` (inline test mods) | 11 |
| `altcanton-execution/tests` | 10 |
| `altcanton-view/tests` | 6 |
| `altcanton-ledger/tests` | 6 |
| `altcanton-proto/tests` | 5 |
| `altcanton-execution/src` | 5 |
| `altcanton-testkit/src` | 3 |
| `altcanton-proto/src` | 2 |
| `altcanton-participant/examples` | 2 |
| `altcanton-model/src` | 2 (done in Step 3) |
| `altcanton-ledger/examples` | 2 |
| `altcanton-validation/tests` | 1 |
| `altcanton-participant/tests` | 1 |

Steps 3 to 7 already covered `altcanton-model`, `altcanton-validation/src`, `altcanton-execution`, and `altcanton-proto/src`. What remains is mostly test and example code.

Some of those matches are `pb::Create` rather than the model type, and those do not move: the proto struct keeps `Vec<String>`. The compiler tells you which is which.

Three idioms cover every site:

| shape | replacement |
|---|---|
| `signatories: vec![p]` | `NonEmpty::one(p)` |
| `signatories: vec![a, b]` | `NonEmpty::new(vec![a, b]).unwrap()` |
| `signatories: it.map(..).collect()` | `NonEmpty::new(it.map(..).collect()).unwrap()` |

`NonEmpty` has no `FromIterator`, deliberately: collecting cannot fail, so such an impl would have to panic. The third row is the explicit form instead. One site needs it — `crates/altcanton-testkit/src/lib.rs:220`.

An `.unwrap()` is acceptable in a test or a fixture helper, and nowhere else.

`altcanton-testkit/src` carries 3 `Create` literals, and two of them sit in **public** modules — `pub mod generators` and `pub mod fixtures`. `altcanton-ledger`, `altcanton-execution`, and `altcanton-validation` all depend on that crate, so fix it before them or you will fix the same breakage twice.

Repeat until the build is clean.

- [ ] **Step 9: Run the three new tests**

Run: `cargo test -p altcanton-proto --test codec_round_trip a_create_with_no_signatory`
Expected: PASS.

Run: `cargo test -p altcanton-execution --test error_kinds a_template_computing_no_signatory`
Expected: PASS.

Run: `cargo test -p altcanton-validation --test partial_view every_create_has_at_least_one_informee`
Expected: PASS.

- [ ] **Step 10: Run the full suite**

Run: `cargo test --workspace -- --test-threads=1`
Expected: PASS. The baseline before this plan is 163 passed, 0 failed, so expect 166 or more and zero failures. Docker must be running: `altcanton-view` and `altcanton-participant` use real Neo4j containers.

- [ ] **Step 11: Commit**

```bash
git add -u crates example-contracts
git commit -m "fix(model): a create needs at least one signatory

Every contract has at least one signatory, and the covering argument in
the theory doc uses that premise. Nothing enforced it: an empty set
passed authorization vacuously, gave the create no informee, and so left
it stored by no participant, which loses it from the union of the
projections.

The interpreter now rejects a template that computes no signatory, and
the codec rejects a peer that sends none.

Refs #18."
```

---

### Task 3: `Exercise.actors` becomes `NonEmpty`

**Files:**
- Modify: `crates/altcanton-model/src/transaction.rs:13-22` (the field), plus inline fixtures
- Modify: `crates/altcanton-execution/src/interp.rs` (`run_exercise` uses `required_parties`; `.to_vec()` where actors reach the sandbox)
- Modify: `crates/altcanton-execution/src/builder.rs:49-51` (`record_exercise` signature)
- Modify: `crates/altcanton-proto/src/codec.rs` (exercise arm)
- Modify: `crates/altcanton-validation/src/projection.rs:81` (verify only — `extend` already accepts `IntoIterator`)
- Modify: `example-contracts/probes/src/lib.rs` (a choice with no controller arm), and rebuild `probes.wasm`
- Test: `crates/altcanton-proto/tests/codec_round_trip.rs`, `crates/altcanton-execution/tests/error_kinds.rs`, `crates/altcanton-validation/tests/partial_view.rs`

**Interfaces:**
- Consumes: `NonEmpty`, `required_parties`, `CodecError::EmptyPartySet` from Tasks 1 and 2
- Produces: `Exercise.actors: NonEmpty<PartyId>`; `PartialTx::record_exercise(&mut self, target: ContractId, choice: String, actors: NonEmpty<PartyId>, choice_observers: Vec<PartyId>, argument: serde_json::Value, consuming: bool, consequences: Vec<Action>)`

- [ ] **Step 1: Write the three failing tests**

Append to `crates/altcanton-proto/tests/codec_round_trip.rs`:

```rust
#[test]
fn an_exercise_with_no_actor_is_rejected_on_decode() {
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Exercise(pb::Exercise {
                target: "c0".into(),
                choice: "Do".into(),
                actors: vec![],            // the fault under test
                choice_observers: vec![],
                argument: vec![],
                consuming: false,
                consequences: vec![],
            })),
        }],
    };
    let err = altcanton_proto::codec::decode(&p).unwrap_err();
    assert!(
        matches!(err, CodecError::EmptyPartySet("Exercise.actors")),
        "expected EmptyPartySet(Exercise.actors), got {err:?}"
    );
}
```

Append to `crates/altcanton-execution/tests/error_kinds.rs`. This is the dispatch-omission path, and it is a distinct fault from a template that *computes* an empty set.

This test needs two imports the file does not have yet, so add them at the top:

```rust
use altcanton_execution::reader::InMemoryContracts;
use std::rc::Rc;
```

```rust
#[test]
fn a_guest_omitting_its_controllers_arm_is_rejected() {
    // `Mute` answers exercise_choice but has no arm in the controllers export,
    // so that export falls through to vec![]. This is the shape of bug that
    // motivated #18: the loud arm is the one nobody forgets, and the silent
    // ones are the rest.
    let mut r = InMemoryContracts::new();
    r.insert("t0", "probes#Ticker", json!({"owner":"alice","seq":0}), &["alice"], &[]);
    let err = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())])
        .unwrap()
        .with_reader(Rc::new(r))
        .run_exercise_command(
            vec![PartyId("alice".into())],
            altcanton_model::Seed::ZERO,
            "t0",
            "Mute",
            json!(null),
        )
        .unwrap_err();
    match err {
        ExErr::Reject(msg) => assert!(
            msg.contains("Controllers"),
            "message should name the export, got: {msg}"
        ),
        other => panic!("expected Reject, got {other:?}"),
    }
}
```

Append to `crates/altcanton-validation/tests/partial_view.rs`. This is the assumption in spec §6.3 — that the guarantee comes from the action, never from the store:

```rust
#[test]
fn an_exercise_on_an_unknown_target_still_has_an_informee() {
    // A participant that has never witnessed the target answers Unknown with
    // empty party sets. That is legitimate, and it is why
    // ContractInfo.signatories stays a plain Vec. The exercise is still
    // witnessed, because its own actors cannot be empty.
    use altcanton_model::NonEmpty;   // already added to the top-level import in Task 2

    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("never-seen".into()),
            choice: "Do".into(),
            actors: NonEmpty::one(PartyId("alice".into())),
            choice_observers: vec![],
            argument: serde_json::json!({}),
            consuming: false,
            consequences: vec![],
        })],
    };
    let store = FakeStore::new();   // answers Unknown with empty party sets
    let projected = altcanton_validation::projection::informees(&tx, &store).unwrap();
    assert_eq!(projected.len(), 1);
    assert_eq!(projected[0].informees, vec![PartyId("alice".into())]);
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p altcanton-proto --test codec_round_trip an_exercise_with_no_actor`
Expected: FAIL — decode succeeds, so `unwrap_err` panics.

Run: `cargo test -p altcanton-execution --test error_kinds a_guest_omitting_its_controllers_arm`
Expected: FAIL — the `Mute` choice does not exist yet, so the error is `no choice Mute on Ticker` rather than a `Reject` naming `Controllers`.

Run: `cargo test -p altcanton-validation --test partial_view an_exercise_on_an_unknown_target`
Expected: FAIL to compile, `actors` is still `Vec<PartyId>`.

- [ ] **Step 3: Change the field**

In `crates/altcanton-model/src/transaction.rs`:

```rust
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Exercise {
    pub target: ContractId,
    pub choice: String,
    pub actors: NonEmpty<PartyId>,
    pub choice_observers: Vec<PartyId>,
    pub argument: serde_json::Value,
    pub consuming: bool,
    pub consequences: Vec<Action>,
}
```

Fix this crate's two inline fixtures, which both build an `Exercise`:

```rust
                    actors: crate::NonEmpty::one(PartyId("alice".into())),
```

Run: `cargo test -p altcanton-model`
Expected: PASS.

- [ ] **Step 4: Fix `altcanton-execution`**

In `run_exercise`, take the actors through the checked helper:

```rust
        let actors = required_parties(ctx, &code_ref, PartyExport::Controllers, &contract_bytes, choice, &arg_bytes)?;
```

`actors` is now `NonEmpty<PartyId>`, and three places hand it onward to code that keeps `Vec<PartyId>` per the global constraints. Convert at each:

```rust
        let body = run_choice_body(ctx, &code_ref, &contract_bytes, choice, &arg_bytes, actors.to_vec());
```

```rust
        ctx.builder.borrow_mut().record_exercise(r.target, choice.to_string(), actors, cobs, arg, consuming, consequences);
```

`record_exercise` takes the `NonEmpty` itself, so widen its signature in `builder.rs`:

```rust
    pub fn record_exercise(&mut self, target: ContractId, choice: String, actors: NonEmpty<PartyId>,
        choice_observers: Vec<PartyId>, argument: serde_json::Value, consuming: bool, consequences: Vec<Action>) {
        self.top().push(Action::Exercise(Exercise { target, choice, actors, choice_observers, argument, consuming, consequences }));
```

At `interp.rs:219`, `Command::Fetch.actors` stays `Vec<PartyId>`:

```rust
            Action::Fetch(f) => Command::Fetch { target: f.target.0.clone(), actors: f.actors.clone() },
```

Leave that line for Task 4, which owns `Fetch.actors`.

Run: `cargo check -p altcanton-execution --all-targets` and fix the sites it names.

- [ ] **Step 5: Fix `altcanton-validation`**

`projection.rs:81` should already compile, because `extend` accepts an `IntoIterator` and Task 1 implemented it:

```rust
            parties.extend(ex.actors.clone());
```

Run: `cargo check -p altcanton-validation --all-targets`. If that line errors, use `parties.extend(ex.actors.to_vec())`. Fix every `actors:` construction site the compiler names.

- [ ] **Step 6: Fix `altcanton-proto`**

```rust
        tx::action::Kind::Exercise(e) => Action::Exercise(Exercise {
            target: ContractId(e.target.clone()),
            choice: e.choice.clone(),
            actors: sp_required(&e.actors, "Exercise.actors")?,
            choice_observers: sp(&e.choice_observers),
            argument: proto_to_args(&e.argument)?,
            consuming: e.consuming,
            consequences: e.consequences.iter().map(proto_to_action).collect::<Result<_, _>>()?,
        }),
```

Run: `cargo check -p altcanton-proto --all-targets` and fix the sites it names.

- [ ] **Step 7: Add the `Mute` choice and rebuild the fixture**

In `example-contracts/probes/src/lib.rs`, add a choice on `Ticker` and wire it into `exercise_choice` and `consuming` but **deliberately not** into `controllers`:

```rust
/// A choice wired into exercise_choice but NOT into the controllers export, so
/// that export falls through to vec![]. This is the hand-written dispatch
/// omission from #18. The host MUST reject the exercise.
#[derive(Serialize, Deserialize)]
pub struct Mute;
impl Choice for Mute {
    type Tpl = Ticker;
    const NAME: &'static str = "Mute";
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: Ticker) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
}
```

```rust
    fn exercise_choice(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String> {
        match (t.as_str(), c.as_str()) {
            ("Ticker", "Tick") => ac::run_choice::<Tick>(&HostLedger, &ca, &a),
            ("Ticker", "Mute") => ac::run_choice::<Mute>(&HostLedger, &ca, &a),
            _ => Err(format!("no choice {c} on {t}")),
        }
    }
```

```rust
    fn consuming(t: String, c: String) -> bool {
        match (t.as_str(), c.as_str()) {
            ("Ticker", "Tick") => ac::choice_consuming::<Tick>(),
            ("Ticker", "Mute") => ac::choice_consuming::<Mute>(),
            _ => false,
        }
    }
```

Leave `controllers` with only its `Tick` arm. The omission is the point of the probe, so add a comment saying so above that export.

Rebuild and copy:

```bash
cd /Users/gyorgybalazsi/alt-canton/example-contracts/probes && cargo component build --release
cp /Users/gyorgybalazsi/alt-canton/example-contracts/probes/target/wasm32-wasip1/release/probes_guest.wasm \
   /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/probes.wasm
```

- [ ] **Step 8: Fix the remaining crates**

Run: `cargo build --workspace --all-targets`

`Exercise` literals live in 13 targets, 45 in total. Steps 3 to 7 covered `altcanton-model`, `altcanton-validation/src`, `altcanton-execution`, and `altcanton-proto/src`. What remains:

| target | `Exercise` literals |
|---|---|
| `altcanton-view/tests` | 5 |
| `altcanton-store/tests` | 5 |
| `altcanton-ledger/tests` | 5 |
| `altcanton-testkit/src` | 3 |
| `altcanton-participant/examples` | 3 |
| `altcanton-execution/tests` | 3 |
| `altcanton-ledger/examples` | 2 |
| `altcanton-validation/tests` | 1 |
| `altcanton-proto/tests` | 1 |

Fix `altcanton-testkit` first, for the reason given in Task 2 Step 8. Some matches are `pb::Exercise` and do not move — the proto struct keeps `Vec<String>`. Use the same three idioms as Task 2.

- [ ] **Step 9: Run the three new tests, then the full suite**

Run: `cargo test -p altcanton-proto --test codec_round_trip an_exercise_with_no_actor`
Run: `cargo test -p altcanton-execution --test error_kinds a_guest_omitting_its_controllers_arm`
Run: `cargo test -p altcanton-validation --test partial_view an_exercise_on_an_unknown_target`
Expected: PASS for all three.

Run: `cargo test --workspace -- --test-threads=1`
Expected: PASS, zero failures.

- [ ] **Step 10: Commit**

```bash
git add -u crates example-contracts
git commit -m "fix(model): an exercise needs at least one actor

An empty actor set passed both authorization implementations vacuously.
A guest that answers exercise_choice for a choice but omits the arm in
its controllers export produced exactly that, and conformance could not
catch it: re-interpretation reruns the same dispatch table and
reproduces the same answer.

Refs #18."
```

---

### Task 4: `Fetch.actors` becomes `NonEmpty`

Smallest of the three. Note this rule is a decision the spec makes (§5) rather than one the theory doc states: the theory doc names only the signatory premise.

**Files:**
- Modify: `crates/altcanton-model/src/transaction.rs:24-28`
- Modify: `crates/altcanton-execution/src/interp.rs` (`do_fetch` call site, `Command::Fetch` fill)
- Modify: `crates/altcanton-proto/src/codec.rs` (fetch arm)
- Modify: `crates/altcanton-validation/src/projection.rs:75`
- Test: `crates/altcanton-proto/tests/codec_round_trip.rs`, `crates/altcanton-validation/tests/partial_view.rs`

**Interfaces:**
- Consumes: `NonEmpty`, `sp_required`, `CodecError::EmptyPartySet` from Tasks 1 and 2
- Produces: `Fetch.actors: NonEmpty<PartyId>`. No later task depends on this.

- [ ] **Step 1: Write the two failing tests**

Append to `crates/altcanton-proto/tests/codec_round_trip.rs`:

```rust
#[test]
fn a_fetch_with_no_actor_is_rejected_on_decode() {
    let p = pb::Transaction {
        seed: vec![0u8; 32],
        submitters: vec!["alice".to_string()],
        roots: vec![pb::Action {
            kind: Some(pb::action::Kind::Fetch(pb::Fetch {
                target: "c0".into(),
                actors: vec![],            // the fault under test
            })),
        }],
    };
    let err = altcanton_proto::codec::decode(&p).unwrap_err();
    assert!(
        matches!(err, CodecError::EmptyPartySet("Fetch.actors")),
        "expected EmptyPartySet(Fetch.actors), got {err:?}"
    );
}
```

Append to `crates/altcanton-validation/tests/partial_view.rs`:

```rust
#[test]
fn a_fetch_on_an_unknown_target_still_has_an_informee() {
    // Same reasoning as the exercise case: the guarantee comes from the
    // action's own actors, not from what the store knows about the target.
    // `Fetch` is not in this file's top-level import yet — add it there.
    use altcanton_model::transaction::Fetch;
    use altcanton_model::NonEmpty;

    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Fetch(Fetch {
            target: ContractId("never-seen".into()),
            actors: NonEmpty::one(PartyId("alice".into())),
        })],
    };
    let store = FakeStore::new();
    let projected = altcanton_validation::projection::informees(&tx, &store).unwrap();
    assert_eq!(projected[0].informees, vec![PartyId("alice".into())]);
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p altcanton-proto --test codec_round_trip a_fetch_with_no_actor`
Expected: FAIL — decode succeeds, so `unwrap_err` panics.

Run: `cargo test -p altcanton-validation --test partial_view a_fetch_on_an_unknown_target`
Expected: FAIL to compile, `actors` is still `Vec<PartyId>`.

- [ ] **Step 3: Change the field**

```rust
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fetch {
    pub target: ContractId,
    pub actors: NonEmpty<PartyId>,
}
```

Run: `cargo test -p altcanton-model`
Expected: PASS.

- [ ] **Step 4: Fix `altcanton-validation`**

`projection.rs:75` — the array literal again needs one element type:

```rust
        Action::Fetch(f) => dedup([target_signatories(&f.target, store, local_sigs)?, f.actors.to_vec()].concat()),
```

Run: `cargo check -p altcanton-validation --all-targets` and fix the sites it names.

- [ ] **Step 5: Fix `altcanton-execution`**

`do_fetch` keeps `actors: Vec<PartyId>` per the global constraints, so convert where a `NonEmpty` reaches it. At `interp.rs:190`:

```rust
                    do_fetch(&ctx, target, actors.clone())?;
```

That `actors` is the replay command's `Vec<PartyId>`, so it is unchanged. At `interp.rs:219`, `Command::Fetch.actors` stays `Vec<PartyId>`, so convert:

```rust
            Action::Fetch(f) => Command::Fetch { target: f.target.0.clone(), actors: f.actors.to_vec() },
```

Where the host calls `do_fetch` from a choice body, `HostState.current_actors` is already a `Vec<PartyId>` and does not move.

Run: `cargo check -p altcanton-execution --all-targets` and fix the sites it names.

- [ ] **Step 6: Fix `altcanton-proto`**

```rust
        tx::action::Kind::Fetch(f) => Action::Fetch(Fetch {
            target: ContractId(f.target.clone()),
            actors: sp_required(&f.actors, "Fetch.actors")?,
        }),
```

Run: `cargo check -p altcanton-proto --all-targets` and fix the sites it names.

- [ ] **Step 7: Fix the remaining crates and run everything**

Run: `cargo build --workspace --all-targets`

`Fetch` literals are the fewest — 18 across 10 targets, and Steps 3 to 6 covered the four biggest. What remains is one or two per target in `altcanton-view/tests`, `altcanton-store/tests`, `altcanton-proto/tests`, `altcanton-ledger/tests`, `altcanton-ledger/examples`, and `altcanton-execution/tests`. Use the same three idioms as Task 2.

Run: `cargo test -p altcanton-proto --test codec_round_trip a_fetch_with_no_actor`
Run: `cargo test -p altcanton-validation --test partial_view a_fetch_on_an_unknown_target`
Expected: PASS.

Run: `cargo test --workspace -- --test-threads=1`
Expected: PASS, zero failures.

Run: `cargo clippy --all-targets`
Expected: no new warnings beyond the pre-existing ones in `altcanton-view`, `altcanton-ledger`, and the `altcanton-execution` tests.

- [ ] **Step 8: Verify the vacuous call sites are now unreachable**

This step produces no code. Check the two **functions**, not the two files:

```bash
git diff main -- crates/altcanton-validation/src/authorization.rs crates/altcanton-validation/src/partial.rs
```

Expected: `partial.rs` is untouched. `authorization.rs` shows exactly one changed line — the `c.signatories.to_vec()` at line 31 from Task 2 Step 4, which fills the `intx_sigs` cache.

Then read both and confirm `require_subset` and `check_root_authorization` are unchanged, still borrowing the fields, still containing no emptiness check. That is the outcome the spec argued for: one type change fixed two duplicated implementations of the same rule without editing either.

If either function needed editing, the design did not hold. Stop and report it rather than working around it.

- [ ] **Step 9: Commit**

```bash
git add -u crates
git commit -m "fix(model): a fetch needs at least one actor

Completes the three required-authorizer sets. Neither require_subset nor
check_root_authorization changed: both borrow the field, so Deref
coercion keeps handing them the slice they already took.

This one is a decision rather than a citation. The theory doc states the
signatory premise and says nothing about fetch actors.

Refs #18."
```

---

### Task 5: Documentation

**Files:**
- Modify: `docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md` (state the rule)
- Modify: `docs/contract-language.md` (what an author sees)
- Modify: `CHANGELOG.md`

**Interfaces:**
- Consumes: the behaviour delivered by Tasks 1 to 4
- Produces: nothing code depends on

- [ ] **Step 1: State the rule in the Layer 1 design**

In `docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md`, find the subsection `### Party roles: signatories, observers, and controllers` inside §5. Its **Semantics.** paragraph already calls signatories the required authorizers of a `Create` and controllers those of an `Exercise`, so add this immediately after that paragraph. Keep sentences under 25 words and start each with its subject, per the repo's writing norms:

```markdown
**Required-authorizer sets are non-empty.** A create carries at least one signatory, and an exercise
and a fetch each carry at least one actor. `docs/theory/ledger-model-foundations.md` §1 states the
signatory half as a premise, and its covering argument uses it: a contract with no signatory lies
inside no party's projection. The rule is enforced by the type `altcanton_model::NonEmpty`, not by a
validation check, so it holds at every construction boundary. Observers and choice observers may be
empty, because a contract with no observer is normal.
```

- [ ] **Step 2: Tell authors what they will see**

In `docs/contract-language.md`, add a bullet to the **Payload rules** section under "Enforced — violating these makes the commit fail":

```markdown
- **A template's `signatories` and a choice's `controllers` must return at least one party.** An empty
  result rejects the transaction, naming the export and the template. A contract nobody witnesses
  would vanish from every participant's projection, so it cannot be created. `observers` and
  `choice_observers` may return nothing.
```

- [ ] **Step 3: Add the CHANGELOG entry**

Under `## [Unreleased]`, add a `### Fixed` section **after** the existing `### Added` block. `CHANGELOG.md` says it follows Keep a Changelog, which orders Added, Changed, Deprecated, Removed, Fixed, Security. Today the file has only `### Added`, so `### Fixed` becomes the second section:

```markdown
### Fixed

- Required-authorizer sets can no longer be empty (`altcanton-model::NonEmpty`). `Create.signatories`, `Exercise.actors`, and `Fetch.actors` were `Vec<PartyId>`, and an empty one passed both authorization implementations vacuously — `require_subset` and `check_root_authorization` each loop over the required set, so neither rejects nothing. A create with no signatory also had no informee, so no participant stored it and the union of the projections lost it, contradicting the claim Layer 3 rests on. Conformance could not catch it either, because re-interpretation reruns the same guest dispatch table and reproduces the same answer. The fix removes the representation instead of adding a check: the interpreter rejects a template or choice that computes an empty set, and the codec rejects a peer that sends one (`CodecError::EmptyPartySet`). Neither validation implementation changed. Observers and choice observers stay optional.
```

- [ ] **Step 4: Check the writing**

Read each sentence you added and confirm: under 25 words, starts with its subject, active voice, at most one aside, no metaphors. Fix any that fail before committing.

- [ ] **Step 5: Commit**

```bash
git add docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md docs/contract-language.md CHANGELOG.md
git commit -m "docs: record the non-empty party-set rule

The Layer 1 design now states the rule and cites the theory-doc premise
it enforces. The contract-language doc tells authors what an empty
computed set does.

Refs #18."
```

- [ ] **Step 6: Dispose of the spec's third open point**

Spec §12 point 3 asks whether any existing store holds a zero-signatory contract, and says to confirm rather than assume. Confirm it this way, which needs no database:

Run: `grep -n "docker run" -A6 justfile`

Expected: all three Neo4j containers — `neo4j`, `neo4j_alice`, `neo4j_bob` — run with `--rm` and mount no volume. No Neo4j data survives a container stop, so no persistent store exists that could hold such a contract. There is nothing to migrate.

Record that in the PR body rather than leaving the open point dangling. If a volume mount has appeared since this plan was written, stop: the question becomes real and needs a query against the live stores.

- [ ] **Step 7: Open the pull request**

```bash
git push -u origin feature/nonempty-party-sets
gh pr create --title "Make an unwitnessed contract impossible to construct" --body "$(cat <<'EOF'
## What this PR does

A contract with no signatory used to be constructible, and it disappeared without a trace. It passed
authorization, no participant witnessed it, and so no store held it. The union of the participants'
projections lost it, which contradicts the claim Layer 3 rests on: that union *is* the ledger.

This PR removes the representation rather than adding a check. `Create.signatories`,
`Exercise.actors`, and `Fetch.actors` now hold `NonEmpty<PartyId>`, so an empty set cannot be built at
any boundary.

## Why a type rather than a check

Two implementations of the same authorization rule already exist and neither rejects an empty set.
`require_subset` serves the strict Layer 1 path; `check_root_authorization` serves the Layer 3 apply
path, which never calls `validate()`. Both loop over the required set, so both accept nothing. A third
path would inherit the same fault.

Neither file changed in this PR. Both borrow the field, so `Deref` coercion keeps handing them the
slice they already took. One type change fixed two duplicated implementations.

## Caveats

The `Fetch.actors` rule is a decision, not a citation. The theory doc states the signatory premise and
says nothing about fetch actors.

Conformance could not have caught this fault, and still cannot catch its cousins: re-interpretation
reruns the same guest dispatch table and reproduces the same answer. The interpreter rejection added
here is the safety net. Generating guest dispatch from the type definitions would remove the class at
its source, and that remains future work.

Closes #18.

## Details

See `docs/superpowers/specs/2026-08-19-altcanton-nonempty-party-sets-design.md` for the design, and
`docs/superpowers/plans/2026-08-19-altcanton-nonempty-party-sets.md` for the task breakdown.

- `NonEmpty<T>` derefs to `[T]`, so read sites are untouched. Only construction sites moved.
- It does not sort or deduplicate. `derive_contract_id` already sorts party sets when hashing, and
  `projection::dedup` handles duplicates, so normalizing here would change content-addressed ids.
- `ContractInfo.signatories` stays `Vec<PartyId>`. `ContractStatus::Unknown` makes an empty answer
  legitimate for a contract a participant has never witnessed. The invariant is therefore narrow: a
  transaction's own required-authorizer sets are non-empty, and sets read from a store are not.
- Every action still draws at least one informee from itself, never from the store. Two tests pin
  that, using a store that answers `Unknown`.
- Two new probes in the `probes` guest: `Silent` computes no signatory, and `Mute` is wired into
  `exercise_choice` but deliberately not into `controllers` — the hand-written dispatch omission.

## How tested

`cargo test --workspace -- --test-threads=1`, Docker running for the Neo4j-backed suites. Baseline
before this work was 163 passed, 0 failed.
EOF
)"
```

---

## Self-Review

**Spec coverage.** §4 the type → Task 1. §4.1 no normalization → Global Constraints and the module doc comment in Task 1 Step 3. §5 the model change → Tasks 2, 3, 4, one field each. §6.1 `required_parties` and the `PartialTx` signatures → Task 2 Step 5, reused in Task 3 Step 4. §6.2 the codec → Task 2 Step 6, reused in Tasks 3 and 4. §6.3 the store staying `Vec` → Global Constraints, and tested in Task 3 Step 1 and Task 4 Step 1 rather than asserted. §6.4 the carriers → Global Constraints, applied per task. §6.5 the construction sites → the per-target maps in Steps 8. §7 what this removes → Task 4 Step 8 verifies it. §8 every test → distributed across Tasks 2, 3, 4. §9 no new dependency → Task 1 writes `NonEmpty` by hand. §10 docs → Task 5.

**The spec's open points are resolved, not inherited.** §12.1 asked where a `nonempty!` macro should live: this plan writes no macro, and uses `NonEmpty::new(..).unwrap()` in tests instead, which was the cheaper answer the spec offered. §12.2 asked whether `EmptySet` should carry a field name: it stays a unit struct, because `required_parties` and `CodecError::EmptyPartySet` each supply their own context. §12.3 asked about existing stored data: Task 5 Step 6 disposes of it with evidence.

**Placeholder scan.** No TBDs. Every code step carries the code. The Steps 8 do not enumerate every literal, and that is deliberate: they give the per-target counts, the three replacement idioms, and the order to work in, and the compiler names the individual lines better than a stale list would. 131 literals across the three types.

**Type consistency.** `NonEmpty::new`, `NonEmpty::one`, `NonEmpty::into_vec`, `EmptySet`, `required_parties`, `sp_required`, and `CodecError::EmptyPartySet` keep one name and one signature throughout. `required_parties` is defined in Task 2 and reused in Task 3 with the same argument order. `sp_required` is defined in Task 2 Step 6 and reused in Tasks 3 and 4. The proto types are `pb::*`, matching the alias `codec_round_trip.rs` already uses.

**Assertions match their implementations.** The interpreter messages come from `{which:?}` on `PartyExport`, which prints the variant name, so the tests assert `"Signatories"` and `"Controllers"` with that capitalisation. A lowercase assertion would fail against its own implementation.

**One risk worth naming.** Tasks 2, 3, and 4 each leave the workspace uncompilable mid-task, because a field's type cannot change apart from its callers. Each task still ends in one commit on a green build with the full suite run, which is the gate. Splitting by field rather than by crate is what keeps each task independently reviewable.
