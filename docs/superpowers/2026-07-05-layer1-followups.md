# alt-canton Layer 1 — Post-Review Follow-Ups

Source: whole-branch review of `feature/layer1-core-ledger` (66d5b7b..73486ae), 2026-07-05.
Verdict: **merge with fixes** — no Critical (the Task-10 rollback Critical is fixed and verified). Items below are open for triage before merge / as follow-ups. Each is tagged with the reviewer's severity.

## Awaiting pilot decision (asked during execution; pilot away)

- **I1 (Important) — concurrency gap vs spec §9.** `validate_and_commit` (`ledger/src/lib.rs:28-33`) takes the read snapshot in autocommit reads *before* `store.commit()` opens its transaction. The in-commit lock+guard closes the double-spend window only for **consuming** exercises (`commit.rs:link_consumes`); a **non-consuming Exercise or Fetch** whose Existing target is archived by a concurrent commit between snapshot and commit is written without a re-check (`commit.rs:link_target` does not re-validate active status) — a §7.1 violation. This contradicts §9's "one serializable transaction" wording. Options put to pilot: (a) fix code — re-check target active inside the commit txn for TARGET edges (mirror link_consumes); (b) document + defer (reword §9 to state the narrowing, ticket the code fix); (c) accept for Layer 1 (consensus serializes upstream) and reword §9. **Recommended: (a).**
- **I2 (Important) — nested-tree commit untested + duplicated traversal.** `wire_tree_edges`/`wire_children` (`commit.rs:202-232`) recompute preorder independently of `Transaction::preorder()` with no compiler-enforced link; every real-store commit test is flat (no Exercise-with-consequences committed end-to-end). Fix: add an integration test committing a nested tree (assert CONSEQUENCE edges + `index` order); ideally have `commit` consume `preorder()` rather than re-walk.
- **I3 (Important) — Fetch has zero test coverage** at any level (consistency/authorization/projection/fixtures/integration), despite being a pilot-confirmed first-class feature (§5, §12 #5) with an active-target rule and a primary divulgence role. Fix: add fetch consistency (active/archived target), authorization (actors ⊆ scope), and divulgence tests.
- **I4 (Important) — §11 #1 property coverage weak.** One trivial inline proptest (`testkit/src/lib.rs:46-62`); no general `Transaction` generator; real-store invariant iterates 3 hardcoded names. Fix: add a `Transaction` strategy asserting consistency/authorization/projection invariants, a subset against real Neo4j.

## Cheap accuracy fixes recommended before merge

- **Minor — `graph_integrity_after_commit` near-vacuous + overclaiming comment** (`ledger/tests/success_criteria.rs:6-7,18,20`): discards each `validate_and_commit` result (`let _ =`) so it passes even if all commits fail; comment claims a causal-DAG acyclicity check that is not implemented (only a dangling-edge check exists). Fix: assert the seeding commits succeed; implement or delete the acyclicity claim.
- **Minor — stale scaffolding comment** "Authorization rules — filled in Task 5" (`validation/src/authorization.rs:1`).

## Tracked Minor follow-ups (non-blocking)

- `_lock` residue left permanently on archived `Created` nodes (`commit.rs:176`); `REMOVE` it alongside the `tmp_offset`/`tmp_idx` cleanup (`commit.rs:83`).
- Dead `CONSUMES {target:$cid}` edge property (`commit.rs:179`) — written, never read (status uses edge existence); reconcile with the spec's "no duplicated target property" or drop.
- `ContractInfo.observers` prefetched but never consumed by any Layer-1 check (`reads.rs:29-30,48`) — forward-looking dead data.
- Asymmetric commit defensiveness: `link_target` silently no-ops on absent target; `resolve` panics on missing local id (`commit.rs:141`) — both assume a pre-validated tx; document the precondition or add defensive errors.
- `walk_indexed` (`projection.rs:38`) duplicates `preorder()`'s traversal (same fragility class as I2, lower stakes — pure and tested).
- Global Counter write-lock serializes all commits (throughput bottleneck) — accepted for Layer 1; revisit in later layers.
- Redundant nested `#[cfg(test)] mod fixture_tests` (`testkit/src/lib.rs:64`).
- Per-task Minor coverage gaps: no Local-target unit tests in consistency/authorization/projection; consistency duplicate-`local_id` guard untested; `SnapshotStore` "never-prefetched" fallback untested; `snapshot_for` is N+1 (batch later); Task-2 preorder test covers only a 2-level tree.

## From PR #1 review (fix delta) — non-blocking follow-ups

- I4 generator coverage is narrow: single submitter/signatory, no observers/choice-observers/multi-party authorization, and never references an `Existing` (cross-tx) contract. Strengthen the `arb_valid_transaction` strategy later.
- Test name `double_archive_is_rejected_by_uniqueness_constraint` is a misnomer (rejection is via the app-level commit lock+guard, not a DB constraint). Rename when convenient.
