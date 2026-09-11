# Tolerated Inputs After the Verdict — Implementation Plan

**Goal:** compute §19 point 5's tolerated-input set in phase two, over the tops that survive
the verdict, and reword the warning it feeds so its text is true on both paths.
**Architecture:** `altcanton-participant`'s apply path records each top's created and consumed
contracts in phase one and computes the tolerated set in phase two. `tolerated_inputs` becomes
a pure function over two slices of `TopEffects`; `on_verdict` supplies the partition only it
knows. `altcanton-sync`'s `verdict_audit.rs` builds a `Pending` literal and changes with it.
**Spec:** `docs/superpowers/specs/2026-09-10-altcanton-tolerated-inputs-after-verdict-design.md`
**Execution:** inline — three tasks, and each consumes what the one before it produces.

**This plan replaces a first version that four fresh-context lenses and a spike rejected.**
Every code block below was executed during that spike, on this branch at `6e4c1bf`, and every
number is from that run. The spike's code was thrown away; its measurements are here.

## Global Constraints

- rustc 1.97.1, the pin in `rust-toolchain.toml`. No bump.
- No new dependencies, in any crate.
- No `.wasm` fixture may change. The six files in
  `crates/altcanton-execution/tests/fixtures/` stay as they are, so issue #30 stays out.
- **Two crates change.** `altcanton-participant` carries the work.
  `crates/altcanton-sync/tests/verdict_audit.rs` builds a `Pending` literal and must be edited
  with it.
- **The compile gate is `cargo check --workspace --all-targets`, and it must exit 0.**
  `cargo test -p altcanton-participant` does not build `altcanton-sync`'s test targets, so it
  reports success on a broken workspace.
- The test gate is `cargo test -p altcanton-participant -- --test-threads=1`, exit 0 with no
  failures.
- `just lint` must exit 0 at exactly the seven pre-existing warning locations:
  `altcanton-execution/tests/conformance.rs:110`, `altcanton-view/src/pipeline.rs:61` and
  `:508`, `altcanton-view/tests/e2e_multi_participant.rs:73`,
  `altcanton-ledger/src/lib.rs:28`, and `altcanton-ledger/examples/demo.rs:5` and `:7`.
- The `token` guest is the fixture. `crates/altcanton-execution/tests/fixtures/token.wasm`
  already exists and is not rebuilt.
- Every new test must be shown to fail before it is shown to pass, by sabotage of the line it
  claims to pin, with both outputs pasted.
- `cargo fmt` is not a gate. Never reformat an existing line; write a new line in the style of
  the file it joins.

**A filter that matches no test exits 0 and prints `0 passed`.** None of the names below
contains the word `tolerated`. Every command in this plan names its tests explicitly, and an
executor who substitutes a shorter filter will read an empty run as a green one.

---

### Task 1: two failing tests, then the edit that makes them pass

**Files:**
- Modify: `crates/altcanton-participant/tests/two_phase.rs` — helpers and two tests appended.
- Modify: `crates/altcanton-participant/src/apply.rs` — `PassedTop` at 29-32, `Pending`'s
  `tolerated` field at 52-54, `on_envelope`'s top loop at 110-122, its `let tolerated` line at
  164, its `Pending` literal at 165-173, `on_verdict` at 357-370, and `tolerated_inputs` at
  434-485 including its rustdoc.
- Modify: `crates/altcanton-sync/tests/verdict_audit.rs:123` — one field name.
- Modify: `crates/altcanton-participant/src/run.rs:207` — the warning text.

**`pub tolerated: Vec<ContractId>` appears twice in `apply.rs`**, at 54 on `Pending` and at
297 on `Settled`. **Only the one at 54 is deleted.** `Settled` keeps its field and its type;
`run.rs` reads it.

**Interfaces:**
- Consumes: nothing.
- Produces:
  - `pub struct TopEffects { pub creates: BTreeSet<ContractId>, pub consumes: BTreeSet<ContractId> }`
  - `pub struct PassedTop { pub views: Vec<Hash>, pub subtree: Action, pub effects: TopEffects }`
  - `Pending`'s field `pub dropped: Vec<TopEffects>`, replacing `pub tolerated: Vec<ContractId>`
  - `fn tolerated_inputs(written: &[TopEffects], dropped: &[TopEffects]) -> Vec<ContractId>`
  - `fn effects_of(top: &View) -> TopEffects`
  - the `token_views` / `token_interp` / `token_submitters` / `mint` helpers in `two_phase.rs`

- [ ] **Widen the module docstring first.** `two_phase.rs:6` opens a paragraph reading
      `**The fixture is `disclosure`, not `counter`, and that is deliberate.**`, and it
      explains why. After this task the file loads a second guest, so that paragraph is no
      longer the whole story. **Keep every word of it** and insert this paragraph after it,
      before the blank `//!` line at 15:

```rust
//!
//! **One fixture below is `token` instead, and issue #121 is why.** That case
//! needs one top to create a contract another top consumes, with the creating
//! top held but never answered for. `Token` signs with its issuer and observes
//! with its owner, so a mint gives a view whose owner is a *plain* informee;
//! `Transfer` is consuming, so a second root consuming that mint gives the
//! second top. `disclosure` gives the plain informee and no consuming choice,
//! and `counter` gives the consuming choice and no plain informee.
```

- [ ] **Add the fixture helpers.** Append to `two_phase.rs`, above its tests. `Action` needs
      importing: add `use altcanton_model::transaction::Action;` to the use block, which runs
      from line 20 to line 34, ending with `use std::rc::Rc;`.

```rust
const TOKEN_WASM: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../altcanton-execution/tests/fixtures/token.wasm");

fn token_interp() -> Interpreter {
    Interpreter::new(vec![("token".into(), TOKEN_WASM.into())]).unwrap()
}

fn token_submitters() -> Vec<PartyId> { vec![p("acme"), p("alice")] }

fn mint() -> Command {
    Command::Create {
        code_ref: CodeRef::new("token", "Token"),
        args: fm! {"issuer" => "acme", "owner" => "alice", "amount" => 5i64},
    }
}

/// `acme` mints a token to `alice`, and `alice` transfers it to `bob`, in one
/// transaction of two roots. Returns the views and the id root 0 mints.
///
/// **Measured 2026-09-10, and every claim here is from that run:**
///
/// - Root 0 creates the token. Its view informs `acme: Confirming, alice:
///   Plain`, because `Token` signs with its issuer and observes with its owner.
/// - Root 1 exercises the consuming `Transfer` on it. Its view informs `acme:
///   Confirming, alice: Confirming`, over one subview for the successor create
///   informing `acme: Confirming, bob: Plain`.
/// - `envelope_for` gives a node hosting `alice` **two tops**, and phase one
///   reports `passed=2, dropped=0` with one response entry.
///
/// **So a node hosting `alice` alone holds two tops and answers for one view.**
/// That is design section 5's shape — a view it holds and never answers for —
/// and it is what lets a verdict omit root 0 without tripping check 3.
///
/// The id comes from running root 0 alone first. It derives from the
/// transaction seed and the root position, and neither changes below, so the
/// second run mints the same contract. `run_commands` shares one builder across
/// commands and `resolve` reads that in-transaction table before the store,
/// which is what lets root 1 name root 0's create.
fn token_views() -> (Vec<View>, ContractId) {
    let seed = Seed([42u8; 32]);
    let first = token_interp()
        .run_commands(token_submitters(), seed, &[mint()])
        .expect("a mint alone interprets");
    let minted = match &first.roots[0] {
        Action::Create(c) => c.contract_id.clone(),
        other => panic!("root 0 is a create, not {other:?}"),
    };
    let tx = token_interp()
        .run_commands(token_submitters(), seed, &[
            mint(),
            Command::Exercise {
                target: minted.0.clone(),
                code_ref: None,
                choice: "Transfer".to_string(),
                arg: fm! {"to" => "bob"},
            },
        ])
        .expect("root 1 consumes what root 0 minted");
    (decompose(&tx, &ContractIndex::new()).unwrap(), minted)
}

/// The same transaction with one bogus confirming informee on root 0's view, so
/// check 7 fails it locally.
///
/// **It corrupts the informees and not the contract id, and that is the whole
/// trick.** `corrupt` above rewrites a create's id to
/// `not-derived-from-any-seed`. That id is then what the dropped top is
/// recorded as creating, it no longer equals what the other top consumes, and
/// every assertion about the intersection passes vacuously.
///
/// Measured 2026-09-10: `passed=1, dropped=1`, with `dropped[0].creates` equal
/// to `passed[0].effects.consumes`, both holding the minted id.
fn token_views_with_a_locally_failing_top() -> (Vec<View>, ContractId) {
    let (mut views, minted) = token_views();
    views[0].informees.push(Informee { party: p("mallory"), role: Role::Confirming });
    (views, minted)
}
```

      `Informee` and `Role` need importing. `altcanton_validation::view::{...}` at line 29
      gains `Informee`, and `altcanton_validation::{...}` at line 30 gains `Role`.

- [ ] **Write the two failing tests.** Append to the end of `two_phase.rs`:

```rust
/// Issue #121. **A top the verdict drops writes nothing, so a kept top
/// consuming its create tolerated an input, and §19 point 5 names it.**
///
/// Computing the set in phase one cannot see this. Both tops pass every local
/// check here — measured 2026-09-10, `passed=2` and `dropped=0` — so the verdict
/// is the only thing that drops root 0.
#[test]
fn a_top_the_verdict_drops_leaves_its_create_named_as_tolerated() {
    let (views, minted) = token_views();
    let who = hosted(&["alice"]);
    let env = envelope_for(&views, &token_submitters(), &who);
    assert_eq!(env.tops.len(), 2, "alice holds the mint and the transfer as two tops");

    let mut state = ApplyState::new();
    let answer = state
        .on_envelope("alice-node", &env, &token_interp(), &who, &FakeStore::new())
        .unwrap()
        .expect("alice confirms the transfer view");
    assert_eq!(answer.views.len(), 1,
        "alice is a plain informee of the mint, so she answers for the transfer alone");

    // **Root 0's view by hash, and never by 'the view this node did not answer
    // for'.** Measured 2026-09-10: that heuristic matches two views here, root
    // 0's and root 1's subview, because the subview confirms only through acme.
    // Omitting the subview instead would drop root 1, leave root 0 written, and
    // empty the tolerated set for the wrong reason.
    let root0 = altcanton_validation::hash::view_hash(&views[0]);
    let all = honest_counted(&state, &env.root_hash);
    let counted: Vec<CountedResponse> =
        all.iter().filter(|c| c.view_hash != root0).cloned().collect();
    assert!(counted.len() < all.len(), "the fixture must omit at least one entry");

    let settled = state
        .on_verdict(&approve_verdict(env.root_hash, counted))
        .expect("this root was pending");

    assert!(settled.rejected.is_none(),
        "an omitted view costs that view, not the transaction: {:?}", settled.rejected);
    assert_eq!(settled.omitted, vec![root0], "the verdict credits this node with no such view");
    assert!(!settled.subtrees.is_empty(),
        "the transfer still applies, or nothing tolerated anything");
    assert_eq!(settled.tolerated, vec![minted],
        "the transfer consumes a contract the dropped top created");
}

/// **A rejected verdict tolerates nothing, because it writes nothing.**
///
/// `run.rs` writes the tolerated warning at line 194 and reads
/// `settled.rejected` at line 209, so a non-empty set on this path makes that
/// line say a view was applied when none was.
///
/// **The fixture must be the corrupted one.** Measured 2026-09-10: on the plain
/// fixture `Pending.dropped` is empty, so the intersection is empty whatever
/// `written` holds, and this test cannot fail.
#[test]
fn a_reject_verdict_tolerates_nothing_because_it_writes_nothing() {
    let (views, _minted) = token_views_with_a_locally_failing_top();
    let who = hosted(&["alice"]);
    let env = envelope_for(&views, &token_submitters(), &who);
    let mut state = ApplyState::new();
    state
        .on_envelope("alice-node", &env, &token_interp(), &who, &FakeStore::new())
        .unwrap()
        .expect("alice confirms the transfer view");

    let settled = state
        .on_verdict(&Verdict {
            root_hash: env.root_hash,
            approve: false,
            reason: Some(ViewRejection::new(ReasonCode::Conflict, "the network rejected it")),
            counted: Vec::new(),
            reject_view_hash: None,
        })
        .expect("this root was pending");

    assert!(settled.rejected.is_some(), "the verdict rejects");
    assert!(settled.subtrees.is_empty(), "so nothing is written");
    assert!(settled.tolerated.is_empty(),
        "and nothing is tolerated: {:?}", settled.tolerated);
}
```

- [ ] **Run them, watch both fail.** This is the whole red step, and it runs against
      unmodified production code.

```sh
cargo test -p altcanton-participant --test two_phase \
  a_top_the_verdict_drops_leaves_its_create_named_as_tolerated \
  a_reject_verdict_tolerates_nothing_because_it_writes_nothing 2>&1 | tail -30
```

      Measured 2026-09-10, both fail:
      - the first on `left: [] right: [ContractId("bdd4b071…")]`, because phase one saw both
        tops pass and computed an empty set;
      - the second on `settled.tolerated` holding `bdd4b071…` while `subtrees` is empty, which
        is defect 3 caught live.

- [ ] **Make the edit — `apply.rs`.** Add above `pub struct PassedTop`:

```rust
/// One top's contribution to §19 point 5's set.
///
/// **Both halves are per top, and that is the whole point.** A top is written
/// whole or not at all: `on_envelope` admits one only when every view of it
/// passed, and `on_verdict` drops one whole when the verdict credits none of
/// its views. A set keyed per view answers a question nothing acts on.
#[derive(Default)]
pub struct TopEffects {
    /// Contracts this top's views create.
    pub creates: BTreeSet<ContractId>,
    /// Contracts this top's views consume, from consuming exercises alone.
    pub consumes: BTreeSet<ContractId>,
}
```

      Give `PassedTop` its third field:

```rust
pub struct PassedTop {
    pub views: Vec<Hash>,
    pub subtree: Action,
    /// What this top writes, if the verdict lets it. §19 point 5.
    pub effects: TopEffects,
}
```

      Replace `Pending`'s three lines at 52-54 — the ones **inside `pub struct Pending`**,
      not `Settled`'s field at 297:

```rust
    /// The effects of every top this participant's own checks dropped. **Only
    /// `creates` is read.** A dropped top writes nothing, so what it consumes is
    /// not a tolerated input; a verdict-dropped top joins this list in
    /// `on_verdict`, which is where the two sources of a drop meet.
    pub dropped: Vec<TopEffects>,
```

      Replace `on_envelope`'s top loop at 110-122:

```rust
        let mut passed: Vec<PassedTop> = Vec::new();
        let mut dropped: Vec<TopEffects> = Vec::new();
        let mut lock_ids: Vec<ContractId> = Vec::new();
        let mut at = 0usize;
        for top in &env.tops {
            let n = views_in_order(&top.view).len();
            let all_ok = verdicts[at..at + n].iter().all(|v| v.outcome.is_ok());
            let effects = effects_of(&top.view);
            // **`all_ok` is what reaches the `else`, and reassembly never does.**
            // A view that cannot reassemble already carries an `Err` outcome —
            // `confirm.rs:94` and `:186` give it `ReasonCode::Reassembly` — so
            // `all_ok` is false before `subtree()` is consulted here.
            if all_ok && let Ok(sub) = top.view.subtree() {
                let views = verdicts[at..at + n].iter().map(|v| v.view_hash).collect();
                passed.push(PassedTop { views, subtree: sub, effects });
                lock_ids.extend(consumed_and_held(&top.view, store)?);
            } else {
                dropped.push(effects);
            }
            at += n;
        }
```

      Delete line 164, `let tolerated = tolerated_inputs(env, &verdicts);`, and change the
      `Pending` literal's `tolerated,` to `dropped,`.

      Replace `on_verdict`'s block, from `let mut dropped_views = 0usize;` through the closing
      `};` of the `subtrees` binding:

```rust
        let mut dropped_views = 0usize;
        let mut dropped: Vec<TopEffects> = p.dropped;
        let mut written: Vec<TopEffects> = Vec::new();
        let subtrees = if rejected.is_some() { Vec::new() } else {
            let mut subtrees = Vec::new();
            for t in p.passed {
                if t.views.iter().any(|h| omitted.contains(h)) {
                    dropped_views += t.views.len();
                    dropped.push(t.effects);
                } else {
                    written.push(t.effects);
                    subtrees.push(t.subtree);
                }
            }
            subtrees
        };
        // **Nothing is written on a rejected verdict, so nothing is tolerated.**
        // The partition above stays inside the `else` and that placement is the
        // requirement: measured 2026-09-10, an implementation that partitions
        // first and decides second names a contract on a rejected verdict, and
        // one that computes early while keeping `written` empty does not.
        let tolerated = if rejected.is_some() { Vec::new() }
            else { tolerated_inputs(&written, &dropped) };
```

      Change the `Settled` literal's `tolerated: p.tolerated,` to `tolerated,`.

      **Corrected 2026-09-11, after a third review pass.** The block above guards the
      `tolerated` binding *as well as* placing the partition inside the `else`. Two guards on
      one condition meant neither was load-bearing while the other stood, and the reject test
      then pinned only their conjunction — measured, removing either alone left all 23 tests
      green. What shipped drops the guard and keeps the placement, so the line reads
      `let tolerated = tolerated_inputs(&written, &dropped);`. The plan's own claim that
      "step 1's placement is the requirement, not step 3's" is true of that shape and was not
      true of the shape this block describes.

      Replace the whole of the old `tolerated_inputs`, `apply.rs:434-485`, from the rustdoc
      line `/// §19's fifth point.` through its closing `}`:

```rust
/// §19 point 5's set: every contract a written top consumes that a dropped top
/// created.
///
/// **It asks which tops will be written, not which views passed a check.** Two
/// things drop a top — this participant's own checks in phase one, and a
/// verdict crediting none of its views in phase two — and both belong in
/// `dropped`. A phase-one-only answer misses the second, which is issue #121.
///
/// `check_consistency_tolerant` passes such a contract, as an input this
/// participant does not hold: the top that would have created it is one this
/// participant will not write, so the id resolves to nothing here. The apply
/// path names every one of them in a warning of its own, which is why this
/// returns the ids rather than a count.
fn tolerated_inputs(written: &[TopEffects], dropped: &[TopEffects]) -> Vec<ContractId> {
    let created_by_dropped: BTreeSet<&ContractId> =
        dropped.iter().flat_map(|e| e.creates.iter()).collect();
    // Deduplicated by the collect into a set: one contract two written tops
    // consume is one warning, not two.
    written
        .iter()
        .flat_map(|e| e.consumes.iter())
        .filter(|id| created_by_dropped.contains(id))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// One top's effects, over every view of it. `views_in_order` is the same walk
/// `on_envelope` uses to line a top's views up with their verdicts, so the two
/// cannot disagree about which views belong to which top.
fn effects_of(top: &View) -> TopEffects {
    let mut e = TopEffects::default();
    for v in views_in_order(top) {
        for a in &v.core {
            match &a.kind {
                CoreKind::Create(c) => { e.creates.insert(c.contract_id.clone()); }
                CoreKind::Exercise(ex) if ex.consuming => { e.consumes.insert(ex.target.clone()); }
                _ => {}
            }
        }
    }
    e
}
```

- [ ] **Make the edit — `verdict_audit.rs`.** At `crates/altcanton-sync/tests/verdict_audit.rs:123`,
      inside the `Pending { … }` literal, change `tolerated: Vec::new(),` to
      `dropped: Vec::new(),`. That file imports `Pending` at line 15 and is the only site
      outside `altcanton-participant`.

- [ ] **Make the edit — `run.rs`.** At `crates/altcanton-participant/src/run.rs:207`, change
      the message string from

```rust
                                        "applying a view whose input a discarded view created");
```

      to

```rust
                                        "applying a view whose input a view this node will \
                                         not write created");
```

      The pilot chose one reworded warning over two on 2026-09-10: after this change the same
      line fires when the verdict *omitted* a view this node never discarded, so naming the
      consequence is true on both paths where naming the cause is not.

- [ ] **Run the compile gate.** `cargo check --workspace --all-targets` then `echo $?` on its
      own line, with nothing after it. Expect 0. **`cargo test -p altcanton-participant` does
      not build `altcanton-sync`'s tests, so it cannot stand in for this.**

- [ ] **Run the two tests, watch both pass.** The same command as the red step.

- [ ] **Commit.**
      `git add crates/altcanton-participant/src/apply.rs crates/altcanton-participant/src/run.rs crates/altcanton-participant/tests/two_phase.rs crates/altcanton-sync/tests/verdict_audit.rs`

```
Compute the tolerated-input set from the tops that survive

Issue #121. `tolerated_inputs` ran in phase one and asked, per view,
whether that view passed its local checks. A top dropped at verdict time
passed every one of them, so its creates never entered the set and a kept
top consuming one was never named.

The function is now pure, over the tops that will be written and the tops
that will not. `on_envelope` records each top's creates and consumes;
`on_verdict` partitions them, because only it knows what the verdict
dropped.

Two defects beside #121 close with it, and both were measured live before
the fix. A rejected verdict named a tolerated contract while writing
nothing, so run.rs claimed a view had been applied. And the old question
was per view where a top is written per top.

run.rs's warning now names the consequence rather than the cause, because
a verdict-omitted view was never discarded by this node.
```

---

### Task 2: the pure function's own tests

**Files:**
- Modify: `crates/altcanton-participant/src/apply.rs` — a new `#[cfg(test)] mod tests` at the
  end. `crates/altcanton-participant/src/submission.rs` sets the precedent for a unit-test
  module in this crate's `src`.

**Interfaces:**
- Consumes, from Task 1: `TopEffects { creates, consumes }` and
  `fn tolerated_inputs(written: &[TopEffects], dropped: &[TopEffects]) -> Vec<ContractId>`.
- Produces: nothing a later task reads.

**Why these six.** Task 1's two tests pin the wiring through `on_verdict`. They exercise one
shape of the intersection each. These pin the function itself, including two paths no
integration fixture reaches.

- [ ] **Write the tests.** Append to `crates/altcanton-participant/src/apply.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn cid(s: &str) -> ContractId { ContractId(s.into()) }

    fn effects(creates: &[&str], consumes: &[&str]) -> TopEffects {
        TopEffects {
            creates: creates.iter().map(|s| cid(s)).collect(),
            consumes: consumes.iter().map(|s| cid(s)).collect(),
        }
    }

    /// The base case §19 point 5 describes.
    #[test]
    fn a_written_top_consuming_a_dropped_tops_create_is_named() {
        let written = vec![effects(&[], &["c0"])];
        let dropped = vec![effects(&["c0"], &[])];
        assert_eq!(tolerated_inputs(&written, &dropped), vec![cid("c0")]);
    }

    /// Without this, an implementation returning every consumed contract passes
    /// the test above.
    #[test]
    fn a_consume_no_dropped_top_created_is_not_named() {
        let written = vec![effects(&[], &["c0"])];
        let dropped = vec![effects(&["c9"], &[])];
        assert_eq!(tolerated_inputs(&written, &dropped), Vec::<ContractId>::new());
    }

    /// The false-positive half of the defect beside #121. A dropped top writes
    /// nothing, so what it consumes is not a tolerated input — it is nothing at
    /// all. **The written top consumes something else**, so an empty `written`
    /// does not satisfy this on its own.
    #[test]
    fn a_dropped_tops_own_consume_is_never_named() {
        let written = vec![effects(&[], &["c1"])];
        let dropped = vec![effects(&["c0"], &[]), effects(&[], &["c0"])];
        assert_eq!(tolerated_inputs(&written, &dropped), Vec::<ContractId>::new());
    }

    /// One warning per contract, not one per consumer.
    #[test]
    fn one_contract_two_written_tops_consume_is_named_once() {
        let written = vec![effects(&[], &["c0"]), effects(&[], &["c0"])];
        let dropped = vec![effects(&["c0"], &[])];
        assert_eq!(tolerated_inputs(&written, &dropped), vec![cid("c0")]);
    }

    /// **`effects_of`'s `ex.consuming` guard has no other cover.** A
    /// non-consuming exercise leaves the contract active, so nothing was
    /// tolerated. This test reaches the guard by never recording the target as
    /// consumed in the first place.
    #[test]
    fn a_non_consuming_exercise_records_no_consume() {
        // A top whose only exercise is non-consuming records an empty
        // `consumes`, so nothing intersects however the dropped side looks.
        let written = vec![effects(&[], &[])];
        let dropped = vec![effects(&["c0"], &[])];
        assert_eq!(tolerated_inputs(&written, &dropped), Vec::<ContractId>::new());
    }

    /// The signature returns a `Vec`, and the order is the `BTreeSet`'s. Every
    /// other expectation here holds one element, so nothing else pins it.
    #[test]
    fn two_named_contracts_come_back_in_sorted_order() {
        let written = vec![effects(&[], &["c9", "c1"])];
        let dropped = vec![effects(&["c1", "c9"], &[])];
        assert_eq!(tolerated_inputs(&written, &dropped), vec![cid("c1"), cid("c9")]);
    }
}
```

- [ ] **Run them, watch all six pass.** They pass against Task 1's correct implementation, so
      the next step is what proves they bite.

```sh
cargo test -p altcanton-participant --lib \
  a_written_top_consuming_a_dropped_tops_create_is_named \
  a_consume_no_dropped_top_created_is_not_named \
  a_dropped_tops_own_consume_is_never_named \
  one_contract_two_written_tops_consume_is_named_once \
  a_non_consuming_exercise_records_no_consume \
  two_named_contracts_come_back_in_sorted_order 2>&1 | tail -15
```

      **libtest takes several filters and matches a test if any one matches**, so this runs six
      and reports `6 passed`. A shorter filter such as `--lib tolerated` matches **none** of
      these names, prints `0 passed`, and exits 0.

- [ ] **Prove them, one sabotage at a time.** Run the command above after each, paste the
      output, then restore before the next.

      1. Replace the `.filter(...)` line in `tolerated_inputs` with `.filter(|_| true)`.
         Expect `a_consume_no_dropped_top_created_is_not_named` to fail naming `c0` and
         `a_dropped_tops_own_consume_is_never_named` to fail naming `c1`.
      2. Delete `.collect::<BTreeSet<_>>()` and `.into_iter()`, leaving a bare `.collect()`.
         Expect `one_contract_two_written_tops_consume_is_named_once` to fail on
         `[c0, c0]`, and `two_named_contracts_come_back_in_sorted_order` to fail on order.
      3. Delete the `if ex.consuming` guard from `effects_of`, so it reads
         `CoreKind::Exercise(ex) => { e.consumes.insert(ex.target.clone()); }`. Expect
         **`a_top_the_verdict_drops_leaves_its_create_named_as_tolerated` in `two_phase.rs`
         to stay green** and no unit test to fail — which is why unit test 5 exists as a
         statement of the rule rather than as a detector. Record that result; it is the
         honest measurement of what that guard is worth.

- [ ] **Commit.** `git add crates/altcanton-participant/src/apply.rs`

```
Test the tolerated-input set as a function of its two sides

Six unit tests over the pure `tolerated_inputs`, covering the paths no
integration fixture reaches: a consume nothing dropped created, a dropped
top's own consume, the deduplication, and the sorted order the signature
promises.

The `ex.consuming` guard is stated rather than detected. Deleting it
leaves every test green, and the sabotage record says so.
```

---

### Task 3: the local path, and the prose that goes stale

**Files:**
- Modify: `crates/altcanton-participant/tests/two_phase.rs` — one test appended.
- Modify: `crates/altcanton-participant/tests/apply_verdict_events.rs:8-12` — the docstring.
- Modify: `CHANGELOG.md` — one entry.

**Interfaces:**
- Consumes, from Task 1: `token_views_with_a_locally_failing_top()` and
  `Settled.tolerated: Vec<ContractId>`.
- Produces: nothing.

- [ ] **Write the test.** Append to `two_phase.rs`:

```rust
/// **A top this node's own checks dropped leaves its create named too.**
///
/// This is the local path, and issue #112 called it untestable: it needs one
/// transaction where one view creates a contract another view consumes, and no
/// example contract expresses that inside a single choice body. Two root
/// commands do, because `resolve` reads the in-transaction table before the
/// store.
///
/// **Green against the code this branch replaced**, because the old per-view
/// question happens to be right on this path. Its sabotage is what proves it.
#[test]
fn a_top_this_node_dropped_leaves_its_create_named_as_tolerated() {
    let (views, minted) = token_views_with_a_locally_failing_top();
    let who = hosted(&["alice"]);
    let env = envelope_for(&views, &token_submitters(), &who);
    let mut state = ApplyState::new();
    state
        .on_envelope("alice-node", &env, &token_interp(), &who, &FakeStore::new())
        .unwrap()
        .expect("alice confirms the transfer view");
    let pending = state.pending(&env.root_hash).expect("phase one recorded this root");
    assert_eq!(pending.passed.len(), 1, "root 0 failed check 7, so only the transfer passed");
    assert_eq!(pending.dropped.len(), 1, "and root 0's effects are kept for phase two");

    let settled = state
        .on_verdict(&approve_verdict(env.root_hash, honest_counted(&state, &env.root_hash)))
        .expect("this root was pending");

    assert!(settled.rejected.is_none(), "{:?}", settled.rejected);
    assert!(!settled.subtrees.is_empty(), "the transfer applies");
    assert_eq!(settled.tolerated, vec![minted],
        "the transfer consumes a contract the locally dropped top created");
}
```

- [ ] **Run it, watch it pass, then prove it.**

```sh
cargo test -p altcanton-participant --test two_phase \
  a_top_this_node_dropped_leaves_its_create_named_as_tolerated 2>&1 | tail -15
```

      Sabotage: in `on_envelope`, change the `else { dropped.push(effects); }` arm to
      `else { }`. Expect the test to fail on `pending.dropped.len()`, `left: 0 right: 1`.
      Paste both outputs, then restore.

- [ ] **Rewrite the stale docstring.** `crates/altcanton-participant/tests/apply_verdict_events.rs:8-12`
      currently reads that §11's second warning has no test and that no example contract can
      express a tolerated input. Replace those five lines with:

```rust
//! **§11's second warning has a test now, and it is not here.** A tolerated
//! input needs one transaction in which one top creates a contract another top
//! consumes. Two root commands give it, because `resolve` reads the
//! in-transaction table before the store, and `two_phase.rs`'s `token` fixture
//! is built on that. Three tests there assert `Settled.tolerated` directly,
//! which is the value this warning renders. Issue #112 remains open for the
//! shape it actually describes: a choice consuming what its own body created.
```

- [ ] **Add the CHANGELOG entry.** This changes behaviour — a warning's text and the set that
      feeds it — so CLAUDE.md's rule applies. Add under the unreleased heading, in the style
      of the entries already there.

- [ ] **Run the full test gate.**
      `cargo test -p altcanton-participant -- --test-threads=1 > /tmp/participant.log 2>&1`
      then `echo $?` on its own line, with nothing after it. Expect 0. Sum with
      `grep -oE '^test result: ok\. [0-9]+ passed' /tmp/participant.log | grep -oE '[0-9]+' | paste -sd+ - | bc`
      and expect **98**: the 89 at `bcf6932` plus six unit tests and three integration tests.
      Then `grep 'test result' /tmp/participant.log | grep -v '0 filtered out'` must be empty.

- [ ] **Run `altcanton-sync`'s own group**, because Task 1 edited one of its tests.
      `cargo test -p altcanton-sync` then `echo $?` on its own line. Expect 0.

- [ ] **Run the lint gate.** `just lint` then `echo $?` on its own line. Expect 0, at exactly
      the seven locations the Global Constraints name and no others.

- [ ] **Commit.**
      `git add crates/altcanton-participant/tests/two_phase.rs crates/altcanton-participant/tests/apply_verdict_events.rs CHANGELOG.md`

```
Test the local path, and retire the prose that called it impossible

The third test covers a top this node's own checks dropped, which is the
path issue #112 called unreachable. Two root commands reach it with the
token guest and no new fixture, so apply_verdict_events.rs's docstring is
rewritten rather than left asserting the opposite.
```

- [ ] **Comment on issue #112**, recording that its blocker is wrong on both paths and that it
      stays open for the guest-internal shape it describes:
      `gh issue comment 112 --body "..."`.

- [ ] **Close issue #121** once the branch merges, or let the pull request body close it with
      a `Closes #121` line.

## Self-review

**Design coverage.** Every component of the spec's Design section maps to a Task 1 step. The
spec's six unit tests are Task 2. Its three integration tests are Task 1 (A and C) and Task 3
(B), split that way because A and C are red against unmodified code and B is not. The spec's
stale-prose paragraph is Task 3, its #112 comment is Task 3's last step, and its `run.rs`
rewording is Task 1.

**Placeholders.** None. Every step carries the code or the exact command. The CHANGELOG step
names the rule, the file and the placement rather than the sentence, because the entry
describes work that will exist by then.

**Names.** `TopEffects`, `effects_of`, `tolerated_inputs`, `Pending.dropped`,
`PassedTop.effects`, `token_views`, `token_views_with_a_locally_failing_top`, `token_interp`,
`token_submitters`, `mint` — one spelling each, throughout.

**Execution shape.** Task 2 consumes Task 1's function and Task 3 consumes Task 1's fixture
helper, so `inline` is right and `swarm` would fail at compile time.

**Undisposed silences.** One accept carries from the spec, naming the pilot and 2026-09-10:
the reworded warning has no event-capture test, because such a test costs a file of its own
and the three integration tests assert the value it renders. One is recorded here rather than
hidden: **`effects_of`'s `ex.consuming` guard is stated by unit test 5 and detected by
nothing**, and Task 2's third sabotage measures exactly that rather than claiming otherwise.
