# Verdict Privacy Implementation Plan

**Goal:** the mediator delivers each verdict only to the participants that took part in the
transaction, and tells each one only about the views it received.
**Architecture:** `Aggregator` gains a recipient map built from the informee tree and the mediator's
topology, mirroring the submitter's own addressing. `settle_finished` then sends one envelope per
recipient, each carrying a `Verdict` whose `counted` list is filtered to that recipient's views and
whose reject detail is gated on a new `reject_view_hash` field. The `check_tree` rejection path
keeps broadcasting, because its verdict names no party and its recipients would be attacker-authored.
**Spec:** `docs/superpowers/specs/2026-09-08-altcanton-verdict-privacy-design.md`
**Execution:** relay — Task 3 consumes both Task 1's `reject_view_hash` and Task 2's `recipients()`,
Tasks 4 and 5 consume Task 3's delivery, and Tasks 1, 2 and 3 all edit
`crates/altcanton-sync/src/mediator.rs`, so nothing may run concurrently. Task 5 changes
`audit_verdict`'s signature, which Task 4 asserts against, so Task 4 must land first.

## Global Constraints

- The toolchain is `rustc 1.97.1`, pinned in `rust-toolchain.toml` with components
  `["rustfmt", "clippy"]` and target `wasm32-wasip1`. Do not raise it.
- `Verdict` gains exactly one wire field: `optional bytes reject_view_hash = 5`, in
  `crates/altcanton-proto/proto/confirmation.proto`. Field numbers 1 to 4 keep their meanings.
- `CountedResponse` keeps all three fields: `bytes view_hash = 1`, `string party = 2`,
  `bool approve = 3`.
- `audit_verdict` in `crates/altcanton-participant/src/apply.rs` keeps its three checks. **Task 5
  changes check 2's quantifier and its return type** to
  `Result<Vec<Hash>, ViewRejection>`, per design section 5. Checks 1 and 3 are untouched.
- `ReasonCode` stays a closed set of 16 variants, listed in
  `crates/altcanton-validation/src/reason.rs:14`. This work adds none.
- `Envelope`, `SubmitRequest`, `SubscribeRequest` and `SequencedMessage` do not change.
- One verdict is one sequenced batch. The mediator calls `SequencerHandle::submit` once per verdict,
  whatever the recipient count.
- The mediator reads topology at the request's own sequence, never a later one — it passes
  `self.seq` to every `hosts` call. `Topology::hosts` ignores its `_seq` argument today
  (`topology.rs:27`); passing the request's sequence is what makes the rule true when #110 lands.
- The mediator's per-participant view selection must equal `envelope_for`'s for the same views and
  the same party set — every hash, in both directions.
- The suite runs in the six groups `CLAUDE.md` lists, never one command. The baseline is 640 tests
  passing at `dfd4273`, in groups of 497, 83, 18, 28, 6 and 8.
- `just lint` must exit 0 at the seven pre-existing warning locations, and
  `cargo clippy -p altcanton-sync -- -D warnings` must exit 0. This work adds no location.
- `cargo fmt --all --check` is not a gate. Never reformat an existing line; write a new line in the
  style of the file it joins.
- Stage new files by name. `git status --short | grep -v '^??'` drops untracked files.

---

### Task 1: `Verdict` carries the view whose rejection settled it

**Files:**
- Modify: `crates/altcanton-proto/proto/confirmation.proto:81-83`
- Modify: `crates/altcanton-validation/src/confirmation.rs:46-52` — the `Verdict` struct
- Modify: `crates/altcanton-proto/src/confirmation.rs:399-415`
- Modify: `crates/altcanton-sync/src/mediator.rs` — `settle` at 363-366 and its four callers at
  330, 341, 349 and 358, plus the `check_tree` verdict literal at 510-511
- Test: `crates/altcanton-proto/tests/confirmation_wire.rs` (append two tests; update three
  constructions at lines 317, 346, 363)
- Test: `crates/altcanton-sync/tests/mediator_aggregation.rs` (append two tests)
- Test: `crates/altcanton-sync/tests/mediator_service.rs` — extend
  `a_silent_network_times_out_on_the_wall_clock`, per the "cover the paths" step below
- Modify: `crates/altcanton-participant/tests/two_phase.rs:397, 516, 629` — add
  `reject_view_hash: None` to three `Verdict` literals so the crate compiles.

**Interfaces:**
- Consumes: nothing.
- Produces: `altcanton_validation::confirmation::Verdict` gains
  `pub reject_view_hash: Option<Hash>`. `Aggregator::settle` becomes
  `fn settle(&mut self, approve: bool, reason: Option<ViewRejection>, reject_view_hash: Option<Hash>)`.

- [ ] **Write the failing test.** Append to `crates/altcanton-proto/tests/confirmation_wire.rs`:

```rust
// §7.1's per-recipient narrowing gates a participant's reject detail on this
// field, so a verdict that lost it would hand the detail to every recipient.
// **The `Some` fixture is the one that proves the field travels.** An absent
// `optional bytes` decodes to `None`, which is exactly what a dropped field
// produces, so a `None`-only fixture would prove nothing — the rule this file
// already follows for `CountedResponse.approve`.
#[test]
fn a_verdict_carries_the_view_whose_rejection_settled_it() {
    let v = Verdict {
        root_hash: Hash([1; 32]),
        approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Grounding, "core action 0 needs authority")),
        counted: vec![CountedResponse {
            view_hash: Hash([2; 32]),
            party: PartyId("bob".into()),
            approve: false,
        }],
        reject_view_hash: Some(Hash([2; 32])),
    };
    let wire = encode_verdict(&v);
    assert_eq!(wire.reject_view_hash.as_deref(), Some(&[2u8; 32][..]),
        "the encoder must write the field, not merely accept it");
    assert_eq!(decode_verdict_bytes(&encode_verdict_bytes(&v)).unwrap(), v);
}

// A rejection the mediator authored names no view: §13's timeout, or a tree
// that failed §10's shape checks. The field is absent rather than an empty byte
// string, because `hash_of` refuses anything that is not 32 bytes.
#[test]
fn a_mediator_authored_rejection_carries_no_view_hash() {
    let v = Verdict {
        root_hash: Hash([3; 32]),
        approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Timeout, "no verdict by sequence 15")),
        counted: vec![],
        reject_view_hash: None,
    };
    let wire = encode_verdict(&v);
    assert!(wire.reject_view_hash.is_none());
    assert_eq!(decode_verdict(&wire).unwrap(), v);
}
```

Append to `crates/altcanton-sync/tests/mediator_aggregation.rs`:

```rust
/// §7.1's per-recipient narrowing gates a participant's reject detail on this
/// field. A verdict that did not carry it would hand the detail to every
/// recipient, because `narrow` would have nothing to compare against.
#[test]
fn a_rejecting_answer_names_its_view_in_the_verdict() {
    let t = tree();
    let (root, v0) = (t.root_hash, t.views[0].view_hash);
    let mut a = agg(&t);
    a.on_response(&answer("participant-a", root, v0, "alice", false), &topo());
    let v = a.verdict().expect("one rejection settles the verdict");
    assert!(!v.approve, "{v:?}");
    assert_eq!(v.reject_view_hash, Some(v0));
}

/// A deadline is the mediator's own rejection and it names no view. `narrow`
/// then keeps the detail for every recipient, which is safe because §10 forbids
/// a mediator-authored detail from naming a party.
#[test]
fn a_timeout_verdict_names_no_view() {
    let t = tree();
    let mut a = agg(&t);
    // `agg` starts at sequence 10 with an offset of 5, so 15 is the deadline.
    a.on_sequence(15);
    let v = a.verdict().expect("the sequence deadline settles the verdict");
    assert!(!v.approve, "{v:?}");
    assert_eq!(v.reject_view_hash, None);
}
```

- [ ] **Run it, watch it fail.** `cargo test -p altcanton-proto --test confirmation_wire` and
      `cargo test -p altcanton-sync --test mediator_aggregation`. Both fail to compile:
      `error[E0560]: struct 'Verdict' has no field named 'reject_view_hash'`. A compile failure is
      the honest first red here — the field does not exist yet, so no assertion can run.

- [ ] **Write the minimal implementation.**

`crates/altcanton-proto/proto/confirmation.proto`, replacing the `Verdict` message:

```proto
message Verdict              { bytes root_hash = 1; bool approve = 2; RejectReason reason = 3;
                               repeated CountedResponse counted = 4;
                               optional bytes reject_view_hash = 5; }
```

`crates/altcanton-validation/src/confirmation.rs`, adding a field to `Verdict`:

```rust
    /// The view whose rejecting answer settled this verdict. `None` on an
    /// approve, and `None` for a rejection the mediator authored itself — a
    /// deadline, or a tree that failed §10's shape checks. §7.1's per-recipient
    /// narrowing gates the reason's detail on it: a recipient that did not
    /// receive this view reads the reason code with an empty detail.
    pub reject_view_hash: Option<Hash>,
```

`crates/altcanton-proto/src/confirmation.rs`, in `encode_verdict` and `decode_verdict`:

```rust
// encode_verdict, after `counted`
        reject_view_hash: v.reject_view_hash.map(h),
// decode_verdict, after `counted`
        reject_view_hash: p.reject_view_hash.as_ref().map(|b| hash_of(b)).transpose()?,
```

`crates/altcanton-sync/src/mediator.rs`, `settle` and its **four** callers. `rg -n 'self\.settle\(' crates/altcanton-sync/src/mediator.rs` returns lines 330, 341, 349 and 358; miss any one and the crate fails with `error[E0061]: this method takes 3 arguments but 2 arguments were supplied`:

```rust
    fn settle(&mut self, approve: bool, reason: Option<ViewRejection>,
        reject_view_hash: Option<Hash>)
    {
        self.verdict = Some(Verdict { root_hash: self.root_hash, approve, reason,
            counted: self.counted.clone(), reject_view_hash });
    }
```

In `on_response`, the rejecting arm names the entry's view (line 330):

```rust
                self.settle(false, entry.reason.clone(), Some(entry.view_hash));
```

**And the approving arm at line 341, which is the one an earlier revision of this plan missed.** It
settles every successful transaction, so leaving it out breaks the build before any test runs:

```rust
            self.settle(true, None, None);
```

In `on_sequence` and `on_clock`, the mediator's own rejection names none:

```rust
            self.settle(false, Some(ViewRejection::new(ReasonCode::Timeout,
                format!("no verdict by sequence {}", self.deadline_seq))), None);
```

```rust
            self.settle(false, Some(ViewRejection::new(ReasonCode::Timeout,
                format!("no verdict by time {}", self.deadline_at))), None);
```

In `handle_payload`'s `check_tree` arm:

```rust
            submit_verdict(handle, cfg, &Verdict { root_hash: tree.root_hash, approve: false,
                reason: Some(rejection), counted: Vec::new(), reject_view_hash: None }).await;
```

Then add `reject_view_hash: None` to the three `Verdict` literals in
`crates/altcanton-proto/tests/confirmation_wire.rs` (lines 317, 346, 363) and the three in
`crates/altcanton-participant/tests/two_phase.rs` (lines 397, 516, 629). Each is a struct literal
with no `..Default::default()`, so every one must name the field.

- [ ] **Run it, watch it pass.** In three commands, because two of these crates need Docker
      neighbours kept apart:

```sh
cargo test -p altcanton-proto --test confirmation_wire
cargo test -p altcanton-sync --test mediator_aggregation
docker ps                       # leaked Neo4j containers killed a run on 2026-09-07
cargo test -p altcanton-participant -- --test-threads=1
```

- [ ] **Cover the paths, not just the outcome.** `settle` is reached by three paths and each
      supplies a different `reject_view_hash`. `a_rejecting_answer_names_its_view_in_the_verdict`
      covers `on_response`, `a_timeout_verdict_names_no_view` covers `on_sequence`, and `on_clock`
      is covered by the existing `a_silent_network_times_out_on_the_wall_clock` in
      `mediator_service.rs` — extend that test with
      `assert_eq!(verdict.reject_view_hash, None);` so the third path is asserted rather than
      merely executed.

- [ ] **Sabotage, and record each red.** Two runs, each restored before the next.
      **Deleting the encode line does not compile** — `conf::Verdict` is a struct literal, so
      omitting a field is `error[E0063]`, not a failing assertion. Sabotage it as a dropped value
      instead: change `encode_verdict`'s line to `reject_view_hash: None`, and
      `a_verdict_carries_the_view_whose_rejection_settled_it` must go red on the
      `wire.reject_view_hash.as_deref()` assertion. Then change `on_response`'s
      `Some(entry.view_hash)` to `None`, and `a_rejecting_answer_names_its_view_in_the_verdict` must
      go red. Restore both.

- [ ] **Commit.**

```sh
git add crates/altcanton-proto/proto/confirmation.proto \
        crates/altcanton-validation/src/confirmation.rs \
        crates/altcanton-proto/src/confirmation.rs \
        crates/altcanton-sync/src/mediator.rs \
        crates/altcanton-proto/tests/confirmation_wire.rs \
        crates/altcanton-sync/tests/mediator_aggregation.rs \
        crates/altcanton-sync/tests/mediator_service.rs \
        crates/altcanton-participant/tests/two_phase.rs
git commit -m "Carry the rejecting view's hash on a verdict"
```

---

### Task 2: the aggregator knows who received which views

**Files:**
- Modify: `crates/altcanton-sync/src/mediator.rs:193-260` — the `Aggregator` struct, which opens
  at 193, and `start`
- Modify: `crates/altcanton-sync/src/mediator.rs:516-517` — the one production `start` call
- Modify: `crates/altcanton-sync/tests/mediator_aggregation.rs:61` — the `agg()` helper
- Modify: `crates/altcanton-sync/tests/mediator_events.rs:129` — the other `start` call
- Test: `crates/altcanton-sync/tests/mediator_aggregation.rs` (append a fixture and one test)

**Interfaces:**
- Consumes: nothing from Task 1. It edits the same file, so it runs after.
- Produces:
  ```rust
  pub fn start(node: impl Into<String>, tree: &InformeeTree, topo: &Topology, seq: u64,
      offset: u64, now: u64, backstop: u64) -> Aggregator
  pub fn recipients(&self) -> &BTreeMap<String, BTreeSet<Hash>>
  ```

- [ ] **Write the failing test.** Append to `crates/altcanton-sync/tests/mediator_aggregation.rs`.
      Add these imports to the file's `use` block: `altcanton_participant::confirm::views_in_order`,
      `altcanton_validation::envelope_for`, `altcanton_validation::hash::view_hash`,
      `std::collections::BTreeSet`.

```rust
/// Three levels, and each is a different participant's. alice confirms the
/// root, carol the middle view, bob the leaf, and dave watches the middle view
/// as a plain informee. So bob's participant is reached only by descending past
/// two views that name none of its parties — what `collect_tops` does and what a
/// flat "the views it is an informee of" does not — and dave's is reached only
/// if step one keeps plain informees.
fn three_level_views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction { node_seed: seed(2), parent: None, kind: exercise("u") }],
                inputs: vec![],
                // **dave is plain, and he is what makes step one testable here.**
                // `meets` (`spine.rs:66`) tests every informee regardless of
                // role, so without a plain informee both sides of the agreement
                // agree whether or not step one filters by role, and the test
                // cannot catch a confirming-only step one.
                informees: vec![
                    Informee { party: p("carol"), role: Role::Confirming },
                    Informee { party: p("dave"), role: Role::Plain },
                ],
                threshold: 1,
                subviews: vec![Subview {
                    anchor: Anchor { core_index: 0, position: 0 },
                    view: View {
                        core: vec![CoreAction {
                            node_seed: seed(3), parent: None, kind: create("c1") }],
                        inputs: vec![],
                        informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                        threshold: 1,
                        subviews: vec![],
                    },
                }],
            },
        }],
    }]
}

fn three_party_topo() -> Topology {
    Topology::from_pairs([
        (p("alice"), "participant-a".to_string()),
        (p("bob"), "participant-b".to_string()),
        (p("carol"), "participant-c".to_string()),
        (p("dave"), "participant-d".to_string()),
    ])
}

/// **The disposition for the duplicated selection.** `envelope_for` decides what
/// a recipient receives and the aggregator decides what its verdict tells it
/// about. A mediator that selected fewer views would drop counted entries §11's
/// audit check 2 requires, and every transaction would then reject with
/// `verdict_evidence`. The two cannot share a function — `envelope_for` takes
/// `&[View]` and the mediator holds an `InformeeTree` — so this equality is the
/// only thing holding them together.
#[test]
fn the_mediators_recipient_map_is_the_submitters_own_addressing() {
    let views = three_level_views();
    let submitters = [p("alice")];
    let t = informee_tree(&views, &submitters);
    let topo = three_party_topo();
    let a = Aggregator::start("mediator", &t, &topo, 10, 5, 1_000, 500);

    assert_eq!(a.recipients().len(), 4, "each of the four parties is on its own participant");

    for participant in ["participant-a", "participant-b", "participant-c", "participant-d"] {
        // The party set the submitter builds for this participant: the informee
        // parties this transaction names that topology hosts on it. This is
        // `request.rs:143-150`'s grouping, and deliberately not
        // `Topology::parties_of`, which returns parties this transaction never
        // names.
        let mut parties = BTreeSet::new();
        for v in &t.views {
            for inf in &v.informees {
                if topo.hosts(&inf.party, 10) == Some(participant) {
                    parties.insert(inf.party.clone());
                }
            }
        }
        let env = envelope_for(&views, &submitters, &parties);
        let mut expected = BTreeSet::new();
        for top in &env.tops {
            for v in views_in_order(&top.view) {
                expected.insert(view_hash(v));
            }
        }
        // A fixture that addressed a participant nothing would satisfy the
        // equality below with two empty sets and pin nothing at all.
        assert!(!expected.is_empty(), "the fixture must address {participant} something");
        assert_eq!(a.recipients().get(participant), Some(&expected),
            "{participant}'s verdict views must be the views it was addressed");
    }

    // The shape the flat reading would have got wrong, named so a reader of a
    // failure knows which half moved.
    let a_views = a.recipients().get("participant-a").expect("alice is hosted");
    assert_eq!(a_views.len(), 3,
        "participant-a holds the whole subtree, including two views it is no informee of");
    assert_eq!(a.recipients().get("participant-b").map(|s| s.len()), Some(1),
        "participant-b is addressed the leaf alone");
}
```

- [ ] **Run it, watch it fail.** `cargo test -p altcanton-sync --test mediator_aggregation`. It
      fails to compile: `error[E0599]: no method named 'recipients' found for struct 'Aggregator'`,
      and `Aggregator::start` takes 6 arguments, not 7.

- [ ] **Write the minimal implementation.** In `crates/altcanton-sync/src/mediator.rs`, add a field
      to `Aggregator` after `confirming`:

```rust
    /// Per participant, every view hash that participant received. **Not the
    /// views it is an informee of:** `collect_tops`
    /// (`altcanton-validation/src/spine.rs`) addresses a maximal view with its
    /// whole subtree, so a recipient holds subviews it is no informee of, and
    /// §11's audit check 2 quantifies over all of them. Fixed at `start`.
    recipients: BTreeMap<String, BTreeSet<Hash>>,
```

Change `start`'s signature and build the map:

```rust
    pub fn start(node: impl Into<String>, tree: &InformeeTree, topo: &Topology, seq: u64,
        offset: u64, now: u64, backstop: u64) -> Aggregator
    {
        let node = node.into();
        let mut confirming = BTreeMap::new();
        for v in &tree.views {
            let parties: BTreeSet<PartyId> = v.informees.iter()
                .filter(|i| i.role == Role::Confirming).map(|i| i.party.clone()).collect();
            confirming.insert(v.view_hash, parties);
        }
        let awaited = confirming.clone();
        let recipients = recipient_views(tree, topo, seq, &node);
        Aggregator {
            node,
            root_hash: tree.root_hash,
            seq,
            deadline_seq: seq.saturating_add(offset),
            deadline_at: now.saturating_add(backstop),
            confirming,
            awaited,
            recipients,
            answered: BTreeSet::new(),
            counted: Vec::new(),
            verdict: None,
        }
    }

    /// Per participant, the views it received. `settle_finished` reads it to
    /// address the verdict and to narrow each recipient's body.
    pub fn recipients(&self) -> &BTreeMap<String, BTreeSet<Hash>> { &self.recipients }
```

Add these free functions beside `recompute`:

```rust
/// §6.5's addressing, recomputed over the informee tree. **It must equal
/// `envelope_for`'s selection for the same party set**, because §11's audit
/// check 2 quantifies over every view a recipient received; a narrower map drops
/// counted entries the audit requires and every transaction then rejects with
/// `verdict_evidence`. `the_mediators_recipient_map_is_the_submitters_own_addressing`
/// is what holds the two together.
///
/// **Every view in the tree is reachable from a root**, so this walk sees the
/// same views `awaited` does. `check_tree`'s check 3 refuses a tree whose
/// declared roots are not exactly the views nobody claims, check 2 gives a
/// claimed view one parent, and a claim cycle would be a hash cycle because
/// check 1 recomputes each hash from its own `subview_hashes`. Nothing checks
/// acyclicity and nothing needs to.
fn recipient_views(tree: &InformeeTree, topo: &Topology, seq: u64, node: &str)
    -> BTreeMap<String, BTreeSet<Hash>>
{
    // Step one: each participant's parties, over every informee of every view,
    // plain as well as confirming. A plain informee receives an envelope and
    // records a `Pending`, so it needs the verdict to release it. This is
    // `altcanton_participant::request::confirmation_request`'s own grouping.
    let mut parties: BTreeMap<String, BTreeSet<PartyId>> = BTreeMap::new();
    for v in &tree.views {
        for inf in &v.informees {
            match topo.hosts(&inf.party, seq) {
                Some(host) => {
                    parties.entry(host.to_string()).or_default().insert(inf.party.clone());
                }
                // The warning says this mediator's map and the submitter's
                // disagree, which is the fault worth reporting. It names the
                // view and never the party: §10's rule.
                //
                // **The skip is not free, and saying "nobody hosts it" reads
                // the wrong map.** The submitter's may have placed the party,
                // so a participant can hold a `Pending` for a view no verdict
                // will ever mention. That is the residue the design accepts;
                // it is not a contract lock, because a view that locks one
                // names a party its holder hosts and the subscribe guard
                // proves this map places that party. Issue #117.
                None => tracing::warn!(node = %node, seq = seq, view_hash = %v.view_hash,
                    "an informee of this view resolves to no participant"),
            }
        }
    }

    // Step two: each participant's views, by `collect_tops`'s rule. A view whose
    // informees meet the parties contributes its whole subtree and the walk
    // stops there; one that does not, the walk descends past.
    let by_hash: BTreeMap<Hash, &InformeeView> =
        tree.views.iter().map(|v| (v.view_hash, v)).collect();
    let mut out = BTreeMap::new();
    for (participant, ps) in parties {
        let mut views = BTreeSet::new();
        for root in &tree.root_view_hashes {
            collect_addressed(*root, &by_hash, &ps, &mut views);
        }
        out.insert(participant, views);
    }
    out
}

fn collect_addressed(h: Hash, by_hash: &BTreeMap<Hash, &InformeeView>,
    parties: &BTreeSet<PartyId>, out: &mut BTreeSet<Hash>)
{
    // `check_tree` puts every named hash in the tree, so this reads
    // attacker-influenced data that has already been checked. Returning rather
    // than unwrapping keeps that true if the order of the two ever changes.
    let Some(v) = by_hash.get(&h) else { return };
    if v.informees.iter().any(|i| parties.contains(&i.party)) {
        collect_subtree(h, by_hash, out);
        return;
    }
    for s in &v.subview_hashes { collect_addressed(*s, by_hash, parties, out); }
}

fn collect_subtree(h: Hash, by_hash: &BTreeMap<Hash, &InformeeView>, out: &mut BTreeSet<Hash>) {
    let Some(v) = by_hash.get(&h) else { return };
    // Also the recursion's own floor. A hash cycle is infeasible, and this does
    // not rely on that being true.
    if !out.insert(h) { return; }
    for s in &v.subview_hashes { collect_subtree(*s, by_hash, out); }
}
```

Move the three call sites:

```rust
// crates/altcanton-sync/src/mediator.rs, in handle_payload
        live.insert(tree.root_hash, Aggregator::start(cfg.mediator.clone(), &tree,
            &cfg.parties, msg.sequence, cfg.deadline_offset, now_ms(),
            cfg.deadline_backstop_ms));
// crates/altcanton-sync/tests/mediator_aggregation.rs:61
fn agg(t: &InformeeTree) -> Aggregator {
    Aggregator::start("mediator", t, &topo(), 10, 5, 1_000, 500)
}
// crates/altcanton-sync/tests/mediator_events.rs:129
    let mut a = Aggregator::start("mediator", &t, &topo(), 10, 5, 0, 500);
```

`InformeeView` is already imported in `mediator.rs` (`use altcanton_validation::informee::{InformeeTree, InformeeView};`), and `Topology` and `PartyId` are imported from `altcanton_model`.

- [ ] **Run it, watch it pass.** `cargo test -p altcanton-sync --test mediator_aggregation` and
      `cargo test -p altcanton-sync --test mediator_events`.

- [ ] **Cover the paths, not just the outcome.** `collect_addressed` has two arms and the fixture
      reaches both: `participant-a` takes the meets-and-stop arm at the root, and `participant-b`
      takes the descend arm twice before it. The test's two trailing assertions name each shape, so
      a failure says which arm moved.

- [ ] **Sabotage, and record each red.** Replace `collect_subtree(h, by_hash, out)` with
      `out.insert(h);` — dropping the subtree — and
      `the_mediators_recipient_map_is_the_submitters_own_addressing` must go red on
      `participant-a`'s set. Then make step one skip plain informees — its body is a
      `for inf in &v.informees` loop with a `match`, not a filter chain, so the sabotage is
      `if inf.role != Role::Confirming { continue; }` at the top of that loop. With dave in the
      fixture below, `the_mediators_recipient_map_is_the_submitters_own_addressing` goes red here,
      where the defect lives. Restore both.

- [ ] **Commit.**

```sh
git add crates/altcanton-sync/src/mediator.rs \
        crates/altcanton-sync/tests/mediator_aggregation.rs \
        crates/altcanton-sync/tests/mediator_events.rs
git commit -m "Give the aggregator the recipient map the submitter addressed"
```

---

### Task 3: the verdict goes out addressed, one body per recipient

**Files:**
- Modify: `crates/altcanton-sync/src/mediator.rs:536-562` — `submit_verdict` and `settle_finished`
- Modify: `crates/altcanton-sync/src/mediator.rs:433-435` — a comment this task makes false
- Modify: `crates/altcanton-participant/src/apply.rs:260` — the same
- Modify: `crates/altcanton-participant/examples/demo_layer3.rs:240-241, 246-248` — the demo's own
  narration, which the pilot reads on stdout
- Test: `crates/altcanton-sync/tests/mediator_service.rs` — two fixtures, three helpers, four new
  tests, and one existing test re-pointed

**Interfaces:**
- Consumes: `Verdict::reject_view_hash` from Task 1, `Aggregator::recipients()` from Task 2.
- Produces: `fn narrow(v: &Verdict, views: &BTreeSet<Hash>) -> Verdict`, private to
  `mediator.rs`. Task 4 does not call it; it reads the delivered envelope instead.

- [ ] **Write the failing test.** Add to `crates/altcanton-sync/tests/mediator_service.rs`. The
      file's `use` block needs four changes, and no more:

```rust
use altcanton_model::transaction::Create;                       // new line
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};  // + CodeRef
use altcanton_validation::reason::{ReasonCode, ViewRejection};  // + ViewRejection
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee, Role,
    Subview, View};                                             // + Anchor, Subview
```

```rust
/// Two root views, one alice's and one bob's. Neither contains the other, so
/// p1 receives alice's and p2 receives bob's, and each holds a view the other
/// does not. That is the shape the narrowing is about.
fn two_root_views() -> Vec<View> {
    vec![
        View {
            core: vec![CoreAction {
                node_seed: seed(1), parent: None,
                kind: CoreKind::Exercise(CoreExercise {
                    target: ContractId("t".into()), choice: "Do".into(),
                    actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                    consuming: false,
                }),
            }],
            inputs: vec![],
            informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
            threshold: 1,
            subviews: vec![],
        },
        View {
            core: vec![CoreAction {
                node_seed: seed(2), parent: None,
                kind: CoreKind::Exercise(CoreExercise {
                    target: ContractId("u".into()), choice: "Do".into(),
                    actors: NonEmpty::one(p("bob")), choice_observers: vec![], argument: fm!{},
                    consuming: false,
                }),
            }],
            inputs: vec![],
            informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
            threshold: 1,
            subviews: vec![],
        },
    ]
}

/// One root alice confirms, with one subview bob confirms. p1 receives both,
/// because `collect_tops` addresses a maximal view with its whole subtree, and
/// p2 receives the subview alone.
fn nested_views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction {
            node_seed: seed(1), parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("t".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
            }),
        }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction {
                    node_seed: seed(2), parent: None,
                    kind: CoreKind::Create(Create {
                        contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                        signatories: NonEmpty::one(p("bob")), observers: vec![],
                        arguments: fm!{"n" => 1i64},
                    }),
                }],
                inputs: vec![],
                informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                threshold: 1,
                subviews: vec![],
            },
        }],
    }]
}

/// alice on p1 and bob on p2, so each has exactly one participant to answer for
/// it. `test_config` hosts alice alone and is what the single-party tests use.
fn two_party_config() -> MediatorConfig {
    MediatorConfig {
        mediator: "mediator".to_string(),
        parties: Topology::from_pairs([
            (p("alice"), "p1".to_string()),
            (p("bob"), "p2".to_string()),
        ]),
        deadline_offset: 1_000,
        deadline_backstop_ms: 30_000,
    }
}

/// The next verdict this subscriber sees, and the sequence that carried it.
/// `read_verdict` is this with the sequence dropped.
async fn read_verdict_at(rx: &mut mpsc::Receiver<SequencedMessage>) -> (u64, Verdict) {
    let read = async {
        while let Some(msg) = rx.recv().await {
            for env in &msg.envelopes {
                if let Ok(v) = decode_verdict_bytes(&env.payload) { return (msg.sequence, v); }
            }
        }
        panic!("the sequencer closed before a verdict arrived");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("a verdict within 5s")
}

/// Every verdict this subscriber sees up to and including `sequence`.
///
/// **This terminates rather than waits.** §7.1 delivers every sequence to every
/// subscriber, carrying only that subscriber's envelopes, so a subscriber with
/// nothing addressed to it still receives the message and the loop still ends.
async fn verdicts_through(rx: &mut mpsc::Receiver<SequencedMessage>, sequence: u64)
    -> Vec<Verdict>
{
    let read = async {
        let mut out = Vec::new();
        while let Some(msg) = rx.recv().await {
            for env in &msg.envelopes {
                if let Ok(v) = decode_verdict_bytes(&env.payload) { out.push(v); }
            }
            if msg.sequence >= sequence { return out; }
        }
        panic!("the sequencer closed before sequence {sequence}");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("within 5s")
}

/// The tree, then one answer per view from the participant that hosts its
/// confirming party. Every view approves except `rejecting`'s, if any.
///
/// **`rejecting` names a party rather than a flag, and the reason is §10.** The
/// mediator settles on the first rejection it counts and stops reading, so a
/// run where everyone rejects settles on whichever view `tree.views` lists
/// first — alice's. A test about the recipient that did *not* receive the
/// rejecting view has to choose which view that is.
async fn run_transaction(handle: &SequencerHandle, views: &[View], rejecting: Option<PartyId>)
    -> altcanton_validation::informee::InformeeTree
{
    let tree = informee_tree(views, &[p("alice")]);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await;
    for v in &tree.views {
        let party = v.informees.iter()
            .find(|i| i.role == Role::Confirming).expect("every view here has one").party.clone();
        let sender = if party == p("alice") { "p1" } else { "p2" };
        let approve = rejecting.as_ref() != Some(&party);
        let response = ConfirmationResponse {
            sender: sender.into(),
            root_hash: tree.root_hash,
            views: vec![ViewResponse {
                view_hash: v.view_hash,
                parties: vec![party],
                approve,
                reason: if approve { None } else {
                    Some(ViewRejection::new(ReasonCode::ContractId,
                        "contract c0 does not re-derive"))
                },
            }],
        };
        handle.submit(sender.into(), vec![Envelope::to(vec!["mediator".into()],
            encode_confirmation_response_bytes(&response))]).await;
    }
    tree
}

/// Issue #105. A verdict used to broadcast, so every subscriber read which
/// parties confirmed which views of every transaction — including subscribers
/// with no part in it. p3 hosts nobody here, so it must receive the sequence
/// and no verdict inside it.
#[tokio::test]
async fn a_participant_with_no_part_in_the_transaction_receives_no_verdict() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let mut p3 = handle.subscribe("p3".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    run_transaction(&handle, &two_root_views(), None).await;

    let (seq, verdict) = read_verdict_at(&mut p1).await;
    assert!(verdict.approve, "{verdict:?}");
    assert!(verdicts_through(&mut p3, seq).await.is_empty(),
        "p3 hosts no party of this transaction, so no verdict is addressed to it");
}

/// §6.5 withholds a view from a participant that is no informee of it, and a
/// broadcast verdict handed the same participant that view's confirming parties
/// anyway. p2 holds bob's root and never alice's.
#[tokio::test]
async fn a_recipient_reads_no_counted_entry_for_a_view_it_did_not_receive() {
    let handle = SequencerHandle::spawn(1024);
    let mut p2 = handle.subscribe("p2".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = run_transaction(&handle, &two_root_views(), None).await;
    let bobs_view = tree.views.iter()
        .find(|v| v.informees[0].party == p("bob")).expect("bob confirms one root").view_hash;

    let (_, verdict) = read_verdict_at(&mut p2).await;
    assert!(verdict.approve, "{verdict:?}");
    assert_eq!(verdict.counted.len(), 1,
        "p2 received one view, so it is told about one view");
    assert_eq!(verdict.counted[0].view_hash, bobs_view);
    assert!(verdict.counted.iter().all(|c| c.party != p("alice")),
        "p2 must not learn that alice confirmed a view it never received");
}

/// **The case a flat "views it is an informee of" would have got wrong.** p1 is
/// no informee of bob's subview, and it still receives that subview inside
/// alice's maximal view. §11's audit check 2 quantifies over every view p1
/// received, so the verdict owes p1 bob's entry for it.
#[tokio::test]
async fn a_recipient_is_told_about_a_subview_it_holds_and_is_no_informee_of() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = run_transaction(&handle, &nested_views(), None).await;
    let subview = tree.views.iter()
        .find(|v| v.informees[0].party == p("bob")).expect("bob confirms the subview").view_hash;

    let (_, verdict) = read_verdict_at(&mut p1).await;
    assert!(verdict.approve, "{verdict:?}");
    assert!(verdict.counted.iter().any(|c| c.view_hash == subview && c.party == p("bob")),
        "p1 holds the subview, so its verdict must carry bob's answer for it");
    assert_eq!(verdict.counted.len(), 2, "p1 holds both views of this transaction");
}

/// §10's rule that a rejection detail names no party, extended to a
/// participant's own detail. bob rejects his own root; p1 never received it, so
/// p1 reads the reason code with an empty detail while p2 reads it in full.
#[tokio::test]
async fn a_reject_detail_reaches_only_a_recipient_that_received_the_rejecting_view() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let mut p2 = handle.subscribe("p2".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    // **bob rejects, not alice.** The rejecting view is then the root p2
    // received and p1 did not, which is the asymmetry this test is about.
    run_transaction(&handle, &two_root_views(), Some(p("bob"))).await;

    let (_, for_p1) = read_verdict_at(&mut p1).await;
    let (_, for_p2) = read_verdict_at(&mut p2).await;
    assert!(!for_p1.approve && !for_p2.approve);

    let r2 = for_p2.reason.as_ref().expect("a reject verdict carries a reason");
    // Without this the test would pass on a `narrow` that emptied every detail.
    assert!(!r2.detail.is_empty(),
        "the recipient that received the rejecting view reads the detail in full");

    let r1 = for_p1.reason.as_ref().expect("a reject verdict carries a reason");
    assert_eq!(r1.code, r2.code, "the reason code is closed, so it travels to everyone");
    assert!(r1.detail.is_empty(),
        "p1 did not receive the rejecting view, so it reads no detail about it");
}
```

```rust
/// `narrow` gates the rejecting view's hash by the same test as the detail.
/// **The hash is not opaque to a recipient:** `AncestorStep` carries every child
/// of an ancestor (`spine.rs:23`), so an ungated field names which withheld
/// sibling failed. Nothing downstream reads it, so nothing else would notice.
#[tokio::test]
async fn a_recipient_that_did_not_receive_the_rejecting_view_reads_no_view_hash() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let mut p2 = handle.subscribe("p2".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = run_transaction(&handle, &two_root_views(), Some(p("bob"))).await;
    let bobs_view = tree.views.iter()
        .find(|v| v.informees[0].party == p("bob")).expect("bob confirms one root").view_hash;

    let (seq1, for_p1) = read_verdict_at(&mut p1).await;
    let (seq2, for_p2) = read_verdict_at(&mut p2).await;
    // Without this, a `narrow` that dropped the field entirely would pass the
    // p1 assertion below on a type default.
    assert_eq!(for_p2.reject_view_hash, Some(bobs_view),
        "p2 received the rejecting view, so its verdict names it");
    assert_eq!(for_p1.reject_view_hash, None,
        "p1 never received that view, so the hash must not travel to it");
    // **One verdict is one sequenced batch**, per the Global Constraints. A loop
    // of one `submit` per recipient satisfies every other test in this file.
    assert_eq!(seq1, seq2, "both recipients read the verdict at one sequence");
}

/// Design section 2 keeps the `check_tree` rejection broadcasting, because its
/// recipients would be an informee list the submitter authored and `check_tree`
/// refused. **The two tests that read a malformed-tree verdict today both
/// subscribe as `p1` and submit as `p1`**, so addressing that verdict to its
/// submitter would leave both green. p3 hosts nobody, and that is the point.
#[tokio::test]
async fn a_malformed_tree_verdict_reaches_a_participant_hosting_nobody() {
    let handle = SequencerHandle::spawn(1024);
    let mut p3 = handle.subscribe("p3".into()).await;
    let cfg = two_party_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    // A tree with no views: `check_tree`'s guard 0 refuses it before any
    // aggregation starts, so this is the broadcast path.
    let mut tree = informee_tree(&two_root_views(), &[p("alice")]);
    tree.views.clear();
    tree.root_view_hashes.clear();
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await;

    let (_, verdict) = read_verdict_at(&mut p3).await;
    assert!(!verdict.approve, "{verdict:?}");
    assert_eq!(verdict.reason.as_ref().unwrap().code, ReasonCode::MalformedTree);
    assert!(verdict.counted.is_empty(), "a refused tree counts nothing");
}
```

Re-point the existing stall test. In `a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting`
(`crates/altcanton-sync/tests/mediator_service.rs:318`), replace

```rust
    let mut watcher = handle.subscribe("watcher".to_string()).await;
```

with

```rust
    // **`p1`, not a bystander.** A verdict is addressed now, so a subscriber
    // hosting no party would see none whether the mediator produced one or not,
    // and this test would assert an absence it could not have observed. alice is
    // on p1, so p1 is where a verdict for this tree would arrive.
    let mut watcher = handle.subscribe("p1".to_string()).await;
```

- [ ] **Run it, watch it fail.** `cargo test -p altcanton-sync --test mediator_service`. **Three
      of the four fail, not four.** `a_participant_with_no_part_in_the_transaction_receives_no_verdict`
      panics on `assert!(verdicts_through(...).is_empty())` because the verdict still broadcasts;
      `a_recipient_reads_no_counted_entry_for_a_view_it_did_not_receive` and
      `a_reject_detail_reaches_only_a_recipient_that_received_the_rejecting_view` read a full
      `counted` list and a full detail. **`a_recipient_is_told_about_a_subview_it_holds_and_is_no_informee_of`
      passes against the unmodified mediator**, because today's broadcast already delivers both
      entries. It is a guard against over-narrowing rather than a driver, and the sabotage list
      below is where it earns its place.

- [ ] **Write the minimal implementation.** In `crates/altcanton-sync/src/mediator.rs`, replace
      `submit_verdict`'s doc comment and add two functions beside it:

```rust
/// One recipient's copy of a verdict. **This is the whole privacy rule**, so it
/// is one function and one test quantifies over it.
///
/// `counted` narrows to the views this recipient received. §11's audit check 2
/// quantifies over exactly those and check 3 over a subset of them, so neither
/// loses anything. Check 1 narrows with them, which is where §19 point 15's
/// accept already puts a view this participant does not hold.
///
/// **The detail travels only to a recipient that received the rejecting view.**
/// `checks.rs`'s check 7 builds a detail holding a whole view's informee map,
/// and `grounding.rs` builds one naming a party. A rejection the mediator
/// authored names no view, and its detail travels to everyone: §10 forbids one
/// of those from naming a party, and `no_check_tree_rejection_names_a_party`
/// pins it.
fn narrow(v: &Verdict, views: &BTreeSet<Hash>) -> Verdict {
    Verdict {
        root_hash: v.root_hash,
        approve: v.approve,
        reason: v.reason.as_ref().map(|r| ViewRejection::new(r.code,
            match v.reject_view_hash {
                Some(h) if !views.contains(&h) => String::new(),
                _ => r.detail.clone(),
            })),
        counted: v.counted.iter().filter(|c| views.contains(&c.view_hash)).cloned().collect(),
        // **Gated by the same test as the detail.** The hash is not opaque to a
        // recipient: `AncestorStep` carries `pub subview_hashes: Vec<Hash>`
        // (`spine.rs:23`), every child of that ancestor, so a participant
        // holding a middle view already sees its siblings' hashes. Passing this
        // through ungated would name which withheld sibling failed. Nothing on
        // the recipient side reads the field, so gating it costs nothing.
        reject_view_hash: v.reject_view_hash.filter(|h| views.contains(h)),
    }
}

/// **Addressed, one body per recipient.** Issue #105: a broadcast verdict told
/// every subscriber which parties confirmed which views of every transaction.
///
/// **One `submit`, whatever the recipient count.** The sequencer assigns one
/// sequence to a batch, and two recipients reading this verdict at different
/// sequences would break what §11's watermark means.
async fn submit_addressed_verdict(handle: &SequencerHandle, cfg: &MediatorConfig,
    verdict: &Verdict, recipients: &BTreeMap<String, BTreeSet<Hash>>)
{
    tracing::info!(node = %cfg.mediator, root_hash = %verdict.root_hash,
        approve = verdict.approve, counted = verdict.counted.len(),
        recipients = recipients.len(), "verdict");
    if recipients.is_empty() {
        // `check_tree`'s check 4 refuses a view with no confirming party and
        // refuses one whose confirming party no participant hosts, so an
        // aggregation that started has at least one recipient. Reported rather
        // than asserted: this reads a map built from attacker-influenced data.
        // The empty batch still goes out, so the sequence exists and every
        // live aggregation's deadline still sees it.
        tracing::warn!(node = %cfg.mediator, root_hash = %verdict.root_hash,
            "a settled verdict addresses nobody");
    }
    let envelopes: Vec<Envelope> = recipients.iter().map(|(participant, views)| {
        Envelope::to(vec![participant.clone()], encode_verdict_bytes(&narrow(verdict, views)))
    }).collect();
    handle.submit(cfg.mediator.clone(), envelopes).await;
}
```

Update `submit_verdict`'s doc comment to name its one remaining caller:

```rust
/// **The verdict broadcasts, and `handle_payload`'s `check_tree` arm is the only
/// caller.** That verdict carries `counted: Vec::new()` and a mediator-authored
/// detail, so it names no party and leaks nothing;
/// `no_check_tree_rejection_names_a_party` pins that. Broadcasting it is what
/// keeps a recipient of a rejected tree from waiting for a verdict addressed by
/// an informee list the submitter authored and `check_tree` refused. Every
/// settled aggregation goes out through `submit_addressed_verdict` instead.
async fn submit_verdict(handle: &SequencerHandle, cfg: &MediatorConfig, verdict: &Verdict) {
```

And in `settle_finished`, replace the final line of the loop body:

```rust
        submit_addressed_verdict(handle, cfg, &verdict, agg.recipients()).await;
```

- [ ] **Run it, watch it pass.** `cargo test -p altcanton-sync --test mediator_service`, then the
      whole crate: `cargo test -p altcanton-sync`.

- [ ] **Cover the paths, not just the outcome.** `narrow`'s reason arm has three paths and each
      needs its own test. `a_reject_detail_reaches_only_a_recipient_that_received_the_rejecting_view`
      covers both `Some` arms in one run. The `None` arm — a mediator-authored rejection whose
      detail travels to everyone — is covered by `a_silent_network_times_out_on_the_wall_clock`;
      extend it with `assert!(!verdict.reason.as_ref().unwrap().detail.is_empty());` so the arm is
      asserted rather than merely executed.

- [ ] **Sabotage, and record each red.** Five runs, each restored before the next:
      replace `submit_addressed_verdict` with `submit_verdict` in `settle_finished` —
      `a_participant_with_no_part_in_the_transaction_receives_no_verdict` goes red;
      delete `narrow`'s `.filter(|c| views.contains(&c.view_hash))` —
      `a_recipient_reads_no_counted_entry_for_a_view_it_did_not_receive` goes red;
      make `narrow`'s reason arm always `r.detail.clone()` —
      `a_reject_detail_reaches_only_a_recipient_that_received_the_rejecting_view` goes red on p1;
      drop `narrow`'s `.filter(|h| views.contains(h))` on `reject_view_hash` —
      `a_recipient_that_did_not_receive_the_rejecting_view_reads_no_view_hash` goes red;
      and in Task 2's `collect_addressed`, replace `collect_subtree(h, by_hash, out)` with
      `out.insert(h);` — `a_recipient_is_told_about_a_subview_it_holds_and_is_no_informee_of` goes
      red, which is the only red that test has.

      **The re-pointing of `a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting` gets a
      positive control, not a sabotage.** An earlier revision of this plan asked for a sabotage that
      cannot fire: that test submits its tree to `"not-the-mediator"`, `mediator.rs:449` calls
      `handle_payload` only for an envelope naming the mediator, so no aggregation starts and **no
      verdict exists on any path**. Broadcasting versus addressing changes nothing it can observe.
      Prove the subscriber can see a verdict instead: after the marker, resubmit the same tree
      addressed to `"mediator"` and assert p1 then reads one. That makes the subscriber name
      load-bearing without depending on a race.

- [ ] **Update the comments the change makes false.** Four places assert that a verdict broadcasts,
      and after this task three of them are wrong. CLAUDE.md requires inline comments to move with
      behaviour.

      `crates/altcanton-sync/src/mediator.rs:433-435` reads "Its verdicts broadcast, so the envelope
      filter below already drops those". The conclusion still holds and the reason does not: an
      addressed verdict names a participant, so the filter drops it for naming someone else. Say
      that.

      `crates/altcanton-participant/src/apply.rs:260` reads "It still saw the verdict — §7.1
      broadcasts one". After this task a participant that never had the root pending normally
      receives no verdict at all; `None` now means a verdict for a root this node dropped, or one
      addressed to it in error. Rewrite it to say so.

      `crates/altcanton-participant/examples/demo_layer3.rs:240-241` and `:246-248` narrate "the
      mediator broadcasts a reject verdict" in a comment and in stdout the pilot reads. Both become
      "the mediator addresses a reject verdict to the participants that received the view".

- [ ] **Commit.**

```sh
git add crates/altcanton-sync/src/mediator.rs crates/altcanton-sync/tests/mediator_service.rs \
        crates/altcanton-participant/src/apply.rs \
        crates/altcanton-participant/examples/demo_layer3.rs
git commit -m "Address the verdict, and narrow its body to each recipient"
```

---

### Task 4: the narrowed verdict still satisfies §11's audit

**Files:**
- Create: `crates/altcanton-sync/tests/verdict_audit.rs`

**Interfaces:**
- Consumes: the addressed delivery from Task 3 — read off the wire, not through `narrow`, which
  stays private. `altcanton_participant::apply::{audit_verdict, Pending}` and
  `altcanton_participant::confirm::views_in_order`. It does **not** call
  `Aggregator::recipients()`; an earlier revision listed it here and no test uses it.
- Produces: nothing.

**Why this file and not `two_phase.rs`, and the reason is cost.** `altcanton-participant` runs as
its own suite group at `--test-threads=1` behind Docker, so a test added there is slower than the
same test in `altcanton-sync`. **An earlier revision of this plan gave a dependency cycle as the
reason, and that was false:** `crates/altcanton-participant/Cargo.toml` already dev-depends on
`altcanton-sync`, five of its test files use it, and cargo permits dev-dependency edges in both
directions. `Pending`'s fields are all `pub`, so the test builds one directly rather than driving a
participant and a store.

- [ ] **Write the failing test.** Create `crates/altcanton-sync/tests/verdict_audit.rs`:

```rust
//! §11's verdict audit, run against the body the mediator actually addresses.
//!
//! **This is the test that catches a narrowing that went too far.** Check 2
//! quantifies over every view a participant received, and a `narrow` that
//! dropped one of their counted entries would make every transaction reject
//! with `verdict_evidence`. `mediator_aggregation.rs`'s agreement test pins the
//! recipient map against `envelope_for`; this pins the consequence.
//!
//! It lives here rather than in `altcanton-participant`'s `two_phase.rs`
//! because it needs the mediator's delivery and `audit_verdict` together, and
//! `altcanton-participant` cannot depend on `altcanton-sync`.

use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_participant::apply::{audit_verdict, Pending};
use altcanton_participant::confirm::views_in_order;
use altcanton_proto::confirmation::{decode_verdict_bytes, encode_confirmation_response_bytes,
    encode_informee_tree_bytes};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::mediator::{self, ConfirmationResponse, Verdict, ViewResponse};
use altcanton_sync::SequencerHandle;
use altcanton_validation::hash::view_hash;
// **No `Hash` import.** Every use of the type here is inferred — `confirming_by_view`
// from `BTreeMap::new()`, `root_hash` from `env`. Importing it is an unused_imports
// warning, and this plan's Global Constraints forbid an eighth clippy location.
use altcanton_validation::informee::informee_tree;
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, CoreKind, Informee, Role,
    Subview, View};
use altcanton_validation::envelope_for;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use tokio::sync::mpsc;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

/// One root alice confirms, with one subview bob confirms. p1 receives both,
/// and is an informee of only the first — the shape whose counted entries a
/// too-narrow map would drop.
fn nested_views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction {
            node_seed: seed(1), parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("t".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
            }),
        }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: View {
                core: vec![CoreAction {
                    node_seed: seed(2), parent: None,
                    kind: CoreKind::Create(Create {
                        contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                        signatories: NonEmpty::one(p("bob")), observers: vec![],
                        arguments: fm!{"n" => 1i64},
                    }),
                }],
                inputs: vec![],
                informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                threshold: 1,
                subviews: vec![],
            },
        }],
    }]
}

fn config() -> MediatorConfig {
    MediatorConfig {
        mediator: "mediator".to_string(),
        parties: Topology::from_pairs([
            (p("alice"), "p1".to_string()),
            (p("bob"), "p2".to_string()),
        ]),
        deadline_offset: 1_000,
        deadline_backstop_ms: 30_000,
    }
}

async fn read_verdict(rx: &mut mpsc::Receiver<SequencedMessage>) -> Verdict {
    let read = async {
        while let Some(msg) = rx.recv().await {
            for env in &msg.envelopes {
                if let Ok(v) = decode_verdict_bytes(&env.payload) { return v; }
            }
        }
        panic!("the sequencer closed before a verdict arrived");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("a verdict within 5s")
}

/// The `Pending` a participant hosting `parties` would have recorded for this
/// transaction: `confirming_by_view` over every view it received, which is what
/// `ApplyState::on_envelope` builds from `views_in_order` per top.
fn pending_for(views: &[View], submitters: &[PartyId], parties: &BTreeSet<PartyId>) -> Pending {
    let env = envelope_for(views, submitters, parties);
    let mut confirming_by_view = BTreeMap::new();
    for top in &env.tops {
        for v in views_in_order(&top.view) {
            let confirmers: Vec<PartyId> = v.informees.iter()
                .filter(|i| i.role == Role::Confirming).map(|i| i.party.clone()).collect();
            confirming_by_view.insert(view_hash(v), confirmers);
        }
    }
    Pending {
        root_hash: env.root_hash,
        submitters: submitters.to_vec(),
        passed: Vec::new(),
        discarded: Vec::new(),
        // **Check 3 reads this, and empty makes check 3 vacuous here.** That is
        // deliberate and bounded: this test is about check 2's quantifier, and
        // `two_phase.rs`'s `a_verdict_omitting_this_participants_own_answer_is_detected`
        // already pins check 3 against an altered answer. Do not read an `Ok`
        // below as evidence about check 3.
        sent: Vec::new(),
        confirming_by_view,
        tolerated: Vec::new(),
    }
}

/// **§11's check 2, against the body the mediator addressed.** p1 received the
/// subview it is no informee of, so check 2 demands bob's entry for it. A
/// `narrow` that filtered on "the views p1 is an informee of" would drop that
/// entry, and this audit would reject every transaction with
/// `verdict_evidence`.
#[tokio::test]
async fn a_narrowed_verdict_satisfies_the_audit_of_the_recipient_it_was_narrowed_to() {
    let handle = SequencerHandle::spawn(1024);
    let mut p1 = handle.subscribe("p1".into()).await;
    let cfg = config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let views = nested_views();
    let submitters = [p("alice")];
    let tree = informee_tree(&views, &submitters);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await;
    for v in &tree.views {
        let party = v.informees[0].party.clone();
        let sender = if party == p("alice") { "p1" } else { "p2" };
        let response = ConfirmationResponse {
            sender: sender.into(),
            root_hash: tree.root_hash,
            views: vec![ViewResponse {
                view_hash: v.view_hash, parties: vec![party], approve: true, reason: None,
            }],
        };
        handle.submit(sender.into(), vec![Envelope::to(vec!["mediator".into()],
            encode_confirmation_response_bytes(&response))]).await;
    }

    let verdict = read_verdict(&mut p1).await;
    assert!(verdict.approve, "{verdict:?}");

    let pending = pending_for(&views, &submitters, &BTreeSet::from([p("alice")]));
    // The fixture must give check 2 something to quantify over, or an `Ok`
    // below would mean the loop ran zero times.
    assert_eq!(pending.confirming_by_view.len(), 2,
        "p1 received both views, and check 2 quantifies over both");
    // Task 5 changes this signature to `Result<Vec<Hash>, ViewRejection>`, where
    // the `Ok` payload is the views the verdict did not credit. An empty vec is
    // what "the mediator addressed exactly what the submitter sent" looks like.
    assert_eq!(audit_verdict(&verdict, &pending), Ok(Vec::new()),
        "the body the mediator addressed p1 must satisfy p1's own audit, omitting nothing");
}

/// **A plain informee is a recipient.** It receives an envelope, records a
/// `Pending` and takes a lock, so a recipient map built from confirming
/// informees alone would leave it waiting for ever. carol confirms nothing here
/// and hosts on p3.
#[tokio::test]
async fn a_plain_informees_participant_receives_the_verdict() {
    let handle = SequencerHandle::spawn(1024);
    let mut p3 = handle.subscribe("p3".into()).await;
    let mut cfg = config();
    cfg.parties = Topology::from_pairs([
        (p("alice"), "p1".to_string()),
        (p("bob"), "p2".to_string()),
        (p("carol"), "p3".to_string()),
    ]);
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    // carol joins the root view as a plain informee, so no response ever names
    // her and §10 never waits for her.
    let mut views = nested_views();
    views[0].informees.push(Informee { party: p("carol"), role: Role::Plain });
    let submitters = [p("alice")];
    let tree = informee_tree(&views, &submitters);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await;
    for v in &tree.views {
        let party = v.informees.iter()
            .find(|i| i.role == Role::Confirming).expect("every view has one").party.clone();
        let sender = if party == p("alice") { "p1" } else { "p2" };
        let response = ConfirmationResponse {
            sender: sender.into(),
            root_hash: tree.root_hash,
            views: vec![ViewResponse {
                view_hash: v.view_hash, parties: vec![party], approve: true, reason: None,
            }],
        };
        handle.submit(sender.into(), vec![Envelope::to(vec!["mediator".into()],
            encode_confirmation_response_bytes(&response))]).await;
    }

    let verdict = read_verdict(&mut p3).await;
    assert!(verdict.approve, "{verdict:?}");
    assert_eq!(verdict.root_hash, tree.root_hash);
}
```

- [ ] **Run it, watch it fail.** `cargo test -p altcanton-sync --test verdict_audit`. Before Task 3
      is in place both tests fail; run this task after Task 3, so the honest first red is the
      sabotage below. Take it now: change `recipient_views`'s step one to
      `.filter(|inf| inf.role == Role::Confirming)` and run —
      `a_plain_informees_participant_receives_the_verdict` must time out and panic with
      `a verdict within 5s`. Then change `collect_addressed`'s meets-arm to `out.insert(h);` and run
      — `a_narrowed_verdict_satisfies_the_audit_of_the_recipient_it_was_narrowed_to` must fail on
      `audit_verdict`, with `Err` carrying `ReasonCode::VerdictEvidence`. Restore both.

- [ ] **Write the minimal implementation.** None. This task adds no production code: it proves that
      Tasks 2 and 3 already satisfy §11. If either sabotage above fails to go red, the defect is in
      Task 2 or Task 3 and belongs there, not here.

- [ ] **Run it, watch it pass.** `cargo test -p altcanton-sync --test verdict_audit`, then
      `cargo test -p altcanton-sync`.

- [ ] **Cover the paths, not just the outcome.** Two paths reach a recipient's `Pending`: a
      confirming informee and a plain one. The two tests take one each.

- [ ] **Commit.**

```sh
git add crates/altcanton-sync/tests/verdict_audit.rs
git commit -m "Prove a narrowed verdict passes its recipient's own audit"
```

---

### Task 5: check 2 skips a held view the verdict does not mention

**Files:**
- Modify: `crates/altcanton-participant/src/apply.rs:209-220` — check 2's loop
- Modify: `crates/altcanton-participant/src/apply.rs:24-45, 240-258` — `Pending` and `Settled` gain
  `omitted`
- Modify: `crates/altcanton-participant/src/run.rs:165-171` — one warning per omitted view
- Test: `crates/altcanton-participant/tests/two_phase.rs` (append one test)

**Interfaces:**
- Consumes: the narrowed verdict from Task 3.
- Produces: `Settled::omitted: Vec<Hash>`.

**Why this task exists.** The narrowing couples two configurations that nothing keeps in step.
Check 2 quantifies over `Pending::confirming_by_view`, which `apply.rs:136` fills from the envelope
the **submitter** addressed; the narrowed `counted` covers what the **mediator** computed. A
submitter holding `carol=p1` while the synchronizer holds `carol=p2` sends p1 an envelope carrying
carol's views. `service.rs:64` does not catch it — that guard proves a subscriber's *own* row and
nothing else — so p1 rejects the whole transaction, including views that were never in question,
while every other participant commits. Design section 5 carries the analysis; the pilot chose this
fix on 2026-09-08.

- [ ] **Write the failing test.** Append to `crates/altcanton-participant/tests/two_phase.rs`:

```rust
/// **Design section 5.** A verdict that credits this participant with fewer
/// views than it was sent means two party maps disagree. It costs that view,
/// not the transaction: without this, one wrong `--party-map` line makes a node
/// reject everything while the network commits, and the reason code says
/// `verdict_evidence` rather than naming the cause.
#[test]
fn a_view_the_verdict_omits_is_dropped_and_the_rest_applies() {
    let views = two_top_views();
    let (mut state, env) = answered(&views, &["alice", "bob"]);
    let all = honest_counted(&state, &env.root_hash);
    let dropped = state.pending(&env.root_hash).expect("recorded")
        .confirming_by_view.keys().next().copied().expect("at least one view");
    // Every entry the mediator would send if it credited this participant with
    // one view fewer, which is what a submitter/synchronizer map skew produces.
    let counted: Vec<CountedResponse> =
        all.iter().filter(|c| c.view_hash != dropped).cloned().collect();
    // The fixture must actually lose something, or the assertions below hold
    // for a transaction that was never narrowed.
    assert!(counted.len() < all.len(), "the fixture must omit at least one entry");

    let settled = state.on_verdict(&approve_verdict(env.root_hash, counted))
        .expect("this root was pending");

    assert!(settled.rejected.is_none(),
        "an omitted view costs that view, not the transaction: {:?}", settled.rejected);
    assert_eq!(settled.omitted, vec![dropped], "the omitted view is named for the warning");
    assert!(!settled.subtrees.is_empty(), "the views the verdict did credit still apply");
}
```

- [ ] **Run it, watch it fail.** `cargo test -p altcanton-participant --test two_phase -- --test-threads=1`.
      It fails to compile first — `Settled` has no field `omitted` — and once that field exists it
      fails on `settled.rejected.is_none()`, because today's check 2 returns
      `ReasonCode::VerdictEvidence` for the omitted view.

- [ ] **Write the minimal implementation.** In `crates/altcanton-participant/src/apply.rs`, replace
      check 2's loop inside `audit_verdict` and return the omitted views beside the result:

```rust
/// §11's check 2, and design section 5's exception. A view this participant
/// holds that the verdict does not mention at all is **not** evidence of a
/// tampered verdict: it is what a submitter and a synchronizer disagreeing about
/// one party's participant produces. Rejecting the transaction for it would make
/// one misconfigured line diverge the ledger, so the view is dropped and named.
///
/// **A view the verdict does mention is checked exactly as before.** A missing
/// approve for a party of a credited view is still a rejection.
pub fn audit_verdict(v: &Verdict, p: &Pending) -> Result<Vec<Hash>, ViewRejection> {
    // ... check 1 unchanged ...
    let mut omitted = Vec::new();
    for (view_hash, parties) in &p.confirming_by_view {
        if !v.counted.iter().any(|c| c.view_hash == *view_hash) {
            omitted.push(*view_hash);
            continue;
        }
        for party in parties {
            let found = v.counted.iter()
                .any(|c| c.view_hash == *view_hash && &c.party == party && c.approve);
            if !found {
                return Err(ViewRejection::new(
                    ReasonCode::VerdictEvidence,
                    format!("the verdict counts no approve for a confirming party of view {view_hash}"),
                ));
            }
        }
    }
    // ... check 3 unchanged ...
    Ok(omitted)
}
```

`Settled` gains `pub omitted: Vec<Hash>`, `on_verdict` carries it through from the `Ok` arm and
leaves it empty on the `Err` arm, and every top holding an omitted view is dropped from `passed`
the way a locally discarded view already is.

In `crates/altcanton-participant/src/run.rs`, beside the existing per-discarded-view warning:

```rust
                                for h in &settled.omitted {
                                    tracing::warn!(node = %id, seq = msg.sequence,
                                        root_hash = %settled.root_hash, view_hash = %h,
                                        "the verdict credits this node with no such view; \
                                         the submitter's party map and the synchronizer's disagree");
                                }
```

**This warning is the only detector for the whole class**, which is what makes the next step a
requirement rather than a nicety.

- [ ] **Run it, watch it pass.** `cargo test -p altcanton-participant -- --test-threads=1`.

- [ ] **Cover the paths, not just the outcome.** Check 2 now has three outcomes and each needs a
      test: a credited view whose party approves (every existing green test), a credited view whose
      party is missing (`a_verdict_omitting_a_confirming_party_of_a_held_view_is_rejected`, which
      must stay red-capable — confirm it still fails when check 2's inner loop is deleted), and an
      uncredited view (the new test). If the second no longer fails under that sabotage, the
      exception has swallowed the check and the task is wrong.

- [ ] **Sabotage, and record each red.** Replace `omitted.push(*view_hash); continue;` with
      `continue;` alone — `a_view_the_verdict_omits_is_dropped_and_the_rest_applies` goes red on the
      `settled.omitted` assertion. Then delete the `continue` so an uncredited view falls into the
      party loop — the same test goes red on `settled.rejected.is_none()`, which is the old
      behaviour this task replaces. Restore both.

- [ ] **Commit.**

```sh
git add crates/altcanton-participant/src/apply.rs crates/altcanton-participant/src/run.rs \
        crates/altcanton-participant/tests/two_phase.rs
git commit -m "Let a verdict that omits a held view cost that view, not the transaction"
```

---

### Task 6: measure the whole thing

**Files:**
- Modify: `CHANGELOG.md`
- Modify: `HANDOVER.md`

**Interfaces:**
- Consumes: everything above.
- Produces: nothing.

- [ ] **Check for orphaned containers first.** Six leaked Neo4j testcontainers killed a run on
      2026-09-07. `docker ps` before starting, and `docker rm -f` anything left from an earlier run.

- [ ] **Run the suite in six groups, never one command.** Each as its own command, with
      `docker rm -f` between the Docker ones. Put `echo $?` immediately after each `cargo`
      invocation, with nothing after it: a compound command ending in `grep` reports the grep's
      status and hides a cargo failure.

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
just test-contracts
```

- [ ] **Sum the counts with a whole-line pattern.** `grep -oE '^test result: ok\. [0-9]+ passed'`
      over each group's log. Then check no child test binary inflated the sum:
      `grep 'test result' <log> | grep -v '0 filtered out'` must come back empty for every group.
      The baseline is 640 at `dfd4273`. This work adds 15 tests — four in Task 1, one in Task 2,
      six in Task 3, two in Task 4 and one in Task 5 — so expect **655**. Record the six group
      counts individually, not only the total: the baseline reads 497, 83, 18, 28, 6 and 8, and a
      total that matches while a group has moved hides a test that was lost and another gained.

- [ ] **Lint.** `just lint` must exit 0 at the same seven pre-existing warning locations, and
      `cargo clippy -p altcanton-sync -- -D warnings` must exit 0. Do not pass `--all-targets` to
      the second: it builds `altcanton-sync`'s tests, which dev-depend on `altcanton-participant`
      and carry the seven locations.

- [ ] **Sabotage table.** `just sabotage`, then diff the regenerated `HANDOVER.md` table against the
      committed one. Nothing here calls `create_args` or `exercise_args`, so it must be
      byte-identical. **Nothing may edit the checkout while this runs** — it takes about 25 minutes
      and it edits a crate file in place.

- [ ] **Demo.** `just demo-layer3-up`, read the narration, then
      `pkill -f demo_layer3 && just neo4j-layer3-stop`. All five transactions must draw a verdict,
      four approving and the fifth rejecting. Then `git status`: the demo rebuilds the six `.wasm`
      fixtures, so restore them with
      `git checkout -- crates/altcanton-execution/tests/fixtures/` and never commit them.

- [ ] **Write it down.** Add a `CHANGELOG.md` entry under Unreleased: the verdict is now addressed
      per recipient and its counted list narrowed, closing #105. Rewrite `HANDOVER.md`'s
      "What this session did" and "Current measured state" with every number above, each named with
      the commit it was measured at.

- [ ] **Commit.**

```sh
git add CHANGELOG.md HANDOVER.md
git commit -m "Record the six-group measurement for the addressed verdict"
```

---

## Open questions and accepted gaps

Carried from the design, and each already accepted by the pilot on 2026-09-08.

- **Audit check 1 narrows to the reader's own views.** A counted entry that rejects under an
  approving verdict is detectable only for a view the reader received. §19 point 15 already accepts
  this class.
- **A participant sent an envelope naming no party of its own never receives the verdict**, so its
  `Pending` entry lives for ever. Only a dishonest submitter produces that shape, and such a
  participant holds no contract lock, so the residue is one map entry. §10's memory-bounded accept.
- **A verdict costs one encode per recipient.** No budget is set, and none is measured.
- **The mediator's own log still carries the full detail**, including a party name from
  `grounding.rs:185` and an informee map from `checks.rs:192`. §5 makes the party map the
  mediator's own.
- **#106 must be re-read against the design before it is scoped.** The comment saying so is posted.
