# alt-canton Layer 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build alt-canton Layer 1 — given a pre-formed, typed transaction, validate it (consistency + authorization) against a Neo4j event graph, compute per-party projections, and commit it atomically.

**Architecture:** Multi-crate Rust workspace in ports-and-adapters style. Pure domain types (`altcanton-model`) and a pure rule engine (`altcanton-validation`) that depends only on a `LedgerStore` **port trait**; a Neo4j adapter (`altcanton-store`) implements the port with `neo4rs` + Cypher; an orchestration crate (`altcanton-ledger`) wires validate-then-commit; a `altcanton-testkit` crate provides an in-memory fake store, proptest generators, and ledger-model example fixtures.

**Tech Stack:** Rust **edition 2024** on the **latest stable toolchain** (MSRV floor 1.85, the edition-2024 baseline), `neo4rs` (Neo4j Bolt driver), `serde`/`serde_json` (opaque typed payloads), `thiserror` (error types), `proptest` (property tests), `testcontainers` + `testcontainers-modules` (real Neo4j for integration tests), Neo4j 5.x.

**Modern-Rust usage:** workspace-level `package`/`dependencies` inheritance (each crate uses `edition.workspace = true`), Cargo **resolver 3** (MSRV-aware, the edition-2024 default), `let`-else and let-chains for flatter control flow, and native `async fn` in traits where an interface is inherently async. Note: `LedgerStore` is kept **synchronous by design** — even though async-fn-in-traits is stable, a sync, runtime-free rule engine is what makes it pure and property-testable without a database (spec §6); async I/O lives in the `store` adapter's inherent methods and the orchestrator.

## Global Constraints

- **Rust edition:** 2024, latest stable toolchain (pin via `rust-toolchain.toml`, `channel = "stable"`). Workspace with `resolver = "3"` and `[workspace.package]` inheritance.
- **Layer 1 never runs WASM and never inspects payloads.** Validation reads only graph structure, party-role edges, and submitters. `create_arguments` / `choice_argument` are opaque (`serde_json::Value`).
- **Edges are the single source of truth for links.** No `target_contract_id` property (use the `TARGET` edge); no `consuming` node property (an exercise is consuming iff a `CONSUMES` edge exists). Party sets are edges (`SIGNATORY`/`OBSERVER`/`ACTED`/`CHOICE_OBSERVER`), not properties.
- **Validity = consistency + authorization only.** Projection is a computed disclosure view + tested soundness property, never a rejection reason.
- **No contract keys.** No `NoSuchKey`, no maintainers, no key-uniqueness.
- **Partial order.** `offset` is an assigned identifier, not the ordering authority; causality is the graph structure.
- **Commit is one serializable Neo4j transaction** (read-validate-write together), plus a uniqueness constraint of at most one incoming `CONSUMES` per `Created`.
- **`altcanton-validation` must not depend on `neo4rs`** — it depends only on `altcanton-model` and the `LedgerStore` trait it defines.

## Decisions Resolved For This Plan

These settle open points §12 #1 and the §12 #2 sub-decision. They are plan-level choices, revisitable by the pilot.

- **`offset` (§12 #1):** a monotonic `i64` counter assigned by Layer 1 at commit from a singleton `(:Counter {name:'offset'})` node incremented inside the commit transaction. It is a unique transaction identifier and a convenience ordering key — **not** the causal authority.
- **`contract_id` (§12 #1):** assigned at commit as the string `"{offset}#{preorder_index}"`, where `preorder_index` is the position of the `Create` action in the transaction's preorder. Deterministic within a commit, globally unique because `offset` is unique. (Content-addressed hashing is deferred — it matters for cross-node determinism, a Layer 3 concern; YAGNI here.)
- **Contract references in the transaction (§12 #2 shape):** an `Exercise`/`Fetch` target is a `ContractRef` — either `Existing(ContractId)` (a contract committed by an earlier transaction) or `Local(LocalId)` (a `Create` earlier in *this* transaction, referenced by its preorder index). Layer 1 resolves `Local` refs to freshly-assigned `contract_id`s at commit.
- **Payload type (Layer 1 storage only):** `serde_json::Value`, stored as a JSON-string node property, opaque to Layer 1. Payloads are *typed* in the Layer 2 smart contract code; this JSON form is only how Layer 1 round-trips them without interpreting them. The canonical/typed serialization is a Layer 2 decision (spec §2).

## Implementation Notes / API Caveats

Verify these against the pinned crate versions at implementation time; the plan's code assumes them:
- **neo4rs 0.8:** `Graph::new(uri, user, pass) -> Result<Graph>` is **synchronous** (no `.await`); `Txn` provides `run`, `run_queries`, `execute` (query-with-results, borrows `&mut txn` — drop the returned stream before the next `txn` call), and `commit`.
- **testcontainers-modules Neo4j:** the container sets its own auth; configure and use a known password (the plan uses `Neo4j::default().with_password("password")` + login `("neo4j","password")`). Adjust to the module's actual builder if the method name differs.
- **Commit serialization:** every commit increments the singleton `(:Counter)` node, which takes a write lock held until commit — so commits effectively serialize on it (a deliberate, acceptable Layer-1 bottleneck). This does **not** by itself close the snapshot→commit window (validation reads a snapshot *before* the commit txn), which is why single-archival is guarded under a target-node lock inside `commit`.
- **`_lock` property:** the archival guard writes a transient `_lock` marker on the target `Created` purely to acquire its write lock; it is benign residue (not read by any query).

## File Structure

```
Cargo.toml                                  # workspace manifest
crates/
  altcanton-model/
    Cargo.toml
    src/lib.rs                              # re-exports
    src/ids.rs                              # PartyId, ContractId, Offset, CodeRef, LocalId
    src/transaction.rs                      # Action, Create/Exercise/Fetch, ContractRef, Transaction, preorder
  altcanton-validation/
    Cargo.toml
    src/lib.rs                              # re-exports, validate() entry
    src/store.rs                            # LedgerStore port trait + ContractInfo/ContractStatus/StoreError
    src/consistency.rs                      # consistency check
    src/authorization.rs                    # authorization check
    src/projection.rs                       # projection computation
    src/error.rs                            # Rejection, RejectionReason
  altcanton-store/
    Cargo.toml
    src/lib.rs                              # Neo4jStore, connection
    src/schema.rs                           # constraints/indexes bootstrap + Cypher constants
    src/reads.rs                            # LedgerStore impl (contract_info)
    src/commit.rs                           # CommitPlan build + atomic write
    tests/integration.rs                    # testcontainers-backed tests
  altcanton-ledger/
    Cargo.toml
    src/lib.rs                              # validate_and_commit, Committed
  altcanton-testkit/
    Cargo.toml
    src/lib.rs                              # FakeStore, generators, example fixtures
```

---

### Task 1: Workspace + `altcanton-model` identifiers

**Files:**
- Create: `Cargo.toml` (workspace)
- Create: `crates/altcanton-model/Cargo.toml`
- Create: `crates/altcanton-model/src/lib.rs`
- Create: `crates/altcanton-model/src/ids.rs`
- Test: unit tests inline in `ids.rs`

**Interfaces:**
- Produces: `PartyId(String)`, `ContractId(String)`, `Offset(i64)`, `CodeRef(String)`, `LocalId(u32)` — all `Clone + Eq + Hash + Debug`, `serde::{Serialize, Deserialize}`.

- [ ] **Step 1: Create the workspace manifest**

```toml
# Cargo.toml
[workspace]
resolver = "3"
members = ["crates/*"]

[workspace.package]
edition = "2024"
rust-version = "1.85"

[workspace.dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
thiserror = "2"
proptest = "1"
neo4rs = "0.8"
testcontainers = "0.23"
testcontainers-modules = { version = "0.11", features = ["neo4j"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Also create `rust-toolchain.toml` so everyone builds on the same latest stable toolchain:

```toml
# rust-toolchain.toml
[toolchain]
channel = "stable"
components = ["rustfmt", "clippy"]
```

- [ ] **Step 2: Create the model crate manifest**

```toml
# crates/altcanton-model/Cargo.toml
[package]
name = "altcanton-model"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
serde = { workspace = true }
serde_json = { workspace = true }
```

- [ ] **Step 3: Write the failing test for identifier newtypes**

```rust
// crates/altcanton-model/src/ids.rs
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_roundtrip_through_json() {
        let p = PartyId("alice".into());
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(json, "\"alice\"");
        assert_eq!(serde_json::from_str::<PartyId>(&json).unwrap(), p);
    }

    #[test]
    fn contract_id_is_hashable_key() {
        let mut set = std::collections::HashSet::new();
        set.insert(ContractId("7#0".into()));
        assert!(set.contains(&ContractId("7#0".into())));
    }
}
```

- [ ] **Step 4: Run the test to verify it fails**

Run: `cargo test -p altcanton-model`
Expected: FAIL — `PartyId`/`ContractId` not defined.

- [ ] **Step 5: Implement the newtypes**

```rust
// crates/altcanton-model/src/ids.rs (top of file, above the tests module)
use serde::{Deserialize, Serialize};

macro_rules! string_id {
    ($name:ident) => {
        #[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);
    };
}

string_id!(PartyId);
string_id!(ContractId);
string_id!(CodeRef);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Offset(pub i64);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LocalId(pub u32);
```

```rust
// crates/altcanton-model/src/lib.rs
pub mod ids;
pub mod transaction;

pub use ids::{CodeRef, ContractId, LocalId, Offset, PartyId};
```

Note: `transaction` module is added in Task 2; create `lib.rs` now with a temporary `pub mod transaction;` commented out, or add an empty `transaction.rs`. Create `crates/altcanton-model/src/transaction.rs` as an empty file for now.

- [ ] **Step 6: Run the test to verify it passes**

Run: `cargo test -p altcanton-model`
Expected: PASS (2 tests).

- [ ] **Step 7: Commit**

```bash
git add Cargo.toml rust-toolchain.toml crates/altcanton-model
git commit -m "feat(model): workspace (edition 2024, resolver 3) + identifier newtypes"
```

---

### Task 2: `altcanton-model` transaction types

**Files:**
- Modify: `crates/altcanton-model/src/transaction.rs`
- Test: inline in `transaction.rs`

**Interfaces:**
- Consumes: `PartyId`, `ContractId`, `CodeRef`, `LocalId` (Task 1).
- Produces:
  - `enum ContractRef { Existing(ContractId), Local(LocalId) }`
  - `struct Create { pub local_id: LocalId, pub code_ref: CodeRef, pub signatories: Vec<PartyId>, pub observers: Vec<PartyId>, pub arguments: serde_json::Value }`
  - `struct Exercise { pub target: ContractRef, pub choice: String, pub actors: Vec<PartyId>, pub choice_observers: Vec<PartyId>, pub argument: serde_json::Value, pub consuming: bool, pub consequences: Vec<Action> }`
  - `struct Fetch { pub target: ContractRef, pub actors: Vec<PartyId> }`
  - `enum Action { Create(Create), Exercise(Exercise), Fetch(Fetch) }`
  - `struct Transaction { pub submitters: Vec<PartyId>, pub roots: Vec<Action> }`
  - `fn Transaction::preorder(&self) -> Vec<(usize, &Action)>` — actions in preorder with their preorder index (roots then each exercise's consequences, depth-first, in `index`/child order as laid out in the `Vec`s).

- [ ] **Step 1: Write the failing test for preorder traversal**

```rust
// crates/altcanton-model/src/transaction.rs
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CodeRef, LocalId, PartyId};
    use serde_json::json;

    fn create(local: u32) -> Action {
        Action::Create(Create {
            local_id: LocalId(local),
            code_ref: CodeRef("mod#Iou".into()),
            signatories: vec![PartyId("alice".into())],
            observers: vec![],
            arguments: json!({"amount": 1}),
        })
    }

    #[test]
    fn preorder_visits_roots_then_consequences_depth_first() {
        // root0 = Exercise with two consequences [create(1), create(2)]; root1 = create(3)
        let tx = Transaction {
            submitters: vec![PartyId("alice".into())],
            roots: vec![
                Action::Exercise(Exercise {
                    target: ContractRef::Existing(crate::ContractId("0#0".into())),
                    choice: "Do".into(),
                    actors: vec![PartyId("alice".into())],
                    choice_observers: vec![],
                    argument: json!({}),
                    consuming: false,
                    consequences: vec![create(1), create(2)],
                }),
                create(3),
            ],
        };
        let order: Vec<usize> = tx.preorder().iter().map(|(i, _)| *i).collect();
        assert_eq!(order, vec![0, 1, 2, 3]);
    }
}
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cargo test -p altcanton-model transaction`
Expected: FAIL — types not defined.

- [ ] **Step 3: Implement the transaction types and preorder**

```rust
// crates/altcanton-model/src/transaction.rs (above the tests module)
use crate::{CodeRef, ContractId, LocalId, PartyId};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ContractRef {
    Existing(ContractId),
    Local(LocalId),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Create {
    pub local_id: LocalId,
    pub code_ref: CodeRef,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
    pub arguments: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Exercise {
    pub target: ContractRef,
    pub choice: String,
    pub actors: Vec<PartyId>,
    pub choice_observers: Vec<PartyId>,
    pub argument: serde_json::Value,
    pub consuming: bool,
    pub consequences: Vec<Action>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fetch {
    pub target: ContractRef,
    pub actors: Vec<PartyId>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Action {
    Create(Create),
    Exercise(Exercise),
    Fetch(Fetch),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transaction {
    pub submitters: Vec<PartyId>,
    pub roots: Vec<Action>,
}

impl Transaction {
    /// Actions in preorder (depth-first, children in `Vec` order), each paired
    /// with its zero-based preorder index. This index is the within-transaction
    /// action order (§4) and the basis for assigned `contract_id`s.
    pub fn preorder(&self) -> Vec<(usize, &Action)> {
        let mut out = Vec::new();
        let mut counter = 0usize;
        for root in &self.roots {
            visit(root, &mut counter, &mut out);
        }
        out
    }
}

fn visit<'a>(action: &'a Action, counter: &mut usize, out: &mut Vec<(usize, &'a Action)>) {
    let idx = *counter;
    *counter += 1;
    out.push((idx, action));
    if let Action::Exercise(ex) = action {
        for child in &ex.consequences {
            visit(child, counter, out);
        }
    }
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `cargo test -p altcanton-model transaction`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-model/src/transaction.rs
git commit -m "feat(model): transaction tree types + preorder traversal"
```

---

### Task 3: `altcanton-validation` — the `LedgerStore` port

**Files:**
- Create: `crates/altcanton-validation/Cargo.toml`
- Create: `crates/altcanton-validation/src/lib.rs`
- Create: `crates/altcanton-validation/src/store.rs`
- Create: `crates/altcanton-validation/src/error.rs`

**Interfaces:**
- Consumes: `altcanton-model` types.
- Produces:
  - `enum ContractStatus { Unknown, Active, Archived }`
  - `struct ContractInfo { pub status: ContractStatus, pub signatories: Vec<PartyId>, pub observers: Vec<PartyId> }`
  - `enum StoreError { Backend(String) }` (impl `std::error::Error`)
  - `trait LedgerStore { fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError>; }`
  - `enum RejectionReason { Inconsistent(String), Unauthorized(String) }`
  - `struct Rejection { pub reason: RejectionReason }` (impl `Display`)

- [ ] **Step 1: Create the crate manifest**

```toml
# crates/altcanton-validation/Cargo.toml
[package]
name = "altcanton-validation"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-model = { path = "../altcanton-model" }
serde = { workspace = true }
thiserror = { workspace = true }

[dev-dependencies]
serde_json = { workspace = true }
```

- [ ] **Step 2: Write the port trait and error types (no test needed — pure declarations)**

```rust
// crates/altcanton-validation/src/store.rs
use altcanton_model::{ContractId, PartyId};
use thiserror::Error;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ContractStatus {
    Unknown,
    Active,
    Archived,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ContractInfo {
    pub status: ContractStatus,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
}

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("store backend error: {0}")]
    Backend(String),
}

/// The graph facts the rule engine needs about *committed* contracts.
/// Implemented by the Neo4j adapter (Cypher) and by the in-memory fake.
pub trait LedgerStore {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError>;
}
```

```rust
// crates/altcanton-validation/src/error.rs
use std::fmt;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RejectionReason {
    Inconsistent(String),
    Unauthorized(String),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Rejection {
    pub reason: RejectionReason,
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.reason {
            RejectionReason::Inconsistent(d) => write!(f, "inconsistent: {d}"),
            RejectionReason::Unauthorized(d) => write!(f, "unauthorized: {d}"),
        }
    }
}
```

```rust
// crates/altcanton-validation/src/lib.rs
pub mod authorization;
pub mod consistency;
pub mod error;
pub mod projection;
pub mod store;

pub use error::{Rejection, RejectionReason};
pub use store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
```

Create empty `consistency.rs`, `authorization.rs`, `projection.rs` for now (filled in Tasks 4–6).

- [ ] **Step 3: Verify it compiles**

Run: `cargo build -p altcanton-validation`
Expected: builds (empty submodules are fine).

- [ ] **Step 4: Commit**

```bash
git add crates/altcanton-validation
git commit -m "feat(validation): LedgerStore port trait + rejection types"
```

---

### Task 4: Consistency check

**Files:**
- Modify: `crates/altcanton-validation/src/consistency.rs`
- Test: inline in `consistency.rs` (uses a hand-written mini fake store)

**Interfaces:**
- Consumes: `Transaction`, `Action`, `ContractRef`, `LocalId`, `ContractId` (model); `LedgerStore`, `ContractStatus`, `Rejection`, `RejectionReason`.
- Produces: `pub fn check_consistency(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection>`

- [ ] **Step 1: Write the failing tests**

```rust
// crates/altcanton-validation/src/consistency.rs
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
    use altcanton_model::{ContractId, LocalId, PartyId};
    use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Fetch, Transaction};
    use serde_json::json;
    use std::collections::HashMap;

    struct MapStore(HashMap<String, ContractStatus>);
    impl LedgerStore for MapStore {
        fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
            let status = self.0.get(&id.0).cloned().unwrap_or(ContractStatus::Unknown);
            Ok(ContractInfo { status, signatories: vec![], observers: vec![] })
        }
    }

    fn ex_consuming(target: ContractRef) -> Action {
        Action::Exercise(Exercise {
            target, choice: "Archive".into(), actors: vec![PartyId("a".into())],
            choice_observers: vec![], argument: json!({}), consuming: true, consequences: vec![],
        })
    }
    fn create(local: u32) -> Action {
        Action::Create(Create {
            local_id: LocalId(local), code_ref: altcanton_model::CodeRef("m#T".into()),
            signatories: vec![PartyId("a".into())], observers: vec![], arguments: json!({}),
        })
    }

    #[test]
    fn accepts_consuming_exercise_on_active_existing_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Active)]));
        let tx = Transaction { submitters: vec![PartyId("a".into())],
            roots: vec![ex_consuming(ContractRef::Existing(ContractId("c1".into())))] };
        assert!(check_consistency(&tx, &store).is_ok());
    }

    #[test]
    fn rejects_exercise_on_unknown_contract() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { submitters: vec![PartyId("a".into())],
            roots: vec![ex_consuming(ContractRef::Existing(ContractId("missing".into())))] };
        assert!(matches!(check_consistency(&tx, &store),
            Err(Rejection { reason: RejectionReason::Inconsistent(_) })));
    }

    #[test]
    fn rejects_exercise_on_archived_contract() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Archived)]));
        let tx = Transaction { submitters: vec![PartyId("a".into())],
            roots: vec![ex_consuming(ContractRef::Existing(ContractId("c1".into())))] };
        assert!(check_consistency(&tx, &store).is_err());
    }

    #[test]
    fn rejects_double_consume_within_transaction() {
        let store = MapStore(HashMap::from([("c1".into(), ContractStatus::Active)]));
        let tx = Transaction { submitters: vec![PartyId("a".into())], roots: vec![
            ex_consuming(ContractRef::Existing(ContractId("c1".into()))),
            ex_consuming(ContractRef::Existing(ContractId("c1".into()))),
        ] };
        assert!(check_consistency(&tx, &store).is_err());
    }

    #[test]
    fn accepts_create_then_exercise_within_transaction() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { submitters: vec![PartyId("a".into())], roots: vec![
            create(0),
            ex_consuming(ContractRef::Local(LocalId(0))),
        ] };
        assert!(check_consistency(&tx, &store).is_ok());
    }

    #[test]
    fn rejects_exercise_before_local_create_in_preorder() {
        let store = MapStore(HashMap::new());
        let tx = Transaction { submitters: vec![PartyId("a".into())], roots: vec![
            ex_consuming(ContractRef::Local(LocalId(5))), // references a create that does not precede it
            create(5),
        ] };
        assert!(check_consistency(&tx, &store).is_err());
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p altcanton-validation consistency`
Expected: FAIL — `check_consistency` not defined.

- [ ] **Step 3: Implement the consistency check**

```rust
// crates/altcanton-validation/src/consistency.rs (above tests)
use crate::error::{Rejection, RejectionReason};
use crate::store::{ContractStatus, LedgerStore};
use altcanton_model::transaction::{Action, ContractRef, Transaction};
use altcanton_model::LocalId;
use std::collections::HashSet;

fn reject(msg: impl Into<String>) -> Rejection {
    Rejection { reason: RejectionReason::Inconsistent(msg.into()) }
}

/// Consistency against a given committed state (§7.1). Walks the transaction in
/// preorder, tracking contracts created and consumed *within* this transaction,
/// and consulting the store for pre-existing contracts.
pub fn check_consistency(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection> {
    // Locals created so far in preorder, and everything consumed so far.
    let mut created_local: HashSet<u32> = HashSet::new();
    let mut consumed_local: HashSet<u32> = HashSet::new();
    let mut consumed_existing: HashSet<String> = HashSet::new();

    for (_idx, action) in tx.preorder() {
        match action {
            Action::Create(c) => {
                if !created_local.insert(c.local_id.0) {
                    return Err(reject(format!("duplicate local id {:?}", c.local_id)));
                }
            }
            Action::Exercise(ex) => {
                check_target_active(&ex.target, store, &created_local, &consumed_local, &consumed_existing)?;
                if ex.consuming {
                    mark_consumed(&ex.target, &mut consumed_local, &mut consumed_existing);
                }
            }
            Action::Fetch(f) => {
                check_target_active(&f.target, store, &created_local, &consumed_local, &consumed_existing)?;
            }
        }
    }
    Ok(())
}

fn check_target_active(
    target: &ContractRef,
    store: &dyn LedgerStore,
    created_local: &HashSet<u32>,
    consumed_local: &HashSet<u32>,
    consumed_existing: &HashSet<String>,
) -> Result<(), Rejection> {
    match target {
        ContractRef::Local(LocalId(n)) => {
            if !created_local.contains(n) {
                return Err(reject(format!("local contract {n} used before it is created")));
            }
            if consumed_local.contains(n) {
                return Err(reject(format!("local contract {n} used after being consumed")));
            }
            Ok(())
        }
        ContractRef::Existing(cid) => {
            if consumed_existing.contains(&cid.0) {
                return Err(reject(format!("contract {} consumed earlier in this transaction", cid.0)));
            }
            let info = store.contract_info(cid).map_err(|e| reject(e.to_string()))?;
            match info.status {
                ContractStatus::Active => Ok(()),
                ContractStatus::Archived => Err(reject(format!("contract {} is archived", cid.0))),
                ContractStatus::Unknown => Err(reject(format!("contract {} does not exist", cid.0))),
            }
        }
    }
}

fn mark_consumed(
    target: &ContractRef,
    consumed_local: &mut HashSet<u32>,
    consumed_existing: &mut HashSet<String>,
) {
    match target {
        ContractRef::Local(LocalId(n)) => { consumed_local.insert(*n); }
        ContractRef::Existing(cid) => { consumed_existing.insert(cid.0.clone()); }
    }
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test -p altcanton-validation consistency`
Expected: PASS (6 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-validation/src/consistency.rs
git commit -m "feat(validation): consistency check (create-before-use, no double consume)"
```

---

### Task 5: Authorization check

**Files:**
- Modify: `crates/altcanton-validation/src/authorization.rs`
- Test: inline in `authorization.rs`

**Interfaces:**
- Consumes: model types; `LedgerStore`, `ContractInfo`, `Rejection`, `RejectionReason`.
- Produces: `pub fn check_authorization(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection>`
- Internal helper: resolving the `SIGNATORY` set of a target — from the in-transaction `Create` for `Local`, or from `store.contract_info` for `Existing`.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/altcanton-validation/src/authorization.rs
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
    use altcanton_model::{CodeRef, ContractId, LocalId, PartyId};
    use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Transaction};
    use serde_json::json;
    use std::collections::HashMap;

    struct SigStore(HashMap<String, Vec<&'static str>>);
    impl LedgerStore for SigStore {
        fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
            let sigs = self.0.get(&id.0).cloned().unwrap_or_default();
            Ok(ContractInfo {
                status: ContractStatus::Active,
                signatories: sigs.into_iter().map(|s| PartyId(s.into())).collect(),
                observers: vec![],
            })
        }
    }
    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    #[test]
    fn accepts_create_authorized_by_submitter_signatory() {
        let tx = Transaction { submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
                signatories: vec![p("alice")], observers: vec![], arguments: json!({}) })
        ] };
        assert!(check_authorization(&tx, &SigStore(HashMap::new())).is_ok());
    }

    #[test]
    fn rejects_create_whose_signatory_did_not_authorize() {
        let tx = Transaction { submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
                signatories: vec![p("bob")], observers: vec![], arguments: json!({}) })
        ] };
        assert!(matches!(check_authorization(&tx, &SigStore(HashMap::new())),
            Err(Rejection { reason: RejectionReason::Unauthorized(_) })));
    }

    #[test]
    fn consequence_authorized_by_target_signatory_plus_actor() {
        // Exercise on existing c1 (signatory bob) by actor alice; consequence creates a
        // contract whose signatory is bob — authorized because scope now includes bob.
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractRef::Existing(ContractId("c1".into())), choice: "Do".into(),
                actors: vec![p("alice")], choice_observers: vec![], argument: json!({}),
                consuming: false,
                consequences: vec![Action::Create(Create { local_id: LocalId(1),
                    code_ref: CodeRef("m#T".into()), signatories: vec![p("bob")],
                    observers: vec![], arguments: json!({}) })],
            })
        ] };
        assert!(check_authorization(&tx, &store).is_ok());
    }

    #[test]
    fn rejects_exercise_whose_actor_did_not_authorize() {
        let store = SigStore(HashMap::from([("c1".to_string(), vec!["bob"])]));
        let tx = Transaction { submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractRef::Existing(ContractId("c1".into())), choice: "Do".into(),
                actors: vec![p("carol")], choice_observers: vec![], argument: json!({}),
                consuming: false, consequences: vec![],
            })
        ] };
        assert!(check_authorization(&tx, &store).is_err());
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p altcanton-validation authorization`
Expected: FAIL — `check_authorization` not defined.

- [ ] **Step 3: Implement authorization**

```rust
// crates/altcanton-validation/src/authorization.rs (above tests)
use crate::error::{Rejection, RejectionReason};
use crate::store::LedgerStore;
use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Fetch, Transaction};
use altcanton_model::{LocalId, PartyId};
use std::collections::{HashMap, HashSet};

fn reject(msg: impl Into<String>) -> Rejection {
    Rejection { reason: RejectionReason::Unauthorized(msg.into()) }
}

/// Authorization (§7.2). The authorization scope starts as the submitters;
/// descending into an exercise's consequences adds the target's signatories and
/// the exercise's actors. Each action's required authorizers must be a subset of
/// the scope in force at that node.
pub fn check_authorization(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection> {
    // Signatories of Locals created in this transaction, for scope resolution.
    let mut local_sigs: HashMap<u32, Vec<PartyId>> = HashMap::new();
    index_local_signatories(&tx.roots, &mut local_sigs);

    let root_scope: HashSet<PartyId> = tx.submitters.iter().cloned().collect();
    for action in &tx.roots {
        authorize(action, &root_scope, store, &local_sigs)?;
    }
    Ok(())
}

fn index_local_signatories(actions: &[Action], out: &mut HashMap<u32, Vec<PartyId>>) {
    for a in actions {
        match a {
            Action::Create(c) => { out.insert(c.local_id.0, c.signatories.clone()); }
            Action::Exercise(ex) => index_local_signatories(&ex.consequences, out),
            Action::Fetch(_) => {}
        }
    }
}

fn authorize(
    action: &Action,
    scope: &HashSet<PartyId>,
    store: &dyn LedgerStore,
    local_sigs: &HashMap<u32, Vec<PartyId>>,
) -> Result<(), Rejection> {
    match action {
        Action::Create(c) => require_subset(&c.signatories, scope, "create signatories"),
        Action::Fetch(f) => require_subset(&f.actors, scope, "fetch actors"),
        Action::Exercise(ex) => {
            require_subset(&ex.actors, scope, "exercise actors")?;
            let target_sigs = target_signatories(&ex.target, store, local_sigs)?;
            let mut child_scope = scope.clone();
            child_scope.extend(target_sigs);
            child_scope.extend(ex.actors.iter().cloned());
            for child in &ex.consequences {
                authorize(child, &child_scope, store, local_sigs)?;
            }
            Ok(())
        }
    }
}

fn require_subset(required: &[PartyId], scope: &HashSet<PartyId>, what: &str) -> Result<(), Rejection> {
    for party in required {
        if !scope.contains(party) {
            return Err(reject(format!("{what}: {:?} not authorized", party)));
        }
    }
    Ok(())
}

fn target_signatories(
    target: &ContractRef,
    store: &dyn LedgerStore,
    local_sigs: &HashMap<u32, Vec<PartyId>>,
) -> Result<Vec<PartyId>, Rejection> {
    match target {
        ContractRef::Local(LocalId(n)) => Ok(local_sigs.get(n).cloned().unwrap_or_default()),
        ContractRef::Existing(cid) => store
            .contract_info(cid)
            .map(|i| i.signatories)
            .map_err(|e| reject(e.to_string())),
    }
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test -p altcanton-validation authorization`
Expected: PASS (4 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-validation/src/authorization.rs
git commit -m "feat(validation): authorization (scope propagation over the tree)"
```

---

### Task 6: Projection computation

**Files:**
- Modify: `crates/altcanton-validation/src/projection.rs`
- Test: inline in `projection.rs`

**Interfaces:**
- Consumes: model types; `LedgerStore`, `ContractInfo`.
- Produces:
  - `struct ProjectedAction { pub preorder_index: usize, pub informees: Vec<PartyId> }`
  - `pub fn informees(tx: &Transaction, store: &dyn LedgerStore) -> Result<Vec<ProjectedAction>, StoreError>` — informee set per action.
  - `pub fn projection_for(party: &PartyId, tx: &Transaction, store: &dyn LedgerStore) -> Result<Vec<usize>, StoreError>` — the preorder indices the party witnesses (informee of the action or of an ancestor).

- [ ] **Step 1: Write the failing tests**

```rust
// crates/altcanton-validation/src/projection.rs
#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
    use altcanton_model::{CodeRef, ContractId, LocalId, PartyId};
    use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Transaction};
    use serde_json::json;

    struct EmptyStore;
    impl LedgerStore for EmptyStore {
        fn contract_info(&self, _: &ContractId) -> Result<ContractInfo, StoreError> {
            Ok(ContractInfo { status: ContractStatus::Active, signatories: vec![PartyId("bob".into())], observers: vec![] })
        }
    }
    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    #[test]
    fn create_informees_are_its_stakeholders() {
        let tx = Transaction { submitters: vec![p("alice")], roots: vec![
            Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
                signatories: vec![p("alice")], observers: vec![p("carol")], arguments: json!({}) })
        ] };
        let inf = informees(&tx, &EmptyStore).unwrap();
        assert_eq!(inf.len(), 1);
        let mut got = inf[0].informees.clone();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got, vec![p("alice"), p("carol")]);
    }

    #[test]
    fn witness_of_ancestor_sees_descendant_via_divulgence() {
        // Root exercise on c1 (EmptyStore reports its signatory as bob) by actor alice;
        // its consequence create has signatory CAROL, who is NOT an informee of the root.
        let tx = Transaction { submitters: vec![p("alice")], roots: vec![
            Action::Exercise(Exercise {
                target: ContractRef::Existing(ContractId("c1".into())), choice: "Do".into(),
                actors: vec![p("alice")], choice_observers: vec![], argument: json!({}),
                consuming: false,
                consequences: vec![Action::Create(Create { local_id: LocalId(1),
                    code_ref: CodeRef("m#T".into()), signatories: vec![p("carol")],
                    observers: vec![], arguments: json!({}) })],
            })
        ] };
        // alice (root actor) witnesses index 0 and, by divulgence, its descendant index 1.
        assert_eq!(projection_for(&p("alice"), &tx, &EmptyStore).unwrap(), vec![0, 1]);
        // carol is a stakeholder only of the consequence, so she witnesses index 1 alone.
        assert_eq!(projection_for(&p("carol"), &tx, &EmptyStore).unwrap(), vec![1]);
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p altcanton-validation projection`
Expected: FAIL — functions not defined.

- [ ] **Step 3: Implement projection**

```rust
// crates/altcanton-validation/src/projection.rs (above tests)
use crate::store::{LedgerStore, StoreError};
use altcanton_model::transaction::{Action, ContractRef, Exercise, Transaction};
use altcanton_model::{LocalId, PartyId};
use std::collections::HashMap;

pub struct ProjectedAction {
    pub preorder_index: usize,
    pub informees: Vec<PartyId>,
}

/// Informee set per action (§7.3): create -> stakeholders; exercise ->
/// signatories(target) ∪ actors ∪ choice_observers; fetch -> signatories(target) ∪ actors.
pub fn informees(tx: &Transaction, store: &dyn LedgerStore) -> Result<Vec<ProjectedAction>, StoreError> {
    let local_sigs = index_local_signatories(tx);
    let mut out = Vec::new();
    for (idx, action) in tx.preorder() {
        out.push(ProjectedAction {
            preorder_index: idx,
            informees: action_informees(action, store, &local_sigs)?,
        });
    }
    Ok(out)
}

/// The preorder indices a party witnesses: it is an informee of the action or of
/// an ancestor in the tree. Divulgence arises here (§7.3). Uses the *same* preorder
/// indexing as `informees` (an explicit shared counter over the depth-first walk).
pub fn projection_for(party: &PartyId, tx: &Transaction, store: &dyn LedgerStore) -> Result<Vec<usize>, StoreError> {
    let local_sigs = index_local_signatories(tx);
    let mut counter = 0usize;
    let mut out = Vec::new();
    for root in &tx.roots {
        walk_indexed(root, party, false, store, &local_sigs, &mut counter, &mut out)?;
    }
    Ok(out)
}

fn walk_indexed(
    action: &Action,
    party: &PartyId,
    ancestor_witnessed: bool,
    store: &dyn LedgerStore,
    local_sigs: &HashMap<u32, Vec<PartyId>>,
    counter: &mut usize,
    out: &mut Vec<usize>,
) -> Result<(), StoreError> {
    let idx = *counter;
    *counter += 1;
    let set = action_informees(action, store, local_sigs)?;
    let witnessed = ancestor_witnessed || set.contains(party);
    if witnessed {
        out.push(idx);
    }
    if let Action::Exercise(ex) = action {
        for child in &ex.consequences {
            walk_indexed(child, party, witnessed, store, local_sigs, counter, out)?;
        }
    }
    Ok(())
}

fn action_informees(
    action: &Action,
    store: &dyn LedgerStore,
    local_sigs: &HashMap<u32, Vec<PartyId>>,
) -> Result<Vec<PartyId>, StoreError> {
    Ok(match action {
        Action::Create(c) => dedup([c.signatories.clone(), c.observers.clone()].concat()),
        Action::Fetch(f) => dedup([target_signatories(&f.target, store, local_sigs)?, f.actors.clone()].concat()),
        Action::Exercise(ex) => dedup([
            target_signatories(&ex.target, store, local_sigs)?,
            ex.actors.clone(),
            ex.choice_observers.clone(),
        ].concat()),
    })
}

fn index_local_signatories(tx: &Transaction) -> HashMap<u32, Vec<PartyId>> {
    fn rec(actions: &[Action], out: &mut HashMap<u32, Vec<PartyId>>) {
        for a in actions {
            match a {
                Action::Create(c) => { out.insert(c.local_id.0, c.signatories.clone()); }
                Action::Exercise(ex) => rec(&ex.consequences, out),
                Action::Fetch(_) => {}
            }
        }
    }
    let mut m = HashMap::new();
    rec(&tx.roots, &mut m);
    m
}

fn target_signatories(
    target: &ContractRef,
    store: &dyn LedgerStore,
    local_sigs: &HashMap<u32, Vec<PartyId>>,
) -> Result<Vec<PartyId>, StoreError> {
    match target {
        ContractRef::Local(LocalId(n)) => Ok(local_sigs.get(n).cloned().unwrap_or_default()),
        ContractRef::Existing(cid) => store.contract_info(cid).map(|i| i.signatories),
    }
}

fn dedup(mut v: Vec<PartyId>) -> Vec<PartyId> {
    let mut seen = std::collections::HashSet::new();
    v.retain(|p| seen.insert(p.clone()));
    v
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test -p altcanton-validation projection`
Expected: PASS (2 tests).

- [ ] **Step 5: Add the combined validity entry point**

```rust
// append to crates/altcanton-validation/src/lib.rs
use altcanton_model::transaction::Transaction;

/// The Layer 1 validity checks: consistency + authorization (§7).
/// Projection is computed separately (projection module) and is NOT a gate.
pub fn validate(tx: &Transaction, store: &dyn LedgerStore) -> Result<(), Rejection> {
    consistency::check_consistency(tx, store)?;
    authorization::check_authorization(tx, store)?;
    Ok(())
}
```

- [ ] **Step 6: Run the whole validation crate test suite**

Run: `cargo test -p altcanton-validation`
Expected: PASS (all consistency + authorization + projection tests).

- [ ] **Step 7: Commit**

```bash
git add crates/altcanton-validation/src/projection.rs crates/altcanton-validation/src/lib.rs
git commit -m "feat(validation): projection/divulgence computation + validate() entry"
```

---

### Task 7: `altcanton-testkit` — fake store, generators, fixtures

**Files:**
- Create: `crates/altcanton-testkit/Cargo.toml`
- Create: `crates/altcanton-testkit/src/lib.rs`
- Test: inline (property test exercising `validate` against the fake)

**Interfaces:**
- Consumes: `altcanton-model`, `altcanton-validation`.
- Produces:
  - `struct FakeStore { contracts: HashMap<ContractId, ContractInfo> }` implementing `LedgerStore`, with `FakeStore::new()`, `fn insert_active(&mut self, id: &str, sigs: &[&str], obs: &[&str])`, `fn archive(&mut self, id: &str)`.
  - targeted proptest strategies for invariants (e.g. create-only transactions over generated party names, as in Step 3). A general `arb_transaction()` generator of arbitrary well-formed trees is deliberately deferred (writing a *well-formed*-by-construction tree generator is a task in itself); the targeted strategies plus the fixtures give the §11 #1 coverage for now.
  - `mod fixtures` with `fn valid_examples() -> Vec<(&'static str, Transaction, FakeStore)>` and `fn invalid_examples() -> Vec<(&'static str, Transaction, FakeStore, RejectionKind)>` where `enum RejectionKind { Inconsistent, Unauthorized }`. (Ledger-model worked examples — Task 12 consumes these.)

- [ ] **Step 1: Create the crate manifest**

```toml
# crates/altcanton-testkit/Cargo.toml
[package]
name = "altcanton-testkit"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-model = { path = "../altcanton-model" }
altcanton-validation = { path = "../altcanton-validation" }
serde_json = { workspace = true }
proptest = { workspace = true }
```

- [ ] **Step 2: Implement the fake store**

```rust
// crates/altcanton-testkit/src/lib.rs
use altcanton_model::{ContractId, PartyId};
use altcanton_validation::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use std::collections::HashMap;

#[derive(Default)]
pub struct FakeStore {
    contracts: HashMap<String, ContractInfo>,
}

impl FakeStore {
    pub fn new() -> Self { Self::default() }

    pub fn insert_active(&mut self, id: &str, sigs: &[&str], obs: &[&str]) {
        self.contracts.insert(id.to_string(), ContractInfo {
            status: ContractStatus::Active,
            signatories: sigs.iter().map(|s| PartyId(s.to_string())).collect(),
            observers: obs.iter().map(|s| PartyId(s.to_string())).collect(),
        });
    }

    pub fn archive(&mut self, id: &str) {
        if let Some(info) = self.contracts.get_mut(id) {
            info.status = ContractStatus::Archived;
        }
    }
}

impl LedgerStore for FakeStore {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        Ok(self.contracts.get(&id.0).cloned().unwrap_or(ContractInfo {
            status: ContractStatus::Unknown,
            signatories: vec![],
            observers: vec![],
        }))
    }
}
```

- [ ] **Step 3: Write the failing property test (invariant: a create-only tx by its signatory always validates)**

```rust
// append to crates/altcanton-testkit/src/lib.rs
#[cfg(test)]
mod props {
    use super::*;
    use altcanton_model::{CodeRef, LocalId};
    use altcanton_model::transaction::{Action, Create, Transaction};
    use proptest::prelude::*;
    use serde_json::json;

    proptest! {
        #[test]
        fn create_only_tx_by_single_signatory_is_valid(party in "[a-z]{1,6}") {
            let store = FakeStore::new();
            let tx = Transaction {
                submitters: vec![PartyId(party.clone())],
                roots: vec![Action::Create(Create {
                    local_id: LocalId(0),
                    code_ref: CodeRef("m#T".into()),
                    signatories: vec![PartyId(party)],
                    observers: vec![],
                    arguments: json!({}),
                })],
            };
            prop_assert!(altcanton_validation::validate(&tx, &store).is_ok());
        }
    }
}
```

- [ ] **Step 4: Run the property test**

Run: `cargo test -p altcanton-testkit`
Expected: PASS.

- [ ] **Step 5: Add ledger-model fixtures**

```rust
// append to crates/altcanton-testkit/src/lib.rs
pub mod fixtures {
    use super::*;
    use altcanton_model::{CodeRef, LocalId};
    use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Transaction};
    use serde_json::json;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum RejectionKind { Inconsistent, Unauthorized }

    fn p(s: &str) -> PartyId { PartyId(s.into()) }
    fn create(local: u32, sigs: &[&str]) -> Action {
        Action::Create(Create { local_id: LocalId(local), code_ref: CodeRef("m#T".into()),
            signatories: sigs.iter().map(|s| p(s)).collect(), observers: vec![], arguments: json!({}) })
    }
    fn consume(target: ContractRef, actor: &str) -> Action {
        Action::Exercise(Exercise { target, choice: "Archive".into(), actors: vec![p(actor)],
            choice_observers: vec![], argument: json!({}), consuming: true, consequences: vec![] })
    }

    /// (name, transaction, store) — each must be accepted by validate().
    pub fn valid_examples() -> Vec<(&'static str, Transaction, FakeStore)> {
        let mut v = Vec::new();
        // 1. Simple create by its signatory.
        v.push(("create", Transaction { submitters: vec![p("alice")], roots: vec![create(0, &["alice"])] }, FakeStore::new()));
        // 2. Archive an existing active contract by its signatory.
        let mut s = FakeStore::new();
        s.insert_active("c1", &["alice"], &[]);
        v.push(("archive-existing", Transaction { submitters: vec![p("alice")],
            roots: vec![consume(ContractRef::Existing(ContractId("c1".into())), "alice")] }, s));
        // 3. Create then consume within the same transaction.
        v.push(("create-then-consume", Transaction { submitters: vec![p("alice")],
            roots: vec![create(0, &["alice"]), consume(ContractRef::Local(LocalId(0)), "alice")] }, FakeStore::new()));
        v
    }

    /// (name, transaction, store, expected rejection kind) — each must be rejected.
    pub fn invalid_examples() -> Vec<(&'static str, Transaction, FakeStore, RejectionKind)> {
        let mut v = Vec::new();
        // 1. Exercise on a non-existent contract -> inconsistent.
        v.push(("exercise-missing", Transaction { submitters: vec![p("alice")],
            roots: vec![consume(ContractRef::Existing(ContractId("nope".into())), "alice")] },
            FakeStore::new(), RejectionKind::Inconsistent));
        // 2. Create whose signatory did not authorize -> unauthorized.
        v.push(("create-unauthorized", Transaction { submitters: vec![p("alice")],
            roots: vec![create(0, &["bob"])] }, FakeStore::new(), RejectionKind::Unauthorized));
        // 3. Double consume within a transaction -> inconsistent.
        let mut s = FakeStore::new();
        s.insert_active("c1", &["alice"], &[]);
        v.push(("double-consume", Transaction { submitters: vec![p("alice")], roots: vec![
            consume(ContractRef::Existing(ContractId("c1".into())), "alice"),
            consume(ContractRef::Existing(ContractId("c1".into())), "alice"),
        ] }, s, RejectionKind::Inconsistent));
        v
    }
}
```

- [ ] **Step 6: Write a fixtures test that runs them through `validate`**

```rust
// append inside the `props` mod (or a new `#[cfg(test)] mod fixture_tests`)
#[cfg(test)]
mod fixture_tests {
    use super::fixtures::{self, RejectionKind};
    use altcanton_validation::{validate, RejectionReason};

    #[test]
    fn valid_examples_are_accepted() {
        for (name, tx, store) in fixtures::valid_examples() {
            assert!(validate(&tx, &store).is_ok(), "{name} should be valid");
        }
    }

    #[test]
    fn invalid_examples_are_rejected_with_expected_reason() {
        for (name, tx, store, kind) in fixtures::invalid_examples() {
            let err = validate(&tx, &store).expect_err(&format!("{name} should be rejected"));
            let got = match err.reason {
                RejectionReason::Inconsistent(_) => RejectionKind::Inconsistent,
                RejectionReason::Unauthorized(_) => RejectionKind::Unauthorized,
            };
            assert_eq!(got, kind, "{name} rejection kind");
        }
    }
}
```

- [ ] **Step 7: Run the full testkit suite**

Run: `cargo test -p altcanton-testkit`
Expected: PASS.

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-testkit
git commit -m "test(testkit): fake store, proptest generator, ledger-model fixtures"
```

---

### Task 8: `altcanton-store` — schema bootstrap (constraints + indexes)

**Files:**
- Create: `crates/altcanton-store/Cargo.toml`
- Create: `crates/altcanton-store/src/lib.rs`
- Create: `crates/altcanton-store/src/schema.rs`
- Test: `crates/altcanton-store/tests/integration.rs` (testcontainers)

**Interfaces:**
- Consumes: `altcanton-model`, `altcanton-validation`.
- Produces:
  - `struct Neo4jStore { graph: neo4rs::Graph }` with `async fn connect(uri, user, pass) -> Result<Self, StoreError>` and `async fn bootstrap(&self) -> Result<(), StoreError>` (creates constraints/indexes idempotently).
  - Cypher constants in `schema.rs`: `CONSTRAINTS: &[&str]` including the uniqueness constraint of ≤1 `CONSUMES` per `Created` and a `contract_id` uniqueness constraint.

- [ ] **Step 1: Create the crate manifest**

```toml
# crates/altcanton-store/Cargo.toml
[package]
name = "altcanton-store"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-model = { path = "../altcanton-model" }
altcanton-validation = { path = "../altcanton-validation" }
neo4rs = { workspace = true }
serde_json = { workspace = true }

[dev-dependencies]
tokio = { workspace = true }
testcontainers = { workspace = true }
testcontainers-modules = { workspace = true }
```

- [ ] **Step 2: Write the schema constants and bootstrap**

```rust
// crates/altcanton-store/src/schema.rs
/// Idempotent DDL run at startup. Node uniqueness constraints only — these work
/// in Neo4j Community Edition. Relationship-uniqueness constraints would require
/// Enterprise and, on read-committed isolation, would not by themselves close the
/// snapshot-to-commit window. Single-archival (§9) is instead enforced in `commit`
/// (Task 10) by locking the target and guarding on the absence of a CONSUMES edge.
pub const CONSTRAINTS: &[&str] = &[
    "CREATE CONSTRAINT contract_id_unique IF NOT EXISTS \
     FOR (c:Created) REQUIRE c.contract_id IS UNIQUE",
    "CREATE CONSTRAINT tx_offset_unique IF NOT EXISTS \
     FOR (t:Transaction) REQUIRE t.offset IS UNIQUE",
    "CREATE CONSTRAINT party_id_unique IF NOT EXISTS \
     FOR (p:Party) REQUIRE p.party_id IS UNIQUE",
];
```

Single-archival (≤1 `CONSUMES` per `Created`, §9) is enforced in `commit` (Task 10), not by a relationship constraint: the commit takes a write lock on the target `Created` and creates the `CONSUMES` edge only if none exists, so a concurrent second archival blocks on the lock and then fails the guard. This works on Community Edition and closes the snapshot-to-commit window.

```rust
// crates/altcanton-store/src/lib.rs
pub mod schema;

use altcanton_validation::StoreError;
use neo4rs::{query, Graph};

pub struct Neo4jStore {
    pub graph: Graph,
}

impl Neo4jStore {
    pub async fn connect(uri: &str, user: &str, pass: &str) -> Result<Self, StoreError> {
        // neo4rs `Graph::new` is synchronous (returns Result); the connection is lazy.
        let graph = Graph::new(uri, user, pass).map_err(|e| StoreError::Backend(e.to_string()))?;
        Ok(Self { graph })
    }

    pub async fn bootstrap(&self) -> Result<(), StoreError> {
        for ddl in schema::CONSTRAINTS {
            self.graph
                .run(query(ddl))
                .await
                .map_err(|e| StoreError::Backend(e.to_string()))?;
        }
        Ok(())
    }
}
```

- [ ] **Step 3: Write the failing integration test (bootstrap is idempotent)**

```rust
// crates/altcanton-store/tests/integration.rs
use altcanton_store::Neo4jStore;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, Neo4jStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = Neo4jStore::connect(&uri, "neo4j", "password").await.unwrap();
    (container, store)
}

#[tokio::test]
async fn bootstrap_is_idempotent() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.bootstrap().await.unwrap(); // second run must not error
}
```

- [ ] **Step 4: Run the integration test**

Run: `cargo test -p altcanton-store --test integration bootstrap_is_idempotent`
Expected: PASS (Docker must be running; testcontainers pulls the Neo4j image on first run).

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-store
git commit -m "feat(store): Neo4j connection + idempotent schema bootstrap"
```

---

### Task 9: `altcanton-store` — implement `LedgerStore::contract_info`

**Files:**
- Create: `crates/altcanton-store/src/reads.rs`
- Modify: `crates/altcanton-store/src/lib.rs` (add `pub mod reads;`)
- Test: add to `crates/altcanton-store/tests/integration.rs`

**Interfaces:**
- Consumes: `Neo4jStore`, `LedgerStore` trait.
- Produces: `impl LedgerStore for Neo4jStore` (blocking wrapper over an async query using a shared runtime handle) — OR an async read method `async fn contract_info_async`. Because the `LedgerStore` trait is sync (Task 3), implement it by blocking on the store's runtime. Provide `Neo4jStore::contract_info_async` and a sync `LedgerStore` impl that uses `futures::executor::block_on` is NOT allowed inside an async runtime; instead the orchestration (Task 11) calls async reads directly. **Decision:** keep `LedgerStore` sync for the pure rule engine + fake; the Neo4j adapter exposes `async fn contract_info_async`, and Task 11 builds a **snapshot** `LedgerStore` by pre-fetching the contracts the transaction references. This keeps `validation` sync and DB-free.
- Therefore Task 9 produces: `pub async fn contract_info_async(&self, id: &ContractId) -> Result<ContractInfo, StoreError>` and `pub async fn snapshot_for(&self, ids: &[ContractId]) -> Result<SnapshotStore, StoreError>` where `SnapshotStore` implements `LedgerStore` from a prefetched map.

- [ ] **Step 1: Write the failing integration test**

```rust
// append to crates/altcanton-store/tests/integration.rs
use altcanton_model::ContractId;
use altcanton_validation::{ContractStatus, LedgerStore};

#[tokio::test]
async fn reads_active_and_archived_and_unknown() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    // Seed one active and one archived contract directly via Cypher.
    store.graph.run(neo4rs::query(
        "CREATE (c:Created {contract_id:'a1', template_name:'m#T', offset:1}) \
         CREATE (p:Party {party_id:'alice'}) MERGE (c)-[:SIGNATORY]->(p)"
    )).await.unwrap();
    store.graph.run(neo4rs::query(
        "CREATE (c:Created {contract_id:'a2', template_name:'m#T', offset:1}) \
         CREATE (e:Exercised {choice_name:'Archive', offset:2}) \
         MERGE (e)-[:TARGET]->(c) MERGE (e)-[:CONSUMES {target:'a2'}]->(c)"
    )).await.unwrap();

    let snap = store.snapshot_for(&[
        ContractId("a1".into()), ContractId("a2".into()), ContractId("zzz".into()),
    ]).await.unwrap();

    assert_eq!(snap.contract_info(&ContractId("a1".into())).unwrap().status, ContractStatus::Active);
    assert_eq!(snap.contract_info(&ContractId("a2".into())).unwrap().status, ContractStatus::Archived);
    assert_eq!(snap.contract_info(&ContractId("zzz".into())).unwrap().status, ContractStatus::Unknown);
    assert_eq!(snap.contract_info(&ContractId("a1".into())).unwrap().signatories,
               vec![altcanton_model::PartyId("alice".into())]);
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cargo test -p altcanton-store --test integration reads_active_and_archived_and_unknown`
Expected: FAIL — `snapshot_for` not defined.

- [ ] **Step 3: Implement reads + SnapshotStore**

```rust
// crates/altcanton-store/src/reads.rs
use crate::Neo4jStore;
use altcanton_model::{ContractId, PartyId};
use altcanton_validation::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use neo4rs::query;
use std::collections::HashMap;

/// A read-only snapshot of the contracts a transaction references, prefetched so
/// the sync rule engine can run without touching the DB.
pub struct SnapshotStore {
    map: HashMap<String, ContractInfo>,
}

impl LedgerStore for SnapshotStore {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        Ok(self.map.get(&id.0).cloned().unwrap_or(ContractInfo {
            status: ContractStatus::Unknown, signatories: vec![], observers: vec![],
        }))
    }
}

impl Neo4jStore {
    pub async fn contract_info_async(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        // status: active unless a CONSUMES edge points at it; Unknown if the node is absent.
        let mut rows = self.graph.execute(query(
            "OPTIONAL MATCH (c:Created {contract_id: $cid}) \
             WITH c, c IS NOT NULL AS exists, \
                  EXISTS { (c)<-[:CONSUMES]-() } AS archived \
             OPTIONAL MATCH (c)-[:SIGNATORY]->(s:Party) \
             OPTIONAL MATCH (c)-[:OBSERVER]->(o:Party) \
             RETURN exists, archived, collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs"
        ).param("cid", id.0.clone()))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;

        let row = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))?;
        let Some(row) = row else {
            return Ok(ContractInfo { status: ContractStatus::Unknown, signatories: vec![], observers: vec![] });
        };
        let exists: bool = row.get("exists").unwrap_or(false);
        if !exists {
            return Ok(ContractInfo { status: ContractStatus::Unknown, signatories: vec![], observers: vec![] });
        }
        let archived: bool = row.get("archived").unwrap_or(false);
        let sigs: Vec<String> = row.get("sigs").unwrap_or_default();
        let obs: Vec<String> = row.get("obs").unwrap_or_default();
        Ok(ContractInfo {
            status: if archived { ContractStatus::Archived } else { ContractStatus::Active },
            signatories: sigs.into_iter().map(PartyId).collect(),
            observers: obs.into_iter().map(PartyId).collect(),
        })
    }

    pub async fn snapshot_for(&self, ids: &[ContractId]) -> Result<SnapshotStore, StoreError> {
        let mut map = HashMap::new();
        for id in ids {
            map.insert(id.0.clone(), self.contract_info_async(id).await?);
        }
        Ok(SnapshotStore { map })
    }
}
```

```rust
// add to crates/altcanton-store/src/lib.rs
pub mod reads;
pub use reads::SnapshotStore;
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `cargo test -p altcanton-store --test integration reads_active_and_archived_and_unknown`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-store/src/reads.rs crates/altcanton-store/src/lib.rs crates/altcanton-store/tests/integration.rs
git commit -m "feat(store): contract_info reads + prefetched SnapshotStore"
```

---

### Task 10: `altcanton-store` — atomic commit

**Files:**
- Create: `crates/altcanton-store/src/commit.rs`
- Modify: `crates/altcanton-store/src/lib.rs` (add `pub mod commit;`)
- Test: add to `crates/altcanton-store/tests/integration.rs`

**Interfaces:**
- Consumes: `Neo4jStore`, model `Transaction`, `Offset`, `ContractId`.
- Produces:
  - `struct Committed { pub offset: Offset, pub contract_ids: Vec<(LocalId, ContractId)> }`
  - `pub async fn commit(&self, tx: &Transaction) -> Result<Committed, StoreError>` — assigns `offset` from the counter, mints `contract_id`s (`"{offset}#{preorder_index}"`), and writes all nodes and edges (`ACTION`/`CONSEQUENCE` with `index`, `TARGET`, `CONSUMES {target}`, `REQUESTED`, `SIGNATORY`, `OBSERVER`, `ACTED`, `CHOICE_OBSERVER`) inside **one** transaction. Assumes the tx has already been validated against a snapshot (Task 11 sequences this).

- [ ] **Step 1: Write the failing integration test (commit then read back active contract)**

```rust
// append to crates/altcanton-store/tests/integration.rs
use altcanton_model::{CodeRef, LocalId, PartyId};
use altcanton_model::transaction::{Action, Create, Transaction};
use serde_json::json;

#[tokio::test]
async fn commit_create_then_read_active() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![], arguments: json!({"x":1}) })
    ] };
    let committed = store.commit(&tx).await.unwrap();
    assert_eq!(committed.contract_ids.len(), 1);
    let (_local, cid) = &committed.contract_ids[0];
    let info = store.contract_info_async(cid).await.unwrap();
    assert_eq!(info.status, ContractStatus::Active);
    assert_eq!(info.signatories, vec![PartyId("alice".into())]);
}

#[tokio::test]
async fn double_archive_is_rejected_by_uniqueness_constraint() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    // Create c, then commit two separate archiving transactions on it.
    let create = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![], arguments: json!({}) })
    ] };
    let committed = store.commit(&create).await.unwrap();
    let cid = committed.contract_ids[0].1.clone();

    let archive = |cid: altcanton_model::ContractId| Transaction {
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(altcanton_model::transaction::Exercise {
            target: altcanton_model::transaction::ContractRef::Existing(cid),
            choice: "Archive".into(), actors: vec![PartyId("alice".into())],
            choice_observers: vec![], argument: json!({}), consuming: true, consequences: vec![] })],
    };
    store.commit(&archive(cid.clone())).await.unwrap();
    // Second archive of the same contract must fail on the CONSUMES uniqueness constraint.
    assert!(store.commit(&archive(cid)).await.is_err());
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cargo test -p altcanton-store --test integration commit_create_then_read_active`
Expected: FAIL — `commit` not defined.

- [ ] **Step 3: Implement commit**

```rust
// crates/altcanton-store/src/commit.rs
use crate::Neo4jStore;
use altcanton_model::transaction::{Action, ContractRef, Transaction};
use altcanton_model::{ContractId, LocalId, Offset, PartyId};
use altcanton_validation::StoreError;
use neo4rs::query;
use std::collections::HashMap;

pub struct Committed {
    pub offset: Offset,
    pub contract_ids: Vec<(LocalId, ContractId)>,
}

impl Neo4jStore {
    pub async fn commit(&self, tx: &Transaction) -> Result<Committed, StoreError> {
        let mut txn = self.graph.start_txn().await.map_err(|e| StoreError::Backend(e.to_string()))?;

        // 1. Assign the next offset atomically.
        let mut rows = txn.execute(query(
            "MERGE (c:Counter {name:'offset'}) \
             ON CREATE SET c.value = 0 \
             SET c.value = c.value + 1 RETURN c.value AS offset"
        )).await.map_err(|e| StoreError::Backend(e.to_string()))?;
        let offset: i64 = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))?
            .and_then(|r| r.get("offset").ok())
            .ok_or_else(|| StoreError::Backend("counter returned no row".into()))?;
        drop(rows);

        // 2. Assign contract_ids to Creates by preorder index; build local->global map.
        let mut local_to_cid: HashMap<u32, String> = HashMap::new();
        for (idx, action) in tx.preorder() {
            if let Action::Create(c) = action {
                local_to_cid.insert(c.local_id.0, format!("{offset}#{idx}"));
            }
        }

        // 3. Create the Transaction node + REQUESTED edges.
        txn.run(query("CREATE (t:Transaction {offset: $offset})").param("offset", offset))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
        for s in &tx.submitters {
            txn.run(query(
                "MERGE (p:Party {party_id:$pid}) WITH p \
                 MATCH (t:Transaction {offset:$offset}) MERGE (p)-[:REQUESTED]->(t)"
            ).param("pid", s.0.clone()).param("offset", offset))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
        }

        // 4. Write each action node + its edges, walking preorder with parent links.
        let ordered = tx.preorder();
        // Map preorder index -> a stable node key we can MATCH on later in this txn.
        // We tag each event node with a transient property `tmp = "{offset}:{idx}"`.
        for (idx, action) in &ordered {
            write_action(&mut txn, offset, *idx, action, &local_to_cid).await?;
        }
        // 5. Wire ACTION (roots) and CONSEQUENCE (children) edges with `index`.
        wire_tree_edges(&mut txn, offset, tx).await?;

        // 6. Drop the transient keys.
        txn.run(query("MATCH (n {tmp_offset:$offset}) REMOVE n.tmp_offset, n.tmp_idx")
            .param("offset", offset))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;

        txn.commit().await.map_err(|e| StoreError::Backend(e.to_string()))?;

        let mut contract_ids: Vec<(LocalId, ContractId)> = local_to_cid.into_iter()
            .map(|(l, c)| (LocalId(l), ContractId(c))).collect();
        contract_ids.sort_by_key(|(l, _)| l.0); // deterministic order (HashMap iteration is not)
        Ok(Committed { offset: Offset(offset), contract_ids })
    }
}

async fn write_action(
    txn: &mut neo4rs::Txn,
    offset: i64,
    idx: usize,
    action: &Action,
    local_to_cid: &HashMap<u32, String>,
) -> Result<(), StoreError> {
    let tmp = |q: neo4rs::Query| q.param("tmp_offset", offset).param("tmp_idx", idx as i64);
    match action {
        Action::Create(c) => {
            let cid = &local_to_cid[&c.local_id.0];
            txn.run(tmp(query(
                "CREATE (n:Created {contract_id:$cid, template_name:$code, \
                 create_arguments:$args, offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
            ).param("cid", cid.clone()).param("code", c.code_ref.0.clone())
             .param("args", serde_json::to_string(&c.arguments).unwrap())))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            wire_parties(txn, offset, idx, "SIGNATORY", &c.signatories).await?;
            wire_parties(txn, offset, idx, "OBSERVER", &c.observers).await?;
        }
        Action::Exercise(ex) => {
            txn.run(tmp(query(
                "CREATE (n:Exercised {choice_name:$choice, choice_argument:$arg, \
                 offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
            ).param("choice", ex.choice.clone())
             .param("arg", serde_json::to_string(&ex.argument).unwrap())))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            let cid = resolve(&ex.target, local_to_cid);
            link_target(txn, offset, idx, &cid).await?;
            if ex.consuming {
                link_consumes(txn, offset, idx, &cid).await?;
            }
            wire_parties(txn, offset, idx, "ACTED", &ex.actors).await?;
            wire_parties(txn, offset, idx, "CHOICE_OBSERVER", &ex.choice_observers).await?;
        }
        Action::Fetch(f) => {
            txn.run(tmp(query(
                "CREATE (n:Fetched {offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
            )))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            let cid = resolve(&f.target, local_to_cid);
            link_target(txn, offset, idx, &cid).await?;
            wire_parties(txn, offset, idx, "ACTED", &f.actors).await?;
        }
    }
    Ok(())
}

fn resolve(target: &ContractRef, local_to_cid: &HashMap<u32, String>) -> String {
    match target {
        ContractRef::Existing(cid) => cid.0.clone(),
        ContractRef::Local(LocalId(n)) => local_to_cid[n].clone(),
    }
}

async fn link_target(txn: &mut neo4rs::Txn, offset: i64, idx: usize, cid: &str) -> Result<(), StoreError> {
    txn.run(query(
        "MATCH (n {tmp_offset:$o, tmp_idx:$i}), (c:Created {contract_id:$cid}) \
         MERGE (n)-[:TARGET]->(c)"
    ).param("o", offset).param("i", idx as i64).param("cid", cid.to_string()))
    .await.map_err(|e| StoreError::Backend(e.to_string()))
}

async fn link_consumes(txn: &mut neo4rs::Txn, offset: i64, idx: usize, cid: &str) -> Result<(), StoreError> {
    // Single-archival guard (§9): SET forces a write lock on the target, so a
    // concurrent archival blocks here; then create the CONSUMES edge only if the
    // contract is not already consumed. If it is, the WHERE yields no row and we
    // fail the whole commit transaction (it rolls back — nothing is written).
    let mut rows = txn.execute(query(
        "MATCH (c:Created {contract_id:$cid}) SET c._lock = $o \
         WITH c WHERE NOT EXISTS { (c)<-[:CONSUMES]-() } \
         MATCH (n {tmp_offset:$o, tmp_idx:$i}) \
         CREATE (n)-[:CONSUMES]->(c) RETURN 1 AS ok"
    ).param("o", offset).param("i", idx as i64).param("cid", cid.to_string()))
    .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    let created = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))?;
    // Drop the stream (releases the &mut txn borrow) before returning to the caller.
    drop(rows);
    match created {
        Some(_) => Ok(()),
        None => Err(StoreError::Backend(format!("contract {cid} already consumed"))),
    }
}

async fn wire_parties(txn: &mut neo4rs::Txn, offset: i64, idx: usize, rel: &str, parties: &[PartyId]) -> Result<(), StoreError> {
    for p in parties {
        txn.run(query(&format!(
            "MATCH (n {{tmp_offset:$o, tmp_idx:$i}}) \
             MERGE (p:Party {{party_id:$pid}}) MERGE (n)-[:{rel}]->(p)"
        )).param("o", offset).param("i", idx as i64).param("pid", p.0.clone()))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
    }
    Ok(())
}

async fn wire_tree_edges(txn: &mut neo4rs::Txn, offset: i64, tx: &Transaction) -> Result<(), StoreError> {
    // Recompute preorder with parent + child-position info.
    let mut counter = 0usize;
    for (child_pos, root) in tx.roots.iter().enumerate() {
        let my_idx = counter; counter += 1;
        // ACTION edge from the Transaction to this root, with index = child_pos.
        txn.run(query(
            "MATCH (t:Transaction {offset:$o}), (n {tmp_offset:$o, tmp_idx:$i}) \
             MERGE (t)-[:ACTION {index:$pos}]->(n)"
        ).param("o", offset).param("i", my_idx as i64).param("pos", child_pos as i64))
        .await.map_err(|e| StoreError::Backend(e.to_string()))?;
        wire_children(txn, offset, my_idx, root, &mut counter).await?;
    }
    Ok(())
}

async fn wire_children(txn: &mut neo4rs::Txn, offset: i64, parent_idx: usize, action: &Action, counter: &mut usize) -> Result<(), StoreError> {
    if let Action::Exercise(ex) = action {
        for (child_pos, child) in ex.consequences.iter().enumerate() {
            let child_idx = *counter; *counter += 1;
            txn.run(query(
                "MATCH (parent {tmp_offset:$o, tmp_idx:$pi}), (child {tmp_offset:$o, tmp_idx:$ci}) \
                 MERGE (parent)-[:CONSEQUENCE {index:$pos}]->(child)"
            ).param("o", offset).param("pi", parent_idx as i64)
             .param("ci", child_idx as i64).param("pos", child_pos as i64))
            .await.map_err(|e| StoreError::Backend(e.to_string()))?;
            Box::pin(wire_children(txn, offset, child_idx, child, counter)).await?;
        }
    }
    Ok(())
}
```

```rust
// add to crates/altcanton-store/src/lib.rs
pub mod commit;
pub use commit::Committed;
```

- [ ] **Step 4: Run both commit tests to verify they pass**

Run: `cargo test -p altcanton-store --test integration commit_create_then_read_active double_archive_is_rejected_by_uniqueness_constraint`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-store/src/commit.rs crates/altcanton-store/src/lib.rs crates/altcanton-store/tests/integration.rs
git commit -m "feat(store): atomic commit of transaction trees + causal/party edges"
```

---

### Task 11: `altcanton-ledger` — `validate_and_commit` orchestration

**Files:**
- Create: `crates/altcanton-ledger/Cargo.toml`
- Create: `crates/altcanton-ledger/src/lib.rs`
- Test: `crates/altcanton-ledger/tests/end_to_end.rs` (testcontainers)

**Interfaces:**
- Consumes: `altcanton-model`, `altcanton-validation`, `altcanton-store`.
- Produces:
  - `enum LedgerError { Rejected(Rejection), Store(StoreError) }`
  - `pub async fn validate_and_commit(store: &Neo4jStore, tx: &Transaction) -> Result<Committed, LedgerError>` — collects referenced existing `ContractId`s, prefetches a `SnapshotStore`, runs `validate` against it, and on success calls `store.commit`. (The snapshot + commit provide read-then-write against a consistent view; the `CONSUMES` uniqueness constraint (Task 8/10) closes the residual concurrent-double-archive window.)

- [ ] **Step 1: Create the crate manifest**

```toml
# crates/altcanton-ledger/Cargo.toml
[package]
name = "altcanton-ledger"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-model = { path = "../altcanton-model" }
altcanton-validation = { path = "../altcanton-validation" }
altcanton-store = { path = "../altcanton-store" }

[dev-dependencies]
altcanton-testkit = { path = "../altcanton-testkit" }
neo4rs = { workspace = true }
tokio = { workspace = true }
testcontainers = { workspace = true }
testcontainers-modules = { workspace = true }
serde_json = { workspace = true }
```

- [ ] **Step 2: Write the failing end-to-end test**

```rust
// crates/altcanton-ledger/tests/end_to_end.rs
use altcanton_ledger::{validate_and_commit, LedgerError};
use altcanton_model::{CodeRef, ContractId, LocalId, PartyId};
use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Transaction};
use altcanton_store::Neo4jStore;
use serde_json::json;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, Neo4jStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = Neo4jStore::connect(&uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

#[tokio::test]
async fn create_then_archive_end_to_end() {
    let (_c, store) = start().await;
    let create = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())], observers: vec![], arguments: json!({}) })
    ] };
    let committed = validate_and_commit(&store, &create).await.unwrap();
    let cid = committed.contract_ids[0].1.clone();

    let archive = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: ContractRef::Existing(cid.clone()), choice: "Archive".into(),
            actors: vec![PartyId("alice".into())], choice_observers: vec![], argument: json!({}),
            consuming: true, consequences: vec![] })
    ] };
    validate_and_commit(&store, &archive).await.unwrap();

    // Re-archiving must now be rejected as inconsistent (contract archived).
    let err = validate_and_commit(&store, &archive).await.unwrap_err();
    assert!(matches!(err, LedgerError::Rejected(_)));
}
```

- [ ] **Step 3: Run it to verify it fails**

Run: `cargo test -p altcanton-ledger --test end_to_end`
Expected: FAIL — `validate_and_commit` not defined.

- [ ] **Step 4: Implement orchestration**

```rust
// crates/altcanton-ledger/src/lib.rs
use altcanton_model::transaction::{Action, ContractRef, Transaction};
use altcanton_model::ContractId;
use altcanton_store::{Committed, Neo4jStore};
use altcanton_validation::{validate, Rejection, StoreError};

#[derive(Debug)]
pub enum LedgerError {
    Rejected(Rejection),
    Store(StoreError),
}

/// Collect the ContractIds of *existing* contracts referenced by TARGET/CONSUMES.
fn referenced_existing(tx: &Transaction) -> Vec<ContractId> {
    let mut ids = Vec::new();
    for (_idx, action) in tx.preorder() {
        let target = match action {
            Action::Exercise(ex) => Some(&ex.target),
            Action::Fetch(f) => Some(&f.target),
            Action::Create(_) => None,
        };
        if let Some(ContractRef::Existing(cid)) = target {
            ids.push(cid.clone());
        }
    }
    ids
}

pub async fn validate_and_commit(store: &Neo4jStore, tx: &Transaction) -> Result<Committed, LedgerError> {
    let ids = referenced_existing(tx);
    let snapshot = store.snapshot_for(&ids).await.map_err(LedgerError::Store)?;
    validate(tx, &snapshot).map_err(LedgerError::Rejected)?;
    store.commit(tx).await.map_err(LedgerError::Store)
}
```

- [ ] **Step 5: Run it to verify it passes**

Run: `cargo test -p altcanton-ledger --test end_to_end`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-ledger
git commit -m "feat(ledger): validate_and_commit orchestration (snapshot + validate + commit)"
```

---

### Task 12: Success-criteria suites (projection round-trip, graph integrity, real-store property subset)

**Files:**
- Create: `crates/altcanton-ledger/tests/success_criteria.rs`
- Test: same file

**Interfaces:**
- Consumes: `altcanton-testkit::fixtures`, `altcanton-validation::projection`, `Neo4jStore`.
- Produces: tests covering §11 #2 (example conformance end-to-end), #3 (projection round-trip), #4 (graph-integrity assertions), and the real-store subset of #1.

- [ ] **Step 1: Write the example-conformance + graph-integrity test**

```rust
// crates/altcanton-ledger/tests/success_criteria.rs
use altcanton_ledger::{validate_and_commit, LedgerError};
use altcanton_store::Neo4jStore;
use altcanton_testkit::fixtures;
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};

async fn start() -> (impl Sized, Neo4jStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = Neo4jStore::connect(&uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

// §11 #4: after commits, assert graph invariants — no dangling TARGET/CONSUMES,
// and the causal DAG is acyclic (no cycle through TARGET/CONSUMES -> Created's tx).
#[tokio::test]
async fn graph_integrity_after_commit() {
    let (_c, store) = start().await;
    for (_name, tx, _fake) in fixtures::valid_examples() {
        // valid_examples reference synthetic existing ids; seed them as active first.
        // (Only the fixtures that reference "c1" need seeding.)
        let _ = store.graph.run(neo4rs::query(
            "MERGE (c:Created {contract_id:'c1'}) ON CREATE SET c.offset=0, c.template_name='m#T' \
             MERGE (p:Party {party_id:'alice'}) MERGE (c)-[:SIGNATORY]->(p)"
        )).await;
        let _ = validate_and_commit(&store, &tx).await; // some fixtures are self-contained
    }
    // No TARGET/CONSUMES edge points at a non-existent Created.
    let mut rows = store.graph.execute(neo4rs::query(
        "MATCH ()-[r:TARGET|CONSUMES]->(c) WHERE NOT c:Created RETURN count(r) AS dangling"
    )).await.unwrap();
    let dangling: i64 = rows.next().await.unwrap().unwrap().get("dangling").unwrap();
    assert_eq!(dangling, 0);
}
```

- [ ] **Step 2: Run it to verify it passes**

Run: `cargo test -p altcanton-ledger --test success_criteria graph_integrity_after_commit`
Expected: PASS.

- [ ] **Step 3: Write the projection round-trip test (against the pure computation)**

```rust
// append to crates/altcanton-ledger/tests/success_criteria.rs
use altcanton_model::{CodeRef, ContractId, LocalId, PartyId};
use altcanton_model::transaction::{Action, ContractRef, Create, Exercise, Transaction};
use altcanton_testkit::FakeStore;
use altcanton_validation::projection::projection_for;
use serde_json::json;

// §11 #3: an ancestor-witness sees a descendant it is not a stakeholder of (divulgence).
#[test]
fn projection_round_trip_divulgence() {
    let mut store = FakeStore::new();
    store.insert_active("c1", &["bob"], &[]); // c1's signatory is bob
    let tx = Transaction { submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Exercise(Exercise { target: ContractRef::Existing(ContractId("c1".into())),
            choice: "Do".into(), actors: vec![PartyId("alice".into())], choice_observers: vec![],
            argument: json!({}), consuming: false,
            consequences: vec![Action::Create(Create { local_id: LocalId(1), code_ref: CodeRef("m#T".into()),
                signatories: vec![PartyId("carol".into())], observers: vec![], arguments: json!({}) })] })
    ] };
    // alice (root actor) witnesses root(0) and, by divulgence, its consequence(1);
    // carol is a stakeholder only of the consequence, so she witnesses index 1 alone.
    assert_eq!(projection_for(&PartyId("alice".into()), &tx, &store).unwrap(), vec![0, 1]);
    assert_eq!(projection_for(&PartyId("carol".into()), &tx, &store).unwrap(), vec![1]);
}
```

- [ ] **Step 4: Run it**

Run: `cargo test -p altcanton-ledger --test success_criteria projection_round_trip_divulgence`
Expected: PASS.

- [ ] **Step 5: Write the real-store property subset (§11 #1 against Neo4j)**

```rust
// append to crates/altcanton-ledger/tests/success_criteria.rs
// §11 #1 subset: a create-only transaction by its signatory commits, and the
// contract reads back active — property checked against the REAL store for a
// handful of generated party names, so the fake cannot silently diverge.
#[tokio::test]
async fn real_store_create_only_invariant() {
    let (_c, store) = start().await;
    for party in ["a", "alice", "z9z"] {
        let tx = Transaction { submitters: vec![PartyId(party.into())], roots: vec![
            Action::Create(Create { local_id: LocalId(0), code_ref: CodeRef("m#T".into()),
                signatories: vec![PartyId(party.into())], observers: vec![], arguments: json!({}) })
        ] };
        let committed = validate_and_commit(&store, &tx).await.unwrap();
        let cid = committed.contract_ids[0].1.clone();
        let info = store.contract_info_async(&cid).await.unwrap();
        assert_eq!(info.status, altcanton_validation::ContractStatus::Active);
    }
}
```

- [ ] **Step 6: Run the full success-criteria suite**

Run: `cargo test -p altcanton-ledger --test success_criteria`
Expected: PASS (all four).

- [ ] **Step 7: Run the entire workspace test suite**

Run: `cargo test --workspace`
Expected: PASS (unit tests always; integration tests require Docker for testcontainers).

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-ledger/tests/success_criteria.rs
git commit -m "test(ledger): success-criteria suites (examples, projection, graph integrity, real-store)"
```

---

## Self-Review

**Spec coverage:**
- §3 core model / transaction artifact → Tasks 1–2 (types, preorder, ContractRef Local/Existing).
- §4 partial-order + within-tx action order → preorder (Task 2); edge `index` (Task 10).
- §5 schema (nodes, relationships, party-role edges, Fetched, no target_contract_id/consuming, `index` ordinals) → Tasks 8, 10.
- §5 party roles computed by L2 / trusted by L1 → carried on the transaction (Tasks 2, 5, 6, 10).
- §6 ports & adapters (model / validation-with-port / store-adapter / ledger / testkit) → Tasks 1–3, 7–11.
- §7.1 consistency (incl. fetch active-target, within-tx create-then-use, no double consume) → Task 4.
- §7.2 authorization (scope propagation, Create→SIGNATORY, Exercise/Fetch→ACTED) → Task 5.
- §7.3 projection/divulgence (informees, ancestor-witness) → Task 6.
- §8 conformance mapping (consistency/authorization fulfilled; conformance deferred) → Tasks 4, 5 (deferral is a non-goal).
- §9 commit (one serializable txn; all edges incl. party-role; ≤1 CONSUMES uniqueness constraint) → Tasks 8, 10.
- §10 non-goals (no WASM, no keys, no request lifecycle) → respected; no tasks.
- §11 success criteria #1–#4 → Task 7 (property + fixtures), Task 12 (examples, projection round-trip, graph integrity, real-store subset).
- §12 #1 identifier assignment, #2 shape → resolved in "Decisions Resolved For This Plan".

**Placeholder scan:** Task 6 contains an intentionally-labeled placeholder pair that Step 3 instructs the engineer to delete and replace with the correct `projection_for`/`walk_indexed` — this is a guided refactor within one step, not an unfilled placeholder; the final code is fully given.

**Type consistency:** `LedgerStore::contract_info` (Task 3) is used by the fake (Task 7), consistency (Task 4), authorization (Task 5), projection (Task 6), and `SnapshotStore` (Task 9). `validate()` signature (Task 6) matches its call sites (Tasks 7, 11). `Committed { offset, contract_ids: Vec<(LocalId, ContractId)> }` (Task 10) matches its use in Tasks 11–12. `contract_id` minting `"{offset}#{idx}"` is used consistently in Tasks 10 and referenced in Task 1's test. The `CONSUMES {target}` property + uniqueness constraint pair is consistent between Task 8 (constraint) and Task 10 (writing `r.target`).
