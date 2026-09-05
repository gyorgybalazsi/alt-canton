# 3d PR B1 — the recipient's checks and the mediator in-process

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Wire §9's eight checks into one recipient pipeline that enforces their order, run the mediator inside the synchronizer binary, and move the apply path onto `ReasonCode` — without changing one byte on the wire.

**Architecture:** Every piece B1 needs already exists and has tests; none of it has a caller. B1 supplies the callers. A new `altcanton-participant::confirm` module runs the eight checks over a `ViewEnvelope` in the order §9 fixes, and answers **once per view** — the mediator awaits a confirmation for every subview hash, per §19 point 11. `altcanton-sync::mediator` gains a `run` loop that subscribes under §13's reserved identifier, calls `check_tree`, drives an `Aggregator` per transaction, and submits the verdict. Nothing sends a `ViewEnvelope` yet — the submission service still broadcasts a whole `Transaction` — so B1's tests construct requests directly, and B2 makes the participant produce them.

**Tech Stack:** Rust 1.97.1 (pinned), tokio, tonic, prost, neo4rs, testcontainers.

**Spec:** `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`. Read §3A first — it says what already landed. Then §9, §10, §11, §13 and §19 points 7 to 10.

## Decisions the pilot took, 2026-09-04

Four, each raised by a verification round and each answered before this plan runs. §19 points 11
to 13 carry three of them in the spec.

1. **A recipient answers per view.** `validate_envelope` walks the view tree and returns one
   `ViewVerdict` per view, in `informee_tree`'s order. Check 7 runs per view; checks 2, 3, 4, 5, 6
   and 8 already cover a subtree, so each runs once and folds into every view below it. The
   refused alternative was narrowing the informee tree to top views. §19 point 11.
2. **`reassembly` joins §7.2's closed set**, and `grounding.rs:97` moves from `conformance` onto
   it. One condition, one code, wherever it is raised. §19 point 12. **`reason.rs` goes from
   fifteen codes to sixteen**, and Task 1 carries that edit because it is already in the file.
3. **`crates/altcanton-participant/src/confirm.rs` is approved.** No second source file is needed:
   the crate already has a `lib.rs`.
4. **The mediator's loop calls `on_clock` on a timer**, so §13's backstop can fire on a silent
   network. §19 point 13. `altcanton-sync` gains its first clock, written once as `now_ms()`.

**Task 1 also owed a number, and here it is.** §19 point 8 was settled believing check 8 was the
only place a `StoreError` becomes a rejection. It is four places. Task 1 fixes three; check 4's
conversion happens in Layer 1 code that `altcanton-ledger::validate_and_commit` also calls, so it
stays for a separate decision.

## Global Constraints

- **The pin is exact.** `rust-toolchain.toml` names `1.97.1`. Do not bump it.
- **No new third-party dependency** without asking the pilot first. B1 needs none. It does add one
  workspace path dependency — `altcanton-validation` to `altcanton-participant`, in Task 3 — which
  moves `Cargo.lock` and pulls in no new code from outside the repo.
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

**It goes in `altcanton-participant` and not in `altcanton-view`, and the dependency graph is why.** The pipeline needs an `Interpreter` for check 3. `altcanton-view` depends on `altcanton-model`, `altcanton-validation` and `altcanton-store`, and **not** on `altcanton-execution`, so putting it there adds an inter-crate dependency and pulls the wasm host into the crate that owns the store. `altcanton-participant` already depends on `altcanton-execution`, for the submission service. It
does **not** depend on `altcanton-validation` yet, so Task 3 adds that path dependency; that is one
manifest line against pulling the wasm host into the store's crate. B2's two-phase apply loop lives in that crate's `run.rs` too, so the caller and the callee stay together.

## File Structure

| File | Responsibility |
|---|---|
| `crates/altcanton-validation/src/locks.rs` | Modify: check 8 stops propagating a store error as `Conflict` |
| `crates/altcanton-validation/src/grounding.rs` | Modify: check 6 stops propagating a store error as `Grounding` |
| `crates/altcanton-validation/src/checks.rs` | Modify: check 7 stops propagating a store error as `Informees` |
| `crates/altcanton-view/src/pipeline.rs` | Modify: `ApplyOutcome::Rejected` carries `ViewRejection` |
| `crates/altcanton-participant/src/confirm.rs` | Create: §9's eight checks, in §9's order, over one envelope |
| `crates/altcanton-participant/src/lib.rs` | Modify: declare the new module beside the four it already declares |
| `crates/altcanton-participant/Cargo.toml` | Modify: add the `altcanton-validation` path dependency |
| `crates/altcanton-sync/src/config.rs` | Modify: §13's four settings |
| `crates/altcanton-sync/src/mediator.rs` | Modify: the `run` loop that drives `Aggregator` |
| `crates/altcanton-sync/src/main.rs` | Modify: spawn the mediator beside the sequencer |

---

### Task 1: A store failure stops the node, in checks 6, 7 and 8

§19 point 8. `check_view_conflict` reads the store to learn which consumed contracts this participant holds, and reports `ReasonCode::Conflict` when that read fails. Nothing conflicted; the store broke. A local fault must not reach the wire as a verdict reason.

**The defect is not check 8's alone, and §19 point 8 named only check 8.** The plan-verification pass found two more:

- `grounding.rs:133` maps a `StoreError` into `ViewRejection::new(ReasonCode::Grounding, ...)`, so a broken store makes this participant tell the mediator that a party's authority is ungrounded.
- `checks.rs:111` maps the error from `action_roles` into `ReasonCode::Informees`, and `action_roles` reads through a `LedgerStore`.

**Both are worse than check 8's version**, because grounding and informee rejections read as real faults of the transaction rather than of the node, and §18's third accept rests on the informee check meaning what it says.

**Check 4 carries the same defect one layer down, and B1 leaves it alone deliberately.** `checks.rs:70` maps a `Rejection` and not a `StoreError`, which reads as though check 4 were clean. It is not. `consistency.rs:73` has already turned the `StoreError` into `RejectionReason::Inconsistent` before check 4 sees it, so a broken store reads as an inconsistent transaction. That conversion sits in Layer 1 code, which `altcanton-ledger::validate_and_commit` also calls, so changing it is a separate decision rather than part of this sweep. **The real count is four, and this task fixes three.** §19 point 8 was decided on the belief that this was one function's local wart, so the pilot should hear the number before Task 1 runs. Issue #58 is the nearest neighbour.

**The audit is done; do not repeat it.** Four checks take a `&dyn LedgerStore` — 4, 6, 7 and 8 — and those four are the whole population. `checks.rs:80` maps a `Rejection` from `check_root_authorization`, which reads no store and stays as it is.

**Files:**
- Modify: `crates/altcanton-validation/src/locks.rs:91-110` — check 8.
- Modify: `crates/altcanton-validation/src/grounding.rs:68`, `:77`, `:85` and `:133` — check 6. All three functions in the recursion return the doubled `Result`.
- Modify: `crates/altcanton-validation/src/checks.rs:91-111` — check 7.
- Modify: `crates/altcanton-validation/src/reason.rs` — decision 2's `Reassembly` code, and
  `grounding.rs:97` onto it.
- Test: three existing tests are rewritten. `crates/altcanton-validation/src/locks.rs`'s own `mod tests`, `crates/altcanton-validation/tests/grounding.rs`, and `crates/altcanton-validation/tests/view_checks.rs`.

**There is no `tests/locks.rs` and no `tests/checks.rs`.** Check 8's tests live in `src/locks.rs`'s `mod tests`, which defines its own `FailingStore` at `src/locks.rs:147`. Check 7's tests live in `tests/view_checks.rs`, whose `FailingStore` sits at `:102`. `tests/grounding.rs` holds check 6's, with its fake at `:23`. All three fakes answer `StoreError::Backend("the back was consulted")`, and the rewritten assertions keep that string.

**Interfaces:**
- Consumes: nothing from earlier tasks.
- Produces: three signatures Task 3 calls, each letting `StoreError` leave through `?`:
  - `check_view_conflict(v: &View, locks: &LockRegistry, root: Hash, store: &dyn LedgerStore) -> Result<Result<(), ViewRejection>, StoreError>`
  - `check_envelope_grounding(env: &ViewEnvelope, hosted: &BTreeSet<PartyId>, store: &dyn LedgerStore) -> Result<Result<(), ViewRejection>, StoreError>`
  - `check_view_informees(v: &View, subtree: &Action, store: &dyn LedgerStore) -> Result<Result<(), ViewRejection>, StoreError>`

- [ ] **Step 1: Rewrite the three tests that assert the old behaviour**

**All three tests already exist, and each asserts the reason code this task retires.** Rewrite them. Do not add new ones, and do not create a new test file. The suite's total does not move.

`src/locks.rs`, `a_store_failure_reaches_the_caller_through_check_eight`. Its doc comment records the imprecision as known and accepted, and §19 point 8 retires that acceptance, so the comment goes with it:

```rust
    /// Ruling 17, as §19 point 8 revised it: a failing store's error reaches the
    /// caller as a `StoreError` and stops the node, rather than reaching the
    /// mediator as a conflict that never happened.
    #[test]
    fn a_store_failure_in_check_eight_is_a_store_error_and_not_a_conflict() {
        let err = check_view_conflict(&view_consuming("t"), &LockRegistry::new(), h(1), &FailingStore)
            .expect_err("a broken store must not be reported as a view rejection");
        assert!(matches!(err, StoreError::Backend(ref m) if m == "the back was consulted"));
    }
```

`tests/grounding.rs`'s `a_store_failure_while_walking_an_ancestor_is_rejected_by_check_six` and
`tests/view_checks.rs`'s `a_store_error_while_recomputing_roles_is_rejected_by_check_seven` change
the same way. Rename each `_is_rejected_by_check_n` to `_is_a_store_error_and_not_a_<code>`, swap
`.unwrap_err()` for `.expect_err(...)`, and assert the `StoreError` in place of `err.code` and
`err.detail`. **Keep each test's fixture exactly as it stands.** `tests/grounding.rs`'s comment
explains why bob is the submitter in that fixture, and that reasoning is unaffected.

- [ ] **Step 2: Run them and watch them fail**

Run: `cargo test -p altcanton-validation`
Expected: FAIL to compile, in all three files. `expect_err` on a `Result<(), ViewRejection>` yields
a `ViewRejection`, which does not match `StoreError::Backend`.

- [ ] **Step 3: Change check 8's signature**

Replace the body of `check_view_conflict`. Delete the five-line comment above the `map_err`, which
recorded borrowing `Conflict` as the nearest available code; §19 point 8 retires the reason it
gives.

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

`check_envelope_grounding` (`:68`), `check_top` (`:77`) and `check_view` (`:85`) all return
`Result<Result<(), ViewRejection>, StoreError>`, because the recursion carries the error out. At
`:133` the `map_err` that turns a `StoreError` into a `Grounding` rejection becomes a plain `?`.
Every `return Err(...)` in the three becomes `return Ok(Err(...))`, and each `?` on a recursive
call becomes an explicit `if let Err(r) = ...? { return Ok(Err(r)); }`. **The `map_err` at `:97`
stays**: it converts a `ReassemblyError`, not a `StoreError`, and the self-review below carries the
open question about which code it should use.

- [ ] **Step 5: Do the same for check 7**

`check_view_informees` (`checks.rs:91`) takes the same shape. The `map_err` at `:111` becomes a
plain `?`. Every `return Err(...)` becomes `return Ok(Err(...))`, the trailing `Ok(())` becomes
`Ok(Ok(()))`, and the `computed.ok_or_else(...)` line becomes a `match`, because `?` on the outer
`Result` now means a store failure rather than an empty core.

- [ ] **Step 6: Fix the callers whose store never fails**

Every *other* call of the three functions takes a `FakeStore` that always succeeds, and gains
`.expect("the fake store never fails")` before its current assertion. An
`assert_eq!(check_view_informees(...), Ok(()))` becomes
`assert_eq!(check_view_informees(...).expect("the fake store never fails"), Ok(()))`.

**Do not apply this to the three tests Step 1 rewrote.** Their store fails by design, so `.expect`
there panics and the test proves the opposite of what it says. Find every call with
`rg -n "check_view_conflict|check_envelope_grounding|check_view_informees" crates/altcanton-validation/`;
`tests/view_checks.rs` and `tests/grounding.rs` hold most of them. Do not change what any of these
tests assert.

- [ ] **Step 7: Run the group**

Run: `cargo test -p altcanton-validation`
Expected: every test passes, and the count is **unchanged from the baseline**. Three tests were
rewritten and none was added, so a count that moved means something else changed.

- [ ] **Step 8: Prove every rewritten test can fail, one at a time**

Restore each of the three `map_err`s in turn and run the whole group. **Each restored `map_err`
must turn its own test red and no other.** A restored `map_err` that reddens two tests means one
test is reaching a check it was not written for; one that reddens none means that check has no test
and the sweep missed it. This is the per-path discipline CLAUDE.md names: a test per outcome passes
while a whole path writes nothing.

- [ ] **Step 9: Add §7.2's `reassembly` row to `reason.rs`**

Decision 2, and this task carries it because `grounding.rs` is already open. `ReasonCode` gains
`Reassembly`, spelled `"reassembly"`, **last in the enum and last in `ALL`**, because
`the_spellings_are_the_ones_the_design_table_gives` asserts the order and §7.2's table appends the
row rather than inserting it.

Four places in `reason.rs` move together, and its own tests are what say so:

- the enum variant,
- `as_str`'s arm,
- `ALL`, whose type is `[ReasonCode; 15]` and becomes `[ReasonCode; 16]`,
- the three tests naming fifteen: the spelling list, `the_all_array_holds_fifteen_distinct_variants`
  and its assertion. Rename that test to sixteen rather than leaving a name that lies.

Then change `grounding.rs:97` from `ReasonCode::Conformance` to `ReasonCode::Reassembly`, and fix
the test in `tests/grounding.rs` that asserts the old code. **Read that test's name**: if it says
`conformance`, rename it too.

- [ ] **Step 10: Prove the new code is reachable**

Run the group. Then change `grounding.rs:97` back to `Conformance`. Expected: exactly the test
above goes red. Restore. **A new reason code nothing raises is a row in a table**, and §7.2 says a
code that reaches the wire without a row is a bug — the converse, a row nothing raises, is how the
four unraised codes PR B's third item names came to exist — `view_hash`, `contract_id`, `payload`
and `verdict_evidence`, of which B2 raises the first two.

- [ ] **Step 11: Commit**

```bash
git add crates/altcanton-validation/src/locks.rs crates/altcanton-validation/src/grounding.rs \
        crates/altcanton-validation/src/checks.rs crates/altcanton-validation/src/reason.rs \
        crates/altcanton-validation/tests/grounding.rs \
        crates/altcanton-validation/tests/view_checks.rs
git commit -m "Stop checks 6, 7 and 8 reporting a broken store as a rejection"
```

**Two commits are better here.** The store-failure sweep and the new reason code are separate
changes that happen to touch one crate. Split them if the diff reads as two things, which it will.

**Stage by name and read the list back.** `src/locks.rs` carries both the change and its test, so
it appears once. `checks.rs` is the file an earlier revision of this task left out of every step.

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

`rg -n "ApplyOutcome::Rejected" crates/` finds four files: `altcanton-view/src/pipeline.rs`,
`altcanton-view/tests/pipeline.rs`, `altcanton-participant/src/run.rs` and
**`altcanton-participant/src/submission.rs`**. A match arm binding a `String` now binds a
`ViewRejection`; `%r` still works, because `ViewRejection` implements `Display` as
`"{code}: {detail}"`. **That changes one logged string's shape**, so update any test asserting on
the old text rather than loosening the assertion.

- [ ] **Step 6: Run both groups**

Run: `cargo test -p altcanton-view -- --test-threads=3` then `cargo test -p altcanton-participant -- --test-threads=1`
Expected: both green.

- [ ] **Step 7: Prove the new test can fail**

Change the `RootAuthorization` arm to `ReasonCode::Consistency`. Run the test. Expected: FAIL naming both codes. Restore.

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-view/src/pipeline.rs crates/altcanton-view/tests/pipeline.rs \
        crates/altcanton-participant/src/run.rs crates/altcanton-participant/src/submission.rs
git commit -m "Key the apply path on ReasonCode, not free strings"
```

---

### Task 3: The recipient's pipeline runs §9's eight checks in order

**Ask the pilot before this task** — it creates `confirm.rs`. See "New source files this plan creates".

§9 fixes an order and nothing enforces it. **`grounding.rs:60-67` states the requirement in its own words** and ends "Nothing here enforces the ordering": check 7 must have passed for every view in the envelope, because check 6 reads a held ancestor's *declared* informees and never recomputes them. Run check 6 first and a mis-declared informee list grounds a party the view's content never confirmed. This task is the enforcement that comment asks for.

**The verdict list is per view, per decision 1.** A verification round found the two sides
disagreeing, and the pilot settled it on 2026-09-04.

`informee_tree` (`informee.rs:41`) says in its own words that **every view in the transaction
appears**, and `push_view` recurses into `v.subviews`. `Aggregator::start` builds its `confirming`
map from `tree.views`, so the mediator awaits a confirmation for every subview hash as well as
every root's. An earlier revision of this task produced one `ViewVerdict` per entry in `env.tops`
and none for a subview, which would have left every subview hash unanswered and settled every
transaction carrying a subview as a `Timeout`.

**No test in the earlier revision would have caught it.** `a_two_view_envelope` built two *top*
views and Task 5's `a_one_party_view` builds one view with no subview at all. That is the fixture
trap `CLAUDE.md` records: a message the fixture never builds is a path no test covers. **Every
fixture in this task now carries a subview.**

**Check 7 runs per view, and the rest do not.** `check_view_informees` does not recurse — `checks.rs`
never mentions `subviews` — so the walk is what recomputes a subview's declared informee set and
threshold. The others already cover a whole subtree: `check_seeds_and_ids` recurses
(`seeds.rs:58`), `check_view_conformance` compares against the subtree the view and its subviews
reassemble into, checks 4 and 5 take `v.subtree()`, `check_envelope_grounding` recurses, and
`check_view_conflict` recurses through `collect_consumed` (`locks.rs:86`). Running any of those
again per view would report one failure many times.

**Files:**
- Create: `crates/altcanton-participant/src/confirm.rs`
- Modify: `crates/altcanton-participant/src/lib.rs` — declare the module beside the four it already declares
- Modify: `crates/altcanton-participant/Cargo.toml` — add the `altcanton-validation` path dependency
- Test: `crates/altcanton-participant/tests/confirm.rs`

**`altcanton-participant` does not depend on `altcanton-validation` today.** Its manifest names
`altcanton-proto`, `altcanton-model`, `altcanton-view`, `altcanton-execution` and
`altcanton-store`, and no file in the crate mentions `altcanton_validation`. This module imports it
directly, so the manifest gains
`altcanton-validation = { path = "../altcanton-validation" }` and `Cargo.lock` moves with it. It is
a workspace path dependency and not a third-party crate, so the Global Constraint above does not
apply.

**Interfaces:**
- Consumes: all three of Task 1's signatures — `check_view_conflict`, `check_envelope_grounding`
  and `check_view_informees` — each returning `Result<Result<(), ViewRejection>, StoreError>`.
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

**One entry per view, in `informee_tree`'s order** — parent before its own subviews, tops in
`env.tops` order. B2's two-phase apply loop answers the mediator straight from that vector, so the
two orders agreeing is what makes the answer addressable.

**This test file needs no Neo4j container**, but it does need the wasm fixtures. It builds a local
fake `LedgerStore`, the way `altcanton-validation`'s own tests do, so no test in it starts a
container. **Check 3 runs an interpreter, so the file needs `just build-contracts` to have run**,
and its envelope's code refs must name a component the registry holds. `apply_loop.rs:18` and
`submission_events.rs:33` both load
`../altcanton-execution/tests/fixtures/counter.wasm` through `ComponentRegistry::new`; follow
them, and note in the file's header comment that it needs the fixtures, as
`submission_events.rs` does.

**The file is still run at one thread**, because `cargo test -p altcanton-participant` runs the
whole crate and `apply_loop.rs` starts a Neo4j container per test. Being container-free makes this
file fast, not independently parallel.

**`Interpreter` is not `Send`** — `submission.rs:239` records why — so every test here is a plain
`#[test]` and never a `#[tokio::test]`.

- [ ] **Step 1: Write the failing tests**

`crates/altcanton-participant/tests/confirm.rs`. `envelope_for` builds a real envelope, so no
fixture is hand-rolled. The first two tests below answer the blocker above and only make sense
once the pilot has settled it; the rest are one per orderable property.

```rust
/// **Every fixture here carries a subview**, per the blocker above: a flat
/// envelope cannot show whether the verdict list matches what the mediator
/// awaits, and cannot reach check 7's per-view recomputation.
#[test]
fn a_verdict_comes_back_for_every_view_the_informee_tree_names() {
    let (env, interp, store) = a_two_view_envelope();
    let tree = informee_tree(&env.tops.iter().map(|t| t.view.clone()).collect::<Vec<_>>(),
        &env.submitters);
    let out = validate_envelope(&env, &interp, &hosted(&["alice"]), &LockRegistry::new(), &store)
        .expect("the store is sound");
    let answered: Vec<Hash> = out.iter().map(|v| v.view_hash).collect();
    let awaited: Vec<Hash> = tree.views.iter().map(|v| v.view_hash).collect();
    assert_eq!(answered, awaited, "a view the mediator awaits has no verdict");
}

#[test]
fn a_subview_declaring_a_wrong_informee_set_fails_that_subview_alone() {
    let (mut env, interp, store) = a_two_view_envelope();
    env.tops[0].view.subviews[0].view.informees.push(
        Informee { party: p("mallory"), role: Role::Confirming });
    let out = validate_envelope(&env, &interp, &hosted(&["alice"]), &LockRegistry::new(), &store)
        .expect("the store is sound");
    let bad = &out[1];
    assert_eq!(bad.outcome.as_ref().unwrap_err().code, ReasonCode::Informees);
    assert!(out[0].outcome.is_ok(), "the parent view is not at fault");
}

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
    View, ViewEnvelope, ViewRejection};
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
    //
    // One verdict per view, in `informee_tree`'s order, per §19 point 11: the
    // mediator awaits a confirmation for every subview hash too, so a list keyed
    // on tops alone would leave those unanswered.
    let mut out = Vec::new();
    for top in &env.tops {
        // `first` is where this subtree's verdicts begin, so a whole-subtree
        // failure below can fold into exactly this top's views and no others.
        let first = out.len();
        let subtree_outcome = whole_subtree_checks(&top.view, top.spine.is_empty(), env,
            interp, store)?;
        push_view_verdicts(&top.view, &mut out);
        if let Err(r) = subtree_outcome {
            for verdict in &mut out[first..] { verdict.outcome = Err(r.clone()); }
            continue;
        }
        // Check 7 is the one that does not recurse, so the walk runs it per view.
        for (v, verdict) in views_in_order(&top.view).into_iter().zip(out[first..].iter_mut()) {
            // Unreachable once check 3 has passed for this top, which reassembles
            // the whole subtree. Rejected rather than unwrapped all the same,
            // because this reads attacker-influenced data — the same reason
            // `grounding.rs:97` gives for its own arm.
            let subtree = match v.subtree() {
                Ok(sub) => sub,
                Err(e) => {
                    verdict.outcome = Err(ViewRejection::new(
                        ReasonCode::Reassembly, format!("{e:?}")));
                    continue;
                }
            };
            if let Err(r) = check_view_informees(v, &subtree, store)? {
                verdict.outcome = Err(r);
            }
        }
        // Check 8 reads the whole subtree through `collect_consumed`, so it runs
        // once per top and folds into that top's views.
        if let Err(r) = check_view_conflict(&top.view, locks, env.root_hash, store)? {
            for verdict in &mut out[first..] {
                if verdict.outcome.is_ok() { verdict.outcome = Err(r.clone()); }
            }
        }
    }

    // Check 6 is an envelope property and runs last, after check 7 has passed for
    // every view. `grounding.rs`'s own comment asks for exactly this ordering.
    if let Err(r) = check_envelope_grounding(env, hosted, store)? {
        for verdict in &mut out {
            if verdict.outcome.is_ok() { verdict.outcome = Err(r.clone()); }
        }
    }
    Ok(out)
}

/// Every view of this subtree, parent before its own subviews — `push_view`'s
/// order in `informee.rs`, which is what makes the two lists line up.
fn views_in_order(v: &View) -> Vec<&View> {
    let mut out = vec![v];
    for s in &v.subviews { out.extend(views_in_order(&s.view)); }
    out
}

fn push_view_verdicts(v: &View, out: &mut Vec<ViewVerdict>) {
    for v in views_in_order(v) {
        out.push(ViewVerdict { view_hash: view_hash(v), outcome: Ok(()) });
    }
}
```

**`views_in_order` must stay in step with `informee.rs`'s `push_view`.** Both walk parent-first,
depth-first. A test asserts the two lists are equal rather than trusting the reading, because
nothing in the type system ties them together and they live in different crates.

**Note for the implementer:** `check_envelope_grounding` answers once for the whole envelope, and
Task 1 gives it the doubled `Result` this snippet calls with `?`. §9 treats grounding as an
envelope property, so fold the single answer into every view's outcome and say so in the comment.
It would need a per-view answer only if a reviewer decides a grounded envelope can hold one bad
view, which the self-review below puts to the reviewer.

- [ ] **Step 4: Write the per-view half**

```rust
/// Checks 2, 3, 4 and 5 over one top view and everything below it. Each of them
/// already covers the whole subtree, so each runs once and its answer belongs to
/// every view in that subtree. Check 7 does not recurse and runs in the caller's
/// walk; checks 6 and 8 run there too.
fn whole_subtree_checks(
    v: &View,
    is_root: bool,
    env: &ViewEnvelope,
    interp: &Interpreter,
    store: &dyn LedgerStore,
) -> Result<Result<(), ViewRejection>, StoreError> {
    // §19 point 12: a view that does not reassemble gets its own code. It failed
    // neither its hash nor its conformance check, because neither ran.
    let subtree = match v.subtree() {
        Ok(s) => s,
        Err(e) => return Ok(Err(ViewRejection::new(ReasonCode::Reassembly, format!("{e:?}")))),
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
    Ok(Ok(()))
}
```

**Check 7 is deliberately absent here.** It is per view, and the caller's walk runs it. The `?` on
that call is Task 1's: a store failure leaves, and a rejection is the inner `Result`.

**The two store-reading calls in this function look alike and are not.** Task 1 gives
`check_view_informees` the doubled `Result`, so its call takes a `?` before the `if let`.
`check_view_consistency` keeps `Result<(), ViewRejection>`, because Task 1 defers check 4 — its
`StoreError` is converted a layer down in Layer 1 code, which `altcanton-ledger` also calls. So
check 4's line has no `?` and a broken store still reads as an inconsistent transaction on that one
path. **That is the deferred quarter of Task 1's sweep, and it is live here.** Do not "fix" it in
this task by adding a `?`; the signature does not have one to give.

- [ ] **Step 5: Declare the module**

**The crate already has both targets.** `crates/altcanton-participant/src/lib.rs` declares
`client`, `config`, `run` and `submission`, and `src/main.rs` holds no `mod` line at all — it
`use`s the library. So the declaration goes in `lib.rs`, beside the other four:

```rust
pub mod confirm;
```

Declaring it in `main.rs` instead would put the module in the binary target alone, where
`tests/confirm.rs` cannot reach it. No second source file is needed, and the "New source files"
rule still counts one.

- [ ] **Step 6: Run the group**

Run: `cargo test -p altcanton-participant -- --test-threads=1`
Expected: all six new tests pass. One thread, because this crate's `apply_loop.rs` starts a Neo4j
container per test.

- [ ] **Step 7: Prove every one of the eight checks is wired**

**Step 1's tests reach five checks: 1, 2, 6, 7 and 8.** Nothing in them fails conformance,
consistency or root authorization, so deleting the line that calls check 3, 4 or 5 from
`whole_subtree_checks` leaves the whole file green. This task wires eight checks, and a test per
*outcome* is not a test per *path* — the defect that recurred five times on 3d's first branch.

Delete each of the eight call lines in turn and run
`cargo test -p altcanton-participant --test confirm -- --test-threads=1`. **Each deletion must
redden at least one test, and the task is not done until all eight do.** Restore the line, then add
a test for each check whose deletion changed nothing. The three that need one today:

- **check 3**, an envelope whose core action does not re-interpret to what it claims. Assert
  `ReasonCode::Conformance`.
- **check 4**, a view consuming a contract this participant's store already holds as archived.
  Assert `ReasonCode::Consistency`.
- **check 5**, a root view whose submitters do not authorize its root action. Assert
  `ReasonCode::RootAuthorization`. Use a root view, since a non-root one skips this check by
  design, and that skip deserves its own test too.
`tests/view_checks.rs` and `tests/grounding.rs` already build fixtures that fail checks 4, 5 and 7
one at a time, so lift those rather than inventing new ones. Check 7 already has a test —
`a_subview_declaring_a_wrong_informee_set_fails_that_subview_alone` — and it is deliberately on a
*subview*, because that is the call the walk added.

**Delete `views_in_order`'s recursion too, as a ninth deletion.** Make it return `vec![v]` and run
the file. `a_verdict_comes_back_for_every_view_the_informee_tree_names` must go red. If it does
not, the fixtures have no subview and decision 1 is untested.

- [ ] **Step 8: Prove the ordering is load-bearing**

Move the grounding call above the per-view loop. Run
`cargo test -p altcanton-participant --test confirm -- --test-threads=1`. **If nothing goes red,
the ordering has no test and this task is not done** — add one whose envelope fails both 6 and 7,
and assert it reports `informees`. That test is the whole reason this task exists, because
`grounding.rs`'s comment says nothing else enforces it. Restore the order either way.

- [ ] **Step 9: Commit**

```bash
git add crates/altcanton-participant/src/confirm.rs crates/altcanton-participant/src/lib.rs \
        crates/altcanton-participant/Cargo.toml Cargo.lock \
        crates/altcanton-participant/tests/confirm.rs
git commit -m "Run section 9's eight checks in the order section 9 fixes"
```

---

### Task 4: The synchronizer takes §13's four settings

**Files:**
- Modify: `crates/altcanton-sync/src/config.rs`
- Test: `crates/altcanton-sync/tests/config.rs`

**Interfaces:**
- Produces: `SyncConfig { listen: String, parties: Topology, deadline_offset: u64, deadline_backstop_ms: u64, mediator: String }`.
- Produces: `MediatorConfig { mediator: String, parties: Topology, deadline_offset: u64, deadline_backstop_ms: u64 }`, and `SyncConfig::mediator_config(&self) -> MediatorConfig`. **Task 5 consumes this type, and nothing defines it today.** `Aggregator::on_response` takes a `&Topology` and `Aggregator::start` takes the offset and the backstop, so the mediator's loop needs all four of these and none of `listen`. Deriving a second struct rather than passing `&SyncConfig` keeps the mediator ignorant of the listen address it must never bind.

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

/// §7.1 reserves `synchronizer` for the sequencer's own events. A mediator
/// subscribing under it would receive the sequencer's traffic and the sequencer
/// would answer to a name two actors hold.
#[test]
fn the_reserved_synchronizer_identifier_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--parties", "alice=p1",
        "--mediator", "synchronizer"].map(String::from)).unwrap_err();
    assert!(err.contains("synchronizer"), "{err}");
}
```

**The reserved name is `SYNCHRONIZER` in `sequencer.rs:27`, whose value is the lowercase string
`"synchronizer"`.** Compare against the constant, never against a literal spelled again here.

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

- [ ] **Step 5: Prove each guard can fail, one at a time**

Delete the participant-collision check. Expected:
`a_mediator_name_colliding_with_a_participant_is_refused` fails and nothing else does. Restore.
Then delete the reserved-name check. Expected: `the_reserved_synchronizer_identifier_is_refused`
fails and nothing else does. Restore. **Two guards need two deletions**: one guard that rejects
both names would leave the second test passing for the first guard's reason.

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
- Produces: `pub async fn run(handle: SequencerHandle, cfg: MediatorConfig, inbox: mpsc::Receiver<SequencedMessage>)`, spawned by `main` **after** the caller has subscribed.

**The inbox is an argument, and that is not a style choice.** `run.rs:27` states the rule this
crate already follows: a caller that must not miss a message subscribes first and spawns the loop
second, because delivery is live-only and a message missed is a message gone. A `run` that
subscribes inside the spawned future re-opens exactly that race — `tokio::spawn` returns before the
future has run, so a submit that follows can be sequenced and delivered before the mediator is on
the subscriber list. `apply_loop.rs:70` pins the same ordering for the participant.

- [ ] **Step 1: Write the failing test**

```rust
#[tokio::test]
async fn an_informee_tree_reaching_the_mediator_produces_a_verdict() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    // Subscribe, then spawn. `run.rs:27` says why: delivery is live-only, so a
    // tree submitted before the mediator is on the list is a tree it never sees.
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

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
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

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
pub async fn run(handle: SequencerHandle, cfg: MediatorConfig,
    mut inbox: mpsc::Receiver<SequencedMessage>)
{
    let mut live: BTreeMap<Hash, Aggregator> = BTreeMap::new();
    // §13 names four settings and no tick, so the tick derives from the
    // backstop rather than becoming a fifth one a deployment can mis-set.
    let mut tick = tokio::time::interval(
        Duration::from_millis((cfg.deadline_backstop_ms / 10).max(10)));
    loop {
        tokio::select! {
            msg = inbox.recv() => {
                let Some(msg) = msg else { break };
                // Every live aggregation sees every sequence, which is what makes
                // §10's sequence deadline fire on a network that is still moving.
                for agg in live.values_mut() { agg.on_sequence(msg.sequence); }
                for env in &msg.envelopes {
                    handle_payload(&handle, &cfg, &mut live, &msg, &env.payload).await;
                }
            }
            // §13's wall-clock backstop. `on_sequence` cannot fire on a silent
            // network, and a silent network is the only case the backstop is for.
            _ = tick.tick() => {
                let now = now_ms();
                for agg in live.values_mut() { agg.on_clock(now); }
            }
        }
        settle_finished(&handle, &mut live).await;
    }
}
```

`handle_payload` tries `decode_informee_tree_bytes` first and `decode_confirmation_response_bytes(payload, &msg.sender)` second. A tree runs `check_tree`; a failure submits a reject verdict at once and starts no aggregation. A tree that passes calls `Aggregator::start(&cfg.mediator, tree, msg.sequence, cfg.deadline_offset, now_ms(), cfg.deadline_backstop_ms)`. A response runs `on_response(&r, &cfg.parties)` — **it needs the `Topology`, which is why `MediatorConfig` carries one** — and writes one warning per `Ignored`. **A payload that decodes as neither gets one warning and is dropped**: the mediator's inbox is addressed, but B1 cannot assume no other traffic reaches it.

**The timer is new, and so is the clock.** `altcanton-sync` names no `SystemTime`, `Instant` or
`tokio::time` anywhere today, and `Aggregator` takes `now` and `backstop` as opaque `u64`s that it
only adds and compares. Task 4 configures `deadline_backstop_ms` in milliseconds, so `now_ms()`
must read the same scale: `SystemTime::now().duration_since(UNIX_EPOCH)` as saturating
milliseconds. Write it once in `mediator.rs` and call it from both places above, so `deadline_at`
and the tick can never come from two different clocks.

**Without the tick arm, `deadline_backstop_ms` has no consumer at all.** A loop that wakes only on
`inbox.recv()` never calls `on_clock`, so the backstop cannot fire in exactly the case its own doc
comment says it exists for, and Task 4 configures a setting nothing reads. **A reviewer should
choose between the tick arm above and dropping `deadline_backstop_ms` from Task 4 until B2.**
Shipping the setting without the timer is the one option that is wrong on its own terms.

- [ ] **Step 4: Spawn it from `main`**

In `crates/altcanton-sync/src/main.rs`, after `let handle = SequencerHandle::spawn(1024);`:

```rust
    let mediator_cfg = cfg.mediator_config();
    let inbox = handle.subscribe(mediator_cfg.mediator.clone()).await;
    tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, "mediator subscribed");
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), mediator_cfg, inbox));
```

**The event comes after the subscription and before the spawn**, so a log line saying the mediator
subscribed is written only once it has. The earlier order logged it before either had happened.

- [ ] **Step 5: Run the group**

Run: `cargo test -p altcanton-sync`
Expected: green, both new tests passing.

- [ ] **Step 6: Prove each new test can fail**

Delete the `check_tree` call. Expected: `a_malformed_tree_is_rejected_without_waiting_for_a_response` goes red and the other does not. Restore. Then make `on_response` a no-op. Expected: the approve test times out or fails, and the malformed one does not. Restore.

**Then delete the `tick.tick()` arm.** If nothing goes red, the backstop has no test. Add one that
starts an aggregation, sends no response and sends no further traffic, then asserts a `Timeout`
verdict arrives. Give that test a low `deadline_backstop_ms` so it does not wait thirty seconds. A
test that advances the sequence instead proves `on_sequence`, which the first test already covers,
and leaves the backstop unproven.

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
Record the total and each group's count. The baseline is 556, measured at `b791628`. This branch is based on `1851322`, whose two
extra commits add a permission list and documents and no test, so 556 still stands.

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

Run: `just sabotage`. B1 adds tests to `altcanton-participant`, `altcanton-view` and
`altcanton-sync`, and rewrites three in `altcanton-validation`. None of them calls `create_args` or
`exercise_args`, so no cell should move. **Confirm that rather than assuming it**, and never edit a cell by hand. Do not run it while another session holds the checkout.

- [ ] **Step 7: Write the PR body**

Cover what changed, why, how it was tested with the counts above, and the key decisions — §19 points 8, 9 and 10. Say outright that **B1 changes nothing on the wire** and that issue #74 stays open until B2 measures it.

---

## Self-review

**Spec coverage.** B1 covers PR B items 2 (§9's order, Task 3), 4 (the mediator in the synchronizer, Task 5) and 8 (§13's settings, Task 4), plus §19 points 8 and 9 (Tasks 1 and 2). **B2 carries items 1, 3, 5, 6, 7, 9 and 10** — the submitter, the reason-code mapping for `InclusionError` and `SeedError`, the two-phase apply loop, `ApplyOutcome`'s partly-applied case, the root hash on the `Transaction` node, the demo's verdict narration, and §16's privacy test.

**The four decisions are taken, and "Decisions the pilot took" above records them.** Two things
still deserve a reviewer's push.

Task 1's sweep is three of four. Check 4 turns a `StoreError` into an `Inconsistent` rejection at
`consistency.rs:73`, a layer below the check itself, in Layer 1 code that
`altcanton-ledger::validate_and_commit` also calls. §19 point 8 was decided believing check 8 was
the only instance. The count is four. B1 fixes three and leaves check 4 for a decision that has to
weigh Layer 1's callers, and Task 3's `whole_subtree_checks` calls the unfixed one.

`check_envelope_grounding` answers per envelope, and Task 3 folds one answer into every view in
the envelope, including views the ungrounded party has nothing to do with. §11 has a participant
keep a failed view's passing siblings, and this coarse answer works against that. Decision 1 makes
it visible rather than hiding it: with a verdict per view, one ungrounded party now fails a list of
views instead of a list of tops. If a reviewer decides grounding must answer per view, that
function's signature changes and Task 3 grows.
