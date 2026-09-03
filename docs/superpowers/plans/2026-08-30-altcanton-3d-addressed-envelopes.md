# 3d branch three, PR A — addressed envelopes and the confirmation wire

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Put addressed envelopes on the sequencer and define the confirmation
protocol's wire format, without changing what any participant decides.

**Architecture:** The sequencer's `SubmitRequest` and `SequencedMessage` carry a
list of envelopes instead of one payload. The actor delivers every sequence to
every subscriber, carrying only that subscriber's envelopes. A new
`confirmation.proto` carries §7.2's messages, and a new codec module maps them to
and from `altcanton-validation`'s types. Nothing sends a view envelope yet: the
submission service still broadcasts one envelope holding a `Transaction`, exactly
as it does today. PR B builds the protocol on top.

**Tech Stack:** Rust 1.97.1 (pinned), `tonic` + `prost` over gRPC, `tracing` with a
JSON subscriber on stderr, `neo4rs` against Neo4j, `tokio` multi-thread runtime.

**Spec:** `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`
— §7.1 (addressed envelopes), §7.2 (`confirmation.proto`), §11 (the empty
delivery and the watermark), §16 (the sequencer's tests), §19 point 1 (why every
sequence reaches every subscriber).

## Global Constraints

- **The repository is Apache-2.0 and `NOTICE` names Canton. The rule is
  reimplement, never port.** Every derivation names the Canton file, the symbol,
  and the date its source was read. A decision whose reason is absent from
  Canton's code is not adopted here at all.
- **No CI exists and Copilot review is unavailable.** Every quality claim rests on
  a local run whose output the pull request pastes.
- **Run the suite in six groups, never one command.** Four need Docker, and two
  Docker groups at once produce `WaitContainer(StartupTimeout)` failures that read
  like code faults:
  ```sh
  cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
  cargo test -p altcanton-participant -- --test-threads=1
  cargo test -p altcanton-store -- --test-threads=3
  cargo test -p altcanton-view  -- --test-threads=3
  cargo test -p altcanton-ledger
  just test-contracts
  ```
- **Sum the counts with a whole-line pattern:** `grep -oE '^test result: ok\. [0-9]+ passed'`.
  Then check for an inflated sum: `grep 'test result' <log> | grep -v '0 filtered out'`
  must come back empty.
- **The baseline is `f23ffc9`: 537 passed** — workspace 448, participant 34, store
  18, view 23, ledger 6, contracts 8.
- **`just lint` exits 0 and carries exactly 7 warning locations**, in
  `altcanton-ledger`, `altcanton-view` and `altcanton-execution`. None is this
  branch's. That count must not move.
- **`cargo fmt --all --check` is not a gate.** Never reformat an existing line.
  Write a new line in the style of the file it joins.
- **Logging is `tracing`, JSON on stderr.** Every event that has a node in scope
  carries `node` as a field of its own, at every level. The three identity spans —
  `sequencer`, `participant`, `submit` — are `error_span!` deliberately. Do not
  lower them.
- **`just sabotage` regenerates `HANDOVER.md`'s table. Never edit a cell.**
- **A commit subject in this repository runs to about 70 characters**, not 50.
  Recent subjects drop the `fix:`/`docs:` prefixes.
- **Every new test is proved able to fail before it is trusted**, and each
  sabotage must redden only the test that names it.

---

## Decisions this plan makes, and one it leaves open

**Decision 1: the four response and verdict types move to `altcanton-validation`.**
`ViewResponse`, `ConfirmationResponse`, `CountedResponse` and `Verdict` live in
`altcanton-sync::mediator` today. `altcanton-proto` must encode all four, and
`altcanton-sync` already depends on `altcanton-proto`, so a codec that reached
into `altcanton-sync` would close a dependency cycle. `altcanton-view` and
`altcanton-participant` also need them in PR B, and neither may depend on the
synchronizer's crate. `altcanton-validation` already owns `ReasonCode` and
`ViewRejection`, which those four types are built from. Task 6 moves them.
`Aggregator`, `Ignored` and `check_tree` stay in `altcanton-sync`, because only
the mediator runs them.

**Decision 2: the wire reuses `altcanton.transaction.Create` and defines only
`CoreExercise`.** §7.2's comment says "CoreCreate and CoreExercise mirror
transaction.Create and transaction.Exercise with the consequences removed; the
plan defines both." A `CoreCreate` would be field-for-field identical to
`transaction.Create`, because a create carries no consequences already. The Rust
says the same thing: `CoreKind::Create(Create)` and `CoreKind::Fetch(Fetch)` reuse
the model's types whole, and §7.2's own `oneof` already names
`altcanton.transaction.Fetch` rather than a `CoreFetch`. **The idiom here is
reuse, and the deviation is defining a duplicate that will drift.** So this plan
defines `CoreExercise` alone and names `altcanton.transaction.Create` in the
`oneof`, matching what `Fetch` already does. Task 7 records the reason in the
proto file.

**Decision 3: `FullView` carries no `view_hash`. The pilot closed this on
2026-08-30, and §19's sixth point records it.** §7.2 gave `FullView` a
`view_hash` until then. The model's `View` has no such field — §6.6 computes a
view hash from content — so a decode had nowhere to put the declared value, and
§9's check 1 recomputes every view hash anyway. **A field nothing reads is a
field that can lie:** the next reader finds it on the wire and reasonably assumes
something checks it.

The contrast is `InformeeView.view_hash`, which the Rust type *does* carry and
which `check_tree` recomputes and compares. That one stays, and §18.2's unanimity
rests on it. The two fields share a name and have opposite standing.

`FullView`'s five remaining fields renumber, from 2..6 down to 1..5. No code
exists for the message, so nothing on the wire moves. The design doc is already
edited; Task 7 writes the renumbered message.

**What PR A deliberately does not do.** It closes no issue.

**Issue #56 is already closed, and this plan assumed otherwise.** The pilot closed
it on 2026-08-30 at 15:35Z, about eight hours before this branch existed. Its own
text scoped the ask narrowly — "Nothing in `docs/` records the difference" — and
recording the difference is what closed it. Verified with `gh issue view 56`.

**The technical gap it describes is a different question, and it persists.**
Task 2 builds the addressing: `addressed_to` filters each batch per subscriber,
so the sequencer can now deliver different bytes to different recipients. But
nothing sends a view envelope. The submission service still broadcasts one
envelope holding a whole `Transaction`, so every participant still receives every
transaction in full. PR A builds the mechanism; PR B uses it, and §16's privacy
test over delivered envelopes is what measures it.

**Do not write "this closes issue #56" into any document.** The tracker says it
is closed already, and the wire-privacy gap is open until PR B ships. Those are
two different facts and a handover that conflates them misleads the next reader.

---

## Tasks 1 to 5 are one compile unit, and the measurement waits for its end

**Task 1 changes `SubmitRequest`, and three files in `altcanton-participant`'s
library read it**: `client.rs:20`, `run.rs:85` and `submission.rs:263`. Task 5 is
where the last of the three compiles again.

**`altcanton-sync`'s dev-dependencies name `altcanton-participant`**
(`crates/altcanton-sync/Cargo.toml`), so every `cargo test -p altcanton-sync`
command builds that library — including one that names a single target.
**Measured at `e401a6d`**: a `compile_error!` planted in `client.rs` makes
`cargo test -p altcanton-sync --test sequencer_core` fail with
`could not compile altcanton-participant (lib)`, having built `altcanton-sync`
first.

**So no `cargo test -p altcanton-sync` and no `cargo test -p altcanton-participant`
command succeeds between Task 1 and Task 5.** `cargo test -p altcanton-proto` is
the exception: that crate's only dev-dependency is `prost`.

**One weaker gate does survive, and Tasks 2 and 4 use it.**
`cargo check -p altcanton-sync --lib` builds that crate's library alone. Cargo
resolves dev-dependencies only for test targets, so this command never reaches
`altcanton-participant`. **Measured at `de70099`**, with Task 1 committed and
Task 2 not yet written, it reports exactly three errors — two in `sequencer.rs`
and one at `service.rs:34` — and no `altcanton-participant` error at all.

That gives each task a check it can actually run:

| After | Command | Expected |
|---|---|---|
| Task 2 | `cargo check -p altcanton-sync --lib` | exactly one error, `no field `payload` on type `SubmitRequest`` at `service.rs:34` — Task 4 owns that line |
| Task 4 | `cargo check -p altcanton-sync --lib` | clean |

It proves the library compiles. It runs no test, so it is a compile gate and not
a green gate.

**What this changes.** Tasks 2, 3 and 4 keep their own commits, so a reviewer
still reads one concern at a time. What moves is the measurement, not the work:
**Task 5's Step 6 is the first green gate for all four tasks, and Task 5's Step 7
is where their sabotages are measured.** Each of those steps says so where it
stands.

**This plan already accepted a broken intermediate tree** — Task 1's own step 5
says the rest of the workspace does not compile yet. This section states how far
that reaches, which the earlier revision had wrong: it claimed a per-target run
inside `altcanton-sync` would work.

---

## File structure

**Created:**

| File | Responsibility |
|---|---|
| `crates/altcanton-proto/proto/confirmation.proto` | §7.2's messages: the informee tree, the view envelope, the response, the verdict. |
| `crates/altcanton-proto/src/confirmation.rs` | The codec between those messages and `altcanton-validation`'s types. Kept out of `codec.rs`, which owns the `Transaction` wire and is a different concern. |
| `crates/altcanton-proto/tests/confirmation_wire.rs` | Round-trips and rejections for that codec. Mirrors `participant_wire.rs`. |
| `crates/altcanton-validation/src/confirmation.rs` | The four response and verdict types, per Decision 1. |

**Modified:**

| File | Change |
|---|---|
| `crates/altcanton-proto/proto/sequencer.proto` | `Envelope`; `SubmitRequest` and `SequencedMessage` carry a list of them. |
| `crates/altcanton-proto/src/lib.rs` | Re-export `Envelope`, add its two constructors, add the `confirmation` module. |
| `crates/altcanton-proto/build.rs` | Compile `confirmation.proto`. |
| `crates/altcanton-proto/Cargo.toml` | Depend on `altcanton-validation`. |
| `crates/altcanton-sync/src/sequencer.rs` | `submit` takes envelopes; the fan-out filters per subscriber; the `sequenced` event counts envelopes. |
| `crates/altcanton-sync/src/service.rs` | Pass `req.envelopes` through. |
| `crates/altcanton-sync/src/mediator.rs` | Re-export the four moved types instead of defining them. |
| `crates/altcanton-proto/src/codec.rs` | Two new `CodecError` variants; `ps`, `sp` and `sp_required` widened to `pub(crate)` so a sibling module can call them. |
| `crates/altcanton-validation/src/lib.rs` | Declare and re-export `confirmation`. |
| `crates/altcanton-validation/src/reason.rs` | `ReasonCode::from_wire`. |
| `crates/altcanton-participant/src/client.rs` | `submit` takes envelopes. |
| `crates/altcanton-participant/src/main.rs:150,160` | Wrap the 3a payload in one broadcast envelope; the delivery log counts envelopes. |
| `crates/altcanton-participant/src/run.rs:85` | Read the one envelope; an empty delivery advances the watermark and writes nothing. |
| `crates/altcanton-participant/src/submission.rs:263` | Submit one broadcast envelope. |

**Tests adapted to the new shape** (no behaviour change intended in any of them):
`crates/altcanton-proto/tests/generated_types.rs`,
`crates/altcanton-sync/tests/sequencer_core.rs`,
`crates/altcanton-sync/tests/sequencer_events.rs`,
`crates/altcanton-sync/tests/sequencing_grpc.rs`,
`crates/altcanton-sync/tests/wire_smoke.rs`,
`crates/altcanton-participant/tests/apply_loop.rs`,
`crates/altcanton-participant/tests/apply_events.rs`,
`crates/altcanton-view/tests/e2e_multi_participant.rs`.

---

## Task 1: `Envelope` on the sequencer's wire

**Files:**
- Modify: `crates/altcanton-proto/proto/sequencer.proto`
- Modify: `crates/altcanton-proto/src/lib.rs`
- Test: `crates/altcanton-proto/tests/generated_types.rs`

**Interfaces:**
- Consumes: nothing.
- Produces: `altcanton_proto::Envelope { recipients: Vec<String>, payload: Vec<u8> }`,
  `Envelope::broadcast(payload: Vec<u8>) -> Envelope`,
  `Envelope::to(recipients: Vec<String>, payload: Vec<u8>) -> Envelope`.
  `SubmitRequest { sender: String, envelopes: Vec<Envelope> }`.
  `SequencedMessage { sequence: u64, sender: String, envelopes: Vec<Envelope> }`.

- [ ] **Step 1: Write the failing test**

Replace the body of `crates/altcanton-proto/tests/generated_types.rs`:

```rust
use altcanton_proto::{Envelope, SequencedMessage, SubmitRequest};

#[test]
fn generated_types_have_expected_fields() {
    let req = SubmitRequest {
        sender: "p1".into(),
        envelopes: vec![Envelope::to(vec!["p2".into()], vec![1, 2, 3])],
    };
    assert_eq!(req.sender, "p1");
    assert_eq!(req.envelopes[0].recipients, vec!["p2".to_string()]);
    assert_eq!(req.envelopes[0].payload, vec![1, 2, 3]);

    let msg = SequencedMessage { sequence: 7, sender: "p1".into(), envelopes: vec![] };
    assert_eq!(msg.sequence, 7);
    assert_eq!(msg.sender, "p1");
    assert!(msg.envelopes.is_empty());
}

// §7.1's one documented special case. 3a's messages are broadcasts, and their
// tests keep their meaning only while an empty recipient list means everyone.
#[test]
fn a_broadcast_envelope_names_no_recipient() {
    let e = Envelope::broadcast(vec![9]);
    assert!(e.recipients.is_empty());
    assert_eq!(e.payload, vec![9]);
}
```

- [ ] **Step 2: Run the test and watch it fail**

Run: `cargo test -p altcanton-proto --test generated_types`
Expected: FAIL to compile — `Envelope` is not in `altcanton_proto`.

- [ ] **Step 3: Change the proto**

Replace the four message lines in `crates/altcanton-proto/proto/sequencer.proto`
with §7.1's, and update the file's header comment:

```proto
syntax = "proto3";
package altcanton.sequencer;

// Minimal sequencer: total ordering + addressed delivery. A payload is opaque
// here. From 3d one sequenced event carries different bytes for different
// recipients, so one payload per submit no longer serves (spec 7.1).
service Sequencer {
  // A participant submits a batch of envelopes for global ordering. The batch
  // gets one sequence: a confirmation request must be one atomic event, or two
  // recipients could see its parts in different orders.
  rpc Submit(SubmitRequest) returns (SubmitResponse);
  // A participant subscribes to the totally-ordered delivery stream (live-only).
  // It receives every sequence, carrying only its own envelopes.
  rpc Subscribe(SubscribeRequest) returns (stream SequencedMessage);
}

message SubmitRequest    { string sender = 1; repeated Envelope envelopes = 2; }
// An empty recipient list is a broadcast, reaching every subscriber. That is
// 3a's shape and the fan-out's one documented special case (spec 7.1).
message Envelope         { repeated string recipients = 1; bytes payload = 2; }
message SubmitResponse   { uint64 sequence = 1; }
message SubscribeRequest { string subscriber = 1; }
message SequencedMessage { uint64 sequence = 1; string sender = 2; repeated Envelope envelopes = 3; }
```

Tag 2 on `SubmitRequest` changes type, from `bytes` to `repeated Envelope`. That
is deliberate: §7.1 fixes these numbers, nothing outside this repository consumes
the interface, and the whole network upgrades in one commit.

- [ ] **Step 4: Re-export `Envelope` and give it two constructors**

In `crates/altcanton-proto/src/lib.rs`, add `Envelope` to the `pub use` list and
append:

```rust
impl Envelope {
    /// An envelope every subscriber receives. §7.1's one documented special
    /// case: 3a's messages are broadcasts and their tests keep their meaning.
    pub fn broadcast(payload: Vec<u8>) -> Envelope {
        Envelope { recipients: Vec::new(), payload }
    }

    /// An envelope only the named subscribers receive.
    pub fn to(recipients: Vec<String>, payload: Vec<u8>) -> Envelope {
        Envelope { recipients, payload }
    }
}
```

- [ ] **Step 5: Run the test and watch it pass**

Run: `cargo test -p altcanton-proto --test generated_types`
Expected: 2 passed. The rest of the workspace does not compile yet, which Tasks
2 through 5 fix.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-proto/proto/sequencer.proto crates/altcanton-proto/src/lib.rs crates/altcanton-proto/tests/generated_types.rs
git commit -m "Carry a list of addressed envelopes, not one payload"
```

---

## Task 2: The actor addresses its fan-out

**Files:**
- Modify: `crates/altcanton-sync/src/sequencer.rs`
- Test: `crates/altcanton-sync/tests/sequencer_core.rs`

**Interfaces:**
- Consumes: `altcanton_proto::Envelope` from Task 1.
- Produces: `SequencerHandle::submit(&self, sender: String, envelopes: Vec<Envelope>) -> u64`.

- [ ] **Step 1: Write the four failing tests**

Add to `crates/altcanton-sync/tests/sequencer_core.rs`, and add `Envelope` to the
`use altcanton_proto::...` line at the top:

```rust
// Spec 7.1: the sequencer assigns one sequence to the whole batch. A
// confirmation request must be one atomic sequenced event, or two recipients
// could see its parts in different orders.
#[tokio::test]
async fn one_sequence_covers_a_whole_batch() {
    let h = SequencerHandle::spawn(64);
    let mut a = h.subscribe("a".into()).await;

    let seq = h
        .submit("s".into(), vec![
            Envelope::to(vec!["a".into()], vec![1]),
            Envelope::to(vec!["a".into()], vec![2]),
        ])
        .await;

    let m = a.recv().await.unwrap();
    assert_eq!(m.sequence, seq);
    assert_eq!(
        m.envelopes.iter().map(|e| e.payload.clone()).collect::<Vec<_>>(),
        vec![vec![1], vec![2]],
        "one batch is one sequenced event, carrying both envelopes"
    );
}

// Spec 7.1: a subscriber receives only its own envelopes. This is the addressing
// that issue #56's privacy test will stand on, once PR B sends a real view.
#[tokio::test]
async fn a_subscriber_receives_only_the_envelopes_addressed_to_it() {
    let h = SequencerHandle::spawn(64);
    let mut a = h.subscribe("a".into()).await;
    let mut b = h.subscribe("b".into()).await;

    h.submit("s".into(), vec![
        Envelope::to(vec!["a".into()], vec![0xaa]),
        Envelope::to(vec!["b".into()], vec![0xbb]),
    ])
    .await;

    let ma = a.recv().await.unwrap();
    let mb = b.recv().await.unwrap();
    assert_eq!(ma.envelopes.len(), 1);
    assert_eq!(ma.envelopes[0].payload, vec![0xaa]);
    assert_eq!(mb.envelopes.len(), 1);
    assert_eq!(mb.envelopes[0].payload, vec![0xbb]);
}

// Spec 7.1 and 19 point 1: delivering the sequence anyway is what keeps
// `check_watermark` meaning what it means. A subscriber addressed nothing must
// still see the sequence, or its next real delivery reads as an unrecoverable
// gap.
//
// Bounded, because the failure mode is a hang. An actor that skips a subscriber
// with nothing addressed to it sends `b` no message at all, and a bare
// `b.recv().await` would then wait for ever and block the suite instead of
// reporting. `sequencer_events.rs:98-100` records the same rule for the same
// reason.
#[tokio::test]
async fn a_subscriber_addressed_nothing_still_receives_the_sequence() {
    let h = SequencerHandle::spawn(64);
    let mut b = h.subscribe("b".into()).await;

    let seq = h
        .submit("s".into(), vec![Envelope::to(vec!["a".into()], vec![0xaa])])
        .await;

    let m = tokio::time::timeout(std::time::Duration::from_secs(5), b.recv())
        .await
        .expect("a subscriber addressed nothing must still be delivered the sequence")
        .unwrap();
    assert_eq!(m.sequence, seq);
    assert!(m.envelopes.is_empty(), "delivered, carrying nothing");
}

// Spec 7.1's one documented special case. 3a's messages are broadcasts.
#[tokio::test]
async fn an_empty_recipient_list_reaches_every_subscriber() {
    let h = SequencerHandle::spawn(64);
    let mut a = h.subscribe("a".into()).await;
    let mut b = h.subscribe("b".into()).await;

    h.submit("s".into(), vec![Envelope::broadcast(vec![7])]).await;

    for rx in [&mut a, &mut b] {
        let m = rx.recv().await.unwrap();
        assert_eq!(m.envelopes.len(), 1);
        assert_eq!(m.envelopes[0].payload, vec![7]);
    }
}
```

Adapt the three existing tests in this file to the new signature. Each submitted
`vec![i]` becomes `vec![Envelope::broadcast(vec![i])]`, and each read of
`m.payload` becomes `m.envelopes[0].payload`. In
`two_subscribers_agree_on_total_order`, the `key` closure becomes:

```rust
    let key = |m: &SequencedMessage| {
        (m.sequence, m.sender.clone(), m.envelopes.iter().map(|e| e.payload.clone()).collect::<Vec<_>>())
    };
```

- [ ] **Step 2: Run the tests and watch them fail**

Run: `cargo test -p altcanton-sync --test sequencer_core`
Expected: FAIL to compile, for two reasons at once. `submit` still takes
`Vec<u8>`, and `altcanton-participant`'s library — a dev-dependency of this
crate — no longer compiles against Task 1's `SubmitRequest`. Read the
compile-unit section above.

- [ ] **Step 3: Change the actor**

In `crates/altcanton-sync/src/sequencer.rs`, add `Envelope` to the `use
altcanton_proto::...` line. Change `Command::Submit`'s `payload: Vec<u8>` to
`envelopes: Vec<Envelope>`, and `SequencerHandle::submit`'s signature to match,
forwarding `envelopes` in place of `payload`.

Add the filter above `async fn run`:

```rust
/// The envelopes of one batch this subscriber may see (§7.1). An empty
/// recipient list is a broadcast: 3a's messages carry one, and their tests keep
/// their meaning only while that holds.
fn addressed_to(envelopes: &[Envelope], subscriber: &str) -> Vec<Envelope> {
    envelopes
        .iter()
        .filter(|e| e.recipients.is_empty() || e.recipients.iter().any(|r| r == subscriber))
        .cloned()
        .collect()
}
```

Replace the `Command::Submit` arm's body. The message is now built per
subscriber, so nothing moves into a shared `msg` and the fields stay readable:

```rust
            Command::Submit { sender, envelopes, reply } => {
                let sequence = next;
                next += 1;
                tracing::info!(
                    node = SYNCHRONIZER,
                    seq = sequence,
                    sender = %sender,
                    envelopes = envelopes.len(),
                    bytes = envelopes.iter().map(|e| e.payload.len()).sum::<usize>(),
                    "sequenced"
                );
                // Fan out in sequence order. Every subscriber receives the
                // sequence; only its own envelopes travel with it (§7.1). A
                // subscriber addressed nothing gets an empty list rather than
                // nothing at all, which is what keeps `check_watermark`
                // meaning what it means (§11).
                //
                // `try_send` never blocks the actor: a subscriber whose bounded
                // channel is Full, or that has hung up (Closed), is dropped and
                // logged — it cannot stall the global order (§7). Global
                // assignment stays gap-free regardless.
                //
                // Reaping is submit-driven: a hung/disconnected subscriber is
                // removed only when a later Submit try-sends to it and observes
                // Full/Closed. With no submit traffic, dropped subscribers linger
                // in `subs`. That is acceptable for 3a (any submit bounds it, and
                // the expected workload submits); independent liveness — reaping
                // on stream-drop or on a timer, plus the broader subscriber
                // lifecycle — is a 3b concern (per the Layer 3 decomposition).
                subs.retain(|s| {
                    let msg = SequencedMessage {
                        sequence,
                        sender: sender.clone(),
                        envelopes: addressed_to(&envelopes, &s.id),
                    };
                    match s.tx.try_send(msg) {
                        Ok(()) => true,
                        Err(e) => {
```

Keep the existing `Err(e)` body — the two `reason` arms, the comment above them,
and the `warn!` — unchanged, then close with `}` for the added `match` block.
`let _ = reply.send(sequence);` stays.

The `sequenced` event moved above the fan-out and changed its fields. That is
Task 3's assertion; write it here because the fields no longer exist to read off
a shared `msg`.

- [ ] **Step 4: Check the library, and leave the green run to Task 5**

Run: `cargo check -p altcanton-sync --lib`
Expected: **exactly one error**, `no field `payload` on type `SubmitRequest`` at
`service.rs:34`. Task 4 owns that line — do not fix it here. Any other error is
this task's.

That command skips dev-dependencies, so it never reaches `altcanton-participant`.
Do not run `cargo test -p altcanton-sync`: it fails on that crate, which says
nothing about this task's code. **Task 5's Step 6 is this task's green gate**,
and it expects 7 passed here — 3 existing and 4 new.

- [ ] **Step 5: Prove each new test can fail — measured at Task 5's Step 7**

Four sabotages, one at a time, each reverted before the next. Record the red set
for each in the pull request. **They run after Task 5's gate is green**, because
a sabotage needs a green baseline to move away from, and there is none until
then. The table is here, beside the code it sabotages.

Measure each with `cargo test -p altcanton-sync --test sequencer_core`, and
report the red set for that target. **A workspace run reddens far more and
measures nothing**: every 3a path submits a broadcast, so rows 1, 2 and 4 reach
`sequencing_grpc`, `wire_smoke`, `apply_loop`, `apply_events` and
`e2e_multi_participant` as well.

| Sabotage | Expected red, in `sequencer_core` |
|---|---|
| `addressed_to` returns `envelopes.to_vec()` unfiltered | `a_subscriber_receives_only_the_envelopes_addressed_to_it` **and** `a_subscriber_addressed_nothing_still_receives_the_sequence` |
| `addressed_to` drops the `e.recipients.is_empty()` disjunct | `an_empty_recipient_list_reaches_every_subscriber` **and** `monotonic_gap_free_and_delivered_equals_assigned` |
| `subs.retain` keeps a subscriber whose filtered list is empty but try-sends it nothing | `a_subscriber_addressed_nothing_still_receives_the_sequence` alone |
| The actor emits one `SequencedMessage` per envelope, each with its own sequence | `one_sequence_covers_a_whole_batch` **and** `a_subscriber_receives_only_the_envelopes_addressed_to_it` |

Each must redden exactly the tests named — no more, and no fewer.

**Three rows name two tests, and the second name is the correction.** An earlier
revision claimed each row isolated one test, and three of the four claims were
false. Row 1: an unfiltered fan-out hands `b` an envelope addressed to `a`, so
`assert!(m.envelopes.is_empty())` fails too. Row 2: with the broadcast disjunct
gone, `two_subscribers_agree_on_total_order` stays **green** — both subscribers
receive empty lists, so their keys still agree — and
`slow_subscriber_dropped_others_proceed` never reads a payload, so it stays green
as well; the one adapted 3a test that moves is
`monotonic_gap_free_and_delivered_equals_assigned`, which indexes
`envelopes[0]`. Row 4: read as `next += envelopes.len()`, every assertion still
holds and **nothing** reddens, which is why the row now names the per-envelope
message split instead; that split leaves `b`'s first message empty, so the
addressing test moves with it.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-sync/src/sequencer.rs crates/altcanton-sync/tests/sequencer_core.rs
git commit -m "Deliver every sequence, carrying only a subscriber's envelopes"
```

---

## Task 3: The `sequenced` event counts envelopes

**Files:**
- Test: `crates/altcanton-sync/tests/sequencer_events.rs`

The event itself changed in Task 2, because its fields could no longer be read
off a moved `msg`. This task pins it.

**Interfaces:**
- Consumes: the `sequenced` event from Task 2.
- Produces: nothing.

- [ ] **Step 1: Adapt the file and add the assertion**

In `crates/altcanton-sync/tests/sequencer_events.rs`, change both `h.submit`
calls to pass `vec![Envelope::broadcast(vec![i])]` and
`vec![Envelope::broadcast(vec![99])]`, importing `altcanton_proto::Envelope`.

The file already binds `sequenced` at line 77, from `first_pass`, and already
asserts `bytes` at line 81. Add one line directly below that assertion, reusing
that binding:

```rust
    // A reader of a 3d trace has to see how wide a batch was, not only how many
    // bytes it carried. One confirmation request is one sequence and many
    // envelopes, so the count is what says the request was addressed at all.
    assert_eq!(sequenced[0]["fields"]["envelopes"], 1);
```

**Do not re-bind `sequenced` and do not repeat the `bytes` assertion.** `events`
is a function in this file (`sequencer_events.rs:30`), not a variable, so
`with_message(&events, ...)` does not compile, and a second `bytes` assertion
duplicates line 81.

- [ ] **Step 2: The run waits for Task 5**

`cargo test -p altcanton-sync --test sequencer_events` does not build yet, for
the reason the compile-unit section gives. **Task 5's Step 6 runs it**, and
expects this file's single test to pass.

- [ ] **Step 3: Prove it can fail — measured at Task 5's Step 7**

Delete the `envelopes = envelopes.len(),` line from the `sequenced` event in
`sequencer.rs`. Expected red: this test alone, across the whole
`altcanton-sync` group. Restore it.

- [ ] **Step 4: Commit**

```bash
git add crates/altcanton-sync/tests/sequencer_events.rs
git commit -m "Report how wide a sequenced batch was, not only its bytes"
```

---

## Task 4: The gRPC adapters carry envelopes

**Files:**
- Modify: `crates/altcanton-sync/src/service.rs:34`
- Modify: `crates/altcanton-participant/src/client.rs`
- Modify: `crates/altcanton-participant/src/main.rs:150,160`
- Test: `crates/altcanton-sync/tests/sequencing_grpc.rs`, `crates/altcanton-sync/tests/wire_smoke.rs`

**Interfaces:**
- Consumes: `SequencerHandle::submit` from Task 2, `Envelope` from Task 1.
- Produces: `altcanton_participant::client::submit(&mut SequencerClient<Channel>, String, Vec<Envelope>) -> Result<u64, tonic::Status>`.

- [ ] **Step 1: Adapt the two test files**

In `crates/altcanton-sync/tests/sequencing_grpc.rs`: import `Envelope`, change
the `SubmitRequest { sender: "S".into(), payload: vec![i] }` literal at line 52
to `envelopes: vec![Envelope::broadcast(vec![i])]`, and change the `key` closure
at line 70 to map over `m.envelopes` exactly as Task 2's did.

**This file holds a second test, and it also stops compiling.**
`participant_client_submit_delivered_over_grpc` calls the helper whose signature
Step 3 changes. Line 98 becomes:

```rust
    let seq = participant::submit(&mut pc, "P".into(), vec![Envelope::broadcast(vec![42])])
        .await
        .unwrap();
```

and line 104's `assert_eq!(m.payload, vec![42])` becomes:

```rust
    assert_eq!(m.envelopes.len(), 1);
    assert_eq!(m.envelopes[0].payload, vec![42]);
```

In `crates/altcanton-sync/tests/wire_smoke.rs`: the same for the one
`SubmitRequest`, and `assert_eq!(msg.payload, vec![9])` becomes:

```rust
    assert_eq!(msg.envelopes.len(), 1);
    assert_eq!(msg.envelopes[0].payload, vec![9]);
```

- [ ] **Step 2: Run them and watch them fail**

Run: `cargo test -p altcanton-sync --test sequencing_grpc --test wire_smoke`
Expected: FAIL to compile. `SubmitRequest` has no `payload`, and
`altcanton-participant`'s library does not build either.

- [ ] **Step 3: Change the service and the client**

`crates/altcanton-sync/src/service.rs`, in `submit`:

```rust
        let sequence = self.handle.submit(req.sender, req.envelopes).await;
```

`crates/altcanton-participant/src/client.rs`, replacing the `submit` helper:

```rust
use altcanton_proto::{Envelope, SequencerClient, SubmitRequest};

/// Submit a batch of envelopes for global ordering; returns the assigned
/// sequence. The batch gets one sequence, per §7.1.
pub async fn submit(
    client: &mut SequencerClient<Channel>,
    sender: String,
    envelopes: Vec<Envelope>,
) -> Result<u64, tonic::Status> {
    let resp = client
        .submit(SubmitRequest { sender, envelopes })
        .await?
        .into_inner();
    Ok(resp.sequence)
}
```

`crates/altcanton-participant/src/main.rs:150` — the 3a `--submit` path sends one
broadcast envelope, which is what 3a's payload always was:

```rust
        let seq = client::submit(
            &mut c,
            cfg.id.clone(),
            vec![altcanton_proto::Envelope::broadcast(payload.into_bytes())],
        )
        .await?;
```

`crates/altcanton-participant/src/main.rs:160` — the transport-only delivery log:

```rust
            envelopes = m.envelopes.len(),
            bytes = m.envelopes.iter().map(|e| e.payload.len()).sum::<usize>(),
```

- [ ] **Step 4: Check the library, and leave the green run to Task 5**

Run: `cargo check -p altcanton-sync --lib`
Expected: **clean**. Step 3 fixes `service.rs:34`, which was the one error Task 2
left standing, so this crate's library compiles from here.

`altcanton-participant`'s library still does not, and Task 5 fixes it.
**Task 5's Step 6 is this task's green gate**, and it expects both targets to
pass there.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-sync/src/service.rs crates/altcanton-participant/src/client.rs crates/altcanton-participant/src/main.rs crates/altcanton-sync/tests/sequencing_grpc.rs crates/altcanton-sync/tests/wire_smoke.rs
git commit -m "Pass envelopes through the gRPC service and its client"
```

---

## Task 5: The apply loop reads one envelope, and an empty delivery is bookkeeping

**Files:**
- Modify: `crates/altcanton-participant/src/run.rs:85`
- Modify: `crates/altcanton-participant/src/submission.rs:263`
- Test: `crates/altcanton-participant/tests/apply_loop.rs`, `crates/altcanton-participant/tests/apply_events.rs`, `crates/altcanton-view/tests/e2e_multi_participant.rs`

**Interfaces:**
- Consumes: `client::submit` from Task 4.
- Produces: nothing new that later tasks read.

The submission service keeps broadcasting one envelope holding an encoded
`Transaction`. Addressing real views is PR B's work. What lands here is the
empty-delivery rule §11 needs, and the test that proves the watermark survives it.

- [ ] **Step 1: Give `a_create` a contract id**

`a_create()` hardcodes `c0` (`apply_loop.rs:43`), and this task's test needs two
creates in one store. A second `c0` is refused by the duplicate-contract gate
(`altcanton-view/src/pipeline.rs:176-186`), which publishes
`ApplyOutcome::Rejected` rather than `Applied`.

Change the signature to `fn a_create(cid: &str) -> Transaction`, use `cid` for
`contract_id`, and update the two existing callers — `apply_loop.rs:89` and
`apply_loop.rs:119` — to `a_create("c0")`. `apply_events.rs` already carries this
exact shape, so the two files match afterwards.

- [ ] **Step 2: Write the failing test**

Add to `crates/altcanton-participant/tests/apply_loop.rs`. It follows
`every_applied_sequence_is_published_to_subscribers` exactly: `start_sequencer`,
`start_store`, one apply loop, one broadcast channel. Add `Envelope` to the
`use altcanton_proto::{...}` line at the top of the file.

```rust
/// §11 and §19 point 1. A participant that receives empty deliveries for a run
/// of sequences keeps applying: its watermark advances across them, so a later
/// real delivery is not read as a gap.
///
/// **Sequence 0 is what arms this test, and without it the test cannot fail.**
/// `check_watermark` exempts a fresh store from its gap check: `applied_seq`
/// reads -1 until something is applied, and the gap branch is guarded by
/// `applied >= 0` (`altcanton-view/src/pipeline.rs:208-243`,
/// `altcanton-view/src/store.rs:76-92`). A test that sent only the three empty
/// deliveries would meet that exemption on its next real delivery, apply it, and
/// stay green with the empty arm deleted.
///
/// With sequence 0 applied first, the watermark is 0. Delete the empty arm's
/// `skip` and sequence 4 arrives against a watermark of 0, which is the hole
/// `check_watermark` refuses. The node stops, the apply loop drops the broadcast
/// sender, and `rx.recv()` returns a closed-channel error rather than an outcome.
#[tokio::test(flavor = "multi_thread")]
async fn empty_deliveries_do_not_read_as_a_gap() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;

    let (outcomes, mut rx) = tokio::sync::broadcast::channel(16);
    let mut c = client::connect(addr).await.unwrap();
    let stream = run::subscribe(&mut c, "p1").await.unwrap();
    let _loop_handle = tokio::spawn(run::apply_stream(
        stream,
        store,
        "p1".to_string(),
        vec![PartyId("alice".into())],
        outcomes,
    ));

    // Sequence 0 applies, which moves the watermark off -1 and arms the gap
    // check for everything below.
    client::submit(
        &mut c,
        "p1".into(),
        vec![Envelope::broadcast(codec::encode_bytes(&a_create("c0")))],
    )
    .await
    .unwrap();
    let (first, outcome) =
        tokio::time::timeout(std::time::Duration::from_secs(60), rx.recv())
            .await
            .expect("the first delivery must apply")
            .unwrap();
    assert_eq!(first, 0);
    assert_eq!(outcome, altcanton_view::ApplyOutcome::Applied);

    // Three sequences addressed to a subscriber that is not this one. Each
    // reaches p1 as a delivery with an empty envelope list.
    for _ in 0..3 {
        client::submit(&mut c, "p2".into(), vec![Envelope::to(vec!["p2".into()], vec![0xff])])
            .await
            .unwrap();
    }
    let seq = client::submit(
        &mut c,
        "p1".into(),
        vec![Envelope::broadcast(codec::encode_bytes(&a_create("c1")))],
    )
    .await
    .unwrap();
    assert_eq!(seq, 4, "the three empty deliveries were sequenced 1, 2 and 3");

    let (got_seq, outcome) =
        tokio::time::timeout(std::time::Duration::from_secs(60), rx.recv())
            .await
            .expect("the fifth delivery must apply, not stop the node")
            .unwrap();
    assert_eq!(got_seq, seq);
    assert_eq!(outcome, altcanton_view::ApplyOutcome::Applied);
}
```

- [ ] **Step 3: Run it and watch it fail**

Run: `cargo test -p altcanton-participant --test apply_loop empty_deliveries -- --test-threads=1`
Expected: FAIL to compile — `submit` takes envelopes and `run.rs` still reads
`msg.payload`.

- [ ] **Step 4: Change the apply loop**

In `crates/altcanton-participant/src/run.rs`, add a helper above `apply_stream`.
Three arms now need the same bookkeeping, and the store-error handling was
already written twice:

```rust
/// Advance the watermark for a delivered sequence that carried nothing to
/// apply, or stop the node if the store refuses.
///
/// It was delivered; it just held nothing. Left behind, the next sequence reads
/// as a hole and `apply_sequenced` stops the node for a delivery that was never
/// missed. Three arms reach here: an empty delivery, a delivery this node cannot
/// read, and an undecodable payload.
async fn skip(store: &ParticipantStore, id: &str, seq: u64) -> Result<(), String> {
    match record_skipped(store, seq).await {
        Ok(()) => Ok(()),
        Err(e) => {
            tracing::error!(node = %id, seq, error = ?e, "store error");
            Err(format!("[{id}] store error at seq {seq}: {e:?}"))
        }
    }
}
```

Replace the worker's `match codec::decode_bytes(&msg.payload)` with an envelope
read in front of it:

```rust
            while let Some(msg) = rx.recv().await {
                // §7.1 delivers every sequence to every subscriber, carrying only
                // that subscriber's envelopes. A subscriber addressed nothing
                // receives the message with an empty list, and the watermark still
                // has to move: `check_watermark` reads a hole as loss this node can
                // never recover, which an empty delivery is not (§11, §19 point 1).
                //
                // PR A sends exactly one envelope per submit, always a broadcast.
                // A batch of several is PR B's shape, and until the two-phase loop
                // exists this node cannot say which one it should apply. It reports
                // that and moves its watermark rather than guessing.
                let payload = match msg.envelopes.as_slice() {
                    [one] => one.payload.clone(),
                    [] => {
                        tracing::debug!(node = %id, seq = msg.sequence, "nothing addressed here");
                        skip(&store, &id, msg.sequence).await?;
                        continue;
                    }
                    many => {
                        tracing::warn!(
                            node = %id,
                            seq = msg.sequence,
                            envelopes = many.len(),
                            "more than one envelope in a delivery"
                        );
                        skip(&store, &id, msg.sequence).await?;
                        continue;
                    }
                };
                match codec::decode_bytes(&payload) {
```

In the `Err(e)` arm of that `match` — the undecodable-payload arm — replace the
inline `record_skipped` block with `skip(&store, &id, msg.sequence).await?;`,
keeping the `warn!` above it and its comment unchanged.

The worker's return type is `Result<(), String>`, so `?` on `skip` returns the
same string the inline blocks built.

In `crates/altcanton-participant/src/submission.rs:263`:

```rust
            let sequence = crate::client::submit(
                &mut client,
                self.id.clone(),
                vec![altcanton_proto::Envelope::broadcast(codec::encode_bytes(&txn))],
            )
            .await
            .map_err(|e| Status::unavailable(format!("the sequencer refused it: {e}")))?;
```

- [ ] **Step 5: Adapt the other three test files**

`crates/altcanton-participant/tests/apply_events.rs` — three `client::submit`
calls, at lines 123, 132 and 139; wrap each payload in
`vec![Envelope::broadcast(...)]`. Add `Envelope` to its
`use altcanton_proto::{codec, SequencerServer};` line.

`crates/altcanton-participant/tests/apply_loop.rs:87` — the raw `SubmitRequest`
literal gains `envelopes: vec![Envelope::broadcast(...)]`; line 119's
`client::submit` wraps the same way. Both already read `a_create("c0")` after
Step 1.

`crates/altcanton-view/tests/e2e_multi_participant.rs:155` — the `SubmitRequest`
literal, the same way. Line 56's `codec::decode_bytes(&msg.payload)` becomes
`codec::decode_bytes(&msg.envelopes[0].payload)`. Add `Envelope` to its
`use altcanton_proto::{...}` line at line 12.

- [ ] **Step 6: The green gate for Tasks 2 through 5**

The workspace compiles again from here, so this is the first run that measures
anything. It gates four tasks, not one.

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-view -- --test-threads=3
```

Expected:

| Target | Expected | Whose |
|---|---|---|
| `altcanton-proto --test generated_types` | 2 passed | Task 1 |
| `altcanton-sync --test sequencer_core` | 7 passed (3 existing, 4 new) | Task 2 |
| `altcanton-sync --test sequencer_events` | 1 passed | Task 3 |
| `altcanton-sync --test sequencing_grpc`, `--test wire_smoke` | 2 and 1 passed | Task 4 |
| `altcanton-participant` group | 35 passed (34 plus the new one) | Task 5 |
| `altcanton-view` group | 23 passed, unchanged | Task 5 |

The workspace group reads 448 + 5 = **453** here: Task 1's one new test and Task
2's four. Tasks 6 to 9 take it the rest of the way to 466.

`apply_loop.rs` now starts seven Neo4j containers rather than six, one per test,
which is why the participant group runs at one thread.

**A target that does not reach its number is a finding for the task that owns
it.** Say which, before running any sabotage.

- [ ] **Step 7: Prove every new test can fail — Tasks 2, 3 and 5**

Six sabotages, one at a time, each reverted before the next — four from Task 2,
one from Task 3, one from this task. They wait until here because a sabotage
needs a green baseline, and Step 6 is the first one.

**Task 2's four**, from its Step 5 table, measured with
`cargo test -p altcanton-sync --test sequencer_core`.

**Task 3's one**, from its Step 3, measured with
`cargo test -p altcanton-sync` — expected red is
`the_sequencer_reports_the_order_it_assigned_and_the_subscriber_it_dropped`
alone, across the whole group.

**Task 5's own.** Delete the `skip(&store, &id, msg.sequence).await?;` line from
the `[]` arm, leaving its `continue;`. Expected red:
`empty_deliveries_do_not_read_as_a_gap` alone. Restore it. Run it with
`cargo test -p altcanton-participant --test apply_loop -- --test-threads=1`.

**What that red looks like, measured on this branch.** The visible failure is a
closed broadcast channel: `rx.recv()` answers `Err(RecvError::Closed)` and the
`.unwrap()` panics. **It does not print `sequence gap`.** `apply_loop.rs`
installs no tracing subscriber, so `check_watermark`'s event is dropped, and the
test binds the apply loop's join handle as `_loop_handle` and never reads the
error it returns. The `sequence gap` text lives in exactly those two places, and
the test reads neither.

So confirming the cause takes one more step, and it is worth taking. Add a
temporary `eprintln!` on the apply loop's returned error, or await
`_loop_handle`, and read the message. It must be
`sequence gap: applied through 0, next delivered is 4; 1..=3 were never delivered and cannot be recovered`.
Remove the probe before committing. A closed channel on its own would also follow
from the loop dying for an unrelated reason, and this is what rules that out.

Record all six red sets in the pull request. Tasks 4, 6, 7, 8 and 9 keep their
own sabotage steps where they stand, because each of those runs after the tree
compiles.

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-participant/src/run.rs crates/altcanton-participant/src/submission.rs crates/altcanton-participant/tests/apply_loop.rs crates/altcanton-participant/tests/apply_events.rs crates/altcanton-view/tests/e2e_multi_participant.rs
git commit -m "Advance the watermark across a delivery addressed elsewhere"
```

---

## Task 6: The response and verdict types move to `altcanton-validation`

**Files:**
- Create: `crates/altcanton-validation/src/confirmation.rs`
- Modify: `crates/altcanton-validation/src/lib.rs`
- Modify: `crates/altcanton-validation/src/reason.rs`
- Modify: `crates/altcanton-sync/src/mediator.rs:109-142`

**Interfaces:**
- Consumes: `ReasonCode`, `ViewRejection`, `Hash` — all already in `altcanton-validation`.
- Produces: `altcanton_validation::confirmation::{ViewResponse, ConfirmationResponse, CountedResponse, Verdict}`,
  re-exported from `altcanton_validation`. `ReasonCode::from_wire(&str) -> Option<ReasonCode>`.

Decision 1 above gives the reason for the move.

- [ ] **Step 1: Write the failing test**

Append to `reason.rs`'s existing `mod tests`:

```rust
    // The wire carries `as_str`'s spelling. A reader must be able to get back
    // the code, and §7.2's set is closed, so a code outside it is a malformed
    // message rather than an unknown-but-tolerable one.
    #[test]
    fn every_reason_code_round_trips_through_its_wire_spelling() {
        for code in ReasonCode::ALL {
            assert_eq!(ReasonCode::from_wire(code.as_str()), Some(code));
        }
    }

    #[test]
    fn a_code_outside_the_closed_set_does_not_parse() {
        assert_eq!(ReasonCode::from_wire("nonsense"), None);
        assert_eq!(ReasonCode::from_wire(""), None);
    }
```

- [ ] **Step 2: Run it and watch it fail**

Run: `cargo test -p altcanton-validation reason`
Expected: FAIL to compile — no function `from_wire`.

- [ ] **Step 3: Add `from_wire`**

In `reason.rs`, inside `impl ReasonCode`, below `ALL`:

```rust
    /// The inverse of `as_str`, over §7.2's closed set. A string outside it is a
    /// malformed message: the mediator and §11's warnings both key on the code,
    /// so a code nothing recognises has nothing to key on.
    pub fn from_wire(s: &str) -> Option<ReasonCode> {
        ReasonCode::ALL.into_iter().find(|c| c.as_str() == s)
    }
```

- [ ] **Step 4: Move the four types**

Create `crates/altcanton-validation/src/confirmation.rs`:

```rust
//! §7.2's response and verdict, the messages a participant and the mediator
//! exchange about one transaction.
//!
//! They live here rather than in `altcanton-sync` because three crates read
//! them. `altcanton-proto` encodes them, and `altcanton-sync` already depends on
//! `altcanton-proto`, so defining them in the synchronizer's crate would close a
//! dependency cycle. `altcanton-view` and `altcanton-participant` need them too,
//! and neither may depend on the synchronizer.
//!
//! The mediator's own machinery — the aggregation, its deadlines and the entries
//! it ignores — stays in `altcanton-sync::mediator`, because only the mediator
//! runs it.

use crate::hash::Hash;
use crate::reason::ViewRejection;
use altcanton_model::PartyId;
```

Then move `ViewResponse`, `ConfirmationResponse`, `CountedResponse` and `Verdict`
out of `crates/altcanton-sync/src/mediator.rs` into this file **verbatim**,
including their doc comments and derives. Change nothing about them.

In `crates/altcanton-validation/src/lib.rs`, add `pub mod confirmation;` in
alphabetical position and a re-export beside the others:

```rust
pub use confirmation::{ConfirmationResponse, CountedResponse, Verdict, ViewResponse};
```

In `crates/altcanton-sync/src/mediator.rs`, delete the four definitions and
re-export them from their new home:

```rust
pub use altcanton_validation::confirmation::{ConfirmationResponse, CountedResponse, Verdict,
    ViewResponse};
```

**It must be `pub use`, not `use`.** Three readers depend on the old path.
`crates/altcanton-sync/src/lib.rs:14` re-exports all four through
`pub use mediator::{check_tree, Aggregator, ConfirmationResponse, CountedResponse, Ignored, Verdict, ViewResponse}`,
and both `tests/mediator_events.rs:9` and `tests/mediator_aggregation.rs:5`
import them from `altcanton_sync::mediator`. A private `use` is invisible outside
the module, so it would break the crate's own public API and both test files. The
`pub use` keeps every one of those paths resolving, which is what makes the claim
below true.

There is no single `use altcanton_validation::{...}` line to extend.
`mediator.rs` imports four separate module paths, at lines 8, 10, 11 and 12. This
is a fifth line beside them.

- [ ] **Step 5: Run the groups and watch them pass**

Run: `cargo test -p altcanton-validation && cargo test -p altcanton-sync`
Expected: both green, with the same counts as before plus the two new
`reason.rs` tests. Nothing in `altcanton-sync`'s mediator tests changes, because
Step 4's `pub use` keeps `altcanton_sync::mediator::ViewResponse` and its three
siblings resolving: the types are the same types at a path that still answers.

- [ ] **Step 6: Prove the new tests can fail**

Change `from_wire` to compare `c.as_str() != s`. Expected red: both new tests,
and nothing else. Restore it.

- [ ] **Step 7: Commit**

```bash
git add crates/altcanton-validation/src/confirmation.rs crates/altcanton-validation/src/lib.rs crates/altcanton-validation/src/reason.rs crates/altcanton-sync/src/mediator.rs
git commit -m "Move the response and verdict where three crates can read them"
```

---

## Task 7: `confirmation.proto`

**Files:**
- Create: `crates/altcanton-proto/proto/confirmation.proto`
- Modify: `crates/altcanton-proto/build.rs`
- Modify: `crates/altcanton-proto/src/lib.rs`
- Modify: `crates/altcanton-proto/Cargo.toml`
- Test: `crates/altcanton-proto/tests/confirmation_wire.rs` (create)

**Interfaces:**
- Consumes: `altcanton.transaction.{Create, Fetch, CodeRef, FieldEntry}` from `transaction.proto`.
- Produces: the module `altcanton_proto::confirmation_proto`, holding
  `InformeeTree`, `InformeeView`, `Informee`, `ViewEnvelope`, `TopView`,
  `AncestorStep`, `FullView`, `Subview`, `CoreAction`, `CoreExercise`,
  `InputContract`, `ConfirmationResponse`, `ViewResponse`, `Verdict`,
  `CountedResponse`, `RejectReason`.

The generated module is named `confirmation_proto` rather than `confirmation`,
because Task 8 puts the codec at `altcanton_proto::confirmation` and the two must
not collide.

- [ ] **Step 1: Write the failing test**

Create `crates/altcanton-proto/tests/confirmation_wire.rs`:

```rust
use altcanton_proto::confirmation_proto as conf;

// The messages exist with §7.2's shape. A field this test names and the proto
// lacks is a compile error, which is the point: §7.2 fixes the field numbers and
// the plan must not quietly drift from them.
#[test]
fn the_confirmation_messages_have_seventy_twos_shape() {
    let step = conf::AncestorStep {
        core_hash: vec![0; 32],
        inputs_hash: vec![1; 32],
        informee_hash: vec![2; 32],
        anchors_hash: vec![3; 32],
        subview_hashes: vec![vec![4; 32]],
    };
    assert_eq!(step.subview_hashes.len(), 1);

    let informee = conf::Informee { party: "alice".into(), confirming: true };
    assert!(informee.confirming);

    let reason = conf::RejectReason { code: "conflict".into(), detail: "locked".into() };
    assert_eq!(reason.code, "conflict");

    let counted = conf::CountedResponse {
        view_hash: vec![5; 32],
        party: "bob".into(),
        approve: false,
    };
    assert!(!counted.approve);
}
```

- [ ] **Step 2: Run it and watch it fail**

Run: `cargo test -p altcanton-proto --test confirmation_wire`
Expected: FAIL to compile — no module `confirmation_proto`.

- [ ] **Step 3: Write the proto**

Create `crates/altcanton-proto/proto/confirmation.proto`:

```proto
syntax = "proto3";
package altcanton.confirmation;

import "transaction.proto";

// What the mediator receives. It holds hashes and the informee data, never
// content. core_hash, inputs_hash and anchors_hash are opaque to it, and it
// recomputes view_hash from all six fields (spec 6.6).
message InformeeTree { bytes root_hash = 1; bytes submitters_hash = 2;
                       repeated bytes root_view_hashes = 3; repeated InformeeView views = 4; }
message InformeeView { bytes view_hash = 1;
                       bytes core_hash = 2; bytes inputs_hash = 3; bytes anchors_hash = 4;
                       repeated Informee informees = 5; uint32 threshold = 6;
                       repeated bytes subview_hashes = 7; }
message Informee     { string party = 1; bool confirming = 2; }

// What a recipient participant receives. One TopView per maximal view, each with
// its own spine, because two maximal views have different ancestor chains.
// submitters and root_view_hashes are the whole preimage of root_hash beside
// H(submitters), so a recipient recomputes it (spec 6.6).
message ViewEnvelope { bytes root_hash = 1; repeated string submitters = 2;
                       repeated bytes root_view_hashes = 3; repeated TopView tops = 4; }
message TopView      { repeated AncestorStep spine = 1; FullView view = 2; }

// One ancestor, root-first. These five fields are the whole preimage of that
// ancestor's view hash, so a recipient recomputes it. Its own child's hash
// appears in subview_hashes. There is no threshold field: spec 6.6 folds the
// threshold into informee_hash, and a recipient needs only the hash.
message AncestorStep { bytes core_hash = 1; bytes inputs_hash = 2; bytes informee_hash = 3;
                       bytes anchors_hash = 4; repeated bytes subview_hashes = 5; }

// A view carries no hash of its own. Spec 6.6 computes a view hash from content,
// and spec 9's check 1 recomputes every one of them, so a declared hash would be
// a field nothing reads. Contrast InformeeView above, whose view_hash the
// mediator does recompute and compare: that one is load-bearing. Spec 19 point 6
// records the decision.
message FullView     { repeated CoreAction core = 1; repeated InputContract inputs = 2;
                       repeated Informee informees = 3; uint32 threshold = 4;
                       repeated Subview subviews = 5; }
message Subview      { uint32 anchor_core_index = 1; uint32 anchor_position = 2; FullView view = 3; }

// An action without its consequences. A transaction.Action nests them, and a
// view's unfolded children are subviews rather than consequences.
//
// Each core action carries its own node seed, because a merged core holds
// several original tree nodes. parent_index and parent_position give the core's
// own tree shape, which spec 6.1's fold takes away. The core's topmost action
// sets has_parent false. Spec 6.3 item 8.
//
// `create` and `fetch` name transaction.Create and transaction.Fetch rather than
// core-local copies, because neither carries consequences already. Spec 7.2's
// comment asks for a CoreCreate; it would be field-for-field identical to
// transaction.Create, and a duplicate that must stay identical is a duplicate
// that will drift. altcanton-validation's CoreKind reuses both the same way, and
// spec 7.2's own oneof already names transaction.Fetch.
message CoreAction   { bytes node_seed = 1;
                       bool has_parent = 5; uint32 parent_index = 6; uint32 parent_position = 7;
                       oneof kind { altcanton.transaction.Create create = 2;
                                    CoreExercise exercise = 3;
                                    altcanton.transaction.Fetch fetch = 4; } }

// An exercise with the consequences removed. transaction.Exercise carries them
// in field 7; a core's children are subviews or later core actions instead.
message CoreExercise { string target = 1;
                       string choice = 2;
                       repeated string actors = 3;
                       repeated string choice_observers = 4;
                       repeated altcanton.transaction.FieldEntry argument = 5;
                       bool consuming = 6; }

message InputContract { string contract_id = 1; altcanton.transaction.CodeRef code_ref = 2;
                        repeated string signatories = 3; repeated string observers = 4;
                        repeated altcanton.transaction.FieldEntry arguments = 5; }

// A response batches every view a participant answers at once. The sender is not
// a field: the sequencer's SequencedMessage carries it, and a second copy inside
// the body could disagree with it.
message ConfirmationResponse { bytes root_hash = 1; repeated ViewResponse views = 2; }
message ViewResponse         { bytes view_hash = 1; repeated string parties = 2;
                               bool approve = 3; RejectReason reason = 4; }
message Verdict              { bytes root_hash = 1; bool approve = 2; RejectReason reason = 3;
                               repeated CountedResponse counted = 4; }
message CountedResponse      { bytes view_hash = 1; string party = 2; bool approve = 3; }
// The code is spec 7.2's closed set, so the mediator can aggregate on it. The
// detail is free text and is never parsed: it is attacker-influenced.
message RejectReason         { string code = 1; string detail = 2; }
```

- [ ] **Step 4: Compile it and expose it**

`crates/altcanton-proto/build.rs` — add the file to the list:

```rust
            &["proto/sequencer.proto", "proto/transaction.proto", "proto/participant.proto",
              "proto/confirmation.proto"],
```

`crates/altcanton-proto/src/lib.rs` — add the module beside the others:

```rust
pub mod confirmation_proto {
    tonic::include_proto!("altcanton.confirmation");
}
```

`crates/altcanton-proto/Cargo.toml` — Task 8 needs this; add it now so the crate
compiles once:

```toml
altcanton-validation = { path = "../altcanton-validation" }
```

**This edits `Cargo.lock`**, which this repository commits, so the commit below
stages it. `altcanton-validation` depends only on `altcanton-model`, `serde`,
`sha2` and `thiserror`, so nothing here closes a cycle back onto
`altcanton-proto`.

- [ ] **Step 5: Run the test and watch it pass**

Run: `cargo test -p altcanton-proto --test confirmation_wire`
Expected: 1 passed.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-proto/proto/confirmation.proto crates/altcanton-proto/build.rs crates/altcanton-proto/src/lib.rs crates/altcanton-proto/Cargo.toml Cargo.lock crates/altcanton-proto/tests/confirmation_wire.rs
git commit -m "Define the confirmation protocol's messages"
```

---

## Task 8: The codec — a view envelope

**Files:**
- Create: `crates/altcanton-proto/src/confirmation.rs`
- Modify: `crates/altcanton-proto/src/lib.rs`
- Modify: `crates/altcanton-proto/src/codec.rs` (two new `CodecError` variants; `ps`, `sp` and `sp_required` widened to `pub(crate)`)
- Test: `crates/altcanton-proto/tests/confirmation_wire.rs`

**Interfaces:**
- Consumes: `confirmation_proto` from Task 7; `altcanton_validation::{View, CoreAction, CoreKind, CoreExercise, Anchor, Subview, InputContract, Informee, Role, ViewEnvelope, TopView, AncestorStep}`; `altcanton_validation::hash::{Hash, FieldHashes, view_hash}`.
- Produces:
  ```rust
  pub fn encode_view_envelope(e: &ViewEnvelope) -> conf::ViewEnvelope
  pub fn decode_view_envelope(p: &conf::ViewEnvelope) -> Result<ViewEnvelope, CodecError>
  pub fn encode_view_envelope_bytes(e: &ViewEnvelope) -> Vec<u8>
  pub fn decode_view_envelope_bytes(b: &[u8]) -> Result<ViewEnvelope, CodecError>
  ```

- [ ] **Step 1: Write the failing tests**

Add to `crates/altcanton-proto/tests/confirmation_wire.rs`. The fixture mirrors
`crates/altcanton-validation/tests/spine.rs`'s helpers, and it is built to reach
every arm the codec has: a core with four actions, two of them anchored to
another, an exercise, a create and a fetch, a non-empty input list, a subview,
and a spine of length one.

**The fetch is the third `CoreKind`, and an earlier revision of this fixture left
it out.** That revision claimed to reach "every arm" while naming only two of the
three variants, so `core_fetch`, `core_fetch_of` and both `Fetch` match arms in
`core_action`/`core_action_of` had no coverage at all. A round trip that silently
dropped a fetch's `target` or `actors` would have passed. Decoding is the
untrusted path, so an unexercised arm there is a gap rather than a nicety.

**The subview and the non-zero anchors are the same defect, found again by the
review pass after the code existed.** The revision that shipped to review claimed
"every arm" a second time and reached neither `subview` nor `subview_of`.
`envelope_for` sends a maximal view whole, and this fixture's maximal view had no
subviews, so no test ever built a `conf::Subview`. Every anchor in that fixture
also read `{0, 0}`, and a dropped `uint32` decodes back to zero. **Four
sabotages measured it.** Dropping `full_view`'s `subviews`, `core_action`'s
`parent_index`, `subview`'s `anchor_core_index` and `subview`'s `anchor_position`
each left all eleven tests green. The fixture now folds a second exercise under
the first, anchors the create at core index 1, and hangs a subview at position 1
of that same action. Each of the four sabotages then reddens
`a_view_envelope_round_trips_whole` and `a_round_tripped_view_hashes_to_the_same_value`,
and nothing else.

**Append the fetch as `core[2]`.** `an_exercise_with_no_actors_is_rejected` indexes
`core[0]` and matches on `Kind::Exercise`; appending keeps that test unchanged.

```rust
use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_proto::codec::CodecError;
use altcanton_proto::confirmation::{
    decode_view_envelope, decode_view_envelope_bytes, encode_view_envelope,
    encode_view_envelope_bytes,
};
use altcanton_validation::hash::view_hash;
use altcanton_validation::spine::{envelope_for, ViewEnvelope};
use altcanton_validation::view::{
    Anchor, CoreAction, CoreExercise, CoreKind, Informee, InputContract, Role, Subview, View,
};
use std::collections::BTreeSet;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn seed(b: u8) -> Seed { Seed([b; 32]) }

/// One input the core's exercise targets. A recipient is often an informee
/// through `actors` alone and has never stored the target, so the view carries
/// it (§6.3 item 3). The codec must round-trip its field map.
fn input(id: &str) -> InputContract {
    InputContract {
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: vec![p("alice")],
        observers: vec![p("bob")],
        arguments: fm!{"amount" => 5i64, "memo" => "hi"},
    }
}

/// Bob's view: an exercise on `t0` with a create folded under it. The create's
/// anchor is what exercises `CoreAction.has_parent`; the exercise's `None` is
/// what exercises the other branch.
fn folded_view() -> View {
    View {
        core: vec![
            CoreAction {
                node_seed: seed(2),
                parent: None,
                kind: CoreKind::Exercise(CoreExercise {
                    target: ContractId("t0".into()),
                    choice: "Do".into(),
                    actors: NonEmpty::one(p("bob")),
                    choice_observers: vec![p("carol")],
                    argument: fm!{"n" => 3i64},
                    consuming: true,
                }),
            },
            CoreAction {
                node_seed: seed(3),
                parent: Some(Anchor { core_index: 0, position: 1 }),
                kind: CoreKind::Create(Create {
                    contract_id: ContractId("c0".into()),
                    code_ref: CodeRef::new("m", "T"),
                    signatories: NonEmpty::one(p("bob")),
                    // Non-empty deliberately. An empty list is what a dropped
                    // `observers` decodes back to, so a fixture carrying one
                    // cannot tell the two apart.
                    observers: vec![p("carol")],
                    arguments: fm!{"n" => 4i64},
                }),
            },
        ],
        inputs: vec![input("t0")],
        informees: vec![
            Informee { party: p("bob"), role: Role::Confirming },
            Informee { party: p("carol"), role: Role::Plain },
        ],
        threshold: 1,
        subviews: vec![],
    }
}

/// Alice's root, holding bob's view. `envelope_for` with parties {bob} then
/// gives bob's view a spine of length one, so the codec's `AncestorStep` arm is
/// reached.
fn root_view() -> View {
    View {
        core: vec![CoreAction {
            node_seed: seed(1),
            parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("r0".into()),
                choice: "Run".into(),
                actors: NonEmpty::one(p("alice")),
                choice_observers: vec![],
                argument: fm!{},
                consuming: false,
            }),
        }],
        inputs: vec![input("r0")],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![Subview {
            anchor: Anchor { core_index: 0, position: 0 },
            view: folded_view(),
        }],
    }
}

fn envelope_fixture() -> ViewEnvelope {
    let bob: BTreeSet<PartyId> = [p("bob")].into_iter().collect();
    envelope_for(&[root_view()], &[p("alice")], &bob)
}

// A round trip must be the identity on the whole envelope, not on a summary of
// it. §9's check 1 recomputes every view hash from the content that arrives, so
// a field the codec drops changes a hash and rejects the transaction.
#[test]
fn a_view_envelope_round_trips_whole() {
    let envelope = envelope_fixture();
    let back = decode_view_envelope_bytes(&encode_view_envelope_bytes(&envelope)).unwrap();
    assert_eq!(back, envelope);
}

// The hashes are what the round trip is for. Asserting equality of the struct
// alone would stay green if two fields swapped places inside one view.
#[test]
fn a_round_tripped_view_hashes_to_the_same_value() {
    let envelope = envelope_fixture();
    let back = decode_view_envelope_bytes(&encode_view_envelope_bytes(&envelope)).unwrap();
    for (a, b) in envelope.tops.iter().zip(back.tops.iter()) {
        assert_eq!(view_hash(&a.view), view_hash(&b.view));
    }
    assert_eq!(back.root_hash, envelope.root_hash);
}

// Decoding takes bytes off the sequencer stream, so every field is untrusted.
// proto3 cannot constrain the length of `bytes`, and a 32-byte hash is the one
// length every check below depends on.
#[test]
fn a_hash_of_the_wrong_length_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    wire.root_hash = vec![0; 31];
    assert!(matches!(
        decode_view_envelope(&wire),
        Err(CodecError::BadHashLength(31))
    ));
}

// proto3 makes every `oneof` optional on the wire. A core action with no kind is
// a message the model has no shape for.
#[test]
fn a_core_action_with_no_kind_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    wire.tops[0].view.as_mut().unwrap().core[0].kind = None;
    assert!(matches!(
        decode_view_envelope(&wire),
        Err(CodecError::MissingField("CoreAction.kind"))
    ));
}

// `CoreExercise.actors` is a `NonEmpty` in the model, and proto3 cannot say so.
#[test]
fn an_exercise_with_no_actors_is_rejected() {
    let mut wire = encode_view_envelope(&envelope_fixture());
    let core = &mut wire.tops[0].view.as_mut().unwrap().core[0];
    match core.kind.as_mut().unwrap() {
        altcanton_proto::confirmation_proto::core_action::Kind::Exercise(ex) => ex.actors.clear(),
        other => panic!("the fixture's first core action is an exercise, got {other:?}"),
    }
    assert!(matches!(
        decode_view_envelope(&wire),
        Err(CodecError::EmptyPartySet("CoreExercise.actors"))
    ));
}
```

- [ ] **Step 2: Run them and watch them fail**

Run: `cargo test -p altcanton-proto --test confirmation_wire`
Expected: FAIL to compile — no module `altcanton_proto::confirmation`.

- [ ] **Step 3: Add the two error variants**

In `crates/altcanton-proto/src/codec.rs`, extend `CodecError` and its `Display`.
A nested message that did not arrive — `TopView.view`, `Subview.view`,
`InputContract.code_ref` — reports the existing `MissingField`, which
`codec.rs:159` already uses for exactly that on `Create.code_ref`. One term for
one concept.

```rust
    /// A hash must be exactly 32 bytes. Carries the length that arrived.
    BadHashLength(usize),
    /// A rejection carried a code outside §7.2's closed set. Carries the string.
    UnknownReasonCode(String),
```

```rust
            CodecError::BadHashLength(n) => write!(f, "hash is {n} bytes, expected 32"),
            CodecError::UnknownReasonCode(c) => write!(f, "reason code `{c}` is not in the closed set"),
```

**Widen three helpers in the same file, from private to `pub(crate)`.** `ps`,
`sp` and `sp_required` sit at `codec.rs:54-56` and are private today.
`confirmation.rs` is a sibling module, not a child, so a private `fn` in `codec`
is out of its reach and Step 4 cannot call any of the three. `args_to_proto` and
`proto_to_args` are already `pub` and need no change.

```rust
pub(crate) fn ps(v: &[PartyId]) -> Vec<String> { ... }
pub(crate) fn sp(v: &[String]) -> Vec<PartyId> { ... }
pub(crate) fn sp_required(v: &[String], path: &'static str) -> Result<NonEmpty<PartyId>, CodecError> { ... }
```

`pub(crate)` rather than `pub`: nothing outside this crate converts a party list,
and the three are helpers rather than interface.

- [ ] **Step 4: Write the codec**

Create `crates/altcanton-proto/src/confirmation.rs`. The module maps
`altcanton-validation`'s types to `confirmation.proto` and back.

**Ten names appear on both sides**: `ViewEnvelope`, `TopView`, `AncestorStep`,
`Informee`, `InputContract`, `Subview`, `ConfirmationResponse`, `ViewResponse`,
`Verdict` and `CountedResponse`. Import the model's names bare and reach the
wire's through one alias, exactly as the test file already does:

```rust
use crate::confirmation_proto as conf;
```

Then `ViewEnvelope` is always the model's and `conf::ViewEnvelope` is always the
wire's, which is what the signatures below assume. Never import a wire type bare.

Its header:

```rust
//! Model <-> proto conversion for the confirmation protocol (§7.2).
//!
//! Kept out of `codec.rs`, which owns the `Transaction` wire. The two share
//! `CodecError` and the scalar helpers and nothing else.
//!
//! Encoding is infallible: every model value has a wire shape. Decoding takes
//! bytes off the sequencer stream, so every message here is untrusted. proto3
//! makes each `oneof` and each message field optional and cannot constrain the
//! length of `bytes`, so decoding reports a `CodecError` rather than trusting
//! the sender.
```

Write these functions, following `codec.rs`'s style — small private `fn`s per
message, `ps`/`sp` for party lists, `args_to_proto`/`proto_to_args` for field
maps, reused from `crate::codec`:

- `fn h(x: Hash) -> Vec<u8>` and `fn hash_of(b: &[u8]) -> Result<Hash, CodecError>`,
  the latter rejecting any length but 32 with `BadHashLength`.
- `fn seed_of(b: &[u8]) -> Result<Seed, CodecError>`, reusing `codec.rs`'s
  32-byte rule and `BadSeedLength`.
- `informee` and `informee_of`: `Role::Confirming` maps to `confirming: true`.
- `input_contract` and `input_contract_of`. **`codec.rs` has no `CodeRef`
  helper.** It inlines the conversion twice, at `codec.rs:129-132` and
  `codec.rs:159-162`. Write a local `code_ref`/`code_ref_of` pair here, because
  this module converts one in each direction and a name beats a third and fourth
  inline copy. `code_ref_of` reports `MissingField("InputContract.code_ref")`,
  which is what `codec.rs:159` already does for `Create.code_ref`.
- `core_exercise` and `core_exercise_of`, the latter using
  `sp_required(&p.actors, "CoreExercise.actors")`.
- `core_action` and `core_action_of`. `parent: Option<Anchor>` maps to
  `has_parent` plus the two `uint32` fields, per §7.2. On decode, `has_parent ==
  false` yields `None` whatever the two numbers hold. A missing `kind` reports
  `MissingField("CoreAction.kind")`, which is the string the test names.
- **Three model fields are `usize` against a `uint32` on the wire**, so both
  directions cast: `Anchor.core_index` (`view.rs:65`), `View.threshold`
  (`view.rs:96`) and `InformeeView.threshold` in Task 9. `Anchor.position` is
  already a `u32`.
- `full_view` and `full_view_of`, recursing through `Subview`.
- `ancestor_step` and `ancestor_step_of`, mapping `FieldHashes`'s four fields.
- `encode_view_envelope`, `decode_view_envelope`, and the two `_bytes` wrappers
  using `prost::Message::encode_to_vec` and `decode`, exactly as `codec.rs`'s
  `encode_bytes`/`decode_bytes` do.

`full_view` maps five fields each way and no hash, per Decision 3. `View` has no
`view_hash` field, so neither direction has one to carry.

- [ ] **Step 5: Declare the module**

In `crates/altcanton-proto/src/lib.rs`, beside `pub mod codec;`:

```rust
pub mod confirmation;
```

- [ ] **Step 6: Run the tests and watch them pass**

Run: `cargo test -p altcanton-proto --test confirmation_wire`
Expected: 6 passed.

- [ ] **Step 7: Prove each new test can fail**

Five sabotages, one at a time, each reverted before the next:

| Sabotage | Expected red |
|---|---|
| `core_action_of` returns `parent: None` always | `a_view_envelope_round_trips_whole` and `a_round_tripped_view_hashes_to_the_same_value` |
| `hash_of` pads a short input to 32 bytes instead of rejecting | `a_hash_of_the_wrong_length_is_rejected` alone |
| `core_action_of` defaults a missing `kind` to a fetch | `a_core_action_with_no_kind_is_rejected` alone |
| `core_exercise_of` uses `sp` instead of `sp_required` | `an_exercise_with_no_actors_is_rejected` alone |
| `full_view_of` drops `threshold`, reading 0 | **both** `a_view_envelope_round_trips_whole` and `a_round_tripped_view_hashes_to_the_same_value` |

The last row is the one worth reading, and its red set is two tests rather than
one. `threshold` is a plain field of `View`, so struct equality catches the drop;
and §6.6 folds the threshold into `informee_hash`, so the view hash moves too.
**Both tests go red, and only the hash test explains what breaks.** That is why
the second test exists — not to catch what the first misses, but to say what the
failure means.

**An earlier revision of this table named only the hash test here, and
contradicted the paragraph directly beneath it.** Execution measured both. A
table and its own prose disagreeing is findable by reading, and this one was
missed by a verification pass that read them separately.

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-proto/src/confirmation.rs crates/altcanton-proto/src/lib.rs crates/altcanton-proto/src/codec.rs crates/altcanton-proto/tests/confirmation_wire.rs
git commit -m "Encode and decode a view envelope, spine and all"
```

---

## Task 9: The codec — the informee tree, the response and the verdict

**Files:**
- Modify: `crates/altcanton-proto/src/confirmation.rs`
- Test: `crates/altcanton-proto/tests/confirmation_wire.rs`

**Interfaces:**
- Consumes: Task 8's private helpers; `altcanton_validation::{InformeeTree, InformeeView, ConfirmationResponse, ViewResponse, Verdict, CountedResponse, ReasonCode, ViewRejection}`.
- Produces:
  ```rust
  pub fn encode_informee_tree(t: &InformeeTree) -> conf::InformeeTree
  pub fn decode_informee_tree(p: &conf::InformeeTree) -> Result<InformeeTree, CodecError>
  pub fn encode_informee_tree_bytes(t: &InformeeTree) -> Vec<u8>
  pub fn decode_informee_tree_bytes(b: &[u8]) -> Result<InformeeTree, CodecError>
  pub fn encode_confirmation_response(r: &ConfirmationResponse) -> conf::ConfirmationResponse
  pub fn decode_confirmation_response(p: &conf::ConfirmationResponse, sender: &str) -> Result<ConfirmationResponse, CodecError>
  pub fn encode_confirmation_response_bytes(r: &ConfirmationResponse) -> Vec<u8>
  pub fn decode_confirmation_response_bytes(b: &[u8], sender: &str) -> Result<ConfirmationResponse, CodecError>
  pub fn encode_verdict(v: &Verdict) -> conf::Verdict
  pub fn decode_verdict(p: &conf::Verdict) -> Result<Verdict, CodecError>
  pub fn encode_verdict_bytes(v: &Verdict) -> Vec<u8>
  pub fn decode_verdict_bytes(b: &[u8]) -> Result<Verdict, CodecError>
  ```

`decode_confirmation_response` takes the sender separately. §7.2's message has no
sender field, and `SequencedMessage.sender` carries it. A second copy inside the
body could disagree with the sequencer's, and the mediator keys its warnings on
the sender.

- [ ] **Step 1: Write the failing tests**

Add to `crates/altcanton-proto/tests/confirmation_wire.rs`, extending its `use`
block with:

```rust
use altcanton_proto::confirmation::{
    decode_confirmation_response_bytes, decode_informee_tree_bytes, decode_verdict,
    decode_verdict_bytes, encode_confirmation_response_bytes, encode_informee_tree_bytes,
    encode_verdict, encode_verdict_bytes,
};
use altcanton_validation::confirmation::{
    ConfirmationResponse, CountedResponse, Verdict, ViewResponse,
};
use altcanton_validation::hash::Hash;
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
```

The tree fixture reuses Task 8's views, so the two halves of the codec are
tested against one shape:

```rust
fn tree_fixture() -> InformeeTree {
    informee_tree(&[root_view()], &[p("alice")])
}
```

```rust
#[test]
fn an_informee_tree_round_trips_whole() {
    let tree = tree_fixture();
    let back = decode_informee_tree_bytes(&encode_informee_tree_bytes(&tree)).unwrap();
    assert_eq!(back, tree);
}

// The sender is not in the body. It comes from the sequencer's own
// `SequencedMessage.sender`, so a decode has to be handed it.
#[test]
fn a_response_takes_its_sender_from_the_sequenced_message() {
    let r = ConfirmationResponse {
        sender: "participant-a".into(),
        root_hash: Hash([7; 32]),
        views: vec![
            ViewResponse {
                view_hash: Hash([8; 32]),
                parties: vec![PartyId("alice".into())],
                approve: true,
                reason: None,
            },
            // Both states of `reason`, deliberately, for the same reason the
            // verdict's `counted` carries both `approve` states: a fixture whose
            // only `reason` is `None` cannot tell a dropped reason from a
            // preserved one. An earlier revision carried only the `None` entry,
            // and `view_response` could drop the field with nothing going red.
            ViewResponse {
                view_hash: Hash([9; 32]),
                parties: vec![PartyId("bob".into())],
                approve: false,
                reason: Some(ViewRejection::new(ReasonCode::Conflict, "contract c0 is locked")),
            },
        ],
    };
    let back = decode_confirmation_response_bytes(
        &encode_confirmation_response_bytes(&r),
        "participant-a",
    )
    .unwrap();
    assert_eq!(back, r);

    let other = decode_confirmation_response_bytes(
        &encode_confirmation_response_bytes(&r),
        "participant-b",
    )
    .unwrap();
    assert_eq!(other.sender, "participant-b", "the sequencer's sender wins");
}

#[test]
fn a_verdict_round_trips_with_its_evidence() {
    let v = Verdict {
        root_hash: Hash([1; 32]),
        approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Conflict, "contract c0 is locked")),
        counted: vec![
            CountedResponse {
                view_hash: Hash([2; 32]),
                party: PartyId("bob".into()),
                approve: false,
            },
            // Both states, deliberately. With one `false` entry the round trip
            // cannot tell a dropped `approve` from a preserved one, because a
            // decode that always reads `false` reproduces it exactly. An earlier
            // revision carried only the `false` entry, and the sabotage below
            // reddened nothing.
            CountedResponse {
                view_hash: Hash([2; 32]),
                party: PartyId("carol".into()),
                approve: true,
            },
        ],
    };
    let back = decode_verdict_bytes(&encode_verdict_bytes(&v)).unwrap();
    assert_eq!(back, v);
}

// §7.2's set is closed, and both the mediator's aggregation and §11's warnings
// key on the code. A code outside the set has nothing to key on, so it is a
// malformed message rather than one to pass along.
#[test]
fn a_reject_reason_outside_the_closed_set_is_rejected() {
    let mut wire = encode_verdict(&Verdict {
        root_hash: Hash([1; 32]),
        approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Timeout, "no answer")),
        counted: vec![],
    });
    wire.reason.as_mut().unwrap().code = "made_up".into();
    assert!(matches!(
        decode_verdict(&wire),
        Err(CodecError::UnknownReasonCode(c)) if c == "made_up"
    ));
}

// proto3 has no null. An approving verdict carries no reason, and an unset
// message field is how that travels.
#[test]
fn an_approving_verdict_carries_no_reason() {
    let v = Verdict { root_hash: Hash([3; 32]), approve: true, reason: None, counted: vec![] };
    let wire = encode_verdict(&v);
    assert!(wire.reason.is_none());
    assert_eq!(decode_verdict(&wire).unwrap(), v);
}
```

- [ ] **Step 2: Run them and watch them fail**

Run: `cargo test -p altcanton-proto --test confirmation_wire`
Expected: FAIL to compile — the twelve functions do not exist.

- [ ] **Step 3: Write them**

In `crates/altcanton-proto/src/confirmation.rs`, add:

- `informee_view` / `informee_view_of`, reusing Task 8's `hash_of` and
  `informee_of`. `threshold` maps `usize` to `uint32` and back.
- `encode_informee_tree` / `decode_informee_tree` over `InformeeView` lists.
- `reject_reason` / `reject_reason_of`. Encode writes
  `RejectReason { code: r.code.as_str().into(), detail: r.detail.clone() }`.
  Decode uses `ReasonCode::from_wire(&p.code).ok_or_else(|| CodecError::UnknownReasonCode(p.code.clone()))?`.
- `view_response` / `view_response_of`, mapping `Option<ViewRejection>` to the
  optional message.
- `encode_confirmation_response` / `decode_confirmation_response`, the latter
  taking `sender: &str` and putting it on the struct.
- `counted_response` / `counted_response_of`.
- `encode_verdict` / `decode_verdict`.
- The four `_bytes` wrappers, following `codec.rs`.

- [ ] **Step 4: Run them and watch them pass**

Run: `cargo test -p altcanton-proto --test confirmation_wire`
Expected: 11 passed.

- [ ] **Step 5: Prove each new test can fail**

| Sabotage | Expected red |
|---|---|
| `informee_view_of` reads `threshold` as 0 | `an_informee_tree_round_trips_whole` alone |
| `decode_confirmation_response` ignores its `sender` argument and writes `""` | `a_response_takes_its_sender_from_the_sequenced_message` alone |
| `counted_response_of` drops `approve`, reading `false` | `a_verdict_round_trips_with_its_evidence` alone — **and it must also redden when forced to read `true`**, which is why the fixture carries one entry of each |
| `reject_reason_of` falls back to `ReasonCode::Payload` for an unknown code | `a_reject_reason_outside_the_closed_set_is_rejected` alone |
| `encode_verdict` writes `Some(RejectReason::default())` when `reason` is `None` | `an_approving_verdict_carries_no_reason` alone |

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-proto/src/confirmation.rs crates/altcanton-proto/tests/confirmation_wire.rs
git commit -m "Encode the informee tree, the response and the verdict"
```

---

## Task 10: The measurement wave

**Files:**
- Modify: `HANDOVER.md`
- Modify: `CLAUDE.md` (one line, see step 5)

No code changes. This task produces the evidence the pull request rests on,
because no CI exists.

- [ ] **Step 1: Run the six groups and keep every log**

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant 2>&1 | tee /tmp/g1.log
cargo test -p altcanton-participant -- --test-threads=1 2>&1 | tee /tmp/g2.log
cargo test -p altcanton-store -- --test-threads=3 2>&1 | tee /tmp/g3.log
cargo test -p altcanton-view  -- --test-threads=3 2>&1 | tee /tmp/g4.log
cargo test -p altcanton-ledger 2>&1 | tee /tmp/g5.log
just test-contracts 2>&1 | tee /tmp/g6.log
```

Sum them with the whole-line pattern, never an `awk` field split:

```sh
cat /tmp/g*.log | grep -oE '^test result: ok\. [0-9]+ passed' | grep -oE '[0-9]+' | paste -sd+ - | bc
```

- [ ] **Step 2: Check the sum is not inflated**

```sh
grep 'test result' /tmp/g*.log | grep -v '0 filtered out'
```
Expected: empty. A non-empty line means a test spawned a child test binary whose
own result line joined the log.

Expected counts, computed from the tasks above:

| Group | Baseline | Delta | Expected |
|---|---|---|---|
| workspace | 448 | +18 | **466** |
| participant | 34 | +1 | **35** |
| store | 18 | 0 | 18 |
| view | 23 | 0 | 23 |
| ledger | 6 | 0 | 6 |
| contracts | 8 | 0 | 8 |
| **total** | **537** | **+19** | **556** |

The workspace delta is proto +12, sync +4 and validation +2. Proto's twelve are
one new test in `generated_types.rs`, which goes from one to two, and eleven in
the new `confirmation_wire.rs` — one from Task 7, five from Task 8 and five from
Task 9. Sync's four are `sequencer_core.rs`'s. Validation's two are `reason.rs`'s.

**A number other than 556 is a finding, not a rounding.** Say which group moved
and why before going further.

- [ ] **Step 3: Lint**

```sh
just lint 2>&1 | tee /tmp/lint.log
grep -c '^warning' /tmp/lint.log
```
Expected: exit 0, and the same 7 warning locations `f23ffc9` carried. Also run
the gate `CLAUDE.md` names for the sync crate:

```sh
cargo clippy -p altcanton-sync -- -D warnings
```
Expected: exit 0. Do **not** add `--all-targets`; that builds this crate's tests,
which dev-depend on `altcanton-participant` and pull the seven pre-existing
locations in.

- [ ] **Step 4: Regenerate the sabotage table and run the demo**

```sh
just sabotage
git diff --stat HANDOVER.md
```
No test this branch adds calls `create_args` or `exercise_args`, so no cell
should move. If one does, say which and why; do not edit a cell by hand. The
recipe refuses to start when `crates/altcanton-contract/src/lib.rs` has
uncommitted changes; nothing on this branch touches that file.

```sh
just neo4j-layer3-stop
just demo-layer3-up 2>&1 | tee /tmp/demo.log
pkill -f demo_layer3 && just neo4j-layer3-stop
git checkout -- crates/altcanton-execution/tests/fixtures/
```
The demo rebuilds the six wasm fixtures as its second-to-last step. Restore them
and never commit them. PR A changes no behaviour the demo shows, so its narration
and outcomes must match a run before this branch.

- [ ] **Step 5: Update the two documents**

`CLAUDE.md` — under Architecture Notes, extend the `altcanton-proto` row at line
220. It reads `The protobuf wire and its codec. Decoding is the untrusted path.`
Add that the crate now depends on `altcanton-validation`, because the
confirmation codec maps that crate's types.

`HANDOVER.md` — rewrite "Where things stand" and "What is next" for this branch.
It must carry: the six-group counts at the measured commit, the lint count, the
sabotage result, and the statement that **issue #56 does not close here**.

- [ ] **Step 6: Commit**

```bash
git add HANDOVER.md CLAUDE.md
git commit -m "Hand off the wire, with the counts it was measured at"
```

---

## Corrections after verification

**This plan was checked against the tree at `e401a6d` before any task ran.**
Thirteen defects came out of that pass. Six of them would have stopped a build or
a run. They are fixed above; they are listed here so a reviewer can see what the
prose alone did not catch.

**Three of the thirteen are the ones worth reading.** Each was a sentence that
read as true and was not, and each was settled by opening the thing the sentence
named.

1. **`empty_deliveries_do_not_read_as_a_gap` could not fail** (Task 5). The
   original test sent three empty deliveries to a fresh store and then a real one
   at sequence 3. `check_watermark` exempts a fresh store from its gap check:
   `applied_seq` reads -1 until something is applied, and the gap branch is
   guarded by `applied >= 0`
   (`altcanton-view/src/pipeline.rs:208-243`, `altcanton-view/src/store.rs:76-92`).
   Deleting the arm the test exists to guard would have left it green. The test now
   applies sequence 0 first, which moves the watermark to 0 and arms the check.
   A second create needs a second contract id, so `a_create` gains one.

2. **Moving the four response types breaks `altcanton-sync`'s public API**
   (Task 6). The plan said "nothing in `altcanton-sync`'s mediator tests changes".
   `lib.rs:14` re-exports all four through `pub use mediator::{...}`, and two test
   files import them from `altcanton_sync::mediator`. A plain `use` is private, so
   the claim held only if the import was a `pub use`. It says `pub use` now.

3. **No `cargo test -p altcanton-sync` command runs between Task 1 and Task 5**,
   so Tasks 2, 3 and 4 each named a green run that could not happen.
   `altcanton-sync`'s dev-dependencies name `altcanton-participant`, whose
   library reads the `SubmitRequest` Task 1 changes. **Measured**: a
   `compile_error!` planted in `client.rs` makes
   `cargo test -p altcanton-sync --test sequencer_core` fail with
   `could not compile altcanton-participant (lib)`, after building
   `altcanton-sync` itself. The green gate and the sabotages for all four tasks
   now sit at Task 5's Steps 6 and 7, and a new section above states how far the
   broken tree reaches.

**The other ten.**

4. **Task 3's snippet did not compile.** It bound `let sequenced = with_message(&events, ...)`,
   but `events` is a function in that file (`sequencer_events.rs:30`) and
   `sequenced` is already bound at line 77. It also repeated the `bytes`
   assertion line 81 already makes.
5. **Task 4 missed a second test.** `participant_client_submit_delivered_over_grpc`
   (`sequencing_grpc.rs:84`) calls the helper whose signature Task 4 changes, at
   lines 98 and 104.
6. **`ps`, `sp` and `sp_required` are private** (`codec.rs:54-56`). Task 8 said to
   reuse them from a sibling module, which Rust does not allow. They are
   `pub(crate)` now.
7. **`codec.rs` has no `CodeRef` helper.** Task 8 said to reuse one. The
   conversion is inlined at `codec.rs:129-132` and `codec.rs:159-162`.
8. **Three of Task 2's four sabotage rows named the wrong red set**, and one of
   them reddened nothing at all. Each row now names every test it moves, and the
   row that measured nothing is replaced.
9. **`a_subscriber_addressed_nothing_still_receives_the_sequence` hung rather
   than failed** under its own sabotage. It carries a bounded timeout now, which
   is the rule `sequencer_events.rs:98-100` already states.
10. **Task 10 gave no expected total.** It gives 556, with the per-group deltas.
11. **Task 7's commit omitted `Cargo.lock`.** Adding `altcanton-validation` to
    `altcanton-proto` rewrites that file, and this repository commits it.
12. **Ten type names appear on both sides of the codec** — `ViewEnvelope`,
    `TopView`, `AncestorStep`, `Informee`, `InputContract`, `Subview`,
    `ConfirmationResponse`, `ViewResponse`, `Verdict` and `CountedResponse`. Task
    8 now fixes one convention: the model's name bare, the wire's behind `conf::`.
13. **Three model fields are `usize` against a `uint32` on the wire** —
    `Anchor.core_index`, `View.threshold` and `InformeeView.threshold`. Task 8
    names the casts rather than leaving them to be found by a compiler.

**What the pass confirmed rather than corrected.** The baseline is real: a run of
the workspace group at `e401a6d` reads 448 passed with no inflated result line,
and `cargo clippy --workspace --all-targets` carries exactly seven warning
locations, in `altcanton-ledger`, `altcanton-view` and `altcanton-execution`. No
dependency cycle follows from `altcanton-proto` depending on
`altcanton-validation`: that crate depends only on `altcanton-model`, `serde`,
`sha2` and `thiserror`. Cross-package proto references resolve, because prost
emits `super::transaction::Create` and `pub mod transaction` sits at the crate
root — `participant.proto` already does this. Every type, field and function the
tasks name exists with the shape claimed.

---

## What PR B carries

Named here so nothing falls out of PR A's scope by accident. PR B gets its own
plan.

1. The submitter builds the request: `decompose`, `informee_tree`, one
   `envelope_for` per recipient participant, and one addressed batch.
2. The recipient runs §9's eight checks in the order §9 fixes — check 3 and check
   7 before check 6, and `check_tree` before any `Aggregator::start`. Neither
   ordering is a type or a runtime guard today; the pipeline is what enforces
   them.
3. The reason-code mapping §7.2 owes: an `InclusionError` becomes
   `ReasonCode::ViewHash`, a `SeedError` becomes `ReasonCode::ContractId`. Those
   two codes, plus `payload` and `verdict_evidence`, are the four nothing raises
   yet.
4. The mediator runs inside the synchronizer, subscribing and submitting through
   the in-process `SequencerHandle` under §13's reserved identifier.
5. The participant's two-phase loop: locks, pending state keyed by root hash,
   the verdict audit, the local filter that keeps a failed view's passing
   subviews, and the warning naming every contract `check_consistency_tolerant`
   tolerated.
6. `ApplyOutcome` loses `Skipped`'s "did not witness it" cause and gains a
   partly-applied case.
7. The `Transaction` node gains the root hash. **§11 cites `commit.rs:92`, and
   the confirmation path never runs that line.** The participant's own
   `Transaction` node is written by
   `altcanton-view::pipeline::write_projection`'s step 1, with its own Cypher.
   PR B's plan must say whether `commit.rs` changes too.
8. §13's four synchronizer settings, and the `--host` flag the pilot chose on
   2026-08-30.
9. The demo's verdict narration, and `SubmitCommandsResponse` gaining the root
   hash and the verdict's sequence.
10. §16's privacy test on delivered envelopes. It measures the wire-privacy gap
    issue #56 described. **It does not close that issue — the pilot closed it on
    2026-08-30**, because its ask was to record the difference in `docs/`, not to
    fix it. Whether the fix wants a new issue is the pilot's call.
