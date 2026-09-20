# Solana Ordering, Branch 3.3a: the Queue Wait and Settled Roots — Implementation Plan

**Goal:** a resumed chain reader's backlog waits for room in the apply queue instead of stopping
the node, and within one mediator process one root never draws two different verdicts.
**Architecture:** `run::apply_stream` decides a full queue per delivery. A delivery with a cursor
waits with `send().await`, bounded by a new `queue_wait` argument, and one without keeps
`try_send` and the fatal overrun (issue #161). The mediator remembers each root it has sent a
verdict for. A later tree naming a rejected root orders the same reject again, and one naming an
approved root is dropped (issue #84).
**Spec:** `docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`, "Data flow:
reading", point 7, and the testing bullet "A backlog larger than the apply queue, three times".
Issue #84's close amends the 3d design's §10,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`.
**Execution:** inline — three tasks, and none consumes what another produces. Task 1 is docs only.
Task 2 touches `altcanton-participant`, one doc comment in `altcanton-chain`, and `CHANGELOG.md`'s
`### Changed`. Task 3 touches `altcanton-sync`, the 3d design, and `CHANGELOG.md`'s `### Fixed`.
They run in order anyway, because each ends in a commit.

**Every code block below ran, except the two CHANGELOG lines**, which are prose. A spike on
2026-09-19 built this branch in a worktree of `main` at `ea3289c`, on the local branch
`worktree-spike-3-3a`.

- `cargo check --workspace --all-targets` exits 0 with no `warning` line.
- `cargo xtask lint` exits 0. Its workspace line warns at seven locations, the seven `CLAUDE.md`
  records, and none sits in a file this branch touches.
- The workspace group passes **647**, which is plan 3.2's 644 plus Task 3's three tests. It reports
  49 ignored. Plan 3.2 reported 48, and none of this branch's seven tests is ignored, so the
  difference predates this branch. The spike did not measure `main`'s ignored count.
- The participant group passes **110**, which is plan 3.2's 106 plus Task 2's four. It ran alone
  at one thread, and `docker ps -q` printed nothing after it.
- **Six sabotage rows ran, and each went red or green as predicted.** "Sabotage rows" at the end
  lists them.
- **4096 deliveries applied in 12.44 s** in the second #161 test, including its 3 s hold. The
  design asked the plan to measure this and size the harness's timeout. The test bounds the run at
  600 s, about 48 times the measurement.

---

## Scope of this branch

**The pilot split branch 3.3 in two on 2026-09-19.** This is the first half. Neither issue needs a
validator, and neither touches a file the wiring touches.

**In this branch:**

- The design amendment: the design's decision 10 becomes the pilot's, the split is recorded, and two
  sentences this branch makes false are corrected (Task 1).
- Issue #161: the per-delivery queue rule, its wait bound, and the design's three synthetic tests
  (Task 2).
- Issue #84: the mediator's record of settled roots, and the 3d design's §10 rewritten to match
  (Task 3). Issue #165, opened on 2026-09-19, carries the record's retention rule.

**Plan 3.3b owns:** every flag, `--fetch-timeout-ms` among them; both binaries' wiring;
`initialize` at start-up; the wrong-key WARN; `cargo xtask demo-layer3-up solana` with new
`validator` and `validator-stop` tasks; and the end-to-end resume past `PAGE`. **Until 3.3b, every
caller passes `altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT` as the wait bound.** 3.3b replaces
the participant binary's argument with the flag's value.

---

## Decisions this plan takes

### The pilot's, on 2026-09-19

1. **3.3 splits into 3.3a and 3.3b.** The alternative was one plan and one PR, as the design's last
   paragraph stated.
2. **#84 closes by remembering every root the mediator has sent a verdict for, for its life.** A
   later tree naming a rejected root orders the same reject batch again. A later tree naming an
   approved root is dropped with a WARN. **The pilot decided this three times on 2026-09-19.**
   - First, drop every such tree. That leaves a replay's recipients holding their locks, because
     only a verdict releases a recorded request.
   - Second, re-send every remembered batch. The review round then showed that a re-sent approve
     fails §11's check 3 at every honest confirming recipient of a consuming transaction. The
     replayed request re-validates against a store that already holds its effects, answers
     reject, and the approve does not carry that answer (`apply.rs:299-313`). That raises
     `verdict_evidence` on honest traffic, which the 3d design forbids (`:1168-1173` at `ea3289c`).
   - Third, the rule above. Checks 2 and 3 apply only to an approve, so a re-sent reject cannot
     fail them. A dropped approve-replay leaves its recipients' requests pending, which is the class
     the 3d design already accepts at `:2421` at `ea3289c`. Task 3 moves that line to `:2437`.

   The rejected alternatives were ordering a root's verdicts in sequence, which leaves two
   different verdicts, and an accept resting on §10's ordering argument. The Solana design weakens
   that argument, because the relay holds a batch before the chain orders it.
3. **The record grows without limit, and issue #165 carries the retention rule.** The pilot
   accepted this on 2026-09-19. Any sender can add an entry with a malformed tree naming a fresh
   root. Anyone who can submit a tree can already flood the sequencer, so this adds cost rather
   than a new capability. A window would reopen #84 for a root older than it. The alternative was
   a constant bound.
4. **Decision 10 of the design is the pilot's**: the submitter polls its order's status at
   `--poll-interval-ms`. The design called it a proposal. Task 1 records it, as the first commit on
   this branch.

### The author's, which the pilot has not reviewed

Each names its alternative.

5. **The wait bound is a new last argument of `apply_stream`, `queue_wait: Duration`.** The design
   says "no caller of `apply_stream` changes" and also bounds the wait by `--fetch-timeout-ms`. Both
   cannot hold, because the bound's value has to reach the loop. So all nine callers pass it. The
   alternatives were a constant, which no flag could set, and a bound carried inside each
   `Delivery`, which would put configuration into data. Task 1 corrects the design's sentence.
6. **Every caller passes `DEFAULT_FETCH_TIMEOUT` in this branch.** It is the value the flag will
   default to, and a gRPC stream never reads the bound. The alternative adds the flag here, which
   is 3.3b's scope.
7. **The bound is per send.** `tokio::time::timeout(queue_wait, tx.send(delivery))` wraps each wait.
   A pending send frees as soon as the worker takes one delivery, so a wait that outlasts the bound
   means one apply took that long. The design states exactly this. The alternative bounds the
   whole backlog, which would stop a healthy node that has a large backlog.
8. **The error text is `participant apply worker made no progress within {queue_wait:?}`**, and
   the event is `the apply worker made no progress` at ERROR with a `wait_ms` field. It mirrors the
   overrun's pair, `participant apply queue overrun` and `apply queue overrun`.
9. **One function, `send_verdict`, is the only place a verdict leaves the mediator.** It records
   the root, keeping the batch for a reject and only a marker for an approve, and spawns the
   order. Both verdict paths call it, and so does the re-send. The alternative inserts at each call site, and a path that forgot would order a verdict
   it never remembers. Row S2 shows that each path has its own test.
10. **The record is remembered at hand-off, not when the order finishes.** A replay that arrives
   while the first order is still in flight then re-sends too. The two batches are identical, so
   their order on the chain does not matter. The alternative records on success, and a replay in
   that window would aggregate afresh. **No test tells the two apart**, and none can cheaply. A
   malformed replay checked afresh draws a reject equal to the remembered one, and a well-formed
   replay needs its first order to hang for longer than a fresh aggregation takes to settle.
   Author's accept, for the pilot to confirm.
11. **The settled check runs after the live check and before `check_tree`.** A root is never in
    both maps, because `settle_finished` removes a root from `live` in the same call that records
    it. So the order between the two checks decides nothing. It matters against `check_tree`: a
    malformed replay of a settled root must re-send, not reject afresh.
12. **The #161 tests hold the store by pausing its container with `docker pause`.**
    testcontainers 0.23.3 has no pause method: its `ContainerAsync` offers `start`, `stop` and `id`,
    read in the registry source. So the test calls the `docker` CLI with the container's id. A
    `Paused` guard unpauses on drop, so a failing test still hands testcontainers a container it can
    remove. The design names pausing as its example.

---

## Facts measured for this plan

| Fact | How | When |
|---|---|---|
| A paused Neo4j container makes the next store call wait, not fail | `a_backlog_with_cursors_stops_when_the_worker_makes_no_progress` reaches the no-progress error, not a store error | 2026-09-19 |
| 4096 empty deliveries apply in 12.44 s, including a 3 s hold | the second #161 test's `eprintln!` | 2026-09-19 |
| testcontainers is 0.23.3, and `ContainerAsync` has no `pause` | `Cargo.lock`; `src/core/containers/async_container.rs` in the registry source | 2026-09-19 |
| `Verdict` derives `PartialEq` | `crates/altcanton-validation/src/confirmation.rs:58` | 2026-09-19 |
| Nine `apply_stream` calls exist, one per caller site | `rg -n 'apply_stream\(' crates --glob '*.rs'` prints nine lines; the definition is `apply_stream<` and does not match | `ea3289c` |

---

## Global Constraints

### From the design, verbatim, where this branch touches them

- **The workspace keeps rustc 1.98.1.** `rust-toolchain.toml` does not change.
- **`tonic` 0.14.6 and `prost` 0.14.4 do not move.**
- **Nothing in `example-contracts/` or `adversarial-guests/` changes**, so the six `.wasm`
  fixtures keep their bytes.

### This branch's own

- **No new dependency.** The tests use `std::process::Command` for `docker`.
- **No `.wasm` or `.so` fixture changes.** If `git status` shows one modified, restore it with
  `git checkout -- crates/altcanton-execution/tests/fixtures/` and never commit it.
- **Never reformat an existing line.** `cargo fmt --all --check` is not a gate.
- **Run the suite in its groups, one at a time.** The participant group runs alone at
  `--test-threads=1`. Run `docker ps -q` before it and after it, and expect no output both times.
- **Sum counts with `grep -oE '^test result: ok\. [0-9]+ passed'`**, and check
  `grep 'test result' <log> | grep -v '; 0 filtered out;'` prints nothing for a full-group run.
- **Absolute paths in every command.** The examples below write the repository root as `$R`. Put
  the literal path in its place when running.

---

### Task 1: the design amendment

**Files:**
- Modify: `docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`

**Interfaces:** none. Docs only.

- [ ] **Edit "Data flow: reading", point 7.** Replace:

```text
   (`reader.rs:400`), and every `SequencedMessage` converts into a delivery without one. So the
   gRPC path does not change, and no caller of `apply_stream` changes. The reader has nothing
```

with:

```text
   (`reader.rs:400`), and every `SequencedMessage` converts into a delivery without one. So the
   gRPC path does not change. **Every caller of `apply_stream` passes the bound below**, as a new
   last argument, and plan 3.3a corrects an earlier sentence that said no caller changes. The reader has nothing
```

- [ ] **Date point 7's description of the old rule.** Task 2 changes it, so "Today" becomes false.
      Replace:

```text
   `run::QUEUE = 1024` deliveries (`run.rs:30`). Today it uses `try_send`, and a full queue stops the
```

with:

```text
   `run::QUEUE = 1024` deliveries (`run.rs:30`). At `dd943de` it used `try_send`, and a full queue stopped the
```

The line numbers in point 7 keep `dd943de`, as the amendment's header says.

- [ ] **Edit the decisions' preamble.** Replace:

```text
**Ten decisions were mine — eight taken while writing, the ninth while repairing, and the tenth in
the 2026-09-19 amendment. The pilot has taken none of them.** Each names its alternative. Decision 7 is now settled by a measurement,
and the others remain proposals.
```

with:

```text
**Ten decisions were mine — eight taken while writing, the ninth while repairing, and the tenth in
the 2026-09-19 amendment. The pilot took the tenth on 2026-09-19, and none of the others.** Each
names its alternative. Decision 7 is now settled by a measurement, and the others remain
proposals.
```

- [ ] **Edit decision 10.** Replace:

```text
    **Proposed: share the reader's flag**, because both poll the same chain at the same slot rate,
    and one flag fewer is one mismatch fewer.
```

with:

```text
    **The pilot took it on 2026-09-19: share the reader's flag**, because both poll the same chain
    at the same slot rate, and one flag fewer is one mismatch fewer.
```

- [ ] **Edit the three-branch paragraph at the end of "Open questions and accepted gaps".**
      Replace:

```text
relay and the submitter, and plan 3.2 took the reader and its cursor. Plan 3.3 takes the flags,
both binaries' wiring, the demo, issue #161 and issue #84's verdict swap.
```

with:

```text
relay and the submitter, and plan 3.2 took the reader and its cursor. **The pilot split 3.3 in two
on 2026-09-19.** Plan 3.3a takes issue #161 and issue #84's verdict swap, which need no validator.
The 3d design's §10 records how #84 closes. Plan 3.3b takes the flags, both binaries' wiring,
`initialize`, the wrong-key WARN, the demo and the end-to-end resume.
```

- [ ] **Check each edit landed once.** Each command must print `1`:

```sh
rg -c 'Every caller of `apply_stream` passes the bound below' $R/docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md
rg -c 'The pilot took the tenth on 2026-09-19' $R/docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md
rg -c 'The pilot took it on 2026-09-19: share the reader' $R/docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md
rg -c 'The pilot split 3.3 in two' $R/docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md
rg -c 'At `dd943de` it used `try_send`' $R/docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md
```

- [ ] **Commit.**

```sh
git -C $R add docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md
git -C $R commit -m "Record decision 10 as the pilot's, and the split of branch 3.3" -m "The pilot took decision 10 on 2026-09-19: the submitter polls its order's
status at --poll-interval-ms. The pilot also split 3.3 into 3.3a (#161,
#84) and 3.3b (flags, wiring, demo, end-to-end resume).

The design said no caller of apply_stream changes, and it also bounds
#161's wait by --fetch-timeout-ms. The bound has to reach the loop, so
every caller now passes it.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 2: the queue wait (issue #161)

**Files:**
- Modify: `crates/altcanton-participant/src/run.rs` — module doc, `apply_stream`'s doc and
  signature, the response comment, and the drain arm.
- Modify: `crates/altcanton-chain/src/lib.rs` — `Delivery`'s doc comment.
- Modify: every `run::apply_stream(` call — `crates/altcanton-participant/src/main.rs:96`,
  `examples/demo_layer3.rs:674` and `:684`, `tests/submission_events.rs:114`,
  `tests/apply_verdict_events.rs:112`, `tests/apply_events.rs:107`, and `tests/apply_loop.rs:123`,
  `:278` and `:834`.
- Test: `crates/altcanton-participant/tests/apply_loop.rs`, four tests appended.
- Modify: `CHANGELOG.md`.

**Interfaces:**
- Consumes: `altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT: Duration` (30 s), which exists.
- Produces: `run::apply_stream(stream, store, id, parties, mediator, components, orderer, outcomes,
  queue_wait: std::time::Duration)`. 3.3b passes its `--fetch-timeout-ms` value here.

The design has each of its three tests hold the worker on delivery 0, so every outcome is
deterministic. The store hangs while its container is paused. The fourth test, which fails the
worker during a wait, uses the same hold, so a send is certainly pending when the worker fails. The test code cannot compile before the new argument
exists, so each test is watched failing by sabotage instead, as branches two to 3.2 did (the
design's "Every test is watched failing").

- [ ] **Change `Delivery`'s doc comment** in `crates/altcanton-chain/src/lib.rs`. The text below
      ends mid-line: on `main`, line 21 continues with `` `SequencedMessage` ``. Replace it as a
      substring, not as whole lines, so that last word stays. Replace:

```rust
/// **`cursor` is the signature of the transaction that ordered the message**, and a participant
/// stores it beside its watermark, so a restart resumes reading after it. Off the chain there is
/// none, and every `SequencedMessage` converts into a delivery without one.
```

with:

```rust
/// **`cursor` is the signature of the transaction that ordered the message**, and a participant
/// stores it beside its watermark, so a restart resumes reading after it. **A cursor also means
/// this delivery may wait**: `apply_stream` waits for room in its queue for a delivery that carries
/// one, and stops the node on a full queue for one that does not (issue #161). Off the chain there
/// is none, and every `SequencedMessage` converts into a delivery without one.
```

- [ ] **Change `run.rs`'s module doc.** Replace the first four lines:

```rust
//! Subscribe -> decode -> apply loop. The gRPC stream is drained promptly into a
//! bounded channel; a single serial task applies each transaction in sequence
//! order so the participant is never dropped by the sequencer mid-stream (3a's
//! slow-subscriber isolation). Local-queue overrun surfaces as an error.
```

with:

```rust
//! Subscribe -> decode -> apply loop. The gRPC stream is drained promptly into a
//! bounded channel; a single serial task applies each transaction in sequence
//! order so the participant is never dropped by the sequencer mid-stream (3a's
//! slow-subscriber isolation). **A full queue is decided per delivery.** One with
//! no cursor, from the synchronizer's live stream, stops the node with an overrun.
//! One with a cursor, from the chain reader, waits for room, and stops the node
//! only when the worker makes no progress within the wait bound (issue #161).
```

- [ ] **Document and add the argument.** After the doc line
      `/// item stops the loop with that error, whichever source raised it.` insert:

```rust
///
/// **`queue_wait` bounds how long a delivery with a cursor waits for room in the
/// apply queue** (issue #161). A resumed chain reader pages its backlog faster
/// than the worker applies it, so such a delivery waits rather than overrunning.
/// A pending send frees as soon as one apply finishes, so a wait that outlasts
/// the bound means one apply took that long, and the node stops. A delivery with
/// no cursor never waits and never reads this bound.
```

Then replace:

```rust
    outcomes: tokio::sync::broadcast::Sender<(Hash, u64, ApplyOutcome)>,
) -> Result<(), BoxError>
```

with:

```rust
    outcomes: tokio::sync::broadcast::Sender<(Hash, u64, ApplyOutcome)>,
    queue_wait: std::time::Duration,
) -> Result<(), BoxError>
```

- [ ] **Correct the response comment** inside the worker. Replace:

```rust
                        // the node's only applier: awaited inline, one response holds
                        // every later sequence, and the drain loop's queue overruns.
                        // The Solana ordering design, decision 9.
```

with:

```rust
                        // the node's only applier: awaited inline, one response holds
                        // every later sequence. The drain loop's queue then overruns
                        // for a delivery with no cursor, and a delivery with one
                        // stops the node once the wait bound passes with no
                        // progress. The Solana ordering design, decision 9.
```

- [ ] **Replace the drain arm.** Replace:

```rust
                Some(msg) => match tx.try_send(msg.into()) {
                    Ok(()) => {}
                    // Durable catch-up is deferred, so a full queue is an error
                    // rather than silent loss. `parent: &node` attaches the event to
                    // the span explicitly: only the worker's future was instrumented,
                    // and this drain loop is not inside it.
                    Err(TrySendError::Full(_)) => {
                        tracing::error!(parent: &node, node = %node_id, "apply queue overrun");
                        return Err("participant apply queue overrun".into());
                    }
                    // The worker is gone; await it below for the real cause.
                    Err(TrySendError::Closed(_)) => break,
                },
```

with:

```rust
                Some(msg) => {
                    let delivery: Delivery = msg.into();
                    // **A cursor means this delivery can wait** (issue #161). The
                    // chain reader resumes from finalized history, and nothing
                    // upstream of it drops a slow consumer, so the wait reaches its
                    // RPC paging, which is where it belongs.
                    if delivery.cursor.is_some() {
                        match tokio::time::timeout(queue_wait, tx.send(delivery)).await {
                            Ok(Ok(())) => {}
                            // The worker is gone; await it below for the real cause.
                            Ok(Err(_)) => break,
                            Err(_) => {
                                tracing::error!(parent: &node, node = %node_id,
                                    wait_ms = queue_wait.as_millis() as u64,
                                    "the apply worker made no progress");
                                return Err(format!(
                                    "participant apply worker made no progress within {queue_wait:?}").into());
                            }
                        }
                        continue;
                    }
                    match tx.try_send(delivery) {
                        Ok(()) => {}
                        // The synchronizer's live stream must drain promptly,
                        // because §7 drops a subscriber whose channel is full, so a
                        // full queue is an error rather than silent loss. `parent:
                        // &node` attaches the event to the span explicitly: only the
                        // worker's future was instrumented, and this drain loop is
                        // not inside it.
                        Err(TrySendError::Full(_)) => {
                            tracing::error!(parent: &node, node = %node_id, "apply queue overrun");
                            return Err("participant apply queue overrun".into());
                        }
                        // The worker is gone; await it below for the real cause.
                        Err(TrySendError::Closed(_)) => break,
                    }
                }
```

**A worker that fails while the loop waits still stops the node.** The failed worker drops the
queue's receiver, so the pending `send` returns `Err`, the arm breaks, and `worker.await` below
reports the worker's own error. That is the design's rule, and the `Ok(Err(_))` arm is it.

- [ ] **Pass the bound at all nine calls.** Each call's last argument is its `outcomes` sender.
      Add one line after it, at the same indentation, in each of the nine calls listed under
      Files:

```rust
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
```

Two calls in `apply_loop.rs` put several arguments on one line. In the call at `:278`, line 280
ends `"mediator".to_string(), components.clone(), responder, outcomes,`. In the call at `:834`,
line 836 ends
`vec![("counter".to_string(), COUNTER_WASM.into())], responder, outcomes,`. Give the new argument
its own line after each, at that line's indentation. In `demo_layer3.rs` the two senders are
`alice_outcomes,` and `bob_outcomes,`. Then check that every call has it:

```sh
rg -c 'altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT' $R/crates/altcanton-participant --glob '*.rs'
```

Expected: `main.rs` 1, `demo_layer3.rs` 2, `submission_events.rs` 1, `apply_verdict_events.rs` 1,
`apply_events.rs` 1, `apply_loop.rs` 3. Nine in all.

- [ ] **Compile everything.**

```sh
cargo check --manifest-path $R/Cargo.toml --workspace --all-targets
```

Expected: exit 0 and no `warning` line.

- [ ] **Append the four tests** to the end of `crates/altcanton-participant/tests/apply_loop.rs`.
      The file already imports `Delivery`, `SequencedMessage`, `PartyId`, `ContainerAsync`,
      `Neo4jImage`, `client` and `run`.

```rust

/// A backlog four times the apply queue, as a resumed chain reader pages it (issue #161).
/// Every delivery holds nothing addressed here, so each one costs the worker only a
/// watermark write. `cursor` says whether each carries the signature that ordered it.
fn backlog(cursor: bool) -> Vec<Result<Delivery, tonic::Status>> {
    (0..4 * run::QUEUE as u64).map(|sequence| Ok(Delivery {
        message: SequencedMessage { sequence, sender: "p2".into(), envelopes: vec![] },
        cursor: cursor.then(|| format!("sig-{sequence}")),
    })).collect()
}

/// A paused Neo4j container, unpaused on drop. **Pausing makes the store hang rather
/// than refuse**: the container's processes freeze, its kernel keeps the connection
/// open, and a query waits. A store that refused would fail the worker, which is the
/// worker-failure path, not the wait. Unpaused on drop so a failing test still hands
/// testcontainers a container it can remove.
struct Paused(String);

impl Paused {
    fn new(container: &ContainerAsync<Neo4jImage>) -> Paused {
        let status = std::process::Command::new("docker").args(["pause", container.id()])
            .stdout(std::process::Stdio::null()).status().unwrap();
        assert!(status.success(), "docker pause failed");
        Paused(container.id().to_string())
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker").args(["unpause", &self.0])
            .stdout(std::process::Stdio::null()).status();
    }
}

/// Drive `apply_stream` over a backlog with `queue_wait` as its bound, and return
/// what it returned and how long it took. `within` bounds the whole run.
async fn apply_backlog(store: ParticipantStore, items: Vec<Result<Delivery, tonic::Status>>,
    queue_wait: std::time::Duration, within: std::time::Duration)
    -> (Result<(), Box<dyn std::error::Error + Send + Sync>>, std::time::Duration)
{
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let responder = client::connect(start_sequencer().await).await.unwrap();
    let started = std::time::Instant::now();
    let returned = tokio::time::timeout(within, run::apply_stream(
        tokio_stream::iter(items), store, "p1".to_string(), vec![PartyId("alice".into())],
        "mediator".to_string(), vec![("counter".to_string(), COUNTER_WASM.into())], responder, outcomes,
        queue_wait,
    )).await.expect("the loop must return within the test's bound");
    (returned, started.elapsed())
}

/// **The control: a delivery with no cursor still overruns** (issue #161). The
/// synchronizer's live stream must drain promptly, so a full queue stops the node.
/// The worker hangs on delivery 0, so the queue fills whatever the machine's speed.
/// This is also the first test of the gRPC overrun, which nothing reached before.
#[tokio::test(flavor = "multi_thread")]
async fn a_backlog_without_cursors_overruns_the_queue() {
    let (container, store) = start_store().await;
    let _paused = Paused::new(&container);
    let (returned, _) = apply_backlog(store, backlog(false), std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(30)).await;
    assert_eq!(returned.unwrap_err().to_string(), "participant apply queue overrun");
}

/// **A delivery with a cursor waits for room, and every one applies** (issue #161).
/// The store hangs until the queue has certainly filled, then resumes. The queue
/// would have overrun at delivery 1025, so a watermark at the last sequence says
/// every delivery past it waited rather than stopping the node.
#[tokio::test(flavor = "multi_thread")]
async fn a_backlog_with_cursors_waits_for_the_queue_and_applies_every_sequence() {
    let (container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let paused = Paused::new(&container);
    let release = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        drop(paused);
    });
    let (returned, took) = apply_backlog(store, backlog(true), std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(600)).await;
    release.await.unwrap();
    returned.unwrap();
    eprintln!("4096 deliveries applied in {took:?}");
    let last = 4 * run::QUEUE as i64 - 1;
    assert_eq!(reader.applied_seq().await.unwrap(), last);
    assert_eq!(reader.last_signature().await.unwrap(), Some(format!("sig-{last}")));
}

/// **The wait is bounded** (issue #161). A worker that hangs without failing would
/// otherwise stall a node fed by the chain, and nothing would report it. The store
/// never resumes, so the first delivery that finds the queue full waits out the
/// bound, and the node stops.
#[tokio::test(flavor = "multi_thread")]
async fn a_backlog_with_cursors_stops_when_the_worker_makes_no_progress() {
    let (container, store) = start_store().await;
    let _paused = Paused::new(&container);
    let wait = std::time::Duration::from_secs(2);
    let (returned, took) = apply_backlog(store, backlog(true), wait, std::time::Duration::from_secs(30)).await;
    assert_eq!(returned.unwrap_err().to_string(),
        format!("participant apply worker made no progress within {wait:?}"));
    assert!(took >= wait, "the node stopped after {took:?}, before the bound of {wait:?}");
}

/// **A worker that fails while a delivery waits still stops the node with its own
/// error** (issue #161). Sequence 1 is missing, so the worker stops on the gap at
/// sequence 2. The failed worker drops the queue's receiver, the pending send
/// fails, and the loop reports the worker's error rather than a clean end.
///
/// **The hold is what makes the send pending.** The store hangs on delivery 0
/// until the queue has certainly filled, so a send is waiting when the worker
/// fails. Without it the worker could fail while the loop is back at its
/// `select!`, and the worker's own arm would report the error instead.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_fails_while_a_cursor_delivery_waits_stops_the_node_with_its_error() {
    let (container, store) = start_store().await;
    let mut items = backlog(true);
    let _missing = items.remove(1);
    let paused = Paused::new(&container);
    let release = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        drop(paused);
    });
    let (returned, _) = apply_backlog(store, items, std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(30)).await;
    release.await.unwrap();
    let err = returned.expect_err("a failed worker must stop the node");
    assert!(err.to_string().contains("sequence gap"), "unexpected error: {err}");
}
```

- [ ] **Run the four, watch them pass.** Docker must be running, and `docker ps -q` must print
      nothing first.

```sh
cargo test --manifest-path $R/Cargo.toml -p altcanton-participant --test apply_loop -- --test-threads=1 backlog cursor_delivery_waits --nocapture
```

Expected: `test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 12 filtered out`, and a line
`4096 deliveries applied in` with a duration. The spike read 12.44 s for that line, and 48.53 s for
the whole run of four in the first reading, and 49.60 s once the fourth test gained its hold.
**If the paused store fails a query instead of hanging, stop and report.** The first test would then
end in a store error, not the overrun. That would break the design's premise for the hold.

- [ ] **Sabotage rows S3, S4 and S6.** Run each, record what went red, and restore the line before the
      next row. `git -C $R diff --stat crates/altcanton-participant/src/run.rs` must show only
      Task 2's edit afterwards.
  - **S3 — the design's row: a delivery with a cursor keeps `try_send`.** Change
    `if delivery.cursor.is_some() {` to `if delivery.cursor.is_some() && false {`. Expected red:
    `a_backlog_with_cursors_waits_for_the_queue_and_applies_every_sequence` with the overrun, and
    `a_backlog_with_cursors_stops_when_the_worker_makes_no_progress` with `left:
    "participant apply queue overrun"`, and the worker-failure test, because the queue overruns
    before the worker reaches the gap. Expected green: the control.
  - **S4 — a claim to settle: the third test pins the bound itself.** Change
    `tokio::time::timeout(queue_wait, tx.send(delivery))` to
    `tokio::time::timeout(std::time::Duration::from_secs(3600), tx.send(delivery))`. Expected red:
    only `a_backlog_with_cursors_stops_when_the_worker_makes_no_progress`, which panics with `the
    loop must return within the test's bound: Elapsed(())` after 30 s. Expected green: the other
    three.
  - **S6 — a worker failure during a wait reads as a clean end.** Change
    `                            Ok(Err(_)) => break,` to
    `                            Ok(Err(_)) => return Ok(()),`. Expected red: only
    `a_worker_that_fails_while_a_cursor_delivery_waits_stops_the_node_with_its_error`.

- [ ] **Run the whole participant group, alone.**

```sh
docker ps -q
cargo test --manifest-path $R/Cargo.toml -p altcanton-participant -- --test-threads=1 > <log> 2>&1; printf 'exit=%s\n' $?
docker ps -q
```

Expected: exit 0, both `docker ps -q` print nothing, and the summed count is the pre-branch count
plus four. The spike read 110.

- [ ] **Add the CHANGELOG line** under `## [Unreleased]`, `### Changed`, as the first bullet:

```markdown
- A delivery that carries a chain cursor now waits for room in the participant's apply queue (`altcanton-participant`, issue #161). A resumed chain reader pages its backlog faster than the worker applies it. Before this, a backlog over 1024 deliveries stopped the node with "apply queue overrun". A delivery with no cursor, from the synchronizer's live stream, keeps the fatal overrun. `apply_stream`'s new `queue_wait` argument bounds the wait. A worker that makes no progress within it stops the node with "participant apply worker made no progress". Every caller passes 30 s until the binaries gain `--fetch-timeout-ms`.
```

- [ ] **Commit.**

```sh
git -C $R add crates/altcanton-participant/src/run.rs crates/altcanton-chain/src/lib.rs \
  crates/altcanton-participant/src/main.rs crates/altcanton-participant/examples/demo_layer3.rs \
  crates/altcanton-participant/tests/submission_events.rs \
  crates/altcanton-participant/tests/apply_verdict_events.rs \
  crates/altcanton-participant/tests/apply_events.rs crates/altcanton-participant/tests/apply_loop.rs \
  CHANGELOG.md
git -C $R commit -m "Let a delivery with a cursor wait for apply-queue room" -m "A resumed chain reader pages its backlog faster than the worker applies
it, and a full queue stopped the node. A delivery with a cursor now waits
with send().await, bounded by apply_stream's new queue_wait argument. A
delivery with no cursor keeps try_send and the fatal overrun. Three tests
hold the worker on delivery 0 by pausing the store's container, and a
fourth fails the worker during a wait.

Closes #161.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 3: settled roots (issue #84)

**Files:**
- Modify: `crates/altcanton-sync/src/mediator.rs` — `run`, `handle_payload` and its doc,
  `submit_addressed_verdict`, `submit_verdict`, `settle_finished`, and a new `Settled` type,
  `Remembered` enum and `send_verdict` function.
- Test: `crates/altcanton-sync/tests/mediator_service.rs`, three tests and two helpers.
- Modify: `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, §10's
  four paragraphs on #84.
- Modify: `CHANGELOG.md`.

**Interfaces:**
- Consumes: nothing from Task 2.
- Produces: nothing public. `Settled`, `Remembered` and `send_verdict` are private to
  `mediator.rs`.

- [ ] **Add the record to `run`.** After `let mut in_flight: InFlight = JoinSet::new();` in `run`
      (the line after the comment ending `The Solana ordering design, decision 9.`), insert:

```rust
    // **Every root this mediator has sent a verdict for** (issue #84). A later tree
    // naming a rejected root orders the same reject again, and one naming an
    // approved root is dropped. So within this process one root never draws two
    // different verdicts. Nothing prunes the record, a restart forgets it, and any
    // sender can add a root with a malformed tree: issue #165 carries all three.
    let mut settled: Settled = BTreeMap::new();
```

**The anchor is the comment line, not the `let` alone.** The unit test at the foot of the file has
its own `let mut in_flight: InFlight = JoinSet::new();`.

- [ ] **Pass it at both calls in `run`.** Replace:

```rust
                            handle_payload(&orderer, &cfg, &mut live, &mut in_flight, &msg,
                                &env.payload);
```

with:

```rust
                            handle_payload(&orderer, &cfg, &mut live, &mut in_flight,
                                &mut settled, &msg, &env.payload);
```

and replace `settle_finished(&orderer, &cfg, &mut live, &mut in_flight);` with
`settle_finished(&orderer, &cfg, &mut live, &mut in_flight, &mut settled);`.

- [ ] **Add the type, the enum and the one sending function** after
      `type InFlight = JoinSet<Result<(), VerdictNotOrdered>>;`:

```rust

/// Each root the mediator has sent a verdict for.
type Settled = BTreeMap<Hash, Remembered>;

/// What the mediator keeps of one root's verdict.
enum Remembered {
    /// The batch a reject went out in, ordered again for a later tree.
    Rejected(Vec<Envelope>),
    /// An approve, whose batch is not kept: a later tree naming the root is dropped.
    Approved,
}

/// Hand one verdict batch to the orderer, and remember it under its root. The one
/// place a verdict leaves the mediator, so no path can order a verdict it does not
/// remember.
fn send_verdict<O>(orderer: &O, cfg: &MediatorConfig, in_flight: &mut InFlight,
    settled: &mut Settled, root_hash: Hash, approve: bool, envelopes: Vec<Envelope>)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    settled.insert(root_hash,
        if approve { Remembered::Approved } else { Remembered::Rejected(envelopes.clone()) });
    in_flight.spawn(order(orderer.clone(), cfg.mediator.clone(), root_hash, envelopes));
}
```

- [ ] **Correct `handle_payload`'s doc**, which names the tree's judges. Replace:

```rust
/// on the order. `check_tree` and the live check below are what actually judge a
/// tree.
```

with:

```rust
/// on the order. `check_tree`, the live check and the settled check below are
/// what actually judge a tree.
```

- [ ] **Change `handle_payload`.** Replace its signature's last two lines:

```rust
    live: &mut BTreeMap<Hash, Aggregator>, in_flight: &mut InFlight, msg: &SequencedMessage,
    payload: &[u8])
```

with:

```rust
    live: &mut BTreeMap<Hash, Aggregator>, in_flight: &mut InFlight, settled: &mut Settled,
    msg: &SequencedMessage, payload: &[u8])
```

Then replace the end of the live-check comment and the live check:

```rust
        // transaction, whether it is well formed or not. Issue #84 carries what
        // this still leaves open: a malformed tree arriving *before* the valid
        // one broadcasts a reject, and the valid one then settles the same root
        // again.
        if live.contains_key(&tree.root_hash) {
            tracing::warn!(node = %cfg.mediator, sender = %msg.sender, seq = msg.sequence,
                root_hash = %tree.root_hash, "tree repeats a root already aggregating");
            return;
        }
```

with:

```rust
        // transaction, whether it is well formed or not.
        if live.contains_key(&tree.root_hash) {
            tracing::warn!(node = %cfg.mediator, sender = %msg.sender, seq = msg.sequence,
                root_hash = %tree.root_hash, "tree repeats a root already aggregating");
            return;
        }
        // **A settled root draws no second verdict** (issue #84). A malformed tree
        // arriving before the valid one draws a reject, and the valid one would
        // otherwise aggregate and settle the same root a second time.
        //
        // **A reject is ordered again.** The later tree's view envelopes still
        // reach their recipients, which record a request and lock its inputs, and
        // only a verdict releases them. The same reject settles them with the
        // root's one outcome, and a recipient already settled ignores it.
        //
        // **An approve is not.** A replayed request re-validates against a store
        // that already holds its effects, so a recipient answers reject. §11's
        // check 3 would then read the old approve as a verdict without that answer,
        // which is `verdict_evidence` on honest traffic. The replay's request stays
        // pending instead. That is §20's accept for a tree that never reaches the
        // mediator.
        match settled.get(&tree.root_hash) {
            Some(Remembered::Rejected(envelopes)) => {
                tracing::warn!(node = %cfg.mediator, sender = %msg.sender, seq = msg.sequence,
                    root_hash = %tree.root_hash, "tree repeats a rejected root; ordering its reject again");
                let envelopes = envelopes.clone();
                send_verdict(orderer, cfg, in_flight, settled, tree.root_hash, false, envelopes);
                return;
            }
            Some(Remembered::Approved) => {
                tracing::warn!(node = %cfg.mediator, sender = %msg.sender, seq = msg.sequence,
                    root_hash = %tree.root_hash, "tree repeats an approved root; dropping it");
                return;
            }
            None => {}
        }
```

Then replace `submit_verdict(orderer, cfg, in_flight, &Verdict { root_hash: tree.root_hash,` with
`submit_verdict(orderer, cfg, in_flight, settled, &Verdict { root_hash: tree.root_hash,`.

- [ ] **Change `submit_addressed_verdict`.** Replace its signature's second line
      `    verdict: &Verdict, recipients: &BTreeMap<String, BTreeSet<Hash>>)` with
      `    settled: &mut Settled, verdict: &Verdict, recipients: &BTreeMap<String, BTreeSet<Hash>>)`.
      Replace its last line
      `    in_flight.spawn(order(orderer.clone(), cfg.mediator.clone(), verdict.root_hash, envelopes));`
      with
      `    send_verdict(orderer, cfg, in_flight, settled, verdict.root_hash, verdict.approve, envelopes);`.

- [ ] **Change `submit_verdict`.** Replace its signature's second line `    verdict: &Verdict)`
      with `    settled: &mut Settled, verdict: &Verdict)`. Replace:

```rust
    in_flight.spawn(order(orderer.clone(), cfg.mediator.clone(), verdict.root_hash,
        vec![Envelope::broadcast(encode_verdict_bytes(verdict))]));
```

with:

```rust
    send_verdict(orderer, cfg, in_flight, settled, verdict.root_hash, verdict.approve,
        vec![Envelope::broadcast(encode_verdict_bytes(verdict))]);
```

- [ ] **Change `settle_finished`.** Its local `settled` would shadow the new parameter, so it
      becomes `finished`. Replace:

```rust
    live: &mut BTreeMap<Hash, Aggregator>, in_flight: &mut InFlight)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    let settled: Vec<Hash> =
        live.iter().filter(|(_, a)| a.verdict().is_some()).map(|(h, _)| *h).collect();
    for root_hash in settled {
        let agg = live.remove(&root_hash).expect("just listed from this map");
        let verdict = agg.verdict().expect("only settled aggregations are listed").clone();
        submit_addressed_verdict(orderer, cfg, in_flight, &verdict, agg.recipients());
    }
```

with:

```rust
    live: &mut BTreeMap<Hash, Aggregator>, in_flight: &mut InFlight, settled: &mut Settled)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    let finished: Vec<Hash> =
        live.iter().filter(|(_, a)| a.verdict().is_some()).map(|(h, _)| *h).collect();
    for root_hash in finished {
        let agg = live.remove(&root_hash).expect("just listed from this map");
        let verdict = agg.verdict().expect("only settled aggregations are listed").clone();
        submit_addressed_verdict(orderer, cfg, in_flight, settled, &verdict, agg.recipients());
    }
```

- [ ] **Check that nothing else spawns an order.** `send_verdict` must hold the one call:

```sh
rg -n 'in_flight.spawn\(order' $R/crates/altcanton-sync/src/mediator.rs
```

Expected: one line, inside `send_verdict`.

- [ ] **Add the three tests and two helpers** to `crates/altcanton-sync/tests/mediator_service.rs`,
      directly before the doc comment that opens `/// **The mediator acts on an envelope addressed
      to it, and ignores a` (the test `a_broadcast_envelope_is_ignored_and_an_addressed_one_is_not`).
      The file already imports everything they use, `ViewRejection` and `malformed_tree` among them.

```rust
/// **A malformed tree that arrives first settles the root, and a valid tree after
/// it draws the same verdict again** (issue #84). The forged tree is the one
/// `a_malformed_tree_naming_a_live_root_does_not_settle_it` sends, here arriving
/// before alice's instead of after.
///
/// **The response is what makes this a test.** Without the settled check alice's
/// tree aggregates, the response settles it, and the second verdict approves. The
/// last read says no third verdict follows, so the reject is the root's only
/// outcome.
#[tokio::test]
async fn a_valid_tree_after_a_malformed_one_for_its_root_draws_the_same_verdict() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    let mut forged = informee_tree(&[one_party_view()], &[p("alice")]);
    forged.views.clear();
    forged.root_view_hashes.clear();
    forged.root_hash = tree.root_hash;
    handle.submit("mallory".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&forged))]).await.unwrap();
    let first = read_verdict(&mut alice).await;
    assert!(!first.approve, "{first:?}");
    assert_eq!(first.reason.as_ref().unwrap().code, ReasonCode::MalformedTree);

    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    let response = ConfirmationResponse {
        sender: "p1".into(),
        root_hash: tree.root_hash,
        views: vec![ViewResponse {
            view_hash: tree.views[0].view_hash,
            parties: vec![p("alice")],
            approve: true,
            reason: None,
        }],
    };
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_confirmation_response_bytes(&response))]).await.unwrap();

    let second = read_verdict(&mut alice).await;
    assert_eq!(second, first, "the root drew a second, different verdict");
    let third = tokio::time::timeout(Duration::from_millis(300), read_verdict(&mut alice)).await;
    assert!(third.is_err(), "the root drew a third verdict: {third:?}");
}

/// The next batch the mediator sends, whole, as this subscriber receives it.
async fn next_from_mediator(rx: &mut mpsc::Receiver<SequencedMessage>) -> SequencedMessage {
    let read = async {
        while let Some(msg) = rx.recv().await {
            if msg.sender == "mediator" { return msg; }
        }
        panic!("the sequencer closed before the mediator sent anything");
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.expect("a batch within 5s")
}

/// One response for `tree`'s single view, from p1 answering for alice. `reject`
/// makes it a rejection under `Conflict`, a code only a participant sends.
fn answer(tree: &altcanton_validation::informee::InformeeTree, reject: bool) -> Vec<Envelope> {
    let response = ConfirmationResponse {
        sender: "p1".into(),
        root_hash: tree.root_hash,
        views: vec![ViewResponse {
            view_hash: tree.views[0].view_hash,
            parties: vec![p("alice")],
            approve: !reject,
            reason: reject.then(|| ViewRejection::new(ReasonCode::Conflict, "an input is locked")),
        }],
    };
    vec![Envelope::to(vec!["mediator".into()], encode_confirmation_response_bytes(&response))]
}

/// **A tree replayed after an aggregation rejected its root orders the same batch
/// again** (issue #84). Its view envelopes reach their recipients again, and each
/// one records a request and locks its inputs until a verdict arrives. The first
/// batch, ordered again, settles them with the root's one outcome.
///
/// **The whole batch is compared, not the verdict alone.** A settled root's batch
/// carries the addressed verdict and the settlement notice, so a mediator that
/// re-sent a verdict it rebuilt, or dropped the notice, fails here. The sequences
/// differ, which says the second batch was ordered again rather than read twice.
/// This reject leaves through `submit_addressed_verdict`, which
/// `a_valid_tree_after_a_malformed_one_for_its_root_draws_the_same_verdict` never
/// reaches.
#[tokio::test]
async fn a_tree_replayed_after_its_root_was_rejected_orders_the_same_batch_again() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    let tree_batch = vec![Envelope::to(vec!["mediator".into()], encode_informee_tree_bytes(&tree))];
    handle.submit("p1".into(), tree_batch.clone()).await.unwrap();
    handle.submit("p1".into(), answer(&tree, true)).await.unwrap();
    let first = next_from_mediator(&mut alice).await;
    assert_eq!(first.envelopes.len(), 2, "an addressed verdict and its notice: {first:?}");
    let verdict = decode_verdict_bytes(&first.envelopes[0].payload).unwrap();
    assert_eq!(verdict.reason.as_ref().map(|r| r.code), Some(ReasonCode::Conflict), "{verdict:?}");

    handle.submit("p1".into(), tree_batch).await.unwrap();
    let again = next_from_mediator(&mut alice).await;
    assert_eq!(again.envelopes, first.envelopes);
    assert!(again.sequence > first.sequence, "{} after {}", again.sequence, first.sequence);
}

/// **A tree replayed after its root was approved draws nothing** (issue #84). A
/// replayed request re-validates against a store that already holds its effects,
/// so a recipient answers reject. §11's check 3 would then read a re-sent approve
/// as a verdict without that answer. So the mediator drops the tree.
///
/// **The silence is measured against a control.** The replay is answered again,
/// and an unrelated malformed tree follows it, whose reject must be the mediator's
/// next batch. A mediator that re-sent the approve, or aggregated the replay afresh
/// and settled it on that answer, sends a batch first. One that stopped sends none.
#[tokio::test]
async fn a_tree_replayed_after_its_root_was_approved_draws_nothing() {
    let handle = SequencerHandle::spawn(1024);
    let mut alice = handle.subscribe("p1".into()).await;
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    let tree_batch = vec![Envelope::to(vec!["mediator".into()], encode_informee_tree_bytes(&tree))];
    handle.submit("p1".into(), tree_batch.clone()).await.unwrap();
    handle.submit("p1".into(), answer(&tree, false)).await.unwrap();
    let first = next_from_mediator(&mut alice).await;
    assert!(decode_verdict_bytes(&first.envelopes[0].payload).unwrap().approve, "{first:?}");

    handle.submit("p1".into(), tree_batch).await.unwrap();
    handle.submit("p1".into(), answer(&tree, false)).await.unwrap();
    let control = malformed_tree(9);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&control))]).await.unwrap();
    let next = next_from_mediator(&mut alice).await;
    let verdict = decode_verdict_bytes(&next.envelopes[0].payload).unwrap();
    assert_eq!(verdict.root_hash, control.root_hash, "the replay drew a batch: {verdict:?}");
}
```

- [ ] **Run them, watch them pass.**

```sh
cargo test --manifest-path $R/Cargo.toml -p altcanton-sync --test mediator_service
```

Expected: `test result: ok. 27 passed; 0 failed`. The spike read 0.31 s.

- [ ] **Sabotage rows S1, S2 and S5.** Run each, record what went red, and restore the line before
      the next row. `git -C $R diff --stat crates/altcanton-sync/src/mediator.rs` must show only
      Task 3's edit afterwards.
  - **S1 — the settled check is gone.** Change `        match settled.get(&tree.root_hash) {` to
    `        match settled.get(&tree.root_hash).filter(|_| false) {`. Expected red: all three new
    tests. The first fails its `assert_eq!(second, first, …)` with an approving `left:`, which is
    #84's contradiction. The other 24 stay green.
  - **S2 — a claim to settle: each verdict path has its own test.** In `submit_addressed_verdict`,
    change
    `    send_verdict(orderer, cfg, in_flight, settled, verdict.root_hash, verdict.approve, envelopes);`
    to
    `    let _ = &settled; in_flight.spawn(order(orderer.clone(), cfg.mediator.clone(), verdict.root_hash, envelopes));`.
    Expected red: both replay tests, because both roots settle through an aggregation. Expected
    green: `a_valid_tree_after_a_malformed_one_for_its_root_draws_the_same_verdict`, whose reject
    leaves through `submit_verdict`.
  - **S5 — an approve is re-sent like a reject.** In `send_verdict`, change
    `if approve { Remembered::Approved }` to `if approve && false { Remembered::Approved }`.
    Expected red: only `a_tree_replayed_after_its_root_was_approved_draws_nothing`.

- [ ] **Rewrite §10's four paragraphs on #84** in
      `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`. Replace
      everything from the line that starts `**A verdict is advisory until a mediator signs one, and
      issue #84 carries the reason.**` up to, but not including, the line that starts `**It then
      checks that every view can be answered.**`, with:

```text
**A root draws one verdict, and the mediator remembers it (issue #84).** A malformed tree naming
a root that is *not* yet live draws a reject verdict for that root. A valid tree for the same
root could then aggregate and produce a second, contradictory verdict. So the mediator keeps
every root it has sent a verdict for. A later tree naming a rejected root draws the same reject
batch again, at a new sequence. A later tree naming an approved root is dropped with a warning.
The pilot chose this on 2026-09-19. **The rule holds within one mediator process.** A restart
forgets the record, so a replay after it aggregates afresh and can draw a second verdict. Nothing
prunes the record either, and any sender can add a root to it with a malformed tree. The pilot
accepted that growth, and issue #165 carries both the retention rule and the restart.

**A reject is sent again, and an approve is not.** The later tree's view envelopes still reach
their recipients. Each recipient records a request and locks the contracts it consumes, and only a
verdict releases them. A reject sent again settles those requests with the root's one outcome, and
a recipient that has already settled the root ignores it. §11's checks 2 and 3 apply only to an
approve, so a reject sent again cannot fail them. An approve sent again would fail check 3. A
replayed request re-validates against a store that already holds its effects, so a recipient
answers reject. Check 3 then finds the approve without that answer, and reports
`verdict_evidence` on honest traffic. **So a replay of an approved root leaves its recipients'
requests pending instead.** That is §20's accept for a tree that never reaches the mediator,
reached by another route.

**Total order no longer makes the reverse order unreachable.** Under the synchronizer's
sequencer, a tree naming root R can precede the honest tree only if its sender knew R first. R
is a hash over the root view hashes and the submitters hash, so knowing it means holding the
honest tree already. Under the Solana ordering design, the relay holds a batch before the chain
orders it. A relay that colludes with a member can then order a malformed tree for R first. Each
verdict also orders in a task of its own, under either orderer, so two verdicts for one root can
land in either order. The record closes both cases, and a replay at two sequences that straddle a hosting
change also draws one answer. **The record does not stop the censorship itself.** A relay that
orders the forged tree first turns an honest transaction into a final `MalformedTree` reject. That
reason names the forged tree, not the relay that ordered it.

**A retry path must still not reuse a rejected root.** A submitter whose tree is corrupted in
transit draws the reject, then retries the same transaction. The retry carries the same R,
because R commits to the views and the submitters rather than to the attempt. It then draws the
first reject again. §17 lists retry among the non-goals and issue #54 holds it, so the
constraint is recorded here for whoever builds it.
```

Check: `rg -c 'advisory' <that file>` prints nothing, and `rg -c 'A root draws one verdict'` prints `1`.

- [ ] **Run the workspace group.**

```sh
cargo test --manifest-path $R/Cargo.toml --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant > <log> 2>&1; printf 'exit=%s\n' $?
```

Expected: exit 0, and the summed count is the pre-branch count plus three. The spike read 647.

- [ ] **Add the CHANGELOG line** under `## [Unreleased]`, `### Fixed`, as the first bullet:

```markdown
- Within one mediator process, one root can no longer draw two different verdicts (`altcanton-sync`, issue #84). A malformed tree naming a root that was not yet live drew a reject. A valid tree for the same root then aggregated and drew a second verdict. Each verdict orders in a task of its own, so the two could also land in either order. The mediator now remembers every root it has sent a verdict for. A later tree naming a rejected root orders the same reject again, so its recipients settle. A later tree naming an approved root is dropped with a warning, because an approve sent again would fail each honest recipient's audit. Nothing prunes the record yet, and a restart forgets it (issue #165).
```

- [ ] **Run the lint gate.**

```sh
cargo run --manifest-path $R/Cargo.toml -p xtask -- lint > <log> 2>&1; printf 'exit=%s\n' $?
```

Expected: exit 0, and the workspace line warns at the seven locations `CLAUDE.md` records and no
others.

- [ ] **Commit.**

```sh
git -C $R add crates/altcanton-sync/src/mediator.rs crates/altcanton-sync/tests/mediator_service.rs \
  docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md CHANGELOG.md
git -C $R commit -m "Give each root one verdict: re-send a reject, drop an approve" -m "A malformed tree for a root not yet live drew a reject, and a valid tree
for the same root then drew a second, different verdict. The mediator
now remembers every root it has sent a verdict for. A later tree naming
a rejected root orders the same reject again, so a replay's recipients
unlock. One naming an approved root is dropped, because an approve sent
again fails each honest recipient's audit check 3. The 3d design's
section 10 is rewritten to match. Issue #165 carries the retention rule.

Closes #84.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

## Sabotage rows

Six rows, each of a kind the plan skill names. The spike ran every row, and each went red or
green as predicted.

| Row | Edit | Red | Green | Kind |
|---|---|---|---|---|
| S1 | the settled check filters to `None` | all three #84 tests | the other 24 | the fix's own row |
| S2 | `submit_addressed_verdict` spawns without remembering | both replay tests | the malformed-first test | a claim to settle: one test per path |
| S3 | a delivery with a cursor keeps `try_send` | all three cursor tests | the control | the design's named row |
| S4 | the wait bound becomes an hour | the bound test | the other three | a claim to settle: the bound test pins the bound |
| S5 | an approve is remembered as a reject, so it is re-sent | the approved-replay test | the other 26 | a claim to settle: the approve and reject arms differ |
| S6 | a worker failure during a wait returns `Ok` | the worker-failure test | the other three | a claim to settle: the wait arm reports the worker's error |

**S3 and S6 were run again once the fourth test existed and held its store.** The first reading
of S3 predicted that test green, from the code alone, and the second review round showed it red.
The run agreed with the review.

**No row covers `submit_verdict`'s path on its own.** Row S1 covers it, because the malformed-first
test's reject leaves only through `submit_verdict`, and S1 turns that test red.

---

## Accepted gaps

1. **The record is never pruned, and any sender can grow it.** Each tree naming a fresh root adds
   an entry, a malformed one included, and a rejected entry keeps its batch. The pilot accepted
   that on 2026-09-19, beside #128's unpruned batch directory, and issue #165 carries the
   retention rule.
   **A restart forgets the record**, so a replay after it aggregates afresh and can draw a second
   verdict for a root settled before the restart. The one-verdict rule therefore holds within one
   mediator process, and the plan, the code comment, §10 and the CHANGELOG all say so. Author's
   accept, for the pilot to confirm; the second review round found it, and issue #165 now carries
   it too.
2. **A replay of an approved root leaves its recipients' requests pending.** The mediator drops
   the tree, so no verdict settles the requests it creates. A replayed consuming view fails its
   own checks, so it usually locks nothing, and the pending entry is what remains. The pilot
   accepted that on 2026-09-19, as the class the 3d design already accepts at `:2421` (at
   `ea3289c`) for a tree that never reaches the mediator.
3. **A colluding relay can turn an honest transaction into a final `MalformedTree` reject.** It
   orders a forged tree for the honest root first. The record then makes that reject the root's
   only outcome, and the reason names the forged tree rather than the relay. Before this branch
   the honest tree drew a second, contradictory verdict instead. Task 3's §10 text records it.
   Author's accept, for the pilot to confirm: only piece 2's several relays remove the relay's
   power to order first.
4. **Recording at hand-off has no test** (this plan's decision 10, not the design's). Author's accept, for the pilot to confirm.
5. **The wait bound does not cover a blocked stderr** (the design's point 7, issue #62). The
   worker's events block on a full pipe, and so does the bound's own ERROR.

---

## Design sentences this branch changes

Task 1 corrects the two sentences this branch makes false: "no caller of `apply_stream` changes",
and point 7's "Today it uses `try_send`". Task 3 rewrites the 3d design's four paragraphs on #84.
Point 7's other citations name `dd943de` and stay true of that commit. Its "four comments become
false and must change" sentence is an instruction, and Task 2 carries it out. **"What does not
change" says the mediator's aggregation keeps its logic** (Solana design `:620`), and it stays
true: `Aggregator` does not change. Task 3 changes `handle_payload`, which decides whether a tree
starts an aggregation at all.

---

## Self-review

**Design coverage.**

| Requirement | Where |
|---|---|
| A delivery with a cursor waits with `send().await` | Task 2, the drain arm |
| A delivery without one keeps `try_send` and the overrun | Task 2, the drain arm |
| A worker that fails during the wait still stops the node | Task 2, the `Ok(Err(_))` arm |
| The wait is bounded by `--fetch-timeout-ms`, with a no-progress ERROR | Task 2, `queue_wait`; 3.3b wires the flag |
| Four comments change with the code | Task 2: `Delivery.cursor`, the module doc, the old `:439` comment, the `:345-348` comment |
| Three synthetic tests at 4 × `QUEUE`, each holding the worker on delivery 0 | Task 2 |
| A worker that fails during a wait stops the node with its error | Task 2's fourth test; S6 |
| A sabotage row restores `try_send` for a cursor delivery | S3 |
| The plan measures how long 4096 applies take, and sizes the timeout | Facts table; the test's 600 s bound |
| #84's verdict swap | Task 3 |
| The design's decision 10 recorded as the pilot's | Task 1 |

**Placeholders.** None. `$R` and `<log>` stand for the repository root and a log path of the
executor's choosing, as the Global Constraints say.

**Names.** `queue_wait`, `Settled`, `Remembered`, `send_verdict`, `finished`, `backlog`,
`Paused`, `apply_backlog`, `answer` and `next_from_mediator` are each spelled one way throughout.

**Execution shape.** No task's Consumes names another task's output, so inline order is safe.

---

## What the code review changed

`/code-review high` ran over the branch after Task 3, and the pilot decided both medium findings on
2026-09-20. **Task 3's code above is the state before those two changes**, and the branch carries
them as a fourth commit.

1. **A replayed approved root now draws that root's settlement notice, rather than nothing.** The
   review traced what a dropped tree leaves behind. `on_envelope` records a `Pending` for every
   request it reads, and `locks.take` records the root even when it locks nothing
   (`apply.rs:154-163`). Only `on_verdict` or `on_settlement_notice` clears them. So a dropped
   replay stranded a `Pending` on every recipient, and real contract locks wherever one top still
   re-validated clean. `Remembered::Approved` therefore keeps the batch's broadcast envelopes,
   which are its notice, and the replay orders those. The notice carries no counted answer, so
   §11's checks never read it.
2. **The record is bounded at `SETTLED_ROOTS = 10_000`, evicting the oldest.** Any sender can add
   an entry with a malformed tree naming a random root, so an unbounded record let one sender
   exhaust the synchronizer's memory. A root evicted here aggregates afresh, which is the
   behaviour before #84's fix. Issue #165 keeps the durable rule.

**Two more rows ran, and each went red as predicted.**

| Row | Edit | Red | Green |
|---|---|---|---|
| S7 | an approve keeps its whole batch, so the addressed verdict travels | the approved-replay test | the other 26 |
| S8 | the eviction loop's bound becomes `usize::MAX` | `the_record_of_settled_roots_evicts_its_oldest` | the other unit test |

**The review cleared the rest**, including the queue wait's semantics, all nine call sites, and
the narrowing of a re-ordered reject: `narrow` already built each recipient's body, so a replay
hands each recipient what it got the first time.

**Two of its low findings are not acted on.** A killed test run leaves the store's container
paused as well as orphaned, which `CLAUDE.md`'s testcontainers note should mention. The
4096-delivery backlog could be 2048 and prove the same claim, at half the run time.
