# Payload Encoding + Content-Addressed Identity Implementation Plan (Plan A)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace offset-based contract ids and opaque-JSON payload storage with a typed field-map encoding stored as native Neo4j properties and authenticated, content-addressed contract ids minted at interpretation time.

**Architecture:** A pure `FieldMap` (in `altcanton-model`) lowers a payload's `serde_json::Value` to a sorted set of dotted-path typed leaves — the form we store natively in Neo4j and canonically encode for hashing. Contract ids become `SHA-256(DS ‖ seed ‖ create_index ‖ canonical_contents)`, minted by the transaction builder the moment a create is recorded, so ids are real (never placeholder) throughout interpretation. The `ContractRef::Local` / `LocalId` / `{offset}#{index}` machinery is deleted; validation resolves in-transaction creates by matching `ContractId`.

**Tech Stack:** Rust (edition 2024), `sha2` (new dep in `altcanton-model`), `neo4rs 0.8.0`, `serde_json`, Neo4j (Docker testcontainers for store integration tests).

**Scope:** Spec §3 (encoding + native storage), §4 (identity), §6 (architecture). Conformance re-interpretation (spec §5) is **Plan B**, written after this lands. Source spec: `docs/superpowers/specs/2026-07-12-altcanton-layer2-payload-identity-conformance-design.md`.

## Global Constraints

- Rust **edition 2024**, resolver 3, **MSRV 1.93**. Do not raise the floor.
- **`cargo fmt` is NOT enforced — do not reformat existing code.** Match the surrounding compact style.
- **Never commit to `main`.** Work on the current feature branch; the pilot merges via PR. Stage files intentionally (`git add <path>`), never `git add -A`.
- Commit trailer on every commit: `Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>`.
- **Payload number rule:** payloads contain no floats. Exact amounts are integers or decimal-strings. Lowering rejects any JSON float and any integer outside `i64` range (neo4rs 0.8 has no `u64`/`i128` `BoltType`).
- **Payload shape rule:** payloads are records / lists / scalars / optionals; no maps with dynamic string keys; field names contain no `.`.
- neo4rs 0.8 patterns: `Graph::execute(q).await` for non-txn reads then `stream.next().await`; inside a txn `txn.execute(q).await` then `rows.next(&mut *txn).await`; `.param(k, v)` takes `Into<BoltType>`.
- `cargo test --workspace` is green at the start (store integration + testcontainer tests require Docker). Every task ends green.
- **Test-authoring gotcha (from Task 6 onward):** content-addressed ids mean two byte-identical creates with the same `create_index` under the same `seed` mint the *same* `contract_id` — a second `commit` of such a create fails the `contract_id_unique` constraint. This is correct behavior, not a bug. A test that must commit two *distinct* contracts with identical contents (via the builder/`commit` path) must give the two transactions **different seeds** (not both `Seed::ZERO`). Tests that build `Transaction` literals directly (validation/store) sidestep this by assigning their own distinct `contract_id` strings.

---

## File Structure

**New files:**
- `crates/altcanton-model/src/fieldmap.rs` — the `FieldMap` type, JSON↔field-map lowering/inversion, canonical byte encoding. New module because payload encoding is a cohesive concern that would bloat `ids.rs`/`transaction.rs`; justified per the spec's "one responsibility per file".

**Modified files:**
- `crates/altcanton-model/src/ids.rs` — add `Seed`, `derive_contract_id`; remove `LocalId`.
- `crates/altcanton-model/src/lib.rs` — export `fieldmap`, `Seed`; drop `LocalId`.
- `crates/altcanton-model/src/transaction.rs` — `Transaction.seed`; `Create.contract_id`; `Exercise`/`Fetch` `target: ContractId`; remove `ContractRef`.
- `crates/altcanton-model/Cargo.toml` — add `sha2`.
- `crates/altcanton-validation/src/consistency.rs`, `.../authorization.rs` — resolve in-tx creates by `ContractId`.
- `crates/altcanton-execution/src/builder.rs` — mint id at `record_create`; key in-tx table by `ContractId`; carry `seed` + `create_index`.
- `crates/altcanton-execution/src/interp.rs`, `.../wire.rs`, `.../host.rs` — thread `seed`; drop `local:`/`Local` path; the `ledger::Host::create` impl returns the real id (`id.0`) instead of `local_cid(id)`.
- `crates/altcanton-store/src/commit.rs` — use `Create.contract_id`; drop `{offset}#{index}`/`local_to_cid`; write native properties; store `seed`.
- `crates/altcanton-store/src/reads.rs` — reconstruct JSON from native properties.
- `crates/altcanton-execution/src/neo4j.rs` — reconstruct JSON from native properties.
- `crates/altcanton-ledger/src/lib.rs` — `referenced_existing` over `ContractId` targets.
- Tests + `crates/altcanton-ledger/examples/demo.rs` + `example-contracts/` + docs.

---

## Task 1: `FieldMap` type + lowering (JSON → field map)

**Files:**
- Create: `crates/altcanton-model/src/fieldmap.rs`
- Modify: `crates/altcanton-model/src/lib.rs`

**Interfaces:**
- Produces:
  - `pub enum Scalar { Int(i64), Bool(bool), Str(String), List(Vec<Scalar>) }` (derive `Clone, PartialEq, Debug`)
  - `pub struct FieldMap(pub std::collections::BTreeMap<String, Scalar>)` (derive `Clone, PartialEq, Debug`)
  - `pub enum LoweringError { Float(String), OversizedInt(String) }` (derive `Clone, PartialEq, Debug`; `String` = offending dotted path)
  - `pub fn lower(v: &serde_json::Value) -> Result<FieldMap, LoweringError>`

- [ ] **Step 1: Write failing tests**

Add to `crates/altcanton-model/src/fieldmap.rs`:

```rust
#[cfg(test)]
mod lower_tests {
    use super::*;
    use serde_json::json;

    fn s(k: &str) -> String { k.to_string() }

    #[test]
    fn flat_scalars() {
        let fm = lower(&json!({"owner": "alice", "n": 3, "ok": true})).unwrap();
        assert_eq!(fm.0.get("owner"), Some(&Scalar::Str(s("alice"))));
        assert_eq!(fm.0.get("n"), Some(&Scalar::Int(3)));
        assert_eq!(fm.0.get("ok"), Some(&Scalar::Bool(true)));
    }

    #[test]
    fn nested_records_use_dotted_paths() {
        let fm = lower(&json!({"meta": {"ref": "x"}})).unwrap();
        assert_eq!(fm.0.get("meta.ref"), Some(&Scalar::Str(s("x"))));
    }

    #[test]
    fn scalar_array_is_one_list_leaf() {
        let fm = lower(&json!({"tags": ["a", "b"]})).unwrap();
        assert_eq!(fm.0.get("tags"), Some(&Scalar::List(vec![Scalar::Str(s("a")), Scalar::Str(s("b"))])));
    }

    #[test]
    fn record_array_uses_indexed_paths() {
        let fm = lower(&json!({"items": [{"sku": "p"}, {"sku": "q"}]})).unwrap();
        assert_eq!(fm.0.get("items.0.sku"), Some(&Scalar::Str(s("p"))));
        assert_eq!(fm.0.get("items.1.sku"), Some(&Scalar::Str(s("q"))));
    }

    #[test]
    fn null_is_omitted() {
        let fm = lower(&json!({"a": 1, "b": null})).unwrap();
        assert!(fm.0.contains_key("a"));
        assert!(!fm.0.contains_key("b"));
    }

    #[test]
    fn float_is_rejected_with_path() {
        assert_eq!(lower(&json!({"amount": 1.5})), Err(LoweringError::Float("amount".into())));
    }

    #[test]
    fn oversized_uint_is_rejected() {
        let big = json!({"x": u64::MAX});
        assert_eq!(lower(&big), Err(LoweringError::OversizedInt("x".into())));
    }
}
```

- [ ] **Step 2: Run tests, verify they fail**

Run: `cargo test -p altcanton-model fieldmap::lower_tests 2>&1 | tail -20`
Expected: FAIL — `fieldmap` module / `lower` not found.

- [ ] **Step 3: Implement the module**

Write at the top of `crates/altcanton-model/src/fieldmap.rs`:

```rust
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Debug)]
pub enum Scalar { Int(i64), Bool(bool), Str(String), List(Vec<Scalar>) }

#[derive(Clone, PartialEq, Debug)]
pub struct FieldMap(pub BTreeMap<String, Scalar>);

#[derive(Clone, PartialEq, Debug)]
pub enum LoweringError { Float(String), OversizedInt(String) }

/// Lower a payload JSON value to a sorted field map (§3.1). Records nest via
/// dotted paths; scalar arrays are a single `List` leaf; arrays of non-scalars
/// use indexed paths (`items.0.sku`). Floats and out-of-`i64`-range integers are
/// rejected (the payload number rule).
pub fn lower(v: &Value) -> Result<FieldMap, LoweringError> {
    let mut out = BTreeMap::new();
    flatten("", v, &mut out)?;
    Ok(FieldMap(out))
}

fn join(prefix: &str, seg: &str) -> String {
    if prefix.is_empty() { seg.to_string() } else { format!("{prefix}.{seg}") }
}

fn is_scalar(v: &Value) -> bool {
    matches!(v, Value::Bool(_) | Value::Number(_) | Value::String(_))
}

fn scalar_of(path: &str, v: &Value) -> Result<Scalar, LoweringError> {
    match v {
        Value::Bool(b) => Ok(Scalar::Bool(*b)),
        Value::String(s) => Ok(Scalar::Str(s.clone())),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() { Ok(Scalar::Int(i)) }
            else if n.is_f64() { Err(LoweringError::Float(path.to_string())) }
            else { Err(LoweringError::OversizedInt(path.to_string())) } // u64 > i64::MAX
        }
        _ => unreachable!("scalar_of called on non-scalar"),
    }
}

fn flatten(prefix: &str, v: &Value, out: &mut BTreeMap<String, Scalar>) -> Result<(), LoweringError> {
    match v {
        Value::Null => Ok(()), // Optional::None -> no leaf
        Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            out.insert(prefix.to_string(), scalar_of(prefix, v)?);
            Ok(())
        }
        Value::Array(items) => {
            if items.iter().all(is_scalar) {
                let mut list = Vec::with_capacity(items.len());
                for (i, it) in items.iter().enumerate() {
                    list.push(scalar_of(&format!("{prefix}.{i}"), it)?);
                }
                out.insert(prefix.to_string(), Scalar::List(list));
            } else {
                for (i, it) in items.iter().enumerate() {
                    flatten(&join(prefix, &i.to_string()), it, out)?;
                }
            }
            Ok(())
        }
        Value::Object(map) => {
            for (k, val) in map {
                flatten(&join(prefix, k), val, out)?;
            }
            Ok(())
        }
    }
}
```

Add to `crates/altcanton-model/src/lib.rs` (near the other `pub mod`/`pub use` lines):

```rust
pub mod fieldmap;
pub use fieldmap::{FieldMap, LoweringError, Scalar};
```

- [ ] **Step 4: Run tests, verify pass**

Run: `cargo test -p altcanton-model fieldmap::lower_tests 2>&1 | tail -20`
Expected: PASS (7 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-model/src/fieldmap.rs crates/altcanton-model/src/lib.rs
git commit -m "feat(model): FieldMap + JSON lowering with float/oversized-int reject

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 2: Field map → JSON inversion (round-trip)

**Files:**
- Modify: `crates/altcanton-model/src/fieldmap.rs`

**Interfaces:**
- Consumes: `FieldMap`, `Scalar`, `lower` (Task 1).
- Produces: `pub fn to_json(fm: &FieldMap) -> serde_json::Value`

**Why:** reads reconstruct the exact JSON the guest serialized (spec §3.2); `fetch`/conformance depend on it. Convention: all-digit path segment ⇒ array index, else record field.

- [ ] **Step 1: Write failing tests**

Add to `crates/altcanton-model/src/fieldmap.rs`:

```rust
#[cfg(test)]
mod invert_tests {
    use super::*;
    use serde_json::json;

    fn roundtrip(v: serde_json::Value) {
        let fm = lower(&v).unwrap();
        assert_eq!(to_json(&fm), v, "round-trip mismatch");
    }

    #[test] fn rt_flat() { roundtrip(json!({"owner": "alice", "n": 3, "ok": true})); }
    #[test] fn rt_nested() { roundtrip(json!({"meta": {"ref": "x", "deep": {"y": 2}}})); }
    #[test] fn rt_scalar_array() { roundtrip(json!({"tags": ["a", "b"]})); }
    #[test] fn rt_record_array() { roundtrip(json!({"items": [{"sku": "p"}, {"sku": "q"}]})); }
    #[test] fn rt_empty_scalar_array() { roundtrip(json!({"tags": []})); }
    #[test] fn rt_mixed() { roundtrip(json!({"a": 1, "b": {"c": ["x", "y"]}, "d": [{"e": 2}]})); }
}
```

- [ ] **Step 2: Run tests, verify they fail**

Run: `cargo test -p altcanton-model fieldmap::invert_tests 2>&1 | tail -20`
Expected: FAIL — `to_json` not found.

- [ ] **Step 3: Implement `to_json`**

Add to `crates/altcanton-model/src/fieldmap.rs`:

```rust
/// Invert `lower` (§3.2). All-digit path segments denote array indices; every
/// other segment a record field. Scalar `List` leaves become JSON arrays.
pub fn to_json(fm: &FieldMap) -> Value {
    let mut root = Value::Null;
    for (path, scalar) in &fm.0 {
        let segs: Vec<&str> = path.split('.').collect();
        insert(&mut root, &segs, scalar_to_json(scalar));
    }
    if root.is_null() { Value::Object(serde_json::Map::new()) } else { root }
}

fn scalar_to_json(s: &Scalar) -> Value {
    match s {
        Scalar::Int(i) => Value::from(*i),
        Scalar::Bool(b) => Value::from(*b),
        Scalar::Str(s) => Value::from(s.clone()),
        Scalar::List(items) => Value::Array(items.iter().map(scalar_to_json).collect()),
    }
}

fn is_index(seg: &str) -> bool { !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()) }

fn insert(node: &mut Value, segs: &[&str], leaf: Value) {
    let seg = segs[0];
    let last = segs.len() == 1;
    if is_index(seg) {
        let idx: usize = seg.parse().unwrap();
        if !node.is_array() { *node = Value::Array(Vec::new()); }
        let arr = node.as_array_mut().unwrap();
        while arr.len() <= idx { arr.push(Value::Null); }
        if last { arr[idx] = leaf; } else { insert(&mut arr[idx], &segs[1..], leaf); }
    } else {
        if !node.is_object() { *node = Value::Object(serde_json::Map::new()); }
        let obj = node.as_object_mut().unwrap();
        if last { obj.insert(seg.to_string(), leaf); }
        else { insert(obj.entry(seg.to_string()).or_insert(Value::Null), &segs[1..], leaf); }
    }
}
```

- [ ] **Step 4: Run tests, verify pass**

Run: `cargo test -p altcanton-model fieldmap::invert_tests 2>&1 | tail -20`
Expected: PASS (6 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-model/src/fieldmap.rs
git commit -m "feat(model): FieldMap -> JSON inversion (round-trip)

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 3: Field map canonical byte encoding

**Files:**
- Modify: `crates/altcanton-model/src/fieldmap.rs`

**Interfaces:**
- Consumes: `FieldMap`, `Scalar` (Task 1).
- Produces: `pub fn canonical_bytes(fm: &FieldMap) -> Vec<u8>`

**Why:** the deterministic input to id hashing (§4) and conformance comparison (§5). `BTreeMap` gives sorted paths; framing is length-prefixed so no two distinct maps collide.

- [ ] **Step 1: Write failing tests**

Add to `crates/altcanton-model/src/fieldmap.rs`:

```rust
#[cfg(test)]
mod canon_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn key_order_is_irrelevant_to_bytes() {
        let a = canonical_bytes(&lower(&json!({"x": 1, "y": 2})).unwrap());
        let b = canonical_bytes(&lower(&json!({"y": 2, "x": 1})).unwrap());
        assert_eq!(a, b);
    }

    #[test]
    fn distinct_values_differ() {
        let a = canonical_bytes(&lower(&json!({"x": 1})).unwrap());
        let b = canonical_bytes(&lower(&json!({"x": 2})).unwrap());
        assert_ne!(a, b);
    }

    #[test]
    fn int_and_string_do_not_alias() {
        let a = canonical_bytes(&lower(&json!({"x": 1})).unwrap());
        let b = canonical_bytes(&lower(&json!({"x": "1"})).unwrap());
        assert_ne!(a, b);
    }

    #[test]
    fn framing_prevents_boundary_collision() {
        // {"a":"b","c":"d"} must not equal {"ab":"","cd":""}-style reshuffles.
        let a = canonical_bytes(&lower(&json!({"a": "bc"})).unwrap());
        let b = canonical_bytes(&lower(&json!({"ab": "c"})).unwrap());
        assert_ne!(a, b);
    }
}
```

- [ ] **Step 2: Run tests, verify they fail**

Run: `cargo test -p altcanton-model fieldmap::canon_tests 2>&1 | tail -20`
Expected: FAIL — `canonical_bytes` not found.

- [ ] **Step 3: Implement `canonical_bytes`**

Add to `crates/altcanton-model/src/fieldmap.rs`:

```rust
/// Deterministic byte encoding of a field map. Leaves are already sorted by the
/// `BTreeMap`. Every variable-length field is length-prefixed (u32 big-endian),
/// so distinct maps never produce equal bytes.
pub fn canonical_bytes(fm: &FieldMap) -> Vec<u8> {
    let mut out = Vec::new();
    put_u32(&mut out, fm.0.len() as u32);
    for (path, scalar) in &fm.0 {
        put_bytes(&mut out, path.as_bytes());
        put_scalar(&mut out, scalar);
    }
    out
}

fn put_u32(out: &mut Vec<u8>, n: u32) { out.extend_from_slice(&n.to_be_bytes()); }
fn put_bytes(out: &mut Vec<u8>, b: &[u8]) { put_u32(out, b.len() as u32); out.extend_from_slice(b); }

fn put_scalar(out: &mut Vec<u8>, s: &Scalar) {
    match s {
        Scalar::Int(i) => { out.push(0x01); out.extend_from_slice(&i.to_be_bytes()); }
        Scalar::Bool(b) => { out.push(0x02); out.push(*b as u8); }
        Scalar::Str(s) => { out.push(0x03); put_bytes(out, s.as_bytes()); }
        Scalar::List(items) => {
            out.push(0x04);
            put_u32(out, items.len() as u32);
            for it in items { put_scalar(out, it); }
        }
    }
}
```

- [ ] **Step 4: Run tests, verify pass**

Run: `cargo test -p altcanton-model fieldmap::canon_tests 2>&1 | tail -20`
Expected: PASS (4 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-model/src/fieldmap.rs
git commit -m "feat(model): canonical byte encoding of FieldMap

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 4: `Seed` type + `derive_contract_id`

**Files:**
- Modify: `crates/altcanton-model/src/ids.rs`, `crates/altcanton-model/src/lib.rs`, `crates/altcanton-model/Cargo.toml`

**Interfaces:**
- Consumes: `FieldMap`, `canonical_bytes` (Task 3); `CodeRef`, `PartyId`, `ContractId` (existing).
- Produces:
  - `pub struct Seed(pub [u8; 32])` (derive `Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize`) with `pub const ZERO: Seed = Seed([0u8; 32]);`
  - `pub fn derive_contract_id(seed: &Seed, create_index: u32, code_ref: &CodeRef, args_canonical: &[u8], signatories: &[PartyId], observers: &[PartyId]) -> ContractId`

- [ ] **Step 1: Add the `sha2` dependency**

In `crates/altcanton-model/Cargo.toml`, under `[dependencies]`, add (check the workspace root `Cargo.toml` for a `[workspace.dependencies]` entry first; if present use `sha2.workspace = true`, otherwise pin directly):

```toml
sha2 = "0.10"
```

Run: `cargo build -p altcanton-model 2>&1 | tail -5` — Expected: builds (dependency resolves).

- [ ] **Step 2: Write failing tests**

Add to `crates/altcanton-model/src/ids.rs` `mod tests`:

```rust
    use crate::fieldmap::{canonical_bytes, lower};
    use crate::CodeRef;
    use serde_json::json;

    fn canon(v: serde_json::Value) -> Vec<u8> { canonical_bytes(&lower(&v).unwrap()) }

    #[test]
    fn derive_is_deterministic() {
        let seed = Seed([7u8; 32]);
        let cr = CodeRef("m#Iou".into());
        let a = canon(json!({"amount": 5}));
        let id1 = derive_contract_id(&seed, 0, &cr, &a, &[PartyId("alice".into())], &[]);
        let id2 = derive_contract_id(&seed, 0, &cr, &a, &[PartyId("alice".into())], &[]);
        assert_eq!(id1, id2);
    }

    #[test]
    fn identical_creates_differ_by_index() {
        let seed = Seed([7u8; 32]);
        let cr = CodeRef("m#Iou".into());
        let a = canon(json!({"amount": 5}));
        let id0 = derive_contract_id(&seed, 0, &cr, &a, &[PartyId("alice".into())], &[]);
        let id1 = derive_contract_id(&seed, 1, &cr, &a, &[PartyId("alice".into())], &[]);
        assert_ne!(id0, id1);
    }

    #[test]
    fn differ_by_seed_and_by_contents_and_by_parties() {
        let cr = CodeRef("m#Iou".into());
        let a = canon(json!({"amount": 5}));
        let base = derive_contract_id(&Seed([1u8;32]), 0, &cr, &a, &[PartyId("alice".into())], &[]);
        assert_ne!(base, derive_contract_id(&Seed([2u8;32]), 0, &cr, &a, &[PartyId("alice".into())], &[]));
        assert_ne!(base, derive_contract_id(&Seed([1u8;32]), 0, &cr, &canon(json!({"amount": 6})), &[PartyId("alice".into())], &[]));
        assert_ne!(base, derive_contract_id(&Seed([1u8;32]), 0, &cr, &a, &[PartyId("bob".into())], &[]));
    }

    #[test]
    fn party_set_order_does_not_matter() {
        let cr = CodeRef("m#Iou".into());
        let a = canon(json!({"amount": 5}));
        let s1 = vec![PartyId("alice".into()), PartyId("bob".into())];
        let s2 = vec![PartyId("bob".into()), PartyId("alice".into())];
        assert_eq!(
            derive_contract_id(&Seed([1u8;32]), 0, &cr, &a, &s1, &[]),
            derive_contract_id(&Seed([1u8;32]), 0, &cr, &a, &s2, &[]),
        );
    }

    #[test]
    fn seed_roundtrips_through_json() {
        let seed = Seed([9u8; 32]);
        let j = serde_json::to_string(&seed).unwrap();
        assert_eq!(serde_json::from_str::<Seed>(&j).unwrap(), seed);
    }
```

- [ ] **Step 3: Run tests, verify they fail**

Run: `cargo test -p altcanton-model ids::tests 2>&1 | tail -20`
Expected: FAIL — `Seed` / `derive_contract_id` not found.

- [ ] **Step 4: Implement**

Add to `crates/altcanton-model/src/ids.rs` (top uses + new items):

```rust
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Seed(pub [u8; 32]);

impl Seed { pub const ZERO: Seed = Seed([0u8; 32]); }

const CID_DS: &[u8] = b"altcanton-cid-v1";

/// Authenticated, content-addressed contract id (§4.1):
/// `SHA-256(DS ‖ seed ‖ create_index ‖ code_ref ‖ args_canonical ‖ sigs ‖ obs)`,
/// hex-rendered. Party sets are sorted (they are sets). All variable-length
/// fields are length-prefixed.
pub fn derive_contract_id(
    seed: &Seed, create_index: u32, code_ref: &CodeRef, args_canonical: &[u8],
    signatories: &[PartyId], observers: &[PartyId],
) -> ContractId {
    let mut h = Sha256::new();
    h.update(CID_DS);
    h.update(seed.0);
    h.update(create_index.to_be_bytes());
    put_lp(&mut h, code_ref.0.as_bytes());
    put_lp(&mut h, args_canonical);
    put_parties(&mut h, signatories);
    put_parties(&mut h, observers);
    let digest = h.finalize();
    ContractId(hex(digest.as_slice()))
}

fn put_lp(h: &mut Sha256, b: &[u8]) { h.update((b.len() as u32).to_be_bytes()); h.update(b); }

fn put_parties(h: &mut Sha256, parties: &[PartyId]) {
    let mut names: Vec<&str> = parties.iter().map(|p| p.0.as_str()).collect();
    names.sort_unstable();
    h.update((names.len() as u32).to_be_bytes());
    for n in names { put_lp(h, n.as_bytes()); }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes { s.push_str(&format!("{b:02x}")); }
    s
}
```

Add `Seed` to `crates/altcanton-model/src/lib.rs` exports:

```rust
pub use ids::{CodeRef, ContractId, Offset, PartyId, Seed, derive_contract_id};
```

(Leave `LocalId` in the export line for now — Task 6 removes it.)

- [ ] **Step 5: Run tests, verify pass**

Run: `cargo test -p altcanton-model ids::tests 2>&1 | tail -20`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-model/src/ids.rs crates/altcanton-model/src/lib.rs crates/altcanton-model/Cargo.toml
git commit -m "feat(model): Seed + authenticated content-addressed derive_contract_id

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 5: Add `Transaction.seed` field (mechanical cascade, no behavior change)

**Files:**
- Modify: `crates/altcanton-model/src/transaction.rs`
- Modify (add `seed`): `crates/altcanton-execution/src/builder.rs` (`PartialTx::new` → `Transaction`), `crates/altcanton-execution/src/interp.rs` (`Interpreter::start`/`finish` path), every `Transaction { .. }` literal in tests/examples.

**Interfaces:**
- Consumes: `Seed` (Task 4).
- Produces: `Transaction` now has `pub seed: Seed` as its first field. `PartialTx::new(submitters, seed)` and the `Interpreter` run methods take a `Seed`.

**Why isolate this:** adding a required field touches every `Transaction` literal. Do it mechanically with `Seed::ZERO` and no id logic yet, so the diff is pure churn and stays green.

- [ ] **Step 1: Add the field to the type**

In `crates/altcanton-model/src/transaction.rs`, change the struct:

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transaction {
    pub seed: crate::Seed,
    pub submitters: Vec<PartyId>,
    pub roots: Vec<Action>,
}
```

- [ ] **Step 2: Fix the builder and interpreter to thread a seed**

In `crates/altcanton-execution/src/builder.rs`:
- Add a `seed: altcanton_model::Seed` field to `PartialTx`, and change `new`:

```rust
pub fn new(submitters: Vec<PartyId>, seed: altcanton_model::Seed) -> Self {
    Self { submitters, seed, frames: Vec::new(), next_local: 0, locals: HashMap::new() }
}
```
- In `finish`, build `Transaction { seed: self.seed, submitters: self.submitters, roots: ... }`.

In `crates/altcanton-execution/src/interp.rs`:
- `start(&self, submitters, seed)` creates `PartialTx::new(submitters, seed)`.
- `run_create_command` / `run_exercise_command` gain a `seed: Seed` parameter and pass it to `start`.

- [ ] **Step 3: Fix every `Transaction { .. }` literal**

Add `seed: altcanton_model::Seed::ZERO,` (or `Seed::ZERO` where imported) as the first field to each literal. Exact sites (verify with `rg -n "Transaction \{" crates`):
- `crates/altcanton-model/src/transaction.rs` — the two `mod tests` literals.
- `crates/altcanton-validation/src/consistency.rs`, `.../authorization.rs` — test literals.
- `crates/altcanton-store/tests/integration.rs` — every literal.
- `crates/altcanton-ledger/tests/end_to_end.rs`, `.../success_criteria.rs` — every literal.
- `crates/altcanton-ledger/examples/demo.rs` — every literal.
- `crates/altcanton-testkit/src/lib.rs` — every literal / generator.
- Any `PartialTx::new(` call in `builder.rs` tests and `interp.rs` tests — add `, Seed::ZERO`.
- **`crates/altcanton-execution/tests/e2e.rs` and `.../tests/nesting.rs`** — these call `run_create_command(...)` / `run_exercise_command(...)`, which gain a trailing `seed: Seed` parameter. Add `, altcanton_model::Seed::ZERO` (or a per-test seed) to each call (`e2e.rs:27,34`; `nesting.rs:15,37`). Decide the exact parameter position (recommended: `run_create_command(submitters, seed, code_ref, args)` and `run_exercise_command(submitters, seed, target, choice, arg)`) and keep it consistent.

Representative edit (a test literal):

```rust
let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![p("alice")], roots: vec![create(0)] };
```

- [ ] **Step 4: Build + test workspace**

Run: `cargo test --workspace 2>&1 | tail -25`
Expected: PASS — same test count as before (seed is stored but unused). Fix any missed literal the compiler flags.

- [ ] **Step 5: Commit**

```bash
git add -u
git commit -m "feat(model): add Transaction.seed (threaded through builder/interp; unused for now)

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

(`git add -u` is acceptable here — this task's changes are all the seed cascade. Review `git diff --staged` before committing to confirm nothing unrelated is staged.)

---

## Task 6: Mint content-addressed ids; remove `ContractRef`/`LocalId`; validate in-tx by id

**Files:**
- Modify: `crates/altcanton-model/src/transaction.rs` (`Create.contract_id`; `Exercise`/`Fetch` `target: ContractId`; remove `ContractRef`), `crates/altcanton-model/src/ids.rs` + `lib.rs` (remove `LocalId`), `crates/altcanton-validation/src/consistency.rs`, `.../authorization.rs`, `crates/altcanton-execution/src/builder.rs`, `.../interp.rs`, `.../wire.rs`, `crates/altcanton-store/src/commit.rs`, `crates/altcanton-ledger/src/lib.rs`, and all test/example literals.

**Interfaces:**
- Consumes: `derive_contract_id`, `Seed`, `canonical_bytes`, `lower` (Tasks 1–4).
- Produces:
  - `Create { pub contract_id: ContractId, pub code_ref: CodeRef, pub signatories: Vec<PartyId>, pub observers: Vec<PartyId>, pub arguments: serde_json::Value }` (no `local_id`).
  - `Exercise.target: ContractId`, `Fetch.target: ContractId`. `ContractRef` and `LocalId` deleted.
  - `PartialTx::record_create(..) -> Result<ContractId, LoweringError>` — mints the id.
  - `Committed { pub offset: Offset, pub contract_ids: Vec<ContractId> }`.

**This is the largest task.** Storage stays the `create_arguments` JSON blob (Task 7 makes it native). The deliverable: content-addressed ids end-to-end, `cargo test --workspace` green.

- [ ] **Step 1: Write the failing test (create-then-use by content id + minting)**

Add to `crates/altcanton-execution/src/builder.rs` `mod tests`:

```rust
    #[test]
    fn record_create_mints_content_addressed_id_and_is_referenceable() {
        use altcanton_model::Seed;
        let mut b = PartialTx::new(vec![p("alice")], Seed([3u8; 32]));
        b.push_frame();
        let id = b.record_create(CodeRef("m#T".into()), json!({"n": 1}), vec![p("alice")], vec![]).unwrap();
        // id is the 64-char hex SHA-256, not "local:0" / "0#0"
        assert_eq!(id.0.len(), 64);
        assert!(id.0.chars().all(|c| c.is_ascii_hexdigit()));
        // the in-tx table is keyed by the real id now
        assert!(b.local(&id).is_some());
        // a second identical create at index 1 gets a different id
        let id2 = b.record_create(CodeRef("m#T".into()), json!({"n": 1}), vec![p("alice")], vec![]).unwrap();
        assert_ne!(id, id2);
    }
```

Add to `crates/altcanton-validation/src/consistency.rs` `mod tests` (create-then-archive by id):

```rust
    #[test]
    fn create_then_consume_same_tx_by_contract_id() {
        let cid = ContractId("c-new".into());
        let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![], roots: vec![
            Action::Create(Create { contract_id: cid.clone(), code_ref: CodeRef("m#T".into()),
                signatories: vec![], observers: vec![], arguments: serde_json::json!({}) }),
            ex_consuming(cid.clone()),
        ] };
        // created earlier in preorder, so consuming it is consistent against an empty store
        assert!(check_consistency(&tx, &MapStore(Default::default())).is_ok());
    }
```

- [ ] **Step 2: Run tests, verify they fail**

Run: `cargo test -p altcanton-execution builder 2>&1 | tail -20` — Expected: FAIL (`record_create` signature/return, `local(&id)`).
(The consistency test won't compile until the type changes — that's expected; it drives Step 3.)

- [ ] **Step 3: Reshape the model types**

In `crates/altcanton-model/src/transaction.rs`:
- Delete the `ContractRef` enum.
- `Create`: replace `pub local_id: LocalId` with `pub contract_id: ContractId`.
- `Exercise`: `pub target: ContractId`.
- `Fetch`: `pub target: ContractId`.
- Fix the `mod tests` literals: `create(local)` helper now takes/sets a `contract_id`; targets become `ContractId(...)` directly.
- Remove the `LocalId` import.

In `crates/altcanton-model/src/ids.rs`: delete the `LocalId` struct and its test (`ids_roundtrip`/`contract_id_is_hashable_key` stay; drop `LocalId`). In `lib.rs`: remove `LocalId` from the `pub use`.

- [ ] **Step 4: Mint ids in the builder**

In `crates/altcanton-execution/src/builder.rs`:
- `LocalContract` stays (fields unchanged). `locals: HashMap<String, LocalContract>` keyed by the contract-id string; `next_local: u32` stays (now the `create_index`).
- Rewrite `record_create`:

```rust
pub fn record_create(&mut self, code_ref: CodeRef, arguments: serde_json::Value,
    signatories: Vec<PartyId>, observers: Vec<PartyId>) -> Result<ContractId, LoweringError> {
    let create_index = self.next_local;
    self.next_local += 1;
    let canon = canonical_bytes(&lower(&arguments)?);
    let cid = derive_contract_id(&self.seed, create_index, &code_ref, &canon, &signatories, &observers);
    self.locals.insert(cid.0.clone(), LocalContract {
        code_ref: code_ref.clone(), arguments: arguments.clone(),
        signatories: signatories.clone(), observers: observers.clone(),
    });
    self.top().push(Action::Create(Create {
        contract_id: cid.clone(), code_ref, signatories, observers, arguments }));
    Ok(cid)
}
```
- `record_fetch`/`record_exercise` take `target: ContractId`.
- `local(&self, id: &ContractId) -> Option<&LocalContract>` looks up `self.locals.get(&id.0)`.
- Imports: `use altcanton_model::{CodeRef, ContractId, PartyId, LoweringError, derive_contract_id}; use altcanton_model::fieldmap::{canonical_bytes, lower};`.

- [ ] **Step 5: Update interp + wire to hand real ids to the guest**

In `crates/altcanton-execution/src/wire.rs`: delete `local_cid`, the `local:` handling in `parse_ref`, and the `Local` branch. `parse_ref(s) -> ContractId` becomes `ContractId(s.to_string())`. Keep `split_code_ref`.

In `crates/altcanton-execution/src/interp.rs`:
- `resolve(ctx, cid)`: parse to `ContractId`; first try the in-tx table (`ctx.builder.borrow().local(&id)`), else the reader. Return the `ContractId` as the resolved target. (`struct Resolved { target: ContractId, code_ref, arguments }`.)
- `do_create` returns the minted `ContractId` (propagate `LoweringError` as `ExErr::Reject(format!("bad create args: {e:?}"))`).
- `record_exercise`/`record_fetch` calls pass the resolved `ContractId`.
- `run_create_command`/`run_exercise_command` already receive `seed` (Task 5); ensure `start` seeds the builder.

In `crates/altcanton-execution/src/host.rs` (the WIT `create` import — this is where the id reaches the guest):
- Remove `use crate::wire::local_cid;` (line 3).
- In `ledger::Host::create`, change the success arm from `Ok(id) => Ok(local_cid(id)),` to `Ok(id) => Ok(id.0),` (line 65) — `do_create` now returns a `ContractId`, and the guest receives the real hex id string. The `fetch`/`exercise` arms are unchanged.

- [ ] **Step 6: Update validation to resolve in-tx creates by id**

In `crates/altcanton-validation/src/consistency.rs` (`check_consistency` walks preorder today — keep that):
- Replace `created_local: HashSet<u32>` / `consumed_local: HashSet<u32>` with `created_in_tx: HashSet<String>` (contract ids created so far, in preorder) and `consumed_in_tx: HashSet<String>`. Keep `consumed_existing` folded into `consumed_in_tx` (one set now suffices — ids are global).
- On `Create(c)`: `if !created_in_tx.insert(c.contract_id.0.clone()) { return Err(reject("duplicate contract id ...")) }` (preserves the old duplicate-local-id guard).
- `check_target_active(target: &ContractId, store, created_in_tx, consumed_in_tx)`: if `consumed_in_tx` contains it → reject (consumed earlier this tx); else if `created_in_tx` contains it → OK (in-tx active — it was created at an earlier preorder position, which is exactly why it is already in the set); else `store.contract_info(target)` and match Active/Archived/Unknown as today.
- `mark_consumed` inserts `target.0` into `consumed_in_tx`.
- Delete the `ContractRef`/`LocalId` imports.
- **Rewrite this file's `mod tests`:** helper `create(local: u32)` → `create(n: u32)` producing `contract_id: ContractId(format!("c{n}"))`; `ex_consuming`/`fetch` take `ContractId`; every `ContractRef::Existing(ContractId("c1".into()))` → `ContractId("c1".into())`; every `ContractRef::Local(LocalId(k))` → the matching create's id `ContractId(format!("c{k}"))` (e.g. `accepts_create_then_exercise_within_transaction`: `create(0)` then `ex_consuming(ContractId("c0".into()))`; `rejects_exercise_before_local_create_in_preorder`: `ex_consuming(ContractId("c5".into()))` then `create(5)`). Add `seed: Seed::ZERO` to each `Transaction` literal (done in Task 5, but new/edited literals need it too).

In `crates/altcanton-validation/src/authorization.rs`:
- Replace `local_sigs: HashMap<u32, Vec<PartyId>>` and `index_local_signatories` (keyed by `c.local_id.0`) with `intx_sigs: HashMap<String, Vec<PartyId>>` keyed by `c.contract_id.0`. **Keep the recursive walk** — `index_local_signatories` descends into `Exercise.consequences`, so nested creates are indexed too (a later exercise may target a contract created inside an earlier exercise's tree); only the key changes from `local_id.0` to `contract_id.0`.
- `target_signatories(target: &ContractId, store, intx_sigs)`: if `intx_sigs` has `target.0`, return those; else `store.contract_info(target).map(|i| i.signatories)` (unchanged Cypher path).
- Delete the `ContractRef`/`LocalId` imports.
- **Rewrite this file's `mod tests`:** `Create { local_id: LocalId(k), .. }` → `Create { contract_id: ContractId(format!("c{k}")), .. }`; `ContractRef::Existing(ContractId("c1".into()))` → `ContractId("c1".into())`.

- [ ] **Step 7: Update commit to use `Create.contract_id` (storage stays blob)**

In `crates/altcanton-store/src/commit.rs`:
- Delete the `local_to_cid` map and the `format!("{offset}#{}", n.index)` minting (Step 2 block).
- `write_action` for `Create`: use `c.contract_id.0` as `$cid` (still writing `create_arguments:$args` blob for now).
- `resolve(target, ...)` helper: delete; targets are `ContractId` — use `cid.0.clone()` directly when wiring `TARGET`/`CONSUMES`.
- `Committed`: `pub contract_ids: Vec<ContractId>` = the preorder `Create.contract_id`s. Store the transaction `seed` on the `Transaction` node: add `seed:$seed` to the `CREATE (t:Transaction ...)` query, param `("seed", tx.seed.0.to_vec())` (a `Vec<u8>` → `BoltType::Bytes`).
- Remove the `ContractRef`/`LocalId` imports.

- [ ] **Step 8: Update ledger + remaining literals**

In `crates/altcanton-ledger/src/lib.rs`: `referenced_existing` iterates preorder; for `Exercise`/`Fetch`, push `target.clone()` (a `ContractId`) directly (no `ContractRef::Existing` match). Note: this now also collects ids of contracts created *within* the tx; that is harmless — `snapshot_for` returns `Unknown` for them and consistency handles in-tx creates itself. Optionally filter out ids that appear as a `Create.contract_id` in the same tx to avoid needless reads.

Update all remaining literals (`rg -n "ContractRef|LocalId|local_id" crates`): `crates/altcanton-ledger/tests/*.rs`, `crates/altcanton-store/tests/integration.rs`, `crates/altcanton-ledger/examples/demo.rs`, `crates/altcanton-testkit/src/lib.rs`, model/validation test helpers. Pattern:
- `Create { local_id: LocalId(0), .. }` → `Create { contract_id: ContractId("c0".into()), .. }` (any distinct string per create).
- `ContractRef::Existing(cid)` → `cid`; `ContractRef::Local(LocalId(n))` → the matching create's `ContractId` (use the same string you gave that create).

**`Committed.contract_ids` shape change — `Vec<(LocalId, ContractId)>` → `Vec<ContractId>`.** Update every consumer (`rg -n "\.contract_ids" crates`):
- `crates/altcanton-store/tests/integration.rs:69` `committed.contract_ids.len()` — unchanged.
- `integration.rs:70,86` `let (_local, cid) = &committed.contract_ids[0];` → `let cid = &committed.contract_ids[0];`.
- `integration.rs:109,152,188` `.contract_ids[0].1.clone()` → `.contract_ids[0].clone()`.
- `integration.rs:204` builds `HashMap<u32, String>` "by local" from `contract_ids.iter()` — there is no `LocalId` anymore. Rework that test to reference created contracts by their position in `contract_ids` (preorder-create order) instead of a local index, or by the `contract_id` the input transaction assigned. Inspect the test (`sed -n '180,215p' crates/altcanton-store/tests/integration.rs`) and rewrite the lookup to a `Vec<ContractId>` index.
- `crates/altcanton-ledger/tests/end_to_end.rs:16,37` `.contract_ids[0].1.clone()` → `.contract_ids[0].clone()`.

**`altcanton-testkit` — generator + fixture *logic*, not just literals.** `crates/altcanton-testkit/src/lib.rs` wires create-then-use via a `LocalId` counter; that machinery must move to **synthetic unique `ContractId` strings** (these transactions go only to `validate`/`check_consistency` with a `FakeStore`, never through the builder/commit, so they need *consistent unique* ids, not real hashes):
- `generators::create(local: u32, party)` → set `contract_id: ContractId(format!("g{local}"))` (drop `local_id`).
- `generators::build`: keep the `next: u32` allocation as the uniqueness source; every `ContractRef::Local(LocalId(l))` target → `ContractId(format!("g{l}"))`; the returned `Transaction` gets `seed: altcanton_model::Seed::ZERO`.
- `fixtures::create(local, sigs)` → `contract_id: ContractId(format!("c{local}"))`; `fixtures::consume(target: ContractRef, ..)` → `consume(target: ContractId, ..)`; each `ContractRef::Local(LocalId(0))` → `ContractId("c0".into())`, each `ContractRef::Existing(ContractId("c1"))` → `ContractId("c1".into())`; add `seed: Seed::ZERO` to every fixture `Transaction`.
- `mod props` inline test `create_only_tx_by_single_signatory_is_valid` literal: `local_id: LocalId(0)` → `contract_id: ContractId("g0".into())`, add `seed`.
- Drop `LocalId`/`ContractRef` from the `generators`, `fixtures`, and `props` imports. (These are the property + example-conformance tests behind §7 criterion 5 and the ledger-model example suite — they must stay green.)

- [ ] **Step 9: Build + test workspace**

Run: `cargo test --workspace 2>&1 | tail -30`
Expected: PASS. Store integration tests that previously asserted `contract_id == "1#0"` now assert against the id supplied in the input transaction (a test string) — update those assertions to the supplied value. Confirm `success_criteria.rs` create-then-archive still passes (it exercises the in-tx-by-id path).

- [ ] **Step 10: Commit**

```bash
git add -u
git commit -m "feat: content-addressed ids minted at record time; remove ContractRef/LocalId

Create carries its content-addressed contract_id; exercise/fetch target a
ContractId directly; validation resolves in-tx creates by id; commit writes
the given id and stores the tx seed. Storage still uses the create_arguments
JSON blob (native properties land next).

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 7: Store — write create fields as native Neo4j properties

**Files:**
- Modify: `crates/altcanton-store/src/commit.rs`
- Test: `crates/altcanton-store/tests/integration.rs`

**Interfaces:**
- Consumes: `FieldMap`, `Scalar`, `lower` (Tasks 1–3).
- Produces: a private `fn scalar_to_bolt(&Scalar) -> neo4rs::BoltType` and native-property writes on `Created` nodes; no `create_arguments` property is written.

**Why:** spec §3.2 — a `Created` node carries `amount: 100`, `meta.ref: "x"` as native, queryable properties.

- [ ] **Step 1: Write the failing integration test**

Add to `crates/altcanton-store/tests/integration.rs` (these run under `#[tokio::test]` against the testcontainer — mirror the existing harness in that file):

```rust
#[tokio::test]
async fn created_node_has_native_typed_properties() {
    let (_c, store) = start().await; // `start()` is the existing testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-native".into()), code_ref: CodeRef("m#Iou".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![],
            arguments: serde_json::json!({"amount": 100, "owner": "alice", "meta": {"ref": "r1"}}),
        })] };
    store.commit(&tx).await.unwrap();

    // amount comes back as a native integer; meta.ref as a native string; no blob.
    let mut rows = store.graph.execute(neo4rs::query(
        "MATCH (c:Created {contract_id:'cid-native'}) \
         RETURN c.amount AS amount, c.`meta.ref` AS meta_ref, c.create_arguments AS blob"
    )).await.unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<i64>("amount").unwrap(), 100);
    assert_eq!(row.get::<String>("meta_ref").unwrap(), "r1");
    assert!(row.get::<Option<String>>("blob").unwrap().is_none());
}

#[tokio::test]
async fn create_payload_field_colliding_with_reserved_name_is_rejected() {
    let (_c, store) = start().await; // testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-reserved".into()), code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![],
            arguments: serde_json::json!({"offset": 7}), // collides with the structural `offset`
        })] };
    assert!(store.commit(&tx).await.is_err());
}
```

- [ ] **Step 2: Run test, verify it fails**

Run: `cargo test -p altcanton-store created_node_has_native_typed_properties -- --nocapture 2>&1 | tail -25`
Expected: FAIL (blob still written; dotted props absent). Requires Docker.

- [ ] **Step 3: Implement native-property write**

In `crates/altcanton-store/src/commit.rs`, `write_action` `Create` branch: create the node with only its structural props, then `SET n += $props` with the lowered field map. Replace the `create_arguments:$args` write:

```rust
Action::Create(c) => {
    let cid = c.contract_id.0.clone();
    txn.run(tmp(query(
        "CREATE (n:Created {contract_id:$cid, template_name:$code, \
         offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
    ).param("cid", cid.clone()).param("code", c.code_ref.0.clone())))
    .await.map_err(|e| StoreError::Backend(e.to_string()))?;

    let fm = altcanton_model::fieldmap::lower(&c.arguments)
        .map_err(|e| StoreError::Backend(format!("payload lowering: {e:?}")))?;
    // Reserved-name guard: a top-level payload field named like a structural property
    // would be silently overwritten by `SET n += $props` (and mis-skipped on read). These
    // three are the only structural props on a committed Created node.
    for k in fm.0.keys() {
        if matches!(k.as_str(), "contract_id" | "template_name" | "offset") {
            return Err(StoreError::Backend(format!("payload field '{k}' collides with a reserved Created property")));
        }
    }
    if !fm.0.is_empty() {
        let mut props: std::collections::HashMap<String, neo4rs::BoltType> = std::collections::HashMap::new();
        for (k, v) in &fm.0 { props.insert(k.clone(), scalar_to_bolt(v)); }
        txn.run(query("MATCH (n:Created {contract_id:$cid}) SET n += $props")
            .param("cid", cid).param("props", props))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    }
    wire_parties(txn, offset, idx, "SIGNATORY", &c.signatories).await?;
    // ...unchanged observer/party wiring below...
```

Add the converter (private fn in `commit.rs`):

```rust
fn scalar_to_bolt(s: &altcanton_model::Scalar) -> neo4rs::BoltType {
    use altcanton_model::Scalar::*;
    match s {
        Int(i) => (*i).into(),
        Bool(b) => (*b).into(),
        Str(s) => s.clone().into(),
        List(items) => {
            // Neo4j arrays are homogeneous scalars; nested lists are not expected in payloads.
            let vals: Vec<neo4rs::BoltType> = items.iter().map(scalar_to_bolt).collect();
            vals.into()
        }
    }
}
```

Note: Neo4j array properties must be **homogeneous**. A typed guest's `Vec<T>` always serializes to a homogeneous JSON array, so this holds for real payloads; a hand-crafted heterogeneous array (e.g. `[1, "a"]`) would lower fine but fail at `SET n += $props`. That is an acceptable limitation (it cannot arise from a `#[derive(Serialize)]` struct) — do not add handling for it.

- [ ] **Step 4: Run test, verify pass**

Run: `cargo test -p altcanton-store created_node_has_native_typed_properties -- --nocapture 2>&1 | tail -25`
Expected: PASS.

- [ ] **Step 5: Run the store suite**

Run: `cargo test -p altcanton-store 2>&1 | tail -20`
Expected: PASS (existing tests that read `create_arguments` are updated in Task 8; if any store test reads the blob, move its assertion to Task 8 or update now).

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-store/src/commit.rs crates/altcanton-store/tests/integration.rs
git commit -m "feat(store): write create payload as native Neo4j properties (drop blob)

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 8: Store — reconstruct JSON from native properties (`resolve_contract`)

**Files:**
- Modify: `crates/altcanton-store/src/reads.rs`
- Test: `crates/altcanton-store/tests/integration.rs`

**Interfaces:**
- Consumes: `FieldMap`, `Scalar`, `to_json` (Task 2); `scalar` reconstruction from `BoltType`.
- Produces: a private `fn bolt_to_scalar(&neo4rs::BoltType) -> Option<Scalar>` and a `resolve_contract` that returns `arguments` rebuilt from native properties (byte-identical to what was committed).

**Why:** spec §3.2 round-trip — `fetch`/conformance read arguments back as the original JSON.

- [ ] **Step 1: Write the failing integration test**

Add to `crates/altcanton-store/tests/integration.rs`:

```rust
#[tokio::test]
async fn resolve_contract_reconstructs_original_json() {
    let (_c, store) = start().await; // testcontainer helper at integration.rs:4
    store.bootstrap().await.unwrap();
    let args = serde_json::json!({"amount": 100, "owner": "alice", "meta": {"ref": "r1"}, "tags": ["x","y"]});
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("cid-rt".into()), code_ref: CodeRef("m#Iou".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![], arguments: args.clone() })] };
    store.commit(&tx).await.unwrap();

    let row = store.resolve_contract(&ContractId("cid-rt".into())).await.unwrap().unwrap();
    assert_eq!(row.arguments, args); // byte-identical round-trip
    assert_eq!(row.code_ref, "m#Iou");
    assert!(row.active);
}
```

- [ ] **Step 2: Run test, verify it fails**

Run: `cargo test -p altcanton-store resolve_contract_reconstructs_original_json -- --nocapture 2>&1 | tail -25`
Expected: FAIL — `resolve_contract` still reads the (now absent) `create_arguments` blob and errors / returns wrong args.

- [ ] **Step 3: Implement reconstruction**

In `crates/altcanton-store/src/reads.rs`, rewrite `resolve_contract`'s Cypher and parsing to read all properties and rebuild the field map. Replace the `c.create_arguments AS args` return with `properties(c) AS props`, and reconstruct:

```rust
// query: MATCH (c:Created {contract_id:$cid}) OPTIONAL MATCH (c)-[:SIGNATORY]->(s) ...
//        RETURN c.template_name AS code_ref, properties(c) AS props,
//               NOT EXISTS { (c)<-[:CONSUMES]-() } AS active,
//               collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs
let props: std::collections::HashMap<String, neo4rs::BoltType> =
    row.get("props").map_err(|e| StoreError::Backend(e.to_string()))?;
let mut fm = std::collections::BTreeMap::new();
for (k, v) in props {
    // skip structural props that are not payload leaves
    if matches!(k.as_str(), "contract_id" | "template_name" | "offset") { continue; }
    if let Some(sc) = bolt_to_scalar(&v) { fm.insert(k, sc); }
}
let arguments = altcanton_model::fieldmap::to_json(&altcanton_model::FieldMap(fm));
```

Add the converter (private in `reads.rs`):

```rust
fn bolt_to_scalar(v: &neo4rs::BoltType) -> Option<altcanton_model::Scalar> {
    use neo4rs::BoltType as B;
    use altcanton_model::Scalar;
    match v {
        B::Integer(i) => Some(Scalar::Int(i.value)),
        B::Boolean(b) => Some(Scalar::Bool(b.value)),
        B::String(s) => Some(Scalar::Str(s.value.clone())),
        B::List(l) => {
            let items: Option<Vec<Scalar>> = l.value.iter().map(bolt_to_scalar).collect();
            items.map(Scalar::List)
        }
        _ => None, // Null / other -> not a payload leaf
    }
}
```

(Verify the exact `BoltBoolean`/`BoltList` field names against neo4rs 0.8 — `BoltInteger { value: i64 }`, `BoltString { value: String }` are confirmed; adjust `b.value`/`l.value` if the boolean/list inner field differs.)

- [ ] **Step 4: Run test, verify pass**

Run: `cargo test -p altcanton-store resolve_contract_reconstructs_original_json -- --nocapture 2>&1 | tail -25`
Expected: PASS.

- [ ] **Step 5: Run the store suite**

Run: `cargo test -p altcanton-store 2>&1 | tail -20`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-store/src/reads.rs crates/altcanton-store/tests/integration.rs
git commit -m "feat(store): reconstruct payload JSON from native properties in resolve_contract

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 9: Verify `Neo4jReader` round-trips native properties (test-only)

**Files:**
- Test: `crates/altcanton-execution/tests/` (a new testcontainer-backed test, mirroring `e2e.rs`'s store+reader wiring).

**Interfaces:** none changed.

**Why / confirmed fact:** `Neo4jReader::resolve` (`crates/altcanton-execution/src/neo4j.rs:18`) is a thin bridge that calls `self.store.resolve_contract(id)` and maps the `ContractRow` into a `ResolvedContract` — it does **no** payload parsing of its own. So Task 8's fix to `resolve_contract` already makes the reader reconstruct the original JSON. **No production code changes in this task** — it exists only to prove the interpreter's `fetch`/`exercise` path sees the original payload, since that is a distinct code path (sync `block_in_place` bridge) from Task 8's direct `resolve_contract` test.

- [ ] **Step 1: Write the test**

Add a testcontainer-backed test that: (1) commits a create with nested + array + integer args via `Neo4jStore::commit`; (2) builds a `Neo4jReader` over that store (see `e2e.rs` for the `Rc<Neo4jStore>` + `tokio::runtime::Handle` wiring); (3) calls `ContractReader::resolve(&cid)` and asserts `resolved.arguments` equals the original JSON and `resolved.code_ref`/`signatories`/`active` are correct.

- [ ] **Step 2: Run test, verify it passes**

Run: `cargo test -p altcanton-execution <test_name> -- --nocapture 2>&1 | tail -25`
Expected: **PASS immediately** (Task 8 already fixed the underlying `resolve_contract`). If it fails, the delegation assumption is wrong — re-read `neo4j.rs` and add the same `properties(c)` + `bolt_to_scalar` + `to_json` reconstruction there.

- [ ] **Step 3: Run execution suite + commit**

Run: `cargo test -p altcanton-execution 2>&1 | tail -20` — Expected: PASS.

```bash
git add crates/altcanton-execution/tests/
git commit -m "test(execution): Neo4jReader round-trips native-property payloads via resolve_contract

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 10: Store `Exercised` choice arguments as native properties

**Files:**
- Modify: `crates/altcanton-store/src/commit.rs`
- Test: `crates/altcanton-store/tests/integration.rs`

**Interfaces:**
- Consumes: `lower`, `scalar_to_bolt` (Task 7).
- Produces: `Exercised` nodes carry choice-argument leaves under an `arg.` prefix (resolves spec Open Point #3), distinct from structural props.

**Why:** spec §3.2 — the `Exercised` choice argument is also native, namespaced so it can't collide with `choice_name`/`offset`.

- [ ] **Step 1: Write the failing test**

Add to `crates/altcanton-store/tests/integration.rs` a test that commits an exercise with a structured `argument` (e.g. `json!({"to": "bob", "qty": 3})`) and asserts the `Exercised` node has `` c.`arg.to` == "bob" `` and `` c.`arg.qty` == 3 ``.

- [ ] **Step 2: Run test, verify it fails**

Run: `cargo test -p altcanton-store <test_name> -- --nocapture 2>&1 | tail -25` — Expected: FAIL (choice arg not stored as native props).

- [ ] **Step 3: Implement**

In `write_action` `Exercise` branch (`commit.rs:142-148`): **remove `choice_argument:$arg` from the `CREATE (n:Exercised {...})` query and drop the `.param("arg", serde_json::to_string(&ex.argument)...)`** — the choice argument is no longer stored as a blob. Then, after the node is created, lower `ex.argument`, prefix each leaf key with `arg.` (so it cannot collide with the structural `choice_name`/`offset`), and `SET n += $props` using the Task 7 `scalar_to_bolt` converter. Empty argument (`fm.0.is_empty()`) → no `SET`. Note the `arg.` prefix means the reserved-name guard from Task 7 is unnecessary here (no structural Exercised prop starts with `arg.`).

- [ ] **Step 4: Update the read side**

Wherever choice arguments are read back (if `resolve`/reader exposes them, or a future consumer), strip the `arg.` prefix and reconstruct with `to_json`. If nothing reads choice args yet in Plan A, add a focused unit assertion only; conformance (Plan B) will consume them.

- [ ] **Step 5: Run test, verify pass; run store suite**

Run: `cargo test -p altcanton-store 2>&1 | tail -20` — Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-store/src/commit.rs crates/altcanton-store/tests/integration.rs
git commit -m "feat(store): store Exercised choice arguments as native props under arg. prefix

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Task 11: Example-contract float audit + documentation

**Files:**
- Audit: `example-contracts/**` (counter, iou, probes)
- Modify: `docs/demo-cypher.md`, `docs/contract-language.md`, `docs/theory/ledger-model-foundations.md`, `CHANGELOG.md`

**Interfaces:** none (docs + audit).

**Why:** spec §6 (docs), §7 criterion 5 (no regression — a float payload would now be rejected), keep-current headers on the author docs.

- [ ] **Step 1: Audit example contracts for floats**

Run: `rg -n "f32|f64|[0-9]+\.[0-9]" example-contracts` and inspect each template/choice payload struct. Any decimal amount must become an `i64` (scaled integer) or a `String` (decimal-string). Counter (`n: i64`) and typical IOU (`amount: i64`) are already fine; fix any that aren't.

- [ ] **Step 2: If any contract changed, rebuild + re-run its probe**

Run: `just build-contracts` then the relevant demo/test. Expected: builds; no float payloads remain.

- [ ] **Step 3: Update `docs/demo-cypher.md`**

Replace any query reading `create_arguments` (the old blob) with native-property queries (e.g. `MATCH (c:Created) WHERE c.amount > 50 RETURN c`, dotted names in backticks). Note contract ids are now 64-char SHA-256 hex, not `offset#index`.

- [ ] **Step 4: Update `docs/contract-language.md`**

Document the payload number rule (no floats; integers or decimal-strings) and shape rule (records/lists/scalars/optionals; no dynamic-key maps; no dots in field names), and that ids are content-addressed. Keep the "keep current" header accurate.

- [ ] **Step 5: Update `docs/theory/ledger-model-foundations.md` + `CHANGELOG.md`**

In the theory doc's "How this maps to the code" / maintenance section, record that identity is now content-addressed + authenticated (§4) and native-typed storage replaced the JSON blob. Add a `CHANGELOG.md` entry summarizing Plan A.

- [ ] **Step 6: Full workspace test + commit**

Run: `cargo test --workspace 2>&1 | tail -20`
Expected: PASS.

```bash
git add example-contracts docs/demo-cypher.md docs/contract-language.md docs/theory/ledger-model-foundations.md CHANGELOG.md
git commit -m "docs+contracts: native-property queries, payload rules, content-addressed ids

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

## Self-Review

**Spec coverage:**
- §3.1 lowering + float/shape rules → Tasks 1, 11.
- §3.2 native storage + round-trip inversion → Tasks 2, 7, 8, 9, 10.
- §3.3 canonical form → Task 3.
- §4.1 derivation (create_index) → Task 4.
- §4.2 seed field + provenance → Task 5; seed stored → Task 6.
- §4.3 mint at record time + remove ContractRef/Local + re-key by id + offset reverts → Task 6.
- §6 crate impacts → Tasks 6–11; `altcanton-validation` `RejectionReason` untouched (verified: Task 6 changes only the in-tx resolution, not the enum).
- §7 criteria: (1) native round-trip → Tasks 7–9; (2) identity determinism/authentication → Task 4; (3) local-ref elimination → Task 6; (5) no regression → Task 6 Step 9 + Task 11. **Criterion 4 (conformance) is Plan B — intentionally not covered here.**

**Type consistency:** `record_create` returns `Result<ContractId, LoweringError>` (Task 6) and is called in Task 6 Step 5; `lower`/`canonical_bytes`/`to_json`/`derive_contract_id`/`Seed`/`Scalar`/`FieldMap` signatures are used identically across Tasks 1–10; `Committed.contract_ids: Vec<ContractId>` (Task 6) matches its consumers (Task 6 Step 8). `scalar_to_bolt` (Task 7) and `bolt_to_scalar` (Task 8) are inverse converters.

**Placeholder scan:** the only deferred specifics are the empty-non-defaultable-collection inversion edge (spec Open Point #4 — not exercised by the example contracts; noted, not silently dropped) and Task 9's conditional (whether `Neo4jReader` delegates to `resolve_contract`), which Step 1 resolves by inspection before coding.

**Open dependency:** Tasks 7–10 require Docker (testcontainer). If unavailable, they can be authored and their non-container unit portions run, but the integration assertions must be executed on a Docker host before the branch merges.
