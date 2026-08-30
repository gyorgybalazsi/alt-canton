# 3d branch one — the view tree, decomposition, and conformance over one core

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the in-memory view tree, the decomposition that produces it from a
transaction, and the two recipient checks that need no wire — §9's check 2 (contract ids
and node seeds) and check 3 (conformance) — together with the `altcanton-execution` entry
point that runs one view core.

**Architecture:** `altcanton-validation` gains three modules. `view.rs` holds the view
types and the reassembly that turns a view and its subviews back into the subtree they
came from. `decompose.rs` holds §6.1's split, merging a child into its parent's core when
their informee roles match exactly. `seeds.rs` holds check 2. `altcanton-execution` gains
`Interpreter::run_core`, which runs a core's topmost action under a node seed the caller
supplies rather than deriving every seed from a transaction seed, and
`check_view_conformance`, which compares the result against the reassembled subtree.
`ComponentRegistry` gains wasmtime's compilation cache.

**Tech Stack:** Rust 1.97.1, edition 2024. `wasmtime` 45 (the `cache` feature is already on,
by default). `sha2` through `altcanton-model`. No new direct dependency except `tracing` in
`altcanton-execution`.

**Spec:** `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`.
Read §6.1, §6.2, §6.3, §6.4, §9, §12, §16, §17 and §19 decision 3 before starting.

**Branch:** `feature/3d-view-conformance` off `main` at `617fa04`.

## Global Constraints

- Rust 1.97.1 exactly, pinned in `rust-toolchain.toml`. Do not change the pin.
  CORRECTED AFTER EXECUTION — see Correction 7. This plan said 1.93 throughout, which is
  `Cargo.toml`'s `rust-version`, not the pin.
- `cargo fmt --all --check` is not a gate. Never reformat an existing line. Write a new
  line in the style of the file it joins.
- `just lint` must exit 0. `main` carries 7 clippy warnings today; do not add an eighth.
- Never run `cargo clippy --fix` on `altcanton-contract`.
- `altcanton-contract` must not gain a dependency on `altcanton-model`. This plan does not
  touch `altcanton-contract`.
- Run the suite in six groups, never one command. The commands are in `CLAUDE.md`.
- The repository is Apache-2.0. Reimplement, never port. Any decision derived from
  Canton's code names the file, the symbol, and the date its source was read.
- Every assertion must be proved able to fail before it is trusted, and each must turn its
  own assertion red rather than a neighbouring one.
- Stage new files by name. `git status --short | grep -v '^??'` drops untracked files.

## What this branch does not build

Named here so a reviewer knows an absence is deliberate, not an oversight.

- **§6.6's view hash, the inclusion spine, and §9's check 1.** §20 records the hash design
  as newly written and unbuilt, and calls it the largest single piece the third branch
  carries. Nothing in this branch anticipates it.
- **The wire.** No `confirmation.proto`, no reason codes, no addressed delivery. §7.2's
  code table stays untouched.
- **The mediator, the verdict, and §9's checks 4 through 8.** Checks 5, 6 and 7 are the
  authorization and informee half of §18's theorem, and §16's tests for them need a
  delivered view and a vote. Branch two.
- **The checks a recipient runs on a view's *declared* informees and threshold.**
  Decomposition computes both, and §16's "a declared view whose threshold is not the count
  of its confirming parties" is the mediator rejecting a view somebody else declared. This
  branch has no somebody else, so `View::threshold` is written here and read there.
- **Any change to a binary, the demo, or the apply path.** `pipeline.rs` does not gain
  re-interpretation here; §12 puts it there when a delivered confirmation request exists to
  re-interpret, which is branch three.

## Three decisions this plan makes, with their reasons

Each is a choice the design left to the plan. A reviewer should read these first.

1. **`decompose` reads one `ContractIndex`, not a `LedgerStore`.** A view carries its
   core's input contracts (§6.3 item 3), and `LedgerStore::contract_info` returns
   stakeholders without a code ref or arguments, so it cannot fill them. `LedgerStore` also
   answers a missing contract with an empty `ContractInfo` rather than an error, which
   would silently produce a view whose informee set is wrong. `ContractIndex` holds full
   content and reports a missing target as `DecomposeError::MissingInput`.

2. **Check 2 ships in this branch, though `HANDOVER.md` lists three deliverables and this
   is a fourth.** Without it, `CoreAction::node_seed` is data no code reads: conformance
   re-derives every seed below the topmost from the topmost itself and never consults the
   declared ones. A branch that carries a field nothing checks invites a reviewer to ask
   why the field is there. Check 2 is about forty lines, needs nothing from the wire, and
   makes every field of `View` load-bearing.

3. **`altcanton-execution` gains `tracing`, for one warning.** The compilation cache is an
   optimization, so a process that cannot open its cache directory must run slowly rather
   than refuse to start. A silent fallback is a conceded gap with no disposition. The event
   carries no `node` field, because this crate is a library and has no node identity;
   `CLAUDE.md`'s rule binds events that have a node in scope, and this one does not. The
   caller's `participant` span supplies the context when there is one.

---

## Corrections after execution

**This plan was written before the code and shipped with it.** Where execution proved a
prescription wrong, the original text stays visible and carries an inline
`CORRECTED AFTER EXECUTION` marker pointing here, so the reasoning stays readable and the
next reader is not sent somewhere the code does not go. Read a marked block as history.

**Correction 1 — `ReassemblyError::SubviewUnreachable` does not exist.** The plan defined the
variant and a `seen_sub` vector to raise it. Task 1's review proved the variant unreachable:
for it to be returned, `build` must return `Ok`, every core action must be seen, and some
subview must be unseen — but a subview's anchor names a core action, so an unseen subview
hangs from a core action `build` never reached, and the `seen_core` scan immediately above
reports that core action first. `Unreachable { core_index }` is also the better diagnostic,
naming the cause where the deleted variant named a symptom. The variant, the `seen_sub`
vector, its check, and `build`'s `seen_sub` parameter are all absent from the code. The
argument moved into a comment on the surviving `seen_core` check.

Two tests the plan's Step-3 list omitted were added in the same fix round, for
`SubviewAnchorOutOfRange` and `InSubview`. Task 1 therefore has 11 view tests, not the 9 its
Step 8 states.

**Correction 2 — Task 3's test list missed two whole paths, and has ten tests, not six.**
§9's check 2 covers two cases, a parent inside a core and a parent across views. Every fixture
the plan wrote produces a single-action core, so the first case had no test: nothing ever built
a `CoreAction` whose `parent` names another entry of the same core, leaving the `NodeSeed`
comparison and the interior `AnchorOutOfRange` unexercised. Sabotaging that branch passed all
six tests **and** both of Step 6's directions — the failure mode CLAUDE.md names, where a test
per outcome passes while an entire path writes nothing.

The recursion into subviews had the same defect. Deleting `check_seeds_and_ids(&sub.view)?`
left all six green, because the two tests that perturb a subview call the function on the
subview directly and never traverse the recursive call.

Four tests were added: a `folded_view()` fixture that `decompose` genuinely folds, three tests
on it, and one that corrupts a subview and enters from the view above. Each new path was
sabotaged separately, and each sabotage reddened exactly its own test.

**The lesson, for whoever writes branch two's plan:** a test list assembled per error variant
is not a test list per code path. Ask of every branch which fixture reaches it, and write the
fixture down beside the test.

**Correction 3 — Task 4's `Layered` reader needed a test the plan did not list.** The same
defect a third time. `Layered::resolve` propagates a backend error instead of falling back,
and the plan's doc comment explains why — but no fixture could produce one, because
`InMemoryContracts::resolve` only ever returns `NotFound`. Widening the arm to
`Err(_) => self.back.resolve(id)` would have passed every test in the repository while turning
a reported fault into a wrong answer. `reader.rs`'s `mod tests` gains a `FailingReader` and
`layered_propagates_a_backend_error_without_falling_back`.

Three instances in four tasks. When a plan's prose explains why a branch exists, that prose is
the signal a test is owed — the explanation and the fixture should be written together.

**Correction 4 — Task 5's `check_view_conformance` had dead code and a duplicated mapping, and
has 13 tests, not 9.** Three changes, all found by the task's own implementer before review:

- The plan called `view.subtree()` and then `view.topmost()`. `subtree()` calls `topmost()`
  internally as its first act, so the second call's `map_err` could never fire. The code
  **reorders** them — `topmost()` first — which makes both `Reassembly` sources live and needs
  no API change. Note honestly that the accompanying test does *not* discriminate between the
  two orderings: both produce a `Reassembly` error. The fix rests on reading `View::subtree`,
  not on that test.
- The four `ExErr` arms were verbatim identical to `check_conformance`'s. The code extracts one
  `error_of(e: ExErr) -> ConformanceError` used by both, so the existing transaction-path tests
  cover the mapping for the view path too.
- The `Create` and `Fetch` arms of the topmost-action match had no test, and neither did
  `MissingCode` through the view path. Four tests were added.

**A note on where this one was caught.** Tasks 1, 3 and 4 needed a reviewer to find the
untested-branch defect. Task 5's dispatch asked the implementer to walk its own new branches
and name which test reached each, and it returned `DONE_WITH_CONCERNS` listing all four gaps
before any reviewer saw the diff. That question is cheap and belongs in every implementer
dispatch.

**Correction 5 — the six-group suite does NOT verify §12's concurrency caveat, and Task 6's
Step 8 claimed it does.** §12 requires that wasmtime's cache be proved safe for concurrent
access rather than assumed safe. Task 6 covers part of that: four threads drive registries
through one cloned `Cache`. The plan then asserted the suite covers the rest, because separate
test binaries share the default cache directory. Task 7's implementer checked and reported
that this is wrong. `cargo test` runs a group's binaries **sequentially**, so many processes
touch the directory over a run and never two at the same moment.

**What is verified:** threads sharing one `Cache` concurrently, and many processes using the
directory in sequence, across a 405-test run with no cache failure or corruption.
**What is not:** two processes writing that directory simultaneously.

**Named accept, by the controller.** Forcing the unverified case needs both processes cold,
which needs deleting the developer's real wasmtime cache — a destructive act outside the
worktree that this loop will not take unilaterally. The residual risk is low for a reason that
can be read rather than run: wasmtime writes each entry to a lock path and `fs::rename`s it
into place, which is atomic on POSIX, at `wasmtime-internal-cache-45.0.3/src/lib.rs:332-340`.
A torn entry would surface as a cache miss, not as a wrong compilation. **Branch two should
close this properly** by spawning two cold processes against one temporary directory.

**SUPERSEDED — the accept above no longer stands, and this branch closed it. See Correction 6.**
The pilot asked for the gap closed here rather than deferred. The test spawns two cold
processes against a temporary directory, exactly as the sentence above proposed, so no
developer cache is touched and nothing is accepted.

**Correction 7 — this plan named the wrong Rust version, twice.** It said Rust 1.93 in its Tech
Stack and its Global Constraints, and every task dispatch repeated it. `rust-toolchain.toml`
pins `channel = "1.97.1"`. The 1.93 is `Cargo.toml`'s `rust-version`, which is the minimum a
consumer needs — a different question, and `CLAUDE.md` draws exactly that distinction. Nothing
broke, because nobody changed the pin and every run used the real toolchain. The error is worth
recording because a later plan that copies this constraints block inherits it: branch two's plan
states 1.97.1 correctly, and it is the one to copy.

**Correction 6 — this branch closed its own accept, cleared eight deferred minors, and found a
defect in the test that closed the accept.**

`crates/altcanton-execution/tests/compile_cache.rs` gains
`two_processes_sharing_one_cache_directory_produce_usable_entries`. It creates an empty
directory, spawns two child processes into it before waiting on either, and then proves a fresh
`Cache` over that directory finds hits. The children are two real OS processes sharing no
`Cache` handle, which is what §12's caveat is about. The thread test stays beside it: it proves
a different property, that one handle survives concurrent use.

**Two traps came out of writing it, and both are worth more than the test.**

The first is a sabotage that does not discriminate. Redirecting **one** child away from the
shared directory leaves the test green, because a single writer fully populates whatever
directory it is given and the parent still sees hits. Both children must be redirected. Anyone
who later "simplifies" that sabotage to one child stops proving anything.

The second is worse, because it was silent. A child is itself a libtest binary, so it prints
its own `test result: ok. 1 passed` line. With inherited stdio that line lands in the crate's
test log, and `CLAUDE.md`'s suite-total recipe sums every line matching that pattern. The
workspace group read 325 where the truth was 323. **A test can corrupt the measurement that
judges the whole suite**, and this repository has no CI, so that measurement is the only gate.
The children's streams are piped now, and `wait_with_output()` keeps their output for a failure
message. The comment above the spawn says why, so nobody restores `--nocapture` for debugging
and quietly re-breaks the count.

**The eight minors** are cleared: `Role`'s unused `Ord`, a `debug_assert` that could not fail,
`SeedError::AnchorOutOfRange` split into `ParentAnchorOutOfRange { core_index, names }` and
`SubviewAnchorOutOfRange { subview, names }`, so a caller can tell which anchor was wrong —
Task 3's text still shows the single variant, under inline markers. The single variant served
two raise sites — the shape Correction 2 found leaves a path unexercised. Naming each site made
the two paths separable by a test. `finish()` taking
rather than cloning its submitters, a depth-2 subview recursion test, and two tests reaching
`ExErr::Reject` and `ExErr::Trap` through the view path.

**One was deliberately not removed.** `DecomposeError::Store` cannot fire, because `decompose`
takes a concrete `&ContractIndex` whose lookup is infallible. It stays, with a doc comment
saying so, because the `map_err` is what the type system requires where `action_informees` is
generic over `LedgerStore`. Deleting it would force an `.expect()` that becomes a live panic the
day `decompose` accepts a real store. An unreachable arm that a signature change makes reachable
is not the same as dead code.

---

## File structure

**Created:**

| File | Responsibility |
|---|---|
| `crates/altcanton-validation/src/view.rs` | The view types (§6.1–§6.3), `ContractIndex`, and `View::subtree` — reassembly, the inverse of the split. |
| `crates/altcanton-validation/src/decompose.rs` | §6.1's split: informee roles per action, the fold predicate, the core-and-subview construction. |
| `crates/altcanton-validation/src/seeds.rs` | §9's check 2: declared node seeds and declared contract ids. |
| `crates/altcanton-validation/tests/decompose.rs` | The decomposition and reassembly tests §16 names. |
| `crates/altcanton-validation/tests/view_seeds.rs` | The check-2 tests §16 names, both polarities. |
| `crates/altcanton-execution/tests/core_entry.rs` | `Interpreter::run_core` against a hand-built core. |
| `crates/altcanton-execution/tests/view_conformance.rs` | §9 check 3, and the boundary it does not cover. |
| `crates/altcanton-execution/tests/compile_cache.rs` | The cache is used, and it survives concurrent registries. |

**Modified:**

| File | Change |
|---|---|
| `crates/altcanton-model/src/ids.rs:4-13` | `string_id!` gains `PartialOrd, Ord`, so `PartyId` and `ContractId` key a `BTreeMap`. |
| `crates/altcanton-validation/src/lib.rs` | Three new modules, and their re-exports. |
| `crates/altcanton-validation/src/projection.rs` | `action_informees` and its helpers become `pub(crate)`; `action_confirmers` joins them. |
| `crates/altcanton-execution/src/builder.rs:14-97` | `FrameSeed`, `PartialTx::for_core`, `finish_actions`. |
| `crates/altcanton-execution/src/reader.rs` | `Layered`, and `InMemoryContracts::from_inputs`. |
| `crates/altcanton-execution/src/interp.rs:231-303` | `run_one`, `run_core`, and the shared builder unwrap. |
| `crates/altcanton-execution/src/conformance.rs` | `check_view_conformance` and two new error variants. |
| `crates/altcanton-execution/src/host.rs:121-152` | The compilation cache. |
| `crates/altcanton-execution/Cargo.toml` | `tracing`. |
| `CHANGELOG.md`, `HANDOVER.md` | The record. |

---

## Task 1: The view types, and reassembly

**Files:**
- Modify: `crates/altcanton-model/src/ids.rs:4-13`
- Create: `crates/altcanton-validation/src/view.rs`
- Modify: `crates/altcanton-validation/src/lib.rs`
- Test: the `mod tests` at the foot of `crates/altcanton-validation/src/view.rs`

**Interfaces:**
- Consumes: `altcanton_model::transaction::{Action, Create, Exercise, Fetch}`,
  `altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed}`,
  `altcanton_model::fieldmap::FieldMap`, `crate::store::{ContractInfo, ContractStatus,
  LedgerStore, StoreError}`.
- Produces: `Role`, `Informee`, `CoreExercise`, `CoreKind`, `Anchor`, `CoreAction`,
  `Subview`, `InputContract`, `View`, `ContractIndex`, `ReassemblyError`,
  `View::topmost() -> Result<usize, ReassemblyError>`,
  `View::subtree() -> Result<Action, ReassemblyError>`,
  `View::inputs_deep() -> Vec<InputContract>`,
  `ContractIndex::{new, insert, get}` and `impl LedgerStore for ContractIndex`.

- [ ] **Step 1: Give the string ids a total order**

`PartyId` keys the role map that §6.1's fold predicate compares, and `ContractId` keys the
input index. Both need `Ord`. In `crates/altcanton-model/src/ids.rs`, change the derive
list inside `string_id!`:

```rust
macro_rules! string_id {
    ($name:ident) => {
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);
    };
}
```

Nothing else changes. `derive_contract_id` already sorts party sets through `put_parties`,
and existing call sites that compare `a.0.cmp(&b.0)` keep working — do not rewrite them.

- [ ] **Step 2: Run the model's tests, to prove the derive changed nothing**

Run: `cargo test -p altcanton-model`
Expected: PASS, with the same count as before the edit. Record the count.

- [ ] **Step 3: Write the failing reassembly tests**

Create `crates/altcanton-validation/src/view.rs` holding only this test module for now, so
the tests name the API before it exists:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::fm;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }
    fn seed(b: u8) -> Seed { Seed([b; 32]) }

    fn create(id: &str) -> CoreKind {
        CoreKind::Create(Create {
            contract_id: ContractId(id.into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(p("alice")),
            observers: vec![],
            arguments: fm!{"n" => 1i64},
        })
    }

    fn exercise(target: &str) -> CoreKind {
        CoreKind::Exercise(CoreExercise {
            target: ContractId(target.into()),
            choice: "Do".into(),
            actors: NonEmpty::one(p("alice")),
            choice_observers: vec![],
            argument: fm!{},
            consuming: false,
        })
    }

    /// A view of one exercise, holding one folded create under it and one
    /// subview beside that create.
    fn two_children() -> View {
        View {
            core: vec![
                CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") },
                CoreAction { node_seed: seed(2),
                    parent: Some(Anchor { core_index: 0, position: 0 }), kind: create("c0") },
            ],
            inputs: vec![],
            informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
            threshold: 1,
            subviews: vec![Subview {
                anchor: Anchor { core_index: 0, position: 1 },
                view: View {
                    core: vec![CoreAction { node_seed: seed(3), parent: None, kind: create("c1") }],
                    inputs: vec![],
                    informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                    threshold: 1,
                    subviews: vec![],
                },
            }],
        }
    }

    #[test]
    fn a_view_reassembles_its_core_and_its_subviews_into_one_subtree() {
        let action = two_children().subtree().unwrap();
        let ex = match &action { Action::Exercise(e) => e, _ => panic!("expected an exercise") };
        assert_eq!(ex.consequences.len(), 2);
        // Position 0 is the folded create; position 1 is the subview's.
        match &ex.consequences[0] { Action::Create(c) => assert_eq!(c.contract_id.0, "c0"), _ => panic!() }
        match &ex.consequences[1] { Action::Create(c) => assert_eq!(c.contract_id.0, "c1"), _ => panic!() }
    }

    /// §16: a wrong subview anchor that a recipient detects. Moving the
    /// subview to position 2 leaves position 1 empty, and a consequence list
    /// with a hole is not a subtree.
    #[test]
    fn a_subview_anchored_past_the_end_leaves_a_gap() {
        let mut v = two_children();
        v.subviews[0].anchor.position = 2;
        assert_eq!(v.subtree(), Err(ReassemblyError::PositionGap { core_index: 0, missing: 1 }));
    }

    /// §16: a wrong core parent anchor that a recipient detects. The create now
    /// claims position 1, which the subview already holds.
    #[test]
    fn two_children_claiming_one_position_are_rejected() {
        let mut v = two_children();
        v.core[1].parent = Some(Anchor { core_index: 0, position: 1 });
        assert_eq!(v.subtree(), Err(ReassemblyError::DuplicatePosition { core_index: 0, position: 1 }));
    }

    #[test]
    fn an_anchor_naming_a_core_action_that_does_not_exist_is_rejected() {
        let mut v = two_children();
        v.core[1].parent = Some(Anchor { core_index: 7, position: 0 });
        assert_eq!(v.subtree(), Err(ReassemblyError::ParentOutOfRange { child: 1, names: 7 }));
    }

    /// A create has no consequences, so nothing may hang from it.
    #[test]
    fn a_child_anchored_to_a_create_is_rejected() {
        let mut v = two_children();
        v.core[0].kind = create("c9");
        assert_eq!(v.subtree(), Err(ReassemblyError::NotAnExercise { core_index: 0, position: 0 }));
    }

    #[test]
    fn a_core_with_no_topmost_action_is_rejected() {
        let mut v = two_children();
        v.core[0].parent = Some(Anchor { core_index: 1, position: 0 });
        assert_eq!(v.subtree(), Err(ReassemblyError::NoTopmost));
    }

    #[test]
    fn a_core_with_two_topmost_actions_is_rejected() {
        let mut v = two_children();
        v.core[1].parent = None;
        assert_eq!(v.subtree(), Err(ReassemblyError::TwoTopmost { first: 0, second: 1 }));
    }

    /// Two core actions pointing at each other are in range and at distinct
    /// positions, and are still not part of the tree. Only reachability sees it.
    #[test]
    fn a_core_action_that_hangs_below_nothing_is_rejected() {
        let mut v = two_children();
        v.core.push(CoreAction { node_seed: seed(4),
            parent: Some(Anchor { core_index: 3, position: 0 }), kind: exercise("u") });
        v.core.push(CoreAction { node_seed: seed(5),
            parent: Some(Anchor { core_index: 2, position: 0 }), kind: create("c2") });
        assert_eq!(v.subtree(), Err(ReassemblyError::Unreachable { core_index: 2 }));
    }

    #[test]
    fn inputs_deep_unions_the_subviews_inputs_and_dedups_by_id() {
        let mut v = two_children();
        let shared = InputContract {
            contract_id: ContractId("t".into()), code_ref: CodeRef::new("m", "T"),
            signatories: vec![p("alice")], observers: vec![], arguments: fm!{"n" => 1i64},
        };
        let only_below = InputContract {
            contract_id: ContractId("u".into()), code_ref: CodeRef::new("m", "T"),
            signatories: vec![p("bob")], observers: vec![], arguments: fm!{"n" => 2i64},
        };
        v.inputs = vec![shared.clone()];
        v.subviews[0].view.inputs = vec![shared, only_below];
        let ids: Vec<String> = v.inputs_deep().into_iter().map(|c| c.contract_id.0).collect();
        assert_eq!(ids, vec!["t".to_string(), "u".to_string()]);
    }
}
```

- [ ] **Step 4: Run the tests to verify they fail**

Add `pub mod view;` to `crates/altcanton-validation/src/lib.rs`, then run:
`cargo test -p altcanton-validation --lib view`
Expected: FAIL — the compiler cannot find `View`, `CoreAction`, and the rest.

- [ ] **Step 5: Write the types**

Put this above the test module in `crates/altcanton-validation/src/view.rs`:

```rust
//! The view tree (§6.1–§6.3 of the 3d design), and the inverse of the split:
//! reassembling a view and its subviews into the subtree they came from.
//!
//! There are no hashes here. §6.6's field-wise view hash and the per-view
//! inclusion spine arrive with the branch that puts views on the wire, and
//! nothing in this file anticipates them.

use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use altcanton_model::fieldmap::FieldMap;
use altcanton_model::transaction::{Action, Create, Exercise, Fetch};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use std::collections::BTreeMap;

/// An informee's role in one view (§6.2). A confirming party has authority over
/// one of the core's actions and votes on the view. A plain informee sees the
/// view, checks the view, and never votes.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Role { Confirming, Plain }

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Informee { pub party: PartyId, pub role: Role }

/// An exercise without its consequences. A view's core holds actions; the
/// consequences that did not fold in are subviews, and the ones that did are
/// core actions of their own.
#[derive(Clone, PartialEq, Debug)]
pub struct CoreExercise {
    pub target: ContractId,
    pub choice: String,
    pub actors: NonEmpty<PartyId>,
    pub choice_observers: Vec<PartyId>,
    pub argument: FieldMap,
    pub consuming: bool,
}

/// `Create` and `Fetch` carry no consequences already, so they are reused whole.
#[derive(Clone, PartialEq, Debug)]
pub enum CoreKind { Create(Create), Exercise(CoreExercise), Fetch(Fetch) }

/// Where a child hangs: the core action it belongs to, and its position among
/// that action's consequences. Explicit rather than positional, so a wrong
/// anchor is detectable and a missing child does not shift every later one
/// (§6.3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Anchor { pub core_index: usize, pub position: u32 }

/// One action of a core, the seed it was minted under (§6.3 item 1), and the
/// anchor that says where it sits (§6.3 item 8). The core's topmost action
/// carries no anchor.
#[derive(Clone, PartialEq, Debug)]
pub struct CoreAction { pub node_seed: Seed, pub parent: Option<Anchor>, pub kind: CoreKind }

#[derive(Clone, PartialEq, Debug)]
pub struct Subview { pub anchor: Anchor, pub view: View }

/// A contract a view carries so its core can be re-interpreted (§6.3 item 3).
/// A recipient is often an informee through `actors` alone and has never stored
/// the target, so the view has to supply it.
#[derive(Clone, PartialEq, Debug)]
pub struct InputContract {
    pub contract_id: ContractId,
    pub code_ref: CodeRef,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
    pub arguments: FieldMap,
}

/// §6.3's eight things a view holds. The two anchors are fields of `CoreAction`
/// and `Subview` rather than lists of their own, which is why six fields carry
/// eight items.
#[derive(Clone, PartialEq, Debug)]
pub struct View {
    pub core: Vec<CoreAction>,
    pub inputs: Vec<InputContract>,
    pub informees: Vec<Informee>,
    pub threshold: usize,
    pub subviews: Vec<Subview>,
}

/// The committed contracts a transaction references, keyed by contract id. A
/// decomposition reads a target's stakeholders from it and copies a view's
/// input contracts out of it.
///
/// A `BTreeMap` rather than the `HashMap` the rest of this crate uses: the
/// order it yields becomes the order of a view's `inputs`, and §6.6 will hash
/// that list.
#[derive(Clone, Default, Debug)]
pub struct ContractIndex(BTreeMap<ContractId, InputContract>);

impl ContractIndex {
    pub fn new() -> Self { Self::default() }
    pub fn insert(&mut self, c: InputContract) { self.0.insert(c.contract_id.clone(), c); }
    pub fn get(&self, id: &ContractId) -> Option<&InputContract> { self.0.get(id) }
}

/// The stakeholder half of an input contract, so a decomposition reuses
/// `projection`'s informee rules instead of restating them.
///
/// `status` is always `Unknown`, and deliberately: this index records what a
/// contract *is* and nothing about whether it is still active.
/// `check_consistency_tolerant` passes an `Unknown` target, so a caller that
/// hands this to Layer 1 by mistake gets tolerance rather than a wrong `Active`.
impl LedgerStore for ContractIndex {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        Ok(match self.0.get(id) {
            Some(c) => ContractInfo { status: ContractStatus::Unknown,
                signatories: c.signatories.clone(), observers: c.observers.clone() },
            None => ContractInfo { status: ContractStatus::Unknown,
                signatories: vec![], observers: vec![] },
        })
    }
}
```

- [ ] **Step 6: Write the reassembly**

Append to `crates/altcanton-validation/src/view.rs`, still above the tests:

```rust
/// Why a view and its subviews do not reassemble into a subtree. Every variant
/// is a wrong anchor or a wrong shape, which is what §6.3 made the anchors
/// explicit to catch.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ReassemblyError {
    NoTopmost,
    TwoTopmost { first: usize, second: usize },
    ParentOutOfRange { child: usize, names: usize },
    SubviewAnchorOutOfRange { subview: usize, names: usize },
    NotAnExercise { core_index: usize, position: u32 },
    DuplicatePosition { core_index: usize, position: u32 },
    PositionGap { core_index: usize, missing: u32 },
    Unreachable { core_index: usize },
    SubviewUnreachable { subview: usize },   // CORRECTED AFTER EXECUTION — see Correction 1
    InSubview { subview: usize, source: Box<ReassemblyError> },
}

#[derive(Clone, Copy)]
enum Child { Core(usize), Sub(usize) }

/// The children of one core action, by position.
type Children = BTreeMap<usize, BTreeMap<u32, Child>>;

impl View {
    /// The one core action nothing in this view hangs from.
    pub fn topmost(&self) -> Result<usize, ReassemblyError> {
        let mut found: Option<usize> = None;
        for (i, a) in self.core.iter().enumerate() {
            if a.parent.is_none() {
                match found {
                    None => found = Some(i),
                    Some(first) => return Err(ReassemblyError::TwoTopmost { first, second: i }),
                }
            }
        }
        found.ok_or(ReassemblyError::NoTopmost)
    }

    /// Every input contract in this view's subtree, deduplicated by id and
    /// ordered by it. Re-running a core runs the whole subtree below it, so it
    /// needs the subviews' inputs as well as its own.
    pub fn inputs_deep(&self) -> Vec<InputContract> {
        let mut out = BTreeMap::new();
        self.collect_inputs(&mut out);
        out.into_values().collect()
    }

    fn collect_inputs(&self, out: &mut BTreeMap<ContractId, InputContract>) {
        for c in &self.inputs {
            out.entry(c.contract_id.clone()).or_insert_with(|| c.clone());
        }
        for s in &self.subviews {
            s.view.collect_inputs(out);
        }
    }

    /// The subtree this view and its subviews came from: §6.1's fold and §6.5's
    /// split, run backwards. §9's check 3 compares re-interpretation against it.
    pub fn subtree(&self) -> Result<Action, ReassemblyError> {
        let top = self.topmost()?;
        let mut children: Children = BTreeMap::new();
        for (i, a) in self.core.iter().enumerate() {
            let Some(anchor) = a.parent else { continue };
            if anchor.core_index >= self.core.len() {
                return Err(ReassemblyError::ParentOutOfRange { child: i, names: anchor.core_index });
            }
            place(&mut children, anchor, Child::Core(i))?;
        }
        for (i, s) in self.subviews.iter().enumerate() {
            if s.anchor.core_index >= self.core.len() {
                return Err(ReassemblyError::SubviewAnchorOutOfRange { subview: i, names: s.anchor.core_index });
            }
            place(&mut children, s.anchor, Child::Sub(i))?;
        }
        // CORRECTED AFTER EXECUTION — see Correction 1. Everything below that
        // mentions `seen_sub` was removed: the tracking, the check, and the
        // parameter `build` took for it.
        let mut seen_core = vec![false; self.core.len()];
        let mut seen_sub = vec![false; self.subviews.len()];
        seen_core[top] = true;
        let out = self.build(top, &children, &mut seen_core, &mut seen_sub)?;
        if let Some(i) = seen_core.iter().position(|v| !v) {
            return Err(ReassemblyError::Unreachable { core_index: i });
        }
        if let Some(i) = seen_sub.iter().position(|v| !v) {
            return Err(ReassemblyError::SubviewUnreachable { subview: i });
        }
        Ok(out)
    }

    fn build(&self, at: usize, children: &Children,
        seen_core: &mut [bool], seen_sub: &mut [bool]) -> Result<Action, ReassemblyError>
    {
        let kids = children.get(&at);
        Ok(match &self.core[at].kind {
            CoreKind::Create(c) => { deny_children(at, kids)?; Action::Create(c.clone()) }
            CoreKind::Fetch(f) => { deny_children(at, kids)?; Action::Fetch(f.clone()) }
            CoreKind::Exercise(ex) => {
                let mut consequences = Vec::new();
                if let Some(kids) = kids {
                    // A recipient holds the whole subtree (§6.5), so every
                    // consequence is either folded in or a subview. The
                    // positions must therefore fill 0..n with no hole.
                    for (expected, (&position, child)) in kids.iter().enumerate() {
                        if position != expected as u32 {
                            return Err(ReassemblyError::PositionGap { core_index: at, missing: expected as u32 });
                        }
                        consequences.push(match *child {
                            Child::Core(i) => {
                                seen_core[i] = true;
                                self.build(i, children, seen_core, seen_sub)?
                            }
                            Child::Sub(i) => {
                                seen_sub[i] = true;
                                self.subviews[i].view.subtree()
                                    .map_err(|e| ReassemblyError::InSubview { subview: i, source: Box::new(e) })?
                            }
                        });
                    }
                }
                Action::Exercise(Exercise {
                    target: ex.target.clone(), choice: ex.choice.clone(), actors: ex.actors.clone(),
                    choice_observers: ex.choice_observers.clone(), argument: ex.argument.clone(),
                    consuming: ex.consuming, consequences,
                })
            }
        })
    }
}

fn place(children: &mut Children, anchor: Anchor, child: Child) -> Result<(), ReassemblyError> {
    let slots = children.entry(anchor.core_index).or_default();
    if slots.insert(anchor.position, child).is_some() {
        return Err(ReassemblyError::DuplicatePosition {
            core_index: anchor.core_index, position: anchor.position });
    }
    Ok(())
}

fn deny_children(at: usize, kids: Option<&BTreeMap<u32, Child>>) -> Result<(), ReassemblyError> {
    match kids.and_then(|k| k.keys().next()) {
        None => Ok(()),
        Some(&position) => Err(ReassemblyError::NotAnExercise { core_index: at, position }),
    }
}
```

- [ ] **Step 7: Export the module**

In `crates/altcanton-validation/src/lib.rs`, add `pub mod view;` beside the other modules
and this re-export beside the existing ones:

```rust
pub use view::{Anchor, ContractIndex, CoreAction, CoreExercise, CoreKind, Informee,
    InputContract, ReassemblyError, Role, Subview, View};
```

- [ ] **Step 8: Run the tests to verify they pass**

Run: `cargo test -p altcanton-validation --lib view`
Expected: PASS, 9 tests. (CORRECTED AFTER EXECUTION — 11, see Correction 1.)

- [ ] **Step 9: Prove one assertion can fail**

Delete the `PositionGap` branch in `build` (return the child regardless of position), run
`cargo test -p altcanton-validation --lib view`, and confirm
`a_subview_anchored_past_the_end_leaves_a_gap` is the test that goes red. Restore the
branch. Record which tests reddened.

- [ ] **Step 10: Commit**

```bash
git add crates/altcanton-model/src/ids.rs crates/altcanton-validation/src/view.rs crates/altcanton-validation/src/lib.rs
git commit -m "Add the view tree and its reassembly"
```

---

## Task 2: Decomposition

**Files:**
- Modify: `crates/altcanton-validation/src/projection.rs:68-138`
- Create: `crates/altcanton-validation/src/decompose.rs`
- Modify: `crates/altcanton-validation/src/lib.rs`
- Test: `crates/altcanton-validation/tests/decompose.rs`

**Interfaces:**
- Consumes: everything Task 1 produced;
  `altcanton_model::transaction::{Transaction, PreorderNode}`;
  `altcanton_model::derive_node_seed`.
- Produces: `decompose(tx: &Transaction, index: &ContractIndex) -> Result<Vec<View>,
  DecomposeError>`, and `DecomposeError::{MissingInput(ContractId), Store(StoreError)}`.
  `projection::action_confirmers` becomes `pub(crate)`.

- [ ] **Step 1: Write the failing decomposition tests**

Create `crates/altcanton-validation/tests/decompose.rs`:

```rust
//! §6.1's split, and the fold predicate that decides it.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed, derive_node_seed};
use altcanton_validation::decompose::{decompose, DecomposeError};
use altcanton_validation::view::{Anchor, ContractIndex, CoreKind, InputContract, Role};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn input(id: &str, sigs: &[&str], obs: &[&str]) -> InputContract {
    InputContract {
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: sigs.iter().map(|s| p(s)).collect(),
        observers: obs.iter().map(|s| p(s)).collect(),
        arguments: fm!{"n" => 1i64},
    }
}

fn index(cs: Vec<InputContract>) -> ContractIndex {
    let mut ix = ContractIndex::new();
    for c in cs { ix.insert(c); }
    ix
}

fn create(id: &str, sigs: &[&str], obs: &[&str]) -> Action {
    Action::Create(Create {
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::new(sigs.iter().map(|s| p(s)).collect()).unwrap(),
        observers: obs.iter().map(|s| p(s)).collect(),
        arguments: fm!{"n" => 1i64},
    })
}

fn exercise(target: &str, actors: &[&str], cobs: &[&str], consuming: bool,
    consequences: Vec<Action>) -> Action
{
    Action::Exercise(Exercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::new(actors.iter().map(|s| p(s)).collect()).unwrap(),
        choice_observers: cobs.iter().map(|s| p(s)).collect(),
        argument: fm!{}, consuming, consequences,
    })
}

fn tx(roots: Vec<Action>) -> Transaction {
    Transaction { seed: Seed([7u8; 32]), submitters: vec![p("alice")], roots }
}

/// The plain fold: a create whose informees and confirmers match its parent
/// exercise's joins that exercise's core.
#[test]
fn a_child_with_the_same_roles_folds_into_its_parents_core() {
    // Target `t` has signatory alice. The exercise informs {alice} and alice
    // confirms it; the create has signatory alice and no observer, so it
    // informs {alice} and alice confirms it too.
    let t = tx(vec![exercise("t", &["alice"], &[], false, vec![create("c0", &["alice"], &[])])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &[])])).unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].core.len(), 2, "the create folded in");
    assert!(views[0].subviews.is_empty());
    assert_eq!(views[0].core[1].parent, Some(Anchor { core_index: 0, position: 0 }));
}

/// §16's merge-predicate test: two actions with equal informees and different
/// confirmers must not fold. The exercise's target has signatory alice and
/// observer bob, and the exercise is consuming, so it informs {alice, bob} and
/// only alice confirms. The create has signatories alice and bob, so it informs
/// {alice, bob} too — and both confirm. Equal informees, different roles.
#[test]
fn equal_informees_with_different_confirmers_do_not_fold() {
    let t = tx(vec![exercise("t", &["alice"], &[], true, vec![create("c0", &["alice", "bob"], &[])])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &["bob"])])).unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].core.len(), 1, "the create did not fold in");
    assert_eq!(views[0].subviews.len(), 1);
    assert_eq!(views[0].subviews[0].anchor, Anchor { core_index: 0, position: 0 });
    // And the roles are what separated them.
    let outer: Vec<(String, Role)> = views[0].informees.iter()
        .map(|i| (i.party.0.clone(), i.role)).collect();
    assert_eq!(outer, vec![("alice".into(), Role::Confirming), ("bob".into(), Role::Plain)]);
    let inner: Vec<(String, Role)> = views[0].subviews[0].view.informees.iter()
        .map(|i| (i.party.0.clone(), i.role)).collect();
    assert_eq!(inner, vec![("alice".into(), Role::Confirming), ("bob".into(), Role::Confirming)]);
}

/// The fold is transitive (§6.1): a grandchild matching its parent joins the
/// core its parent already belongs to.
#[test]
fn the_fold_is_transitive() {
    let inner = exercise("t", &["alice"], &[], false, vec![create("c1", &["alice"], &[])]);
    let t = tx(vec![exercise("t", &["alice"], &[], false, vec![inner])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &[])])).unwrap();
    assert_eq!(views[0].core.len(), 3);
    assert_eq!(views[0].core[2].parent, Some(Anchor { core_index: 1, position: 0 }));
}

/// A view's threshold is the count of its confirming parties (§6.2).
#[test]
fn the_threshold_counts_the_confirming_parties() {
    let t = tx(vec![create("c0", &["alice", "bob"], &["carol"])]);
    let views = decompose(&t, &index(vec![])).unwrap();
    assert_eq!(views[0].threshold, 2);
    assert_eq!(views[0].informees.len(), 3);
}

/// A core's inputs are the targets it does not create below itself. `t` comes
/// from outside and is an input; `c0` is created in the same subtree and is not.
#[test]
fn a_cores_inputs_exclude_what_the_subtree_creates() {
    let t = tx(vec![exercise("t", &["alice"], &[], false, vec![
        create("c0", &["alice"], &[]),
        Action::Fetch(Fetch { target: ContractId("c0".into()), actors: NonEmpty::one(p("alice")) }),
    ])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &[])])).unwrap();
    let ids: Vec<String> = views[0].inputs.iter().map(|c| c.contract_id.0.clone()).collect();
    assert_eq!(ids, vec!["t".to_string()]);
}

/// A second root exercising the first root's create. The contract is created
/// in this transaction, so the index has never heard of it — and it is created
/// outside *this* view's subtree, so re-interpreting this view does not mint
/// it. The view has to carry it, with its content, or its recipient cannot
/// re-interpret. The content comes from the create action itself.
#[test]
fn a_target_another_root_created_is_an_input_with_its_content() {
    let t = tx(vec![
        create("c0", &["alice"], &[]),
        exercise("c0", &["alice"], &[], false, vec![]),
    ]);
    let views = decompose(&t, &index(vec![])).unwrap();
    assert_eq!(views.len(), 2);
    let inputs = &views[1].inputs;
    assert_eq!(inputs.len(), 1, "the second root's view carries the first root's contract");
    assert_eq!(inputs[0].contract_id.0, "c0");
    assert_eq!(inputs[0].code_ref, CodeRef::new("m", "T"));
    assert_eq!(inputs[0].signatories, vec![p("alice")]);
    assert_eq!(inputs[0].arguments, fm!{"n" => 1i64});
    // And the first root's own view does not list what it creates.
    assert!(views[0].inputs.is_empty());
}

/// A view carries its core's inputs, so a target the index does not hold stops
/// the decomposition rather than producing a view with an empty informee set.
#[test]
fn a_target_the_index_does_not_hold_is_an_error() {
    let t = tx(vec![exercise("nowhere", &["alice"], &[], false, vec![])]);
    match decompose(&t, &index(vec![])) {
        Err(DecomposeError::MissingInput(id)) => assert_eq!(id.0, "nowhere"),
        other => panic!("expected MissingInput, got {other:?}"),
    }
}

/// Every node seed a view declares is the one the transaction's own tree gives
/// that node. A create's id derives from it, so a wrong seed here would mint a
/// different contract.
#[test]
fn a_cores_node_seeds_are_the_transactions_own() {
    let t = tx(vec![
        create("c0", &["alice"], &[]),
        exercise("t", &["alice"], &[], false, vec![create("c1", &["alice"], &[])]),
    ]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &[])])).unwrap();
    assert_eq!(views.len(), 2, "one view per root action");
    assert_eq!(views[0].core[0].node_seed, derive_node_seed(&t.seed, 0));
    let second = derive_node_seed(&t.seed, 1);
    assert_eq!(views[1].core[0].node_seed, second);
    assert_eq!(views[1].core[1].node_seed, derive_node_seed(&second, 0));
}

/// Decomposition and reassembly are inverses. This is the property §9's check 3
/// rests on: what a recipient reassembles is what the submitter interpreted.
#[test]
fn decompose_then_reassemble_returns_the_original_roots() {
    let t = tx(vec![exercise("t", &["alice"], &[], true, vec![
        create("c0", &["alice", "bob"], &[]),
        create("c1", &["alice"], &[]),
    ])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &["bob"])])).unwrap();
    let rebuilt: Vec<Action> = views.iter().map(|v| v.subtree().unwrap()).collect();
    assert_eq!(rebuilt, t.roots);
}

/// A subview's core action carries no parent anchor of its own: it is the
/// topmost of its view, and the anchor that places it lives on the `Subview`.
#[test]
fn a_subviews_topmost_action_carries_no_parent_anchor() {
    let t = tx(vec![exercise("t", &["alice"], &[], true, vec![create("c0", &["alice", "bob"], &[])])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &["bob"])])).unwrap();
    let sub = &views[0].subviews[0].view;
    assert_eq!(sub.core[0].parent, None);
    assert!(matches!(sub.core[0].kind, CoreKind::Create(_)));
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p altcanton-validation --test decompose`
Expected: FAIL — `altcanton_validation::decompose` does not exist.

- [ ] **Step 3: Widen the informee helpers, and give them a twin**

In `crates/altcanton-validation/src/projection.rs`, change these five items from private to
`pub(crate)`, editing only the visibility on each line: `struct LocalStakeholders`, its two
fields, `type LocalIndex`, `fn index_local_stakeholders`, and `fn action_informees`.
`LocalStakeholders` and its fields have to move with the alias, because a `pub(crate)` alias
naming a private type trips the `private_interfaces` lint. `target_signatories` stays
private: its only new caller is `action_confirmers`, which sits in this module.

Then add `action_confirmers` directly below `action_informees`, so the two rules a
decomposition compares sit side by side:

```rust
/// The parties with authority over an action (§6.2 of the 3d design): a
/// create's signatories, and an exercise's or fetch's target signatories
/// together with its actors. `action_informees` says who *sees* an action and
/// this says who *confirms* it; §6.1's fold predicate compares both at once,
/// which is why they sit together.
pub(crate) fn action_confirmers(
    action: &Action,
    store: &dyn LedgerStore,
    local_sigs: &LocalIndex,
) -> Result<Vec<PartyId>, StoreError> {
    Ok(match action {
        Action::Create(c) => dedup(c.signatories.to_vec()),
        Action::Exercise(ex) =>
            dedup([target_signatories(&ex.target, store, local_sigs)?, ex.actors.to_vec()].concat()),
        Action::Fetch(f) =>
            dedup([target_signatories(&f.target, store, local_sigs)?, f.actors.to_vec()].concat()),
    })
}
```

- [ ] **Step 4: Write the decomposition**

Create `crates/altcanton-validation/src/decompose.rs`:

```rust
//! §6.1's decomposition: one view per action, merged by informee role.
//!
//! A child folds into its parent's core when their role maps match exactly.
//! Two actions can share an informee set while differing in who confirms, and
//! folding those together would give one core two answers about its confirmers.

use crate::projection::{action_confirmers, action_informees, index_local_stakeholders, LocalIndex};
use crate::store::StoreError;
use crate::view::{Anchor, ContractIndex, CoreAction, CoreExercise, CoreKind, Informee,
    InputContract, Role, Subview, View};
use altcanton_model::transaction::{Action, PreorderNode, Transaction};
use altcanton_model::{derive_node_seed, ContractId, PartyId, Seed};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub enum DecomposeError {
    /// A target the index does not hold. A view carries its core's input
    /// contracts (§6.3 item 3), so a decomposition cannot fill one without the
    /// contract's content, and it must not guess an empty informee set.
    MissingInput(ContractId),
    Store(StoreError),
}

impl std::fmt::Display for DecomposeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecomposeError::MissingInput(id) => write!(f, "no input contract for {}", id.0),
            DecomposeError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DecomposeError {}

/// One action's informees, each with its role. `BTreeMap` so two actions'
/// maps compare as maps rather than as orders: the fold predicate is equality.
type Roles = BTreeMap<PartyId, Role>;

/// Everything the recursive construction reads, gathered once. Passing these
/// six as arguments would trip `clippy::too_many_arguments`.
struct Walk<'a> {
    nodes: &'a [PreorderNode<'a>],
    /// `kids[i]` holds node `i`'s children, in consequence order.
    kids: Vec<Vec<usize>>,
    roles: Vec<Roles>,
    seeds: Vec<Seed>,
    /// `creates_below[i]` holds every contract id created in node `i`'s subtree,
    /// including by node `i` itself.
    creates_below: Vec<BTreeSet<ContractId>>,
    /// Every contract this transaction creates, as an input contract. A view
    /// whose core targets a contract another *root* created needs it, and the
    /// index does not hold it: the store has never heard of it.
    created: BTreeMap<ContractId, InputContract>,
    index: &'a ContractIndex,
}

/// One view per root action (§6.1). Each holds its topmost action, every
/// descendant whose informee roles match exactly, that core's input contracts,
/// and the views of the descendants that did not match.
pub fn decompose(tx: &Transaction, index: &ContractIndex) -> Result<Vec<View>, DecomposeError> {
    let nodes = tx.preorder_nodes();
    let locals = index_local_stakeholders(tx);
    require_inputs(&nodes, &locals, index)?;

    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut roles: Vec<Roles> = Vec::with_capacity(nodes.len());
    let mut seeds: Vec<Seed> = vec![Seed::ZERO; nodes.len()];
    // `preorder_nodes` yields node `i` at position `i`, and a parent before every
    // child. So a child reads its parent's seed from a slot already written, and
    // `roles[i]` lines up with `nodes[i]` by push order.
    for n in &nodes {
        debug_assert_eq!(n.index, roles.len(), "preorder_nodes is index-ordered");
        if let Some(parent) = n.parent { kids[parent].push(n.index); }
        seeds[n.index] = match n.parent {
            None => derive_node_seed(&tx.seed, n.child_pos as u32),
            Some(parent) => derive_node_seed(&seeds[parent], n.child_pos as u32),
        };
        roles.push(roles_of(n.action, index, &locals)?);
    }

    let mut creates_below: Vec<BTreeSet<ContractId>> = vec![BTreeSet::new(); nodes.len()];
    // Reverse preorder: every child's index is above its parent's, so a
    // parent's set unions sets already complete.
    for n in nodes.iter().rev() {
        let mut below = BTreeSet::new();
        if let Action::Create(c) = n.action { below.insert(c.contract_id.clone()); }
        for &k in &kids[n.index] { below.extend(creates_below[k].iter().cloned()); }
        creates_below[n.index] = below;
    }

    let created: BTreeMap<ContractId, InputContract> = nodes.iter()
        .filter_map(|n| match n.action {
            Action::Create(c) => Some((c.contract_id.clone(), InputContract {
                contract_id: c.contract_id.clone(), code_ref: c.code_ref.clone(),
                signatories: c.signatories.to_vec(), observers: c.observers.clone(),
                arguments: c.arguments.clone(),
            })),
            _ => None,
        }).collect();

    let walk = Walk { nodes: &nodes, kids, roles, seeds, creates_below, created, index };
    Ok(nodes.iter().filter(|n| n.parent.is_none()).map(|n| build_view(n.index, &walk)).collect())
}

/// Every target that is not created inside this transaction must be in the
/// index, because a view carries it and because the informee rules read its
/// signatories. `LedgerStore` answers a missing contract with an empty
/// `ContractInfo`, which would produce a wrong informee set in silence.
fn require_inputs(nodes: &[PreorderNode<'_>], locals: &LocalIndex, index: &ContractIndex)
    -> Result<(), DecomposeError>
{
    for n in nodes {
        let target = match n.action {
            Action::Exercise(ex) => &ex.target,
            Action::Fetch(f) => &f.target,
            Action::Create(_) => continue,
        };
        if locals.contains_key(&target.0) { continue; }
        if index.get(target).is_none() {
            return Err(DecomposeError::MissingInput(target.clone()));
        }
    }
    Ok(())
}

fn roles_of(action: &Action, index: &ContractIndex, locals: &LocalIndex)
    -> Result<Roles, DecomposeError>
{
    let informees = action_informees(action, index, locals).map_err(DecomposeError::Store)?;
    let confirmers = action_confirmers(action, index, locals).map_err(DecomposeError::Store)?;
    let mut roles: Roles = informees.into_iter().map(|p| (p, Role::Plain)).collect();
    // Every confirmer is an informee by construction, for all three kinds. The
    // insert covers it either way rather than asserting a fact this function
    // does not own.
    for p in confirmers { roles.insert(p, Role::Confirming); }
    Ok(roles)
}

fn build_view(top: usize, w: &Walk<'_>) -> View {
    // The core: `top`, and every descendant reachable through nodes whose roles
    // equal `top`'s. "Matches its parent" and "matches the top" are the same
    // predicate here, which is what makes §6.1's fold transitive.
    let mut core_nodes = vec![top];
    let mut queue = vec![top];
    while let Some(at) = queue.pop() {
        for &k in &w.kids[at] {
            if w.roles[k] != w.roles[top] { continue; }
            core_nodes.push(k);
            queue.push(k);
        }
    }
    // Preorder over the core, so the topmost is index 0 and a parent precedes
    // its children. §6.6 will hash this list, and a stable order is what makes
    // two decompositions of one transaction agree. The walk above is
    // last-in-first-out, so the sort is what supplies the order rather than
    // tidying one.
    core_nodes.sort_unstable();
    let core_of: BTreeMap<usize, usize> =
        core_nodes.iter().enumerate().map(|(i, &n)| (n, i)).collect();

    let core: Vec<CoreAction> = core_nodes.iter().map(|&n| {
        let node = &w.nodes[n];
        CoreAction {
            node_seed: w.seeds[n],
            parent: if n == top { None } else {
                let parent = node.parent.expect("only the top of a core has no parent");
                Some(Anchor { core_index: core_of[&parent], position: node.child_pos as u32 })
            },
            kind: core_kind(node.action),
        }
    }).collect();

    let mut subviews: Vec<Subview> = Vec::new();
    for &n in &core_nodes {
        for &k in &w.kids[n] {
            if w.roles[k] == w.roles[top] { continue; }
            subviews.push(Subview {
                anchor: Anchor { core_index: core_of[&n], position: w.nodes[k].child_pos as u32 },
                view: build_view(k, w),
            });
        }
    }

    // The targets this core reaches and this subtree does not create. A
    // contract the re-interpretation of this subtree mints again is not an
    // input: `resolve` finds it in the in-transaction table.
    //
    // A target another *root* created is an input, and it comes from the
    // transaction rather than from the index, which has never heard of it. The
    // view carries it because its recipient may hold no view of that other
    // root, and §6.3 item 3 accepts the divulgence that follows.
    let minted_here = &w.creates_below[top];
    let mut inputs: BTreeMap<ContractId, InputContract> = BTreeMap::new();
    for &n in &core_nodes {
        let target = match w.nodes[n].action {
            Action::Exercise(ex) => &ex.target,
            Action::Fetch(f) => &f.target,
            Action::Create(_) => continue,
        };
        if minted_here.contains(target) { continue; }
        let content = w.created.get(target).or_else(|| w.index.get(target))
            .expect("require_inputs proved every target is created in-transaction or indexed");
        inputs.insert(target.clone(), content.clone());
    }

    let informees: Vec<Informee> = w.roles[top].iter()
        .map(|(party, &role)| Informee { party: party.clone(), role }).collect();
    let threshold = informees.iter().filter(|i| i.role == Role::Confirming).count();

    View { core, inputs: inputs.into_values().collect(), informees, threshold, subviews }
}

fn core_kind(action: &Action) -> CoreKind {
    match action {
        Action::Create(c) => CoreKind::Create(c.clone()),
        Action::Fetch(f) => CoreKind::Fetch(f.clone()),
        Action::Exercise(ex) => CoreKind::Exercise(CoreExercise {
            target: ex.target.clone(), choice: ex.choice.clone(), actors: ex.actors.clone(),
            choice_observers: ex.choice_observers.clone(), argument: ex.argument.clone(),
            consuming: ex.consuming,
        }),
    }
}
```

- [ ] **Step 5: Export it**

In `crates/altcanton-validation/src/lib.rs`, add `pub mod decompose;` and
`pub use decompose::{decompose, DecomposeError};`.

- [ ] **Step 6: Run the tests to verify they pass**

Run: `cargo test -p altcanton-validation --test decompose`
Expected: PASS, 10 tests.

- [ ] **Step 7: Prove the merge predicate's assertion can fail**

Change `roles_of` to return only the informees, all `Plain`, so the fold predicate can no
longer see a confirmer difference. Run `cargo test -p altcanton-validation`. Confirm
`equal_informees_with_different_confirmers_do_not_fold` reddens, and record every other
test that reddens with it. Restore `roles_of`.

- [ ] **Step 8: Run the whole crate and lint**

Run: `cargo test -p altcanton-validation` and `cargo clippy -p altcanton-validation --all-targets`
Expected: PASS, and no new warning.

- [ ] **Step 9: Commit**

```bash
git add crates/altcanton-validation/src/decompose.rs crates/altcanton-validation/src/projection.rs crates/altcanton-validation/src/lib.rs crates/altcanton-validation/tests/decompose.rs
git commit -m "Split a transaction into views by informee role"
```

---

## Task 3: Check 2 — the declared seeds and ids

**Files:**
- Create: `crates/altcanton-validation/src/seeds.rs`
- Modify: `crates/altcanton-validation/src/lib.rs`
- Test: `crates/altcanton-validation/tests/view_seeds.rs`

**Interfaces:**
- Consumes: `View`, `CoreKind`, `ReassemblyError` from Task 1;
  `altcanton_model::{derive_contract_id, derive_node_seed}`;
  `altcanton_model::fieldmap::canonical_bytes`.
- Produces: `check_seeds_and_ids(view: &View) -> Result<(), SeedError>`, and
  `SeedError::{NodeSeed, SubviewSeed, ContractId, AnchorOutOfRange, Structure}`.
  CORRECTED AFTER EXECUTION — see Correction 6. `AnchorOutOfRange` is two variants in the
  code, `ParentAnchorOutOfRange` and `SubviewAnchorOutOfRange`. Every mention of the single
  variant below is history.

- [ ] **Step 1: Write the failing tests**

Create `crates/altcanton-validation/tests/view_seeds.rs`:

```rust
//! §9's check 2: every node seed a view declares must derive from its parent's,
//! and every create's id from its own node seed.

use altcanton_model::fieldmap::canonical_bytes;
use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{derive_contract_id, derive_node_seed, CodeRef, ContractId, NonEmpty,
    PartyId, Seed};
use altcanton_validation::decompose::decompose;
use altcanton_validation::seeds::{check_seeds_and_ids, SeedError};
use altcanton_validation::view::{ContractIndex, CoreKind, InputContract, View};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn target() -> InputContract {
    InputContract {
        contract_id: ContractId("t".into()), code_ref: CodeRef::new("m", "T"),
        signatories: vec![p("alice")], observers: vec![], arguments: fm!{"n" => 0i64},
    }
}

fn index() -> ContractIndex {
    let mut ix = ContractIndex::new();
    ix.insert(target());
    ix
}

/// alice exercises a contract she signs; the consequence create adds bob as a
/// signatory, so its roles differ and it becomes a subview. That gives one view
/// with a subview below it — the two places a seed is checked.
fn views() -> Vec<View> {
    let tx = Transaction {
        seed: Seed([7u8; 32]), submitters: vec![p("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("t".into()), choice: "Do".into(),
            actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
            consuming: false,
            consequences: vec![Action::Create(Create {
                contract_id: ContractId("placeholder".into()),
                code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::new(vec![p("alice"), p("bob")]).unwrap(),
                observers: vec![], arguments: fm!{"n" => 1i64},
            })],
        })],
    };
    let mut views = decompose(&tx, &index()).unwrap();
    // The create's id in the transaction above is a placeholder, because
    // `decompose` copies actions rather than minting ids. Mint the real one
    // from the seed the decomposition assigned, so a valid view exists to
    // perturb.
    let sub = &mut views[0].subviews[0].view;
    let seed = sub.core[0].node_seed;
    if let CoreKind::Create(c) = &mut sub.core[0].kind {
        c.contract_id = derive_contract_id(&seed, &c.code_ref,
            &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
    }
    views
}

/// One exercise, no consequences: a view of one core action, with no subview
/// and no create below it. Every seed it holds is its topmost one.
fn lone_view() -> View {
    let tx = Transaction {
        seed: Seed([7u8; 32]), submitters: vec![p("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("t".into()), choice: "Do".into(),
            actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
            consuming: false, consequences: vec![],
        })],
    };
    decompose(&tx, &index()).unwrap().remove(0)
}

#[test]
fn a_well_formed_view_passes() {
    assert_eq!(check_seeds_and_ids(&views()[0]), Ok(()));
}

/// §16: the topmost seed of a received subtree, asserted *not* to be rejected.
/// Its parent sits in a view this participant does not hold, so nothing can
/// check it. Without this test a check that rejected everything would pass the
/// suite.
///
/// It runs on the lone view, and it has to. Changing the topmost seed of a view
/// that *has* children breaks every seed below it, and the check would then
/// reject for a reason this test is not about.
#[test]
fn the_topmost_seed_of_a_view_is_taken_as_given() {
    let mut v = lone_view();
    assert_eq!(v.core.len(), 1);
    assert!(v.subviews.is_empty());
    v.core[0].node_seed = Seed([99u8; 32]);
    assert_eq!(check_seeds_and_ids(&v), Ok(()));
}

/// §16: a node seed that does not derive from its parent's seed and position,
/// rejected where the participant holds the parent. The subview's topmost seed
/// has its parent inside this view, so it is checkable.
#[test]
fn a_subviews_topmost_seed_must_derive_from_the_action_it_hangs_from() {
    let mut v = views().remove(0);
    v.subviews[0].view.core[0].node_seed = Seed([99u8; 32]);
    assert!(matches!(check_seeds_and_ids(&v), Err(SeedError::SubviewSeed { subview: 0, .. })));
}

/// §16: a contract id re-derived inside a view matches the submitter's, and one
/// that does not is rejected.
#[test]
fn a_create_whose_id_does_not_derive_from_its_seed_is_rejected() {
    let mut v = views().remove(0);
    if let CoreKind::Create(c) = &mut v.subviews[0].view.core[0].kind {
        c.contract_id = ContractId("deadbeef".into());
    }
    assert!(matches!(check_seeds_and_ids(&v.subviews[0].view),
        Err(SeedError::ContractId { core_index: 0, .. })));
}

/// §16: a create moved to a different position derives a different id. The
/// seed is what carries the position, so moving the create means moving its
/// seed, and the id no longer matches.
#[test]
fn a_create_moved_to_a_different_position_no_longer_matches_its_id() {
    let mut v = views().remove(0);
    let parent_seed = v.core[0].node_seed;
    let sub = &mut v.subviews[0].view;
    sub.core[0].node_seed = derive_node_seed(&parent_seed, 1);
    assert!(matches!(check_seeds_and_ids(sub), Err(SeedError::ContractId { .. })));
}

/// An anchor naming a core action that does not exist would index out of
/// bounds. It reports rather than panics.
#[test]
fn an_anchor_out_of_range_is_reported() {
    let mut v = views().remove(0);
    v.subviews[0].anchor.core_index = 9;
    // CORRECTED AFTER EXECUTION — the code asserts SubviewAnchorOutOfRange here.
    assert_eq!(check_seeds_and_ids(&v), Err(SeedError::AnchorOutOfRange { names: 9 }));
}
```

Delete the unused `canonical_id_args` import if the compiler flags it; it is not part of
the model's surface and appears here only as a reminder that the ids come from
`derive_contract_id`.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p altcanton-validation --test view_seeds`
Expected: FAIL — `altcanton_validation::seeds` does not exist.

- [ ] **Step 3: Write the check**

Create `crates/altcanton-validation/src/seeds.rs`:

```rust
//! §9's check 2, for one view: the node seeds it declares, and the contract ids
//! its creates declare.
//!
//! The outermost view's topmost seed is taken as given. Its parent sits in a
//! view this participant does not hold, and §6.5's spine carries hashes rather
//! than seeds, so nothing here can check it. Every other seed in the subtree
//! has its parent inside the view or inside the view above it.

use crate::view::{CoreKind, ReassemblyError, View};
use altcanton_model::fieldmap::canonical_bytes;
use altcanton_model::{derive_contract_id, derive_node_seed, ContractId, Seed};

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SeedError {
    /// A core action's declared seed does not derive from its parent core
    /// action's seed and the position the anchor gives.
    NodeSeed { core_index: usize, declared: Seed, derived: Seed },
    /// A subview's topmost seed does not derive from the core action it hangs
    /// from.
    SubviewSeed { subview: usize, declared: Seed, derived: Seed },
    /// A create's declared id does not derive from its own node seed.
    ContractId { core_index: usize, declared: ContractId, derived: ContractId },
    /// An anchor names a core action this view does not hold, so nothing says
    /// which seed the child should derive from.
    // CORRECTED AFTER EXECUTION — split into ParentAnchorOutOfRange { core_index, names }
    // and SubviewAnchorOutOfRange { subview, names }, so a caller can tell which anchor
    // was wrong. See Correction 6.
    AnchorOutOfRange { names: usize },
    /// The view has no topmost core action, or two.
    Structure(ReassemblyError),
}

/// Check the view, and every view below it. Recursing is what makes a
/// subview's topmost seed checkable: the core action it hangs from is in the
/// view above, which the recipient holds by §6.5.
pub fn check_seeds_and_ids(view: &View) -> Result<(), SeedError> {
    view.topmost().map_err(SeedError::Structure)?;

    for (i, action) in view.core.iter().enumerate() {
        if let Some(anchor) = action.parent {
            let parent = view.core.get(anchor.core_index)
                // CORRECTED AFTER EXECUTION — raises ParentAnchorOutOfRange.
                .ok_or(SeedError::AnchorOutOfRange { names: anchor.core_index })?;
            let derived = derive_node_seed(&parent.node_seed, anchor.position);
            if derived != action.node_seed {
                return Err(SeedError::NodeSeed { core_index: i, declared: action.node_seed, derived });
            }
        }
        if let CoreKind::Create(c) = &action.kind {
            let derived = derive_contract_id(&action.node_seed, &c.code_ref,
                &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
            if derived != c.contract_id {
                return Err(SeedError::ContractId {
                    core_index: i, declared: c.contract_id.clone(), derived });
            }
        }
    }

    for (i, sub) in view.subviews.iter().enumerate() {
        let parent = view.core.get(sub.anchor.core_index)
            // CORRECTED AFTER EXECUTION — raises SubviewAnchorOutOfRange.
            .ok_or(SeedError::AnchorOutOfRange { names: sub.anchor.core_index })?;
        let top = sub.view.topmost().map_err(SeedError::Structure)?;
        let derived = derive_node_seed(&parent.node_seed, sub.anchor.position);
        let declared = sub.view.core[top].node_seed;
        if derived != declared {
            return Err(SeedError::SubviewSeed { subview: i, declared, derived });
        }
        check_seeds_and_ids(&sub.view)?;
    }
    Ok(())
}
```

- [ ] **Step 4: Export it**

In `crates/altcanton-validation/src/lib.rs`, add `pub mod seeds;` and
`pub use seeds::{check_seeds_and_ids, SeedError};`.

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cargo test -p altcanton-validation --test view_seeds`
Expected: PASS, 6 tests. (CORRECTED AFTER EXECUTION — 10, see Correction 2.)

- [ ] **Step 6: Prove the positive and the negative separate**

Make `check_seeds_and_ids` return `Ok(())` unconditionally. Confirm four tests redden and
`the_topmost_seed_of_a_view_is_taken_as_given` and `a_well_formed_view_passes` stay green.
Then make it return `Err(SeedError::AnchorOutOfRange { names: 0 })` unconditionally, and
(CORRECTED AFTER EXECUTION — either of the two split variants serves here)
confirm those two redden. Restore. Both directions matter: the first proves the check
catches something, and the second proves it does not simply reject everything. Record both
red sets.

**CORRECTED AFTER EXECUTION — a third direction, since the variant split in two.** Correction 2
warns that one shared error against one shared raise site proves less than it looks like it
proves. Disable the `ParentAnchorOutOfRange` raise site's `ok_or` alone. Confirm
`a_core_parent_anchor_out_of_range_is_reported` reddens and `an_anchor_out_of_range_is_reported`
stays green. Restore it. Then disable the `SubviewAnchorOutOfRange` raise site's `ok_or` alone.
Confirm `an_anchor_out_of_range_is_reported` reddens and `a_core_parent_anchor_out_of_range_is_reported`
stays green. Restore it. Each raise site must redden only its own test.

- [ ] **Step 7: Commit**

```bash
git add crates/altcanton-validation/src/seeds.rs crates/altcanton-validation/src/lib.rs crates/altcanton-validation/tests/view_seeds.rs
git commit -m "Check a view's declared node seeds and contract ids"
```

---

## Task 4: The one-core entry point

**Files:**
- Modify: `crates/altcanton-execution/src/builder.rs:14-97`
- Modify: `crates/altcanton-execution/src/reader.rs`
- Modify: `crates/altcanton-execution/src/interp.rs:231-303`
- Test: the `mod tests` in `crates/altcanton-execution/src/builder.rs`, and
  `crates/altcanton-execution/tests/core_entry.rs`

**Interfaces:**
- Consumes: `altcanton_validation::view::InputContract` from Task 1.
- Produces: `PartialTx::for_core(node_seed: Seed) -> PartialTx`,
  `PartialTx::finish_actions(self) -> Vec<Action>`,
  `reader::Layered { front, back }`, `InMemoryContracts::from_inputs(&[InputContract])`,
  `Interpreter::run_core(&self, node_seed: Seed, command: &Command, inputs:
  &[InputContract]) -> Result<Action, ExErr>`.

- [ ] **Step 1: Write the failing builder tests**

Add to the `mod tests` at the foot of `crates/altcanton-execution/src/builder.rs`:

```rust
    /// A view's topmost action sits at a position under a parent the recipient
    /// may not hold, so its seed arrives as a given rather than deriving from
    /// anything the builder knows. A create at the top of a core takes that
    /// seed verbatim.
    #[test]
    fn a_cores_topmost_create_takes_the_given_seed() {
        let given = altcanton_model::Seed([9u8; 32]);
        let mut b = PartialTx::for_core(given);
        b.push_frame();
        let id = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let expected = derive_contract_id(&given, &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }

    /// The exercise at the top of a core takes the given seed too, so a create
    /// inside its body derives from that seed and its own position.
    #[test]
    fn a_cores_topmost_exercise_hands_the_given_seed_to_its_body() {
        let given = altcanton_model::Seed([9u8; 32]);
        let mut b = PartialTx::for_core(given);
        b.push_frame();
        b.push_frame();
        let id = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let (consequences, at) = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences, at);
        let expected = derive_contract_id(&derive_node_seed(&given, 0), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }

    /// A core holds one topmost action. A second one has no seed to take, and
    /// minting it under the first's would give two nodes one identity.
    #[test]
    #[should_panic(expected = "a core's root frame holds one action")]
    fn a_second_action_at_the_top_of_a_core_panics() {
        let mut b = PartialTx::for_core(altcanton_model::Seed([9u8; 32]));
        b.push_frame();
        b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        b.record_create(CodeRef::new("m", "T"), fm!{"n" => 2i64}, NonEmpty::one(p("alice")), vec![]);
    }

    /// A core run has no transaction seed and no submitters, so it has no
    /// transaction to finish.
    #[test]
    #[should_panic(expected = "a core run uses finish_actions")]
    fn finishing_a_core_builder_as_a_transaction_panics() {
        let mut b = PartialTx::for_core(altcanton_model::Seed([9u8; 32]));
        b.push_frame();
        let _ = b.finish();
    }
```

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p altcanton-execution --lib builder`
Expected: FAIL — `PartialTx::for_core` is not found.

- [ ] **Step 3: Give a frame its two kinds of seed**

In `crates/altcanton-execution/src/builder.rs`, replace three things — the `Frame` struct,
the `PartialTx` struct, and the `new` and `push_frame` methods that open its `impl` block —
with the code below. The block deliberately ends inside `impl PartialTx`, because
`pop_frame` and everything after it stay exactly as they are.

```rust
/// Where a frame's actions get their node seeds. `Derived` is a transaction's
/// root frame and every exercise body: the action at position `p` takes
/// `derive_node_seed(seed, p)`. `Given` is a view core's root frame, which
/// holds exactly one action whose seed the view carries — a recipient cannot
/// derive it, because the parent it came from sits in a view the recipient does
/// not hold (§6.3 item 1).
#[derive(Clone, Copy)]
enum FrameSeed { Derived(altcanton_model::Seed), Given(altcanton_model::Seed) }

/// The consequences of one node, and where that node's children get their seeds.
struct Frame {
    seed: FrameSeed,
    actions: Vec<Action>,
    /// The position among the parent's consequences that this frame's seed derived
    /// from, and `None` on the root frame. It travels out through `pop_frame` into
    /// `record_exercise`, which checks the exercise lands there. Holding it on the
    /// child rather than the parent means an abandoned frame takes it away: a
    /// rejected nested exercise leaves the parent no stale reservation to trip over.
    position: Option<u32>,
}

impl Frame {
    /// The node seed for the action at `position` in this frame.
    fn seed_for(&self, position: u32) -> altcanton_model::Seed {
        match self.seed {
            FrameSeed::Derived(parent) => derive_node_seed(&parent, position),
            FrameSeed::Given(seed) => {
                assert_eq!(position, 0,
                    "a core's root frame holds one action; a second landed at {position}");
                seed
            }
        }
    }
}

pub struct PartialTx {
    submitters: Vec<PartyId>,
    root: FrameSeed,
    frames: Vec<Frame>,
    locals: HashMap<String, LocalContract>,
}

impl PartialTx {
    pub fn new(submitters: Vec<PartyId>, seed: altcanton_model::Seed) -> Self {
        Self { submitters, root: FrameSeed::Derived(seed), frames: Vec::new(), locals: HashMap::new() }
    }
    /// A view core's builder. Its topmost action's node seed is the given one,
    /// and submitters reach only `finish`, which a core run never calls.
    pub fn for_core(node_seed: altcanton_model::Seed) -> Self {
        Self { submitters: Vec::new(), root: FrameSeed::Given(node_seed),
            frames: Vec::new(), locals: HashMap::new() }
    }
    pub fn push_frame(&mut self) {
        let (seed, position) = match self.frames.last() {
            None => (self.root, None),
            Some(parent) => {
                let position = parent.actions.len() as u32;
                (FrameSeed::Derived(parent.seed_for(position)), Some(position))
            }
        };
        self.frames.push(Frame { seed, actions: Vec::new(), position });
    }
```

Leave `pop_frame`, `top`, `record_fetch`, `record_exercise` and `local` untouched. In
`record_create`, replace these two lines —

```rust
        let frame = self.top();
        let node_seed = derive_node_seed(&frame.seed, frame.actions.len() as u32);
```

— with these two, keeping the rest of the method exactly as it stands:

```rust
        let position = self.top().actions.len() as u32;
        let node_seed = self.top().seed_for(position);
```

`derive_node_seed` is still imported and still used, now by `Frame::seed_for`, so the
import line at the top of the file does not change.

Replace `finish` with:

```rust
    /// The root frame's actions. A view core's run ends here: it has no
    /// transaction seed and no submitters to record.
    pub fn finish_actions(mut self) -> Vec<Action> {
        assert_eq!(self.frames.len(), 1, "finish requires exactly the root frame");
        self.frames.pop().unwrap().actions
    }
    pub fn finish(self) -> Transaction {
        let FrameSeed::Derived(seed) = self.root else {
            panic!("finish is for a transaction; a core run uses finish_actions")
        };
        let submitters = self.submitters.clone();
        Transaction { seed, submitters, roots: self.finish_actions() }
    }
```

- [ ] **Step 4: Run the builder tests to verify they pass**

Run: `cargo test -p altcanton-execution --lib builder`
Expected: PASS. The eleven tests already in that module must all stay green: they pin the
`Derived` path, and this task must not move it.

- [ ] **Step 5: Add the layered reader and the input conversion**

Append to `crates/altcanton-execution/src/reader.rs`, above its `mod tests`:

```rust
/// Resolves through `front` first, then `back`. A view's input contracts stand
/// in front of the participant's own store, because a recipient is often an
/// informee through `actors` alone and has never stored the target (§6.3
/// item 3).
///
/// Only `NotFound` falls through. A backend error means the front reader failed
/// to answer a question it could answer, and hiding that behind the back reader
/// would turn a fault into a wrong answer.
pub struct Layered {
    pub front: std::rc::Rc<dyn ContractReader>,
    pub back: std::rc::Rc<dyn ContractReader>,
}

impl ContractReader for Layered {
    fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError> {
        match self.front.resolve(id) {
            Err(ReadError::NotFound) => self.back.resolve(id),
            other => other,
        }
    }
}
```

and add this method inside the existing `impl InMemoryContracts` block:

```rust
    /// The contracts a view carries for its core (§6.3 item 3). They are
    /// `active`: a view carries a contract its core consumes or reads, and
    /// §9's check 4 is what judges activeness, against the participant's own
    /// store rather than against this.
    pub fn from_inputs(inputs: &[altcanton_validation::view::InputContract]) -> Self {
        let mut map = HashMap::new();
        for c in inputs {
            map.insert(c.contract_id.0.clone(), ResolvedContract {
                code_ref: c.code_ref.clone(),
                arguments: c.arguments.clone(),
                signatories: c.signatories.clone(),
                observers: c.observers.clone(),
                active: true,
            });
        }
        Self { map }
    }
```

- [ ] **Step 6: Write the failing `run_core` test**

Create `crates/altcanton-execution/tests/core_entry.rs`:

```rust
//! `Interpreter::run_core`: one view core, under a seed the caller gives.

use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::fieldmap::canonical_bytes;
use altcanton_model::transaction::Action;
use altcanton_model::{derive_contract_id, derive_node_seed, fm, CodeRef, ContractId, PartyId, Seed};
use altcanton_validation::view::InputContract;
use std::rc::Rc;

fn counter_args(count: i64) -> altcanton_model::FieldMap { fm!{"owner" => "alice", "count" => count} }

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
}

fn input(id: &str, count: i64) -> InputContract {
    InputContract {
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("counter", "Counter"),
        signatories: vec![PartyId("alice".into())],
        observers: vec![],
        arguments: counter_args(count),
    }
}

/// The core's input contract is the only place the target exists: the
/// interpreter's own reader holds nothing. §16 names this case.
#[test]
fn a_core_resolves_its_target_from_the_views_inputs() {
    let cmd = Command::Exercise { target: "5#0".into(), code_ref: None,
        choice: "Increment".into(), arg: fm!{} };
    let action = interp().run_core(Seed([4u8; 32]), &cmd, &[input("5#0", 7)]).unwrap();
    let ex = match &action { Action::Exercise(e) => e, _ => panic!("expected an exercise") };
    assert_eq!(ex.target, ContractId("5#0".into()));
    match &ex.consequences[0] {
        Action::Create(c) => assert_eq!(c.arguments.0["count"], altcanton_model::Scalar::Int(8)),
        _ => panic!("expected the incremented counter"),
    }
}

/// Every id below the topmost derives from the seed the caller gave, and from
/// nothing else. This is the property a recipient holding one subtree needs.
#[test]
fn a_cores_nested_create_derives_from_the_given_seed() {
    let given = Seed([4u8; 32]);
    let cmd = Command::Exercise { target: "5#0".into(), code_ref: None,
        choice: "Increment".into(), arg: fm!{} };
    let action = interp().run_core(given, &cmd, &[input("5#0", 7)]).unwrap();
    let ex = match &action { Action::Exercise(e) => e, _ => panic!("expected an exercise") };
    let created = match &ex.consequences[0] { Action::Create(c) => c, _ => panic!() };
    let expected = derive_contract_id(&derive_node_seed(&given, 0), &created.code_ref,
        &canonical_bytes(&created.arguments), &created.signatories, &created.observers);
    assert_eq!(created.contract_id, expected);
}

/// The interpreter's own reader still answers for a contract the view does not
/// carry. A recipient re-interpreting a core reads its own store for anything
/// the core reaches beyond its inputs.
#[test]
fn the_participants_reader_answers_what_the_view_does_not_carry() {
    let mut own = InMemoryContracts::new();
    own.insert("6#0", CodeRef::new("counter", "Counter"), counter_args(40), &["alice"], &[]);
    let cmd = Command::Exercise { target: "5#0".into(), code_ref: None,
        choice: "IncrementOther".into(), arg: fm!{"other" => "6#0"} };
    let action = interp().with_reader(Rc::new(own))
        .run_core(Seed([4u8; 32]), &cmd, &[input("5#0", 0)]).unwrap();
    let outer = match &action { Action::Exercise(e) => e, _ => panic!() };
    let inner = match &outer.consequences[0] { Action::Exercise(e) => e, _ => panic!() };
    assert_eq!(inner.target, ContractId("6#0".into()));
}

/// A view's input wins over the participant's own store, so a recipient
/// re-interprets against what the submitter sent rather than against a stale
/// copy of its own.
#[test]
fn a_views_input_stands_in_front_of_the_participants_reader() {
    let mut own = InMemoryContracts::new();
    own.insert("5#0", CodeRef::new("counter", "Counter"), counter_args(100), &["alice"], &[]);
    let cmd = Command::Exercise { target: "5#0".into(), code_ref: None,
        choice: "Increment".into(), arg: fm!{} };
    let action = interp().with_reader(Rc::new(own))
        .run_core(Seed([4u8; 32]), &cmd, &[input("5#0", 7)]).unwrap();
    let ex = match &action { Action::Exercise(e) => e, _ => panic!() };
    match &ex.consequences[0] {
        Action::Create(c) => assert_eq!(c.arguments.0["count"], altcanton_model::Scalar::Int(8)),
        _ => panic!(),
    }
}

/// A core's command arguments pass the same leaf rules a submitted command
/// does. On the wire these arrive from a submitter this participant does not
/// trust, and a field named `offset` reaching the store stops the node.
#[test]
fn a_core_command_with_a_reserved_field_name_is_rejected() {
    let cmd = Command::Create { code_ref: CodeRef::new("counter", "Counter"),
        args: fm!{"owner" => "alice", "count" => 1i64, "offset" => 2i64} };
    let err = interp().run_core(Seed([4u8; 32]), &cmd, &[]).unwrap_err();
    assert!(matches!(err, altcanton_execution::interp::ExErr::Reject(_)), "got {err:?}");
}
```

- [ ] **Step 7: Run it to verify it fails**

Run: `cargo test -p altcanton-execution --test core_entry`
Expected: FAIL — `run_core` is not a method on `Interpreter`.

- [ ] **Step 8: Write `run_core`**

In `crates/altcanton-execution/src/interp.rs`, make three import edits. Extend the existing
reader line, extend the existing transaction line, and add one new line:

```rust
use crate::reader::{ContractReader, InMemoryContracts, Layered, ReadError};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_validation::view::InputContract;
```

Then delete the `use altcanton_model::transaction::Action;` line **inside** `reinterpret`.
It resolves to the same item as the new module-level import, and leaving both in place
means two readers disagree about where `Action` comes from.

Then replace the body of `run_commands`'s per-command work with a shared function, and add
the core entry point. Inside `impl Interpreter`, replace `finish` and `run_commands` and
append the new methods:

```rust
    fn unwrap_builder(ctx: InterpCtx, builder: Rc<RefCell<PartialTx>>) -> Result<PartialTx, ExErr> {
        drop(ctx);
        Rc::try_unwrap(builder).map_err(|_| ExErr::Trap(anyhow!("builder still shared")))
            .map(|c| c.into_inner())
    }
    fn finish(ctx: InterpCtx, builder: Rc<RefCell<PartialTx>>) -> Result<Transaction, ExErr> {
        Self::unwrap_builder(ctx, builder).map(|b| b.finish())
    }

    pub fn run_commands(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, commands: &[Command]) -> Result<Transaction, ExErr> {
        let (ctx, builder) = self.start(submitters, seed);
        for cmd in commands {
            run_one(&ctx, cmd)?;
        }
        Self::finish(ctx, builder)
    }
```

Add, after `reinterpret`:

```rust
    /// Runs one view core: its topmost action as a command, under the node seed
    /// the view carries for that action, against the contracts the view carries.
    ///
    /// `reinterpret` cannot serve this. It runs a transaction's roots, and it
    /// derives every node seed from the transaction seed. A view carries no
    /// transaction seed (§6.3), and its topmost action sits at a position under
    /// a parent the recipient may not hold, so that action's seed arrives as a
    /// given. Everything below it derives from that seed exactly as it did when
    /// the submitter built the transaction.
    ///
    /// `inputs` stand in front of the interpreter's own reader, and they are the
    /// whole subtree's inputs rather than one core's: running a core runs every
    /// subview below it.
    pub fn run_core(&self, node_seed: altcanton_model::Seed, command: &Command,
        inputs: &[InputContract]) -> Result<Action, ExErr>
    {
        let builder = Rc::new(RefCell::new(PartialTx::for_core(node_seed)));
        builder.borrow_mut().push_frame();
        let reader: Rc<dyn ContractReader> = Rc::new(Layered {
            front: Rc::new(InMemoryContracts::from_inputs(inputs)),
            back: self.reader.clone(),
        });
        let ctx = InterpCtx { registry: self.registry.clone(), reader,
            builder: builder.clone(), depth: Rc::new(Cell::new(0)) };
        run_one(&ctx, command)?;
        let mut actions = Self::unwrap_builder(ctx, builder)?.finish_actions();
        match actions.len() {
            1 => Ok(actions.pop().expect("length checked")),
            n => Err(ExErr::Trap(anyhow!("a core run produced {n} root actions"))),
        }
    }
```

and add this free function beside `run_choice_body`, outside the `impl`:

```rust
/// One command against an open root frame. `run_commands` loops it; `run_core`
/// calls it once. Sharing it is what gives a view core the same leaf-name rules
/// a submitted command gets — and on the wire a core's arguments come from a
/// submitter this participant does not trust.
fn run_one(ctx: &InterpCtx, cmd: &Command) -> Result<(), ExErr> {
    // A command's arguments never become leaves, so they miss the leaf path's
    // rules entirely. Without this a client submitting a field named `offset`
    // or `_lock` builds a transaction that only fails at commit, which is the
    // store error those rules exist to prevent.
    match cmd {
        Command::Create { args, .. } | Command::Exercise { arg: args, .. } => {
            crate::wire::check_field_map(args).map_err(ExErr::Reject)?;
        }
        Command::Fetch { .. } => {}
    }
    match cmd {
        Command::Create { code_ref, args } => { do_create(ctx, code_ref, args.clone())?; }
        Command::Exercise { target, code_ref, choice, arg } => {
            let claim = Claim { code_ref: code_ref.clone(), choice: None };
            run_exercise(ctx, target, &claim, choice, arg.clone())?;
        }
        Command::Fetch { target, actors } => { do_fetch(ctx, target, actors.clone())?; }
    }
    Ok(())
}
```

- [ ] **Step 9: Run the test to verify it passes**

Run: `cargo test -p altcanton-execution --test core_entry`
Expected: PASS, 5 tests.

- [ ] **Step 10: Prove the seed threading can fail**

Change `run_core` to build `PartialTx::new(Vec::new(), node_seed)` instead of
`PartialTx::for_core(node_seed)`. Run `cargo test -p altcanton-execution --test core_entry`
and confirm `a_cores_nested_create_derives_from_the_given_seed` reddens while
`a_core_resolves_its_target_from_the_views_inputs` stays green — the first is the one that
pins the seed. Restore.

- [ ] **Step 11: Run the crate's other tests**

Run: `cargo test -p altcanton-execution`
Expected: PASS. Nothing in `interp.rs`'s existing behaviour changed, so every existing
test must stay green; a red one means the `run_one` extraction moved something.

- [ ] **Step 12: Commit**

```bash
git add crates/altcanton-execution/src/builder.rs crates/altcanton-execution/src/interp.rs crates/altcanton-execution/src/reader.rs crates/altcanton-execution/tests/core_entry.rs
git commit -m "Run one view core under a given node seed"
```

---

## Task 5: `check_conformance`'s sibling

**Files:**
- Modify: `crates/altcanton-execution/src/conformance.rs`
- Test: `crates/altcanton-execution/tests/view_conformance.rs`

**Interfaces:**
- Consumes: `View`, `CoreKind`, `ReassemblyError` from Task 1; `Interpreter::run_core` from
  Task 4.
- Produces: `check_view_conformance(interp: &Interpreter, view: &View) -> Result<(),
  ConformanceError>`, and `ConformanceError::{ViewNonconformant, Reassembly}`.

**`ConformanceError` stays `Debug`-only.** It already holds a `StoreError`, which derives
no `PartialEq`, so the error type cannot gain one without widening a Layer 1 type for a
test's convenience. The tests below therefore assert success with `is_ok()` and failure
with `matches!`, never with `assert_eq!` against `Ok(())`.

- [ ] **Step 1: Write the failing tests**

Create `crates/altcanton-execution/tests/view_conformance.rs`:

```rust
//! §9's check 3, for one view, and the boundary it does not cover.

use altcanton_execution::conformance::{check_view_conformance, ConformanceError};
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, ContractId, PartyId, Scalar, Seed};
use altcanton_validation::decompose::decompose;
use altcanton_validation::view::{Anchor, ContractIndex, CoreKind, InputContract, View};
use std::rc::Rc;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn counter_args(owner: &str, count: i64) -> altcanton_model::FieldMap {
    fm!{"owner" => owner, "count" => count}
}

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
}

fn input(id: &str, owner: &str, count: i64) -> InputContract {
    InputContract {
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("counter", "Counter"),
        signatories: vec![p(owner)], observers: vec![],
        arguments: counter_args(owner, count),
    }
}

/// alice's counter 5#0 carries `IncrementOther` at bob's counter 6#0. The outer
/// exercise informs alice alone; the inner one and its create inform bob alone.
/// So the transaction splits into an outer view with one subview below it, and
/// the subview is a nested core with no ancestor.
fn transaction_and_views() -> (altcanton_model::transaction::Transaction, Vec<View>) {
    let mut own = InMemoryContracts::new();
    own.insert("5#0", CodeRef::new("counter", "Counter"), counter_args("alice", 0), &["alice"], &[]);
    own.insert("6#0", CodeRef::new("counter", "Counter"), counter_args("bob", 40), &["bob"], &[]);
    let tx = interp().with_reader(Rc::new(own))
        .run_exercise_command(vec![p("alice")], Seed([7u8; 32]), "5#0", "IncrementOther",
            fm!{"other" => "6#0"}).unwrap();

    let mut ix = ContractIndex::new();
    ix.insert(input("5#0", "alice", 0));
    ix.insert(input("6#0", "bob", 40));
    let views = decompose(&tx, &ix).unwrap();
    (tx, views)
}

#[test]
fn the_transaction_splits_into_a_view_and_a_nested_one() {
    let (_tx, views) = transaction_and_views();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].core.len(), 1, "the inner exercise informs bob, not alice");
    assert_eq!(views[0].subviews.len(), 1);
    assert_eq!(views[0].subviews[0].view.core.len(), 2, "the create folded into the inner exercise");
}

/// §16: a nested core re-interprets with no ancestor available. The inner view
/// is handed to an interpreter that has never heard of 5#0 or of the outer
/// exercise, and it still conforms.
#[test]
fn a_nested_core_reinterprets_with_no_ancestor() {
    let (_tx, views) = transaction_and_views();
    let inner = &views[0].subviews[0].view;
    assert!(check_view_conformance(&interp(), inner).is_ok());
}

/// §16: a core whose input contract is absent from the recipient's store still
/// re-interprets, because the view carries it. The interpreter above holds no
/// reader at all, so 6#0 can only have come from the view.
#[test]
fn the_view_supplies_the_input_the_recipient_never_stored() {
    let (_tx, views) = transaction_and_views();
    let mut inner = views[0].subviews[0].view.clone();
    assert_eq!(inner.inputs.len(), 1);
    inner.inputs.clear();
    let err = check_view_conformance(&interp(), &inner).unwrap_err();
    assert!(matches!(err, ConformanceError::Interp(_)), "got {err:?}");
}

/// The outer view conforms too, and re-running its core re-runs the subview
/// below it — so it needs the subview's inputs, which `inputs_deep` supplies.
#[test]
fn an_outer_view_conforms_and_reaches_its_subviews_inputs() {
    let (_tx, views) = transaction_and_views();
    assert!(check_view_conformance(&interp(), &views[0]).is_ok());
}

/// §16: a tampered core fails. The create's `count` is derived by the guest
/// from the target's, so a changed value is one re-interpretation contradicts.
#[test]
fn a_tampered_core_fails() {
    let (_tx, views) = transaction_and_views();
    let mut inner = views[0].subviews[0].view.clone();
    if let CoreKind::Create(c) = &mut inner.core[1].kind {
        c.arguments.0.insert("count".into(), Scalar::Int(999));
    }
    assert!(matches!(check_view_conformance(&interp(), &inner),
        Err(ConformanceError::ViewNonconformant { .. })));
}

/// The boundary, asserted so nobody claims conformance covers it. Conformance
/// re-runs the topmost action from its own command inputs, so a changed
/// argument on that action produces a subtree that agrees with the change.
/// §9's check 1 is what binds a view's command inputs, and it arrives with the
/// branch that builds the view hash.
#[test]
fn conformance_does_not_catch_a_changed_argument_on_the_topmost_action() {
    let (_tx, views) = transaction_and_views();
    let mut inner = views[0].subviews[0].view.clone();
    // Point the inner exercise at a different contract, and give the view an
    // input to match. Re-interpretation follows the change and agrees with it.
    if let CoreKind::Exercise(ex) = &mut inner.core[0].kind {
        ex.target = ContractId("7#0".into());
    }
    inner.inputs = vec![input("7#0", "bob", 40)];
    // The create's id still derives from the untouched node seed and the same
    // arguments, so the subtree matches. Only the view hash would notice.
    assert!(check_view_conformance(&interp(), &inner).is_ok());
}

/// A view whose anchors do not reassemble has no subtree to compare against, so
/// conformance reports that rather than a mismatch.
#[test]
fn a_view_that_does_not_reassemble_is_reported_as_such() {
    let (_tx, views) = transaction_and_views();
    let mut inner = views[0].subviews[0].view.clone();
    inner.core[1].parent = Some(Anchor { core_index: 0, position: 4 });
    assert!(matches!(check_view_conformance(&interp(), &inner),
        Err(ConformanceError::Reassembly(_))));
}

/// Every view of the transaction conforms, checked the way a recipient holding
/// the whole tree would.
#[test]
fn every_view_of_the_transaction_conforms() {
    let (tx, views) = transaction_and_views();
    assert_eq!(tx.roots.len(), 1);
    let mut checked = 0;
    let mut queue: Vec<&View> = views.iter().collect();
    while let Some(v) = queue.pop() {
        assert!(check_view_conformance(&interp(), v).is_ok());
        checked += 1;
        queue.extend(v.subviews.iter().map(|s| &s.view));
    }
    assert_eq!(checked, 2);
}

/// The reassembled subtree is the transaction's own root action, which is what
/// makes comparing against it mean something.
#[test]
fn the_outer_views_subtree_is_the_transactions_root() {
    let (tx, views) = transaction_and_views();
    assert_eq!(views[0].subtree().unwrap(), tx.roots[0]);
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cargo test -p altcanton-execution --test view_conformance`
Expected: FAIL — `check_view_conformance` does not exist.

- [ ] **Step 3: Write the sibling**

In `crates/altcanton-execution/src/conformance.rs`, add these imports:

```rust
use crate::interp::Command;
use altcanton_model::transaction::Action;
use altcanton_validation::view::{CoreKind, ReassemblyError, View};
```

Add two variants to `ConformanceError`:

```rust
    /// A view re-interpreted to a subtree other than the one it and its
    /// subviews reassemble into.
    ViewNonconformant { recorded: Box<Action>, produced: Box<Action> },
    /// The view's anchors do not describe a subtree, so there is nothing to
    /// compare re-interpretation against.
    Reassembly(ReassemblyError),
```

Do not add a `PartialEq` derive to `ConformanceError`; the Interfaces block above says why,
and the tests are already written to need none.

Then add the function:

```rust
/// §9's check 3, for one view: re-interpret the core and compare the result
/// against the subtree the view and its subviews reassemble into.
///
/// Running a core runs the whole subtree below it, so the comparison covers
/// every subview as well. `inputs_deep` supplies what that needs.
///
/// **What this does not decide.** Re-interpretation starts from the topmost
/// action's own command inputs — a create's code ref and arguments, an
/// exercise's target, choice and argument — exactly as `check_conformance`
/// does. A changed command input produces a subtree that agrees with the
/// change. §6.6's view hash is what binds those, and §9 runs check 1 before
/// this one for that reason.
pub fn check_view_conformance(interp: &Interpreter, view: &View) -> Result<(), ConformanceError> {
    // CORRECTED AFTER EXECUTION — see Correction 4. These two lines are
    // reordered in the code, and the four `ExErr` arms below became a shared
    // `error_of`.
    let expected = view.subtree().map_err(ConformanceError::Reassembly)?;
    let top = view.topmost().map_err(ConformanceError::Reassembly)?;
    let action = &view.core[top];
    let command = match &action.kind {
        CoreKind::Create(c) => Command::Create { code_ref: c.code_ref.clone(), args: c.arguments.clone() },
        // No code ref: an exercise records no template, so replay has no
        // independent source to claim one from. `reinterpret` says the same.
        CoreKind::Exercise(ex) => Command::Exercise { target: ex.target.0.clone(),
            code_ref: None, choice: ex.choice.clone(), arg: ex.argument.clone() },
        CoreKind::Fetch(f) => Command::Fetch { target: f.target.0.clone(), actors: f.actors.to_vec() },
    };
    match interp.run_core(action.node_seed, &command, &view.inputs_deep()) {
        Ok(produced) if produced == expected => Ok(()),
        Ok(produced) => Err(ConformanceError::ViewNonconformant {
            recorded: Box::new(expected), produced: Box::new(produced) }),
        Err(ExErr::MissingModule(m)) => Err(ConformanceError::MissingCode(m)),
        Err(ExErr::NotFound(m)) => Err(ConformanceError::Interp(m)),
        Err(ExErr::Reject(m)) => Err(ConformanceError::NonconformantReject(m)),
        Err(ExErr::Trap(e)) => Err(ConformanceError::Interp(format!("{e:#}"))),
    }
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test -p altcanton-execution --test view_conformance`
Expected: PASS, 9 tests. (CORRECTED AFTER EXECUTION — 13, see Correction 4.)

- [ ] **Step 5: Prove the tamper test can fail**

Change the comparison to `Ok(_) => Ok(())`, ignoring `produced`. Run
`cargo test -p altcanton-execution --test view_conformance` and confirm `a_tampered_core_fails`
is the test that reddens. Restore. Record the red set.

- [ ] **Step 6: Prove `inputs_deep` is load-bearing**

Change `run_core`'s argument in `check_view_conformance` from `&view.inputs_deep()` to
`&view.inputs`. Confirm `an_outer_view_conforms_and_reaches_its_subviews_inputs` reddens
and the inner-view tests stay green. Restore. Without this measurement the two are
indistinguishable on a one-level tree.

- [ ] **Step 7: Lint and run the group**

Run: `cargo clippy -p altcanton-execution --all-targets` and `cargo test -p altcanton-execution`
Expected: no new warning, and PASS.

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-execution/src/conformance.rs crates/altcanton-execution/tests/view_conformance.rs
git commit -m "Check conformance of one view against its subtree"
```

---

## Task 6: The compilation cache

**Files:**
- Modify: `crates/altcanton-execution/src/host.rs:121-152`
- Modify: `crates/altcanton-execution/Cargo.toml`
- Test: `crates/altcanton-execution/tests/compile_cache.rs`

**Interfaces:**
- Consumes: `wasmtime::{Cache, CacheConfig}` — already available, because wasmtime's
  `cache` feature is in its default set and `Cargo.lock` already carries
  `wasmtime-internal-cache`. No dependency edit is needed for it.
- Produces: `ComponentRegistry::new_with_cache(components: Vec<(String, PathBuf)>, cache:
  Option<Cache>) -> anyhow::Result<Self>`. `ComponentRegistry::new` keeps its signature.

- [ ] **Step 1: Write the failing tests**

Create `crates/altcanton-execution/tests/compile_cache.rs`:

```rust
//! §12's decision: wasmtime's compilation cache, and the two caveats it names.

use altcanton_execution::host::ComponentRegistry;
use wasmtime::{Cache, CacheConfig};

fn fixtures() -> Vec<(String, std::path::PathBuf)> {
    ["counter", "disclosure", "iou", "market", "probes", "token"].iter()
        .map(|m| ((*m).to_string(), format!("tests/fixtures/{m}.wasm").into()))
        .collect()
}

/// A cache of this test's own, under a directory no other test shares. The
/// removal first matters: a run that failed before its cleanup would otherwise
/// leave a warm directory behind and make the cold half of the measurement lie.
fn cache_in(name: &str) -> (Cache, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("altcanton-cache-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut config = CacheConfig::new();
    config.with_directory(&dir);
    (Cache::new(config).expect("a cache under the temp directory"), dir)
}

/// The measurement §12 rests on, stated as a fact the suite keeps true: a
/// second registry over the same components reads what the first compiled.
/// It *asserts* on the hit and miss counters, because a timing assertion is a
/// flake, and it *prints* the two times, because the counters say the cache is
/// consulted and only the clock says it is worth consulting.
#[test]
fn a_second_registry_reads_the_first_ones_compilation() {
    let (cache, dir) = cache_in("hits");

    let cold = std::time::Instant::now();
    ComponentRegistry::new_with_cache(fixtures(), Some(cache.clone())).unwrap();
    let cold = cold.elapsed();
    let after_first = (cache.cache_hits(), cache.cache_misses());
    assert_eq!(after_first.0, 0, "a cold cache hits nothing");
    assert!(after_first.1 > 0, "a cold cache misses; got {after_first:?}");

    let warm = std::time::Instant::now();
    ComponentRegistry::new_with_cache(fixtures(), Some(cache.clone())).unwrap();
    let warm = warm.elapsed();
    assert!(cache.cache_hits() > 0, "the second registry hit nothing: {:?}",
        (cache.cache_hits(), cache.cache_misses()));

    println!("six fixtures: cold {cold:?}, warm {warm:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// §12's first caveat: the cache directory is shared across concurrently
/// running tests. Wasmtime writes an entry to a lock path and renames it into
/// place, which is atomic, so concurrent writers do not tear one another's
/// entries. This asserts that rather than assuming it.
#[test]
fn concurrent_registries_share_one_cache_directory() {
    let (cache, dir) = cache_in("concurrent");
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..4).map(|_| {
            let cache = cache.clone();
            s.spawn(move || ComponentRegistry::new_with_cache(fixtures(), Some(cache)).is_ok())
        }).collect();
        for h in handles {
            assert!(h.join().expect("no thread panicked"), "a concurrent registry failed to build");
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A registry with no cache still builds. A process that cannot open its cache
/// directory must run slowly rather than refuse to start.
#[test]
fn a_registry_without_a_cache_still_builds() {
    ComponentRegistry::new_with_cache(fixtures(), None).unwrap();
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cargo test -p altcanton-execution --test compile_cache`
Expected: FAIL — `new_with_cache` does not exist.

- [ ] **Step 3: Add `tracing`**

In `crates/altcanton-execution/Cargo.toml`, add to `[dependencies]`, in the position that
keeps the existing block's style:

```toml
tracing.workspace = true
```

- [ ] **Step 4: Enable the cache**

In `crates/altcanton-execution/src/host.rs`, change the `wasmtime` import line to add the
two cache types, then replace `ComponentRegistry::new` with:

```rust
    /// One cache per process, and one worker thread with it. `Cache::new`
    /// spawns that thread, and `Interpreter::new` runs once per submitted
    /// request and once per delivered request, so a cache per registry would
    /// spawn a thread per request. Cloning a `Cache` shares the thread.
    ///
    /// A cache that cannot be opened is not fatal. It is an optimization, and a
    /// participant that refuses to start because its cache directory is
    /// unwritable is worse than one that recompiles. The warning carries no
    /// `node` field because this crate has no node identity; the caller's
    /// `participant` span supplies it when there is one.
    fn shared_cache() -> Option<Cache> {
        static CACHE: std::sync::OnceLock<Option<Cache>> = std::sync::OnceLock::new();
        CACHE.get_or_init(|| match Cache::new(CacheConfig::new()) {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"),
                    "no wasm compilation cache; every run recompiles its components");
                None
            }
        }).clone()
    }

    pub fn new(components: Vec<(String, std::path::PathBuf)>) -> anyhow::Result<Self> {
        Self::new_with_cache(components, Self::shared_cache())
    }

    /// `new`, with the cache chosen by the caller. Tests use it to point at a
    /// directory of their own; nothing else should.
    pub fn new_with_cache(components: Vec<(String, std::path::PathBuf)>, cache: Option<Cache>)
        -> anyhow::Result<Self>
    {
        let mut config = Config::new();
        config.consume_fuel(true);
        // §12 measured this over the six committed fixtures at `703c1ee`, in the
        // dev profile: 1346 ms to compile them cold, 55 ms warm in a new
        // process. The first run after `just build-contracts` pays the cold cost
        // again, because the components' bytes changed.
        config.cache(cache);
        let engine = Engine::new(&config)?;
```

Leave the rest of the method — the linker, the duplicate-module guard, the loop — exactly
as it stands.

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cargo test -p altcanton-execution --test compile_cache`
Expected: PASS, 3 tests.

- [ ] **Step 6: Prove the hits assertion can fail**

Change `config.cache(cache)` to `config.cache(None)`. Run
`cargo test -p altcanton-execution --test compile_cache` and confirm
`a_second_registry_reads_the_first_ones_compilation` reddens on its `cache_misses() > 0`
assertion, which is the first thing it checks. Restore. Record the red set.

- [ ] **Step 7: Measure it**

The cold-against-warm comparison runs inside the test above, over a directory of its own,
so it needs no command against the developer's real cache and destroys nothing:

```bash
cargo test -p altcanton-execution --test compile_cache -- --nocapture a_second_registry
```

Record the printed `cold` and `warm` numbers, the commit, and the machine. §12 measured
1346 ms cold and 55 ms warm at `703c1ee`; the shape should hold even if the numbers move.
**If the two are within noise of one another, stop and report** rather than claiming a win:
the counters would then be saying the cache is consulted while the clock says reading it
costs as much as compiling. Do not delete the developer's default cache directory to force
a cold run — the test's own directory is what makes that unnecessary.

- [ ] **Step 8: Run the six-group suite, as the cross-process evidence**

CORRECTED AFTER EXECUTION — see Correction 5. The claim below is false: `cargo test` runs a
group's test binaries one after another, not at once, so the suite never puts two processes
on the cache directory simultaneously. Run the six groups for their counts, which is reason
enough; do not read them as evidence for §12's concurrency caveat.

The in-process test above proves concurrent threads share one cache. The suite is what
proves concurrent **processes** do: after this change every test binary in a group shares
the default cache directory, and a group runs several at once. Run all six groups, in the
order `CLAUDE.md` gives, and record each count.

- [ ] **Step 9: Commit**

```bash
git add crates/altcanton-execution/src/host.rs crates/altcanton-execution/Cargo.toml Cargo.lock crates/altcanton-execution/tests/compile_cache.rs
git commit -m "Cache wasm compilation across runs"
```

---

## Task 7: The record

**Files:**
- Modify: `CHANGELOG.md`
- Modify: `HANDOVER.md`
- Modify: `CLAUDE.md`

- [ ] **Step 1: Regenerate the sabotage table**

Run: `just sabotage`
This branch adds tests to `altcanton-validation` and `altcanton-execution`. None of them
calls `create_args` or `exercise_args`, so no cell should move. If one does, read why
before accepting it, and never edit a cell by hand.

- [ ] **Step 2: Run the six groups and record the counts**

Run each of the six commands in `CLAUDE.md`, one at a time, never two Docker groups at
once. Sum with the whole-line pattern:

```bash
grep -oE '^test result: ok\. [0-9]+ passed'
```

`main` reads 347 at `3493b72`, with 258 in the workspace group. State the new total and the
new workspace count at the commit measured.

- [ ] **Step 3: Lint**

Run: `just lint`
Expected: exit 0, with the same 7 warnings `main` carries. An eighth is a defect to fix
before the PR.

- [ ] **Step 4: Run the demo once**

The cache changes the submission path, so the demo must still run end to end.

```bash
just neo4j-layer3-stop
just demo-layer3-up
pkill -f demo_layer3 && just neo4j-layer3-stop
```

Its narration and its verdict-free outcome are unchanged by this branch: nothing here
touches a binary. Confirm that, and say so.

- [ ] **Step 5: Add the CHANGELOG entry**

Under the unreleased heading in `CHANGELOG.md`, in the style of the entries around it,
record: the view tree and its decomposition, §9's checks 2 and 3, the one-core entry
point, and wasmtime's compilation cache. Name what is deliberately absent — the view hash,
the wire, the mediator — so a reader of the changelog alone does not think 3d is done.

- [ ] **Step 6: Rewrite `HANDOVER.md`**

Replace the "Where things stand" and "What is next" sections. What is next is 3d's second
branch: the mediator and the verdict, per §19 decision 3. Carry forward, because they are
still true and still unclosed:

- The transaction seed is the master key to the whole seed tree, and §6.3's list of what a
  view carries must never include it. `Transaction.seed` still travels on the wire.
- §9's check 2 concedes the outermost topmost seed, and this branch's
  `the_topmost_seed_of_a_view_is_taken_as_given` is now the test that pins the concession.
- Issue #56 closes on the third branch and not before.

Add, because they are new:

- Conformance does not bind a view's command inputs; §6.6's hash does, and
  `conformance_does_not_catch_a_changed_argument_on_the_topmost_action` is the test that
  says so. A reviewer who reads check 3 as covering more than it does should read that test.
- The first run after `just build-contracts` pays the cold compile cost again.

- [ ] **Step 7: Add the durable facts to `CLAUDE.md`**

Two lines belong in the file that holds what stays true, not in the handover:

- The wasm compilation cache is on, process-wide, and its directory is wasmtime's default.
  A cold run costs 1346 ms over the six fixtures and a warm one 55 ms, measured at
  `703c1ee`. `just build-contracts` makes the next run cold again.
- `altcanton-validation` now carries the view tree, and `View`'s `inputs` are the core's
  own while `inputs_deep` is the subtree's. Re-interpreting a core runs the subtree, so
  conformance uses the second.

- [ ] **Step 8: Commit and open the PR**

```bash
git add CHANGELOG.md HANDOVER.md CLAUDE.md
git commit -m "Record 3d branch one"
git push -u origin feature/3d-view-conformance
```

Write the PR body for a reviewer with no context, in the five-part lead the `pr-summary`
skill describes. It must carry: the six-group counts at the pushed commit, the `just lint`
result, the cache measurement with its commit and machine, every sabotage measurement from
tasks 1, 2, 3, 4, 5 and 6 with its red set, and the list of what this branch deliberately
does not build.

---

## Self-review

**Spec coverage.** §6.1's fold predicate and the core-and-subview split: Task 2. §6.2's
confirming-party table: `action_confirmers`, Task 2 step 3. §6.3's eight items: items 1, 2,
4, 5, 6, 7 and 8 are fields of `View`, `CoreAction` and `Subview` in Task 1; item 3 is
`inputs`, filled in Task 2. §6.4's seed tree: already merged as PR #65; this branch reads
it in Tasks 2, 3 and 4. §9 check 2: Task 3. §9 check 3: Task 5. §9's "one new interface in
`altcanton-execution`": Task 4. §12: Task 6. §16's decomposition, conformance and
seeds-and-ids clusters: Tasks 1, 2, 3 and 5. §16's domain-separation, sequencer, watermark,
informee, consistency, grounding, identity, spine, verdict, mediator, participant and
privacy clusters: not this branch, and "What this branch does not build" says why.

**Gaps this plan concedes, each with a disposition.**

- **Nothing in production calls `decompose` or either check.** This is a library branch by
  §19 decision 3's design; the callers are branches two and three. Disposition: the tests
  are the callers, and Task 5's `every_view_of_the_transaction_conforms` walks a real
  transaction through the whole path.
- **Conformance does not bind the topmost action's command inputs.** Disposition: asserted
  by `conformance_does_not_catch_a_changed_argument_on_the_topmost_action`, and named in
  `check_view_conformance`'s doc comment and in `HANDOVER.md`.
- **The outermost view's topmost node seed is unchecked.** Disposition: §9 concedes it,
  and `the_topmost_seed_of_a_view_is_taken_as_given` proves the check does not simply
  reject everything.
- **`ContractIndex::contract_info` always answers `Unknown`.** Disposition: stated in its
  doc comment, and `check_consistency_tolerant` tolerates an `Unknown`, so a caller that
  hands it to Layer 1 by mistake gets tolerance rather than a wrong `Active`.
- **The cache warning carries no `node` field.** Disposition: decision 3 at the head of
  this plan, and the doc comment on `shared_cache`.

**Type consistency.** `Anchor { core_index: usize, position: u32 }` is the one anchor type,
used by `CoreAction::parent` and by `Subview::anchor`. `View::topmost` returns
`Result<usize, ReassemblyError>` and both `subtree` and `check_seeds_and_ids` call it.
`run_core` takes `&[InputContract]` and `inputs_deep` returns `Vec<InputContract>`.
`ContractIndex` is keyed by `ContractId`, which Task 1 step 1 gives `Ord`.
`ConformanceError` stays `Debug`-only, and Task 5 step 3 says to write the tests'
success assertions as `is_ok()` for that reason.
