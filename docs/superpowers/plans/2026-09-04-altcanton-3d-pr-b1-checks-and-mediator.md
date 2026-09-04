# 3d PR B1 — the recipient's checks and the mediator in-process

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Wire §9's eight checks into one recipient pipeline that enforces their order, run the mediator inside the synchronizer binary, and move the apply path onto `ReasonCode` — without changing one byte on the wire.

**Architecture:** Every piece B1 needs already exists and has tests; none of it has a caller. B1 supplies the callers. A new `altcanton-participant::confirm` module runs the eight checks over a `ViewEnvelope` in the order §9 fixes. `altcanton-sync::mediator` gains a `run` loop that subscribes under §13's reserved identifier, calls `check_tree`, drives an `Aggregator` per transaction, and submits the verdict. Nothing sends a `ViewEnvelope` yet — the submission service still broadcasts a whole `Transaction` — so B1's tests construct requests directly, and B2 makes the participant produce them.

**Tech Stack:** Rust 1.97.1 (pinned), tokio, tonic, prost, neo4rs, testcontainers.

**Spec:** `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`. Read §3A first — it says what already landed. Then §9, §10, §11, §13 and §19 points 7 to 10.

## Global Constraints

- **The pin is exact.** `rust-toolchain.toml` names `1.97.1`. Do not bump it.
- **No new dependency** without asking the pilot first. B1 needs none.
- **`cargo fmt` is not a gate.** Never reformat an existing line. Write a new line in the style of the file it joins.
- **The suite runs in six groups, never one command.** Four need Docker, and two Docker groups at once produce `WaitContainer(StartupTimeout)` failures that read like code faults:

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
just test-contracts
```

- **Sum the counts with a whole-line pattern:** `grep -oE '^test result: ok\. [0-9]+ passed'`. An `awk` field split undercounts.
- **Check every run for an inflated sum.** `grep 'test result' <log> | grep -v '0 filtered out'` must come back empty. A child test binary printing its own result line is how 325 once read where the truth was 323.
- **Lint gate:** `just lint` exits 0 with exactly seven pre-existing warning locations. Add none. `altcanton-sync`'s own gate is `cargo clippy -p altcanton-sync -- -D warnings`, **without** `--all-targets`.
- **A crate's own `--lib` unit tests cannot use `altcanton-testkit`**, which depends on `altcanton-validation`; that builds two copies of the crate and the traits stop matching. Put such tests under `tests/` as a separate compilation unit. `consistency.rs` and `locks.rs` set the precedent of a local fake.
- **Prove every new assertion can fail.** Break the line it guards, watch that test and no neighbour go red, restore. A test that cannot fail proves nothing.

## New source files this plan creates

CLAUDE.md forbids creating source modules without the pilot's approval. This plan creates **one**: `crates/altcanton-participant/src/confirm.rs`. **Get the pilot's yes before Task 3.** Test files under `tests/` need no approval.

**It goes in `altcanton-participant` and not in `altcanton-view`, and the dependency graph is why.** The pipeline needs an `Interpreter` for check 3. `altcanton-view` depends on `altcanton-model`, `altcanton-validation` and `altcanton-store`, and **not** on `altcanton-execution`, so putting it there adds an inter-crate dependency and pulls the wasm host into the crate that owns the store. `altcanton-participant` already depends on both, for the submission service. B2's two-phase apply loop lives in that crate's `run.rs` too, so the caller and the callee stay together.

## File Structure

| File | Responsibility |
|---|---|
| `crates/altcanton-validation/src/locks.rs` | Modify: check 8 stops propagating a store error as `Conflict` |
| `crates/altcanton-validation/src/grounding.rs` | Modify: check 6 stops propagating a store error as `Grounding` |
| `crates/altcanton-validation/src/checks.rs` | Modify: check 7 stops propagating a store error as `Informees` |
| `crates/altcanton-view/src/pipeline.rs` | Modify: `ApplyOutcome::Rejected` carries `ViewRejection` |
| `crates/altcanton-participant/src/confirm.rs` | Create: §9's eight checks, in §9's order, over one envelope |
| `crates/altcanton-participant/src/main.rs` | Modify: declare the new module |
| `crates/altcanton-sync/src/config.rs` | Modify: §13's four settings |
| `crates/altcanton-sync/src/mediator.rs` | Modify: the `run` loop that drives `Aggregator` |
| `crates/altcanton-sync/src/main.rs` | Modify: spawn the mediator beside the sequencer |

---

### Task 1: A store failure stops the node, in checks 6, 7 and 8

§19 point 8. `check_view_conflict` reads the store to learn which consumed contracts this participant holds, and reports `ReasonCode::Conflict` when that read fails. Nothing conflicted; the store broke. A local fault must not reach the wire as a verdict reason.

**The defect is not check 8's alone, and §19 point 8 named only check 8.** The plan-verification pass found at least two more:

- `grounding.rs:133` maps a `StoreError` into `ViewRejection::new(ReasonCode::Grounding, ...)`, so a broken store makes this participant tell the mediator that a party's authority is ungrounded.
- `checks.rs:111` maps the error from `action_roles` into `ReasonCode::Informees`, and `action_roles` reads through a `LedgerStore`.

**Both are worse than check 8's version**, because grounding and informee rejections read as real faults of the transaction rather than of the node, and §18's third accept rests on the informee check meaning what it says.

**So Task 1 is a sweep, not two spot fixes.** Audit every one of the eight checks that takes a `&dyn LedgerStore` — checks 4, 6, 7 and 8 — and for each ask whether a `StoreError` can reach a `ViewRejection`. Note that `checks.rs:70` and `:80` map a `Rejection` rather than a `StoreError`, and those are genuine rejections that must stay. **Report what the audit found before changing anything**: if the count is larger than three, that is worth the pilot knowing, because §19 point 8 was decided on the belief that this was one function's local wart.

**Files:**
- Modify: `crates/altcanton-validation/src/locks.rs:91-110`
- Modify: `crates/altcanton-validation/src/grounding.rs:68-70` and `:133`
- Modify: `crates/altcanton-validation/src/checks.rs:91-111`, and check 4 if the audit finds it
- Test: `crates/altcanton-validation/tests/locks.rs`, `tests/grounding.rs`, `tests/checks.rs`

**Interfaces:**
- Consumes: nothing from earlier tasks.
- Produces: three signatures Task 3 calls, each letting `StoreError` leave through `?`:
  - `check_view_conflict(v: &View, locks: &LockRegistry, root: Hash, store: &dyn LedgerStore) -> Result<Result<(), ViewRejection>, StoreError>`
  - `check_envelope_grounding(env: &ViewEnvelope, hosted: &BTreeSet<PartyId>, store: &dyn LedgerStore) -> Result<Result<(), ViewRejection>, StoreError>`
  - `check_view_informees(v: &View, subtree: &Action, store: &dyn LedgerStore) -> Result<Result<(), ViewRejection>, StoreError>`

- [ ] **Step 1: Write the failing test**

Add to `crates/altcanton-validation/tests/locks.rs`. `FailingStore` is local to the test file, per the crate's own precedent.

```rust
struct FailingStore;

impl LedgerStore for FailingStore {
    fn contract_info(&self, _id: &ContractId) -> Result<ContractInfo, StoreError> {
        Err(StoreError::Backend("neo4j is down".into()))
    }
}

#[test]
fn a_store_failure_in_check_eight_is_a_store_error_and_not_a_conflict() {
    let view = one_consuming_exercise();
    let locks = LockRegistry::new();
    let err = check_view_conflict(&view, &locks, Hash([7; 32]), &FailingStore)
        .expect_err("a broken store must not be reported as a view rejection");
    assert!(matches!(err, StoreError::Backend(ref m) if m == "neo4j is down"));
}
```

- [ ] **Step 2: Run it and watch it fail**

Run: `cargo test -p altcanton-validation --test locks a_store_failure_in_check_eight -- --exact`
Expected: FAIL to compile — `expect_err` on a `Result<(), ViewRejection>` yields a `ViewRejection`, not a `StoreError`.

- [ ] **Step 3: Change the signature**

Replace the body of `check_view_conflict`. Delete the four-line comment above the `map_err` that explains borrowing `conflict`; §19 point 8 retires the reason it recorded.

```rust
/// §9's check 8. Reject a view consuming a contract this participant has already
/// locked for another request in flight, under its own reason code.
///
/// **A store failure is not a rejection**, per §19's eighth point. It leaves as a
/// `StoreError` and stops the node: nothing conflicted, and a participant whose
/// store is broken cannot judge the request at all.
pub fn check_view_conflict(v: &View, locks: &LockRegistry, root: Hash, store: &dyn LedgerStore)
    -> Result<Result<(), ViewRejection>, StoreError>
{
    for id in consumed_and_held(v, store)? {
        if let Some(other) = locks.holder(&id)
            && other != root
        {
            return Ok(Err(ViewRejection::new(ReasonCode::Conflict,
                format!("contract {} is locked by root {other}", id.0))));
        }
    }
    Ok(Ok(()))
}
```

- [ ] **Step 4: Do the same for check 6**

`check_envelope_grounding`, `check_top` and `check_view` in `grounding.rs` all return
`Result<Result<(), ViewRejection>, StoreError>`. At line 133 the `map_err` that turns a
`StoreError` into a `Grounding` rejection becomes a plain `?`. Add the mirror test to
`crates/altcanton-validation/tests/grounding.rs`:

```rust
#[test]
fn a_store_failure_in_check_six_is_a_store_error_and_not_a_grounding_rejection() {
    let env = an_envelope_needing_a_store_read();
    let err = check_envelope_grounding(&env, &hosted(&["alice"]), &FailingStore)
        .expect_err("a broken store must not read as ungrounded authority");
    assert!(matches!(err, StoreError::Backend(ref m) if m == "neo4j is down"));
}
```

- [ ] **Step 5: Fix the existing callers in both test files**

Every existing `check_view_conflict(...)` and `check_envelope_grounding(...)` call in
`crates/altcanton-validation/tests/` gains a `.expect("the fake store never fails")` before its
current assertion. Do not change what those tests assert.

- [ ] **Step 6: Run the group**

Run: `cargo test -p altcanton-validation`
Expected: every test passes, two more than before.

- [ ] **Step 7: Prove every new test can fail, one at a time**

Restore each `map_err` in turn and run the whole group. **Each restored `map_err` must turn its
own test red and no other.** A restored `map_err` that reddens two tests means one test is
reaching a check it was not written for; a restored `map_err` that reddens none means that check
has no test and the sweep missed it. This is the per-path discipline CLAUDE.md names: a test per
outcome passes while a whole path writes nothing.

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-validation/src/locks.rs crates/altcanton-validation/src/grounding.rs \
        crates/altcanton-validation/tests/locks.rs crates/altcanton-validation/tests/grounding.rs
git commit -m "Stop checks 6 and 8 reporting a broken store as a rejection"
```

---

### Task 2: The apply path keys on `ReasonCode`

§19 point 9. `pipeline.rs` writes four free string literals and `ApplyOutcome::Rejected` carries a `String`, so §7.2's rule that a code is added in one place is true of the wire and false of the log.

**Files:**
- Modify: `crates/altcanton-view/src/pipeline.rs:30-34` and `:155-186`
- Test: `crates/altcanton-view/tests/pipeline.rs`

**Interfaces:**
- Consumes: `ViewRejection` and `ReasonCode` from `altcanton-validation`, already re-exported at its crate root.
- Produces: `ApplyOutcome::Rejected(ViewRejection)`. Task 5 and every caller in `altcanton-participant` read `.code` and `.detail` rather than a formatted string.

- [ ] **Step 1: Write the failing test**

Add to `crates/altcanton-view/tests/pipeline.rs`:

```rust
#[tokio::test]
async fn a_rejection_names_its_reason_code_and_not_a_free_string() {
    let store = fresh_store().await;
    let tx = a_transaction_whose_root_is_unauthorized();
    let outcome = apply_sequenced(&store, 1, &tx, &[PartyId("alice".into())]).await.unwrap();
    match outcome {
        ApplyOutcome::Rejected(r) => assert_eq!(r.code, ReasonCode::RootAuthorization),
        other => panic!("expected a rejection, got {other:?}"),
    }
}
```

- [ ] **Step 2: Run it and watch it fail**

Run: `cargo test -p altcanton-view --test pipeline a_rejection_names_its_reason_code -- --exact`
Expected: FAIL to compile — `ApplyOutcome::Rejected` holds a `String`, which has no `code` field.

- [ ] **Step 3: Widen the outcome**

In `crates/altcanton-view/src/pipeline.rs`:

```rust
pub enum ApplyOutcome {
    Applied,
    Skipped,
    /// The reason code and its free text, per §7.2. The code is the closed set
    /// the wire carries; §19's ninth point is why the log carries it too.
    Rejected(ViewRejection),
}
```

- [ ] **Step 4: Convert the four rejection sites**

Each of the four keeps its existing `tracing::debug!` line unchanged — the `gate` field already spells the code. Only the returned value changes.

```rust
    if let Err(r) = check_root_authorization(tx) {
        tracing::debug!(node = %store.node, seq, gate = "root_authorization", reason = %r, "rejecting");
        set_applied(store, seq).await?;
        return Ok(ApplyOutcome::Rejected(
            ViewRejection::new(ReasonCode::RootAuthorization, format!("{}", r))));
    }
    if let Err(r) = check_consistency_tolerant(tx, &snapshot) {
        tracing::debug!(node = %store.node, seq, gate = "consistency", reason = %r, "rejecting");
        set_applied(store, seq).await?;
        return Ok(ApplyOutcome::Rejected(
            ViewRejection::new(ReasonCode::Consistency, format!("{}", r))));
    }
    if let Err(r) = check_payloads(tx, &witnessed) {
        tracing::debug!(node = %store.node, seq, gate = "payload", reason = %r, "rejecting");
        set_applied(store, seq).await?;
        return Ok(ApplyOutcome::Rejected(ViewRejection::new(ReasonCode::Payload, r)));
    }
```

And the duplicate-contract site:

```rust
            let reason = format!("contract {} already exists in this store", cid.0);
            tracing::debug!(node = %store.node, seq, gate = "duplicate_contract", reason = %reason, "rejecting");
            set_applied(store, seq).await?;
            return Ok(ApplyOutcome::Rejected(
                ViewRejection::new(ReasonCode::DuplicateContract, reason)));
```

- [ ] **Step 5: Fix every reader**

`rg -n "ApplyOutcome::Rejected" crates/` finds them. In `altcanton-participant/src/run.rs` and its tests, a match arm binding a `String` now binds a `ViewRejection`; `%r` still works because `ViewRejection` implements `Display` as `"{code}: {detail}"`. **That changes one logged string's shape**, so update any test asserting on the old text rather than loosening the assertion.

- [ ] **Step 6: Run both groups**

Run: `cargo test -p altcanton-view -- --test-threads=3` then `cargo test -p altcanton-participant -- --test-threads=1`
Expected: both green.

- [ ] **Step 7: Prove the new test can fail**

Change the `RootAuthorization` arm to `ReasonCode::Consistency`. Run the test. Expected: FAIL naming both codes. Restore.

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-view/src/pipeline.rs crates/altcanton-view/tests/pipeline.rs crates/altcanton-participant/src/run.rs
git commit -m "Key the apply path on ReasonCode, not free strings"
```

---

### Task 3: The recipient's pipeline runs §9's eight checks in order

**Ask the pilot before this task** — it creates `confirm.rs`. See "New source files this plan creates".

§9 fixes an order and nothing enforces it. **`grounding.rs:60-67` states the requirement in its own words** and ends "Nothing here enforces the ordering": check 7 must have passed for every view in the envelope, because check 6 reads a held ancestor's *declared* informees and never recomputes them. Run check 6 first and a mis-declared informee list grounds a party the view's content never confirmed. This task is the enforcement that comment asks for.

**Files:**
- Create: `crates/altcanton-participant/src/confirm.rs`
- Modify: `crates/altcanton-participant/src/main.rs`
- Test: `crates/altcanton-participant/tests/confirm.rs`

**Interfaces:**
- Consumes: Task 1's `check_view_conflict` signature.
- Produces:

```rust
pub struct ViewVerdict { pub view_hash: Hash, pub outcome: Result<(), ViewRejection> }

pub fn validate_envelope(
    env: &ViewEnvelope,
    interp: &Interpreter,
    hosted: &BTreeSet<PartyId>,
    locks: &LockRegistry,
    store: &dyn LedgerStore,
) -> Result<Vec<ViewVerdict>, StoreError>
```

B2's two-phase apply loop calls exactly this and answers the mediator from the `Vec<ViewVerdict>`.

**This test file needs no Neo4j container.** It builds a local fake `LedgerStore`, the way `altcanton-validation`'s own tests do, so it stays out of the one-thread Docker constraint that `apply_loop.rs` imposes on this crate.

- [ ] **Step 1: Write the failing tests**

`crates/altcanton-participant/tests/confirm.rs`. Six tests, one per orderable property. `envelope_for` builds a real envelope, so no fixture is hand-rolled.

```rust
#[test]
fn a_whole_valid_envelope_passes_every_check() {
    let (env, interp, store) = a_two_view_envelope();
    let out = validate_envelope(&env, &interp, &hosted(&["alice"]), &LockRegistry::new(), &store)
        .expect("the store is sound");
    assert!(out.iter().all(|v| v.outcome.is_ok()), "{out:?}");
}

#[test]
fn a_tampered_view_fails_check_one_before_any_other() {
    let (mut env, interp, store) = a_two_view_envelope();
    env.tops[0].view.threshold += 1;
    let out = validate_envelope(&env, &interp, &hosted(&["alice"]), &LockRegistry::new(), &store)
        .expect("the store is sound");
    assert_eq!(out[0].outcome.as_ref().unwrap_err().code, ReasonCode::ViewHash);
}

#[test]
fn a_bad_contract_id_reports_contract_id() {
    let (mut env, interp, store) = a_two_view_envelope();
    corrupt_first_create_id(&mut env);
    let out = validate_envelope(&env, &interp, &hosted(&["alice"]), &LockRegistry::new(), &store)
        .expect("the store is sound");
    assert_eq!(out[0].outcome.as_ref().unwrap_err().code, ReasonCode::ContractId);
}

#[test]
fn a_locked_contract_reports_conflict_and_not_consistency() {
    let (env, interp, store) = a_two_view_envelope();
    let mut locks = LockRegistry::new();
    locks.take(Hash([9; 32]), vec![the_consumed_contract()]).expect("a fresh registry");
    let out = validate_envelope(&env, &interp, &hosted(&["alice"]), &locks, &store)
        .expect("the store is sound");
    assert_eq!(out[0].outcome.as_ref().unwrap_err().code, ReasonCode::Conflict);
}

#[test]
fn an_ungrounded_authorizer_reports_grounding() {
    let (env, interp, store) = an_envelope_whose_nested_actor_no_ancestor_authorizes();
    let out = validate_envelope(&env, &interp, &hosted(&["alice"]), &LockRegistry::new(), &store)
        .expect("the store is sound");
    assert_eq!(out[0].outcome.as_ref().unwrap_err().code, ReasonCode::Grounding);
}

#[test]
fn a_store_failure_leaves_as_a_store_error_and_settles_no_view() {
    let (env, interp, _) = a_two_view_envelope();
    let err = validate_envelope(&env, &interp, &hosted(&["alice"]), &LockRegistry::new(),
        &FailingStore).expect_err("a broken store stops the node");
    assert!(matches!(err, StoreError::Backend(_)));
}
```

- [ ] **Step 2: Run them and watch them fail**

Run: `cargo test -p altcanton-participant --test confirm -- --test-threads=1`
Expected: FAIL to compile — `validate_envelope` does not exist.

- [ ] **Step 3: Write the module**

```rust
//! §9's eight checks over one delivered envelope, in the order §9 fixes.
//!
//! **The order is the point.** Every check here already existed and had tests;
//! none had a caller, so nothing enforced their sequence. Checks 3 and 7 run
//! before check 6, because check 6 grounds a party against ancestor views whose
//! informee sets those two have already validated. A caller that reorders them
//! gets a grounding answer resting on unchecked informee data.
//!
//! **A store failure is not a rejection.** It leaves through `?` and stops the
//! node, per §19's eighth point.

use altcanton_execution::conformance::check_view_conformance;
use altcanton_execution::interp::Interpreter;
use altcanton_model::PartyId;
use altcanton_validation::{check_envelope_grounding, check_inclusion, check_seeds_and_ids,
    check_view_conflict, check_view_consistency, check_view_informees,
    check_view_root_authorization, Hash, LedgerStore, LockRegistry, ReasonCode, StoreError,
    ViewEnvelope, ViewRejection};
use altcanton_validation::hash::view_hash;
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Debug)]
pub struct ViewVerdict {
    pub view_hash: Hash,
    pub outcome: Result<(), ViewRejection>,
}

pub fn validate_envelope(
    env: &ViewEnvelope,
    interp: &Interpreter,
    hosted: &BTreeSet<PartyId>,
    locks: &LockRegistry,
    store: &dyn LedgerStore,
) -> Result<Vec<ViewVerdict>, StoreError> {
    // Check 1 is per envelope, and it fails the whole envelope: without it no
    // view hash below is bound to the root hash, so a per-view answer would be
    // an answer about nothing.
    if let Err(e) = check_inclusion(env) {
        return Ok(env.tops.iter().map(|t| ViewVerdict {
            view_hash: view_hash(&t.view),
            outcome: Err(ViewRejection::new(ReasonCode::ViewHash, format!("{e:?}"))),
        }).collect());
    }

    // Check 6 is per envelope, and `grounding.rs` documents why it cannot run
    // until check 7 has passed for every view: it reads a held ancestor's
    // *declared* informees and never recomputes them. So every view runs checks
    // 2, 3, 4, 5 and 7 first, and only then is grounding computed and folded
    // into each view's answer.
    //
    // A `StoreError` leaves through `?`, per §19's eighth point. The inner
    // `Result` is the rejection.
    let mut out = Vec::new();
    for top in &env.tops {
        let v = &top.view;
        out.push(ViewVerdict {
            view_hash: view_hash(v),
            outcome: up_to_check_seven(v, top.spine.is_empty(), env, interp, store)?,
        });
    }
    let grounding = check_envelope_grounding(env, hosted, store)?;

    // 6 then 8, in §9's order, over the views that survived the first pass.
    for (top, verdict) in env.tops.iter().zip(out.iter_mut()) {
        if verdict.outcome.is_err() { continue; }
        if let Err(r) = &grounding {
            verdict.outcome = Err(r.clone());
            continue;
        }
        verdict.outcome = check_view_conflict(&top.view, locks, env.root_hash, store)?;
    }
    Ok(out)
}
```

**Note for the implementer:** `check_envelope_grounding` returns `Result<(), ViewRejection>` today, one answer for the whole envelope. Task 3 needs it per view only if a plan reviewer decides a grounded envelope can have one bad view; §9 treats grounding as an envelope property, so fold the single answer into every view's outcome and say so in the comment.

- [ ] **Step 4: Write the per-view half**

```rust
/// Checks 2, 3, 4, 5 and 7 over one view. Checks 6 and 8 run in the caller,
/// after every view has cleared this, because check 6 is an envelope property
/// and reads other views' informee sets.
fn up_to_check_seven(
    v: &View,
    is_root: bool,
    env: &ViewEnvelope,
    interp: &Interpreter,
    store: &dyn LedgerStore,
) -> Result<Result<(), ViewRejection>, StoreError> {
    let subtree = match v.subtree() {
        Ok(s) => s,
        Err(e) => return Ok(Err(ViewRejection::new(ReasonCode::ViewHash, format!("{e:?}")))),
    };
    // 2. Contract ids and node seeds.
    if let Err(e) = check_seeds_and_ids(v) {
        return Ok(Err(ViewRejection::new(ReasonCode::ContractId, format!("{e:?}"))));
    }
    // 3. Conformance. Before check 6, per §9.
    if let Err(e) = check_view_conformance(interp, v) {
        return Ok(Err(ViewRejection::new(ReasonCode::Conformance, format!("{e:?}"))));
    }
    // 4. Consistency, against this participant's own store.
    if let Err(r) = check_view_consistency(&subtree, store) { return Ok(Err(r)); }
    // 5. Authorization, at a root view only. §9 makes this the base case and
    //    check 6 the inductive one, so a non-root view skips it.
    if is_root && let Err(r) = check_view_root_authorization(&subtree, &env.submitters) {
        return Ok(Err(r));
    }
    // 7. Informees. Check 6 in the caller depends on this having passed for
    //    every view, which is what `grounding.rs`'s precondition comment asks.
    if let Err(r) = check_view_informees(v, &subtree, store) { return Ok(Err(r)); }
    Ok(Ok(()))
}
```

**`check_view_informees` and `check_view_consistency` take `&dyn LedgerStore` and may fail on a
broken store.** Confirm what they do with a `StoreError` before writing this: if either maps one
into a `ViewRejection`, it carries Task 1's defect too, and Task 1 grows again rather than this
task working around it.

- [ ] **Step 5: Declare the module**

`altcanton-participant` is a binary crate, so add to `crates/altcanton-participant/src/main.rs`
beside its existing `mod` lines:

```rust
pub mod confirm;
```

An integration test under `tests/` reaches it only through the crate's library target. **If this
crate has no `[lib]`, add one** naming `src/lib.rs` that re-exports `confirm`, `run` and
`submission` — and get the pilot's yes for that file first, under the same rule as `confirm.rs`.

- [ ] **Step 6: Run the group**

Run: `cargo test -p altcanton-participant -- --test-threads=1`
Expected: all six new tests pass. One thread, because this crate's `apply_loop.rs` starts a Neo4j
container per test.

- [ ] **Step 7: Prove the ordering is load-bearing**

Move the grounding call above the per-view loop. Run
`cargo test -p altcanton-participant --test confirm -- --test-threads=1`. **If nothing goes red,
the ordering has no test and this task is not done** — add one whose envelope fails both 6 and 7,
and assert it reports `informees`. That test is the whole reason this task exists, because
`grounding.rs`'s comment says nothing else enforces it. Restore the order either way.

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-participant/src/confirm.rs crates/altcanton-participant/src/main.rs \
        crates/altcanton-participant/tests/confirm.rs
git commit -m "Run section 9's eight checks in the order section 9 fixes"
```

---

### Task 4: The synchronizer takes §13's four settings

**Files:**
- Modify: `crates/altcanton-sync/src/config.rs`
- Test: `crates/altcanton-sync/tests/config.rs`

**Interfaces:**
- Produces: `SyncConfig { listen: String, parties: Topology, deadline_offset: u64, deadline_backstop_ms: u64, mediator: String }`. Task 5 reads all but `listen`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn the_four_settings_parse_with_their_defaults() {
    let cfg = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--parties", "alice=p1,bob=p2"]
        .map(String::from)).unwrap();
    assert_eq!(cfg.deadline_offset, 20);
    assert_eq!(cfg.deadline_backstop_ms, 30_000);
    assert_eq!(cfg.mediator, "mediator");
    assert_eq!(cfg.parties.hosts(&PartyId("alice".into()), 0), Some("p1"));
}

#[test]
fn a_mediator_name_colliding_with_a_participant_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--parties", "alice=p1",
        "--mediator", "p1"].map(String::from)).unwrap_err();
    assert!(err.contains("p1"), "{err}");
}

#[test]
fn parties_are_required() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000"].map(String::from)).unwrap_err();
    assert!(err.contains("--parties"), "{err}");
}
```

- [ ] **Step 2: Run and watch them fail**

Run: `cargo test -p altcanton-sync --test config`
Expected: FAIL to compile — the fields do not exist.

- [ ] **Step 3: Widen the config**

```rust
/// §13's four settings, beside 3a's `--listen`.
///
/// **The mediator's identifier is configuration and not a constant.** A
/// submitter addresses the informee tree to it and the mediator subscribes under
/// it, so one misspelling between the two sends every tree nowhere and every
/// transaction to a timeout.
#[derive(Debug)]
pub struct SyncConfig {
    pub listen: String,
    pub parties: Topology,
    pub deadline_offset: u64,
    pub deadline_backstop_ms: u64,
    pub mediator: String,
}
```

Parse `--parties alice=p1,bob=p2` into a `Topology`, `--deadline-offset` (default 20), `--deadline-backstop-ms` (default 30000) and `--mediator` (default `"mediator"`). **Reject a mediator name that any party maps to**, and reject `SYNCHRONIZER`: §7.1 reserves the identifier and a collision routes trees to a participant.

- [ ] **Step 4: Run the group**

Run: `cargo test -p altcanton-sync`
Expected: green.

- [ ] **Step 5: Prove the collision guard can fail**

Delete the collision check. Run the tests. Expected: `a_mediator_name_colliding_with_a_participant_is_refused` fails and nothing else does. Restore.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-sync/src/config.rs crates/altcanton-sync/tests/config.rs
git commit -m "Give the synchronizer section 13's four settings"
```

---

### Task 5: The mediator runs inside the synchronizer

**Files:**
- Modify: `crates/altcanton-sync/src/mediator.rs` (append `run`, change no existing item)
- Modify: `crates/altcanton-sync/src/main.rs`
- Test: `crates/altcanton-sync/tests/mediator_service.rs`

**Interfaces:**
- Consumes: Task 4's `SyncConfig`.
- Produces: `pub async fn run(handle: SequencerHandle, cfg: MediatorConfig)`, spawned by `main`.

- [ ] **Step 1: Write the failing test**

```rust
#[tokio::test]
async fn an_informee_tree_reaching_the_mediator_produces_a_verdict() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    tokio::spawn(mediator::run(handle.clone(), test_config()));

    let tree = informee_tree(&[a_one_party_view()], &[PartyId("alice".into())]);
    handle.submit("p1".into(),
        vec![Envelope::to(vec!["mediator".into()], encode_informee_tree_bytes(&tree))]).await;

    let response = ConfirmationResponse { sender: "p1".into(), root_hash: tree.root_hash,
        views: vec![ViewResponse { view_hash: tree.views[0].view_hash,
            parties: vec![PartyId("alice".into())], approve: true, reason: None }] };
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_confirmation_response_bytes(&response))]).await;

    let verdict = read_verdict(&mut alice).await;
    assert!(verdict.approve, "{verdict:?}");
    assert_eq!(verdict.root_hash, tree.root_hash);
}

#[tokio::test]
async fn a_malformed_tree_is_rejected_without_waiting_for_a_response() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    tokio::spawn(mediator::run(handle.clone(), test_config()));

    let mut tree = informee_tree(&[a_one_party_view()], &[PartyId("alice".into())]);
    tree.views[0].threshold += 1;
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await;

    let verdict = read_verdict(&mut alice).await;
    assert!(!verdict.approve);
    assert_eq!(verdict.reason.as_ref().unwrap().code, ReasonCode::MalformedTree);
}
```

- [ ] **Step 2: Run and watch it fail**

Run: `cargo test -p altcanton-sync --test mediator_service`
Expected: FAIL to compile — `mediator::run` does not exist.

- [ ] **Step 3: Write the loop**

Append to `mediator.rs`. Keep every existing item unchanged.

```rust
/// §10's mediator as a running service. It subscribes under §13's reserved
/// identifier, and every message it acts on arrives through the sequencer, so
/// its view of the order is the network's.
///
/// **The verdict broadcasts.** §7.1's addressed delivery narrows a confirmation
/// request; a verdict is for everyone who held a view, and the mediator holds no
/// recipient list. B2 may narrow it once the submitter's recipient set exists.
pub async fn run(handle: SequencerHandle, cfg: MediatorConfig) {
    let mut inbox = handle.subscribe(cfg.mediator.clone()).await;
    let mut live: BTreeMap<Hash, Aggregator> = BTreeMap::new();
    while let Some(msg) = inbox.recv().await {
        // Every live aggregation sees every sequence, which is what makes §10's
        // sequence deadline fire on a network that is still moving.
        for agg in live.values_mut() { agg.on_sequence(msg.sequence); }
        for env in &msg.envelopes {
            handle_payload(&handle, &cfg, &mut live, &msg, &env.payload).await;
        }
        settle_finished(&handle, &mut live).await;
    }
}
```

`handle_payload` tries `decode_informee_tree_bytes` first and `decode_confirmation_response_bytes(payload, &msg.sender)` second. A tree runs `check_tree`; a failure submits a reject verdict at once and starts no aggregation. A response runs `on_response` and writes one warning per `Ignored`. **A payload that decodes as neither gets one warning and is dropped** — the mediator's inbox is addressed, but B1 cannot assume no other traffic reaches it.

- [ ] **Step 4: Spawn it from `main`**

In `crates/altcanton-sync/src/main.rs`, after `let handle = SequencerHandle::spawn(1024);`:

```rust
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg.mediator_config()));
    tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, "mediator subscribed");
```

- [ ] **Step 5: Run the group**

Run: `cargo test -p altcanton-sync`
Expected: green, both new tests passing.

- [ ] **Step 6: Prove each new test can fail**

Delete the `check_tree` call. Expected: `a_malformed_tree_is_rejected_without_waiting_for_a_response` goes red and the other does not. Restore. Then make `on_response` a no-op. Expected: the approve test times out or fails, and the malformed one does not. Restore.

- [ ] **Step 7: Commit**

```bash
git add crates/altcanton-sync/src/mediator.rs crates/altcanton-sync/src/main.rs crates/altcanton-sync/tests/mediator_service.rs
git commit -m "Run the mediator inside the synchronizer binary"
```

---

### Task 6: Measure the branch

No code. This is the evidence the repo's no-CI rule requires, and a PR without it is not reviewable.

- [ ] **Step 1: Run the six groups, one at a time, into six logs**

- [ ] **Step 2: Sum with the whole-line pattern**

Run: `grep -hoE '^test result: ok\. [0-9]+ passed' log*.txt | grep -oE '[0-9]+' | paste -sd+ - | bc`
Record the total and each group's count. The `b791628` baseline is 556.

- [ ] **Step 3: Check for an inflated sum**

Run: `grep 'test result' log*.txt | grep -v '0 filtered out'`
Expected: empty output. A non-empty line means a child test binary inflated the total.

- [ ] **Step 4: Lint**

Run: `just lint` and `cargo clippy -p altcanton-sync -- -D warnings`
Expected: both exit 0, with exactly the seven pre-existing warning locations and no eighth.

- [ ] **Step 5: Run the demo**

Run: `just demo-layer3-up`, then `pkill -f demo_layer3 && just neo4j-layer3-stop`.
B1 changes no participant decision, so its narration and outcomes must match a run before this branch. **Then run `git status`**: the demo rebuilds the six wasm fixtures. Restore them with `git checkout -- crates/altcanton-execution/tests/fixtures/` and never commit them.

- [ ] **Step 6: Regenerate the sabotage table**

Run: `just sabotage`. B1 adds tests to `altcanton-view`, `altcanton-sync` and `altcanton-validation`, none of which calls `create_args` or `exercise_args`, so no cell should move. **Confirm that rather than assuming it**, and never edit a cell by hand. Do not run it while another session holds the checkout.

- [ ] **Step 7: Write the PR body**

Cover what changed, why, how it was tested with the counts above, and the key decisions — §19 points 8, 9 and 10. Say outright that **B1 changes nothing on the wire** and that issue #74 stays open until B2 measures it.

---

## Self-review

**Spec coverage.** B1 covers PR B items 2 (§9's order, Task 3), 4 (the mediator in the synchronizer, Task 5) and 8 (§13's settings, Task 4), plus §19 points 8 and 9 (Tasks 1 and 2). **B2 carries items 1, 3, 5, 6, 7, 9 and 10** — the submitter, the reason-code mapping for `InclusionError` and `SeedError`, the two-phase apply loop, `ApplyOutcome`'s partly-applied case, the root hash on the `Transaction` node, the demo's verdict narration, and §16's privacy test.

**Two things a reviewer should push on.**

`check_envelope_grounding` answers per envelope, and Task 3 folds one answer into every view. So one ungrounded party fails every view in the envelope, including views it has nothing to do with. §11 has a participant keep a failed view's passing siblings, and this coarse answer works against that. If a reviewer decides grounding must answer per view, that function's signature changes and Task 3 grows.

`ReasonCode` has no row for a reassembly failure. Task 3 reports `ViewHash` for a `ReassemblyError`, which is the nearest existing code and is not exactly right. It is the same shape as the store-failure question §19 point 8 just settled, and it deserves the same treatment before B1 merges.
