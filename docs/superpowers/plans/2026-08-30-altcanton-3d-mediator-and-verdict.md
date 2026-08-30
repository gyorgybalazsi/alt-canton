# 3d Branch Two — the view hash, the spine, §9's checks 4–8, and the mediator

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build §6.6's field-wise view hash, its inclusion spine, §9's checks 4 through 8, and the
mediator's aggregation, all as library code that no process calls yet.

**Architecture:** `altcanton-model` gains the canonical byte writer that `ids.rs` and `fieldmap.rs`
already use privately, so one convention serves the view hash too. `altcanton-validation` gains the
four field hashes, the view hash, the spine, and the five remaining recipient checks.
`altcanton-sync` gains the mediator. Every task adds library code, and nothing in a binary calls
any of it. Branch three puts it on the wire.

**Tech Stack:** Rust 1.97.1 pinned, `sha2` for hashing, `tracing` for events, no new third-party
dependency.

**Spec:** `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`

## Global Constraints

- **The toolchain is pinned at `1.97.1`**, in `rust-toolchain.toml`. Do not bump it.
- **`cargo fmt --all --check` is not a gate.** Never reformat an existing line. Write a new line in
  the style of the file it joins.
- **No CI exists.** Every quality claim rests on a local run whose output the implementer pastes.
- **Run the suite in six groups, never one command.** The six commands are in `CLAUDE.md`.
- **Sum the counts with a whole-line pattern**: `grep -oE '^test result: ok\. [0-9]+ passed'`.
- **A test that spawns a child test binary inflates that sum.** No task here spawns one.
- **The rule is reimplement, never port.** Every derivation from Canton names the Canton file, the
  symbol, and the date its source was read. §2 of the design carries the policy.
- **`altcanton-contract` must never depend on `altcanton-model`.** No task here touches that crate.
- **A conceded gap needs a disposition** — a fix, a test proving it acceptable, or a named accept.
- **Prove every assertion can fail before you trust it.** Each sabotage must redden its own test and
  not a neighbouring one.
- **Stage new files by name.** `git status --short | grep -v '^??'` drops untracked files.

---

## What this plan found in the design, before writing a line of code

Three things in the design do not close. The pilot settled the first two on 2026-08-30. The third
this plan settles from §6.5, and it corrects a sentence in §9.

**Finding 1 — the submitters never reach a recipient.** §9's check 5 asks whether a root action's
required authorizers are submitters. Check 6 asks whether a party is a submitter or confirms an
ancestor. §6.3 lists eight things a view holds and the submitters are not among them. §7.2's
`FullView` and `ViewEnvelope` carry no field for them. `check_root_authorization`
(`crates/altcanton-validation/src/partial.rs:14`) reads `tx.submitters`, so neither check can run
at a recipient.

**The pilot's decision, 2026-08-30: the envelope carries the submitters, and the root hash covers
them.** A recipient recomputes the root hash from the submitters it received. So a submitter cannot
tell two recipients different submitter lists, which is the attack §6.6 closes for the informee set.

**Finding 2 — the root hash has no formula.** §6.6 gives `view_hash` in full and then calls the root
hash the transaction's global identity without defining it. `decompose` returns one view per root
action, so a transaction has several root views.

**The pilot's decision, 2026-08-30: a flat list with its own domain separator.**

```
root_hash = H(DS_root ‖ H(submitters) ‖ n ‖ root_view_hash_1 ‖ … ‖ root_view_hash_n)
```

The spine's last step checks that the recipient's outermost recomputed hash is in that list. A
recipient learns how many roots the transaction has. §6.5 already pays that class of cost for
subview counts.

**Finding 3 — §9's claim about the spine and grounding is false, and §6.5 says why.** §9 states
that check 6's cross-view half is "a walk over the steps a recipient already holds". A step carries
`informee_hash`, which is opaque. Nothing reads an ancestor's confirming parties out of a hash. §6.5
says the same thing from the other side: a recipient "learns nothing about their content, their
informees or their parties, all of which reach it as opaque hashes".

**The disposition: check 6 grounds against ancestor views the recipient holds in full, and reads no
spine step at all.** §6.5 delivers a maximal view with every subview below it, so a view that is not
a top has its whole ancestor chain held. The chain is therefore structural, and check 1 is what makes
it trustworthy: the spine proves where the top view sits, and every view below it is bound by the
Merkle hashes above it. **A sibling branch is never a grounding candidate**, because the walk carries
the chain rather than searching every view the recipient holds. §16 describes the same rejection and
attributes it to the spine; the outcome is identical and the mechanism is simpler, and Task 1 corrects
the attribution.

**What that concedes, and why the concession is bounded.** A required authorizer `q` of a top view's
topmost action, who is neither a submitter nor grounded inside that core, cannot be judged: the
ancestor view sits outside this participant. §18.6's identity bounds it. If this participant hosts
`q`, then `q ∈ C(view(e))` for the grounding ancestor `e`, so §6.5 delivers `view(e)` here, so the
view under check is not a top view at all. The concession therefore reaches only parties this
participant does not host, on views it holds by divulgence.

**Task 6 pins both halves of that with tests**, and Task 1 corrects §9's sentence. **This is an
accept, and the pilot should read it as one.** The alternative is to reveal every ancestor's
confirming parties in the clear on every spine step, which contradicts §6.5.

---

## Four decisions this plan makes, each reversible

1. **The canonical byte writer goes in `altcanton-model`, and the hashes go in
   `altcanton-validation`.** `View` and `CoreAction` are `altcanton-validation`'s types, so
   `altcanton-model` cannot hash them. The convention `ids.rs` set must not be written twice, so the
   primitives that carry it move to a module both crates read.
2. **§7.2's reason codes become one enum in `altcanton-validation`.** Both the recipient checks and
   the mediator key on it, and `altcanton-sync` depends on that crate for the hash anyway.
3. **`Topology` goes in `altcanton-model`, as §5's rule 2 requires a shared crate.** It holds no
   I/O, which is what that crate's charter asks. `hosts(party, seq)` takes the sequence from the
   first line, per §5's rule 1, and ignores it.
4. **Branch two computes §6.5's addressing and does not deliver it.** `envelope_for` selects the
   maximal views whose informees meet a party set, and builds a spine for each. Check 1 needs a
   real envelope to verify, and a test needs a correct one to perturb. Putting bytes on the wire
   stays in branch three.

---

## File structure

| File | Responsibility | Task |
|---|---|---|
| `crates/altcanton-model/src/canon.rs` | The length-prefixed canonical byte writer, shared by every hash in the project. | 2 |
| `crates/altcanton-model/src/topology.rs` | `hosts(party, seq)`, the party-to-participant map. | 8 |
| `crates/altcanton-validation/src/hash.rs` | The four field hashes, the view hash, the root hash. | 3 |
| `crates/altcanton-validation/src/spine.rs` | `AncestorStep`, the envelope, and §9's check 1. | 4 |
| `crates/altcanton-validation/src/reason.rs` | §7.2's closed reason-code set. | 5 |
| `crates/altcanton-validation/src/checks.rs` | §9's checks 4, 5 and 7, and the layered store they read. | 5 |
| `crates/altcanton-validation/src/grounding.rs` | §9's check 6. | 6 |
| `crates/altcanton-validation/src/locks.rs` | The in-flight lock registry, and §9's check 8. | 7 |
| `crates/altcanton-sync/src/mediator.rs` | The informee tree, its shape and answerability checks, the aggregation, the deadlines, the verdict. | 8, 9 |

**Modified:** `crates/altcanton-model/src/lib.rs`, `crates/altcanton-validation/src/lib.rs`,
`crates/altcanton-validation/Cargo.toml`, `crates/altcanton-sync/src/lib.rs`,
`crates/altcanton-sync/Cargo.toml`, `CLAUDE.md`, `HANDOVER.md`, and the design document.

---

## Corrections after execution

**This plan was written before the code and shipped with it.** Where execution proved a
prescription wrong, the original text stays visible and carries an inline
`CORRECTED AFTER EXECUTION` marker pointing here, so the reasoning stays readable and the next
reader is not sent somewhere the code does not go. Read a marked block as history.

**Correction 1 — Task 2's sabotage predictions were wrong in three of four rows, and two of its
tests could not fail.** `a_code_refs_module_and_name_do_not_run_together`'s pair, `("a", "b#c")`
against `("a#b", "c")`, differs under naive concatenation because the `#` itself moves, so the
test passed even with `put_bytes`'s length prefix deleted — it was proving the domain separator
between module and name, not the length prefix Task 2 built the module to establish. Per-name
framing already makes a single party list self-delimiting once each name is length-prefixed, so
`put_parties`' own count prefix was invisible to a single-list fixture, and sabotage 3 reddened
nothing at all. `put_bool` had no test at all. Four rulings fixed it: the code-ref test gained a
colliding pair, `("ab", "c")` against `("a", "bc")`, ahead of the pair the doc comment names, as
the one that actually reddens when the length prefix goes; a new
`two_party_lists_in_sequence_do_not_bleed_into_each_other` test puts two lists in one buffer, which
is where a missing count prefix is observable; `a_field_map_is_length_prefixed_as_one_field` is
deleted as unfalsifiable — `canonical_bytes` already self-delimits a field map, so no sabotage
inside `put_field_map` can redden it; and `a_bool_is_one_byte_and_true_differs_from_false` covers
`put_bool`. The plan's Step 2 also predicts `error[E0433]` when the module is undeclared. That does
not occur: an orphan module under `#[cfg(test)]` is never compiled by `cargo test --lib
canon::tests` in the first place, so the filter matches zero tests instead of failing to resolve
one.

**Correction 2 — Task 3's root-order test borrowed another test's discriminator, twice.** As
written it separated its two root views by `threshold`, which `informee_hash` owns, not by
anything `root_hash_from_parts` reads — the sabotage that deletes the count prefix in
`root_hash_from_parts` would have left this test green regardless. The first fix moved the
discriminator to `node_seed`, which `core_hash` owns — the same defect one field over, since
`core_hash` is still not what `root_hash_from_parts` hashes. `the_root_hash_covers_the_order_of_the_root_views`
now takes two literal `Hash` values directly, because `root_hash` takes `&[Hash]` and no field of
a `View` is relevant to distinguishing two root hashes. `root_hash_from_parts`'s own count prefix
(sabotage 6 in the corrected numbering) carries a named accept instead of a fixture: each entry is
a fixed-width, length-prefixed 32-byte hash, so the list already self-delimits, and no black-box
fixture can show the count prefix necessary. The doc comment on `root_hash_from_parts` says so.

**Correction 3 — Task 4 shipped no fixture with a spine longer than one step**, so the direction of
`check_inclusion`'s outward walk (`top.spine.iter().enumerate().rev()`) was argued by code
inspection alone: `root_view()`'s two subviews sit at depth one, so every spine in Task 4's own
tests has exactly one step, and reversing a list of length one leaves it unchanged. A
`deep_root_view()` fixture, two steps deep, and a fifth sabotage removing `.rev()` now cover it,
with `a_view_two_levels_below_the_root_verifies_through_a_two_step_spine` as the positive case. The
plan's own prediction about tampering the *inner* step of that two-step spine was wrong, and the
implementer measured rather than trusted it: it yields `NotInParent { top: 0, step: 0 }`, not
`RootViewNotListed`, because the tampered middle step recomputes to a value the *outer* step's
subview hashes do not contain — one level out, not against `env.root_view_hashes` at all. Tampering
the *outer* step of the same fixture does land on `RootViewNotListed`, so the pair is what
discriminates a correct outward walk from a reversed one; a one-step spine cannot make that
distinction, which is why the depth-2 fixture was owed.

**Correction 4 — Task 5's `index_of` was dropped from the plan before Task 5 executed**, by a
preflight ruling (commit `786f33e`, "Drop an unused helper from Task 5, per preflight Ruling 1"):
nothing called it, and `grounding.rs` and the mediator's tests build their own `ContractIndex`
directly. That removal predates this branch's execution and needed no further correction.

**Correction 5 — Task 5's check 7 shipped a sabotage that reddened zero tests.** The plan's
`one_exercise_view` fixture makes alice and bob both confirming and declares no plain informee, so
its threshold guard (`v.threshold != confirmers`) reads the same computed confirmer count every
perturbation touches. Both of the plan's designated tests set `threshold = 1` against a computed
confirmer count of 2, so both tripped the threshold guard first and never reached the `declared !=
computed` comparison that §9 calls the actual point of check 7 — the exact failure mode this
project's `CLAUDE.md` names: a test per outcome passing while an entire path writes nothing. Adding
`carol` as a choice observer — an informee who does not confirm — let the fixtures perturb the
*declared* set (dropping carol, or promoting her role) while leaving the *confirmer* count and the
threshold both alone, so the comparison the sabotage targets is the one that actually reddens.
Three of `check_view_informees`'s `return Err`/`map_err` branches also had no test at all: the
`action_roles` propagation, the empty-core case, and the duplicate-party-in-`v.informees` case.
All three now do:
`a_store_error_while_recomputing_roles_is_rejected_by_check_seven`,
`a_view_with_an_empty_core_is_rejected_by_check_seven`, and
`a_declared_informee_list_naming_one_party_twice_is_rejected_by_check_seven`.

**Correction 6 — Task 6's sixth sabotage does not fit `required_authorizers`' signature.** The
function takes only the bare `Action`, with no view or ancestor chain in scope, so "return
`action_confirmers`'s answer instead" cannot be expressed inside it; the sabotage was applied at
`check_view`'s call site instead, substituting the confirming-party computation for the plain
authorizer computation at the one place both are in scope. Sabotage 3 (dropping the submitter-set
`continue` arm) reddens four tests rather than one, because the submitter arm is checked first of
the four `continue` arms and a root-level action — every fixture in this file has one — never
reaches a later arm to redden instead. Two branches of the walk had no test at first: the
`Action::Exercise` arm's default case in `scope_increment`, and the `default` arm of
`required_authorizers` itself. `check_view`'s anchor guard (`v.core.get(anchor.core_index)`) is
unreachable, because `v.subtree()` on the line above it already rejects any parent anchor with
`core_index >= v.core.len()`. It stays as a `ViewRejection` rather than becoming an `.expect()`,
with a comment saying why: this function reads attacker-influenced data, and it becomes live the
day a caller reaches the loop without reassembling the view first — an `.expect()` would then be a
live panic reachable from the network.

**Correction 7 — Task 7's `mod tests` cannot use `altcanton_testkit::FakeStore`.** `altcanton-testkit`
is a dev-dependency of `altcanton-validation` that itself depends on `altcanton-validation`, so
pulling it into `locks.rs`'s own `--lib` unit tests makes cargo build two distinct copies of
`altcanton-validation` — the one under test and the one `altcanton-testkit` links against — and a
`FakeStore: LedgerStore` impl compiled against the second copy does not satisfy the first copy's
`LedgerStore` trait. An integration test under `tests/`, a separate compilation unit, escapes the
cycle; `consistency.rs`'s own `mod tests` already sets the precedent of a local fake for the same
reason, and `locks.rs`'s `mod tests` now writes a second one rather than reaching for the shared
kit. The plan's `collect_consumed` also carried a `collapsible_if`: the nested `if let
CoreKind::Exercise(ex) = &a.kind { if ex.consuming { ... } }` collapses to one `if let ... &&`
let-chain, which is what ships.

**Correction 8 — Task 8 shipped two fixtures blocked by an earlier guard than the one they name.**
`a_parent_that_does_not_commit_to_its_child_is_rejected` sets a view's `subview_hashes` directly,
without rebuilding that view's own `view_hash` from the amended fields. An internally inconsistent
view trips check 1's per-view recomputation first, so check 2's subview-membership guard — the one
the test's name claims to cover — is never reached. `a_declared_root_that_a_parent_claims_is_rejected`
has the matching defect one level up: pushing a claimed hash into `root_view_hashes` without
recomputing `root_hash` trips check 3b's root-hash comparison first and masks check 3a's
set-equality guard. Both fixtures now rebuild what they must — the first recomputes `view_hash`
via `view_hash_from_parts`, the second recomputes `root_hash` via `root_hash_from_parts` — and both
assert on `err.detail` rather than only `err.code`, because the two guards each pair with a
sibling that shares its reason code (`MalformedTree`) and only the message tells them apart.

**Correction 9 — the plan's `Aggregator` had a real bug, and the plan's own test caught it.** The
plan's `awaited: BTreeMap<Hash, BTreeSet<PartyId>>`, initialized to each view's full confirming set
and shrunk as responses are counted, served two jobs at once: deciding which parties a sender may
legitimately answer for, and tracking which parties have not yet answered. Once a party was counted
and removed from `awaited`, a second, duplicate response from that same party read the empty
remainder and answered `NotHosted` rather than `Duplicate` — the wrong `Ignored` variant, naming
the wrong cause. A static `confirming: BTreeMap<Hash, BTreeSet<PartyId>>`, populated once at
`start` and never mutated, now carries the permission check, and `awaited` is left to track
completion alone.

**Correction 10 — Task 9's third sabotage reddened nothing.** Dropping the `self.verdict.is_some()`
guard at the top of `on_response` was supposed to redden `a_settled_verdict_does_not_change`, but
that test's second response is an *approve*, and the reject path that settled the first verdict
returns before clearing its own view's entry out of `awaited` — so no later approve can ever make
every view's awaited set empty, and `settle` is never called a second time regardless of the guard.
The guard is observable only on a **second rejection**: `a_second_rejection_does_not_overwrite_the_first`
sends a second, differently-reasoned rejection and asserts the first response's reason and
`counted` list survive it. Separately, `on_clock`'s own `verdict.is_none()` guard had no test at
all, because the plan's existing deadline-after-approve test drives `on_sequence`'s copy of the
same guard; `a_clock_deadline_after_an_approve_does_not_overwrite_the_verdict` is `on_clock`'s twin
of it.

**Correction 11 — the clippy gate this plan gives for `altcanton-sync`, in Tasks 8 and 9, cannot
pass as written.** `cargo clippy -p altcanton-sync --all-targets -- -D warnings` builds that
crate's tests, which dev-depend on `altcanton-participant`, which depends on `altcanton-ledger` and
`altcanton-view` — and those two crates carry the seven clippy warning locations `main` already
had at `aa76373`, none of them this branch's to fix. Measured: exit 101, both pre-existing warnings
surfacing as errors under `-D warnings`, from inside `altcanton-view`'s own compile. The gate that
actually holds is `cargo clippy -p altcanton-sync -- -D warnings` (without `--all-targets`, so the
tests and their dependency on `altcanton-participant` never build) plus the workspace-wide location
count that Task 10 already runs. `CLAUDE.md` now states the corrected gate as a durable fact, so
the next branch's plan does not copy the failing command forward.

---

## Task 1: Correct the design — the submitters, the root hash, and the spine's role

**Files:**
- Modify: `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`

**Interfaces:**
- Consumes: nothing.
- Produces: the text Tasks 3, 4 and 6 implement. Every later task quotes this document, so it goes
  first and it is reviewed on its own.

**This task has no test, and it is still its own task.** A reviewer can reject a design change while
approving the code beside it, and the three findings above all change what later tasks build.

- [ ] **Step 1: Add the submitters to §6.3's list**

In §6.3, after item 8, add a ninth item and a paragraph:

```markdown
9. **The transaction's submitters**, carried once on the envelope rather than once per view.
   §9's checks 5 and 6 both ask whether a party is a submitter, and no other field answers them.

**The submitters travel on the envelope and the root hash covers them**, per §6.6. A per-view copy
would repeat one transaction-wide list once per view, and it would hand the mediator a field it has
no use for. The root hash binds them, so a submitter cannot tell two recipients different submitter
lists. That is the attack §6.6 closes for the informee set, closed the same way.
```

- [ ] **Step 2: Give §6.6 the root hash formula**

In §6.6, replace the paragraph beginning "**The root hash is the transaction's global identity.**"
with:

```markdown
**The root hash is the transaction's global identity, and it is a flat list over the root views.**
3b §5 deferred that question here and this answers it. §11 puts the root hash on the `Transaction`
node in the store.

    root_hash = H(DS_root ‖ H(submitters) ‖ n ‖ root_view_hash_1 ‖ … ‖ root_view_hash_n)

`n` is the number of root views, which is the number of root actions, because §6.1 gives one view
per root action. The order is the roots' own order in the transaction.

**The root hash covers the submitters**, which is how §9's checks 5 and 6 get a submitter list they
can trust. A recipient recomputes this hash from the submitters and the root view hashes its
envelope carries, so a lie about either shows up as a root hash that does not match.

**It costs one further piece of structural metadata.** A recipient learns how many root actions the
transaction has. §6.5 already pays that class of cost for subview counts, and for the same reason: an
inclusion proof names the siblings it hashes beside.

**A binary tree over the root hashes was refused.** It hides the sibling hashes and hides nothing
else, because the path length publishes the count. No transaction in this project has enough roots
for the proof size to matter.
```

- [ ] **Step 3: Correct §9's claim about the spine and grounding**

In §9, replace the paragraph beginning "**Both halves of the ancestor relation are now on the
wire.**" with:

```markdown
**The intra-core half is on the wire, and the cross-view half is not.** §6.3's eighth item carries
each core action's parent anchor, so the intra-core half is a lookup inside the core the recipient is
checking. The cross-view half is different in kind. A spine step carries `informee_hash` and never
the informees, because §6.5 says a recipient learns nothing about an ancestor's parties. So a
recipient grounds a party against an ancestor view it **holds in full**, and §6.5 is what puts one
there: a maximal view arrives with every subview below it, so a view that is not a top has its whole
ancestor chain held. Check 1 is what makes that chain trustworthy, because the spine binds the top
view to the root hash and the Merkle hashes bind everything below it.

**A view that is not an ancestor cannot ground a party**, and it is not reachable either. The check
carries the ancestor chain rather than searching every view the recipient holds, so a sibling branch
never becomes a candidate.

**That concedes one case, and §18.6 bounds it.** A required authorizer of a top view's topmost
action, who is neither a submitter nor grounded inside that core, sits above everything this
participant holds. §18.6's identity says a party confirming an exercise is an informee of that
exercise's view. So if this participant hosts that party, §6.5 has already delivered the ancestor
view here, and the view under check is not a top view at all. The concession therefore reaches only
parties this participant does not host, on views it holds by divulgence. Such a party casts no vote
here, and the participant that does host it runs the check with the ancestor in hand.
```

- [ ] **Step 4: Add the submitters to §7.2's messages**

In §7.2, replace the `ViewEnvelope` line and add a comment:

```proto
// What a recipient participant receives. One TopView per maximal view, each with
// its own spine, because two maximal views have different ancestor chains.
// submitters and root_view_hashes are the whole preimage of root_hash beside
// H(submitters), so a recipient recomputes it. §6.6.
message ViewEnvelope { bytes root_hash = 1; repeated string submitters = 2;
                       repeated bytes root_view_hashes = 3; repeated TopView tops = 4; }
```

And give `InformeeTree` the same two fields, so the mediator recomputes the root hash too:

```proto
message InformeeTree { bytes root_hash = 1; bytes submitters_hash = 2;
                       repeated bytes root_view_hashes = 3; repeated InformeeView views = 4; }
```

**The mediator receives `submitters_hash` and not the submitters.** It checks the root hash and it
never reads a submitter name, so §4's fourth rule stands unchanged.

- [ ] **Step 5: Read the four edits back against §16 and §18**

Check that §16's grounding tests still describe what Task 6 will build, and that §18.6's identity is
the one Step 3 cites. Fix any sentence the edits made stale. Do not add a test row to §16; Task 6
adds the one new row it needs.

- [ ] **Step 6: Commit**

```bash
git add docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md
git commit -m "Give a recipient the submitters, and define the root hash"
```

---

## Task 2: Canonical bytes, in `altcanton-model`

**Files:**
- Create: `crates/altcanton-model/src/canon.rs`
- Modify: `crates/altcanton-model/src/lib.rs`

**Interfaces:**
- Consumes: `FieldMap`, `canonical_bytes` (`fieldmap.rs:44`), `PartyId`, `CodeRef`, `Seed`.
- Produces:
  - `pub fn put_u32(out: &mut Vec<u8>, n: u32)`
  - `pub fn put_bytes(out: &mut Vec<u8>, b: &[u8])`
  - `pub fn put_str(out: &mut Vec<u8>, s: &str)`
  - `pub fn put_bool(out: &mut Vec<u8>, b: bool)`
  - `pub fn put_seed(out: &mut Vec<u8>, s: &Seed)`
  - `pub fn put_code_ref(out: &mut Vec<u8>, c: &CodeRef)`
  - `pub fn put_parties(out: &mut Vec<u8>, parties: &[PartyId])`
  - `pub fn put_field_map(out: &mut Vec<u8>, fm: &FieldMap)`

**Why this module exists.** §6.6 says `canonical` is not defined for an action and the plan must
define it. It also says the definition follows `ids.rs`: length-prefixed fields concatenated in a
fixed order, with `canonical_bytes` for any field map inside. `fieldmap.rs:54` already holds
`put_u32` and `put_bytes` privately, and `ids.rs:92` holds a `put_lp` that writes into a hasher
instead of a `Vec`. This module is the one public copy. **Two implementations that disagree here
compute different view hashes, and every participant then rejects every view.**

- [ ] **Step 1: Write the failing tests**

Create `crates/altcanton-model/src/canon.rs`:

```rust
//! The canonical byte convention, shared by every hash in this project.
//!
//! §6.6 of the 3d design fixes it: length-prefixed fields concatenated in a
//! fixed order, with `canonical_bytes` for any field map inside. `ids.rs` set
//! the convention and `fieldmap.rs` held the first copy of the primitives.
//! This module is the one public copy, because two implementations that
//! disagree compute different view hashes and every participant then rejects
//! every view.
//!
//! Every function appends. A caller builds one `Vec<u8>` per field it hashes.

use crate::fieldmap::{canonical_bytes, FieldMap};
use crate::{CodeRef, PartyId, Seed};

pub fn put_u32(out: &mut Vec<u8>, n: u32) { out.extend_from_slice(&n.to_be_bytes()); }

/// Length-prefixed, so the boundary between two adjacent fields is committed to.
pub fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    put_u32(out, b.len() as u32);
    out.extend_from_slice(b);
}

pub fn put_str(out: &mut Vec<u8>, s: &str) { put_bytes(out, s.as_bytes()); }

pub fn put_bool(out: &mut Vec<u8>, b: bool) { out.push(b as u8); }

/// Fixed width, so no length prefix. A seed is always 32 bytes.
pub fn put_seed(out: &mut Vec<u8>, s: &Seed) { out.extend_from_slice(&s.0); }

/// Module then name, each length-prefixed, so the split is committed to: the
/// pair `("a", "b#c")` and the pair `("a#b", "c")` canonicalise differently.
/// `derive_contract_id` commits to the same split for the same reason.
pub fn put_code_ref(out: &mut Vec<u8>, c: &CodeRef) {
    put_str(out, &c.module);
    put_str(out, &c.name);
}

/// Sorted, because a party list is a set. `derive_contract_id` sorts for the
/// same reason, at `ids.rs:96`.
pub fn put_parties(out: &mut Vec<u8>, parties: &[PartyId]) {
    let mut names: Vec<&str> = parties.iter().map(|p| p.0.as_str()).collect();
    names.sort_unstable();
    put_u32(out, names.len() as u32);
    for n in names { put_str(out, n); }
}

pub fn put_field_map(out: &mut Vec<u8>, fm: &FieldMap) { put_bytes(out, &canonical_bytes(fm)); }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fm;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    /// The property every other hash in this project rests on: two different
    /// splits of the same characters produce different bytes.
    #[test]
    fn a_length_prefix_commits_to_where_two_fields_divide() {
        let mut a = Vec::new();
        put_str(&mut a, "ab");
        put_str(&mut a, "c");
        let mut b = Vec::new();
        put_str(&mut b, "a");
        put_str(&mut b, "bc");
        assert_ne!(a, b);
    }

    #[test]
    fn a_party_list_canonicalises_regardless_of_its_order() {
        let mut a = Vec::new();
        put_parties(&mut a, &[p("alice"), p("bob")]);
        let mut b = Vec::new();
        put_parties(&mut b, &[p("bob"), p("alice")]);
        assert_eq!(a, b);
    }

    #[test]
    fn a_different_party_set_canonicalises_differently() {
        let mut a = Vec::new();
        put_parties(&mut a, &[p("alice")]);
        let mut b = Vec::new();
        put_parties(&mut b, &[p("alice"), p("bob")]);
        assert_ne!(a, b);
    }

    /// A code ref's two halves are committed to separately, which is the
    /// property `derive_contract_id` documents at `ids.rs:52`.
    // CORRECTED AFTER EXECUTION — see Correction 1. This pair alone does not
    // redden when `put_bytes`' length prefix is deleted: "a"+"b#c" and
    // "a#b"+"c" already differ under naive concatenation, because the '#'
    // itself moves. The shipped test puts `("ab","c")` against `("a","bc")`
    // first, which collides under naive concatenation, and keeps this pair
    // second for the reason named in the doc comment.
    #[test]
    fn a_code_refs_module_and_name_do_not_run_together() {
        let mut a = Vec::new();
        put_code_ref(&mut a, &CodeRef::new("a", "b#c"));
        let mut b = Vec::new();
        put_code_ref(&mut b, &CodeRef::new("a#b", "c"));
        assert_ne!(a, b);
    }

    #[test]
    fn a_field_map_canonicalises_through_canonical_bytes() {
        let fm = fm!{"n" => 1i64};
        let mut out = Vec::new();
        put_field_map(&mut out, &fm);
        let mut expected = Vec::new();
        put_bytes(&mut expected, &canonical_bytes(&fm));
        assert_eq!(out, expected);
    }

    // CORRECTED AFTER EXECUTION — see Correction 1. This test is deleted, not
    // shipped. `canonical_bytes` already self-delimits a field map, so no
    // sabotage inside `put_field_map` can turn it red; it never fails on its
    // own account, which is what "unfalsifiable" means here.
    /// A field map is length-prefixed as a whole, so a map cannot borrow bytes
    /// from the field written after it.
    #[test]
    fn a_field_map_is_length_prefixed_as_one_field() {
        let mut a = Vec::new();
        put_field_map(&mut a, &fm!{"n" => 1i64});
        put_str(&mut a, "x");
        let mut b = Vec::new();
        put_field_map(&mut b, &fm!{"n" => 1i64, "x" => 2i64});
        assert_ne!(a, b);
    }

    // CORRECTED AFTER EXECUTION — see Correction 1. `put_bool` has no test
    // above this line. The shipped module adds
    // `a_bool_is_one_byte_and_true_differs_from_false`, and a
    // `two_party_lists_in_sequence_do_not_bleed_into_each_other` test besides,
    // for `put_parties`' own count prefix — see the next marker.
    #[test]
    fn a_seed_is_written_whole_and_at_fixed_width() {
        let mut out = Vec::new();
        put_seed(&mut out, &Seed([7u8; 32]));
        assert_eq!(out, vec![7u8; 32]);
    }
}
```

- [ ] **Step 2: Run the tests and watch them fail to compile**

Run: `cargo test -p altcanton-model --lib canon::tests`
Expected: FAIL, `error[E0433]: failed to resolve: use of undeclared crate or module canon`, because
`lib.rs` does not declare the module yet.
CORRECTED AFTER EXECUTION — see Correction 1. This does not occur: an undeclared module under
`#[cfg(test)]` is never compiled, so the filter matches zero tests instead of failing to resolve
one. Measured on `aa76373`.

- [ ] **Step 3: Declare the module**

In `crates/altcanton-model/src/lib.rs`, add `pub mod canon;` beside the other module declarations,
in the order the existing list uses.

- [ ] **Step 4: Run the tests and watch them pass**

Run: `cargo test -p altcanton-model --lib canon::tests`
Expected: PASS, 7 tests.
CORRECTED AFTER EXECUTION — see Correction 1. The shipped module has 9: this list's 7, minus the
deleted `a_field_map_is_length_prefixed_as_one_field`, plus
`two_party_lists_in_sequence_do_not_bleed_into_each_other` and
`a_bool_is_one_byte_and_true_differs_from_false`.

**The filter needs `::tests`.** A bare `canon` also matches `fieldmap::canon_tests`, and the run
then reports 15. Measured on `aa76373`.

- [ ] **Step 5: Prove each test can fail**

CORRECTED AFTER EXECUTION — see Correction 1. Three of the four rows below were wrong. The shipped
sabotage set is five deletions against nine tests: `put_u32` inside `put_bytes` reddens the
length-prefix test, the *first* pair inside `a_code_refs_module_and_name_do_not_run_together`
(`("ab","c")` vs `("a","bc")`), and `two_party_lists_in_sequence_do_not_bleed_into_each_other` —
not the *second* pair the row below names, which differs under naive concatenation regardless of
the prefix. `names.sort_unstable()` reddens the order test alone, as predicted.
`put_u32(out, names.len() as u32)` in `put_parties` reddens
`a_different_party_set_canonicalises_differently` **and**
`two_party_lists_in_sequence_do_not_bleed_into_each_other`, not the single test row 3 predicts.
`put_field_map`'s delegation reddens only `a_field_map_canonicalises_through_canonical_bytes`, since
its sibling assertion is deleted, not two tests.

Four sabotages, each restored before the next:

1. Delete the `put_u32` call inside `put_bytes`. Confirm
   `a_length_prefix_commits_to_where_two_fields_divide`,
   `a_code_refs_module_and_name_do_not_run_together` and
   `a_field_map_is_length_prefixed_as_one_field` redden, and the three party tests stay green.
2. Delete `names.sort_unstable()`. Confirm `a_party_list_canonicalises_regardless_of_its_order`
   reddens alone.
3. Delete the `put_u32(out, names.len() as u32)` line in `put_parties`. Confirm
   `a_different_party_set_canonicalises_differently` reddens; note whether any other test moves and
   record the answer in the commit body.
4. Make `put_field_map` call `out.extend_from_slice(&canonical_bytes(fm))` instead. Confirm
   `a_field_map_canonicalises_through_canonical_bytes` and
   `a_field_map_is_length_prefixed_as_one_field` redden.

**Sabotage 2 is the one worth doing carefully.** Sorting is what makes a party list a set, and
nothing else in the file would notice its loss.

- [ ] **Step 6: Run the model crate whole, and lint**

Run: `cargo test -p altcanton-model`
Expected: PASS. Record the count.
Run: `cargo clippy -p altcanton-model -- -D warnings`
Expected: exit 0.

- [ ] **Step 7: Commit**

```bash
git add crates/altcanton-model/src/canon.rs crates/altcanton-model/src/lib.rs
git commit -m "Publish the canonical byte convention as one module"
```

---

## Task 3: The four field hashes and the view hash

**Files:**
- Create: `crates/altcanton-validation/src/hash.rs`
- Modify: `crates/altcanton-validation/src/lib.rs`, `crates/altcanton-validation/Cargo.toml`

**Interfaces:**
- Consumes: `altcanton_model::canon` (Task 2); `View`, `CoreAction`, `CoreKind`, `Anchor`,
  `Informee`, `Role`, `InputContract`, `Subview` (`view.rs`).
- Produces:
  - `pub struct Hash(pub [u8; 32])`, with `Display` rendering hex.
  - `pub struct FieldHashes { pub core: Hash, pub inputs: Hash, pub informees: Hash, pub anchors: Hash }`
  - `pub fn field_hashes(v: &View) -> FieldHashes`
  - `pub fn subview_hashes(v: &View) -> Vec<Hash>`
  - `pub fn view_hash_from_parts(f: &FieldHashes, subview_hashes: &[Hash]) -> Hash`
  - `pub fn view_hash(v: &View) -> Hash`
  - `pub fn informee_hash(informees: &[Informee], threshold: usize) -> Hash`
  - `pub fn submitters_hash(submitters: &[PartyId]) -> Hash`
  - `pub fn root_hash_from_parts(root_view_hashes: &[Hash], submitters_hash: Hash) -> Hash`
  - `pub fn root_hash(root_view_hashes: &[Hash], submitters: &[PartyId]) -> Hash`

**`view_hash_from_parts` and `informee_hash` are public for the mediator.** §6.6's whole point is
that any party recomputes the view hash while reading only the fields it is entitled to. The
mediator holds three opaque field hashes and the informee data in the clear, so it needs exactly
these two functions and no view.

- [ ] **Step 1: Add the dependency**

In `crates/altcanton-validation/Cargo.toml`, add to `[dependencies]`:

```toml
sha2 = { workspace = true }
```

`sha2 = "0.10"` is already a workspace dependency, which `altcanton-model` uses. This adds no new
third-party crate to the tree.

- [ ] **Step 2: Write the module and its failing tests**

Create `crates/altcanton-validation/src/hash.rs`:

```rust
//! §6.6's field-wise view hash.
//!
//! The view hashes four field hashes rather than four fields. Each field hash
//! is a leaf that a holder computes and a non-holder receives whole, so any
//! party recomputes `view_hash` while reading only the fields it is entitled
//! to. The mediator uses that: it holds three opaque field hashes and the
//! informee data in the clear.
//!
//! Each field takes its own domain separator. Without one, a core and an input
//! list that serialise alike would hash alike, and a submitter could move bytes
//! between fields while keeping the view hash.

use crate::view::{Anchor, CoreAction, CoreKind, Informee, InputContract, Role, Subview, View};
use altcanton_model::canon::{put_bool, put_bytes, put_code_ref, put_field_map, put_parties,
    put_seed, put_str, put_u32};
use altcanton_model::PartyId;
use sha2::{Digest, Sha256};
use std::fmt;

const CORE_DS: &[u8] = b"altcanton-view-core-v1";
const INPUTS_DS: &[u8] = b"altcanton-view-inputs-v1";
const INFORMEES_DS: &[u8] = b"altcanton-view-informees-v1";
const ANCHORS_DS: &[u8] = b"altcanton-view-anchors-v1";
const VIEW_DS: &[u8] = b"altcanton-view-v1";
const SUBMITTERS_DS: &[u8] = b"altcanton-submitters-v1";
const ROOT_DS: &[u8] = b"altcanton-root-v1";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Hash(pub [u8; 32]);

/// Hex, for events and messages. One-way: nothing parses it back, the way
/// `CodeRef`'s `Display` is one-way.
impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 { write!(f, "{b:02x}")?; }
        Ok(())
    }
}

/// The one place a domain separator meets a body. Every hash below goes through
/// it, so no field can be hashed without one.
fn hash_with(ds: &[u8], body: &[u8]) -> Hash {
    let mut h = Sha256::new();
    h.update(ds);
    h.update(body);
    Hash(h.finalize().into())
}

/// A view's four field hashes. A recipient computes all four. A spine step
/// carries all four, which is what lets a recipient recompute an ancestor's
/// view hash without its content.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FieldHashes {
    pub core: Hash,
    pub inputs: Hash,
    pub informees: Hash,
    pub anchors: Hash,
}

fn put_anchor(out: &mut Vec<u8>, a: &Anchor) {
    put_u32(out, a.core_index as u32);
    put_u32(out, a.position);
}

/// One core action: its seed, its parent anchor, and its kind. §6.6 names the
/// seed and the anchor explicitly, because §6.1's fold takes the core's own
/// tree shape away and the anchors are what carry it back.
fn put_core_action(out: &mut Vec<u8>, a: &CoreAction) {
    put_seed(out, &a.node_seed);
    match &a.parent {
        None => put_bool(out, false),
        Some(anchor) => { put_bool(out, true); put_anchor(out, anchor); }
    }
    match &a.kind {
        CoreKind::Create(c) => {
            out.push(0x01);
            put_str(out, &c.contract_id.0);
            put_code_ref(out, &c.code_ref);
            put_parties(out, &c.signatories);
            put_parties(out, &c.observers);
            put_field_map(out, &c.arguments);
        }
        CoreKind::Exercise(ex) => {
            out.push(0x02);
            put_str(out, &ex.target.0);
            put_str(out, &ex.choice);
            put_parties(out, &ex.actors);
            put_parties(out, &ex.choice_observers);
            put_field_map(out, &ex.argument);
            put_bool(out, ex.consuming);
        }
        CoreKind::Fetch(f) => {
            out.push(0x03);
            put_str(out, &f.target.0);
            put_parties(out, &f.actors);
        }
    }
}

fn core_hash(core: &[CoreAction]) -> Hash {
    let mut out = Vec::new();
    put_u32(&mut out, core.len() as u32);
    for a in core { put_core_action(&mut out, a); }
    hash_with(CORE_DS, &out)
}

/// Sorted by contract id, because a view's inputs are a set. `decompose` already
/// yields them in that order, out of a `BTreeMap`. Sorting here makes the hash a
/// property of the set rather than of one construction path.
fn inputs_hash(inputs: &[InputContract]) -> Hash {
    let mut sorted: Vec<&InputContract> = inputs.iter().collect();
    sorted.sort_by(|a, b| a.contract_id.0.cmp(&b.contract_id.0));
    let mut out = Vec::new();
    put_u32(&mut out, sorted.len() as u32);
    for c in sorted {
        put_str(&mut out, &c.contract_id.0);
        put_code_ref(&mut out, &c.code_ref);
        put_parties(&mut out, &c.signatories);
        put_parties(&mut out, &c.observers);
        put_field_map(&mut out, &c.arguments);
    }
    hash_with(INPUTS_DS, &out)
}

/// The informees with their roles, and the threshold. §7.2's `AncestorStep`
/// carries this one hash and no threshold field, because the threshold is
/// inside it.
///
/// Sorted by party, because an informee list is a set. §18's third accept rests
/// on this hash: it is what stops a submitter declaring one confirming set to
/// the mediator and another to the recipients.
pub fn informee_hash(informees: &[Informee], threshold: usize) -> Hash {
    let mut sorted: Vec<&Informee> = informees.iter().collect();
    sorted.sort_by(|a, b| a.party.0.cmp(&b.party.0));
    let mut out = Vec::new();
    put_u32(&mut out, sorted.len() as u32);
    for i in sorted {
        put_str(&mut out, &i.party.0);
        out.push(match i.role { Role::Confirming => 0x01, Role::Plain => 0x02 });
    }
    put_u32(&mut out, threshold as u32);
    hash_with(INFORMEES_DS, &out)
}

/// The subview anchors, in subview order and not sorted. `subview_hashes` is a
/// positional list, so the two must line up entry by entry.
fn anchors_hash(subviews: &[Subview]) -> Hash {
    let mut out = Vec::new();
    put_u32(&mut out, subviews.len() as u32);
    for s in subviews { put_anchor(&mut out, &s.anchor); }
    hash_with(ANCHORS_DS, &out)
}

pub fn field_hashes(v: &View) -> FieldHashes {
    FieldHashes {
        core: core_hash(&v.core),
        inputs: inputs_hash(&v.inputs),
        informees: informee_hash(&v.informees, v.threshold),
        anchors: anchors_hash(&v.subviews),
    }
}

pub fn subview_hashes(v: &View) -> Vec<Hash> {
    v.subviews.iter().map(|s| view_hash(&s.view)).collect()
}

/// The view hash from its six parts. A holder passes hashes it computed and the
/// mediator passes three it received, and both get the same answer. That single
/// property is what §6.6 exists for.
pub fn view_hash_from_parts(f: &FieldHashes, subview_hashes: &[Hash]) -> Hash {
    let mut out = Vec::new();
    put_bytes(&mut out, &f.core.0);
    put_bytes(&mut out, &f.inputs.0);
    put_bytes(&mut out, &f.informees.0);
    put_bytes(&mut out, &f.anchors.0);
    put_u32(&mut out, subview_hashes.len() as u32);
    for h in subview_hashes { put_bytes(&mut out, &h.0); }
    hash_with(VIEW_DS, &out)
}

/// The hash covers the subview hashes, so the tree is a Merkle tree and nobody
/// grafts a subview onto a different parent.
pub fn view_hash(v: &View) -> Hash {
    view_hash_from_parts(&field_hashes(v), &subview_hashes(v))
}

pub fn submitters_hash(submitters: &[PartyId]) -> Hash {
    let mut out = Vec::new();
    put_parties(&mut out, submitters);
    hash_with(SUBMITTERS_DS, &out)
}

/// The transaction's global identity (§6.6): the submitters, then the root view
/// hashes in the roots' own order.
///
/// This form takes the submitters already hashed, because the mediator holds
/// only the hash. §4's fourth rule keeps a submitter's name away from it, and
/// this is the same field-wise trick §6.6 plays for a view.
pub fn root_hash_from_parts(root_view_hashes: &[Hash], submitters_hash: Hash) -> Hash {
    let mut out = Vec::new();
    put_bytes(&mut out, &submitters_hash.0);
    // CORRECTED AFTER EXECUTION — see Correction 2. This count prefix carries
    // a named accept rather than a fixture: each entry below is a fixed-width,
    // length-prefixed 32-byte hash, so the list already self-delimits and no
    // black-box test can show the count necessary. The shipped doc comment on
    // this line says so, in place of a sabotage row for it.
    put_u32(&mut out, root_view_hashes.len() as u32);
    for h in root_view_hashes { put_bytes(&mut out, &h.0); }
    hash_with(ROOT_DS, &out)
}

/// The same hash, for a holder that has the submitters themselves. A recipient
/// recomputes it from the two fields its envelope carries, so a submitter
/// cannot tell two recipients different submitter lists.
pub fn root_hash(root_view_hashes: &[Hash], submitters: &[PartyId]) -> Hash {
    root_hash_from_parts(root_view_hashes, submitters_hash(submitters))
}
```

- [ ] **Step 3: Add the tests to the same file**

Append to `crates/altcanton-validation/src/hash.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::fm;
    use altcanton_model::transaction::{Create, Fetch};
    use altcanton_model::{CodeRef, ContractId, NonEmpty, Seed};
    use crate::view::CoreExercise;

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

    /// One exercise, a folded create under it, and one subview beside that
    /// create. The same shape `view.rs`'s tests use, so a reader comparing the
    /// two files compares like with like.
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

    /// §16's domain-separation test. Constructing a core and an input list whose
    /// canonical bytes are literally equal is not possible here — the two writers
    /// emit different shapes. So the test asserts the property directly, on one
    /// body under all four separators. If the separators were absent or shared,
    /// equal bytes in two fields would produce equal field hashes, and a
    /// submitter could move bytes between fields while keeping the view hash.
    #[test]
    fn the_four_field_separators_hash_one_body_four_different_ways() {
        let body = b"same bytes in every field";
        let all = [
            hash_with(CORE_DS, body),
            hash_with(INPUTS_DS, body),
            hash_with(INFORMEES_DS, body),
            hash_with(ANCHORS_DS, body),
        ];
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                assert_ne!(all[i], all[j], "separators {i} and {j} collide");
            }
        }
    }

    /// The view, submitter and root separators must differ from the four field
    /// ones too, or a field hash could stand in for a view hash.
    #[test]
    fn the_view_submitter_and_root_separators_differ_from_the_field_ones() {
        let body = b"same bytes";
        let all = [
            hash_with(CORE_DS, body), hash_with(INPUTS_DS, body),
            hash_with(INFORMEES_DS, body), hash_with(ANCHORS_DS, body),
            hash_with(VIEW_DS, body), hash_with(SUBMITTERS_DS, body),
            hash_with(ROOT_DS, body),
        ];
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                assert_ne!(all[i], all[j], "separators {i} and {j} collide");
            }
        }
    }

    /// §16: a view hash that changes when the informee set changes. This is what
    /// pins §18's third accept.
    #[test]
    fn changing_an_informees_role_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.informees[0].role = Role::Plain;
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn adding_an_informee_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.informees.push(Informee { party: p("carol"), role: Role::Plain });
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn changing_the_threshold_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.threshold = 2;
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    /// The informee list is a set, so its order is not part of the view.
    #[test]
    fn reordering_the_informees_leaves_the_view_hash_alone() {
        let mut before = two_children();
        before.informees = vec![
            Informee { party: p("alice"), role: Role::Confirming },
            Informee { party: p("bob"), role: Role::Plain },
        ];
        let mut after = two_children();
        after.informees = vec![
            Informee { party: p("bob"), role: Role::Plain },
            Informee { party: p("alice"), role: Role::Confirming },
        ];
        assert_eq!(view_hash(&before), view_hash(&after));
    }

    /// The tree is a Merkle tree: a subview moved to another parent's position
    /// changes the hash, because the anchors are hashed beside the subview
    /// hashes.
    #[test]
    fn moving_a_subview_to_another_position_moves_the_view_hash() {
        let mut before = two_children();
        // A second position under the same core action. This test hashes and
        // never reassembles, so the positions need not fill 0..n.
        before.core[1].parent = Some(Anchor { core_index: 0, position: 2 });
        let mut after = before.clone();
        after.subviews[0].anchor.position = 3;
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn a_views_own_subview_hash_is_that_subviews_view_hash() {
        let v = two_children();
        assert_eq!(subview_hashes(&v), vec![view_hash(&v.subviews[0].view)]);
    }

    /// Editing a subview's content moves the parent's hash, which is what makes
    /// the parent commit to its children.
    #[test]
    fn editing_a_subview_moves_the_parents_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.subviews[0].view.core[0].node_seed = seed(9);
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn changing_a_core_actions_node_seed_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.core[1].node_seed = seed(9);
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    /// §6.3's eighth item is inside the hash, so a wrong parent anchor is not
    /// only detectable by reassembly but also bound to the view's identity.
    #[test]
    fn changing_a_core_actions_parent_anchor_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.core[1].parent = Some(Anchor { core_index: 0, position: 5 });
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn a_core_action_that_loses_its_parent_anchor_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.core[1].parent = None;
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn changing_a_fetch_target_moves_the_view_hash() {
        let mut before = two_children();
        before.core[1].kind = CoreKind::Fetch(Fetch {
            target: ContractId("t".into()), actors: NonEmpty::one(p("alice")) });
        let mut after = before.clone();
        after.core[1].kind = CoreKind::Fetch(Fetch {
            target: ContractId("u".into()), actors: NonEmpty::one(p("alice")) });
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    fn input(id: &str) -> InputContract {
        InputContract {
            contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
            signatories: vec![p("alice")], observers: vec![], arguments: fm!{"n" => 1i64},
        }
    }

    #[test]
    fn reordering_the_inputs_leaves_the_view_hash_alone() {
        let mut before = two_children();
        before.inputs = vec![input("a"), input("b")];
        let mut after = two_children();
        after.inputs = vec![input("b"), input("a")];
        assert_eq!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn changing_an_inputs_arguments_moves_the_view_hash() {
        let mut before = two_children();
        before.inputs = vec![input("a")];
        let mut after = two_children();
        let mut edited = input("a");
        edited.arguments = fm!{"n" => 2i64};
        after.inputs = vec![edited];
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    /// §6.6, as the pilot settled it on 2026-08-30: the root hash covers the
    /// submitters, so a recipient that recomputes it detects a lie about them.
    #[test]
    fn the_root_hash_covers_the_submitters() {
        let tops = vec![view_hash(&two_children())];
        assert_ne!(root_hash(&tops, &[p("alice")]), root_hash(&tops, &[p("bob")]));
    }

    // CORRECTED AFTER EXECUTION — see Correction 2. `other.threshold = 2` moves
    // `informee_hash`'s output, not anything `root_hash_from_parts` reads, so
    // this fixture cannot isolate an order fault in `root_hash_from_parts`
    // itself. The shipped test takes two literal `Hash` values directly:
    // `let a = Hash([1u8; 32]); let b = Hash([2u8; 32]);` — no `View` field is
    // relevant to what this test needs to distinguish.
    #[test]
    fn the_root_hash_covers_the_order_of_the_root_views() {
        let a = view_hash(&two_children());
        let mut other = two_children();
        other.threshold = 2;
        let b = view_hash(&other);
        assert_ne!(root_hash(&[a, b], &[p("alice")]), root_hash(&[b, a], &[p("alice")]));
    }

    #[test]
    fn the_root_hash_covers_how_many_root_views_there_are() {
        let a = view_hash(&two_children());
        assert_ne!(root_hash(&[a], &[p("alice")]), root_hash(&[a, a], &[p("alice")]));
    }

    /// The mediator computes the root hash from a submitters hash it received,
    /// and a holder computes it from the submitters. **The two forms must
    /// agree**, or the mediator rejects every tree an honest submitter sends.
    #[test]
    fn the_two_root_hash_forms_agree() {
        let tops = vec![view_hash(&two_children())];
        let subs = [p("alice"), p("bob")];
        assert_eq!(root_hash(&tops, &subs),
                   root_hash_from_parts(&tops, submitters_hash(&subs)));
    }

    /// The submitters are a set, like every other party list in this file.
    #[test]
    fn reordering_the_submitters_leaves_the_root_hash_alone() {
        let tops = vec![view_hash(&two_children())];
        assert_eq!(root_hash(&tops, &[p("alice"), p("bob")]),
                   root_hash(&tops, &[p("bob"), p("alice")]));
    }
}
```

- [ ] **Step 4: Declare the module and export it**

In `crates/altcanton-validation/src/lib.rs`, add `pub mod hash;` in module order, and add to the
re-export list:

```rust
pub use hash::{field_hashes, informee_hash, root_hash, root_hash_from_parts, submitters_hash,
    subview_hashes, view_hash, view_hash_from_parts, FieldHashes, Hash};
```

- [ ] **Step 5: Run the tests**

Run: `cargo test -p altcanton-validation --lib hash::tests`
Expected: PASS, 20 tests.

- [ ] **Step 6: Prove the tests can fail**

Six sabotages, each restored before the next. **Each must redden its own test and leave the others
green**, which is the discipline §16 closes on.

1. Make every `hash_with` call ignore `ds` — hash the body alone. Confirm both separator tests
   redden and nothing else does. Measured on `aa76373`: exactly those two.
2. Delete `put_u32(&mut out, threshold as u32)` from `informee_hash`. Confirm
   `changing_the_threshold_moves_the_view_hash` reddens alone.
3. Delete the role byte from `informee_hash`. Confirm `changing_an_informees_role_moves_the_view_hash`
   reddens alone.
4. Make `view_hash_from_parts` ignore `subview_hashes` entirely. Confirm
   `editing_a_subview_moves_the_parents_view_hash` reddens **alone**. Measured on `aa76373`: no
   other test moves, because the anchors hash already separates the two subview positions.
5. Delete the `put_bool`/`put_anchor` block from `put_core_action`, so a parent anchor is unhashed.
   Confirm `changing_a_core_actions_parent_anchor_moves_the_view_hash` and
   `a_core_action_that_loses_its_parent_anchor_moves_the_view_hash` redden.
6. Delete `put_bytes(&mut out, &submitters_hash.0)` from `root_hash_from_parts`. Confirm
   `the_root_hash_covers_the_submitters` reddens alone, and
   `reordering_the_submitters_leaves_the_root_hash_alone` stays green — which is the point, because
   a test that passes when the field is absent proves nothing about the field.

**Sabotage 6 is the one that matters most.** It is the whole of Finding 1's fix, and one test is its
only guard.

- [ ] **Step 7: Lint and commit**

Run: `cargo clippy -p altcanton-validation -- -D warnings`
Expected: exit 0.

```bash
git add crates/altcanton-validation/src/hash.rs crates/altcanton-validation/src/lib.rs \
        crates/altcanton-validation/Cargo.toml
git commit -m "Hash a view field by field, and a transaction by its roots"
```

---

## Task 4: The inclusion spine, and §9's check 1

**Files:**
- Create: `crates/altcanton-validation/src/spine.rs`
- Modify: `crates/altcanton-validation/src/lib.rs`

**Interfaces:**
- Consumes: `Hash`, `FieldHashes`, `field_hashes`, `subview_hashes`, `view_hash`,
  `view_hash_from_parts`, `root_hash` (Task 3); `View`, `Informee` (`view.rs`).
- Produces:
  - `pub struct AncestorStep { pub fields: FieldHashes, pub subview_hashes: Vec<Hash> }`
  - `pub struct TopView { pub spine: Vec<AncestorStep>, pub view: View }`
  - `pub struct ViewEnvelope { pub root_hash: Hash, pub submitters: Vec<PartyId>, pub root_view_hashes: Vec<Hash>, pub tops: Vec<TopView> }`
  - `pub enum InclusionError { NotInParent { top: usize, step: usize }, RootViewNotListed { top: usize }, RootHashMismatch { declared: Hash, computed: Hash } }`
  - `pub fn envelope_for(root_views: &[View], submitters: &[PartyId], parties: &BTreeSet<PartyId>) -> ViewEnvelope`
  - `pub fn check_inclusion(env: &ViewEnvelope) -> Result<(), InclusionError>`

**A spine belongs to a view and not to an envelope**, per §6.5. A participant often receives several
maximal views, and two of them have different ancestor chains.

- [ ] **Step 1: Write the module**

Create `crates/altcanton-validation/src/spine.rs`:

```rust
//! §6.5's per-view inclusion spine, and §9's check 1.
//!
//! A step carries one ancestor's four field hashes and its full list of subview
//! hashes. §6.6 makes those exactly what recomputing that ancestor's view hash
//! needs, so a recipient walks from its own view hash to the root hash and the
//! walk is an inclusion proof rather than a tour of opaque values.
//!
//! A step carries no informees and no content. §6.5 is explicit: a recipient
//! learns how many subviews each ancestor has and nothing else about it. That
//! bound is why `grounding.rs` grounds a party against views the recipient holds
//! in full, and uses a spine only to prove ancestry.

use crate::hash::{field_hashes, root_hash, subview_hashes, view_hash, view_hash_from_parts,
    FieldHashes, Hash};
use crate::view::View;
use altcanton_model::PartyId;
use std::collections::BTreeSet;

/// One ancestor, and the whole preimage of its view hash.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AncestorStep {
    pub fields: FieldHashes,
    pub subview_hashes: Vec<Hash>,
}

impl AncestorStep {
    fn of(v: &View) -> AncestorStep {
        AncestorStep { fields: field_hashes(v), subview_hashes: subview_hashes(v) }
    }

    fn recompute(&self) -> Hash {
        view_hash_from_parts(&self.fields, &self.subview_hashes)
    }
}

/// One maximal view, with its own ancestor chain, root-first.
#[derive(Clone, PartialEq, Debug)]
pub struct TopView {
    pub spine: Vec<AncestorStep>,
    pub view: View,
}

/// What one recipient participant receives for one transaction. `submitters` and
/// `root_view_hashes` are the whole preimage of `root_hash`, so a recipient
/// recomputes it (§6.6, as settled on 2026-08-30).
#[derive(Clone, PartialEq, Debug)]
pub struct ViewEnvelope {
    pub root_hash: Hash,
    pub submitters: Vec<PartyId>,
    pub root_view_hashes: Vec<Hash>,
    pub tops: Vec<TopView>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InclusionError {
    /// This view's hash is absent from the subview hashes of the ancestor
    /// directly above it.
    NotInParent { top: usize, step: usize },
    /// The outermost recomputed hash is not one of the transaction's root views.
    RootViewNotListed { top: usize },
    /// The root view hashes and the submitters do not produce the declared root
    /// hash. An edited submitter list arrives here.
    RootHashMismatch { declared: Hash, computed: Hash },
}

fn meets(v: &View, parties: &BTreeSet<PartyId>) -> bool {
    v.informees.iter().any(|i| parties.contains(&i.party))
}

/// §6.5's addressing: the maximal views whose informees meet these parties, each
/// with its spine. A maximal view carries its subviews inside it, so no view is
/// selected twice.
///
/// This computes the addressing and does not deliver it. Putting the result on
/// the wire is branch three's work.
pub fn envelope_for(root_views: &[View], submitters: &[PartyId], parties: &BTreeSet<PartyId>)
    -> ViewEnvelope
{
    let root_view_hashes: Vec<Hash> = root_views.iter().map(view_hash).collect();
    let mut tops = Vec::new();
    for v in root_views {
        collect_tops(v, &mut Vec::new(), parties, &mut tops);
    }
    ViewEnvelope {
        root_hash: root_hash(&root_view_hashes, submitters),
        submitters: submitters.to_vec(),
        root_view_hashes,
        tops,
    }
}

fn collect_tops(v: &View, spine: &mut Vec<AncestorStep>, parties: &BTreeSet<PartyId>,
    out: &mut Vec<TopView>)
{
    if meets(v, parties) {
        out.push(TopView { spine: spine.clone(), view: v.clone() });
        return;
    }
    spine.push(AncestorStep::of(v));
    for s in &v.subviews {
        collect_tops(&s.view, spine, parties, out);
    }
    spine.pop();
}

/// §9's check 1, for every top view in one envelope. Recompute each view's hash,
/// walk its spine outward, and land on a root view the declared root hash
/// commits to.
pub fn check_inclusion(env: &ViewEnvelope) -> Result<(), InclusionError> {
    for (t, top) in env.tops.iter().enumerate() {
        let mut here = view_hash(&top.view);
        // The spine is root-first, so the walk outward runs it backwards.
        for (s, step) in top.spine.iter().enumerate().rev() {
            if !step.subview_hashes.contains(&here) {
                return Err(InclusionError::NotInParent { top: t, step: s });
            }
            here = step.recompute();
        }
        if !env.root_view_hashes.contains(&here) {
            return Err(InclusionError::RootViewNotListed { top: t });
        }
    }
    let computed = root_hash(&env.root_view_hashes, &env.submitters);
    if computed != env.root_hash {
        return Err(InclusionError::RootHashMismatch { declared: env.root_hash, computed });
    }
    Ok(())
}
```

- [ ] **Step 2: Write the tests**

Create `crates/altcanton-validation/tests/spine.rs`:

```rust
//! §9's check 1: the spine as an inclusion proof.

use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_validation::hash::{view_hash, Hash};
use altcanton_validation::spine::{check_inclusion, envelope_for, InclusionError};
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee,
    Role, Subview, View};
use std::collections::BTreeSet;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }
fn parties(names: &[&str]) -> BTreeSet<PartyId> { names.iter().map(|n| p(n)).collect() }

fn create(id: &str) -> CoreKind {
    CoreKind::Create(Create {
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("alice")), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

fn exercise(target: &str) -> CoreKind {
    CoreKind::Exercise(CoreExercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
        consuming: false,
    })
}

fn leaf(s: u8, id: &str, informee: &str) -> View {
    View {
        core: vec![CoreAction { node_seed: seed(s), parent: None, kind: create(id) }],
        inputs: vec![],
        informees: vec![Informee { party: p(informee), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![],
    }
}

// CORRECTED AFTER EXECUTION — see Correction 3. Every subview below sits at
// depth one, so every spine `check_inclusion` walks in this file has exactly
// one step. Reversing a list of length one leaves it unchanged, so no fixture
// here can tell an outward walk from a reversed one. The shipped test file
// adds `deep_root_view()`, two levels deep, and a fifth sabotage removing
// `.rev()` from `check_inclusion`'s walk.
/// One root view for alice, holding two subviews: bob's and carol's. Two
/// branches under one parent is the shape §16's sibling-authority test needs.
fn root_view() -> View {
    View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![
            Subview { anchor: Anchor { core_index: 0, position: 0 },
                      view: leaf(2, "c0", "bob") },
            Subview { anchor: Anchor { core_index: 0, position: 1 },
                      view: leaf(3, "c1", "bob") },
        ],
    }
}

fn subs() -> Vec<PartyId> { vec![p("alice")] }

#[test]
fn an_envelope_of_one_root_view_verifies() {
    let env = envelope_for(&[root_view()], &subs(), &parties(&["alice"]));
    assert_eq!(env.tops.len(), 1);
    assert_eq!(check_inclusion(&env), Ok(()));
}

/// A recipient whose party is an informee of the root view receives it whole,
/// so its spine is empty and its own hash is a root view hash.
#[test]
fn a_top_view_that_is_a_root_view_carries_an_empty_spine() {
    let env = envelope_for(&[root_view()], &subs(), &parties(&["alice"]));
    assert!(env.tops[0].spine.is_empty());
    assert_eq!(env.root_view_hashes, vec![view_hash(&root_view())]);
}

/// §16: an envelope holding two maximal views on different branches carries a
/// spine each, and both verify.
#[test]
fn two_maximal_views_on_different_branches_each_verify() {
    let env = envelope_for(&[root_view()], &subs(), &parties(&["bob"]));
    assert_eq!(env.tops.len(), 2);
    assert_eq!(env.tops[0].spine.len(), 1);
    assert_eq!(env.tops[1].spine.len(), 1);
    assert_eq!(check_inclusion(&env), Ok(()));
}

/// §16: a view whose hash is absent from its parent step's subview hashes.
#[test]
fn a_view_absent_from_its_parents_subview_hashes_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), &parties(&["bob"]));
    env.tops[0].view.core[0].node_seed = seed(9);
    assert_eq!(check_inclusion(&env), Err(InclusionError::NotInParent { top: 0, step: 0 }));
}

/// §16: an ancestor step whose field hashes do not recompute to the hash the
/// step below expects. Editing the step's informee hash changes what the step
/// recomputes to, so the walk lands nowhere.
#[test]
fn an_ancestor_step_that_does_not_recompute_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), &parties(&["bob"]));
    env.tops[0].spine[0].fields.informees = Hash([0u8; 32]);
    assert_eq!(check_inclusion(&env), Err(InclusionError::RootViewNotListed { top: 0 }));
}

#[test]
fn a_root_view_hash_missing_from_the_list_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), &parties(&["alice"]));
    env.root_view_hashes = vec![Hash([0u8; 32])];
    // The list drives the root hash too, so recompute it to isolate this fault.
    env.root_hash = altcanton_validation::hash::root_hash(&env.root_view_hashes, &env.submitters);
    assert_eq!(check_inclusion(&env), Err(InclusionError::RootViewNotListed { top: 0 }));
}

#[test]
fn a_declared_root_hash_that_does_not_match_its_list_is_rejected() {
    let mut env = envelope_for(&[root_view()], &subs(), &parties(&["alice"]));
    env.root_hash = Hash([0u8; 32]);
    assert!(matches!(check_inclusion(&env), Err(InclusionError::RootHashMismatch { .. })));
}

/// Finding 1's guard, from the recipient's side. A submitter that tells this
/// recipient a different submitter list fails the root hash, which is what makes
/// §9's checks 5 and 6 safe to run against it.
#[test]
fn an_edited_submitter_list_fails_the_root_hash() {
    let mut env = envelope_for(&[root_view()], &subs(), &parties(&["alice"]));
    env.submitters = vec![p("mallory")];
    assert!(matches!(check_inclusion(&env), Err(InclusionError::RootHashMismatch { .. })));
}

/// §6.5's addressing: a participant receives the maximal views its parties are
/// informees of, and no view above them.
#[test]
fn a_recipient_receives_the_maximal_views_its_parties_are_informees_of() {
    let env = envelope_for(&[root_view()], &subs(), &parties(&["carol"]));
    assert!(env.tops.is_empty());
    // The root hash still describes the whole transaction, so a recipient that
    // received nothing can still say which transaction it received nothing of.
    assert_eq!(env.root_view_hashes.len(), 1);
}

/// A subview travels inside its top view, so it is never a top of its own.
#[test]
fn a_view_selected_as_a_top_does_not_repeat_its_subviews_as_tops() {
    let env = envelope_for(&[root_view()], &subs(), &parties(&["alice", "bob"]));
    assert_eq!(env.tops.len(), 1);
    assert_eq!(env.tops[0].view.subviews.len(), 2);
}
```

- [ ] **Step 3: Declare the module and export it**

In `crates/altcanton-validation/src/lib.rs`, add `pub mod spine;` in module order, and:

```rust
pub use spine::{check_inclusion, envelope_for, AncestorStep, InclusionError, TopView, ViewEnvelope};
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p altcanton-validation --test spine`
Expected: PASS, 10 tests.
CORRECTED AFTER EXECUTION — see Correction 3. The shipped file has 13: this plan's 10 plus
`a_view_two_levels_below_the_root_verifies_through_a_two_step_spine`,
`tampering_the_outer_step_of_a_two_step_spine_is_rejected`, and
`tampering_the_inner_step_of_a_two_step_spine_is_rejected`.

- [ ] **Step 5: Prove the tests can fail**

CORRECTED AFTER EXECUTION — see Correction 3. A fifth sabotage ships beside the four below:
removing `.rev()` from `check_inclusion`'s walk over `top.spine`. It reddens
`a_view_two_levels_below_the_root_verifies_through_a_two_step_spine` — none of the four sabotages
below need a spine longer than one step, so none of them can exercise the walk's direction.

Four sabotages, each restored before the next:

1. Make `check_inclusion` skip the `subview_hashes.contains` guard. Confirm
   `a_view_absent_from_its_parents_subview_hashes_is_rejected` reddens alone.
2. Make `check_inclusion` skip the `root_view_hashes.contains` guard. Confirm
   `an_ancestor_step_that_does_not_recompute_is_rejected` and
   `a_root_view_hash_missing_from_the_list_is_rejected` redden.
3. Make `check_inclusion` return `Ok(())` without comparing the root hash. Confirm
   `a_declared_root_hash_that_does_not_match_its_list_is_rejected` and
   `an_edited_submitter_list_fails_the_root_hash` redden.
4. Make `collect_tops` recurse into a view's subviews after selecting it as a top. Confirm
   `a_view_selected_as_a_top_does_not_repeat_its_subviews_as_tops` reddens alone.

**Sabotage 2 is the one to read carefully.** Two tests redden and they come from different faults —
one from a step that recomputes to the wrong value, one from a list that omits the answer. If only
one reddens, the other test is not reaching the guard it claims to.

CORRECTED AFTER EXECUTION — see Correction 3. Tampering the *inner* step of the two-step fixture
does **not** land on `RootViewNotListed` the way tampering the single step of a one-step spine
does. It yields `NotInParent { top: 0, step: 0 }`, because the tampered middle step recomputes to a
value the *outer* step's `subview_hashes` do not contain — one level out, never against
`env.root_view_hashes` directly. Tampering the *outer* step of the same fixture does land on
`RootViewNotListed`. `tests/spine.rs` carries a note that
`tampering_the_inner_step_of_a_two_step_spine_is_rejected` is not itself sabotage 5's canary: under
a reversed walk it fails too, at the outer step, landing on the same variant by coincidence: the
positive `a_view_two_levels_below_the_root_verifies_through_a_two_step_spine` carries that role.

- [ ] **Step 6: Lint and commit**

Run: `cargo clippy -p altcanton-validation --all-targets -- -D warnings`
Expected: exit 0.

```bash
git add crates/altcanton-validation/src/spine.rs crates/altcanton-validation/tests/spine.rs \
        crates/altcanton-validation/src/lib.rs
git commit -m "Prove a view's place with a spine of ancestor hashes"
```

---

## Task 5: §7.2's reason codes, and §9's checks 4, 5 and 7

**Files:**
- Create: `crates/altcanton-validation/src/reason.rs`, `crates/altcanton-validation/src/checks.rs`
- Create: `crates/altcanton-validation/tests/view_checks.rs`
- Modify: `crates/altcanton-validation/src/projection.rs`, `crates/altcanton-validation/src/decompose.rs`,
  `crates/altcanton-validation/src/view.rs`, `crates/altcanton-validation/src/lib.rs`

**Interfaces:**
- Consumes: `check_consistency_tolerant` (`consistency.rs:23`), `check_root_authorization`
  (`partial.rs:14`), `action_informees` and `action_confirmers` (`projection.rs:68,93`),
  `index_local_stakeholders`, `View`, `ContractIndex`, `LedgerStore`.
- Produces:
  - `pub enum ReasonCode` with fifteen variants, and `pub fn as_str(self) -> &'static str`
  - `pub struct ViewRejection { pub code: ReasonCode, pub detail: String }`
  - `pub struct LayeredStore<'a> { pub inputs: &'a ContractIndex, pub store: &'a dyn LedgerStore }`
  - `pub fn check_view_consistency(subtree: &Action, store: &dyn LedgerStore) -> Result<(), ViewRejection>`
  - `pub fn check_view_root_authorization(subtree: &Action, submitters: &[PartyId]) -> Result<(), ViewRejection>`
  - `pub fn check_view_informees(v: &View, subtree: &Action, store: &dyn LedgerStore) -> Result<(), ViewRejection>`
  - `pub(crate) fn action_roles(...)` in `projection.rs`
  - `pub fn CoreKind::as_bare_action(&self) -> Action` in `view.rs`

**Reassembly runs once, and it belongs to check 3.** `View::subtree` is fallible, and branch one's
`check_view_conformance` already calls it and maps its errors. So checks 4, 5 and 7 take the
reassembled subtree rather than repeating a fallible step and inventing a reason code for it.

**Check 4 reads the participant's store alone, and check 7 reads the view's inputs first.** §9 says
both. A layered store under check 4 would hide the archived contract the participant holds, which is
the one thing check 4 exists to catch.

- [ ] **Step 1: Write the reason codes and their test**

Create `crates/altcanton-validation/src/reason.rs`:

```rust
//! §7.2's closed set of rejection codes.
//!
//! A code is added by editing §7.2's table and this enum, and nowhere else. A
//! reason code that reaches the wire without a row there is a bug, because
//! §11's warnings and the mediator's aggregation both key on it.
//!
//! The free text beside a code is never parsed. It is attacker-influenced, and
//! treating it as data would repeat the fault the logging branch found on the
//! submission path.

use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum ReasonCode {
    ViewHash,
    ContractId,
    Conformance,
    Consistency,
    RootAuthorization,
    Grounding,
    Informees,
    Conflict,
    Payload,
    DuplicateContract,
    MalformedTree,
    UnanswerableView,
    Timeout,
    VerdictEvidence,
    DuplicateRequest,
}

impl ReasonCode {
    /// The spelling §7.2's table gives. The wire carries this string.
    pub fn as_str(self) -> &'static str {
        match self {
            ReasonCode::ViewHash => "view_hash",
            ReasonCode::ContractId => "contract_id",
            ReasonCode::Conformance => "conformance",
            ReasonCode::Consistency => "consistency",
            ReasonCode::RootAuthorization => "root_authorization",
            ReasonCode::Grounding => "grounding",
            ReasonCode::Informees => "informees",
            ReasonCode::Conflict => "conflict",
            ReasonCode::Payload => "payload",
            ReasonCode::DuplicateContract => "duplicate_contract",
            ReasonCode::MalformedTree => "malformed_tree",
            ReasonCode::UnanswerableView => "unanswerable_view",
            ReasonCode::Timeout => "timeout",
            ReasonCode::VerdictEvidence => "verdict_evidence",
            ReasonCode::DuplicateRequest => "duplicate_request",
        }
    }

    /// Every variant, so a test can quantify over the set without a second list
    /// that drifts from the enum.
    pub const ALL: [ReasonCode; 15] = [
        ReasonCode::ViewHash, ReasonCode::ContractId, ReasonCode::Conformance,
        ReasonCode::Consistency, ReasonCode::RootAuthorization, ReasonCode::Grounding,
        ReasonCode::Informees, ReasonCode::Conflict, ReasonCode::Payload,
        ReasonCode::DuplicateContract, ReasonCode::MalformedTree, ReasonCode::UnanswerableView,
        ReasonCode::Timeout, ReasonCode::VerdictEvidence, ReasonCode::DuplicateRequest,
    ];
}

impl fmt::Display for ReasonCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
}

/// One rejection, in §7.2's shape: a code from the closed set, and free text.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ViewRejection {
    pub code: ReasonCode,
    pub detail: String,
}

impl ViewRejection {
    pub fn new(code: ReasonCode, detail: impl Into<String>) -> ViewRejection {
        ViewRejection { code, detail: detail.into() }
    }
}

impl fmt::Display for ViewRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_reason_code_has_its_own_spelling() {
        let spellings: BTreeSet<&str> = ReasonCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(spellings.len(), ReasonCode::ALL.len());
    }

    /// The fifteen rows of §7.2's table, written out. If somebody renames a
    /// variant's string without editing the design, this is what says so.
    #[test]
    fn the_spellings_are_the_ones_the_design_table_gives() {
        let listed: Vec<&str> = ReasonCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(listed, vec![
            "view_hash", "contract_id", "conformance", "consistency", "root_authorization",
            "grounding", "informees", "conflict", "payload", "duplicate_contract",
            "malformed_tree", "unanswerable_view", "timeout", "verdict_evidence",
            "duplicate_request",
        ]);
    }

    /// `ALL` must hold every variant, or a test quantifying over it silently
    /// skips one. The compiler cannot check an array against an enum, so the
    /// count is the guard.
    #[test]
    fn the_all_array_holds_fifteen_distinct_variants() {
        let distinct: BTreeSet<ReasonCode> = ReasonCode::ALL.into_iter().collect();
        assert_eq!(distinct.len(), 15);
    }
}
```

- [ ] **Step 2: Widen three names in `projection.rs`, so a public signature and an integration test can reach them**

`grounding.rs` puts `&LocalIndex` in a public signature, and `tests/grounding.rs` calls
`index_local_stakeholders`. Both are `pub(crate)` today. **Measured on `aa76373`**: the test fails
to compile with `error[E0603]: function index_local_stakeholders is private`, and the public
signature raises `warning: type LocalStakeholders is more private than the item scope_increment`,
which Task 6's own `-D warnings` step then rejects.

In `crates/altcanton-validation/src/projection.rs`, change three declarations from `pub(crate)` to
`pub`:

```rust
pub struct LocalStakeholders {
pub type LocalIndex = HashMap<String, LocalStakeholders>;
pub fn index_local_stakeholders(tx: &Transaction) -> LocalIndex {
```

**Leave `LocalStakeholders`' fields `pub(crate)`.** A caller outside the crate passes the index
along and never reads inside it. **Leave `action_informees` and `action_confirmers` `pub(crate)`**:
every caller is in this crate.

Nothing consumes this crate outside the workspace, so a visibility change is an ordinary edit.

- [ ] **Step 3: Move the role map into `projection.rs`**

`decompose.rs`'s private `roles_of` is the only code that builds an action's role map, and check 7
needs the same map. Converging the two is what makes check 7 compare against the rule `decompose`
applied rather than against a second reading of it.

In `crates/altcanton-validation/src/projection.rs`, add:

```rust
use crate::view::Role;
use std::collections::BTreeMap;

/// One action's informees, each with its role (§6.2). `BTreeMap` so two actions'
/// maps compare as maps rather than as orders: §6.1's fold predicate is equality.
///
/// `decompose` builds a view's declared map with this, and §9's check 7
/// recomputes it with this. One function, so a recomputation cannot disagree
/// with the construction by reading the rule differently.
pub(crate) fn action_roles(
    action: &Action,
    store: &dyn LedgerStore,
    local_sigs: &LocalIndex,
) -> Result<BTreeMap<PartyId, Role>, StoreError> {
    let informees = action_informees(action, store, local_sigs)?;
    let confirmers = action_confirmers(action, store, local_sigs)?;
    let mut roles: BTreeMap<PartyId, Role> =
        informees.into_iter().map(|p| (p, Role::Plain)).collect();
    // Every confirmer is an informee by construction, for all three kinds. The
    // insert covers it either way rather than asserting a fact this function
    // does not own.
    for p in confirmers { roles.insert(p, Role::Confirming); }
    Ok(roles)
}
```

In `crates/altcanton-validation/src/decompose.rs`, replace `roles_of`'s body with a call to the
new function. **Keep the `Roles` alias**: `Walk.roles` is typed with it.

```rust
fn roles_of(action: &Action, index: &ContractIndex, locals: &LocalIndex)
    -> Result<Roles, DecomposeError>
{
    action_roles(action, index, locals).map_err(DecomposeError::Store)
}
```

Update `decompose.rs`'s import to `use crate::projection::{action_roles, index_local_stakeholders, LocalIndex};`.

- [ ] **Step 4: Run the existing decomposition tests, unchanged**

Run: `cargo test -p altcanton-validation --test decompose`
Expected: PASS, with the same count as before the move. **A moved function that changes a count has
changed behaviour**, and this step is what would say so.

- [ ] **Step 5: Give `CoreKind` a bare action**

In `crates/altcanton-validation/src/view.rs`, add to `impl CoreKind` (creating the block):

```rust
impl CoreKind {
    /// This action with an empty consequence list. Only the informee and
    /// confirmer rules may read the result, and neither reads consequences.
    ///
    /// This is **not** `View::subtree`'s reconstruction, which puts the real
    /// consequences back. Using this where the consequences matter would judge
    /// a subtree by its topmost action alone.
    pub fn as_bare_action(&self) -> Action {
        match self {
            CoreKind::Create(c) => Action::Create(c.clone()),
            CoreKind::Fetch(f) => Action::Fetch(f.clone()),
            CoreKind::Exercise(ex) => Action::Exercise(Exercise {
                target: ex.target.clone(), choice: ex.choice.clone(), actors: ex.actors.clone(),
                choice_observers: ex.choice_observers.clone(), argument: ex.argument.clone(),
                consuming: ex.consuming, consequences: Vec::new(),
            }),
        }
    }
}
```

- [ ] **Step 6: Write the checks**

Create `crates/altcanton-validation/src/checks.rs`:

```rust
//! §9's checks 4, 5 and 7, for one view.
//!
//! Each takes the reassembled subtree rather than the view alone, because
//! `View::subtree` is fallible and §9's check 3 already runs it. Repeating it
//! here would need a reason code for a failure check 3 owns.

use crate::projection::{action_roles, index_local_stakeholders};
use crate::reason::{ReasonCode, ViewRejection};
use crate::store::{ContractInfo, LedgerStore, StoreError};
use crate::view::{ContractIndex, Role, View};
use crate::{check_consistency_tolerant, check_root_authorization};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, PartyId, Seed};
use std::collections::BTreeMap;

/// A store that answers from a view's input contracts first, then from the
/// participant's own store. §9: a recipient recomputing a view's informee set is
/// often not a stakeholder of the target, and the view's inputs are what make
/// the recomputation possible.
///
/// The status it reports for a front hit is whatever `ContractIndex` reports,
/// which is always `Unknown`. That is why **check 4 must not read this store**:
/// tolerance would swallow the archived contract check 4 exists to find.
pub struct LayeredStore<'a> {
    pub inputs: &'a ContractIndex,
    pub store: &'a dyn LedgerStore,
}

impl LedgerStore for LayeredStore<'_> {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        match self.inputs.get(id) {
            // A front hit answers alone. The back is not consulted, so a broken
            // back does not fail a lookup the front already answered.
            Some(_) => self.inputs.contract_info(id),
            None => self.store.contract_info(id),
        }
    }
}

/// A transaction shell around one subtree, for the two Layer 1 checks that take
/// a `Transaction`.
///
/// **The seed is `ZERO` and the submitters are what the caller passes.** Neither
/// `check_consistency_tolerant` nor `check_root_authorization` reads `tx.seed`
/// today, and `tests/view_checks.rs` pins that with a test each. The transaction
/// seed must never travel to a recipient — §6.4 makes it the master key to the
/// whole seed tree — so there is nothing truthful to put here.
fn shell(subtree: &Action, submitters: &[PartyId]) -> Transaction {
    Transaction { seed: Seed::ZERO, submitters: submitters.to_vec(), roots: vec![subtree.clone()] }
}

/// §9's check 4. Against this participant's own store, and never against the
/// view's inputs.
///
/// **This check is vacuous for a recipient that holds none of the core's
/// contracts.** `check_consistency_tolerant` passes a contract the store does
/// not hold, so a non-stakeholder actor's consistency check always succeeds.
/// A passing check 4 does not mean this recipient covered consistency.
pub fn check_view_consistency(subtree: &Action, store: &dyn LedgerStore)
    -> Result<(), ViewRejection>
{
    check_consistency_tolerant(&shell(subtree, &[]), store)
        .map_err(|e| ViewRejection::new(ReasonCode::Consistency, e.to_string()))
}

/// §9's check 5, for a root view. A caller runs it only where the view's spine
/// is empty, because a nested action's authority comes from its ancestors and
/// check 6 is what judges that.
pub fn check_view_root_authorization(subtree: &Action, submitters: &[PartyId])
    -> Result<(), ViewRejection>
{
    check_root_authorization(&shell(subtree, submitters))
        .map_err(|e| ViewRejection::new(ReasonCode::RootAuthorization, e.to_string()))
}

/// §9's check 7. Recompute the view's informee set and each informee's role from
/// the core and the view's input contracts, then compare against what the view
/// declares.
///
/// §6.6 puts the declared set inside the view hash, so a submitter cannot tell
/// two recipients different stories about it. This check is what makes §18's
/// third accept mean anything, because a condition on a check nobody runs is not
/// a condition.
pub fn check_view_informees(v: &View, subtree: &Action, store: &dyn LedgerStore)
    -> Result<(), ViewRejection>
{
    let mut index = ContractIndex::new();
    for c in v.inputs_deep() { index.insert(c); }
    let layered = LayeredStore { inputs: &index, store };
    let locals = index_local_stakeholders(&shell(subtree, &[]));

    let mut computed: Option<BTreeMap<PartyId, Role>> = None;
    for (i, a) in v.core.iter().enumerate() {
        let roles = action_roles(&a.kind.as_bare_action(), &layered, &locals)
            .map_err(|e| ViewRejection::new(ReasonCode::Informees, e.to_string()))?;
        match &computed {
            None => computed = Some(roles),
            // §6.1 folds a child into its parent's core only when the two role
            // maps are equal. A core whose actions disagree was never a legal
            // fold, and no informee list describes it.
            Some(first) if *first != roles => return Err(ViewRejection::new(
                ReasonCode::Informees,
                format!("core action {i} has a different informee role map from the core's first"),
            )),
            Some(_) => {}
        }
    }
    let computed = computed.ok_or_else(|| ViewRejection::new(
        ReasonCode::Informees, "a view with an empty core has no informee set".to_string()))?;

    let declared: BTreeMap<PartyId, Role> =
        v.informees.iter().map(|i| (i.party.clone(), i.role)).collect();
    if declared.len() != v.informees.len() {
        return Err(ViewRejection::new(
            ReasonCode::Informees, "the declared informee list names one party twice".to_string()));
    }
    if declared != computed {
        return Err(ViewRejection::new(ReasonCode::Informees,
            format!("declared {declared:?}, recomputed {computed:?}")));
    }
    let confirmers = computed.values().filter(|r| **r == Role::Confirming).count();
    if v.threshold != confirmers {
        return Err(ViewRejection::new(ReasonCode::Informees,
            format!("threshold {} is not the confirmer count {confirmers}", v.threshold)));
    }
    Ok(())
}
```

- [ ] **Step 7: Declare the modules and export them**

In `crates/altcanton-validation/src/lib.rs`, add `pub mod checks;` and `pub mod reason;` in module
order, and:

```rust
pub use checks::{check_view_consistency, check_view_informees, check_view_root_authorization,
    LayeredStore};
pub use reason::{ReasonCode, ViewRejection};
```

- [ ] **Step 8: Write the tests**

Create `crates/altcanton-validation/tests/view_checks.rs`. It holds fifteen tests. The fixture
builders repeat `tests/spine.rs`'s, because a test file that reaches into another test file's
helpers cannot be read on its own.

```rust
//! §9's checks 4, 5 and 7, and the layered store check 7 reads.

use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_testkit::FakeStore;
use altcanton_validation::checks::{check_view_consistency, check_view_informees,
    check_view_root_authorization, LayeredStore};
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::store::{ContractInfo, LedgerStore, StoreError};
use altcanton_validation::view::{Anchor, ContractIndex, CoreAction, CoreExercise, CoreKind,
    Informee, InputContract, Role, View};
use altcanton_validation::{check_consistency_tolerant, check_root_authorization};

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

fn exercise_action(target: &str, actor: &str) -> Action {
    Action::Exercise(Exercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p(actor)), choice_observers: vec![], argument: fm!{},
        consuming: true, consequences: vec![],
    })
}

fn create_action(id: &str, sig: &str) -> Action {
    Action::Create(Create {
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p(sig)), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

fn store_with(id: &str, sigs: &[&str]) -> FakeStore {
    let mut s = FakeStore::new();
    s.insert_active(id, sigs, &[]);
    s
}

// ---- check 4 ----

/// §16: a view consuming a contract this participant holds and knows archived.
#[test]
fn a_view_consuming_an_archived_contract_is_rejected_by_check_four() {
    let mut store = store_with("t", &["alice"]);
    store.archive("t");
    let err = check_view_consistency(&exercise_action("t", "alice"), &store).unwrap_err();
    assert_eq!(err.code, ReasonCode::Consistency);
}

/// §16: a view consuming a contract this participant does not hold passes by
/// tolerance. This is the vacuous case §9 names, and the test exists so the
/// vacuity is deliberate rather than discovered.
#[test]
fn a_view_consuming_a_contract_this_participant_does_not_hold_passes_check_four() {
    let store = FakeStore::new();
    assert_eq!(check_view_consistency(&exercise_action("t", "alice"), &store), Ok(()));
}

/// The shell transaction carries `Seed::ZERO`, and this is what says the callee
/// never reads it. Without this test the shell is an unexamined assumption.
#[test]
fn check_consistency_tolerant_gives_one_answer_for_two_seeds() {
    let store = store_with("t", &["alice"]);
    let mk = |s: Seed| Transaction {
        seed: s, submitters: vec![p("alice")], roots: vec![exercise_action("t", "alice")] };
    assert_eq!(check_consistency_tolerant(&mk(Seed::ZERO), &store),
               check_consistency_tolerant(&mk(seed(9)), &store));
}

/// The shell hands check 4 an empty submitter list, and this says that is safe.
#[test]
fn check_consistency_tolerant_gives_one_answer_for_two_submitter_lists() {
    let store = store_with("t", &["alice"]);
    let mk = |subs: Vec<PartyId>| Transaction {
        seed: Seed::ZERO, submitters: subs, roots: vec![exercise_action("t", "alice")] };
    assert_eq!(check_consistency_tolerant(&mk(vec![]), &store),
               check_consistency_tolerant(&mk(vec![p("bob")]), &store));
}

// ---- check 5 ----

#[test]
fn a_root_action_whose_actor_is_a_submitter_passes_check_five() {
    assert_eq!(check_view_root_authorization(&exercise_action("t", "alice"), &[p("alice")]), Ok(()));
}

#[test]
fn a_root_action_whose_actor_is_not_a_submitter_is_rejected_by_check_five() {
    let err = check_view_root_authorization(&exercise_action("t", "mallory"), &[p("alice")])
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::RootAuthorization);
}

#[test]
fn check_root_authorization_gives_one_answer_for_two_seeds() {
    let mk = |s: Seed| Transaction {
        seed: s, submitters: vec![p("alice")], roots: vec![exercise_action("t", "alice")] };
    assert_eq!(check_root_authorization(&mk(Seed::ZERO)), check_root_authorization(&mk(seed(9))));
}

// ---- the layered store ----

struct FailingStore;

impl LedgerStore for FailingStore {
    fn contract_info(&self, _id: &ContractId) -> Result<ContractInfo, StoreError> {
        Err(StoreError::Backend("the back was consulted".into()))
    }
}

/// A front hit answers alone. Without this the layering could consult the back
/// on every lookup and nothing would notice while the back happened to work.
#[test]
fn a_front_hit_does_not_consult_the_back() {
    let mut index = ContractIndex::new();
    index.insert(InputContract {
        contract_id: ContractId("t".into()), code_ref: CodeRef::new("m", "T"),
        signatories: vec![p("alice")], observers: vec![], arguments: fm!{"n" => 1i64} });
    let layered = LayeredStore { inputs: &index, store: &FailingStore };
    let info = layered.contract_info(&ContractId("t".into())).unwrap();
    assert_eq!(info.signatories, vec![p("alice")]);
}

/// A front miss reports the back's error rather than answering `Unknown`. A
/// fallback here would turn a reported fault into a wrong informee set.
#[test]
fn a_front_miss_propagates_the_backs_error() {
    let index = ContractIndex::new();
    let layered = LayeredStore { inputs: &index, store: &FailingStore };
    assert!(layered.contract_info(&ContractId("t".into())).is_err());
}

// ---- check 7 ----

// CORRECTED AFTER EXECUTION — see Correction 5. This fixture declares no plain
// informee, so every perturbation below it changes the *computed* confirmer
// count along with the declared one, and `v.threshold` is set to chase it. The
// threshold guard (`v.threshold != confirmers`) then fires first on both of
// the tests below that mean to reach the `declared != computed` comparison,
// leaving that comparison's own two branches unexercised — the failure mode
// this project's `CLAUDE.md` names: a test per outcome passing while the path
// itself writes nothing. The shipped fixture adds carol as a choice observer —
// an informee who does not confirm — so a fixture can perturb the *declared*
// set while the *computed* confirmer count, and the threshold that tracks it,
// both stay put.
/// One consuming exercise on `t`, whose signatory is alice and whose actor is
/// bob. So alice and bob both confirm, and neither is a plain informee.
fn one_exercise_view() -> View {
    View {
        core: vec![CoreAction { node_seed: seed(1), parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("t".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("bob")), choice_observers: vec![], argument: fm!{},
                consuming: true }) }],
        inputs: vec![InputContract {
            contract_id: ContractId("t".into()), code_ref: CodeRef::new("m", "T"),
            signatories: vec![p("alice")], observers: vec![], arguments: fm!{"n" => 1i64} }],
        informees: vec![
            Informee { party: p("alice"), role: Role::Confirming },
            Informee { party: p("bob"), role: Role::Confirming },
        ],
        threshold: 2,
        subviews: vec![],
    }
}

/// §16: the recipient holds no copy of `t`, and the view's inputs are what make
/// the recomputation possible.
#[test]
fn check_seven_resolves_a_target_from_the_views_inputs() {
    let v = one_exercise_view();
    let subtree = v.subtree().unwrap();
    assert_eq!(check_view_informees(&v, &subtree, &FakeStore::new()), Ok(()));
}

/// §16: a view whose declared informee set omits a party the core implies.
#[test]
fn a_declared_informee_set_missing_a_party_is_rejected_by_check_seven() {
    let mut v = one_exercise_view();
    v.informees.retain(|i| i.party != p("alice"));
    v.threshold = 1;
    let subtree = v.subtree().unwrap();
    let err = check_view_informees(&v, &subtree, &FakeStore::new()).unwrap_err();
    assert_eq!(err.code, ReasonCode::Informees);
}

/// §16: a view whose declared roles differ from the recomputed ones.
#[test]
fn a_declared_role_that_differs_from_the_recomputed_one_is_rejected_by_check_seven() {
    let mut v = one_exercise_view();
    v.informees[0].role = Role::Plain;
    v.threshold = 1;
    let subtree = v.subtree().unwrap();
    let err = check_view_informees(&v, &subtree, &FakeStore::new()).unwrap_err();
    assert_eq!(err.code, ReasonCode::Informees);
}

/// The threshold is the confirmer count, per §6.2. §10 rejects a tree that says
/// otherwise, and this is the recipient's half of the same rule.
#[test]
fn a_threshold_that_is_not_the_confirmer_count_is_rejected_by_check_seven() {
    let mut v = one_exercise_view();
    v.threshold = 1;
    let subtree = v.subtree().unwrap();
    let err = check_view_informees(&v, &subtree, &FakeStore::new()).unwrap_err();
    assert_eq!(err.code, ReasonCode::Informees);
}

/// §6.1 folds a child into its parent's core only when the role maps are equal.
/// A core holding two actions with different maps was never a legal fold, and no
/// single informee list describes it.
#[test]
fn a_core_whose_actions_disagree_about_their_roles_is_rejected_by_check_seven() {
    let mut v = one_exercise_view();
    v.core.push(CoreAction {
        node_seed: seed(2), parent: Some(Anchor { core_index: 0, position: 0 }),
        kind: match create_action("c0", "carol") {
            Action::Create(c) => CoreKind::Create(c), _ => unreachable!() } });
    let subtree = v.subtree().unwrap();
    let err = check_view_informees(&v, &subtree, &FakeStore::new()).unwrap_err();
    assert_eq!(err.code, ReasonCode::Informees);
}
```

- [ ] **Step 9: Run the tests**

Run: `cargo test -p altcanton-validation --lib reason && cargo test -p altcanton-validation --test view_checks`
Expected: PASS, 3 tests then 14 tests.

- [ ] **Step 10: Prove the tests can fail**

Six sabotages, each restored before the next:

1. In `check_view_consistency`, call `check_consistency` instead of `check_consistency_tolerant`.
   Confirm `a_view_consuming_a_contract_this_participant_does_not_hold_passes_check_four` reddens
   alone. **This is the sabotage that proves tolerance is deliberate.**
2. Give `check_view_consistency` the layered store instead of the participant's store. Confirm
   `a_view_consuming_an_archived_contract_is_rejected_by_check_four` reddens, which is the reason
   the doc comment forbids it. Note that this needs the function signature to change, so restore it
   carefully.
3. In `LayeredStore::contract_info`, make the `Some(_)` arm call `self.store.contract_info(id)`.
   Confirm `a_front_hit_does_not_consult_the_back` reddens alone.
4. In `LayeredStore::contract_info`, make the `None` arm return `Ok(ContractInfo { status:
   Unknown, signatories: vec![], observers: vec![] })`. Confirm `a_front_miss_propagates_the_backs_error`
   reddens alone.
5. In `check_view_informees`, delete the `declared != computed` comparison. Confirm
   `a_declared_informee_set_missing_a_party_is_rejected_by_check_seven` and
   `a_declared_role_that_differs_from_the_recomputed_one_is_rejected_by_check_seven` redden, and the
   threshold test stays green.
6. In `check_view_informees`, delete the role-map disagreement arm. Confirm
   `a_core_whose_actions_disagree_about_their_roles_is_rejected_by_check_seven` reddens alone.

**Sabotage 5 is the one that separates two paths through one error code.** Both tests raise
`Informees`, and a single test would leave one of the two comparisons unexercised — the fault
Correction 2 of branch one's plan found three times.

CORRECTED AFTER EXECUTION — see Correction 5. Sabotage 5 as measured against this plan's own
`one_exercise_view` reddens **neither** named test — as predicted above, the threshold guard fires
first on both, before the comparison is ever reached. That measurement is what forced carol into
the fixture; with her present, sabotage 5 reddens the two tests as this row always claimed to.
Three of `check_view_informees`' `return Err`/`map_err` branches had no test at all — the
`action_roles` propagation, the empty-core case, and the duplicate-declared-party case — and the
shipped file gives each its own test.

- [ ] **Step 11: Run the crate whole, lint and commit**

Run: `cargo test -p altcanton-validation`
Expected: PASS. Record the count.
Run: `cargo clippy -p altcanton-validation --all-targets -- -D warnings`
Expected: exit 0.

```bash
git add crates/altcanton-validation/src/reason.rs crates/altcanton-validation/src/checks.rs \
        crates/altcanton-validation/tests/view_checks.rs crates/altcanton-validation/src/projection.rs \
        crates/altcanton-validation/src/decompose.rs crates/altcanton-validation/src/view.rs \
        crates/altcanton-validation/src/lib.rs
git commit -m "Check a view's consistency, its root authority and its informees"
```

---

## Task 6: §9's check 6, grounding

**Files:**
- Create: `crates/altcanton-validation/src/grounding.rs`
- Create: `crates/altcanton-validation/tests/grounding.rs`
- Modify: `crates/altcanton-validation/src/lib.rs`

**Interfaces:**
- Consumes: `action_confirmers` (`projection.rs:93`); `index_local_stakeholders`, `LocalIndex` and
  `LocalStakeholders`, **which Task 5 Step 2 widens to `pub`** — this task does not compile without
  that; `CoreKind::as_bare_action` and `LayeredStore` (Task 5); `ViewEnvelope` and `TopView`
  (Task 4); `ViewRejection` (Task 5).
- Produces:
  - `pub fn check_envelope_grounding(env: &ViewEnvelope, hosted: &BTreeSet<PartyId>, store: &dyn LedgerStore) -> Result<(), ViewRejection>`
  - `pub fn required_authorizers(action: &Action) -> Vec<PartyId>`
  - `pub fn scope_increment(action: &Action, store: &dyn LedgerStore, locals: &LocalIndex) -> Result<Vec<PartyId>, StoreError>`

**Check 6 runs on views the recipient holds in full, and never on a spine step.** Finding 3 above
gives the reason: a step carries `informee_hash`, and nothing reads a party out of a hash. The
grounding witnesses are therefore the view's own core ancestors and its **held ancestor chain**, both
of which the recipient has in full.

**A held ancestor chain is exactly the enclosing views.** §6.5 delivers a maximal view with every
subview below it, so a view that is not a top has its whole ancestor chain held. **A non-ancestor
view can never ground**, and it cannot even be reached: the walk carries the chain rather than
searching every view the recipient holds. The sibling-authority test below is what pins that, and it
would redden the day somebody replaces the chain with a search.

**A top view's own cross-view witnesses are conceded, and §18.6 bounds the concession.** A required
authorizer `q` of a top view's topmost action, needing a cross-view witness, confirms some ancestor
exercise `e`. §18.6 gives `q ∈ C(view(e))`, so §6.5 delivers `view(e)` to whichever participant hosts
`q`, and the view is not a top there. So the concession reaches only parties this participant does
not host. **The check therefore rejects for a hosted party and concedes for one it does not host**,
and both directions get a test.

- [ ] **Step 1: Write the module**

Create `crates/altcanton-validation/src/grounding.rs`:

```rust
//! §9's check 6: every required authorizer of every core action is grounded.
//!
//! A party is grounded when it is a submitter, or when it confirms a strict
//! action-ancestor of the action it authorizes. §18 proves this is the inductive
//! step that Layer 1's whole-transaction authorization gives, restricted to what
//! one participant can see.
//!
//! The check quantifies over **required authorizers** and not over confirming
//! parties. The two differ by the target's signatories, which an exercise adds
//! to the child scope precisely because they are not in the parent's. A check
//! over confirming parties would reject almost every nested exercise, and
//! `a_nested_exercise_whose_target_signatory_is_not_in_scope_is_accepted` is the
//! test that says so.

use crate::projection::{action_confirmers, index_local_stakeholders, LocalIndex};
use crate::reason::{ReasonCode, ViewRejection};
use crate::store::{LedgerStore, StoreError};
use crate::spine::{TopView, ViewEnvelope};
use crate::view::{ContractIndex, View};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{PartyId, Seed};
use std::collections::BTreeSet;

/// The parties an action needs authority from: a create's signatories, an
/// exercise's or a fetch's actors. This is `check_root_authorization`'s rule
/// (`partial.rs:17`) and `authorize`'s (`authorization.rs:45`), stated once for
/// one action.
pub fn required_authorizers(action: &Action) -> Vec<PartyId> {
    match action {
        Action::Create(c) => c.signatories.to_vec(),
        Action::Exercise(ex) => ex.actors.to_vec(),
        Action::Fetch(f) => f.actors.to_vec(),
    }
}

/// What descending into an exercise adds to the authorization scope: the
/// target's signatories, and the actors. `authorization.rs:50` opens that
/// block, and its two `extend` calls are the lines below it. §18.3's
/// identity says this equals that exercise's view's confirming parties, and
/// `action_confirmers` computes the same two sets for an exercise.
///
/// It exists as its own function so §18.3's test asserts the two **sets**
/// rather than an outcome. An outcome test stays green while the theorem's
/// load-bearing step drifts.
pub fn scope_increment(action: &Action, store: &dyn LedgerStore, locals: &LocalIndex)
    -> Result<Vec<PartyId>, StoreError>
{
    match action {
        Action::Exercise(_) => action_confirmers(action, store, locals),
        _ => Ok(Vec::new()),
    }
}

/// §9's check 6 over one envelope. Every top, and every view below it.
///
/// **It reads `submitters` and the views, and never a spine step.** The whole
/// envelope is the argument because a caller holds one, and because narrowing
/// it would hide that the spine is deliberately unused here. `check_inclusion`
/// is what makes the nesting trustworthy, and this walks the nesting.
pub fn check_envelope_grounding(env: &ViewEnvelope, hosted: &BTreeSet<PartyId>,
    store: &dyn LedgerStore) -> Result<(), ViewRejection>
{
    for top in &env.tops {
        check_top(top, &env.submitters, hosted, store)?;
    }
    Ok(())
}

fn check_top(top: &TopView, submitters: &[PartyId], hosted: &BTreeSet<PartyId>,
    store: &dyn LedgerStore) -> Result<(), ViewRejection>
{
    // A top view's ancestors sit outside this participant, so the chain starts
    // empty. Every view below it inherits a chain that is held in full.
    check_view(&top.view, &[], submitters, hosted, store)
}

fn check_view(v: &View, held_ancestors: &[&View], submitters: &[PartyId],
    hosted: &BTreeSet<PartyId>, store: &dyn LedgerStore) -> Result<(), ViewRejection>
{
    let subtree = v.subtree().map_err(|e| ViewRejection::new(
        ReasonCode::Conformance, format!("{e:?}")))?;
    let mut index = ContractIndex::new();
    for c in v.inputs_deep() { index.insert(c); }
    let layered = crate::checks::LayeredStore { inputs: &index, store };
    let locals = index_local_stakeholders(&Transaction {
        seed: Seed::ZERO, submitters: Vec::new(), roots: vec![subtree] });

    let submitter_set: BTreeSet<&PartyId> = submitters.iter().collect();
    // Every party that confirms some held ancestor view. Check 7 has already
    // proved a view's declared informees equal its recomputed ones, so reading
    // the declaration here reads a checked value.
    let mut from_ancestors: BTreeSet<&PartyId> = BTreeSet::new();
    for a in held_ancestors {
        for i in &a.informees {
            if i.role == crate::view::Role::Confirming { from_ancestors.insert(&i.party); }
        }
    }

    for (i, action) in v.core.iter().enumerate() {
        let bare = action.kind.as_bare_action();
        // The strict action-ancestors of this core action, inside this core.
        let mut from_core: BTreeSet<PartyId> = BTreeSet::new();
        let mut at = action.parent;
        while let Some(anchor) = at {
            // CORRECTED AFTER EXECUTION — see Correction 6. This guard is
            // unreachable: `v.subtree()` above already rejects any parent
            // anchor with `core_index >= v.core.len()`, so `.get` here cannot
            // miss. It stays a `ViewRejection` rather than an `.expect()`
            // because this function reads attacker-influenced data, and it
            // becomes live the day a caller reaches this loop without having
            // reassembled the view first — the shipped code carries this
            // comment in place of a deletion.
            let parent = v.core.get(anchor.core_index).ok_or_else(|| ViewRejection::new(
                ReasonCode::Conformance,
                format!("core action {i} anchors to {} which this view does not hold",
                    anchor.core_index)))?;
            for p in action_confirmers(&parent.kind.as_bare_action(), &layered, &locals)
                .map_err(|e| ViewRejection::new(ReasonCode::Grounding, e.to_string()))? {
                from_core.insert(p);
            }
            at = parent.parent;
        }

        for q in required_authorizers(&bare) {
            if submitter_set.contains(&q) { continue; }
            if from_core.contains(&q) { continue; }
            if from_ancestors.contains(&q) { continue; }
            // §18.6 bounds this. A party this participant does not host is
            // grounded, if at all, in a view delivered to the participant that
            // does host it. Nothing here can see that view, and nothing here
            // votes for that party either.
            if !hosted.contains(&q) { continue; }
            return Err(ViewRejection::new(ReasonCode::Grounding, format!(
                "core action {i} needs authority from {}, which is neither a submitter nor a \
                 confirmer of any ancestor this participant holds", q.0)));
        }
    }

    let mut below = held_ancestors.to_vec();
    below.push(v);
    for s in &v.subviews {
        check_view(&s.view, &below, submitters, hosted, store)?;
    }
    Ok(())
}
```

- [ ] **Step 2: Declare the module and export it**

In `crates/altcanton-validation/src/lib.rs`, add `pub mod grounding;` in module order, and:

```rust
pub use grounding::{check_envelope_grounding, required_authorizers, scope_increment};
```

- [ ] **Step 3: Write the tests**

Create `crates/altcanton-validation/tests/grounding.rs`. Nine tests. **The fixture is written down
beside each test**, because branch one's Correction 2 found three code paths that no fixture reached.

```rust
//! §9's check 6, both polarities, and §18.3's set identity.

use altcanton_model::transaction::{Action, Create, Exercise};
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_testkit::FakeStore;
use altcanton_validation::grounding::{check_envelope_grounding, required_authorizers,
    scope_increment};
use altcanton_validation::projection::index_local_stakeholders;
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::spine::{check_inclusion, envelope_for};
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee,
    InputContract, Role, Subview, View};
use std::collections::BTreeSet;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }
fn set(names: &[&str]) -> BTreeSet<PartyId> { names.iter().map(|n| p(n)).collect() }

fn input(id: &str, sig: &str) -> InputContract {
    InputContract {
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: vec![p(sig)], observers: vec![], arguments: fm!{"n" => 1i64},
    }
}

fn ex_kind(target: &str, actor: &str) -> CoreKind {
    CoreKind::Exercise(CoreExercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p(actor)), choice_observers: vec![], argument: fm!{},
        consuming: false,
    })
}

fn create_kind(id: &str, sig: &str) -> CoreKind {
    CoreKind::Create(Create {
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p(sig)), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

/// **Fixture A.** One root view: alice exercises `t`, whose signatory is alice.
/// A create by bob hangs below it as a subview, because bob's role map differs.
/// Bob is a confirming informee of the subview and of nothing above it, so bob
/// is grounded only by the ancestor view — which the recipient holds in full.
fn nested() -> Vec<View> {
    vec![View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: ex_kind("t", "alice") }],
        inputs: vec![input("t", "alice")],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction { node_seed: seed(2), parent: None,
                    kind: create_kind("c0", "bob") }],
                inputs: vec![],
                informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                threshold: 1,
                subviews: vec![],
            },
        }],
    }]
}

/// The positive case, and §16 says it is the one that catches a check 6 that is
/// too strict. Bob signs the nested create and bob is not a submitter. Bob is
/// grounded because the ancestor view confirms bob, and this recipient holds
/// that view in full.
///
/// Read `a_nested_create_by_a_non_submitter_is_rejected_when_ungrounded` beside
/// it. The two fixtures differ in one line: whether the ancestor view lists bob
/// as a confirming informee.
#[test]
fn a_nested_action_grounded_by_its_ancestor_view_is_accepted() {
    let mut roots = nested();
    // Alice's exercise confirms alice and bob, which is what grounds bob below.
    roots[0].informees.push(Informee { party: p("bob"), role: Role::Confirming });
    roots[0].threshold = 2;
    let env = envelope_for(&roots, &[p("alice")], &set(&["alice", "bob"]));
    assert_eq!(check_inclusion(&env), Ok(()));
    assert_eq!(check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new()), Ok(()));
}

/// §16: a party ungrounded at the view it is asked to confirm. Bob signs the
/// nested create, bob is not a submitter, and no ancestor this participant holds
/// confirms bob.
#[test]
fn a_nested_create_by_a_non_submitter_is_rejected_when_ungrounded() {
    let env = envelope_for(&nested(), &[p("alice")], &set(&["alice", "bob"]));
    let err = check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new())
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// The concession Finding 3 names, in the direction that must pass. The same
/// ungrounded fixture, checked by a participant that does not host bob. Nothing
/// here can see bob's grounding view and nothing here votes for bob.
#[test]
fn an_ungrounded_party_this_participant_does_not_host_is_conceded() {
    let env = envelope_for(&nested(), &[p("alice")], &set(&["alice"]));
    assert_eq!(check_envelope_grounding(&env, &set(&["alice"]), &FakeStore::new()), Ok(()));
}

/// A submitter needs no ancestor at all. This is check 5's base case, seen from
/// check 6's side.
#[test]
fn a_required_authorizer_that_is_a_submitter_is_grounded() {
    let env = envelope_for(&nested(), &[p("alice"), p("bob")], &set(&["alice", "bob"]));
    assert_eq!(check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new()), Ok(()));
}

/// **Fixture B.** One view whose core holds two actions: alice's exercise on
/// `t`, and bob's create folded under it. The fold means bob's grounding witness
/// is inside the same core, which is the intra-core half §6.3's eighth item
/// carries.
fn folded() -> Vec<View> {
    vec![View {
        core: vec![
            CoreAction { node_seed: seed(1), parent: None, kind: ex_kind("t", "bob") },
            CoreAction { node_seed: seed(2), parent: Some(Anchor { core_index: 0, position: 0 }),
                kind: create_kind("c0", "carol") },
        ],
        inputs: vec![input("t", "carol")],
        informees: vec![
            Informee { party: p("bob"), role: Role::Confirming },
            Informee { party: p("carol"), role: Role::Confirming },
        ],
        threshold: 2,
        subviews: vec![],
    }]
}

/// Carol signs the folded create. Carol is not a submitter. Carol confirms the
/// exercise above it, because carol signs its target — and that exercise is a
/// strict action-ancestor **inside the same core**. §9: "An ancestor folded into
/// `v`'s own core counts."
#[test]
fn a_witness_folded_into_the_same_core_grounds_the_action_below_it() {
    let env = envelope_for(&folded(), &[p("bob")], &set(&["bob", "carol"]));
    assert_eq!(check_envelope_grounding(&env, &set(&["bob", "carol"]), &FakeStore::new()), Ok(()));
}

/// The same fixture with the target's signatory changed, so carol confirms
/// nothing above the create. The intra-core witness disappears and the check
/// rejects. Without this test the arm above passes for the wrong reason.
#[test]
fn a_core_whose_ancestor_does_not_confirm_the_party_below_it_is_rejected() {
    let mut roots = folded();
    roots[0].inputs = vec![input("t", "dave")];
    let env = envelope_for(&roots, &[p("bob")], &set(&["bob", "carol"]));
    let err = check_envelope_grounding(&env, &set(&["bob", "carol"]), &FakeStore::new())
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// §16: a view that is not an ancestor must not ground a party. Two disjoint
/// root views reach this participant as two tops. Bob confirms the first. The
/// second holds bob's ungrounded create, and the first is not its ancestor.
///
/// **This is the sibling-authority attack.** The implementation carries a held
/// ancestor chain rather than searching every view the recipient holds, so a
/// sibling is never a candidate. The day somebody replaces the chain with a
/// search, this test is what reddens.
#[test]
fn a_sibling_branch_does_not_ground_a_party() {
    let mut roots = nested();
    roots.push(View {
        core: vec![CoreAction { node_seed: seed(5), parent: None, kind: ex_kind("u", "alice") }],
        inputs: vec![input("u", "alice")],
        informees: vec![
            Informee { party: p("alice"), role: Role::Confirming },
            Informee { party: p("bob"), role: Role::Confirming },
        ],
        threshold: 2,
        subviews: vec![],
    });
    let env = envelope_for(&roots, &[p("alice")], &set(&["alice", "bob"]));
    let err = check_envelope_grounding(&env, &set(&["alice", "bob"]), &FakeStore::new())
        .unwrap_err();
    assert_eq!(err.code, ReasonCode::Grounding);
}

/// §16 and §18.3: the identity the whole argument stands on. An exercise's
/// scope increment equals its own view's confirming parties. **The test asserts
/// the two sets and not an outcome**, so it turns red when somebody edits §6.2
/// or `authorization.rs:50`.
#[test]
fn an_exercises_scope_increment_equals_its_views_confirming_parties() {
    let roots = folded();
    let v = &roots[0];
    let mut index = altcanton_validation::view::ContractIndex::new();
    for c in v.inputs_deep() { index.insert(c); }
    let subtree = v.subtree().unwrap();
    let locals = index_local_stakeholders(&altcanton_model::transaction::Transaction {
        seed: Seed::ZERO, submitters: Vec::new(), roots: vec![subtree] });

    let exercise = v.core[0].kind.as_bare_action();
    let increment: BTreeSet<PartyId> =
        scope_increment(&exercise, &index, &locals).unwrap().into_iter().collect();
    let confirming: BTreeSet<PartyId> = v.informees.iter()
        .filter(|i| i.role == Role::Confirming).map(|i| i.party.clone()).collect();
    assert_eq!(increment, confirming);
}

/// §9: check 6 quantifies over required authorizers and not over confirming
/// parties. An exercise requires its actors, and its target's signatories
/// confirm without being required. A check over confirming parties would demand
/// authority the model never asks for.
#[test]
fn required_authorizers_are_the_actors_and_not_the_target_signatories() {
    let ex = Action::Exercise(Exercise {
        target: ContractId("t".into()), choice: "Do".into(),
        actors: NonEmpty::one(p("bob")), choice_observers: vec![], argument: fm!{},
        consuming: false, consequences: vec![] });
    assert_eq!(required_authorizers(&ex), vec![p("bob")]);
}
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p altcanton-validation --test grounding`
Expected: PASS, 9 tests.

**If `a_nested_action_grounded_by_its_ancestor_view_is_accepted` fails, read the fixture before the
code.** The role maps decide what `envelope_for` selects and what the ancestor confirms, and a
fixture that folds where it meant to split proves nothing.

- [ ] **Step 5: Prove the tests can fail**

Five sabotages, each restored before the next. **Each must redden only its own test.**

1. Delete the `if from_ancestors.contains(&q) { continue; }` arm. Confirm
   `a_nested_action_grounded_by_its_ancestor_view_is_accepted` reddens alone.
2. Delete the `if from_core.contains(&q) { continue; }` arm. Confirm
   `a_witness_folded_into_the_same_core_grounds_the_action_below_it` reddens alone.
3. Delete the `if submitter_set.contains(&q) { continue; }` arm.
   CORRECTED AFTER EXECUTION — see Correction 6. Confirm the four tests exercising a root-level
   action redden, not one, because the submitter arm is checked first of the four `continue` arms
   and a root-level action has no later arm to redden instead.
   Confirm `a_required_authorizer_that_is_a_submitter_is_grounded` reddens alone.
4. Delete the `if !hosted.contains(&q) { continue; }` arm. Confirm
   `an_ungrounded_party_this_participant_does_not_host_is_conceded` reddens alone. **This one is
   Finding 3's accept**, and one test is its only guard.
5. Replace the held ancestor chain with a search. Give `check_view` a temporary parameter
   carrying every other top view in the envelope, and extend `from_ancestors` with those views'
   confirming informees. Confirm `a_sibling_branch_does_not_ground_a_party` reddens and
   `a_nested_create_by_a_non_submitter_is_rejected_when_ungrounded` stays green. **This pair is the
   only thing that separates the chain from a search**, and without it the sibling test passes for
   the reason its neighbour already covers. It is the one sabotage here that needs scaffolding, and
   it is worth the scaffolding.
6. CORRECTED AFTER EXECUTION — see Correction 6. `required_authorizers` takes only a bare `Action`,
   with no view or ancestor chain in scope, so it cannot itself return `action_confirmers`' answer.
   The sabotage is applied at `check_view`'s call site instead, substituting the confirming-party
   computation for the plain authorizer computation at the one place both are in scope.
   Change `required_authorizers` for an exercise to return `action_confirmers`' answer instead.
   Confirm `required_authorizers_are_the_actors_and_not_the_target_signatories` reddens, and note
   which grounding tests move. §9 predicts a check over confirming parties rejects almost every
   nested exercise, and this sabotage is where that prediction is either confirmed or corrected.

- [ ] **Step 6: Walk the new branches and name a test for each**

Before committing, list every branch this task added: the four `continue` arms, the
`ParentAnchorOutOfRange` path in `check_view`, the `Action::Exercise` and default arms of
`scope_increment`, and the three arms of `required_authorizers`. **Name the test that reaches each,
and report any with none.** Branch one needed a reviewer to find this class three times, and the one
task that asked the question up front found its own gaps before review.

- [ ] **Step 7: Lint and commit**

Run: `cargo clippy -p altcanton-validation --all-targets -- -D warnings`
Expected: exit 0.

```bash
git add crates/altcanton-validation/src/grounding.rs crates/altcanton-validation/tests/grounding.rs \
        crates/altcanton-validation/src/lib.rs
git commit -m "Ground a nested action against an ancestor the recipient holds"
```

---

## Task 7: The lock registry, and §9's check 8

**Files:**
- Create: `crates/altcanton-validation/src/locks.rs`
- Modify: `crates/altcanton-validation/src/lib.rs`

**Interfaces:**
- Consumes: `Hash` (Task 3), `View`, `LedgerStore`, `ViewRejection` (Task 5).
- Produces:
  - `pub struct LockRegistry`
  - `pub fn LockRegistry::take(&mut self, root: Hash, contracts: Vec<ContractId>) -> Result<(), ViewRejection>`
  - `pub fn LockRegistry::release(&mut self, root: Hash)`
  - `pub fn LockRegistry::holder(&self, id: &ContractId) -> Option<Hash>`
  - `pub fn LockRegistry::is_pending(&self, root: Hash) -> bool`
  - `pub fn consumed_and_held(v: &View, store: &dyn LedgerStore) -> Result<Vec<ContractId>, StoreError>`
  - `pub fn check_view_conflict(v: &View, locks: &LockRegistry, root: Hash, store: &dyn LedgerStore) -> Result<(), ViewRejection>`

**Check 8 reads in-flight state and check 4 reads committed state.** §9 keeps them apart because
their reason codes must, and because `check_consistency_tolerant` knows nothing about locks.

**§11 owns the lock and branch three wires it into the apply loop.** Branch two builds the registry
and the check that reads it. Nothing takes a lock in a running process yet.

- [ ] **Step 1: Write the module and its tests**

Create `crates/altcanton-validation/src/locks.rs`:

```rust
//! §11's in-flight locks, and §9's check 8, which reads them.
//!
//! Pending state and locks live in memory, keyed by root hash. Delivery is
//! live-only, so a restart already loses everything in flight, and persisting
//! this buys nothing until durable catch-up exists.
//!
//! A lock covers each contract the transaction consumes **and this participant
//! holds**. Locking is what makes a verdict mean something: without it two
//! conflicting requests both confirm, and the conflict appears only after the
//! mediator has approved one.

use crate::hash::Hash;
use crate::reason::{ReasonCode, ViewRejection};
use crate::store::{ContractStatus, LedgerStore, StoreError};
use crate::view::{CoreKind, View};
use altcanton_model::ContractId;
use std::collections::BTreeMap;

#[derive(Default, Debug)]
pub struct LockRegistry {
    /// Contract id to the root hash holding it.
    held: BTreeMap<ContractId, Hash>,
    /// Every root hash with state in flight, including one that locked nothing.
    pending: BTreeMap<Hash, Vec<ContractId>>,
}

impl LockRegistry {
    pub fn new() -> LockRegistry { LockRegistry::default() }

    pub fn holder(&self, id: &ContractId) -> Option<Hash> { self.held.get(id).copied() }

    pub fn is_pending(&self, root: Hash) -> bool { self.pending.contains_key(&root) }

    /// Take the locks for one request. **A root hash already pending is
    /// rejected rather than overwritten**, per §11: two in-flight requests can
    /// share a root hash, because §6.6 makes it content-addressed and a
    /// submitter that reuses its seed on the same commands produces it twice.
    /// Issue #54 holds the command id that would give a submitter a better
    /// answer than a rejection.
    ///
    /// A failure takes nothing. The first request's state is untouched.
    pub fn take(&mut self, root: Hash, contracts: Vec<ContractId>) -> Result<(), ViewRejection> {
        if self.pending.contains_key(&root) {
            return Err(ViewRejection::new(ReasonCode::DuplicateRequest,
                format!("root {root} is already in flight on this participant")));
        }
        for id in &contracts {
            if let Some(other) = self.held.get(id) {
                return Err(ViewRejection::new(ReasonCode::Conflict,
                    format!("contract {} is locked by root {other}", id.0)));
            }
        }
        for id in &contracts { self.held.insert(id.clone(), root); }
        self.pending.insert(root, contracts);
        Ok(())
    }

    /// Release one request's locks, whichever way its verdict went.
    pub fn release(&mut self, root: Hash) {
        if let Some(contracts) = self.pending.remove(&root) {
            for id in contracts { self.held.remove(&id); }
        }
    }
}

/// The contracts this view's subtree consumes and this participant holds. §11
/// draws the second half: a contract the store does not hold cannot be locked,
/// because nothing here can tell whether another request already consumed it.
pub fn consumed_and_held(v: &View, store: &dyn LedgerStore)
    -> Result<Vec<ContractId>, StoreError>
{
    let mut out = Vec::new();
    collect_consumed(v, &mut out);
    let mut kept = Vec::new();
    for id in out {
        if store.contract_info(&id)?.status != ContractStatus::Unknown { kept.push(id); }
    }
    Ok(kept)
}

// CORRECTED AFTER EXECUTION — see Correction 7. The nested `if let ... { if
// ex.consuming { ... } }` below is a `collapsible_if` under this workspace's
// clippy configuration. The shipped code writes one let-chain instead:
// `if let CoreKind::Exercise(ex) = &a.kind && ex.consuming { ... }`.
fn collect_consumed(v: &View, out: &mut Vec<ContractId>) {
    for a in &v.core {
        if let CoreKind::Exercise(ex) = &a.kind {
            if ex.consuming { out.push(ex.target.clone()); }
        }
    }
    for s in &v.subviews { collect_consumed(&s.view, out); }
}

/// §9's check 8. Reject a view consuming a contract this participant has already
/// locked for another request in flight, under its own reason code.
pub fn check_view_conflict(v: &View, locks: &LockRegistry, root: Hash, store: &dyn LedgerStore)
    -> Result<(), ViewRejection>
{
    for id in consumed_and_held(v, store)
        .map_err(|e| ViewRejection::new(ReasonCode::Conflict, e.to_string()))?
    {
        match locks.holder(&id) {
            Some(other) if other != root => return Err(ViewRejection::new(ReasonCode::Conflict,
                format!("contract {} is locked by root {other}", id.0))),
            _ => {}
        }
    }
    Ok(())
}

// CORRECTED AFTER EXECUTION — see Correction 7. `use altcanton_testkit::FakeStore;`
// below does not compile in this crate's own `--lib` unit tests.
// `altcanton-testkit` is a dev-dependency of `altcanton-validation` that
// itself depends on `altcanton-validation`, so cargo builds two distinct
// copies of this crate — the one under test and the one `altcanton-testkit`
// links against — and a `FakeStore: LedgerStore` impl compiled against the
// second copy does not satisfy the first copy's `LedgerStore` trait. An
// integration test under `tests/`, a separate compilation unit, escapes the
// cycle; `consistency.rs`'s own `mod tests` already takes that way out with a
// local fake. The shipped module writes a second local `FakeStore` here
// instead of importing the shared one.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{Anchor, CoreAction, CoreExercise, Informee, Role, Subview};
    use altcanton_model::{fm, ContractId, NonEmpty, PartyId, Seed};
    use altcanton_testkit::FakeStore;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }
    fn h(b: u8) -> Hash { Hash([b; 32]) }
    fn cid(s: &str) -> ContractId { ContractId(s.into()) }

    fn consuming(target: &str) -> CoreKind {
        CoreKind::Exercise(CoreExercise {
            target: cid(target), choice: "Do".into(), actors: NonEmpty::one(p("alice")),
            choice_observers: vec![], argument: fm!{}, consuming: true,
        })
    }

    fn view_consuming(target: &str) -> View {
        View {
            core: vec![CoreAction { node_seed: Seed::ZERO, parent: None, kind: consuming(target) }],
            inputs: vec![],
            informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
            threshold: 1,
            subviews: vec![],
        }
    }

    fn store_with(ids: &[&str]) -> FakeStore {
        let mut s = FakeStore::new();
        for id in ids { s.insert_active(id, &["alice"], &[]); }
        s
    }

    /// §16: a second request consuming a contract locked by a first, rejected by
    /// check 8 under its own reason code.
    #[test]
    fn a_second_request_consuming_a_locked_contract_is_rejected() {
        let store = store_with(&["t"]);
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        let err = check_view_conflict(&view_consuming("t"), &locks, h(2), &store).unwrap_err();
        assert_eq!(err.code, ReasonCode::Conflict);
    }

    /// §16 asks for this explicitly: the rejection comes from check 8 and not
    /// from check 4. Check 4 sees an active contract and passes, so a single
    /// "it was rejected" assertion would not tell the two apart.
    #[test]
    fn check_four_passes_the_view_that_check_eight_rejects() {
        use crate::checks::check_view_consistency;
        let store = store_with(&["t"]);
        let v = view_consuming("t");
        let subtree = v.subtree().unwrap();
        assert_eq!(check_view_consistency(&subtree, &store), Ok(()));
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        assert!(check_view_conflict(&v, &locks, h(2), &store).is_err());
    }

    /// A request does not conflict with its own locks. Without this the check
    /// would reject every view of the request that took them.
    #[test]
    fn a_request_does_not_conflict_with_the_locks_it_holds_itself() {
        let store = store_with(&["t"]);
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        assert_eq!(check_view_conflict(&view_consuming("t"), &locks, h(1), &store), Ok(()));
    }

    /// §16: a contract locked only by a view this participant rejected is free
    /// for a second request. §11 locks for the views it would apply, so the
    /// discarded view's contract never enters the registry.
    #[test]
    fn a_contract_a_rejected_view_would_have_locked_stays_free() {
        let store = store_with(&["t", "u"]);
        let mut locks = LockRegistry::new();
        // The first request kept only the view consuming `t`.
        locks.take(h(1), vec![cid("t")]).unwrap();
        assert_eq!(check_view_conflict(&view_consuming("u"), &locks, h(2), &store), Ok(()));
    }

    #[test]
    fn releasing_a_root_frees_every_contract_it_held() {
        let store = store_with(&["t"]);
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        locks.release(h(1));
        assert_eq!(locks.holder(&cid("t")), None);
        assert!(!locks.is_pending(h(1)));
        assert_eq!(check_view_conflict(&view_consuming("t"), &locks, h(2), &store), Ok(()));
    }

    /// §11's pending-key collision, under its own reason code.
    #[test]
    fn a_second_request_under_a_pending_root_hash_is_rejected() {
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        let err = locks.take(h(1), vec![cid("u")]).unwrap_err();
        assert_eq!(err.code, ReasonCode::DuplicateRequest);
    }

    /// §16: the duplicate must not disturb the first request's pending state.
    #[test]
    fn a_rejected_duplicate_leaves_the_first_requests_state_alone() {
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        let _ = locks.take(h(1), vec![cid("u")]);
        assert_eq!(locks.holder(&cid("t")), Some(h(1)));
        assert_eq!(locks.holder(&cid("u")), None);
    }

    /// A conflicting `take` must leave nothing behind either, or a rejected
    /// request would hold the locks it never got.
    #[test]
    fn a_conflicting_take_locks_nothing_at_all() {
        let mut locks = LockRegistry::new();
        locks.take(h(1), vec![cid("t")]).unwrap();
        let err = locks.take(h(2), vec![cid("u"), cid("t")]).unwrap_err();
        assert_eq!(err.code, ReasonCode::Conflict);
        assert_eq!(locks.holder(&cid("u")), None);
        assert!(!locks.is_pending(h(2)));
    }

    /// §11: a lock covers a consumed contract this participant holds. One it
    /// does not hold is not lockable, because nothing here can tell whether
    /// another request already consumed it.
    #[test]
    fn a_contract_this_participant_does_not_hold_is_not_locked() {
        let store = FakeStore::new();
        assert_eq!(consumed_and_held(&view_consuming("t"), &store).unwrap(), Vec::new());
    }

    #[test]
    fn a_non_consuming_exercise_locks_nothing() {
        let store = store_with(&["t"]);
        let mut v = view_consuming("t");
        v.core[0].kind = CoreKind::Exercise(CoreExercise {
            target: cid("t"), choice: "Do".into(), actors: NonEmpty::one(p("alice")),
            choice_observers: vec![], argument: fm!{}, consuming: false });
        assert_eq!(consumed_and_held(&v, &store).unwrap(), Vec::new());
    }

    /// A subview's consuming exercise locks too. The recipient applies the whole
    /// subtree, so a lock that stopped at the core would miss what it applies.
    #[test]
    fn a_subviews_consuming_exercise_is_locked_with_its_parents() {
        let store = store_with(&["t", "u"]);
        let mut v = view_consuming("t");
        v.subviews.push(Subview {
            anchor: Anchor { core_index: 0, position: 0 }, view: view_consuming("u") });
        let mut held = consumed_and_held(&v, &store).unwrap();
        held.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(held, vec![cid("t"), cid("u")]);
    }
}
```

- [ ] **Step 2: Declare the module and export it**

In `crates/altcanton-validation/src/lib.rs`, add `pub mod locks;` in module order, and:

```rust
pub use locks::{check_view_conflict, consumed_and_held, LockRegistry};
```

- [ ] **Step 3: Run the tests**

Run: `cargo test -p altcanton-validation --lib locks`
Expected: PASS, 11 tests.

- [ ] **Step 4: Prove the tests can fail**

Five sabotages, each restored before the next:

1. In `check_view_conflict`, drop the `other != root` guard so any holder conflicts. Confirm
   `a_request_does_not_conflict_with_the_locks_it_holds_itself` reddens alone.
2. In `take`, insert into `held` before checking for a conflict. Confirm
   `a_conflicting_take_locks_nothing_at_all` reddens alone.
3. In `take`, replace the pending check with an overwrite. Confirm
   `a_second_request_under_a_pending_root_hash_is_rejected` and
   `a_rejected_duplicate_leaves_the_first_requests_state_alone` redden.
4. In `consumed_and_held`, drop the `status != Unknown` filter. Confirm
   `a_contract_this_participant_does_not_hold_is_not_locked` reddens alone.
5. In `collect_consumed`, stop recursing into subviews. Confirm
   `a_subviews_consuming_exercise_is_locked_with_its_parents` reddens alone. **This is branch one's
   recurring defect in its own shape**: without the test, one fixture with no subview would leave
   the recursion unexercised.

- [ ] **Step 5: Lint and commit**

Run: `cargo clippy -p altcanton-validation --all-targets -- -D warnings`
Expected: exit 0.

```bash
git add crates/altcanton-validation/src/locks.rs crates/altcanton-validation/src/lib.rs
git commit -m "Lock what a request would consume, and reject a conflict"
```

---

## Task 8: The informee tree, and the mediator's shape and answerability checks

**Files:**
- Create: `crates/altcanton-validation/src/informee.rs`
- Create: `crates/altcanton-sync/src/mediator.rs`
- Create: `crates/altcanton-sync/tests/mediator_tree.rs`
- Modify: `crates/altcanton-validation/src/lib.rs`, `crates/altcanton-sync/src/lib.rs`,
  `crates/altcanton-sync/Cargo.toml`

**Interfaces:**
- Consumes: `Hash`, `field_hashes`, `informee_hash`, `submitters_hash`, `root_hash_from_parts`,
  `subview_hashes`, `view_hash`, `view_hash_from_parts` (Task 3); `View`, `Informee`, `Role`;
  `ReasonCode`, `ViewRejection` (Task 5).
- Produces:
  - `pub struct InformeeView { pub view_hash: Hash, pub core_hash: Hash, pub inputs_hash: Hash, pub anchors_hash: Hash, pub informees: Vec<Informee>, pub threshold: usize, pub subview_hashes: Vec<Hash> }`
  - `pub struct InformeeTree { pub root_hash: Hash, pub submitters_hash: Hash, pub root_view_hashes: Vec<Hash>, pub views: Vec<InformeeView> }`
  - `pub fn informee_tree(root_views: &[View], submitters: &[PartyId]) -> InformeeTree`
  - `pub fn check_tree(tree: &InformeeTree) -> Result<(), ViewRejection>` in `altcanton-sync`

**The mediator reads hashes and the informee data, and never content.** §4's fourth rule stands. It
receives `core_hash`, `inputs_hash` and `anchors_hash` as opaque values, and it computes the informee
hash itself from the informee data in the clear. That is the whole preimage of the view hash, which
is what §6.6's field-wise design exists to give it.

**Without this the unanimity argument fails.** A submitter could tell the mediator one informee set
and the recipients another, and §10 would aggregate over the smaller one and discard an honest veto.
§18.2 rests on the mediator recomputing the view hash.

- [ ] **Step 1: Write the informee tree and its builder**

Create `crates/altcanton-validation/src/informee.rs`:

```rust
//! §7.2's informee tree: the blinded projection of a view tree that the mediator
//! receives.
//!
//! A view's content reaches the mediator as three opaque field hashes. Its
//! informee data reaches it in the clear, which it needs anyway to know who to
//! wait for. §6.6's field-wise hash is what makes those six values the whole
//! preimage of the view hash, so the mediator recomputes it and reads nothing.

use crate::hash::{field_hashes, root_hash_from_parts, submitters_hash, subview_hashes, view_hash,
    Hash};
use crate::view::{Informee, View};
use altcanton_model::PartyId;

/// One view, blinded. There is no threshold field on `AncestorStep` because a
/// recipient needs only the informee hash; the mediator needs the threshold in
/// the clear, so it is here.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct InformeeView {
    pub view_hash: Hash,
    pub core_hash: Hash,
    pub inputs_hash: Hash,
    pub anchors_hash: Hash,
    pub informees: Vec<Informee>,
    pub threshold: usize,
    pub subview_hashes: Vec<Hash>,
}

/// The whole transaction, blinded. `submitters_hash` rather than the submitters:
/// the mediator needs the root hash to recompute and it never reads a submitter
/// name, so §4's fourth rule keeps the names away from it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct InformeeTree {
    pub root_hash: Hash,
    pub submitters_hash: Hash,
    pub root_view_hashes: Vec<Hash>,
    pub views: Vec<InformeeView>,
}

/// Build the tree a submitter sends to the mediator. Every view in the
/// transaction appears, root views first, each view before its own subviews.
pub fn informee_tree(root_views: &[View], submitters: &[PartyId]) -> InformeeTree {
    let root_view_hashes: Vec<Hash> = root_views.iter().map(view_hash).collect();
    let subs = submitters_hash(submitters);
    let mut views = Vec::new();
    for v in root_views { push_view(v, &mut views); }
    InformeeTree {
        root_hash: root_hash_from_parts(&root_view_hashes, subs),
        submitters_hash: subs,
        root_view_hashes,
        views,
    }
}

fn push_view(v: &View, out: &mut Vec<InformeeView>) {
    let f = field_hashes(v);
    out.push(InformeeView {
        view_hash: view_hash(v),
        core_hash: f.core,
        inputs_hash: f.inputs,
        anchors_hash: f.anchors,
        informees: v.informees.clone(),
        threshold: v.threshold,
        subview_hashes: subview_hashes(v),
    });
    for s in &v.subviews { push_view(&s.view, out); }
}
```

- [ ] **Step 2: Declare it**

In `crates/altcanton-validation/src/lib.rs`, add `pub mod informee;` in module order, and:

```rust
pub use informee::{informee_tree, InformeeTree, InformeeView};
```

- [ ] **Step 3: Give `altcanton-sync` the dependencies it needs**

In `crates/altcanton-sync/Cargo.toml`, add to `[dependencies]`:

```toml
altcanton-model = { path = "../altcanton-model" }
altcanton-validation = { path = "../altcanton-validation" }
```

**Nothing goes in `[dev-dependencies]`.** A `[dependencies]` entry is already visible to this
crate's tests.

**The dependency is honest rather than incidental.** §10 has the mediator recompute every view hash
it is given, so it needs the hash functions. Nothing else in `altcanton-sync` reads either crate.

- [ ] **Step 4: Write the mediator's tree checks**

Create `crates/altcanton-sync/src/mediator.rs`:

```rust
//! §10's mediator. It runs inside the synchronizer binary as a second service,
//! and nothing wires it into one yet — branch three does that.
//!
//! It reads hashes and the informee data, and never view content. §4's fourth
//! rule is what that preserves, and the informee data was always its input.

use altcanton_validation::hash::{informee_hash, root_hash_from_parts, view_hash_from_parts,
    FieldHashes, Hash};
use altcanton_validation::informee::{InformeeTree, InformeeView};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::view::Role;
use std::collections::{BTreeMap, BTreeSet};

/// §10's first two checks, run before the mediator waits for any response.
///
/// A malformed tree is rejected at once, so no participant spends interpretation
/// work on it. An unanswerable view is rejected for a different reason: a view
/// that nobody must answer for is a view that nobody checks, and §18's theorem
/// loses its coverage at exactly that view.
pub fn check_tree(tree: &InformeeTree) -> Result<(), ViewRejection> {
    // 1. Every view's own hash must come out of the six fields beside it. This
    //    is what stops a submitter declaring one confirming set to the mediator
    //    and another to the recipients. §18.2's unanimity rests on it.
    let mut by_hash: BTreeMap<Hash, &InformeeView> = BTreeMap::new();
    for (i, v) in tree.views.iter().enumerate() {
        let recomputed = recompute(v);
        if recomputed != v.view_hash {
            return Err(ViewRejection::new(ReasonCode::MalformedTree, format!(
                "view {i} declares {} and its fields produce {recomputed}", v.view_hash)));
        }
        if by_hash.insert(v.view_hash, v).is_some() {
            return Err(ViewRejection::new(ReasonCode::MalformedTree,
                format!("view {i} repeats a view hash already in the tree")));
        }
    }

    // 2. Every parent hash must commit to its children's hashes, and every
    //    child must have one parent at most.
    let mut claimed: BTreeSet<Hash> = BTreeSet::new();
    for (i, v) in tree.views.iter().enumerate() {
        for h in &v.subview_hashes {
            if !by_hash.contains_key(h) {
                return Err(ViewRejection::new(ReasonCode::MalformedTree,
                    format!("view {i} names subview {h}, which is not in this tree")));
            }
            if !claimed.insert(*h) {
                return Err(ViewRejection::new(ReasonCode::MalformedTree,
                    format!("two parents claim subview {h}")));
            }
        }
    }

    // 3. The declared roots must be exactly the views nobody claims. A declared
    //    root that does not match its own tree would otherwise pass, and every
    //    response would then name a view the mediator does not know.
    let declared: BTreeSet<Hash> = tree.root_view_hashes.iter().copied().collect();
    let unclaimed: BTreeSet<Hash> =
        tree.views.iter().map(|v| v.view_hash).filter(|h| !claimed.contains(h)).collect();
    if declared != unclaimed {
        return Err(ViewRejection::new(ReasonCode::MalformedTree,
            "the declared root views are not the views nobody claims".to_string()));
    }
    let computed = root_hash_from_parts(&tree.root_view_hashes, tree.submitters_hash);
    if computed != tree.root_hash {
        return Err(ViewRejection::new(ReasonCode::MalformedTree,
            format!("the tree declares root {} and computes {computed}", tree.root_hash)));
    }

    // 4. Answerability. This runs against declared data, and that is why it
    //    exists: §6.2 guarantees a confirming party from a view's true content,
    //    and §4 keeps the mediator away from content.
    for (i, v) in tree.views.iter().enumerate() {
        let confirming = v.informees.iter().filter(|inf| inf.role == Role::Confirming).count();
        if confirming == 0 {
            return Err(ViewRejection::new(ReasonCode::UnanswerableView,
                format!("view {i} declares no confirming party")));
        }
        if v.threshold != confirming {
            return Err(ViewRejection::new(ReasonCode::UnanswerableView, format!(
                "view {i} declares threshold {} against {confirming} confirming parties",
                v.threshold)));
        }
    }
    Ok(())
}

fn recompute(v: &InformeeView) -> Hash {
    view_hash_from_parts(&FieldHashes {
        core: v.core_hash,
        inputs: v.inputs_hash,
        informees: informee_hash(&v.informees, v.threshold),
        anchors: v.anchors_hash,
    }, &v.subview_hashes)
}
```

- [ ] **Step 5: Declare the module**

In `crates/altcanton-sync/src/lib.rs`, add `pub mod mediator;` and `pub use mediator::check_tree;`.

- [ ] **Step 6: Write the tests**

Create `crates/altcanton-sync/tests/mediator_tree.rs`:

```rust
//! §10's shape and answerability checks, which run before the mediator waits.

use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_sync::mediator::check_tree;
use altcanton_validation::hash::Hash;
use altcanton_validation::informee::informee_tree;
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee, Role,
    Subview, View};

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

fn create(id: &str) -> CoreKind {
    CoreKind::Create(Create {
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("bob")), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

fn exercise(target: &str) -> CoreKind {
    CoreKind::Exercise(CoreExercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
        consuming: false,
    })
}

/// One root view for alice, with one subview for bob.
fn tree_views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction { node_seed: seed(2), parent: None, kind: create("c0") }],
                inputs: vec![],
                informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                threshold: 1,
                subviews: vec![],
            },
        }],
    }]
}

#[test]
fn a_well_formed_tree_passes_every_check() {
    assert_eq!(check_tree(&informee_tree(&tree_views(), &[p("alice")])), Ok(()));
}

/// §16's test for §18.2's unanimity. The tree declares a smaller confirming set
/// than the matching view declares, so the informee hash the mediator computes
/// no longer produces the view hash beside it.
///
/// **This test fails without §6.6's field-wise hash**, so it is the one that
/// proves the redesign did something.
#[test]
fn a_tree_declaring_a_smaller_confirming_set_than_its_view_is_rejected() {
    let mut tree = informee_tree(&tree_views(), &[p("alice")]);
    tree.views[0].informees[0].role = Role::Plain;
    let err = check_tree(&tree).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
}

/// §16: a tree whose parent hash does not commit to its children's hashes.
/// §10's first check, and it gates every later one.
// CORRECTED AFTER EXECUTION — see Correction 8. Setting `subview_hashes`
// without rebuilding this view's own `view_hash` from the amended fields
// leaves the view internally inconsistent, so check 1's per-view
// recomputation fires first and check 2's membership guard — the one this
// test names — is never reached. The shipped test recomputes `view_hash` via
// `view_hash_from_parts` after the tamper, and asserts on `err.detail`, not
// only `err.code`, because both guards share `MalformedTree`.
#[test]
fn a_parent_that_does_not_commit_to_its_child_is_rejected() {
    let mut tree = informee_tree(&tree_views(), &[p("alice")]);
    tree.views[0].subview_hashes = vec![Hash([9u8; 32])];
    let err = check_tree(&tree).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
}

/// §16: a tree whose declared `root_hash` does not match the hashes below it.
#[test]
fn a_declared_root_hash_that_does_not_match_its_tree_is_rejected() {
    let mut tree = informee_tree(&tree_views(), &[p("alice")]);
    tree.root_hash = Hash([9u8; 32]);
    let err = check_tree(&tree).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
}

/// A declared root that some parent already claims is not a root. Without this
/// the tree could name a subview as a root and every response about it would
/// name a view the mediator placed twice.
// CORRECTED AFTER EXECUTION — see Correction 8. Pushing a claimed hash into
// `root_view_hashes` without recomputing `root_hash` trips check 3b's
// root-hash comparison first, masking check 3a's set-equality guard — the one
// this test names. The shipped test recomputes `root_hash` via
// `root_hash_from_parts` after the tamper, and asserts
// `err.detail.contains("the declared root views are not the views nobody
// claims")`, because both guards share `MalformedTree`.
#[test]
fn a_declared_root_that_a_parent_claims_is_rejected() {
    let mut tree = informee_tree(&tree_views(), &[p("alice")]);
    let child = tree.views[1].view_hash;
    tree.root_view_hashes.push(child);
    let err = check_tree(&tree).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
}

/// Two parents claiming one child. Reaching this guard needs care, and the
/// care is the point: the tree must list the child **once** while two views
/// name its hash.
#[test]
fn a_view_claimed_by_two_parents_is_rejected() {
    let mut views = tree_views();
    // A second root view differing from the first only in its core, so the two
    // hash differently, holding the same subview.
    let mut second = views[0].clone();
    second.core[0].node_seed = seed(7);
    views.push(second);
    let mut tree = informee_tree(&views, &[p("alice")]);
    // The builder walks each parent and so emits the shared child twice. Remove
    // the later entry: a repeated entry is a different fault with its own guard,
    // and it fires first.
    let child = tree.views[1].view_hash;
    let dup = tree.views.iter().rposition(|v| v.view_hash == child).unwrap();
    tree.views.remove(dup);
    let err = check_tree(&tree).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
    // Both faults raise MalformedTree, so the code alone does not say which
    // guard fired. Without this line the test goes green on the wrong one.
    assert!(err.detail.contains("two parents"), "got: {}", err.detail);
}

/// The guard the test above has to step around. Nothing else reaches it, and a
/// `return Err` no test reaches is the defect branch one met five times.
#[test]
fn a_tree_listing_one_view_twice_is_rejected() {
    let mut tree = informee_tree(&tree_views(), &[p("alice")]);
    let child = tree.views[1].clone();
    tree.views.push(child);
    let err = check_tree(&tree).unwrap_err();
    assert_eq!(err.code, ReasonCode::MalformedTree);
    assert!(err.detail.contains("repeats"), "got: {}", err.detail);
}

/// §16: a declared view with no confirming party, rejected before any
/// participant interprets it.
#[test]
fn a_view_with_no_confirming_party_is_rejected() {
    let mut views = tree_views();
    views[0].informees[0].role = Role::Plain;
    views[0].threshold = 0;
    let err = check_tree(&informee_tree(&views, &[p("alice")])).unwrap_err();
    assert_eq!(err.code, ReasonCode::UnanswerableView);
}

/// §16: a declared view whose threshold is not the count of its confirming
/// parties, rejected the same way. §6.2 gives 3d no weights and no lower
/// threshold.
#[test]
fn a_threshold_that_is_not_the_confirmer_count_is_rejected() {
    let mut views = tree_views();
    views[0].threshold = 2;
    let err = check_tree(&informee_tree(&views, &[p("alice")])).unwrap_err();
    assert_eq!(err.code, ReasonCode::UnanswerableView);
}

/// The two codes must stay apart. §7.2 keys the mediator's aggregation on them,
/// and a shape fault and an unanswerable view call for different operator
/// responses.
#[test]
fn a_malformed_tree_and_an_unanswerable_view_report_different_codes() {
    let mut shape = informee_tree(&tree_views(), &[p("alice")]);
    shape.root_hash = Hash([9u8; 32]);
    let mut views = tree_views();
    views[0].threshold = 2;
    assert_ne!(check_tree(&shape).unwrap_err().code,
               check_tree(&informee_tree(&views, &[p("alice")])).unwrap_err().code);
}
```

- [ ] **Step 7: Run the tests**

Run: `cargo test -p altcanton-sync --test mediator_tree`
Expected: PASS, 10 tests.

**`a_threshold_that_is_not_the_confirmer_count_is_rejected` is the one to read first if it fails.**
Editing `threshold` moves the informee hash, so the view hash moves too. The builder recomputes both
from the edited view, which is why the fixture edits the `View` and not the tree. Editing the tree
instead would trip check 1 and report `MalformedTree`, and the test would pass for the wrong reason.

- [ ] **Step 8: Prove the tests can fail**

Five sabotages, each restored before the next:

1. Make `recompute` take `v.view_hash` and return it. Confirm
   `a_tree_declaring_a_smaller_confirming_set_than_its_view_is_rejected` reddens alone. **This is
   §18.2's guard**, and one test is all it has.
2. Drop the `by_hash.contains_key(h)` guard. Confirm
   `a_parent_that_does_not_commit_to_its_child_is_rejected` reddens alone.
3. Drop the `claimed.insert(*h)` duplicate guard. Confirm `a_view_claimed_by_two_parents_is_rejected`
   reddens alone, and that `a_tree_listing_one_view_twice_is_rejected` stays green.
   Then drop the `by_hash.insert(...).is_some()` guard instead, and confirm the reverse. **Two
   faults share one reason code here**, so each guard needs its own sabotage.
4. Drop the `declared != unclaimed` comparison. Confirm `a_declared_root_that_a_parent_claims_is_rejected`
   reddens, and `a_declared_root_hash_that_does_not_match_its_tree_is_rejected` stays green — the
   two guard different faults and one must not stand in for the other.
5. Drop the `threshold != confirming` arm. Confirm `a_threshold_that_is_not_the_confirmer_count_is_rejected`
   and `a_malformed_tree_and_an_unanswerable_view_report_different_codes` redden, and
   `a_view_with_no_confirming_party_is_rejected` stays green.

- [ ] **Step 9: Walk the new branches and name a test for each**

List every `return Err` in `check_tree` and name the test that reaches it. Report any with none.

- [ ] **Step 10: Lint and commit**

Run: `cargo clippy -p altcanton-sync --all-targets -- -D warnings && cargo clippy -p altcanton-validation --all-targets -- -D warnings`
Expected: exit 0 for both.
CORRECTED AFTER EXECUTION — see Correction 11. The `altcanton-sync` half cannot pass:
`--all-targets` builds that crate's tests, which dev-depend on `altcanton-participant`, which
depends on `altcanton-ledger` and `altcanton-view` — carrying seven pre-existing warning locations
this branch does not touch. Measured: exit 101. Run `cargo clippy -p altcanton-sync -- -D
warnings` (no `--all-targets`) instead, and lean on Task 10's workspace-wide location count for the
rest.

```bash
git add crates/altcanton-validation/src/informee.rs crates/altcanton-validation/src/lib.rs \
        crates/altcanton-sync/src/mediator.rs crates/altcanton-sync/tests/mediator_tree.rs \
        crates/altcanton-sync/src/lib.rs crates/altcanton-sync/Cargo.toml
git commit -m "Reject a malformed or unanswerable tree before anyone waits"
```

---

## Task 9: The topology map, the aggregation, the deadlines, and the verdict

**Files:**
- Create: `crates/altcanton-model/src/topology.rs`
- Create: `crates/altcanton-sync/tests/mediator_aggregation.rs`
- Create: `crates/altcanton-sync/tests/mediator_events.rs`
- Modify: `crates/altcanton-model/src/lib.rs`, `crates/altcanton-sync/src/mediator.rs`

**Interfaces:**
- Consumes: `check_tree`, `InformeeTree` (Task 8); `Hash`, `ReasonCode`, `ViewRejection`.
- Produces:
  - `pub struct Topology`, `pub fn hosts(&self, party: &PartyId, seq: u64) -> Option<&str>`
  - `pub struct ViewResponse`, `pub struct ConfirmationResponse`
  - `pub struct CountedResponse`, `pub struct Verdict`
  - `pub enum Ignored { WrongRoot, UnknownView, NotHosted, Duplicate }`
  - `pub struct Aggregator`, with `start`, `on_response`, `on_sequence`, `on_clock`, `verdict`,
    `request_sequence`

**Time and sequence arrive as parameters.** A test drives both exactly, and nothing sleeps. §10's
sequence rule is deterministic and its timer covers the quiet network, so both need a source the
caller supplies.

- [ ] **Step 1: Write the topology map**

Create `crates/altcanton-model/src/topology.rs`:

```rust
//! §5's party-to-participant map, read from configuration today and from a
//! topology ledger later.
//!
//! `hosts` takes a sequence from the first line of code and ignores it. Canton
//! judges a confirmation request against topology as of the request's sequencing
//! time, and without the argument, adding versioning later would edit every call
//! site. The accessor lives here rather than in the synchronizer because
//! participants need the same map, to learn who else is an informee.

use crate::PartyId;
use std::collections::BTreeMap;

#[derive(Clone, Default, Debug)]
pub struct Topology {
    map: BTreeMap<PartyId, String>,
}

impl Topology {
    pub fn from_pairs(pairs: impl IntoIterator<Item = (PartyId, String)>) -> Topology {
        Topology { map: pairs.into_iter().collect() }
    }

    /// The participant hosting `party`, as of `seq`. The argument is ignored
    /// today and the signature is what keeps it addable. **No caller caches the
    /// answer for the process lifetime** — a cached map is correct only while
    /// topology never changes, which is what the topology ledger ends.
    pub fn hosts(&self, party: &PartyId, _seq: u64) -> Option<&str> {
        self.map.get(party).map(|s| s.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topo() -> Topology {
        Topology::from_pairs([
            (PartyId("alice".into()), "participant-a".to_string()),
            (PartyId("bob".into()), "participant-b".to_string()),
        ])
    }

    #[test]
    fn a_party_maps_to_the_participant_hosting_it() {
        assert_eq!(topo().hosts(&PartyId("alice".into()), 0), Some("participant-a"));
    }

    #[test]
    fn a_party_the_map_does_not_name_has_no_host() {
        assert_eq!(topo().hosts(&PartyId("carol".into()), 0), None);
    }

    /// The sequence is ignored deliberately, and this says so. The day a
    /// topology ledger makes the answer move with the sequence, this test is
    /// what turns red and asks to be rewritten rather than deleted.
    #[test]
    fn the_answer_does_not_move_with_the_sequence_yet() {
        let t = topo();
        assert_eq!(t.hosts(&PartyId("alice".into()), 0),
                   t.hosts(&PartyId("alice".into()), 9_999));
    }
}
```

In `crates/altcanton-model/src/lib.rs`, add `pub mod topology;` and `pub use topology::Topology;`.

- [ ] **Step 2: Append the aggregation to the mediator**

Append to `crates/altcanton-sync/src/mediator.rs`:

```rust
use altcanton_model::{PartyId, Topology};

/// One participant's answer about one view. §7.2 batches a participant's
/// answers, so a response carries one of these per view it judged.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ViewResponse {
    pub view_hash: Hash,
    pub parties: Vec<PartyId>,
    pub approve: bool,
    pub reason: Option<ViewRejection>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ConfirmationResponse {
    pub sender: String,
    pub root_hash: Hash,
    pub views: Vec<ViewResponse>,
}

/// One answer the aggregation used. A participant recomputes §10's rule over
/// these and compares the answer against the verdict it received, which is what
/// §18's second accept claims the field buys.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CountedResponse {
    pub view_hash: Hash,
    pub party: PartyId,
    pub approve: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Verdict {
    pub root_hash: Hash,
    pub approve: bool,
    pub reason: Option<ViewRejection>,
    pub counted: Vec<CountedResponse>,
}

/// Why one response entry changed nothing. §10 names three, and a response for
/// another transaction is the fourth a real inbox produces.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Ignored {
    WrongRoot { sender: String, root_hash: Hash },
    UnknownView { sender: String, view_hash: Hash },
    NotHosted { sender: String, view_hash: Hash },
    Duplicate { sender: String, view_hash: Hash, party: PartyId },
}

/// §10's aggregation for one transaction.
///
/// **The expected set is built at the request's own sequence, and never a later
/// one.** A mediator that read topology as of the response would let a submitter
/// move the expected set by waiting.
// CORRECTED AFTER EXECUTION — see Correction 9. `awaited` below serves two
// jobs at once: deciding which parties a sender may answer for, and tracking
// which have not yet answered. Once a party is counted and removed, a
// duplicate response from that same party reads the empty remainder and
// answers `NotHosted` rather than `Duplicate` — the wrong `Ignored` variant.
// The shipped struct adds a static `confirming: BTreeMap<Hash,
// BTreeSet<PartyId>>`, populated once in `start` and never mutated, to carry
// the permission check; `awaited` is left to track completion alone.
pub struct Aggregator {
    node: String,
    root_hash: Hash,
    seq: u64,
    deadline_seq: u64,
    deadline_at: u64,
    /// Per view, the confirming parties not yet counted.
    awaited: BTreeMap<Hash, BTreeSet<PartyId>>,
    answered: BTreeSet<(Hash, PartyId)>,
    counted: Vec<CountedResponse>,
    verdict: Option<Verdict>,
}

impl Aggregator {
    /// `now` and `seq` come from the caller. `offset` is §13's deadline in
    /// sequences and `backstop` is its wall-clock milliseconds.
    ///
    /// The caller runs `check_tree` first. A malformed tree never reaches an
    /// aggregation, because §10 rejects it before any participant spends
    /// interpretation work on it.
    pub fn start(node: impl Into<String>, tree: &InformeeTree, seq: u64, offset: u64,
        now: u64, backstop: u64) -> Aggregator
    {
        let mut awaited = BTreeMap::new();
        for v in &tree.views {
            let confirming: BTreeSet<PartyId> = v.informees.iter()
                .filter(|i| i.role == Role::Confirming).map(|i| i.party.clone()).collect();
            awaited.insert(v.view_hash, confirming);
        }
        Aggregator {
            node: node.into(),
            root_hash: tree.root_hash,
            seq,
            deadline_seq: seq.saturating_add(offset),
            deadline_at: now.saturating_add(backstop),
            awaited,
            answered: BTreeSet::new(),
            counted: Vec::new(),
            verdict: None,
        }
    }

    /// The sequence this request was assigned. §10 reads topology as of this
    /// one, and `hosts` takes it on every call.
    pub fn request_sequence(&self) -> u64 { self.seq }

    pub fn verdict(&self) -> Option<&Verdict> { self.verdict.as_ref() }

    /// One participant's batch. Returns what it ignored, and writes a warning
    /// event for each. **The rule applies per entry, not per batch**: one bad
    /// entry must not discard the good ones beside it.
    pub fn on_response(&mut self, r: &ConfirmationResponse, topo: &Topology) -> Vec<Ignored> {
        let mut ignored = Vec::new();
        if self.verdict.is_some() { return ignored; }
        if r.root_hash != self.root_hash {
            ignored.push(Ignored::WrongRoot { sender: r.sender.clone(), root_hash: r.root_hash });
            self.warn(&ignored[0]);
            return ignored;
        }
        for entry in &r.views {
            let Some(confirming) = self.awaited.get(&entry.view_hash).cloned() else {
                let i = Ignored::UnknownView {
                    sender: r.sender.clone(), view_hash: entry.view_hash };
                self.warn(&i);
                ignored.push(i);
                continue;
            };
            // The parties this sender legitimately answers for: confirming
            // parties of this view that topology says it hosts.
            let mine: Vec<PartyId> = entry.parties.iter()
                .filter(|p| confirming.contains(p))
                .filter(|p| topo.hosts(p, self.seq) == Some(r.sender.as_str()))
                .cloned().collect();
            if mine.is_empty() {
                let i = Ignored::NotHosted {
                    sender: r.sender.clone(), view_hash: entry.view_hash };
                self.warn(&i);
                ignored.push(i);
                continue;
            }
            let mut fresh = Vec::new();
            for p in mine {
                if !self.answered.insert((entry.view_hash, p.clone())) {
                    let i = Ignored::Duplicate {
                        sender: r.sender.clone(), view_hash: entry.view_hash, party: p };
                    self.warn(&i);
                    ignored.push(i);
                    continue;
                }
                fresh.push(p);
            }
            if fresh.is_empty() { continue; }
            for p in &fresh {
                self.counted.push(CountedResponse {
                    view_hash: entry.view_hash, party: p.clone(), approve: entry.approve });
            }
            if !entry.approve {
                // One rejection settles the verdict. The mediator stops waiting,
                // which releases every participant's locks sooner.
                self.settle(false, entry.reason.clone());
                return ignored;
            }
            if let Some(set) = self.awaited.get_mut(&entry.view_hash) {
                for p in &fresh { set.remove(p); }
            }
        }
        if self.awaited.values().all(|s| s.is_empty()) {
            self.settle(true, None);
        }
        ignored
    }

    /// §13's deadline in sequences. Deterministic, and a test drives it exactly.
    pub fn on_sequence(&mut self, seq: u64) {
        if self.verdict.is_none() && seq >= self.deadline_seq {
            self.settle(false, Some(ViewRejection::new(ReasonCode::Timeout,
                format!("no verdict by sequence {}", self.deadline_seq))));
        }
    }

    /// §13's wall-clock backstop. A sequence deadline never fires on a network
    /// with no further traffic, so the timer exists for that case alone.
    pub fn on_clock(&mut self, now: u64) {
        if self.verdict.is_none() && now >= self.deadline_at {
            self.settle(false, Some(ViewRejection::new(ReasonCode::Timeout,
                format!("no verdict by time {}", self.deadline_at))));
        }
    }

    fn settle(&mut self, approve: bool, reason: Option<ViewRejection>) {
        self.verdict = Some(Verdict {
            root_hash: self.root_hash, approve, reason, counted: self.counted.clone() });
    }

    /// Every event carries `node` as a field of its own, at every level. A span
    /// is a convenience and the field is the guarantee.
    fn warn(&self, i: &Ignored) {
        match i {
            Ignored::WrongRoot { sender, root_hash } => tracing::warn!(
                node = %self.node, sender = %sender, root_hash = %root_hash,
                "response names another transaction"),
            Ignored::UnknownView { sender, view_hash } => tracing::warn!(
                node = %self.node, sender = %sender, view_hash = %view_hash,
                "response names a view this mediator does not know"),
            Ignored::NotHosted { sender, view_hash } => tracing::warn!(
                node = %self.node, sender = %sender, view_hash = %view_hash,
                "response from a participant hosting none of this view's confirming parties"),
            Ignored::Duplicate { sender, view_hash, party } => tracing::warn!(
                node = %self.node, sender = %sender, view_hash = %view_hash, party = %party.0,
                "duplicate response entry"),
        }
    }
}
```

`PartyId` needs `std::fmt::Display` for the `%` sigil; it does not have one. Use `party.0` as the
code above does, and `Hash`'s own `Display` for the two hash fields.

- [ ] **Step 3: Export the new types**

In `crates/altcanton-sync/src/lib.rs`, extend the re-export:

```rust
pub use mediator::{check_tree, Aggregator, ConfirmationResponse, CountedResponse, Ignored,
    Verdict, ViewResponse};
```

- [ ] **Step 4: Write the aggregation tests**

Create `crates/altcanton-sync/tests/mediator_aggregation.rs`. It repeats `mediator_tree.rs`'s
fixture builders, so each file reads on its own.

```rust
//! §10's aggregation, its two deadlines, and the three entries it ignores.

use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_sync::mediator::{Aggregator, ConfirmationResponse, Ignored, ViewResponse};
use altcanton_validation::hash::Hash;
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee, Role,
    Subview, View};

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

fn create(id: &str) -> CoreKind {
    CoreKind::Create(Create {
        contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("bob")), observers: vec![], arguments: fm!{"n" => 1i64},
    })
}

fn exercise(target: &str) -> CoreKind {
    CoreKind::Exercise(CoreExercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
        consuming: false,
    })
}

/// One root view alice confirms, with one subview bob confirms. Two views and
/// two participants, which is the smallest shape where "every view approves"
/// differs from "one view approves".
fn views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction { node_seed: seed(2), parent: None, kind: create("c0") }],
                inputs: vec![],
                informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                threshold: 1,
                subviews: vec![],
            },
        }],
    }]
}

fn tree() -> InformeeTree { informee_tree(&views(), &[p("alice")]) }

fn topo() -> Topology {
    Topology::from_pairs([
        (p("alice"), "participant-a".to_string()),
        (p("bob"), "participant-b".to_string()),
    ])
}

fn agg(t: &InformeeTree) -> Aggregator { Aggregator::start("mediator", t, 10, 5, 1_000, 500) }

fn answer(sender: &str, root: Hash, view: Hash, party: &str, approve: bool)
    -> ConfirmationResponse
{
    ConfirmationResponse {
        sender: sender.to_string(), root_hash: root,
        views: vec![ViewResponse {
            view_hash: view, parties: vec![p(party)], approve,
            reason: if approve { None } else {
                Some(ViewRejection::new(ReasonCode::Conformance, "tampered core")) },
        }],
    }
}

#[test]
fn a_transaction_approves_when_every_confirming_party_has_approved() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    a.on_response(&answer("participant-a", root, v0, "alice", true), &topo());
    assert!(a.verdict().is_none(), "one view of two is not a verdict");
    a.on_response(&answer("participant-b", root, v1, "bob", true), &topo());
    let v = a.verdict().expect("both views answered");
    assert!(v.approve);
    assert_eq!(v.counted.len(), 2);
}

/// §16: the verdict names every response the aggregation used, which is what a
/// participant recomputes §10's rule over.
#[test]
fn the_verdict_names_every_response_it_counted() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    a.on_response(&answer("participant-a", root, v0, "alice", true), &topo());
    a.on_response(&answer("participant-b", root, v1, "bob", true), &topo());
    let counted = &a.verdict().unwrap().counted;
    assert!(counted.iter().any(|c| c.view_hash == v0 && c.party == p("alice") && c.approve));
    assert!(counted.iter().any(|c| c.view_hash == v1 && c.party == p("bob") && c.approve));
}

#[test]
fn one_rejection_settles_the_verdict_at_once() {
    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = agg(&t);
    a.on_response(&answer("participant-a", root, v0, "alice", false), &topo());
    let v = a.verdict().expect("a rejection settles it");
    assert!(!v.approve);
    assert_eq!(v.reason.as_ref().unwrap().code, ReasonCode::Conformance);
}

/// A settled verdict does not move. Without this the mediator could reverse
/// itself on a late response, and two participants would read two verdicts.
#[test]
fn a_settled_verdict_does_not_change() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    a.on_response(&answer("participant-a", root, v0, "alice", false), &topo());
    a.on_response(&answer("participant-b", root, v1, "bob", true), &topo());
    assert!(!a.verdict().unwrap().approve);
}

#[test]
fn a_sequence_deadline_produces_a_timeout_reject() {
    let t = tree();
    let mut a = agg(&t);
    a.on_sequence(14);
    assert!(a.verdict().is_none(), "one before the deadline is not the deadline");
    a.on_sequence(15);
    assert_eq!(a.verdict().unwrap().reason.as_ref().unwrap().code, ReasonCode::Timeout);
}

/// §10: a sequence deadline never fires on a network with no further traffic, so
/// the timer exists for that case alone.
#[test]
fn a_clock_deadline_produces_a_timeout_reject() {
    let t = tree();
    let mut a = agg(&t);
    a.on_clock(1_499);
    assert!(a.verdict().is_none());
    a.on_clock(1_500);
    assert_eq!(a.verdict().unwrap().reason.as_ref().unwrap().code, ReasonCode::Timeout);
}

#[test]
fn a_deadline_after_an_approve_does_not_overwrite_the_verdict() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    a.on_response(&answer("participant-a", root, v0, "alice", true), &topo());
    a.on_response(&answer("participant-b", root, v1, "bob", true), &topo());
    a.on_sequence(99);
    assert!(a.verdict().unwrap().approve);
}

// ---- the three entries it ignores ----

#[test]
fn a_duplicate_entry_is_ignored_and_leaves_the_verdict_alone() {
    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = agg(&t);
    a.on_response(&answer("participant-a", root, v0, "alice", true), &topo());
    let ignored = a.on_response(&answer("participant-a", root, v0, "alice", true), &topo());
    assert!(matches!(ignored.as_slice(), [Ignored::Duplicate { .. }]));
    assert!(a.verdict().is_none(), "the second view is still unanswered");
}

#[test]
fn an_entry_naming_a_view_the_mediator_does_not_know_is_ignored() {
    let t = tree();
    let mut a = agg(&t);
    let ignored = a.on_response(
        &answer("participant-a", t.root_hash, Hash([9u8; 32]), "alice", true), &topo());
    assert!(matches!(ignored.as_slice(), [Ignored::UnknownView { .. }]));
    assert!(a.verdict().is_none());
}

#[test]
fn an_entry_from_a_participant_hosting_none_of_the_confirming_parties_is_ignored() {
    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = agg(&t);
    // participant-b sends an answer about alice's view, and topology says
    // participant-a hosts alice.
    let ignored = a.on_response(&answer("participant-b", root, v0, "alice", true), &topo());
    assert!(matches!(ignored.as_slice(), [Ignored::NotHosted { .. }]));
    assert!(a.verdict().is_none());
}

#[test]
fn a_response_naming_another_transaction_is_ignored() {
    let t = tree();
    let (v0,) = (t.views[0].view_hash,);
    let mut a = agg(&t);
    let ignored = a.on_response(
        &answer("participant-a", Hash([9u8; 32]), v0, "alice", true), &topo());
    assert!(matches!(ignored.as_slice(), [Ignored::WrongRoot { .. }]));
}

/// §16: a batch carrying one ignorable entry beside valid ones keeps the valid
/// ones. §7.2 batches a participant's answers, so one bad entry must not discard
/// the good ones beside it.
#[test]
fn a_batch_with_one_ignorable_entry_keeps_the_valid_ones() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut a = agg(&t);
    a.on_response(&ConfirmationResponse {
        sender: "participant-a".into(), root_hash: root,
        views: vec![
            ViewResponse { view_hash: Hash([9u8; 32]), parties: vec![p("alice")],
                approve: true, reason: None },
            ViewResponse { view_hash: v0, parties: vec![p("alice")],
                approve: true, reason: None },
        ],
    }, &topo());
    a.on_response(&answer("participant-b", root, v1, "bob", true), &topo());
    assert!(a.verdict().unwrap().approve, "the valid entry beside the bad one still counted");
}

/// §16: a rejection whose free text carries a reason code from the closed set,
/// asserted not to change how the mediator aggregates. §7.2 says the free text is
/// never parsed, and it is attacker-influenced.
#[test]
fn free_text_naming_a_reason_code_does_not_change_the_aggregation() {
    let t = tree();
    let (root, v0, v1) = (t.root_hash, t.views[0].view_hash, t.views[1].view_hash);
    let mut plain = agg(&t);
    let mut loaded = agg(&t);
    let mut entry = answer("participant-a", root, v0, "alice", true);
    entry.views[0].reason = Some(ViewRejection::new(ReasonCode::Conformance, "timeout conflict"));
    plain.on_response(&answer("participant-a", root, v0, "alice", true), &topo());
    loaded.on_response(&entry, &topo());
    plain.on_response(&answer("participant-b", root, v1, "bob", true), &topo());
    loaded.on_response(&answer("participant-b", root, v1, "bob", true), &topo());
    assert_eq!(plain.verdict().unwrap().approve, loaded.verdict().unwrap().approve);
}

/// §10 reads topology as of the request's own sequence, and never a later one.
/// `hosts` ignores the argument today, so nothing observable moves — this asserts
/// the aggregator keeps the request's sequence rather than adopting a response's.
/// **The behavioural test arrives with the topology ledger**, and §20 records
/// that this is a named accept until then.
#[test]
fn the_aggregator_keeps_the_requests_own_sequence() {
    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = agg(&t);
    a.on_response(&answer("participant-a", root, v0, "alice", true), &topo());
    a.on_sequence(12);
    assert_eq!(a.request_sequence(), 10);
}
```

- [ ] **Step 5: Write the event test, in its own file**

Create `crates/altcanton-sync/tests/mediator_events.rs`, holding **one** test. `set_global_default`
takes effect once per process, and an integration-test file compiles to its own binary. Copy
`tests/sequencer_events.rs`'s `Buffer`, `events` and `with_message` helpers verbatim, then:

```rust
/// §10: each of the three entries the mediator ignores is a fault worth
/// reporting. Each writes a warning, and none may change a verdict.
///
/// The assertion is on `node` as a field of its own. A span is a convenience and
/// the field is the guarantee: a filter that names targets disables every target
/// it does not name, and an event relying on span context arrives anonymous.
#[test]
fn every_ignored_entry_writes_a_warning_naming_the_mediator() {
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_env_filter(tracing_subscriber::EnvFilter::new("altcanton_sync=debug"))
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = Aggregator::start("mediator", &t, 10, 5, 0, 500);
    a.on_response(&answer("participant-a", root, v0, "alice", true), &topo());
    a.on_response(&answer("participant-a", root, v0, "alice", true), &topo());
    a.on_response(&answer("participant-a", root, Hash([9u8; 32]), "alice", true), &topo());
    a.on_response(&answer("participant-b", root, v0, "alice", true), &topo());

    let captured = events(&buffer);
    for message in ["duplicate response entry",
                    "response names a view this mediator does not know",
                    "response from a participant hosting none of this view's confirming parties"] {
        let hits = with_message(&captured, message);
        assert_eq!(hits.len(), 1, "expected exactly one {message:?}");
        assert_eq!(hits[0]["fields"]["node"], "mediator");
    }
    assert!(a.verdict().is_none(), "no ignored entry changed the verdict");
}
```

The fixture builders (`tree`, `topo`, `answer`, `views`, `p`, `seed`, `create`, `exercise`) are
copied into this file too. Two test binaries cannot share a helper without a third module, and a
`tests/common/` module for two files is more indirection than the copy costs.

- [ ] **Step 6: Run the tests**

Run: `cargo test -p altcanton-model --lib topology`
Expected: PASS, 3 tests.
Run: `cargo test -p altcanton-sync --test mediator_aggregation`
Expected: PASS, 14 tests.
Run: `cargo test -p altcanton-sync --test mediator_events`
Expected: PASS, 1 test.

- [ ] **Step 7: Prove the tests can fail**

Seven sabotages, each restored before the next:

1. Make `on_response` settle `true` as soon as any one view is fully answered. Confirm
   `a_transaction_approves_when_every_confirming_party_has_approved` reddens alone.
2. Make a rejection fall through instead of settling. Confirm
   `one_rejection_settles_the_verdict_at_once` and `a_settled_verdict_does_not_change` redden.
3. Drop the `self.verdict.is_some()` guard at the top of `on_response`.
   CORRECTED AFTER EXECUTION — see Correction 10. `a_settled_verdict_does_not_change`'s second
   response is an approve, and the reject path that settled the first verdict returns before
   clearing its own view's entry out of `awaited` — so no later approve can ever make every view's
   `awaited` empty, and `settle` is never called again regardless of this guard. Measured: reddens
   nothing. The guard is observable only on a **second rejection**, naming a different reason;
   `a_second_rejection_does_not_overwrite_the_first` is the test that ships in its place.
   Confirm `a_settled_verdict_does_not_change` reddens alone.
4. Drop the `verdict.is_none()` guard in `on_sequence`. Confirm
   `a_deadline_after_an_approve_does_not_overwrite_the_verdict` reddens alone.
   CORRECTED AFTER EXECUTION — see Correction 10. `on_clock` carries its own copy of this guard,
   and this plan names no test for it: the deadline-after-approve test above only drives
   `on_sequence`'s copy. `a_clock_deadline_after_an_approve_does_not_overwrite_the_verdict` ships
   as `on_clock`'s twin.
5. Change `on_sequence`'s comparison to `>`. Confirm `a_sequence_deadline_produces_a_timeout_reject`
   reddens alone, which is what says the boundary is tested rather than the neighbourhood.
6. Drop the `topo.hosts(...) == Some(sender)` filter. Confirm
   `an_entry_from_a_participant_hosting_none_of_the_confirming_parties_is_ignored` reddens alone.
7. Drop the `self.answered.insert` guard. Confirm
   `a_duplicate_entry_is_ignored_and_leaves_the_verdict_alone` reddens, and check whether
   `every_ignored_entry_writes_a_warning_naming_the_mediator` reddens too. **It should.** If it does
   not, the event test is not reaching the path it names.

- [ ] **Step 8: Walk the new branches and name a test for each**

List every arm of `on_response`, both deadline guards, and every `Ignored` variant. Name the test
that reaches each. Report any with none.

- [ ] **Step 9: Lint and commit**

Run: `cargo clippy -p altcanton-sync --all-targets -- -D warnings && cargo clippy -p altcanton-model --all-targets -- -D warnings`
Expected: exit 0 for both.
CORRECTED AFTER EXECUTION — see Correction 11. As in Task 8's Step 10, the `altcanton-sync` half
cannot pass under `--all-targets`, for the same reason. Run `cargo clippy -p altcanton-sync -- -D
warnings` instead.

```bash
git add crates/altcanton-model/src/topology.rs crates/altcanton-model/src/lib.rs \
        crates/altcanton-sync/src/mediator.rs crates/altcanton-sync/src/lib.rs \
        crates/altcanton-sync/tests/mediator_aggregation.rs \
        crates/altcanton-sync/tests/mediator_events.rs
git commit -m "Aggregate a view's confirmations into one verdict"
```

---

## Task 10: Measure the suite, and hand the branch off

**Files:**
- Modify: `CLAUDE.md`, `HANDOVER.md`, `CHANGELOG.md`

**Interfaces:**
- Consumes: every task above.
- Produces: the numbers the pull request rests on. This repository has no CI, so a measurement
  somebody reads is the only gate.

- [ ] **Step 1: Run the six groups, one at a time**

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
just test-contracts
```

**Never run them as one command**, and never append a command after the one being measured. Four
groups need Docker, and two Docker groups at once produce `WaitContainer(StartupTimeout)` failures
that read like code faults.

- [ ] **Step 2: Sum the counts, and check for an inflated sum**

Sum with `grep -oE '^test result: ok\. [0-9]+ passed'` over each group's log. Then check that no
test spawned a child test binary:

```sh
grep 'test result' <log> | grep -v '0 filtered out'
```

This must come back empty. A child libtest binary prints its own result line, and the recipe above
would sum it. No task in this plan spawns one, so a hit here is a surprise worth reading.

**The base is 412 at `77329bc`, and `main` is now `aa76373`**, in six groups: workspace 323, participant 34, store 18, view 23,
ledger 6, contracts 8. Every test this plan adds lands in the workspace group, because
`altcanton-model`, `altcanton-validation` and `altcanton-sync` are all in it.

- [ ] **Step 3: Lint the workspace and the eight crates outside it**

Run: `just lint`
Expected: **exactly 7 warning locations** — the number `main` carries at `aa76373`. A different
number is a finding: say which warning appeared and where.

**Exit 0 is not the gate here.** `just lint` runs `cargo clippy --workspace --all-targets` without
`-D warnings`, so the workspace half exits 0 whatever it prints. Only the five external crates it
lints afterwards carry `-D warnings`. Count the locations:

```sh
just lint 2>&1 | grep -c '^\s*--> '
```

All 7 sit in `altcanton-ledger`, `altcanton-view` and `altcanton-execution`, so the per-task
`-D warnings` runs on the three crates this branch touches are achievable. Measured at `aa76373`.

- [ ] **Step 4: Run the demo, and confirm it is unchanged**

Run: `just demo-layer3-up`, read the narration, then `pkill -f demo_layer3 && just neo4j-layer3-stop`.

**Nothing on this branch touches a binary**, so the narration and the verdict-free outcome must match
a run before it. `just demo-layer3-up` rebuilds the six wasm fixtures as its second-to-last step, so
check `git status` afterwards and restore any modified fixture with
`git checkout -- crates/altcanton-execution/tests/fixtures/`. **Never commit one.**

- [ ] **Step 5: Regenerate the sabotage table**

Run: `just sabotage`

**Never edit a cell.** No test this plan adds calls `create_args` or `exercise_args`, so the table
should reproduce byte-identical. If a cell moves, say which and why before explaining anything else.

- [ ] **Step 6: Add the durable facts to `CLAUDE.md`**

Add, in the "Working in this repo" list, in the style of the lines around them:

```markdown
- **`altcanton-validation` owns the view hash, and `altcanton-model` owns the byte convention under
  it.** `canon.rs` holds the length-prefixed writer `ids.rs` set the convention for, and every hash
  in the project goes through it. Two implementations that disagree there compute different view
  hashes, and every participant then rejects every view.
- **The root hash covers the submitters.** §6.3 lists eight things a view holds and the submitters
  are not among them, so §9's checks 5 and 6 read them off the envelope. Binding them into the root
  hash is what makes reading them safe.
- **Check 6 grounds a party against ancestor views the recipient holds in full**, and never against
  a spine step. A step carries `informee_hash`, and nothing reads a party out of a hash. The check
  concedes for a party this participant does not host, and §18.6 bounds that concession.
- **`altcanton-sync` depends on `altcanton-validation` and `altcanton-model` now.** §10 has the
  mediator recompute every view hash it is given, so the dependency is what that check needs.
```

Update the crate table's rows for `altcanton-model`, `altcanton-validation` and `altcanton-sync`, so
`canon`, `topology`, `hash`, `spine`, `checks`, `grounding`, `locks`, `informee` and `mediator` all
appear where a reader looks for them.

- [ ] **Step 7: Rewrite `HANDOVER.md`**

Replace the "Where things stand" and "What is next" sections. Cover:

- What this branch built, module by module, and that nothing in a process calls it.
- The six-group count, at the commit it was measured.
- `just lint`'s warning-location count, and whether the sabotage table moved.
- **Finding 3's accept, in full.** Check 6 concedes for a party this participant does not host. Name
  `an_ungrounded_party_this_participant_does_not_host_is_conceded` as the test that pins it.
- **The two reason codes nothing raises yet**: `payload` and `verdict_evidence`. Both belong to
  §11's apply path, which is branch three. §7.2 says a code no test proves reachable is a bug, so
  the branch names them rather than leaving them silent.
- **`hosts` ignores its sequence argument**, so §10's "as of the request's own sequence" rule has no
  behavioural test. `the_aggregator_keeps_the_requests_own_sequence` pins what can be pinned.
- What branch three does: the wire, addressed delivery, the two-phase apply loop, the verdict audit,
  the demo's verdict narration, and issue #56.
- The three inherited limits `main` already carries: the transaction seed as master key, check 2's
  conceded topmost seed, and issue #56 closing on branch three.

- [ ] **Step 8: Update `CHANGELOG.md`**

Add an entry naming the view hash, the spine, checks 4 through 8, and the mediator. Say plainly that
no process calls any of it yet.

- [ ] **Step 9: Stage by name, and open the pull request**

```bash
git status --short
```

**Read the untracked list.** `git status --short | grep -v '^??'` drops untracked files, and a new
test file goes missing while every edited file is staged. That happened on PR #49: a commit
described a test file it did not contain. Stage every new file by name.

Open the pull request with the `pr-summary` skill. The body states the six group counts at the
commit they were measured, the lint result, the sabotage table's verdict, and the demo's outcome.

- [ ] **Step 10: Commit**

```bash
git add CLAUDE.md HANDOVER.md CHANGELOG.md
git commit -m "Hand off to 3d's third branch"
```

---

## Self-review

**Spec coverage.** §6.6's field hashes, view hash and root hash are Task 3. §6.5's spine and
addressing are Task 4. §9's check 1 is Task 4; checks 4, 5 and 7 are Task 5; check 6 is Task 6;
check 8 is Task 7. §7.2's reason codes are Task 5 and its informee tree is Task 8. §10's shape and
answerability checks are Task 8; its aggregation, its three ignored entries, its two deadlines and
its verdict are Task 9. §5's topology accessor is Task 9. §13's four settings are branch three's,
because a library takes them as parameters and a binary reads them from configuration.

**Not covered here, and deliberately.** §7.1's addressed envelopes, §7.3's submission response,
§11's whole apply path, §14's demo narration, and §16's privacy test on delivered envelopes. All
five need the wire, and the pilot scoped this branch as library-only on 2026-08-30.

**§16's rows this branch does not reach.** "The sequencer" group, "The watermark against addressed
delivery", "The verdict's evidence", and the participant group's apply-path rows. Each needs a
running loop. Branch three owes them, and `HANDOVER.md` says so.

**Type consistency.** `Hash` is `altcanton_validation::hash::Hash` everywhere, including inside
`altcanton-sync`. `FieldHashes` has four fields in the order core, inputs, informees, anchors, and
`AncestorStep` holds one plus a `Vec<Hash>`. `ViewRejection` is the single rejection type across the
recipient checks and the mediator. `Topology::hosts` returns `Option<&str>` and every caller compares
it against a `&str` sender.

**Every code block in this plan is meant to compile as written.** Tasks 2, 3 and 5's modules were
compiled against `aa76373` in a scratch worktree before this plan was finished, and Task 3's
twenty tests were run there. Three of Task 3's sabotages were run too, and each reddened exactly
the test it names.
