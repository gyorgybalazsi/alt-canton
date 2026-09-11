# Tolerated Inputs After the Verdict — Design

**Goal:** make §19 point 5's warning name every contract a written top consumes that a
dropped top created, whichever phase dropped that top, and make its text true on both paths.
**Status:** approved 2026-09-10

**Revision.** A first version of this document was verified by four fresh-context lenses and
then by a spike that built the mechanism and threw it away. Between them they found six
blockers. Every number below was measured during that spike, on `feature/tolerated-inputs-after-verdict`
at `6e4c1bf`, unless it names another commit.

## Constraints

- rustc 1.97.1, the pin in `rust-toolchain.toml`. No bump.
- No new dependencies, in any crate.
- No `.wasm` fixture may change. The six files in
  `crates/altcanton-execution/tests/fixtures/` stay as they are, so issue #30 stays out.
- **Two crates change.** `altcanton-participant` carries the work.
  `crates/altcanton-sync/tests/verdict_audit.rs` builds a `Pending` literal and must be
  edited with it.
- **The compile gate is `cargo check --workspace --all-targets`, and it must exit 0.**
  `cargo test -p altcanton-participant` does not build `altcanton-sync`'s test targets, so
  it reports success on a broken workspace. Measured: with `verdict_audit.rs` edited, the
  workspace gate exits 0.
- The test gate is `cargo test -p altcanton-participant -- --test-threads=1`, exit 0 with no
  failures.
- `just lint` must exit 0 at exactly the seven pre-existing warning locations:
  `altcanton-execution/tests/conformance.rs:110`, `altcanton-view/src/pipeline.rs:61`
  and `:508`, `altcanton-view/tests/e2e_multi_participant.rs:73`,
  `altcanton-ledger/src/lib.rs:28`, and `altcanton-ledger/examples/demo.rs:5` and `:7`.
- The `token` guest is the fixture. `crates/altcanton-execution/tests/fixtures/token.wasm`
  already exists and is not rebuilt.
- Every new test must be shown to fail before it is shown to pass, by sabotage of the line
  it claims to pin, with both outputs pasted.
- `cargo fmt` is not a gate. Never reformat an existing line; write a new line in the style
  of the file it joins.

## Approach

**Record each top's created and consumed contracts in phase one, and compute the tolerated
set in phase two, over the tops that survive the verdict.**

Today `tolerated_inputs` (`crates/altcanton-participant/src/apply.rs:454`) runs in phase one
and asks, per view, `verdicts[at].outcome.is_ok()`. Phase two then passes `Pending.tolerated`
through untouched. That question is wrong in three ways, and one edit answers all three.

The right question is not *did this view pass its local checks?* It is *will this view's
subtree be written?* Only phase two knows that.

### Considered and rejected

- **Warn only, leaving the phase-one computation alone.** It closes the visibility half of
  #121 and leaves `tolerated_inputs` wrong on the local path, so one function keeps two
  answers for one question. The pilot rejected it on 2026-09-10.
- **Amend §19 point 5 to cover locally discarded views alone, and accept the gap.** Cheapest,
  and it makes the spec describe the code rather than the behaviour the project wants. The
  pilot rejected it on 2026-09-10.
- **Add a guest choice that consumes a contract created in the same choice body, per issue
  #112, and build the fixture on it.** It moves all six `.wasm` fixtures on a machine with
  `rust-src` installed, which drags in issue #30, and nothing here needs it. The pilot
  rejected it on 2026-09-10.
- **Keep the reject branch symmetrical, building both vectors on every path.** Measured: with
  `written` empty the contents of `dropped` cannot change the result, so that loop is
  unobservable. The pilot chose to return an empty set directly on 2026-09-10.

## Design

### The three defects, and why one edit closes all of them

**Defect 1, issue #121.** A top dropped at verdict time — the verdict credits none of its
views, per design section 5 — passed every local check, so its views read `Ok` in phase one.
Its creates never enter the dropped set, and a kept top consuming one of them is never named.

**Defect 2, pre-dating PR #116.** `tolerated_inputs` asks its question per **view**;
`on_envelope` writes per **top**, because a top enters `Pending.passed` only when
`verdicts[at..at + n].iter().all(|v| v.outcome.is_ok())`. So a locally-`Ok` view inside a top
dropped for a failing sibling counts as kept. Its creates escape the dropped set, which loses
a real tolerated input, and its consumes enter the written set, which can name a contract
nothing consumed.

**Defect 3, also pre-dating #116.** `run.rs:194` writes the tolerated warning **before**
`run.rs:209` reads `settled.rejected`. On a reject verdict nothing is applied, and a
non-empty set makes that line claim otherwise.

All three come from the same mismatch, and computing the set from the tops that survive
removes each: defect 1 because a verdict-dropped top now contributes its creates, defect 2
because attribution becomes per top, and defect 3 because a rejected verdict writes nothing
and so tolerates nothing.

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

**`PassedTop` gains one field**, `effects: TopEffects`.

**`Pending` replaces `tolerated: Vec<ContractId>` with `dropped: Vec<TopEffects>`**, the tops
this participant's own checks dropped. Only their `creates` are read; the type stays
`TopEffects` so one function serves both sides.

**`tolerated_inputs` becomes pure**, over owned slices rather than references to references:

```rust
fn tolerated_inputs(written: &[TopEffects], dropped: &[TopEffects]) -> Vec<ContractId>
```

It returns every id in some `written.consumes` that is also in some `dropped.creates`,
deduplicated and ordered by `BTreeSet`. It reads no envelope, no verdict and no store.

**`effects_of(top: &View) -> TopEffects`** walks a top with `views_in_order`, the same walk
`on_envelope` uses to line views up with verdicts.

### The data flow

Phase one, in `on_envelope`'s existing `for top in &env.tops` loop: compute `effects_of` for
every top, push it onto `passed`'s entry when `all_ok` holds and the top reassembles, and
onto `Pending.dropped` otherwise.

**The `else` arm is reachable only through `all_ok`.** A view that fails to reassemble already
has an `Err` outcome — `confirm.rs:94` and `:186` give it `ReasonCode::Reassembly` — so
`all_ok` is false before `subtree()` is consulted. The arm is not dead, but the reassembly
half of its condition is, and no comment may claim otherwise.

Phase two, in `on_verdict`:

1. **Partition inside the non-rejected branch.** `p.passed` splits into the tops the verdict
   keeps and the tops it drops, by the `omitted` filter that already exists.
2. `dropped` is `p.dropped` plus the verdict-dropped tops' effects.
3. **On a rejected verdict, `tolerated` is `Vec::new()` and no partition runs.**
4. `Settled.tolerated` is `tolerated_inputs(&written, &dropped)` otherwise.

**Step 1's placement is the requirement, not step 3's.** Measured: an implementation that
partitions first and then decides — building `written` from `p.passed` before consulting
`rejected` — yields a non-empty set on a reject verdict. An implementation that computes
early but keeps `written` empty does not. So the sabotage that proves the reject test is the
first shape, and only that shape.

### The warning `run.rs` writes

`run.rs:207` reads `applying a view whose input a discarded view created`. After this change
the same line fires when the verdict **omitted** a view this node never discarded, so the
text names the wrong cause. **It is reworded to name the consequence instead of the cause**,
to `applying a view whose input a view this node will not write created`. The pilot chose one
reworded warning over two warnings on 2026-09-10.

`run.rs` is therefore in scope. Nothing else in it changes.

### Error handling

Nothing here can fail. `tolerated_inputs` is total, `on_verdict` owns its `Pending`, and no
store, interpreter or codec is touched. No new error variant, and no `Result` widens.

`Pending` and `PassedTop` are `pub` and read from **two** places: `two_phase.rs` in this
crate, and `crates/altcanton-sync/tests/verdict_audit.rs:15`, which imports `Pending` and
builds one by literal at line 123. That literal changes with the field.

## Testing

Two levels. The unit tests pin the computation; the integration tests pin the wiring, which a
pure function tested alone cannot see.

### Unit tests, in `apply.rs`'s own `#[cfg(test)] mod tests`

`submission.rs` sets the precedent for a unit-test module in this crate's `src`.

1. **A written top consuming a dropped top's create is named.**
2. **A written top consuming a contract no dropped top created is not named.** Without it, an
   implementation returning every consumed contract passes test 1.
3. **A dropped top's own consumes are never named**, with a written top present that consumes
   something else, so an empty `written` does not satisfy it.
4. **One contract two written tops consume is named once.**
5. **A non-consuming exercise on a dropped top's create is not named.** `effects_of`'s
   `ex.consuming` guard has no other cover: delete it and every other test stays green.
6. **Two contracts come back in `BTreeSet` order.** Every other expectation holds one element,
   so nothing else pins the ordering the signature promises.

### Integration tests, in `crates/altcanton-participant/tests/two_phase.rs`

**The fixture is the `token` guest**, in two shapes. `acme` mints a `Token` to `alice` and
`alice` transfers it to `bob`, in one transaction of two roots. `Token` signs with its issuer
and observes with its owner, and `Transfer` is consuming.

Measured on the plain shape: root 0's view informs `acme: Confirming, alice: Plain`; root 1's
informs `acme: Confirming, alice: Confirming` over one subview informing
`acme: Confirming, bob: Plain`; `envelope_for` gives a node hosting `alice` **two tops**; and
phase one reports `passed=2, dropped=0` with one response entry.

**The corrupted shape pushes one bogus `Confirming` informee onto `views[0].informees`.**
Check 7 recomputes that map, so root 0's view fails locally while its create keeps the id it
derived. Measured: `passed=1, dropped=1`, with
`dropped[0].creates == passed[0].effects.consumes == {bdd4b071…}`.

**Corrupting the informees rather than the contract id is the whole trick.** `two_phase.rs`'s
existing `corrupt` helper rewrites a create's `contract_id` to `not-derived-from-any-seed`.
That id is then the one recorded as created, and it no longer equals what the other top
consumes, so the intersection is empty and every assertion below passes vacuously.

**Two of the three are red against today's unmodified code, and that is the strongest cycle
available.** Measured 2026-09-10:

| Test | Against today's code | What that proves |
|---|---|---|
| A | **RED** — `tolerated=[]`, `[bdd4b071…]` owed | defect 1 is live |
| B | GREEN — `tolerated=[bdd4b071…]` | the old per-view answer is right on this path; a characterization test, proven by sabotage |
| C | **RED** — `subtrees=0` and `tolerated=[bdd4b071…]` | **defect 3 is reachable**: `run.rs` warns that a view was applied while nothing was written |

The three tests:

- **A: a top the verdict drops leaves its create named.** Plain shape, approve verdict with
  root 0's view omitted, named by `altcanton_validation::hash::view_hash(&views[0])`.
  Measured: `subtrees=1`, `tolerated=[bdd4b071…]`, equal to the minted id.
  **Root 0's view is named by hash, never by "the view this node did not answer for".**
  Measured: that heuristic matches two views here, root 0's and root 1's subview, because the
  subview confirms only through `acme`.
- **B: a top this node dropped leaves its create named.** Corrupted shape, approve verdict
  crediting everything. Measured: `subtrees=1`, `tolerated=[bdd4b071…]`. This is defect 2's
  path and the local path issue #112 called untestable.
- **C: a reject verdict tolerates nothing.** **Corrupted shape**, reject verdict.
  Measured: `tolerated=[]` correct, and `[bdd4b071…]` under the partition-first sabotage.
  **On the plain shape this test cannot fail**, because `p.dropped` is empty there and the
  sabotage yields an empty intersection too.

### The prose that goes stale

`crates/altcanton-participant/tests/apply_verdict_events.rs:8-12` states that §11's second
warning has no test and that no example contract can express a tolerated input. Both halves
become false here. That docstring is rewritten in the same work.

## Open questions and accepted gaps

- **Issue #112's stated blocker is wrong on both paths, not one.** It says no fixture can
  express one view creating a contract another view consumes. The two-root `token`
  construction does, with today's fixtures, for the verdict-dropped path *and* — with the
  informee corruption — for the locally discarded path. What #112 still describes correctly is
  the guest-internal shape, a choice consuming what its own body created, which nothing here
  reaches. A comment recording both halves is part of this work, and it is a required step of
  the plan rather than a note.
- **Issue #121 is closed by this work**, and closing it is a step of the plan. Defects 2 and 3
  close with it and get no issue of their own.
- **The reworded warning has no event-capture test.** Pinning a `tracing` event costs a test
  file of its own, because such a test calls `set_global_default`. The three integration tests
  assert `Settled.tolerated` directly, which is the value the warning renders. **Accepted by
  the pilot on 2026-09-10.**
- **The warning's wording stands as written, and the pilot chose it twice.** It reads `applying
  a view whose input a view this node will not write created`. A review of 2026-09-11 objected
  that the verb lands eight words after its subject, and proposed `a view this node applies
  consumes a contract it will not create`. **The pilot kept the original on 2026-09-11.** The
  decision of 2026-09-10 — name the consequence, not the cause — is satisfied by both, so this
  is a matter of wording rather than of meaning.
- **The warning covers consuming exercises alone, and three things are tolerated. Open, and
  the pilot's to take.** Found by the review passes of 2026-09-11, after the code was written.
  `check_target_active` (`altcanton-validation/src/consistency.rs:53-68`) applies
  `tolerate_unknown` to `Action::Fetch` and to a non-consuming `Action::Exercise` exactly as it
  does to a consuming one. `effects_of` records only the consuming case, so a written top that
  *fetches* a contract a dropped top created applies against an input this node does not hold
  and nothing names it. §19 point 5 says "consumes" too, so the code matches the spec and this
  is a gap in the spec rather than a defect against it. Widening it changes what the spec
  promises, which is why it is not taken here. **Issue #123 carries it**, filed 2026-09-11 on
  the pilot's decision.
- **A dropped top's declared contract id is attacker-influenced, and it can force a false
  warning. Open, and low.** Found by the second review pass of 2026-09-11. `effects_of` runs on
  `top.view` before any verdict is consulted, so a top that fails a check still contributes the
  id its create *declares*. A submitter who adds a failing top declaring an id a written top
  legitimately consumes makes the intersection non-empty, and the node warns about a contract it
  holds. Ledger state is unaffected; the warning is the only casualty. **The reviewer's proposed
  one-line fix does not work**: subtracting the written tops' own `creates` leaves the case
  untouched, because the colliding contract comes from the store rather than from a written top.
  A real narrowing needs to ask the store whether the id resolves, and `on_verdict` takes a
  `&Verdict` and no store. **Issue #124 carries it**, filed 2026-09-11 on the pilot's decision.
- **Nothing else is deferred.** The first version of this document accepted two gaps that the
  spike retired: defect 2's end-to-end consequence, now test B, and the composition of the
  fixture, now measured.
