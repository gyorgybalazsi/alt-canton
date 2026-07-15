# Layer 3 (3b) — Partial per-participant views (projection as stored state) — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each participant decodes each sequenced transaction, projects it to its hosted parties, validates that view under Layer-1 rules against its own per-participant Neo4j store, and applies-or-rejects in sequence order — turning "the ledger is the union of per-party projections" into running code.

**Architecture:** `altcanton-proto` gains a protobuf `Transaction` message + a model↔proto codec (the sequencer payload now carries a transaction). A new gRPC-free crate `altcanton-view` owns the per-participant store (a `ParticipantView` port + a Neo4j impl that materializes only the projected sub-DAG) and the project→validate→apply pipeline. `altcanton-participant` gains a subscribe loop that drains the stream into a local queue and drives `altcanton-view` serially. Validation reuses Layer-1's prefetch→`SnapshotStore` pattern; consistency gets an `Unknown`-tolerant variant and authorization a root-only gate.

**Tech Stack:** Rust 2024; `prost`/`tonic` 0.14 (+ `tonic-prost-build`, `protoc-bin-vendored` 3); `neo4rs` 0.8; `testcontainers`/`testcontainers-modules` (Neo4j); `serde_json`.

## Global Constraints

- Rust **edition 2024**, workspace **resolver 3**, **MSRV 1.93**. Do not lower.
- **PRs only; the pilot merges.** Work on branch `feature/layer3-3b-per-participant-views` (already checked out). Never commit to `main`.
- **Stage files explicitly** (`git add <path>`); never `git add -A`/`.`. **`Cargo.lock` is tracked** — stage it in every commit that touches a `Cargo.toml`.
- **`cargo fmt` is NOT enforced — do not reformat** existing or generated code.
- Commit trailer, EXACTLY: `Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>`.
- **Neo4j tests need Docker + `-- --test-threads=1`** (testcontainer contention), matching the Layer 1–2 store tests. Docker-free tasks (1, 2, the codec/config unit tests) run normally.
- New workspace deps go in `[workspace.dependencies]`; crates reference them `{ workspace = true }`.
- Confirmed design decisions (spec §12.1/§12.2): 3b subsumes consistency-driven conflict resolution (first-sequenced-wins per participant); authorization is local/best-effort (root-only gate here), global soundness deferred to 3d.
- Payload = protobuf `Transaction`; contract arguments encoded as the lowered **field-map** (validated to round-trip). `payload` bytes on the wire = a `prost`-encoded `altcanton.transaction.Transaction`.

**Spec:** `docs/superpowers/specs/2026-07-14-altcanton-layer3-3b-per-participant-views-design.md`. The proto schema + codec below were validated by a compiled spike before this plan was finalized.

---

### Task 1: `altcanton-proto` — `Transaction` message + model↔proto codec

**Files:**
- Modify: `crates/altcanton-proto/Cargo.toml` (add `altcanton-model` dep)
- Create: `crates/altcanton-proto/proto/transaction.proto`
- Modify: `crates/altcanton-proto/build.rs` (compile the new proto too)
- Create: `crates/altcanton-proto/src/codec.rs`
- Modify: `crates/altcanton-proto/src/lib.rs` (add `transaction` module + `codec` + re-exports)
- Test: `crates/altcanton-proto/tests/codec_round_trip.rs`

**Interfaces:**
- Produces: module `altcanton_proto::transaction` (prost types `Transaction`, `Action`, `Create`, `Exercise`, `Fetch`, `FieldEntry`, `Value`, `ValueList`); `altcanton_proto::codec::{encode_bytes, decode_bytes}`:
  - `pub fn encode_bytes(t: &altcanton_model::transaction::Transaction) -> Result<Vec<u8>, altcanton_model::fieldmap::LoweringError>`
  - `pub fn decode_bytes(b: &[u8]) -> Result<altcanton_model::transaction::Transaction, prost::DecodeError>`

- [ ] **Step 1: Write the failing round-trip test**

Create `crates/altcanton-proto/tests/codec_round_trip.rs`:

```rust
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_proto::codec::{decode_bytes, encode_bytes};
use serde_json::json;

#[test]
fn round_trip_nested_args_and_consequences() {
    let t = Transaction {
        seed: Seed([7u8; 32]),
        submitters: vec![PartyId("alice".into())],
        roots: vec![
            Action::Create(Create {
                contract_id: ContractId("c0".into()),
                code_ref: CodeRef("m#T".into()),
                signatories: vec![PartyId("alice".into())],
                observers: vec![PartyId("bob".into())],
                arguments: json!({"amount": 10, "nested": {"flag": true, "tags": ["a","b"]}}),
            }),
            Action::Exercise(Exercise {
                target: ContractId("c0".into()),
                choice: "Transfer".into(),
                actors: vec![PartyId("alice".into())],
                choice_observers: vec![],
                argument: json!({"to": "bob"}),
                consuming: true,
                consequences: vec![Action::Fetch(Fetch {
                    target: ContractId("c1".into()),
                    actors: vec![PartyId("bob".into())],
                })],
            }),
        ],
    };
    let bytes = encode_bytes(&t).unwrap();
    assert_eq!(t, decode_bytes(&bytes).unwrap());
}

#[test]
fn empty_args_round_trip() {
    let t = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())],
            observers: vec![],
            arguments: json!({}),
        })],
    };
    assert_eq!(t, decode_bytes(&encode_bytes(&t).unwrap()).unwrap());
}
```

- [ ] **Step 2: Add the `altcanton-model` dependency**

Edit `crates/altcanton-proto/Cargo.toml`, adding under `[dependencies]` (leave the rest untouched):

```toml
altcanton-model = { path = "../altcanton-model" }
```

- [ ] **Step 3: Write the proto**

Create `crates/altcanton-proto/proto/transaction.proto`:

```proto
syntax = "proto3";
package altcanton.transaction;

message Transaction {
  bytes seed = 1;                 // 32 bytes
  repeated string submitters = 2;
  repeated Action roots = 3;
}
message Action {
  oneof kind {
    Create create = 1;
    Exercise exercise = 2;
    Fetch fetch = 3;
  }
}
message Create {
  string contract_id = 1;
  string code_ref = 2;
  repeated string signatories = 3;
  repeated string observers = 4;
  repeated FieldEntry arguments = 5;   // lowered field-map (dotted keys)
}
message Exercise {
  string target = 1;
  string choice = 2;
  repeated string actors = 3;
  repeated string choice_observers = 4;
  repeated FieldEntry argument = 5;
  bool consuming = 6;
  repeated Action consequences = 7;
}
message Fetch {
  string target = 1;
  repeated string actors = 2;
}
message FieldEntry { string key = 1; Value value = 2; }   // key = dotted path
message Value {
  oneof v {
    int64 int = 1;
    bool bool = 2;
    string str = 3;
    ValueList list = 4;
  }
}
message ValueList { repeated Value items = 1; }
```

- [ ] **Step 4: Compile the new proto in `build.rs`**

Edit `crates/altcanton-proto/build.rs` — add `transaction.proto` to the compile list (keep the `PROTOC` line):

```rust
    tonic_prost_build::configure()
        .compile_protos(&["proto/sequencer.proto", "proto/transaction.proto"], &["proto"])?;
```

- [ ] **Step 5: Write the codec** (validated verbatim by the pre-plan spike)

Create `crates/altcanton-proto/src/codec.rs`:

```rust
//! Model <-> proto conversion for the wire `Transaction`. Contract arguments are
//! carried as the lowered field-map (dotted keys), which round-trips through
//! `altcanton_model::fieldmap::{lower, to_json}`.

use crate::transaction as tx;
use altcanton_model::fieldmap::{self, FieldMap, LoweringError, Scalar};
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};

fn ps(v: &[PartyId]) -> Vec<String> { v.iter().map(|p| p.0.clone()).collect() }
fn sp(v: &[String]) -> Vec<PartyId> { v.iter().map(|s| PartyId(s.clone())).collect() }

fn scalar_to_proto(s: &Scalar) -> tx::Value {
    let v = match s {
        Scalar::Int(i) => tx::value::V::Int(*i),
        Scalar::Bool(b) => tx::value::V::Bool(*b),
        Scalar::Str(s) => tx::value::V::Str(s.clone()),
        Scalar::List(items) => {
            tx::value::V::List(tx::ValueList { items: items.iter().map(scalar_to_proto).collect() })
        }
    };
    tx::Value { v: Some(v) }
}

fn proto_to_scalar(v: &tx::Value) -> Scalar {
    match v.v.as_ref().expect("value set") {
        tx::value::V::Int(i) => Scalar::Int(*i),
        tx::value::V::Bool(b) => Scalar::Bool(*b),
        tx::value::V::Str(s) => Scalar::Str(s.clone()),
        tx::value::V::List(l) => Scalar::List(l.items.iter().map(proto_to_scalar).collect()),
    }
}

fn args_to_proto(v: &serde_json::Value) -> Result<Vec<tx::FieldEntry>, LoweringError> {
    let fm = fieldmap::lower(v)?;
    Ok(fm.0.iter()
        .map(|(k, s)| tx::FieldEntry { key: k.clone(), value: Some(scalar_to_proto(s)) })
        .collect())
}

fn proto_to_args(entries: &[tx::FieldEntry]) -> serde_json::Value {
    let mut m = std::collections::BTreeMap::new();
    for e in entries {
        m.insert(e.key.clone(), proto_to_scalar(e.value.as_ref().expect("value set")));
    }
    fieldmap::to_json(&FieldMap(m))
}

fn action_to_proto(a: &Action) -> Result<tx::Action, LoweringError> {
    let kind = match a {
        Action::Create(c) => tx::action::Kind::Create(tx::Create {
            contract_id: c.contract_id.0.clone(),
            code_ref: c.code_ref.0.clone(),
            signatories: ps(&c.signatories),
            observers: ps(&c.observers),
            arguments: args_to_proto(&c.arguments)?,
        }),
        Action::Exercise(e) => tx::action::Kind::Exercise(tx::Exercise {
            target: e.target.0.clone(),
            choice: e.choice.clone(),
            actors: ps(&e.actors),
            choice_observers: ps(&e.choice_observers),
            argument: args_to_proto(&e.argument)?,
            consuming: e.consuming,
            consequences: e.consequences.iter().map(action_to_proto).collect::<Result<_, _>>()?,
        }),
        Action::Fetch(f) => tx::action::Kind::Fetch(tx::Fetch {
            target: f.target.0.clone(),
            actors: ps(&f.actors),
        }),
    };
    Ok(tx::Action { kind: Some(kind) })
}

fn proto_to_action(a: &tx::Action) -> Action {
    match a.kind.as_ref().expect("kind set") {
        tx::action::Kind::Create(c) => Action::Create(Create {
            contract_id: ContractId(c.contract_id.clone()),
            code_ref: CodeRef(c.code_ref.clone()),
            signatories: sp(&c.signatories),
            observers: sp(&c.observers),
            arguments: proto_to_args(&c.arguments),
        }),
        tx::action::Kind::Exercise(e) => Action::Exercise(Exercise {
            target: ContractId(e.target.clone()),
            choice: e.choice.clone(),
            actors: sp(&e.actors),
            choice_observers: sp(&e.choice_observers),
            argument: proto_to_args(&e.argument),
            consuming: e.consuming,
            consequences: e.consequences.iter().map(proto_to_action).collect(),
        }),
        tx::action::Kind::Fetch(f) => Action::Fetch(Fetch {
            target: ContractId(f.target.clone()),
            actors: sp(&f.actors),
        }),
    }
}

pub fn encode(t: &Transaction) -> Result<tx::Transaction, LoweringError> {
    Ok(tx::Transaction {
        seed: t.seed.0.to_vec(),
        submitters: ps(&t.submitters),
        roots: t.roots.iter().map(action_to_proto).collect::<Result<_, _>>()?,
    })
}

pub fn decode(p: &tx::Transaction) -> Transaction {
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&p.seed);
    Transaction { seed: Seed(seed), submitters: sp(&p.submitters), roots: p.roots.iter().map(proto_to_action).collect() }
}

pub fn encode_bytes(t: &Transaction) -> Result<Vec<u8>, LoweringError> {
    use prost::Message;
    Ok(encode(t)?.encode_to_vec())
}
pub fn decode_bytes(b: &[u8]) -> Result<Transaction, prost::DecodeError> {
    use prost::Message;
    Ok(decode(&tx::Transaction::decode(b)?))
}
```

- [ ] **Step 6: Wire the modules in `lib.rs`**

Edit `crates/altcanton-proto/src/lib.rs` to add the transaction module + codec (keep the existing `sequencer` module and re-exports):

```rust
pub mod transaction {
    tonic::include_proto!("altcanton.transaction");
}
pub mod codec;
```

- [ ] **Step 7: Run the tests**

Run: `cargo test -p altcanton-proto`
Expected: PASS (2 codec round-trip tests + the existing `generated_types` test). If the `transaction.proto` codegen file name differs, note that `tonic::include_proto!("altcanton.transaction")` matches the proto `package`.

- [ ] **Step 8: Commit**

```bash
git add Cargo.lock crates/altcanton-proto/Cargo.toml crates/altcanton-proto/build.rs crates/altcanton-proto/proto/transaction.proto crates/altcanton-proto/src/codec.rs crates/altcanton-proto/src/lib.rs crates/altcanton-proto/tests/codec_round_trip.rs
git commit -m "feat(proto): add Transaction wire message + model<->proto codec"
```

---

### Task 2: `altcanton-validation` — `Unknown`-tolerant consistency + root authorization

**Files:**
- Modify: `crates/altcanton-validation/Cargo.toml` (add `altcanton-testkit` dev-dep for the test)
- Modify: `crates/altcanton-validation/src/consistency.rs` (factor an `Unknown`-tolerant variant)
- Create: `crates/altcanton-validation/src/partial.rs` (root-only authorization for partial views)
- Modify: `crates/altcanton-validation/src/lib.rs` (export the two new fns)
- Test: `crates/altcanton-validation/tests/partial_view.rs`

**Interfaces:**
- Consumes: `Transaction`, `LedgerStore`, `Rejection` (existing).
- Produces:
  - `pub fn check_consistency_tolerant(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection>` — like `check_consistency` but a target with `ContractStatus::Unknown` is **tolerated** (Ok), not rejected. `Active` still Ok, `Archived` still rejected.
  - `pub fn check_root_authorization(tx: &Transaction) -> Result<(), Rejection>` — each root action's direct required authorizers ⊆ `tx.submitters` (Create → signatories; Exercise/Fetch → actors). Store-free; does not descend (avoids false-rejecting nested pruned actions).

- [ ] **Step 1: Write the failing tests**

Create `crates/altcanton-validation/tests/partial_view.rs`:

```rust
use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_testkit::FakeStore;
use altcanton_validation::{check_consistency_tolerant, check_root_authorization};

fn create(cid: &str, sig: &str, submitter: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(submitter.into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId(sig.into())],
            observers: vec![],
            arguments: serde_json::json!({}),
        })],
    }
}

fn exercise_on(cid: &str, actor: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(actor.into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId(cid.into()),
            choice: "Archive".into(),
            actors: vec![PartyId(actor.into())],
            choice_observers: vec![],
            argument: serde_json::json!({}),
            consuming: true,
            consequences: vec![],
        })],
    }
}

#[test]
fn tolerant_consistency_allows_unknown_target() {
    // Exercise on a contract the store does not know -> Unknown -> tolerated.
    let store = FakeStore::new();
    assert!(check_consistency_tolerant(&exercise_on("absent", "alice"), &store).is_ok());
}

#[test]
fn tolerant_consistency_still_rejects_archived_target() {
    let mut store = FakeStore::new();
    store.insert_active("c0", &["alice"], &[]);
    store.archive("c0");
    assert!(check_consistency_tolerant(&exercise_on("c0", "alice"), &store).is_err());
}

#[test]
fn tolerant_consistency_allows_active_target() {
    let mut store = FakeStore::new();
    store.insert_active("c0", &["alice"], &[]);
    assert!(check_consistency_tolerant(&exercise_on("c0", "alice"), &store).is_ok());
}

#[test]
fn root_authorization_rejects_signatory_not_submitter() {
    // create with signatory alice, submitted by bob -> unauthorized.
    assert!(check_root_authorization(&create("c0", "alice", "bob")).is_err());
}

#[test]
fn root_authorization_accepts_signatory_submitter() {
    assert!(check_root_authorization(&create("c0", "alice", "alice")).is_ok());
}
```

- [ ] **Step 1b: Add the `altcanton-testkit` dev-dependency**

The test uses `altcanton_testkit::FakeStore`. Add to `crates/altcanton-validation/Cargo.toml` under `[dev-dependencies]` (a dev-dep cycle validation→testkit→validation, which Cargo permits — dev-deps don't participate in the build-graph cycle check):

```toml
altcanton-testkit = { path = "../altcanton-testkit" }
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p altcanton-validation --test partial_view`
Expected: FAIL to compile — `check_consistency_tolerant`/`check_root_authorization` do not exist (the `altcanton_testkit` import now resolves).

- [ ] **Step 3: Factor the tolerant consistency check**

In `crates/altcanton-validation/src/consistency.rs`, the private target-active check currently rejects `Unknown`. Refactor so both the strict and tolerant checks share code via a `tolerate_unknown` flag. Concretely: rename the existing internal traversal so it threads a `tolerate_unknown: bool`, change the target-active arm to:

```rust
    match info.status {
        ContractStatus::Active => Ok(()),
        ContractStatus::Archived => Err(reject(format!("contract {} is archived", target.0))),
        ContractStatus::Unknown => {
            if tolerate_unknown { Ok(()) } else { Err(reject(format!("contract {} does not exist", target.0))) }
        }
    }
```

and expose:

```rust
pub fn check_consistency(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection> {
    check_consistency_inner(tx, store, false)
}
pub fn check_consistency_tolerant(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection> {
    check_consistency_inner(tx, store, true)
}
```

where `check_consistency_inner` is the existing body parameterized by `tolerate_unknown`. **Do not change any other consistency behavior** — the strict `check_consistency` (used by Layer 1) must be byte-for-byte equivalent to today.

- [ ] **Step 4: Write the root-authorization helper**

Create `crates/altcanton-validation/src/partial.rs`:

```rust
//! Partial-view helpers for Layer 3 (3b). A participant validates only what it
//! can definitively judge: consistency over contracts it holds (see
//! `check_consistency_tolerant`), and authorization at the ROOT level only.
//! Authority for nested actions accrues down the ancestor chain, which a
//! partial view may not witness, so nested authorization is deferred to 3d.

use crate::error::{Rejection, RejectionReason};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::PartyId;
use std::collections::HashSet;

/// Each root action's direct required authorizers must be a subset of the
/// transaction's submitters (Create -> signatories; Exercise/Fetch -> actors).
pub fn check_root_authorization(tx: &Transaction) -> Result<(), Rejection> {
    let submitters: HashSet<&PartyId> = tx.submitters.iter().collect();
    for root in &tx.roots {
        let (needed, what): (&[PartyId], &str) = match root {
            Action::Create(c) => (&c.signatories, "signatory"),
            Action::Exercise(e) => (&e.actors, "actor"),
            Action::Fetch(f) => (&f.actors, "actor"),
        };
        for p in needed {
            if !submitters.contains(p) {
                return Err(Rejection {
                    reason: RejectionReason::Unauthorized(format!(
                        "root {} {} not authorized by submitters",
                        what, p.0
                    )),
                });
            }
        }
    }
    Ok(())
}
```

- [ ] **Step 5: Export the new functions**

In `crates/altcanton-validation/src/lib.rs` add:

```rust
pub mod partial;
pub use consistency::{check_consistency, check_consistency_tolerant};
pub use partial::check_root_authorization;
```

(Keep existing exports. `check_consistency` is NOT currently re-exported at the crate root — `validate()` calls it by path — so this `pub use` is purely additive; ensure a single export path for it.)

- [ ] **Step 6: Run the tests**

Run: `cargo test -p altcanton-validation` (add `--test partial_view` first to focus, then the whole crate)
Expected: PASS — the 5 new tests plus all pre-existing validation tests (the strict path is unchanged).

- [ ] **Step 7: Commit**

```bash
git add Cargo.lock crates/altcanton-validation/Cargo.toml crates/altcanton-validation/src/consistency.rs crates/altcanton-validation/src/partial.rs crates/altcanton-validation/src/lib.rs crates/altcanton-validation/tests/partial_view.rs
git commit -m "feat(validation): Unknown-tolerant consistency + root-only authorization for partial views"
```

---

### Task 3: `altcanton-view` — crate skeleton, `ParticipantView` port, Neo4j store (connect/bootstrap/snapshot/watermark)

**Files:**
- Create: `crates/altcanton-view/Cargo.toml`
- Create: `crates/altcanton-view/src/lib.rs` (placeholder, then port + re-exports)
- Create: `crates/altcanton-view/src/store.rs` (Neo4j-per-participant store)
- Test: `crates/altcanton-view/tests/store_smoke.rs`

**Interfaces:**
- Consumes: `altcanton_store::{Neo4jStore, SnapshotStore}` (reuse `connect`/`bootstrap`/`snapshot_for`), `altcanton_model::ContractId`, `altcanton_validation::StoreError`.
- Produces:
  - `pub struct ParticipantStore { pub inner: Neo4jStore }` with:
    - `pub async fn connect(uri: &str, user: &str, pass: &str) -> Result<Self, StoreError>`
    - `pub async fn bootstrap(&self) -> Result<(), StoreError>` (runs Layer-1 `CONSTRAINTS` + creates the `applied_seq` counter at 0 if absent)
    - `pub async fn snapshot_for(&self, ids: &[ContractId]) -> Result<SnapshotStore, StoreError>`
    - `pub async fn applied_seq(&self) -> Result<i64, StoreError>` (reads the watermark; -1 if none applied)

- [ ] **Step 1: Create the crate manifest + placeholder lib**

Create `crates/altcanton-view/Cargo.toml`:

```toml
[package]
name = "altcanton-view"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-model = { path = "../altcanton-model" }
altcanton-validation = { path = "../altcanton-validation" }
altcanton-store = { path = "../altcanton-store" }
neo4rs = { workspace = true }
serde_json = { workspace = true }

[dev-dependencies]
tokio = { workspace = true }
testcontainers = { workspace = true }
testcontainers-modules = { workspace = true }
```

Also create a placeholder `crates/altcanton-view/src/lib.rs` (replaced in Step 5):

```rust
//! placeholder — filled in Step 5
```

- [ ] **Step 2: Write the failing store smoke test**

Create `crates/altcanton-view/tests/store_smoke.rs`:

```rust
use altcanton_view::ParticipantStore;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect(&uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

#[tokio::test]
async fn fresh_store_has_no_applied_watermark() {
    let (_c, store) = start().await;
    assert_eq!(store.applied_seq().await.unwrap(), -1);
}
```

- [ ] **Step 3: Run to verify it fails**

Run: `cargo test -p altcanton-view --test store_smoke -- --test-threads=1`
Expected: FAIL to compile — `ParticipantStore` does not exist.

- [ ] **Step 4: Implement the store**

Create `crates/altcanton-view/src/store.rs`:

```rust
//! Per-participant Neo4j store. Reuses altcanton-store's connection, schema, and
//! snapshot reads; adds an `applied_seq` watermark (last sequence applied). There
//! is NO shared graph across participants — each ParticipantStore is its own DB.

use altcanton_model::ContractId;
use altcanton_store::{Neo4jStore, SnapshotStore};
use altcanton_validation::StoreError;
use neo4rs::query;

pub struct ParticipantStore {
    pub inner: Neo4jStore,
}

impl ParticipantStore {
    pub async fn connect(uri: &str, user: &str, pass: &str) -> Result<Self, StoreError> {
        Ok(Self { inner: Neo4jStore::connect(uri, user, pass).await? })
    }

    pub async fn bootstrap(&self) -> Result<(), StoreError> {
        self.inner.bootstrap().await?;
        self.inner
            .graph
            .run(query("MERGE (c:Counter {name:'applied_seq'}) ON CREATE SET c.value = -1"))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn snapshot_for(&self, ids: &[ContractId]) -> Result<SnapshotStore, StoreError> {
        self.inner.snapshot_for(ids).await
    }

    pub async fn applied_seq(&self) -> Result<i64, StoreError> {
        let mut rows = self
            .inner
            .graph
            .execute(query("MERGE (c:Counter {name:'applied_seq'}) ON CREATE SET c.value = -1 RETURN c.value AS v"))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        let row = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))?;
        match row {
            Some(r) => r.get::<i64>("v").map_err(|e| StoreError::Backend(e.to_string())),
            None => Ok(-1),
        }
    }
}
```

- [ ] **Step 5: Write `lib.rs`**

Replace the placeholder `crates/altcanton-view/src/lib.rs`:

```rust
//! Per-participant projection views (Layer 3, 3b): each participant stores only
//! its parties' projection of the ledger as a graph-native sub-DAG, validated
//! under Layer-1 rules against its own store.

pub mod store;

pub use store::ParticipantStore;
```

- [ ] **Step 6: Run the smoke test**

Run: `cargo test -p altcanton-view --test store_smoke -- --test-threads=1`
Expected: PASS (1 test). Requires Docker.

- [ ] **Step 7: Commit**

```bash
git add Cargo.lock crates/altcanton-view/Cargo.toml crates/altcanton-view/src/lib.rs crates/altcanton-view/src/store.rs crates/altcanton-view/tests/store_smoke.rs
git commit -m "feat(view): altcanton-view crate — per-participant Neo4j store + applied_seq watermark"
```

---

### Task 4: `altcanton-view` — project → validate → apply pipeline

**Files:**
- Create: `crates/altcanton-view/src/pipeline.rs` (referenced-existing, projection union, apply-writer, the `apply_sequenced` entry point)
- Modify: `crates/altcanton-view/src/lib.rs` (export pipeline items)
- Test: `crates/altcanton-view/tests/pipeline.rs`

**Interfaces:**
- Consumes: `ParticipantStore` (Task 3); `altcanton_validation::{projection::projection_for, check_consistency_tolerant, check_root_authorization}`; `altcanton_model::transaction::{Transaction, Action}`; `altcanton_model::{ContractId, PartyId}`.
- Produces:
  - `pub enum ApplyOutcome { Applied, Skipped, Rejected(String) }`
  - `pub async fn apply_sequenced(store: &ParticipantStore, seq: u64, tx: &Transaction, parties: &[PartyId]) -> Result<ApplyOutcome, StoreError>` — the full per-transaction pipeline: skip if `seq <= applied_seq`; compute referenced-existing → snapshot → validate (tolerant consistency + root authz) → on reject return `Rejected` (store nothing, but advance watermark); on valid, materialize the witnessed sub-DAG and advance the watermark. Returns `Skipped` if the projection is empty.

**Design notes (bind the implementer):**
- **Validation input is the FULL decoded tx against P's snapshot** — `check_consistency_tolerant` naturally restricts enforcement to contracts P holds (`Unknown` tolerated); `check_root_authorization` is store-free. This sidesteps constructing a pruned sub-transaction.
- **Storage is the projected sub-DAG.** Witnessed preorder indices = union over `parties` of `projection_for(party, tx, &snapshot)`. Materialize only those nodes; wire `CONSEQUENCE`/`ACTION` edges only between witnessed nodes; wire `TARGET`/`CONSUMES` only when P **holds** the target (else omit the edge — a divulged target).
- **Sole writer, serial:** no `_lock` needed (spec §6). Everything for one transaction runs in one Neo4j `Txn`, then the watermark is set, then commit.
- The reused `commit.rs` primitives are private and reject absent targets, so this task writes its own small projection-writer using the schema/Cypher below (adapted from `commit.rs`).

- [ ] **Step 1: Write the failing pipeline tests**

Create `crates/altcanton-view/tests/pipeline.rs`:

```rust
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_view::{apply_sequenced, ApplyOutcome, ParticipantStore};
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect(&uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

async fn count_rel(store: &ParticipantStore, rel: &str) -> i64 {
    let mut r = store.inner.graph
        .execute(neo4rs::query(&format!("MATCH ()-[x:{rel}]->() RETURN count(x) AS c")))
        .await.unwrap();
    r.next().await.unwrap().unwrap().get::<i64>("c").unwrap()
}

fn create_tx(cid: &str, sig: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(sig.into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId(sig.into())],
            observers: vec![],
            arguments: serde_json::json!({"v": 1}),
        })],
    }
}

fn archive_tx(cid: &str, sig: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId(sig.into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId(cid.into()),
            choice: "Archive".into(),
            actors: vec![PartyId(sig.into())],
            choice_observers: vec![],
            argument: serde_json::json!({}),
            consuming: true,
            consequences: vec![],
        })],
    }
}

#[tokio::test]
async fn creates_then_archives_in_sequence() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    // seq 0: create c0 (alice signs) -> stored active
    assert!(matches!(apply_sequenced(&store, 0, &create_tx("c0", "alice"), &alice).await.unwrap(), ApplyOutcome::Applied));
    // seq 1: archive c0 -> applied, c0 now archived
    assert!(matches!(apply_sequenced(&store, 1, &archive_tx("c0", "alice"), &alice).await.unwrap(), ApplyOutcome::Applied));
    // seq 2: archive c0 again -> rejected (already archived): first-sequenced-wins
    assert!(matches!(apply_sequenced(&store, 2, &archive_tx("c0", "alice"), &alice).await.unwrap(), ApplyOutcome::Rejected(_)));
    assert_eq!(store.applied_seq().await.unwrap(), 2);
}

#[tokio::test]
async fn non_stakeholder_stores_nothing() {
    let (_c, store) = start().await;
    let bob = [PartyId("bob".into())];
    // alice's contract; bob hosts only bob -> witnesses nothing -> Skipped
    assert!(matches!(apply_sequenced(&store, 0, &create_tx("c0", "alice"), &bob).await.unwrap(), ApplyOutcome::Skipped));
}

#[tokio::test]
async fn root_unauthorized_is_rejected() {
    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    // create signed by alice but submitted by bob; alice witnesses (signatory) -> root authz reject
    let mut tx = create_tx("c0", "alice");
    tx.submitters = vec![PartyId("bob".into())];
    assert!(matches!(apply_sequenced(&store, 0, &tx, &alice).await.unwrap(), ApplyOutcome::Rejected(_)));
}

#[tokio::test]
async fn divulged_targets_stored_without_edges() {
    // carol is a choice-observer of a root exercise (so she witnesses it), whose
    // consequence fetches a contract carol is NOT a stakeholder of. carol holds
    // neither target -> both are Unknown in her snapshot -> tolerated + applied,
    // and the witnessed event nodes are stored WITHOUT TARGET/CONSUMES edges.
    let (_c, store) = start().await;
    let carol = [PartyId("carol".into())];
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("dan".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("A".into()),          // carol does not hold A
            choice: "Look".into(),
            actors: vec![PartyId("dan".into())],
            choice_observers: vec![PartyId("carol".into())], // carol witnesses this exercise
            argument: serde_json::json!({}),
            consuming: false,
            consequences: vec![Action::Fetch(Fetch {
                target: ContractId("c0".into()),      // carol does not hold c0 (witnessed via divulgence)
                actors: vec![PartyId("dan".into())],
            })],
        })],
    };
    assert!(matches!(apply_sequenced(&store, 0, &tx, &carol).await.unwrap(), ApplyOutcome::Applied));
    // Both witnessed events stored, but no target/consumes edges (divulged, unheld).
    let mut n = store.inner.graph
        .execute(neo4rs::query("MATCH (x) WHERE x:Exercised OR x:Fetched RETURN count(x) AS c"))
        .await.unwrap();
    assert_eq!(n.next().await.unwrap().unwrap().get::<i64>("c").unwrap(), 2);
    assert_eq!(count_rel(&store, "TARGET").await, 0);
    assert_eq!(count_rel(&store, "CONSUMES").await, 0);
}
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p altcanton-view --test pipeline -- --test-threads=1`
Expected: FAIL to compile — `apply_sequenced`/`ApplyOutcome` do not exist.

- [ ] **Step 3: Implement the pipeline**

Create `crates/altcanton-view/src/pipeline.rs`:

```rust
//! The per-sequenced-transaction pipeline: referenced-existing -> snapshot ->
//! project -> validate (tolerant consistency + root authz) -> apply-or-reject,
//! materializing only the witnessed sub-DAG into P's own store.

use crate::store::ParticipantStore;
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, PartyId};
use altcanton_validation::projection::projection_for;
use altcanton_validation::{check_consistency_tolerant, check_root_authorization, ContractStatus, LedgerStore, StoreError};
use neo4rs::query;
use std::collections::BTreeSet;

pub enum ApplyOutcome {
    Applied,
    Skipped,
    Rejected(String),
}

/// Structural (store-free) set of contract ids the tx references but does not
/// create in-tx — the ids to prefetch. Mirrors altcanton-ledger::referenced_existing.
fn referenced_existing(tx: &Transaction) -> Vec<ContractId> {
    let created: BTreeSet<String> = tx.preorder().iter().filter_map(|(_, a)| match a {
        Action::Create(c) => Some(c.contract_id.0.clone()),
        _ => None,
    }).collect();
    let mut ids = Vec::new();
    for (_i, a) in tx.preorder() {
        let target = match a {
            Action::Exercise(ex) => Some(&ex.target),
            Action::Fetch(f) => Some(&f.target),
            Action::Create(_) => None,
        };
        if let Some(cid) = target {
            if !created.contains(&cid.0) {
                ids.push(cid.clone());
            }
        }
    }
    ids
}

pub async fn apply_sequenced(
    store: &ParticipantStore,
    seq: u64,
    tx: &Transaction,
    parties: &[PartyId],
) -> Result<ApplyOutcome, StoreError> {
    // Idempotency / ordering (watermark).
    if (seq as i64) <= store.applied_seq().await? {
        return Ok(ApplyOutcome::Skipped);
    }

    // Prefetch snapshot of externally-referenced contracts.
    let snapshot = store.snapshot_for(&referenced_existing(tx)).await?;

    // Project: union of witnessed preorder indices over hosted parties.
    let mut witnessed: BTreeSet<usize> = BTreeSet::new();
    for p in parties {
        for idx in projection_for(p, tx, &snapshot)? {
            witnessed.insert(idx);
        }
    }
    if witnessed.is_empty() {
        set_applied(store, seq).await?; // record progress even for no-op
        return Ok(ApplyOutcome::Skipped);
    }

    // Validate against the partial snapshot (tolerant consistency + root authz).
    if let Err(r) = check_root_authorization(tx) {
        set_applied(store, seq).await?;
        return Ok(ApplyOutcome::Rejected(format!("{}", r)));
    }
    if let Err(r) = check_consistency_tolerant(tx, &snapshot) {
        set_applied(store, seq).await?;
        return Ok(ApplyOutcome::Rejected(format!("{}", r)));
    }

    // Apply: materialize the witnessed sub-DAG.
    write_projection(store, seq, tx, &witnessed, &snapshot).await?;
    Ok(ApplyOutcome::Applied)
}

async fn set_applied(store: &ParticipantStore, seq: u64) -> Result<(), StoreError> {
    store
        .inner
        .graph
        .run(query("MERGE (c:Counter {name:'applied_seq'}) SET c.value = $v").param("v", seq as i64))
        .await
        .map_err(|e| StoreError::Backend(e.to_string()))
}
```

For `write_projection`, materialize each witnessed node and its edges in a single `Txn`, then set the watermark, then commit. Use `PreorderNode { index, parent, child_pos, action }` from `tx.preorder_nodes()`. Cypher adapted from `altcanton-store::commit` (use a per-transaction `seq` as the disambiguator in place of Layer-1's `offset`, via transient `tmp_seq`/`tmp_idx` markers, stripped at the end):

```rust
async fn write_projection(
    store: &ParticipantStore,
    seq: u64,
    tx: &Transaction,
    witnessed: &BTreeSet<usize>,
    snapshot: &altcanton_store::SnapshotStore,
) -> Result<(), StoreError> {
    let s = seq as i64;
    let mut txn = store.inner.graph.start_txn().await.map_err(|e| StoreError::Backend(e.to_string()))?;

    // neo4rs 0.8 `Txn` does NOT roll back on drop (see commit.rs): run the body in
    // an inner future, then commit on Ok / rollback on Err. (Body indented flat
    // below for readability; it lives inside this async block.)
    let result: Result<(), StoreError> = async {
    let nodes = tx.preorder_nodes();
    // 1. create the witnessed event nodes with transient markers
    for n in &nodes {
        if !witnessed.contains(&n.index) { continue; }
        match n.action {
            Action::Create(c) => {
                txn.run(query(
                    "CREATE (n:Created {contract_id:$cid, template_name:$code, seq:$s, tmp_seq:$s, tmp_idx:$i})"
                ).param("cid", c.contract_id.0.clone()).param("code", c.code_ref.0.clone())
                 .param("s", s).param("i", n.index as i64)).await
                 .map_err(|e| StoreError::Backend(e.to_string()))?;
                // payload props: lower c.arguments and SET n += props (bare keys), guarding reserved names
                write_props(&mut txn, s, n.index, "", &c.arguments).await?;
                wire_parties(&mut txn, s, n.index, "SIGNATORY", &c.signatories).await?;
                wire_parties(&mut txn, s, n.index, "OBSERVER", &c.observers).await?;
            }
            Action::Exercise(e) => {
                txn.run(query(
                    "CREATE (n:Exercised {choice_name:$ch, seq:$s, tmp_seq:$s, tmp_idx:$i})"
                ).param("ch", e.choice.clone()).param("s", s).param("i", n.index as i64)).await
                 .map_err(|er| StoreError::Backend(er.to_string()))?;
                write_props(&mut txn, s, n.index, "arg.", &e.argument).await?;
                wire_parties(&mut txn, s, n.index, "ACTED", &e.actors).await?;
                wire_parties(&mut txn, s, n.index, "CHOICE_OBSERVER", &e.choice_observers).await?;
                link_target_if_held(&mut txn, s, n.index, &e.target, e.consuming, snapshot).await?;
            }
            Action::Fetch(f) => {
                txn.run(query("CREATE (n:Fetched {seq:$s, tmp_seq:$s, tmp_idx:$i})")
                    .param("s", s).param("i", n.index as i64)).await
                    .map_err(|er| StoreError::Backend(er.to_string()))?;
                wire_parties(&mut txn, s, n.index, "ACTED", &f.actors).await?;
                link_target_if_held(&mut txn, s, n.index, &f.target, false, snapshot).await?;
            }
        }
    }
    // 2. wire CONSEQUENCE edges between witnessed parent/child (ACTION roots omitted — no per-participant Transaction node in 3b)
    for n in &nodes {
        if !witnessed.contains(&n.index) { continue; }
        if let Some(parent) = n.parent {
            if witnessed.contains(&parent) {
                txn.run(query(
                    "MATCH (p {tmp_seq:$s, tmp_idx:$pi}), (c {tmp_seq:$s, tmp_idx:$ci}) MERGE (p)-[:CONSEQUENCE {index:$pos}]->(c)"
                ).param("s", s).param("pi", parent as i64).param("ci", n.index as i64).param("pos", n.child_pos as i64))
                 .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            }
        }
    }
    // 3. strip transient markers, set watermark
    txn.run(query("MATCH (n {tmp_seq:$s}) REMOVE n.tmp_seq, n.tmp_idx").param("s", s)).await
        .map_err(|e| StoreError::Backend(e.to_string()))?;
    txn.run(query("MERGE (c:Counter {name:'applied_seq'}) SET c.value = $s").param("s", s)).await
        .map_err(|e| StoreError::Backend(e.to_string()))?;
    Ok(())
    }.await;
    match result {
        Ok(()) => txn.commit().await.map_err(|e| StoreError::Backend(e.to_string())),
        Err(e) => { let _ = txn.rollback().await; Err(e) }
    }
}
```

Helpers `write_props`, `wire_parties`, `link_target_if_held` (the last one archives the target only when P holds it, else omits the edge — the divulged-target rule):

```rust
async fn wire_parties(txn: &mut neo4rs::Txn, s: i64, idx: usize, rel: &str, parties: &[PartyId]) -> Result<(), StoreError> {
    for p in parties {
        txn.run(query(&format!(
            "MATCH (n {{tmp_seq:$s, tmp_idx:$i}}) MERGE (pa:Party {{party_id:$pid}}) MERGE (n)-[:{rel}]->(pa)"
        )).param("s", s).param("i", idx as i64).param("pid", p.0.clone()))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    }
    Ok(())
}

/// Archive/link the target only if P holds it (snapshot says Active). Divulged
/// (Unknown) targets are not in P's graph, so the edge is omitted.
async fn link_target_if_held(
    txn: &mut neo4rs::Txn, s: i64, idx: usize, target: &ContractId, consuming: bool, snapshot: &altcanton_store::SnapshotStore,
) -> Result<(), StoreError> {
    let held = matches!(snapshot.contract_info(target)?.status, ContractStatus::Active | ContractStatus::Archived);
    if !held { return Ok(()); } // divulged target — omit edge
    txn.run(query("MATCH (c:Created {contract_id:$cid}), (n {tmp_seq:$s, tmp_idx:$i}) MERGE (n)-[:TARGET]->(c)")
        .param("cid", target.0.clone()).param("s", s).param("i", idx as i64))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    if consuming {
        txn.run(query("MATCH (c:Created {contract_id:$cid}), (n {tmp_seq:$s, tmp_idx:$i}) MERGE (n)-[:CONSUMES]->(c)")
            .param("cid", target.0.clone()).param("s", s).param("i", idx as i64))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    }
    Ok(())
}

/// Lower `args` to a field-map and SET them as node properties (keys prefixed by
/// `prefix`, e.g. "arg." for exercises). Mirrors altcanton-store's payload write:
/// build one props map and `SET n += $props` (Cypher has no reliable dynamic
/// single-key SET; the map form is what `commit.rs` uses and is known to work).
async fn write_props(txn: &mut neo4rs::Txn, s: i64, idx: usize, prefix: &str, args: &serde_json::Value) -> Result<(), StoreError> {
    const RESERVED: &[&str] = &["contract_id", "template_name", "choice_name", "seq", "tmp_seq", "tmp_idx"];
    let fm = altcanton_model::fieldmap::lower(args).map_err(|e| StoreError::Backend(format!("{:?}", e)))?;
    if fm.0.is_empty() { return Ok(()); }
    let mut props: std::collections::HashMap<String, neo4rs::BoltType> = std::collections::HashMap::new();
    for (k, scalar) in fm.0.iter() {
        let key = format!("{prefix}{k}");
        if RESERVED.contains(&key.as_str()) {
            return Err(StoreError::Backend(format!("payload key `{key}` collides with a structural property")));
        }
        props.insert(key, scalar_to_bolt(scalar));
    }
    txn.run(query("MATCH (n {tmp_seq:$s, tmp_idx:$i}) SET n += $props")
        .param("s", s).param("i", idx as i64).param("props", props))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    Ok(())
}

fn scalar_to_bolt(s: &altcanton_model::fieldmap::Scalar) -> neo4rs::BoltType {
    use altcanton_model::fieldmap::Scalar;
    match s {
        Scalar::Int(i) => neo4rs::BoltType::from(*i),
        Scalar::Bool(b) => neo4rs::BoltType::from(*b),
        Scalar::Str(x) => neo4rs::BoltType::from(x.clone()),
        Scalar::List(items) => {
            let v: Vec<neo4rs::BoltType> = items.iter().map(scalar_to_bolt).collect();
            neo4rs::BoltType::from(v)
        }
    }
}
```

> Implementer note: `link_target_if_held` treats **both** Active and Archived as "held" for edge-linking, but the *reject* decision (consuming an Archived contract) already happened in `check_consistency_tolerant` before we get here — so a consuming exercise that reached apply only ever targets an Active contract P holds. **`commit.rs` is the source of truth for the `neo4rs` `Txn` surface** — verify `start_txn`/`run`/`commit`/`rollback` names, the `query(...).param(...)` calls, and the `SET n += $props` map form (incl. how `scalar_to_bolt` / the props `HashMap<String, BoltType>` is built) against it and mirror exactly. The property-write above uses the map form (no dynamic single-key SET).

- [ ] **Step 4: Export pipeline items**

Edit `crates/altcanton-view/src/lib.rs`:

```rust
pub mod pipeline;
pub mod store;

pub use pipeline::{apply_sequenced, ApplyOutcome};
pub use store::ParticipantStore;
```

- [ ] **Step 5: Run the pipeline tests**

Run: `cargo test -p altcanton-view --test pipeline -- --test-threads=1`
Expected: PASS (4 tests) — create-then-archive with first-sequenced-wins rejection; non-stakeholder stores nothing; root-unauthorized rejected; divulged targets stored without edges. Requires Docker. Iterate the Cypher against the live DB if a query errors (this is the one task where the exact `neo4rs` query surface must be verified live — mirror `altcanton-store::commit`).

- [ ] **Step 6: Commit**

```bash
git add Cargo.lock crates/altcanton-view/src/pipeline.rs crates/altcanton-view/src/lib.rs crates/altcanton-view/tests/pipeline.rs
git commit -m "feat(view): project->validate->apply pipeline materializing the witnessed sub-DAG"
```

---

### Task 5: `altcanton-participant` — subscribe loop driving the view

**Files:**
- Modify: `crates/altcanton-participant/Cargo.toml` (add `altcanton-view`, `altcanton-proto` already present; `tokio` sync/net already via workspace)
- Modify: `crates/altcanton-participant/src/config.rs` (add `--store-uri/--store-user/--store-pass`)
- Create: `crates/altcanton-participant/src/run.rs` (the drain + serial-apply loop)
- Modify: `crates/altcanton-participant/src/lib.rs` (export `run`)
- Modify: `crates/altcanton-participant/src/main.rs` (wire the store + run loop)
- Test: `crates/altcanton-participant/tests/config.rs` (extend for the new flags)

**Interfaces:**
- Consumes: `altcanton_view::{ParticipantStore, apply_sequenced, ApplyOutcome}`, `altcanton_proto::{SequencerClient, SubscribeRequest, codec}`, `altcanton_model::PartyId`.
- Produces: `pub async fn run::subscribe_and_apply(client, store, id, parties) -> Result<(), Box<dyn Error>>` — drains the `Subscribe` stream into a bounded `tokio::sync::mpsc` and a serial task calls `apply_sequenced` per message in order.

- [ ] **Step 1: Extend the config test**

In `crates/altcanton-participant/tests/config.rs`, add:

```rust
#[test]
fn parses_store_flags() {
    let cfg = altcanton_participant::config::ParticipantConfig::parse(
        ["--id","p1","--synchronizer","http://x","--store-uri","neo4j://127.0.0.1:7687","--store-user","neo4j","--store-pass","pw"]
            .into_iter().map(String::from),
    ).unwrap();
    assert_eq!(cfg.store_uri.as_deref(), Some("neo4j://127.0.0.1:7687"));
    assert_eq!(cfg.store_user.as_deref(), Some("neo4j"));
    assert_eq!(cfg.store_pass.as_deref(), Some("pw"));
}
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p altcanton-participant --test config`
Expected: FAIL to compile — `store_uri` field does not exist.

- [ ] **Step 3: Add the store flags to config**

In `crates/altcanton-participant/src/config.rs`, add fields `pub store_uri: Option<String>`, `pub store_user: Option<String>`, `pub store_pass: Option<String>` to `ParticipantConfig`, and arms in `parse` (mirroring `--submit`):

```rust
                "--store-uri"  => store_uri  = Some(it.next().ok_or("--store-uri needs a value")?),
                "--store-user" => store_user = Some(it.next().ok_or("--store-user needs a value")?),
                "--store-pass" => store_pass = Some(it.next().ok_or("--store-pass needs a value")?),
```

(declare the three `let mut ... = None;` locals and add them to the returned struct; keep existing fields).

- [ ] **Step 4: Run the config test**

Run: `cargo test -p altcanton-participant --test config`
Expected: PASS.

- [ ] **Step 5: Add the `altcanton-view` dependency**

Edit `crates/altcanton-participant/Cargo.toml`, add under `[dependencies]`:

```toml
altcanton-view = { path = "../altcanton-view" }
```

- [ ] **Step 6: Implement the drain + serial-apply loop**

Create `crates/altcanton-participant/src/run.rs`:

```rust
//! Subscribe -> decode -> apply loop. The gRPC stream is drained promptly into a
//! bounded channel; a single serial task applies each transaction in sequence
//! order so the participant is never dropped by the sequencer mid-stream (3a's
//! slow-subscriber isolation). Local-queue overrun surfaces as an error.

use altcanton_model::PartyId;
use altcanton_proto::{codec, SequencerClient, SubscribeRequest};
use altcanton_view::{apply_sequenced, ApplyOutcome, ParticipantStore};
use tonic::transport::Channel;

const QUEUE: usize = 1024;

pub async fn subscribe_and_apply(
    mut client: SequencerClient<Channel>,
    store: ParticipantStore,
    id: String,
    parties: Vec<PartyId>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut stream = client
        .subscribe(SubscribeRequest { subscriber: id.clone() })
        .await?
        .into_inner();

    let (tx, mut rx) = tokio::sync::mpsc::channel::<altcanton_proto::SequencedMessage>(QUEUE);

    // Serial worker: apply in arrival (sequence) order.
    let worker = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            match codec::decode_bytes(&msg.payload) {
                Ok(txn) => match apply_sequenced(&store, msg.sequence, &txn, &parties).await {
                    Ok(ApplyOutcome::Applied) => println!("[{}] applied seq={}", id, msg.sequence),
                    Ok(ApplyOutcome::Skipped) => {}
                    Ok(ApplyOutcome::Rejected(r)) => eprintln!("[{}] rejected seq={}: {}", id, msg.sequence, r),
                    Err(e) => eprintln!("[{}] store error seq={}: {:?}", id, msg.sequence, e),
                },
                Err(e) => eprintln!("[{}] undecodable payload seq={}: {}", id, msg.sequence, e),
            }
        }
    });

    // Drain the stream promptly; if the local queue is full, that is an error
    // (durable catch-up is deferred), not silent loss.
    while let Some(msg) = stream.message().await? {
        if tx.try_send(msg).is_err() {
            return Err("participant apply queue overrun".into());
        }
    }
    drop(tx);
    worker.await?;
    Ok(())
}
```

- [ ] **Step 7: Export + wire the binary**

Edit `crates/altcanton-participant/src/lib.rs` to add `pub mod run;`. Edit `crates/altcanton-participant/src/main.rs` so that, when `--store-uri` is provided, it connects a `ParticipantStore`, bootstraps it, and calls `run::subscribe_and_apply` (parties parsed to `PartyId`); otherwise it keeps the 3a log-only behavior. Minimal wiring:

```rust
    let parties: Vec<altcanton_model::PartyId> =
        cfg.parties.iter().cloned().map(altcanton_model::PartyId).collect();
    let client = altcanton_participant::client::connect(cfg.synchronizer.clone()).await?;
    if let Some(uri) = cfg.store_uri.clone() {
        let store = altcanton_view::ParticipantStore::connect(
            &uri, cfg.store_user.as_deref().unwrap_or("neo4j"), cfg.store_pass.as_deref().unwrap_or("neo4j"),
        ).await?;
        store.bootstrap().await?;
        altcanton_participant::run::subscribe_and_apply(client, store, cfg.id.clone(), parties).await?;
    } else {
        // 3a behavior: subscribe + log (unchanged)
    }
```

(`altcanton-participant` will need `altcanton-model` as a dep — add `altcanton-model = { path = "../altcanton-model" }` under `[dependencies]` in its Cargo.toml.)

- [ ] **Step 8: Build**

Run: `cargo build -p altcanton-participant`
Expected: builds clean. (The live behavior is exercised end-to-end in Task 6.)

- [ ] **Step 9: Commit**

```bash
git add Cargo.lock crates/altcanton-participant/Cargo.toml crates/altcanton-participant/src/config.rs crates/altcanton-participant/src/run.rs crates/altcanton-participant/src/lib.rs crates/altcanton-participant/src/main.rs crates/altcanton-participant/tests/config.rs
git commit -m "feat(participant): subscribe->decode->apply loop with drain+serial worker and store config"
```

---

### Task 6: End-to-end multi-participant test (real sequencer + per-participant Neo4j)

**Files:**
- Create: `crates/altcanton-view/tests/e2e_multi_participant.rs` (dev-deps: add `altcanton-sync`, `altcanton-proto`, `tokio-stream`, `tonic` to `altcanton-view` `[dev-dependencies]` — the test drives `apply_sequenced` directly, so `altcanton-participant` is not needed)
- Modify: `crates/altcanton-view/Cargo.toml`

**Interfaces:**
- Consumes: `altcanton_sync::{SequencerHandle, SequencerService}`, `altcanton_proto::{SequencerServer, SequencerClient, SubmitRequest, codec}`, `altcanton_view::{ParticipantStore, apply_sequenced, ...}`.

This proves spec §8 criteria 2–7 end-to-end: one real `tonic` sequencer, two participants each with its **own** Neo4j container, a submitter encoding testkit-built transactions.

- [ ] **Step 1: Add dev-deps**

Edit `crates/altcanton-view/Cargo.toml` `[dev-dependencies]`, adding:

```toml
altcanton-sync = { path = "../altcanton-sync" }
altcanton-proto = { path = "../altcanton-proto" }
tokio-stream = { workspace = true }
tonic = { workspace = true }
```

- [ ] **Step 2: Write the end-to-end test**

Create `crates/altcanton-view/tests/e2e_multi_participant.rs`. The test: start the sequencer on a localhost `TcpListener`; start two `ParticipantStore`s (two Neo4j containers) for `alice` and `bob`; subscribe both participants (drive `apply_sequenced` directly from the delivered stream, in-test, one worker per participant — reuse the drain pattern inline); submit, in order, from a gRPC client: (1) create `c0` signed by `alice`, observer `bob`; (2) a consuming exercise on `c0` by `alice`. Assert:

```rust
// after both deliveries processed by both participants:
// - alice (signatory) store: c0 present and Archived (saw create + archive)  [stakeholder-completeness]
// - bob (observer of the create only) store: c0 present, and the archive exercise
//   witnessed only if bob is an informee of it (bob is not an actor/choice-observer
//   and is not a signatory, so per exercise informee rules bob does NOT witness the
//   archive) -> bob's c0 remains Active  [projection correctness + privacy]
// - both stores are internally consistent  [projection-consistency]
```

Provide concrete helpers: a `start_sequencer() -> String` (copy from `altcanton-sync/tests/sequencing_grpc.rs`), a `start_participant_store()` (Task 3's `start`), and a per-participant loop that pulls N messages, `codec::decode_bytes`, and `apply_sequenced`. Query each store with Cypher to assert node presence/status, e.g.:

```rust
async fn status(store: &ParticipantStore, cid: &str) -> Option<bool> {
    // returns Some(active) if the participant holds cid, else None
    let mut r = store.inner.graph.execute(
        neo4rs::query("MATCH (c:Created {contract_id:$cid}) RETURN NOT EXISTS { (c)<-[:CONSUMES]-() } AS active")
            .param("cid", cid)).await.unwrap();
    match r.next().await.unwrap() {
        Some(row) => Some(row.get::<bool>("active").unwrap()),
        None => None,
    }
}
```

Assertions:
```rust
assert_eq!(status(&alice_store, "c0").await, Some(false)); // alice: present, archived
assert_eq!(status(&bob_store, "c0").await, Some(true));    // bob: present, still active (didn't witness the archive)
```

(If the informee analysis for the observer differs once `projection_for` is exercised live, adjust the expected `bob` result to match the actual informee rule — the point is: alice sees the archive, and the two stores' views differ, demonstrating per-participant projection. Verify against `projection.rs` informee rules during implementation and encode the true expectation.)

- [ ] **Step 3: Run the end-to-end test**

Run: `cargo test -p altcanton-view --test e2e_multi_participant -- --test-threads=1`
Expected: PASS (Docker; two Neo4j containers). Then run the whole 3b surface:

Run: `cargo test -p altcanton-proto -p altcanton-validation && cargo test -p altcanton-view -p altcanton-participant -- --test-threads=1`
Expected: all pass. `cargo build --workspace` clean.

- [ ] **Step 4: Commit**

```bash
git add Cargo.lock crates/altcanton-view/Cargo.toml crates/altcanton-view/tests/e2e_multi_participant.rs
git commit -m "test(view): end-to-end multi-participant projection over real sequencer + per-participant Neo4j"
```

---

### Task 7: Charter + CHANGELOG

**Files:**
- Modify: `CLAUDE.md` (Architecture Notes)
- Modify: `CHANGELOG.md`

- [ ] **Step 1: Update `CLAUDE.md` architecture notes**

Add a sentence to the Architecture Notes (or the ledger-model-mapping bullet) noting that from Layer 3 (3b) each participant maintains its **own** Neo4j store holding only its parties' projected sub-DAG (no single authoritative graph); the global ledger is the union of these projections. Propose exact wording in the PR.

- [ ] **Step 2: Add a CHANGELOG entry**

Append under `## [Unreleased]` → `### Added`:

```markdown
- Layer 3 (3b) partial per-participant views (`altcanton-proto`, `altcanton-validation`, `altcanton-view`, `altcanton-participant`): the sequencer payload now carries a protobuf-encoded `Transaction` (model↔proto codec; contract arguments as the lowered field-map). Each participant decodes each sequenced transaction, projects it to its hosted parties, validates its partial view under Layer-1 rules (an `Unknown`-tolerant consistency check + a root-only authorization gate) against its **own** Neo4j store, and applies-or-rejects in sequence order — materializing only its projected sub-DAG (divulged targets it doesn't hold are stored without a target edge). Consistency-driven "first-sequenced consumer wins" emerges per participant; global authorization/verdict and the mediator are deferred to 3d. No shared graph across participants.
```

- [ ] **Step 3: Commit**

```bash
git add CLAUDE.md CHANGELOG.md
git commit -m "docs: charter + changelog for Layer 3 (3b) per-participant views"
```

---

## Self-Review

**Spec coverage:**
- §3 payload = protobuf Transaction + field-map args → Task 1 (codec spike-validated). ✓
- §4 components (`altcanton-proto` extend, new `altcanton-view`, `altcanton-participant` extend) → Tasks 1, 3–4, 5. ✓
- §5 store port + Neo4j-per-participant + snapshot prefetch + watermark → Task 3. ✓
- §6 pipeline: referenced_existing→snapshot→project→validate(tolerant consistency + root authz)→apply; sole-writer serial; divulged-target edge omitted → Tasks 2 + 4. ✓
- §7 error handling (undecodable skip, reject logs, queue-overrun error, never-dropped drain) → Tasks 4, 5. ✓
- §8 criteria: 1 (round-trip) Task 1; 2 (projection correctness) Task 6; 3 (projection-consistency) Task 6; 4 (stakeholder-completeness) Task 6; 5 (first-sequenced-wins) Task 4; 6 (root authz reject) Tasks 2+4; 7 (union) Task 6; 8 (real e2e) Task 6. ✓
- §11 non-goals honored: no mediator/global verdict, no in-memory store, no authoring path (tests build txns directly), no multi-domain. ✓
- §12 open points resolved: 3 (proto schema — spiked); 4 (codec in altcanton-proto); 5 (write path — own projection-writer, primitives not reused, divulged-target omitted); 6 (participant Neo4j config); 7 (`applied_seq` watermark); 8 (referenced_existing reimplemented in view; validation on full-tx-vs-partial-snapshot, not a sub-transaction); 9 (`check_consistency_tolerant`); 10 (drain into bounded mpsc + serial worker). ✓

**Placeholder scan:** Tasks 1–3, 5 carry complete code. Task 4's `write_projection` and Task 6's assertions carry concrete Cypher/code with an explicit implementer note that the `neo4rs` `Txn`/query surface must be mirrored from `altcanton-store::commit` and verified live — this is the one area that needs live-DB iteration (flagged, not a silent gap). No "TODO"/"handle errors"/"similar to" placeholders.

**Type consistency:** `ParticipantStore` (Task 3) used by Tasks 4–6; `apply_sequenced`/`ApplyOutcome` (Task 4) used by Tasks 5–6; `codec::{encode_bytes,decode_bytes}` (Task 1) used by Tasks 5–6; `check_consistency_tolerant`/`check_root_authorization` (Task 2) used by Task 4; `projection_for` signature matches the extracted API. Cypher node labels/edges match `altcanton-store::schema`.
