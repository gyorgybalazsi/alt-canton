# Tolerated Inputs After the Verdict — Design

**Goal:** make §19 point 5's warning name every contract a written top consumes that a
dropped top created, whichever phase dropped that top.
**Status:** approved 2026-09-10

## Constraints

- rustc 1.97.1, the pin in `rust-toolchain.toml`. No bump.
- No new dependencies, in any crate.
- No `.wasm` fixture may change. The six bytes in
  `crates/altcanton-execution/tests/fixtures/` stay as they are, so issue #30 stays out.
- One crate changes: `altcanton-participant`. `altcanton-validation`,
  `altcanton-model` and `altcanton-view` are read, never edited.
- The verifying command is `cargo test -p altcanton-participant -- --test-threads=1`,
  and it must exit 0 with no failures.
- `just lint` must exit 0 at exactly the seven pre-existing warning locations:
  `altcanton-execution/tests/conformance.rs:110`, `altcanton-view/src/pipeline.rs:61`
  and `:508`, `altcanton-view/tests/e2e_multi_participant.rs:73`,
  `altcanton-ledger/src/lib.rs:28`, and `altcanton-ledger/examples/demo.rs:5` and `:7`.
- The `token` guest is the fixture. `crates/altcanton-execution/tests/fixtures/token.wasm`
  already exists and is not rebuilt.
- Every new test must be shown to fail before it is shown to pass, by sabotage of the
  line it claims to pin, with both outputs pasted.

## Approach

**Record each top's created and consumed contracts in phase one, and compute the
tolerated set in phase two, over the tops that survive the verdict.**

Today `tolerated_inputs` (`crates/altcanton-participant/src/apply.rs:454`) runs in phase
one and asks, per view, `verdicts[at].outcome.is_ok()`. Phase two then passes
`Pending.tolerated` through untouched. That question is wrong in three ways, and one edit
answers all three.

The right question is not *did this view pass its local checks?* It is *will this view's
subtree be written?* Only phase two knows that.

### Considered and rejected

- **Warn only, leaving the phase-one computation alone.** It closes the visibility half of
  #121 and leaves `tolerated_inputs` wrong on the local path, so the same function keeps two
  answers for one question. The pilot rejected it on 2026-09-10.
- **Amend §19 point 5 to cover locally discarded views alone, and accept the gap.** Cheapest,
  and it makes the spec describe the code rather than the behaviour the project wants. The
  pilot rejected it on 2026-09-10.
- **Add a guest choice that consumes a contract created in the same choice body, per issue
  #112, and build the fixture on it.** It moves all six `.wasm` fixtures on a machine with
  `rust-src` installed, which drags in issue #30, and #121 does not need it. The two-root
  `token` construction below reaches the same shape with today's fixtures. The pilot rejected
  it on 2026-09-10.

## Design

### The three defects, and why one edit closes all of them

**Defect 1, issue #121.** A top dropped at verdict time — the verdict credits none of its
views, per design section 5 — passed every local check, so its views read `Ok` in phase one.
Its creates never enter `created_by_discarded`, and a kept top consuming one of them is never
named.

**Defect 2, pre-dating PR #116.** `tolerated_inputs` asks its question per **view**;
`on_envelope` writes per **top**, because a top enters `Pending.passed` only when
`verdicts[at..at + n].iter().all(|v| v.outcome.is_ok())`. So a locally-`Ok` view inside a top
dropped for a failing sibling counts as kept. Its creates escape `created_by_discarded`, which
loses a real tolerated input, and its consumes enter `consumed_by_kept`, which can name a
contract nothing consumed.

**Defect 3, also pre-dating #116.** `run.rs:194` writes the `applying a view whose input a
discarded view created` warning **before** `run.rs:209` reads `settled.rejected`. On a reject
verdict nothing is applied, and a non-empty `tolerated` makes that line claim otherwise.

All three come from the same mismatch. Computing the set from the tops that survive removes
each of them: defect 1 because a verdict-dropped top now contributes its creates, defect 2
because attribution becomes per top, and defect 3 because a rejected verdict leaves no
surviving tops and therefore an empty set.

### The components

**`TopEffects`, new in `apply.rs`.** One top's contribution, as two sets:

```rust
pub struct TopEffects {
    /// Contracts this top's views create.
    pub creates: BTreeSet<ContractId>,
    /// Contracts this top's views consume, from consuming exercises alone.
    pub consumes: BTreeSet<ContractId>,
}
```

**`PassedTop` gains one field**, `effects: TopEffects`. A top that survives to phase two
carries what it will write.

**`Pending` replaces `tolerated: Vec<ContractId>` with `dropped: Vec<TopEffects>`**, the tops
this participant's own checks dropped. Only their `creates` are read, and the type stays
`TopEffects` so one function serves both sides.

**`tolerated_inputs` becomes pure**, and its signature says what it computes:

```rust
fn tolerated_inputs(written: &[&TopEffects], dropped: &[&TopEffects]) -> Vec<ContractId>
```

It returns every id in some `written.consumes` that is also in some `dropped.creates`,
deduplicated and ordered by `BTreeSet`. It reads no envelope, no verdict and no store, which
is what makes it testable without a guest.

### The data flow

Phase one, in `on_envelope`, inside the existing `for top in &env.tops` loop that already
computes `all_ok`:

1. Walk the top's views with `views_in_order`, collecting `creates` from `CoreKind::Create`
   and `consumes` from `CoreKind::Exercise` where `consuming` is true. This is the walk
   `tolerated_inputs` does today, moved and re-anchored per top.
2. When `all_ok` holds, the top goes into `passed` carrying its `TopEffects`.
3. Otherwise the `TopEffects` goes into `Pending.dropped`.

Phase two, in `on_verdict`, where the existing filter already partitions `p.passed`:

4. Partition `p.passed` into the tops the verdict keeps and the tops it drops, which the
   `omitted` filter already decides. Keep both halves rather than only the surviving subtrees.
5. `dropped` for the call is `p.dropped` plus the verdict-dropped tops' effects.
6. `written` is the surviving tops' effects. **The `rejected.is_some()` branch must build it
   empty**, in the same place the existing code already builds an empty `subtrees` there. This
   is a requirement on the edit, not a consequence of one: an implementation that computed
   `written` before checking `rejected` would keep defect 3 alive.
7. `Settled.tolerated` is `tolerated_inputs(&written, &dropped)`.

`run.rs` does not change. It reads `settled.tolerated` at line 194 and writes one warning
naming every contract, which is what §19 point 5 asks for. Its "applying" wording becomes true
on every path, because step 6 empties the set when nothing is applied.

### Error handling

Nothing here can fail. `tolerated_inputs` is total over its inputs, `on_verdict` already owns
its `Pending`, and no store, interpreter or codec is touched. No new error variant, and no
`Result` widens — the hazard `altcanton-nested-result-refactor-hazard` records does not arise.

`Pending` and `PassedTop` are `pub` and read by `two_phase.rs`. Nothing outside this crate
consumes them, so the field changes are ordinary edits.

## Testing

Two levels. The unit tests pin the computation, and one integration test pins the wiring —
because a pure function tested alone cannot see that phase two calls it with the wrong set,
which is precisely defect 1.

### Unit tests, in `apply.rs`'s own `#[cfg(test)] mod tests`

`submission.rs` sets the precedent for a unit test module in this crate's `src`. These need no
guest, no store and no `altcanton-testkit`, so the two-copies hazard `CLAUDE.md` records does
not apply.

1. **A written top consuming a dropped top's create is named.** The base case.
2. **A written top consuming a contract no dropped top created is not named.** Without it,
   an implementation returning every consumed contract passes test 1.
3. **A dropped top's own consumes are never named**, even when another dropped top created
   the contract. This is defect 2's false-positive half.
4. **One contract consumed by two written tops is named once.** The deduplication.
5. **An empty `written` yields an empty set**, whatever `dropped` holds. This is defect 3's
   unit half, and it is the property `on_verdict` relies on for a reject verdict.

### Integration test, in `crates/altcanton-participant/tests/two_phase.rs`

**One test: a top dropped at verdict time names the contract it created.** This is #121.

The fixture is the `token` guest, and every step of it is verified against the code:

- `Token` has `signatories: [issuer]` and `observers: [owner]`
  (`example-contracts/token-lib/src/lib.rs`). `Transfer` has `CONSUMING = true` and
  `controllers: [owner]`.
- Submitters are `acme` and `alice`. Command 0 creates `Token { issuer: acme, owner: alice,
  amount: 5 }`; command 1 exercises `Transfer { to: bob }` on it.
- `Interpreter::run_commands` (`altcanton-execution/src/interp.rs:274`) runs both against one
  builder, and `resolve` (`interp.rs:122`) reads the in-transaction table before the store, so
  command 1 reaches command 0's create. `decompose.rs:188` documents that case.
- The test learns the contract id by running command 0 alone first and reading
  `tx.roots[0]`'s `contract_id`. The id derives from the transaction seed and the root
  position (`altcanton-model/src/ids.rs:58`), both unchanged, so the second run mints the same
  contract. No hash is recomputed by hand.
- `decompose` builds one view per root (`decompose.rs:68`) and sets `informees` from the
  core's own role map (`decompose.rs:206`). `action_confirmers` makes a create's signatories
  confirming and leaves its observers plain (`projection.rs:94`). So root 0's view has `acme`
  confirming and `alice` plain, and root 1's has `alice` confirming.
- Root 1 carries a subview. `Transfer` creates the successor `Token { issuer: acme, owner:
  bob }`, whose role map is `{acme: Confirming, bob: Plain}` against root 1's own
  `{acme: Confirming, alice: Confirming}`. The maps differ, so `decompose` makes it a subview
  rather than folding it in. Root 1's top therefore holds two views and root 0's holds one.
- The node hosts `alice` alone. `envelope_for` (`spine.rs:76`) returns both root views as
  tops, because both meet `{alice}` and neither contains the other. `mine` gives the node an
  answer for root 1's core view alone: `alice` is a plain informee of root 0 and no informee
  of root 1's subview. That is design section 5's shape — a view it holds and never answers
  for — and it is why the omission is tolerated instead of rejected.

The store is `FakeStore::new()`, empty. Nothing this transaction touches is committed, so
`contract_info` answers `Unknown` and `check_consistency_tolerant` passes root 1's input.

The verdict credits every entry except root 0's view. **Root 0's view is named by
`altcanton_validation::hash::view_hash(&views[0])`, and never by "the view this node did not
answer for".** Measured 2026-09-10: that heuristic matches two views here, root 0's
(`18cc21e5`) and root 1's subview (`a351c941`), because the subview's only confirming party is
`acme`. `a_view_the_verdict_omits_is_dropped_and_the_rest_applies` uses `find` over a
`BTreeMap`, so it would pick whichever hash sorts first. Picking root 1's subview drops top 1
instead, leaves top 0 written, and the tolerated set is empty for the wrong reason — a test
that passes by hash ordering.

`audit_verdict` returns root 0's view in `omitted` rather than rejecting, because check 2
carries section 5's exception and check 3 quantifies over `p.sent`, which holds root 1's core
view alone.

The assertions:

- `settled.rejected` is `None`, or the test is measuring an audit failure.
- `settled.omitted` names root 0's view.
- `settled.subtrees` is non-empty, or nothing was written and the warning is vacuous.
- `settled.tolerated` equals the one contract command 0 created.

**Why this test can fail.** Restore the phase-one computation and `tolerated` comes back
empty, because root 0's view passed every local check. That is the sabotage, and it is run and
pasted before the fix is claimed.

**Test 2: a locally dropped top's creates reach phase two.** This is defect 2's attribution
rule, and it uses the `disclosure` fixture the file already carries. `corrupt(&mut views, 1)`
makes both of top 1's views fail check 3; the test then asserts that `Pending.dropped` holds
the contract that top's subview creates. **That id is the literal
`"not-derived-from-any-seed"`**, because that is what `corrupt` writes, so the assertion reads
oddly and a comment says why. Sabotage: route a failing top's effects nowhere, and the set
comes back empty.

### What is not covered, and its disposition

**Defect 2's false-negative half is covered by integration test 2 above, not end to end.**
That test asserts phase one's attribution — a failing top's creates reach `Pending.dropped`.
What no fixture here reaches is the full consequence: a locally dropped top whose create
another top consumes, settled through a verdict. `token`'s root 1 carries a subview, so a
mixed top exists, but making one of its views fail while another creates a contract a
*different* top consumes needs a shape no example contract expresses. Issue #112 is what
would unlock it. **Accepted by the pilot on 2026-09-10**, and a comment recording this goes
on #112 as part of this work.

**The `run.rs` warning text is not pinned by a new test.** Adding one costs a test file of its
own, because a test that captures events calls `set_global_default`. `run.rs` does not change
in this work, and `settled.tolerated` is asserted directly. **Accepted by the pilot on
2026-09-10.**

**The fixture's composition is measured, not argued.** A throwaway probe built the
transaction on 2026-09-10, at `03cbe0a`, and was deleted. It reported: two roots, the second
consuming the first's create, with the id identical across the two runs; `decompose` giving
root 0 `[acme:Confirming, alice:Plain]` over one `Create`, and root 1
`[acme:Confirming, alice:Confirming]` over one consuming `Exercise` with one subview
`[acme:Confirming, bob:Plain]`; `envelope_for` giving **two tops** for a node hosting `alice`;
and phase one giving **one response entry** for `alice`, `passed_tops=2`, `discarded=0`,
`confirming_by_view=3` and `tolerated=[]`.

`passed_tops=2` is the load-bearing number. Both tops pass every local check, so root 0 can
only be dropped by the verdict, which is exactly the shape #121 describes. `tolerated=[]` at
phase one is correct there and is the value that wrongly survives into phase two.

## Open questions and accepted gaps

- **Issue #112 stays open, and its stated blocker is wrong.** It says no fixture can express
  one view creating a contract another view consumes. The two-root construction above does,
  with `token`, today. What #112 still describes correctly is the guest-internal shape — a
  choice consuming what its own body created — which nothing here reaches. A comment recording
  both halves is part of this work.
- **Issue #121 is closed by this work.** Defects 2 and 3 are closed with it and get no issue
  of their own, because they are fixed in the same edit.
- **Nothing else is deferred.** The three accepts above name the pilot and the date.
