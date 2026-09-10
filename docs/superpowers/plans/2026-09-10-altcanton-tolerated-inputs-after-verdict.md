# Tolerated Inputs After the Verdict — Implementation Plan

**Goal:** compute §19 point 5's tolerated-input set in phase two, over the tops that
survive the verdict, so it is right whichever phase dropped a top.
**Architecture:** `altcanton-participant`'s apply path records each top's created and
consumed contracts in phase one and computes the tolerated set in phase two.
`tolerated_inputs` becomes a pure function over two slices of `TopEffects`, so its logic
is unit-testable without a guest, and `on_verdict` supplies the partition only it knows.
**Spec:** `docs/superpowers/specs/2026-09-10-altcanton-tolerated-inputs-after-verdict-design.md`
**Execution:** inline — two tasks, and Task 2's tests consume the types and semantics
Task 1 produces, so they cannot run concurrently.

## Global Constraints

- rustc 1.97.1, the pin in `rust-toolchain.toml`. No bump.
- No new dependencies, in any crate.
- No `.wasm` fixture may change. The six files in
  `crates/altcanton-execution/tests/fixtures/` stay as they are, so issue #30 stays out.
- One crate changes: `altcanton-participant`. `altcanton-validation`, `altcanton-model`
  and `altcanton-view` are read, never edited.
- The verifying command is `cargo test -p altcanton-participant -- --test-threads=1`,
  and it must exit 0 with no failures.
- `just lint` must exit 0 at exactly the seven pre-existing warning locations:
  `altcanton-execution/tests/conformance.rs:110`, `altcanton-view/src/pipeline.rs:61`
  and `:508`, `altcanton-view/tests/e2e_multi_participant.rs:73`,
  `altcanton-ledger/src/lib.rs:28`, and `altcanton-ledger/examples/demo.rs:5` and `:7`.
- The `token` guest is the fixture for the verdict-time case.
  `crates/altcanton-execution/tests/fixtures/token.wasm` already exists and is not rebuilt.
- Every new test must be shown to fail before it is shown to pass, by sabotage of the
  line it claims to pin, with both outputs pasted.
- `cargo fmt` is not a gate here. Never reformat an existing line; write a new line in
  the style of the file it joins.

---

### Task 1: the effects record, the pure function, and both phases

**Files:**
- Modify: `crates/altcanton-participant/src/apply.rs` — `PassedTop` at 24-32 (rustdoc
  from 24, struct at 29), `Pending`'s `tolerated` field at 52-54, `on_envelope`'s top
  loop at 110-122, its `Pending` insert at 165-174, `on_verdict` at 346-381, and
  `tolerated_inputs` at 434-484, rustdoc included, deleted and replaced.

**`pub tolerated: Vec<ContractId>` appears twice in this file**, at 54 on `Pending` and
at 297 on `Settled`. **Only the one at 54 is deleted.** `Settled` keeps its field, its
type and its meaning; `run.rs` reads it and does not change. Deleting the wrong one
breaks `run.rs:194` and looks like a merge error rather than a mistake.
- Test: `crates/altcanton-participant/src/apply.rs`, a new `#[cfg(test)] mod tests` at
  the end of the file. `crates/altcanton-participant/src/submission.rs` sets the
  precedent for a unit-test module in this crate's `src`.

**Interfaces:**
- Consumes: nothing from an earlier task.
- Produces:
  - `pub struct TopEffects { pub creates: BTreeSet<ContractId>, pub consumes: BTreeSet<ContractId> }`
  - `pub struct PassedTop { pub views: Vec<Hash>, pub subtree: Action, pub effects: TopEffects }`
  - `Pending`'s field `pub dropped: Vec<TopEffects>`, replacing `pub tolerated: Vec<ContractId>`
  - `fn tolerated_inputs(written: &[TopEffects], dropped: &[TopEffects]) -> Vec<ContractId>`
  - `Settled.tolerated` keeps its type, `Vec<ContractId>`, and its only consumer,
    `crates/altcanton-participant/src/run.rs:194`, does not change.

- [ ] **Add the type and a stub, so the tests below have something to call.**
      Put this immediately above the existing `pub struct PassedTop`:

```rust
/// One top's contribution to §19 point 5's set.
///
/// **Both halves are per top, and that is the whole point.** A top is written
/// whole or not at all: `on_envelope` admits one only when every view of it
/// passed, and `on_verdict` drops one whole when the verdict credits none of
/// its views. A set keyed per view answers a question nothing acts on, which
/// is the defect issue #121 names and the one beside it.
#[derive(Default)]
pub struct TopEffects {
    /// Contracts this top's views create.
    pub creates: BTreeSet<ContractId>,
    /// Contracts this top's views consume, from consuming exercises alone.
    pub consumes: BTreeSet<ContractId>,
}
```

      And replace the whole of the existing `tolerated_inputs` — `apply.rs:434-484`,
      from the rustdoc line `/// §19's fifth point.` through the closing `.collect()` —
      with this stub, keeping the `use` lines at the top of the file untouched:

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
fn tolerated_inputs(_written: &[TopEffects], _dropped: &[TopEffects]) -> Vec<ContractId> {
    Vec::new()
}
```

      `CoreKind` is imported at `apply.rs:19` and stays imported; the stub does not use
      it, and the implementation below does.

- [ ] **Write the failing tests.** Append to `crates/altcanton-participant/src/apply.rs`:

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
    /// all. The written top here consumes something else, so the assertion is
    /// not satisfied by an empty `written`.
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
}
```

- [ ] **Run them, watch two fail.**
      `cargo test -p altcanton-participant --lib tolerated 2>&1 | tail -20`
      Expect `a_written_top_consuming_a_dropped_tops_create_is_named` and
      `one_contract_two_written_tops_consume_is_named_once` to fail with
      `left: [] right: [ContractId("c0")]`. The other two pass against the stub, and
      the sabotage step below is what proves they bite.

- [ ] **Implement the pure function.** Replace the stub body:

```rust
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
```

- [ ] **Run them, watch all four pass.**
      `cargo test -p altcanton-participant --lib tolerated 2>&1 | tail -10`

- [ ] **Prove the two that passed first time.** Replace the `filter` line with
      `.filter(|_| true)` and run the same command. Expect
      `a_consume_no_dropped_top_created_is_not_named` and
      `a_dropped_tops_own_consume_is_never_named` to fail, naming `c0` and `c1`
      respectively. Paste both outputs, then restore the `filter`.

- [ ] **Add the per-top walk.** Put this immediately below `tolerated_inputs`:

```rust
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

- [ ] **Carry the effects on a passed top.** Change `PassedTop` to:

```rust
pub struct PassedTop {
    pub views: Vec<Hash>,
    pub subtree: Action,
    /// What this top writes, if the verdict lets it. §19 point 5.
    pub effects: TopEffects,
}
```

- [ ] **Replace `Pending`'s `tolerated` field.** Delete `apply.rs:52-54`, these three
      lines — **the ones inside `pub struct Pending`, not the field of the same name on
      `Settled` at 297**:

```rust
    /// Contracts a kept view consumes that a discarded view created. §19 point
    /// 5: the apply path names every one of them, in a warning of its own.
    pub tolerated: Vec<ContractId>,
```

      and put this in their place:

```rust
    /// The effects of every top this participant's own checks dropped. **Only
    /// `creates` is read.** A dropped top writes nothing, so what it consumes is
    /// not a tolerated input; a verdict-dropped top joins this list in
    /// `on_verdict`, which is where the two sources of a drop meet.
    pub dropped: Vec<TopEffects>,
```

- [ ] **Record both sides in phase one.** Replace `on_envelope`'s top loop, currently
      `apply.rs:110-122`, with:

```rust
        let mut passed: Vec<PassedTop> = Vec::new();
        let mut dropped: Vec<TopEffects> = Vec::new();
        let mut lock_ids: Vec<ContractId> = Vec::new();
        let mut at = 0usize;
        for top in &env.tops {
            let n = views_in_order(&top.view).len();
            let all_ok = verdicts[at..at + n].iter().all(|v| v.outcome.is_ok());
            let effects = effects_of(&top.view);
            // **A top that does not reassemble is dropped too.** It writes
            // nothing, so its creates belong beside a failing top's rather than
            // beside a written one's.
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

      Then delete the line `let tolerated = tolerated_inputs(env, &verdicts);` and change
      the `Pending` literal at `apply.rs:165` so its `tolerated,` field reads `dropped,`.

- [ ] **Compute it in phase two.** In `on_verdict`, replace the block that currently
      runs from `let mut dropped_views = 0usize;` to the end of the `subtrees` binding
      with:

```rust
        let mut dropped_views = 0usize;
        let mut dropped: Vec<TopEffects> = p.dropped;
        let mut written: Vec<TopEffects> = Vec::new();
        let subtrees = if rejected.is_some() {
            // **Nothing is written, so `written` stays empty and the set below
            // is empty with it.** `run.rs` writes its tolerated warning before
            // it reads `rejected`, so a set built from `p.passed` here would
            // claim a view was applied on a verdict that applied none.
            for t in p.passed { dropped.push(t.effects); }
            Vec::new()
        } else {
            let mut subtrees = Vec::new();
            for t in p.passed {
                // A top holding a view the verdict never credited is dropped
                // whole, exactly as a top holding a locally discarded view
                // already is: no verdict blessed it for this participant.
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
        let tolerated = tolerated_inputs(&written, &dropped);
```

      Then change the `Settled` literal's `tolerated: p.tolerated,` to `tolerated,`.

- [ ] **Build and run the crate.**
      `cargo test -p altcanton-participant -- --test-threads=1`
      then `echo $?` on its own, with nothing after it. Expect 0. `two_phase.rs` does not
      reference `Pending.tolerated`, measured 2026-09-10 by
      `rg '\.tolerated' crates/`, which named `src/apply.rs` and `src/run.rs` alone.

- [ ] **Commit.**
      `git add crates/altcanton-participant/src/apply.rs`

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

Two defects beside #121 close with it. The old question was per view
where a top is written per top, so a passing view inside a failing top
counted as kept. And a rejected verdict now tolerates nothing, because
nothing is written, which stops run.rs's warning claiming otherwise.
```

---

### Task 2: the three tests that pin the wiring

**Files:**
- Modify: `crates/altcanton-participant/tests/two_phase.rs` — the module docstring at
  1-18, the `use` block at 20-33, and three new tests appended at the end.

**Interfaces:**
- Consumes, from Task 1:
  - `TopEffects { creates, consumes }` and `Pending.dropped: Vec<TopEffects>`
  - `Settled.tolerated: Vec<ContractId>`, computed at verdict time
- Produces: nothing a later task reads.

**Why these three, and not one.** The unit tests in Task 1 pin the computation. They
cannot see that phase two calls it with the wrong partition, which is exactly issue #121.
These pin the wiring.

- [ ] **Widen the module docstring.** The file's header says the fixture is `disclosure`
      and explains why. Replace its fourth paragraph, the one beginning
      `//! **The fixture is `disclosure`, not `counter`, and that is deliberate.**`, so
      it keeps every word it has and gains this paragraph after it:

```rust
//! **One fixture below is `token` instead, and issue #121 is why.** That case
//! needs one top to create a contract another top consumes, with the creating
//! top held but never answered for. `Token`'s signatory is its issuer and its
//! observer is its owner, so a mint gives a view whose owner is a *plain*
//! informee; `Transfer` is consuming, so a second root consuming that mint
//! gives the second top. `disclosure` gives the plain informee and no consuming
//! choice, and `counter` gives the consuming choice and no plain informee.
```

- [ ] **Add the imports.** The `use` block gains:

```rust
use altcanton_model::transaction::Action;
```

      `ReasonCode` is already imported, at line 30 of the
      `altcanton_validation::{...}` block, and `ContractId` at line 22. `Verdict` and
      `ViewRejection` are in that same block at line 32. Nothing else is added.

- [ ] **Add the token fixture.** Append to the helpers, above the tests:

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
/// **Measured 2026-09-10, and every claim here comes from that run:**
///
/// - Root 0 creates the token. Its view informs `acme: Confirming, alice:
///   Plain`, because `Token` signs with its issuer and observes with its owner.
/// - Root 1 exercises the consuming `Transfer` on it. Its view informs `acme:
///   Confirming, alice: Confirming`, over one subview for the successor create
///   informing `acme: Confirming, bob: Plain`.
/// - `envelope_for` gives a node hosting `alice` **two tops**, and phase one
///   reports `passed_tops=2` and `discarded=0`.
///
/// **So a node hosting `alice` alone holds two tops and answers for one view.**
/// That is design section 5's shape — a view it holds and never answers for —
/// and it is what lets a verdict omit root 0 without tripping check 3.
///
/// The id comes from running root 0 alone first. It derives from the
/// transaction seed and the root position (`altcanton-model::derive_node_seed`
/// and `derive_contract_id`), and neither changes below, so the second run
/// mints the same contract. `Interpreter::run_commands` shares one builder
/// across commands and `resolve` reads that in-transaction table before the
/// store, which is what lets root 1 name root 0's create.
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
```

- [ ] **Write the three failing tests.** Append to the end of the file:

```rust
/// Issue #121. **A top the verdict drops writes nothing, so a kept top
/// consuming its create tolerated an input, and §19 point 5 names it.**
///
/// Computing the set in phase one cannot see this. Both tops pass every local
/// check here — measured 2026-09-10, `passed_tops=2` and `discarded=0` — so the
/// verdict is the only thing that drops root 0.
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
#[test]
fn a_reject_verdict_tolerates_nothing_because_it_writes_nothing() {
    let (views, _minted) = token_views();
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

/// **A top this node's own checks dropped keeps its creates for phase two.**
///
/// This is the attribution rule. `tolerated_inputs` asked its question per view
/// until issue #121; a top is written per top, so a passing view inside a
/// failing top counted as kept and its create escaped the dropped set.
///
/// `corrupt` fails **both** of top 1's views and neither of top 0's, which its
/// own docstring records.
#[test]
fn a_top_this_node_dropped_records_its_creates_for_the_verdict() {
    let mut views = two_top_views();
    corrupt(&mut views, 1);
    let env = envelope(&views, &["alice", "bob"]);
    let mut state = ApplyState::new();
    state
        .on_envelope("node", &env, &interp(), &hosted(&["alice", "bob"]), &sound_store())
        .unwrap()
        .expect("it confirms the views of the top that survived");
    let pending = state.pending(&env.root_hash).expect("phase one recorded this root");

    assert_eq!(pending.passed.len(), 1, "top 1 failed, so only top 0 passed");
    assert_eq!(pending.dropped.len(), 1, "and top 1's effects are kept for phase two");
    // `corrupt` writes this literal id over the create in top 1's subview, so
    // that is the id the dropped top is recorded as creating. A derived id here
    // would mean `corrupt` stopped corrupting.
    assert!(
        pending.dropped[0].creates.contains(&ContractId("not-derived-from-any-seed".into())),
        "a dropped top's creates are what a kept top's consumes are tolerated against: {:?}",
        pending.dropped[0].creates,
    );
}
```

- [ ] **Run them, watch the first fail.**
      `cargo test -p altcanton-participant --test two_phase 2>&1 | tail -30`
      All three pass against Task 1's code, because Task 1 is the fix. **That is the
      wrong order for the first one**, so run it against the old behaviour: in
      `on_verdict`, replace `let tolerated = tolerated_inputs(&written, &dropped);` with
      `let tolerated = tolerated_inputs(&written, &p_dropped_only);` — that is, pass only
      the tops phase one dropped, by binding `let p_dropped_only = dropped.clone();`
      before the `if rejected.is_some()` block and leaving the verdict-dropped tops out
      of it. `TopEffects` needs `#[derive(Clone)]` for the sabotage alone; remove both
      afterwards. Expect
      `a_top_the_verdict_drops_leaves_its_create_named_as_tolerated` to fail with
      `left: [] right: [ContractId("bdd4b071…")]`, and the other two to pass. Paste the
      output, then restore.

- [ ] **Prove the second.** Move `let tolerated = tolerated_inputs(&written, &dropped);`
      above the `if rejected.is_some()` block and build `written` from `p.passed`
      unconditionally. Expect
      `a_reject_verdict_tolerates_nothing_because_it_writes_nothing` to fail on a
      non-empty set. Paste the output, then restore.

- [ ] **Prove the third.** In `on_envelope`, change the `else { dropped.push(effects); }`
      arm to `else { }`. Expect
      `a_top_this_node_dropped_records_its_creates_for_the_verdict` to fail on
      `pending.dropped.len()`, `left: 0 right: 1`. Paste the output, then restore.

- [ ] **Run the whole group.**
      `cargo test -p altcanton-participant -- --test-threads=1 > /tmp/participant.log 2>&1`
      then `echo $?` on its own, with nothing after it. Expect 0. Then sum with
      `grep -oE '^test result: ok\. [0-9]+ passed' /tmp/participant.log | grep -oE '[0-9]+' | paste -sd+ - | bc`
      and expect 96: the 89 at `bcf6932` plus four unit tests and three integration
      tests. Then check no child test binary inflated it:
      `grep 'test result' /tmp/participant.log | grep -v '0 filtered out'` must be empty.

- [ ] **Run the lint gate.** `just lint` then `echo $?` on its own. Expect 0, at exactly
      the seven locations the Global Constraints name and no others.

- [ ] **Commit.**
      `git add crates/altcanton-participant/tests/two_phase.rs`

```
Pin the tolerated-input set against a verdict that drops a top

Three tests, one per path into §19 point 5's warning. The first is issue
#121 itself: acme mints a token to alice and alice transfers it, in one
transaction of two roots, so a node hosting alice holds the mint as a
view it never answers for. A verdict omitting that view drops the top,
and the transfer then consumes a contract nothing wrote.

The second holds the rejected path, where nothing is written and nothing
may be tolerated. The third holds phase one's attribution: a top this
node dropped keeps its creates for phase two.

The token fixture is why this file now loads two guests. disclosure
gives a plain informee and no consuming choice; counter gives the
consuming choice and no plain informee; token gives both.
```

---

## Self-review

**Design coverage.** The design's Design section lists five components: `TopEffects`
(Task 1, step 1), `PassedTop.effects` (Task 1, step 7), `Pending.dropped` (Task 1, step
8), the pure `tolerated_inputs` (Task 1, steps 1 and 4), and the phase-one and phase-two
flows (Task 1, steps 9 and 10). Its Testing section lists five unit tests and two
integration tests; this plan carries **four** unit tests and **three** integration tests,
and the difference is deliberate. The design's fifth unit test — an empty `written` yields
an empty set — cannot fail against any implementation that filters over `written`, so it
is vacuous at the function level. It moves to
`a_reject_verdict_tolerates_nothing_because_it_writes_nothing`, where it can fail, and
that is the third integration test.

**Placeholders.** None. Every step carries the code or the exact command.

**Names.** `TopEffects`, `effects_of`, `tolerated_inputs`, `Pending.dropped`,
`PassedTop.effects`, `token_views`, `token_interp`, `token_submitters`, `mint` — each
appears with one spelling throughout.

**Execution shape.** Task 2's Consumes block names types Task 1 produces, so the header's
`inline` is right and `swarm` would fail at compile time.

**Undisposed silences.** Two accepts carry from the design, both naming the pilot and
2026-09-10: defect 2's end-to-end consequence needs issue #112, and the `run.rs` warning
text is not pinned by an event-capture test. One is added here: **the sabotage for the
first integration test needs a temporary `#[derive(Clone)]` on `TopEffects`**, which the
step says to remove. A reviewer should check it is gone.
