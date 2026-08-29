# Node seed tree implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development
> (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the transaction-wide create counter with a node seed tree, so a participant
holding one subtree can re-derive every contract id inside it.

**Architecture:** A node's seed derives from its parent's seed and its position among that
parent's consequences. `altcanton-model` gains `derive_node_seed`, and `derive_contract_id`
takes that node seed in place of `(transaction seed, create_index)`. `altcanton-execution`'s
`PartialTx` drops `next_local` and gives every frame the seed of the node whose consequences it
collects. No action stores its seed: the tree plus the transaction seed determines every seed.

**Tech Stack:** Rust 1.97.1, SHA-256 through `sha2` 0.10 (already a dependency of
`altcanton-model`), `just` for the suite and the sabotage table.

**Spec:** `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`.
Three parts of it govern this work. §6.4 describes the node seed tree. §19 decision 2 ships it
ahead of 3d, in its own pull request. §19 decision 4 puts issues #30 and #50 behind it.

## Global Constraints

- **This is one pull request, and it carries no 3d protocol code.** §19 decision 2 splits it out
  so a reviewer sees that only ids moved. Views, the mediator and addressed delivery belong to
  the three branches after it.
- **The toolchain is pinned at `1.97.1`.** Do not edit `rust-toolchain.toml`.
- **No new dependency.** `sha2` 0.10 is already in `crates/altcanton-model/Cargo.toml`.
- **Run the suite in six groups, never one command** (CLAUDE.md, "Commands"). Four groups need
  Docker, and two Docker groups at once produce `WaitContainer(StartupTimeout)` failures.
- **Sum test counts with a whole-line pattern:** `grep -oE '^test result: ok\. [0-9]+ passed'`.
- **`cargo fmt --all --check` is not a gate.** Never reformat an existing line. Write a new line
  in the style of the file it joins.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** This work does not touch that
  crate at all.
- **§2 of the design forbids porting from Canton.** This plan derives nothing from Canton
  source, and no step reads any. The seed formula below is this project's own.
- **There is no CI.** Every quality claim in the pull request body must quote output you ran.
- **Stage new files by name.** `git status --short | grep -v '^??'` drops untracked files.
- **Never share a `CARGO_TARGET_DIR` between two checkouts of this workspace.** Cargo reuses the
  artifacts across them. A run in one tree then reports the other tree's tests. Measured on
  2026-08-29: the clean main tree at `d24f26f` reported the four `node_seed` tests, which exist
  only in a worktree. `cargo clean -p altcanton-model -p altcanton-execution` ended it. If you
  work in a worktree, give it its own target directory.

---

## What this change moves, measured

**One pinned hash literal exists in the code**, at `crates/altcanton-model/src/ids.rs:198`.
Measured at `d24f26f` with `rg -no '"[0-9a-f]{64}"' --glob '!target'`: it returns that line and
one line in an old plan document. §6.4 says "the demo's recorded hashes move with them", and the
demo records none. Three places could hold one and do not: `demo_layer3.rs`, its `guide/`
assets, and `crates/altcanton-execution/examples/demo.rs`. **Say this in the pull request
body.** A reviewer reading §6.4 will look for demo edits that do not exist.

**Ids move anyway, in every run.** They are not asserted anywhere except that one literal, so
nothing else goes red. That is the reason Task 3 exists: it adds the assertions that would
notice.

---

## How this plan was verified

**Every code block in Tasks 1, 2 and 3 was applied to a git worktree at `d24f26f` on 2026-08-29,
compiled, and run.** The blocks in this document are byte-identical to the code that passed: a
diff of the plan's `derive_node_seed`, its `PartialTx` rewrite, its three builder tests, its four
model tests and the whole of `seed_tree.rs` against the worktree's files reports no difference.

**Two tests arrived after that run, and each was verified the same way.** Task 2's review found
that `record_exercise`'s assertion had no test, and the final review found that no test composed
depth with a non-zero position. Both tests were run green, then sabotaged to confirm they fail.
They are rows S6 and S7 of Task 3's table. The claim above still holds for what it covers.

What that run measured, and where each number appears below:

| Reading | Value |
|---|---|
| Workspace test group, before | 245 passed |
| Workspace test group, after all three tasks | 256 passed, 0 failed |
| Its per-task steps | 245 → 249 (Task 1) → 252 (Task 2) → 256 (Task 3) |
| All six groups, after | 345 passed, 0 failed |
| Clippy over the workspace | 7 warnings before and after, none in a changed file |
| Sabotages proving the new tests can fail | 8, each with its measured red set (Task 3 step 4) |
| Compiler errors at each fail-first step | measured, quoted in Task 1 step 3 and Task 2 step 2 |

**Two claims the run corrected.** A sabotage written as `derive_node_seed(&self.seed, ...)` does
not compile, and the walk test was first written over a one-chain transaction that could not
detect a position error at all. Both fixes are in the plan.

**A third correction, from PR #65's review on 2026-08-30.** The reservation lived on the parent
frame, and `push_frame` overwrote it. Two faults followed. A rejected nested exercise left the
parent a stale reservation. `host.rs:104` makes that reachable, because it hands a rejection back
to the guest as an ordinary error, and a guest can swallow one. The guard could also read a later
frame's reservation rather than the recorded exercise's own, and pass on the wrong number. The
position now rides on the child frame and leaves through `pop_frame`, so an abandoned frame
carries it away. `record_exercise` takes it as a `derived_at: Option<u32>` parameter. Two tests
arrive with the change, and Task 3 gains row S8.

**Task 2's code blocks below therefore no longer match the shipped code.** They record what was
planned and run at `d24f26f`. `crates/altcanton-execution/src/builder.rs` is the authority on the
shape that shipped. The review replaced Task 2's `Frame`, `push_frame`, `pop_frame` and
`record_exercise` blocks.

**This does not make the plan right.** A worktree run proves the code compiles and the assertions
hold. It says nothing about whether the design is the one 3d needs, which is what a reviewer
reads §6.4 for.

---

## File structure

| File | Responsibility after this change |
|---|---|
| `crates/altcanton-model/src/ids.rs` | Adds `derive_node_seed`. `derive_contract_id` takes a node seed and loses `create_index`. Both pinned by a byte-format test. |
| `crates/altcanton-model/src/lib.rs` | Re-exports `derive_node_seed` beside `derive_contract_id`. |
| `crates/altcanton-execution/src/builder.rs` | `PartialTx` frames carry a seed and their own position among their parent's consequences. `record_create` derives its node seed from the frame it is in. |
| `crates/altcanton-model/src/transaction.rs:59-62` | `preorder_nodes`'s doc comment stops calling the preorder index the basis for contract ids. |
| `crates/altcanton-execution/tests/conformance.rs` | One test renamed: it no longer names `create_index`. |
| `crates/altcanton-execution/tests/seed_tree.rs` | **New.** Two interpreter-level proofs: one hardcoded path, and one walk over `preorder_nodes` that re-derives every id from the transaction alone. |
| `docs/contract-language.md` | The "Contract identity" section drops the create index. |
| `docs/theory/ledger-model-foundations.md` | The Layer 2 payload/identity bullet drops the create index. Its own Maintenance line requires this. |
| `CHANGELOG.md` | One `### Changed` entry under `[Unreleased]`. |
| `HANDOVER.md` | Rewritten for this piece of work, with a freshly generated sabotage table. |

`crates/altcanton-execution/src/interp.rs` **changes in one line**, which PR #65's review added.
`pop_frame` now returns a position beside the consequences, and `record_exercise` takes it. The
plan expected no change here at all. The interpreter's frame discipline already brackets each
choice body, and that part held.

---

### Task 1: `derive_node_seed` in `altcanton-model`

**Files:**
- Modify: `crates/altcanton-model/src/ids.rs` (add after `derive_contract_id`, before `put_lp`)
- Modify: `crates/altcanton-model/src/lib.rs:6`
- Test: `crates/altcanton-model/src/ids.rs`, the existing `mod tests`

**Interfaces:**
- Consumes: `Seed` (`ids.rs:42`), a public tuple struct over `[u8; 32]`.
- Produces: `pub fn derive_node_seed(parent: &Seed, position: u32) -> Seed`, re-exported from
  `altcanton_model`. Task 2 calls it from `PartialTx`, and Tasks 2 and 3 call it from tests.

Nothing calls the new function in this task. A reviewer can accept or reject it on its own.

- [ ] **Step 1: Record the baseline, before touching anything**

Run the six groups and keep the output. You need the counts to state what this change did.
Run `just lint` too, and keep its output: Task 2 compares the workspace warnings against it.

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
just test-contracts
```

Sum each group's passes with `grep -oE '^test result: ok\. [0-9]+ passed'`. Write the total and
the commit (`d24f26f`) into your notes. Do not append anything to a command you are measuring.

- [ ] **Step 2: Write the failing tests**

Add these to the `mod tests` block at the end of `crates/altcanton-model/src/ids.rs`. They use
the private `hex` helper, which `use super::*` already brings into the module.

```rust
    #[test]
    fn node_seed_is_deterministic() {
        let parent = Seed([7u8; 32]);
        assert_eq!(derive_node_seed(&parent, 3), derive_node_seed(&parent, 3));
    }

    #[test]
    fn node_seed_changes_with_position() {
        let parent = Seed([7u8; 32]);
        assert_ne!(derive_node_seed(&parent, 0), derive_node_seed(&parent, 1));
    }

    #[test]
    fn node_seed_changes_with_parent() {
        assert_ne!(derive_node_seed(&Seed([1u8; 32]), 0), derive_node_seed(&Seed([2u8; 32]), 0));
    }

    /// Pins the byte format, the way `derive_contract_id_byte_format_is_pinned` does.
    /// The literals cannot prove the field order is right, only that no later edit
    /// changes it.
    #[test]
    fn node_seed_byte_format_is_pinned() {
        let parent = Seed([7u8; 32]);
        assert_eq!(hex(&derive_node_seed(&parent, 0).0),
            "ca6ef55be9de326ef13f9fbd7cea750d2f96999e166f0bcc042a0866573ff0f8");
        assert_eq!(hex(&derive_node_seed(&parent, 1).0),
            "bae1b9f2cab5bf036e5c01b3eacd6e11116b5b7e697f256480e01e881bd074c9");
    }
```

- [ ] **Step 3: Run the tests to verify they fail**

Run: `cargo test -p altcanton-model`
Expected, measured: **8 errors, every one `error[E0425]: cannot find function `derive_node_seed`
in this scope`**, and `could not compile altcanton-model (lib test) due to 8 previous errors`.
Eight, because each of the four tests calls it twice.

- [ ] **Step 4: Write the implementation**

Insert into `crates/altcanton-model/src/ids.rs`, directly after `derive_contract_id`'s closing
brace and before `fn put_lp`:

```rust
const SEED_DS: &[u8] = b"altcanton-node-seed-v1";

/// A node's seed, from its parent's seed and its position among that parent's
/// consequences (§6.4): `SHA-256(DS ‖ parent ‖ position)`. The transaction's own
/// seed stands as the parent of every root action, so a create's id depends on the
/// whole path down to it and on no transaction-wide counter.
///
/// Its own domain separator keeps a node seed from colliding with a contract id
/// computed over the same bytes, the way `CID_DS` does for ids.
pub fn derive_node_seed(parent: &Seed, position: u32) -> Seed {
    let mut h = Sha256::new();
    h.update(SEED_DS);
    h.update(parent.0);
    h.update(position.to_be_bytes());
    let out: [u8; 32] = h.finalize().into();
    Seed(out)
}
```

Then widen the re-export at `crates/altcanton-model/src/lib.rs:6`:

```rust
pub use ids::{CodeRef, ContractId, Offset, PartyId, Seed, derive_contract_id, derive_node_seed};
```

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cargo test -p altcanton-model`
Expected: `test result: ok. 39 passed`, up from 35. **This is measured, not predicted**: the code
in Steps 2 and 4 was applied to a worktree at `d24f26f` on 2026-08-29 and run. The four new tests
pass, and `derive_contract_id_byte_format_is_pinned` still passes untouched.

The two pinned literals were computed against a Python model of `derive_contract_id` and
`canonical_bytes`. That model reproduced `ids.rs:198`'s existing literal exactly, which is the
control that makes the new literals trustworthy. **If either assertion fails, stop.** Either the
implementation differs from the code block above, or the control no longer holds. Read the
actual value in the failure message before changing anything.

- [ ] **Step 6: Prove the two new assertions can fail**

**Back the file up before you sabotage it.** These steps come before the commit, so the file
holds tests you have not committed yet. `git checkout -- <path>` restores the *committed* state
and discards them. Task 3's implementer hit exactly this on 2026-08-29: each restore of
`builder.rs` wiped the guard test it had just written. Use `cp <path> /tmp/keep` first and
restore with `cp /tmp/keep <path>`, or commit before sabotaging and let `git checkout` be safe.

Delete `h.update(position.to_be_bytes());`, run `cargo test -p altcanton-model`, and expect
`node_seed_changes_with_position` and `node_seed_byte_format_is_pinned` red. Restore with
`git checkout -- crates/altcanton-model/src/ids.rs`. Then delete `h.update(parent.0);` and expect
`node_seed_changes_with_parent` and `node_seed_byte_format_is_pinned` red. Restore again and
re-run to green.

These are rows S1 and S5 of Task 3's table, read at this point in the plan where only the model
has changed. Task 3 reads them again across both crates.

**`node_seed_is_deterministic` goes red under neither**, and no sabotage kills it. Task 3 step 3
says why it is here anyway.

- [ ] **Step 7: Commit**

```sh
git add crates/altcanton-model/src/ids.rs crates/altcanton-model/src/lib.rs
git commit -m "Derive a node seed from a parent and a position"
```

---

### Task 2: Ids derive from a node seed, and `PartialTx` grows the tree

**Files:**
- Modify: `crates/altcanton-model/src/ids.rs:48-68` and its `mod tests`
- Modify: `crates/altcanton-model/src/transaction.rs:59-62` (one doc comment)
- Modify: `crates/altcanton-execution/src/builder.rs:14-61` and its `mod tests`
- Modify: `crates/altcanton-execution/tests/conformance.rs:17-31`
- Modify: `docs/contract-language.md:753-759`
- Modify: `docs/theory/ledger-model-foundations.md:78`

**Interfaces:**
- Consumes: `derive_node_seed(&Seed, u32) -> Seed` from Task 1.
- Produces: `derive_contract_id(node_seed: &Seed, code_ref: &CodeRef, args_canonical: &[u8],
  signatories: &[PartyId], observers: &[PartyId]) -> ContractId` — five parameters, one fewer
  than today. `PartialTx::new`, `push_frame`, `pop_frame`, `record_create`, `record_fetch`,
  `record_exercise`, `local` and `finish` all keep their current signatures. PR #65's review then
  changed two of them. `pop_frame` returns a position beside its consequences, and
  `record_exercise` takes that position.

**Why one task.** Removing `create_index` breaks `builder.rs` in the same edit. Splitting the
two leaves a commit where an id derives from a seed that is not the node's. No reviewer should
have to reason about that state.

- [ ] **Step 1: Write the failing tests**

Two go in `crates/altcanton-model/src/ids.rs`'s `mod tests`. Replace
`identical_creates_differ_by_index` — the index it names is gone — with this:

```rust
    #[test]
    fn identical_creates_differ_by_node_seed() {
        let cr = CodeRef::new("m", "Iou");
        let a = canon(fm!{"amount" => 5i64});
        let tx = Seed([7u8; 32]);
        let id0 = derive_contract_id(&derive_node_seed(&tx, 0), &cr, &a, &[PartyId("alice".into())], &[]);
        let id1 = derive_contract_id(&derive_node_seed(&tx, 1), &cr, &a, &[PartyId("alice".into())], &[]);
        assert_ne!(id0, id1);
    }
```

Three go in `crates/altcanton-execution/src/builder.rs`'s `mod tests`. They are the tests the
old counter fails.

```rust
    /// A create's position counts every sibling, not only the creates. The old
    /// transaction-wide counter ignored the fetch and gave this create index 0.
    #[test]
    fn a_creates_position_counts_every_sibling() {
        let tx = altcanton_model::Seed([3u8; 32]);
        let mut b = PartialTx::new(vec![p("alice")], tx);
        b.push_frame();
        b.record_fetch(ContractId("other".into()), NonEmpty::one(p("alice")));
        let id = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let expected = derive_contract_id(&derive_node_seed(&tx, 1), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }

    /// The nested create's seed walks two links: the exercise's own seed, then the
    /// create's position inside the exercise's consequences.
    #[test]
    fn a_nested_creates_seed_walks_through_its_exercise() {
        let tx = altcanton_model::Seed([3u8; 32]);
        let mut b = PartialTx::new(vec![p("alice")], tx);
        b.push_frame();                       // root
        b.push_frame();                       // the exercise's body
        let id = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let consequences = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences);
        let exercise_seed = derive_node_seed(&tx, 0);
        let expected = derive_contract_id(&derive_node_seed(&exercise_seed, 0), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }

    /// Two identical creates, one under each of two exercises, at the same position
    /// inside their own bodies. Only the path separates them.
    #[test]
    fn identical_creates_under_different_exercises_differ() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed([3u8; 32]));
        b.push_frame();
        let mut ids = Vec::new();
        for _ in 0..2 {
            b.push_frame();
            ids.push(b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64},
                NonEmpty::one(p("alice")), vec![]));
            let consequences = b.pop_frame();
            b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
                vec![], fm!{}, true, consequences);
        }
        assert_ne!(ids[0], ids[1]);
    }
```

`derive_contract_id`, `derive_node_seed`, `canonical_bytes`, `CodeRef`, `ContractId`, `NonEmpty`
and `fm!` all reach this module through the file's own imports and `use super::*`. Only `Seed`
needs its path written out, because `builder.rs` refers to it as `altcanton_model::Seed`
throughout.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p altcanton-model`
Expected, measured: **4 errors** — 2 × `error[E0061]: this function takes 6 arguments but 5
arguments were supplied`, and 2 × `error[E0308]: mismatched types`. The E0308s follow the E0061s:
`&derive_node_seed(&tx, 0)` lands in the `create_index: u32` slot.

Run: `cargo test -p altcanton-execution --lib`
Expected, measured: **7 errors** — the same 2 × E0061 and 2 × E0308, plus 3 × `error[E0425]:
cannot find function `derive_node_seed` in this scope`, because `builder.rs`'s import does not
name it yet. Step 5 adds it.

- [ ] **Step 3: Change `derive_contract_id`**

In `crates/altcanton-model/src/ids.rs`, replace the doc comment and signature at lines 48-60:

```rust
/// Authenticated, content-addressed contract id (§4.1):
/// `SHA-256(DS ‖ node_seed ‖ module ‖ name ‖ args_canonical ‖ sigs ‖ obs)`,
/// hex-rendered. Party sets are sorted (they are sets). All variable-length
/// fields are length-prefixed, so the module/name split is committed to: the pair
/// `("a", "b#c")` and the pair `("a#b", "c")` give different ids.
///
/// The node seed carries the create's position in the transaction tree, which a
/// transaction-wide index used to carry (§6.4). A participant holding one subtree
/// can re-derive every id inside it, because the seed of that subtree's top is all
/// it needs.
pub fn derive_contract_id(
    node_seed: &Seed, code_ref: &CodeRef, args_canonical: &[u8],
    signatories: &[PartyId], observers: &[PartyId],
) -> ContractId {
    let mut h = Sha256::new();
    h.update(CID_DS);
    h.update(node_seed.0);
```

Delete the line `h.update(create_index.to_be_bytes());`. Leave the rest of the body unchanged.

- [ ] **Step 4: Update the remaining `derive_contract_id` tests**

**Sixteen call sites in `mod tests` carried the index argument at `d24f26f`**, fifteen passing
`0` and one passing `1`. Step 1 already replaced the two inside
`identical_creates_differ_by_index`, so **fourteen remain now.** Read them with:

```sh
grep -n ', 0, \|, 1, ' crates/altcanton-model/src/ids.rs
```

Delete the index argument from every one. They keep passing a `Seed` — it is now read as a node
seed rather than a transaction seed, and no test needs to say which. Both counts are measured,
not estimated.

The fourteen sit in `derive_is_deterministic`,
`differ_by_seed_and_by_contents_and_by_parties`, `party_set_order_does_not_matter`,
`split_position_changes_the_id`, `module_alone_and_name_alone_each_change_the_id`, and
`derive_contract_id_byte_format_is_pinned`. The next edit replaces the last of those outright,
so do this sweep first and let that edit land on a call site that already reads correctly.

The pinned test changes value. Replace it with:

```rust
    /// Pins the byte format for sub-project 3d. The literal is captured from a
    /// green run: it cannot prove the field order is right, only that no later
    /// edit changes it. The seed here is a node seed, so this pins the two
    /// functions together.
    #[test]
    fn derive_contract_id_byte_format_is_pinned() {
        let id = derive_contract_id(
            &derive_node_seed(&Seed([7u8; 32]), 0), &CodeRef::new("m", "Iou"),
            &canon(fm!{"amount" => 5i64}), &[PartyId("alice".into())], &[],
        );
        assert_eq!(id.0, "656aa78c8ec88c59de62139d41192c67b633f7f6868be98527093c5b15c04d15");
    }
```

That literal comes from the same verified model as Task 1's. If it fails, read the actual value
in the message and stop rather than pasting it in.

- [ ] **Step 5: Give every frame a seed**

In `crates/altcanton-execution/src/builder.rs`, replace the `PartialTx` struct and its `impl`
header through `record_exercise`. The import line at the top gains `derive_node_seed`:

```rust
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, derive_contract_id, derive_node_seed};
```

```rust
/// The consequences of one node, and the seed that node was given. The root frame's
/// seed is the transaction's own, so a root action derives from it exactly as a
/// nested action derives from its exercise.
struct Frame {
    seed: altcanton_model::Seed,
    actions: Vec<Action>,
    /// The position `push_frame` promised the child exercise. `record_exercise`
    /// checks that the exercise really lands there, because the child's whole
    /// subtree already derived from that number.
    reserved: Option<u32>,
}

pub struct PartialTx {
    submitters: Vec<PartyId>,
    seed: altcanton_model::Seed,
    frames: Vec<Frame>,
    locals: HashMap<String, LocalContract>,
}

impl PartialTx {
    pub fn new(submitters: Vec<PartyId>, seed: altcanton_model::Seed) -> Self {
        Self { submitters, seed, frames: Vec::new(), locals: HashMap::new() }
    }
    pub fn push_frame(&mut self) {
        let seed = match self.frames.last_mut() {
            None => self.seed,
            Some(parent) => {
                let position = parent.actions.len() as u32;
                parent.reserved = Some(position);
                derive_node_seed(&parent.seed, position)
            }
        };
        self.frames.push(Frame { seed, actions: Vec::new(), reserved: None });
    }
    pub fn pop_frame(&mut self) -> Vec<Action> {
        self.frames.pop().expect("frame underflow").actions
    }
    fn top(&mut self) -> &mut Frame { self.frames.last_mut().expect("no active frame") }

    /// Infallible now. It returned a `Result` only because lowering JSON could reject
    /// a float or an oversized integer, and the payload traits reject both at compile
    /// time.
    pub fn record_create(&mut self, code_ref: CodeRef, arguments: FieldMap,
        signatories: NonEmpty<PartyId>, observers: Vec<PartyId>) -> ContractId {
        let frame = self.top();
        let node_seed = derive_node_seed(&frame.seed, frame.actions.len() as u32);
        let canon = canonical_bytes(&arguments);
        let cid = derive_contract_id(&node_seed, &code_ref, &canon, &signatories, &observers);
        self.locals.insert(cid.0.clone(), LocalContract {
            code_ref: code_ref.clone(), arguments: arguments.clone(),
            signatories: signatories.to_vec(), observers: observers.clone(),
        });
        self.top().actions.push(Action::Create(Create {
            contract_id: cid.clone(), code_ref, signatories, observers, arguments }));
        cid
    }
    pub fn record_fetch(&mut self, target: ContractId, actors: NonEmpty<PartyId>) {
        self.top().actions.push(Action::Fetch(Fetch { target, actors }));
    }
    // Args mirror the `Exercise` action fields 1:1; grouping them into a struct isn't worth it.
    #[allow(clippy::too_many_arguments)]
    pub fn record_exercise(&mut self, target: ContractId, choice: String, actors: NonEmpty<PartyId>,
        choice_observers: Vec<PartyId>, argument: FieldMap, consuming: bool, consequences: Vec<Action>) {
        let frame = self.top();
        let reserved = frame.reserved.take();
        let position = frame.actions.len() as u32;
        assert_eq!(reserved, Some(position),
            "the exercise lands at {position}, and its body derived from {reserved:?}");
        self.top().actions.push(Action::Exercise(Exercise { target, choice, actors, choice_observers, argument, consuming, consequences }));
    }
    pub fn local(&self, id: &ContractId) -> Option<&LocalContract> { self.locals.get(&id.0) }
    pub fn finish(mut self) -> Transaction {
        assert_eq!(self.frames.len(), 1, "finish requires exactly the root frame");
        Transaction { seed: self.seed, submitters: self.submitters, roots: self.frames.pop().unwrap().actions }
    }
}
```

**The assertion is the guard the positional derivation needs.** `push_frame` derives the child
seed before the body runs, from the position the exercise will take. Nothing may push an action
into the parent frame in between. The assertion says so, and it panics on a host bug rather than
minting ids under a wrong path.

- [ ] **Step 6: Run the tests to verify they pass**

Run: `cargo test -p altcanton-model && cargo test -p altcanton-execution --lib`
Expected: `39 passed` for the model and `12 passed` for the execution lib, up from 9. **Both
numbers are measured**, from the same worktree run.

`record_create_mints_content_addressed_id_and_is_referenceable` and `nested_frame_nests_consequences`
both still pass, unedited. The first one's two creates now sit at positions 0 and 1 of the root
frame, so their ids still differ. The second one pushes two frames and then records the exercise,
which is exactly the path the new assertion in `record_exercise` guards.

- [ ] **Step 7: Rename the test that names the old counter**

In `crates/altcanton-execution/tests/conformance.rs`, replace lines 17-20 and the assertion
message at line 30:

```rust
#[test]
fn run_commands_multi_root_gives_each_create_its_own_node_seed() {
    // Two root creates in ONE session get distinct content-addressed ids, because
    // they sit at positions 0 and 1 of the root frame — not two id-0 creates.
```

```rust
    assert_ne!(ids[0], ids[1], "identical creates in one tx must get distinct ids via their node seeds");
```

Run: `cargo test -p altcanton-execution --test conformance`
Expected: PASS, and it passed before this rename too. **Measured: the whole conformance suite
goes green with no edit at all**, because the two root creates still differ. This step is naming
hygiene, not a repair. Do it anyway — a test named for a counter that no longer exists misleads
the next reader.

- [ ] **Step 8: Correct the three places that describe the old inputs**

In `docs/contract-language.md`, the "Contract identity" section names the old inputs twice. Make
two substitutions rather than rewrapping the paragraph, so the diff stays on the words that
change.

First, on the fourth and fifth lines of that paragraph, replace:

```
purpose), the transaction's `seed`, the create's index
within the transaction, the code ref's `module` and `name` as two length-prefixed fields, the canonical
```

with:

```
purpose), the create's **node seed**, the code ref's `module` and `name` as two length-prefixed fields, the canonical
```

Second, on its last line, replace `(different `create_index`)` with `(different node seeds)`.

Then add one paragraph directly after that one:

```markdown

A node seed derives from its parent's seed and the node's position among that parent's consequences
(`derive_node_seed`), and the transaction's seed stands as the parent of every root action. A create's id
therefore depends on the whole path down to it, and on no transaction-wide counter. That is what lets a
participant holding one subtree re-derive every id inside it.
```

In `crates/altcanton-model/src/transaction.rs:61`, `preorder_nodes`'s doc comment says the
preorder `index` is "the basis for assigned `contract_id`s". That stops being true here: an id
now derives from its node's parent and its position among its siblings, both of which
`PreorderNode` already carries. Replace that sentence with:

```rust
    /// Actions in preorder (depth-first, children in `Vec` order) with full tree
    /// context (see [`PreorderNode`]). The `index` is the within-transaction action
    /// order (§4). A create's `contract_id` derives from its node seed, which comes
    /// from `parent` and `child_pos` rather than from this index (§6.4).
```

In `docs/theory/ledger-model-foundations.md:78`, replace the phrase "the transaction seed, the
create's index, its `code_ref`" with "the create's node seed — derived from its parent's seed
and its position among that parent's consequences, with the transaction seed at the root — its
`code_ref`". That file's Maintenance section asks for exactly this edit when
`derive_contract_id`'s inputs change.

- [ ] **Step 9: Lint, then run the two groups this task can move**

```sh
just lint
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
```

Expected: the eight example-contract lines clean, because each carries `-D warnings`.
Expected: **seven warnings from the workspace line, and no eighth.** Measured on 2026-08-29 with
this change applied, they sit at `altcanton-ledger/examples/demo.rs:5` and `:7`,
`altcanton-ledger/src/lib.rs:28`, `altcanton-view/src/pipeline.rs:50` and `:362`,
`altcanton-view/tests/e2e_multi_participant.rs:72`, and
`altcanton-execution/tests/conformance.rs:110`. **None is in a file this change touches.** The
justfile says seven stand on purpose and credits the README; the README says nothing about them,
so this list is the reading to compare against.
Expected: the workspace test group green, **`252 passed`**, up from 245. That is +4 from Task 1
and +3 from this task. **It is not 254**: the last two arrive with `seed_tree.rs` in Task 3, and
256 is the number Task 4 checks, after Task 3 step 4 adds the S7 sabotage's test.

- [ ] **Step 10: Commit**

```sh
git add crates/altcanton-model/src/ids.rs crates/altcanton-model/src/transaction.rs \
        crates/altcanton-execution/src/builder.rs \
        crates/altcanton-execution/tests/conformance.rs \
        docs/contract-language.md docs/theory/ledger-model-foundations.md
git commit -m "Derive a contract id from its node seed"
```

---

### Task 3: The interpreter walks the same tree

**Files:**
- Create: `crates/altcanton-execution/tests/seed_tree.rs`
- Modify: `crates/altcanton-execution/src/builder.rs`, its `mod tests` only (one added test)

**Interfaces:**
- Consumes: `derive_node_seed` and the five-argument `derive_contract_id` from Task 2, and
  `Transaction::preorder_nodes` (`crates/altcanton-model/src/transaction.rs:62`), which already
  carries each node's `parent` and `child_pos`.
- Produces: nothing. This task adds proof, not surface.

**Why a new file.** Both tests are about the seed tree rather than about nesting, and the second
one builds a four-root transaction that `tests/nesting.rs` has no other use for. The file mirrors
the layout of every other integration test in the crate.

**Why it is a separate task.** Task 2 proves `PartialTx` derives what it promises. This proves
the interpreter drives `PartialTx` the way `PartialTx` assumes, through real wasm and a real
choice body, and that an outsider holding only the transaction reaches the same ids.

- [ ] **Step 1: Write the file**

Create `crates/altcanton-execution/tests/seed_tree.rs` with exactly this content:

```rust
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::fieldmap::canonical_bytes;
use altcanton_model::transaction::Action;
use altcanton_model::{derive_contract_id, derive_node_seed, CodeRef, PartyId, Seed};
use altcanton_model::fm;
use std::rc::Rc;

fn counter(count: i64) -> altcanton_model::FieldMap { fm!{"owner" => "alice", "count" => count} }

/// The two contracts `IncrementOther` needs: the one it is exercised on, and the
/// one its body reaches.
fn reader() -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert("5#0", CodeRef::new("counter", "Counter"), counter(0), &["alice"], &[]);
    r.insert("6#0", CodeRef::new("counter", "Counter"), counter(40), &["alice"], &[]);
    r
}

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Rc::new(reader()))
}

/// Two exercises deep, then a create. Its id must re-derive from the transaction
/// seed by walking three positions, which is what a Layer 3 recipient will do with
/// nothing but the subtree it was sent.
///
/// The party sets and arguments are read off the produced action rather than
/// written out here. The test then depends on the seed derivation alone, and a
/// change to the counter guest's signatories cannot make it red.
#[test]
fn a_nested_creates_id_walks_the_seed_tree() {
    let tx = interp()
        .run_exercise_command(vec![PartyId("alice".into())], Seed::ZERO, "5#0", "IncrementOther", fm!{"other" => "6#0"}).unwrap();

    let outer = match &tx.roots[0] { Action::Exercise(e) => e, _ => panic!("expected outer exercise") };
    let inner = match &outer.consequences[0] { Action::Exercise(e) => e, _ => panic!("expected nested exercise") };
    let created = match &inner.consequences[0] { Action::Create(c) => c, _ => panic!("expected nested create") };

    let outer_seed = derive_node_seed(&Seed::ZERO, 0);
    let inner_seed = derive_node_seed(&outer_seed, 0);
    let create_seed = derive_node_seed(&inner_seed, 0);
    let expected = derive_contract_id(&create_seed, &created.code_ref,
        &canonical_bytes(&created.arguments), &created.signatories, &created.observers);
    assert_eq!(created.contract_id, expected);
}

/// The property §6.4 exists for: a party holding the finished transaction, and
/// nothing else, re-derives every contract id inside it. `preorder_nodes` already
/// carries what the walk needs — each node's parent and its position among its
/// siblings.
///
/// The transaction's shape is chosen, not incidental. It opens with a fetch, so a
/// create sits behind a sibling that is not a create. It carries four roots, so a
/// node sits at a position other than 0. Measured: without the fetch this test
/// missed a builder that counted only creates, and with one chain of roots it
/// missed a builder pinned to position 0.
///
/// The `creates` count is the second guard. Without it a transaction holding no
/// create would pass by reaching no assertion at all.
#[test]
fn every_id_re_derives_from_the_transaction_alone() {
    let tx = interp().run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[
        Command::Fetch { target: "6#0".into(), actors: vec![PartyId("alice".into())] },
        Command::Create { code_ref: CodeRef::new("counter", "Counter"), args: counter(0) },
        Command::Create { code_ref: CodeRef::new("counter", "Counter"), args: counter(7) },
        Command::Exercise { target: "5#0".into(), code_ref: None,
            choice: "IncrementOther".into(), arg: fm!{"other" => "6#0"} },
    ]).unwrap();

    let mut seeds: Vec<Seed> = Vec::new();
    let mut creates = 0;
    for n in tx.preorder_nodes() {
        // `preorder_nodes` yields nodes in index order, so `seeds[i]` is node `i`.
        assert_eq!(n.index, seeds.len(), "preorder_nodes is not in index order");
        let parent_seed = match n.parent { None => tx.seed, Some(i) => seeds[i] };
        seeds.push(derive_node_seed(&parent_seed, n.child_pos as u32));
        if let Action::Create(c) = n.action {
            creates += 1;
            let expected = derive_contract_id(&seeds[n.index], &c.code_ref,
                &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
            assert_eq!(c.contract_id, expected, "create at preorder index {}", n.index);
        }
    }
    assert_eq!(creates, 3, "two root creates and the one the exercise body makes");
}
```

**The second test states one assumption out loud.** `preorder_nodes` yields nodes in index order,
so a `Vec` indexed by push order is a table of seeds by preorder index. The first assertion says
so, and fails if `visit` ever stops pushing at the index it assigned.

- [ ] **Step 2: Test the guard the derivation depends on**

`record_exercise`'s `assert_eq!` is what makes the positional derivation safe, and Task 2 left it
with no test. Add this to `crates/altcanton-execution/src/builder.rs`'s `mod tests`, beside the
three tests Task 2 put there:

```rust
    /// The guard the positional derivation depends on. `push_frame` derives the
    /// child's seed from the position it reserves, before the body runs. If
    /// anything reaches the parent frame in between, the whole subtree already
    /// derived from a number the exercise no longer sits at.
    #[test]
    #[should_panic(expected = "the exercise lands at")]
    fn an_exercise_that_moves_after_its_body_ran_panics() {
        let mut b = PartialTx::new(vec![p("alice")], altcanton_model::Seed([3u8; 32]));
        b.push_frame();                       // root
        b.push_frame();                       // the exercise's body, reserving root position 0
        let consequences = b.pop_frame();
        // A create lands in the root frame while the exercise is still unrecorded,
        // so the exercise now falls at position 1 rather than the reserved 0.
        b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences);
    }
```

Run: `cargo test -p altcanton-execution --lib`
Expected: `test result: ok. 13 passed`, up from 12. **Measured.**

- [ ] **Step 3: Run the interpreter tests to verify they pass**

Run: `cargo test -p altcanton-execution --test seed_tree`
Expected: `test result: ok. 2 passed`. **Measured**: this file was applied to a worktree at
`d24f26f` on 2026-08-29 and run.

All three tests are written after the mechanism rather than before it, because they name the new
signature and could not compile earlier. Step 4 is what makes them worth having.

- [ ] **Step 4: Prove the tests can fail, seven ways**

**Added during final review, 2026-08-29: no test above composes depth with a non-zero
position.** Every nested create above sits at position 0 of its own frame. A `record_create` that
ignored position below the root would still pass all thirteen tests from steps 1 to 3. Add this
test to `mod tests`, after `an_exercise_that_moves_after_its_body_ran_panics`:

```rust
    /// Depth and position together. Every other test puts its nested create at
    /// position 0, so a builder that ignored position below the root passed the
    /// whole suite. Measured on 2026-08-29: with `record_create` pinned to 0 for
    /// any frame under the root, nothing went red.
    #[test]
    fn a_nested_creates_position_counts_inside_its_body_too() {
        let tx = altcanton_model::Seed([3u8; 32]);
        let mut b = PartialTx::new(vec![p("alice")], tx);
        b.push_frame();                       // root
        b.push_frame();                       // the exercise's body
        b.record_fetch(ContractId("other".into()), NonEmpty::one(p("alice")));
        let id = b.record_create(CodeRef::new("m", "T"), fm!{"n" => 1i64}, NonEmpty::one(p("alice")), vec![]);
        let consequences = b.pop_frame();
        b.record_exercise(ContractId("t".into()), "C".into(), NonEmpty::one(p("alice")),
            vec![], fm!{}, true, consequences);
        // The exercise sits at root position 0; the create sits at position 1 of
        // its body, behind the fetch.
        let exercise_seed = derive_node_seed(&tx, 0);
        let expected = derive_contract_id(&derive_node_seed(&exercise_seed, 1), &CodeRef::new("m", "T"),
            &canonical_bytes(&fm!{"n" => 1i64}), &[p("alice")], &[]);
        assert_eq!(id, expected);
    }
```

Run: `cargo test -p altcanton-execution --lib`
Expected: `test result: ok. 14 passed`, up from 13. **Measured.**

Run each sabotage, record which tests go red, then restore the file and re-run to green.

**Back the file up before you sabotage it.** These steps come before the commit, so the file
holds tests you have not committed yet. `git checkout -- <path>` restores the *committed* state
and discards them. Task 3's implementer hit exactly this on 2026-08-29: each restore of
`builder.rs` wiped the guard test it had just written. Use `cp <path> /tmp/keep` first and
restore with `cp /tmp/keep <path>`, or commit before sabotaging and let `git checkout` be safe.
 **Never append a command after the one you are measuring.** The command that
reads a row is:

```sh
cargo test -p altcanton-model -p altcanton-execution --no-fail-fast 2>&1 | grep -E '^test .* FAILED'
```

**Every row below is measured, not predicted.** They were first run on 2026-08-29 against a
worktree at `d24f26f` carrying Tasks 1 to 3. **Every one was re-measured on 2026-08-30**, against
the shipped code, after PR #65's review moved the guard's position onto the child frame. Rows S2,
S4 and S6 gained a test in between, and row S8 is new.

| Sabotage | The edit | Tests that go red |
|---|---|---|
| S1: the seed ignores its position | delete `h.update(position.to_be_bytes());` from `derive_node_seed` | 7: `node_seed_changes_with_position`, `node_seed_byte_format_is_pinned`, `derive_contract_id_byte_format_is_pinned`, `identical_creates_differ_by_node_seed`, `record_create_mints_content_addressed_id_and_is_referenceable`, `identical_creates_under_different_exercises_differ`, `run_commands_multi_root_gives_each_create_its_own_node_seed` |
| S2: a create derives from the transaction seed | in `record_create`, take `let tx_seed = self.seed;` before `self.top()` and pass `&tx_seed` | 5: `a_nested_creates_id_walks_the_seed_tree`, `a_nested_creates_position_counts_inside_its_body_too`, `a_nested_creates_seed_walks_through_its_exercise`, `every_id_re_derives_from_the_transaction_alone`, `identical_creates_under_different_exercises_differ` |
| S3: a child frame derives at position 0 | in `push_frame`, `derive_node_seed(&parent.seed, 0)` | 2: `identical_creates_under_different_exercises_differ`, `every_id_re_derives_from_the_transaction_alone` |
| S4: a position counts only the creates | in `record_create`, count `Action::Create` in `frame.actions` instead of taking its length | 3: `a_creates_position_counts_every_sibling`, `a_nested_creates_position_counts_inside_its_body_too`, `every_id_re_derives_from_the_transaction_alone` |
| S5: the seed ignores its parent | delete `h.update(parent.0);` from `derive_node_seed` | 4: `node_seed_changes_with_parent`, `node_seed_byte_format_is_pinned`, `derive_contract_id_byte_format_is_pinned`, `identical_creates_under_different_exercises_differ` |
| S6: the guard never checks | in `record_exercise`, replace the `assert_eq!` with `let _ = derived_at; let _ = position;` | 2: `an_exercise_that_moves_after_its_body_ran_panics`, `an_exercise_recorded_after_a_later_frame_opened_panics` |
| S7: a position is ignored below the root | in `record_create`, derive at 0 whenever the frame is not the root | 1: `a_nested_creates_position_counts_inside_its_body_too` |
| S8: the guard's position is held on the parent frame | restore `builder.rs` to its shape at `80a92a7`, and write `an_exercise_recorded_after_a_later_frame_opened_panics` against the old `pop_frame` | 1: `an_exercise_recorded_after_a_later_frame_opened_panics` |

**S8 is the row PR #65's review added.** The guard reserved the exercise's position on the parent
frame, and `push_frame` overwrote that reservation. A later frame's number could therefore stand
where the recorded exercise's own belonged, and the guard passed on it. Measured on 2026-08-30:
under the old shape `an_exercise_recorded_after_a_later_frame_opened_panics` does not panic, so
the test fails. The position now leaves on the popped frame instead.

**Every other row breaks one mechanism on its own.** S7 breaks the composition of two mechanisms
— depth and position — that every other test held at zero. Every nested create in the suite sits
at position 0 of its own frame. A builder can therefore ignore position below the root and still
pass every test above. Measured on 2026-08-29: only `a_nested_creates_position_counts_inside_its_body_too`
goes red under S7. The other three position-sensitive tests —
`a_creates_position_counts_every_sibling`, `a_nested_creates_seed_walks_through_its_exercise`, and
`identical_creates_under_different_exercises_differ` — stay green. None of them nests a create
behind a sibling at a non-root depth.

**S2 does not compile if you write it the obvious way.** `derive_node_seed(&self.seed, ...)`
while `frame` holds a mutable borrow is an E0502. Copy the seed out first, as the table says.

**Two kinds of test, and the table shows which is which.** S1 and S5 change the derivation
function; the two byte-format pins catch them, and the wiring tests mostly do not, because those
tests compute their expected value with the same function and both sides move together. S2, S3
and S4 change which seed goes where; the wiring tests catch them, and the pins do not. **Neither
kind covers the other**, which is why the plan carries both.

**One test no sabotage here kills: `node_seed_is_deterministic`.** SHA-256 over the same input
cannot differ. It is in the plan because `derive_is_deterministic` sits beside it in the same
file and states the same property for `derive_contract_id`. Keeping the pair symmetrical is the
whole reason, and it is not evidence of anything.

- [ ] **Step 5: Commit**

Stage the new file **by name**. `git status --short | grep -v '^??'` would drop it.

```sh
git add crates/altcanton-execution/tests/seed_tree.rs crates/altcanton-execution/src/builder.rs
git commit -m "Prove the interpreter walks the seed tree"
```

---

### Task 4: Evidence, the sabotage table, and the handover

**Files:**
- Modify: `CHANGELOG.md`
- Modify: `HANDOVER.md`

**Interfaces:**
- Consumes: the counts from Task 1 step 1 and the seven sabotage readings from Task 3 step 4.
- Produces: the pull request.

- [ ] **Step 1: Run all six groups, and sum them**

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
just test-contracts
```

Four groups need Docker. Run them one at a time: two Docker groups at once produce
`WaitContainer(StartupTimeout)`, which reads like a code fault and is not one.

Sum with `grep -oE '^test result: ok\. [0-9]+ passed'`.

**Every group below was run on 2026-08-29 against a worktree carrying Tasks 1 to 3.** All six
were green, and none reported a failure.

| Group | Before | After |
|---|---|---|
| workspace | 245 | 256 |
| `altcanton-participant` | not measured | 34 |
| `altcanton-store` | not measured | 18 |
| `altcanton-view` | not measured | 23 |
| `altcanton-ledger` | not measured | 6 |
| `just test-contracts` | not measured | 8 |
| **total** | | **345** |

**Only the workspace group moves.** It gains eleven tests: four in Task 1, three in Task 2, and
four in Task 3. The fourth in Task 3 is the S7 sabotage's own test, added during final review on
2026-08-29. Each part is measured; the sum is arithmetic. The other five hold no test this change adds. Their "before" column says *not
measured* rather than a number, because only their after-state was read; each one being green is
the claim, not that it held still.

**`just test-contracts` cannot move, and the reason is structural.** The example crates depend on
`altcanton-contract`, which must never depend on `altcanton-model`. This change touches
`altcanton-model` and `altcanton-execution`, so no guest recompiles and no fixture moves. §19
decision 4 rests on the same fact.

**The four Docker groups need no special handling.** Every crate in them depends on
`testcontainers` and starts a fresh container per test — `crates/altcanton-ledger/tests/common/mod.rs:5`
is the pattern, and it calls `bootstrap()` on an empty database. No test can meet an id written
under the old scheme.

**The demo can.** `just neo4j-layer3` starts two containers that outlive a run, and the justfile
records that `bootstrap()` never clears data. A database written before this change holds ids
under the old scheme. Run `just neo4j-layer3-stop` before the first demo run after this change.
The suite does not need it.

- [ ] **Step 2: Regenerate the sabotage table**

```sh
just sabotage
```

The recipe refuses to start when `crates/altcanton-contract/src/lib.rs` has uncommitted changes,
so commit or stash first. It prints the table's rows as markdown. **Replace the whole block
between the header row and the blank line after it, and never edit a cell.**

This work adds tests to `altcanton-execution`, which the recipe discovers, so a cell may move.
A cell that reads `did not build` or `failed without naming a test` is a reading to investigate,
not a number to paste.

- [ ] **Step 3: Write the changelog entry**

Under `## [Unreleased]`, in the `### Changed` block:

```markdown
- Contract ids now derive from a **node seed tree** rather than a transaction-wide create counter
  (`derive_node_seed` in `crates/altcanton-model/src/ids.rs`). A node's seed comes from its parent's
  seed and its position among that parent's consequences, and `derive_contract_id` takes that seed in
  place of the transaction seed and a `create_index`. A participant holding one subtree can now
  re-derive every contract id inside it, which sub-project 3d needs and the counter could not give.
  **Every derived contract id changes**, and the pinned byte-format test in `ids.rs` records the new one.
```

- [ ] **Step 4: Rewrite `HANDOVER.md` for this piece of work**

Keep the file's shape: what this file is, where things stand, what is next, and the sabotage
table. Replace the "Where things stand" and "What is next" sections. State:

- The seed tree is built and merged into this branch. §19 decision 2 is done.
- Ids move, and only one pinned literal in the tree recorded an id. Say where the demo does not.
- The seven sabotage readings from Task 3, grouped by the mechanism each one breaks. S1 and S5
  say the formula needs both its position and its parent. S2 says the builder must thread each
  node's own seed rather than the transaction's. S3 says a child frame must not derive at a fixed
  position. S4 says a position must count every sibling, not only creates. S7 says a position
  must be tracked below the root too. S6 says the reservation guard is checked. Name the tests
  each group turns red.
- The six-group total, with the commit it was measured at.
- What is next: 3d's three branches in §19 decision 3's order — conformance and the one-core
  entry point, then the mediator and the verdict, then views on the wire.
- Do not carry the design's fifteen review rounds forward. That belongs to the design's history.

Put nothing durable here. `CLAUDE.md` holds what stays true.

- [ ] **Step 5: Check the diff and the staged files**

```sh
git status --short
git diff --cached
```

`git status --short | grep -v '^??'` would drop an untracked file, so read the raw output and
stage every new file by name. Scan the staged diff for secrets before committing.

- [ ] **Step 6: Commit and open the pull request**

```sh
git add CHANGELOG.md HANDOVER.md
git commit -m "Record the seed tree's evidence"
```

The pull request body needs five things, and a reviewer with no context must follow it:

1. **What used to happen.** A contract id derived from the transaction seed and a counter that
   ran over the whole transaction. A participant holding a subset could not check an id.
2. **What happens now.** A node's seed derives from its parent's seed and its position. An id
   derives from that node seed. A subtree carries everything its own ids depend on.
3. **How it was verified.** The six-group counts, the commit they were measured at, and the
   seven sabotage readings, grouped by mechanism.
4. **What enables it.** §6.4 of the 3d design, shipped ahead of 3d by §19 decision 2, so id
   churn does not look like protocol churn.
5. **What it costs.** Every derived contract id changes. A Neo4j database written before this
   change holds ids under the old scheme, and nothing migrates them.

---

## Self-review

**Spec coverage.** §6.4 asks for four things. `derive_contract_id` loses `create_index` and
gains a node seed (Task 2 step 3). `PartialTx` loses `next_local` (Task 2 step 5). A node's seed
derives from its parent's seed and its position (Task 1). Existing ids change, and the pinned
assertion is updated rather than suppressed (Task 2 step 4).

§16's "Seeds and ids" paragraph names four tests. Two belong here: a contract id re-derived
inside a view matches the submitter's, and a create moved to a different position derives a
different id. `a_creates_position_counts_every_sibling` and
`identical_creates_under_different_exercises_differ` cover the second. `seed_tree.rs`'s
`every_id_re_derives_from_the_transaction_alone` covers the first as far as this branch can — it
re-derives every id from the transaction alone, which is the same walk a view recipient will run
over a subtree. **The other two tests need §9's check 2 and a received subtree**, so they belong
to 3d's third branch. This plan does not claim them.

**What this plan deliberately leaves out.** No action stores its node seed, per the pilot's
decision of 2026-08-29. §6.3's first item and §7.2's `CoreAction.node_seed` put seeds on the
wire, and that is the third branch's work. The derivation this plan builds is what that branch
will call. The builder surface is not yet sufficient: no method sets a frame's seed to a received
subtree's own top-level seed directly. It needs a seeded constructor or a `push_frame_with_seed`,
a small additive change that nothing here forecloses.

**One correction to the design, found by measurement.** §6.4 says "the demo's recorded hashes
move with them". The demo records no hash. One literal in the tree records an id, at
`ids.rs:198`. Task 2 updates it, and the pull request body says the demo needed no edit.

**What §6.4 does not say, and this plan decides.** The design states the rule — a node's seed
comes from its parent's seed and its position — and never gives the function. The pilot chose
`SHA-256(DS ‖ parent ‖ position)` on 2026-08-29 over a keyed construction and over hashing the
whole path at once. The keyed form needs a reason found in Canton's code, which §2 requires and
nobody has read. The whole-path form would stop a recipient holding only a parent seed from
deriving a child, which is what §9's check 2 needs. **Record the choice and the two refusals in
the pull request body**, because the design will be read next by someone looking for the formula
in it.

**Three silences, each disposed of.**

1. **`node_seed_is_deterministic` is killed by no sabotage.** Accepted, and Task 3 step 3 says
   why: it mirrors `derive_is_deterministic` beside it. It is symmetry, not evidence.
2. **The topmost seed of a received subtree cannot be checked**, which §9 concedes and §16 asks
   for a test about. Nothing in this branch receives a subtree, so the gap is real and not
   reachable here. It belongs to 3d's third branch, and this plan does not claim it.
3. **A Neo4j database written before this change keeps ids under the old scheme, and nothing
   migrates them.** Accepted: no durable data exists outside a demo run. Task 4 step 1 says how
   to clear the demo's two containers, and the pull request body states the cost.
