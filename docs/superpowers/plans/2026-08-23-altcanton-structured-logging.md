# Structured logging: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the Layer 3 processes a machine-readable event stream, so that sub-project 3d can
be debugged by reading what each node decided rather than by guessing from interleaved prints.

**Architecture:** Library crates emit `tracing` events. Each binary builds its own JSON subscriber
inline in `main`, writing newline-delimited JSON to stderr, filtered by `RUST_LOG`. Two spans
carry identity: `sequencer` on the synchronizer's actor, and `participant` on a participant's
apply loop. Every warning and every error also repeats the node identity as a plain field, because
a span is not recorded when the filter excludes its level.

**Tech Stack:** Rust, `tracing` 0.1, `tracing-subscriber` 0.3 with the `json` and `env-filter`
features, tokio, tonic 0.14.

**Spec:** none. The design surface is one dependency pair, one subscriber, and a table of events,
so the decisions are recorded in this document instead of a separate design. Section
"Design decisions" below holds them.

## Global Constraints

- **Baseline:** `main` at `4492b54`, the 3c merge. Branch `feature/structured-logging`.
- **No CI exists, and Copilot review is unavailable.** Every quality claim rests on a local run
  whose output you paste.
- **Run the suite in six groups, never one command.** Four need Docker, and running two Docker
  groups at once produces `WaitContainer(StartupTimeout)` failures that read like code faults:
  ```sh
  cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
  cargo test -p altcanton-participant -- --test-threads=1
  cargo test -p altcanton-store -- --test-threads=3
  cargo test -p altcanton-view  -- --test-threads=3
  cargo test -p altcanton-ledger
  just test-contracts
  ```
- **`altcanton-participant` runs at one thread.** Its Docker tests start a container each. This
  plan adds two more test files to that crate, and both start a container.
- **Baseline counts, measured at `4e786e1`:** workspace 244 passed / 5 ignored, participant 31,
  store 18, view 21, ledger 6, contracts 8, `just lint` exit 0 with 7 warnings.
- **Sum test counts with a whole-line pattern:** `grep -oE '^test result: ok\. [0-9]+ passed'`.
  An `awk` field split undercounts, because a crate runs several targets.
- **Lint:** `just lint`, not `cargo clippy --workspace`. The latter does not reach the example
  contracts. Baseline is exit 0 with 7 warnings; do not add an eighth.
- **`cargo fmt --all --check` is not a gate.** Never reformat an existing line. Write a new line
  in the style of the file it joins.
- **Stage new files by name.** `git status --short | grep -v '^??'` drops untracked files, so a
  new test file goes missing while every edited file is staged. This has happened before.
- **Every assertion must be shown to fail before it is trusted.** Each task's "watch it fail" step
  is not optional. For a logging assertion, the way to prove it is to delete the event, run the
  test, and see it go red.
- **`cargo build --workspace` does NOT compile examples.** Task 4 edits `examples/demo_layer3.rs`.
  Use `cargo build --workspace --examples` wherever this plan says to prove the workspace builds.
- **Two new dependencies.** `tracing` and `tracing-subscriber` are the only additions. Both are
  maintained by the tokio project, which also maintains tokio and tonic. Justify them in the PR.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It breaks every guest.

---

## Design decisions

These were settled with the pilot on 2026-08-23, before this plan was written.

1. **`tracing`, not `log`.** tokio and tonic emit `tracing` events natively, so a subscriber picks
   up the runtime and the gRPC layer for free. `tracing` also has spans, and a submission crosses
   four actors, so a span is what ties one sequence together across all of them.
2. **JSON output, not human-readable text.** The stream is for a tool to read. The demo's own
   narration stays as `println!`, so `just demo-layer3-up` still reads as a story.
3. **The subscriber is built inline in each `main`, with no shared helper.** This is what the
   tokio and tonic examples do. It costs about six duplicated lines in three places, and no unit
   test covers them. The alternative was a shared `init()` in `altcanton-proto`, which would give
   that crate a second responsibility.
4. **The default level is `warn`.** With `RUST_LOG` unset the demo prints its narration and any
   real problem, and nothing else. `RUST_LOG=info` turns the event stream on.
5. **A warning or an error repeats the node identity as a field.** The spans are at `INFO`. At the
   default `warn` level an `INFO` span is not recorded, so its fields never reach the reader. A
   rejection that does not say which node rejected is unreadable in the demo, where three nodes
   share one process. The duplication is deliberate, and a comment at each site says so.
6. **`altcanton-store` is out of scope.** Its `commit.rs` is Layer 1's write path. A Layer 3
   participant writes through `altcanton-view`, so nothing in `commit.rs` runs on the 3d path.
   Its silent rollback is worth a follow-up issue, not this plan.

---

## What execution changed

**Read this before anything below it. The tasks and the event table record what was planned,
not what shipped.** Six review rounds followed, and they changed the design. For the shipped
contract read `CLAUDE.md`'s logging bullets and the code; for the history read `HANDOVER.md`.

What differs:

1. **All three identity spans are `error_span!`, not `info_span!`.** Every `info_span!` in the
   tasks below is superseded. A span's level says when it should be recorded, and a node's
   identity is significant whenever anything is. Two rounds found anonymous events because these
   spans sat lower, and `CLAUDE.md` now says do not lower them. `altcanton-view`'s events have no
   node of their own, because `apply_sequenced` takes no node parameter, so the span is the only
   thing naming them.
2. **The subscriber block grew and is not identical in all three copies.** The filter is built in
   two steps, because `neo4rs` warns once per connection about client-side routing — a risk that
   cannot occur against one local instance, and four lines per demo run. The synchronizer omits
   that directive, because it links no store.
3. **The submission service's failure event is `request failed` with a `detail` field**, not
   `interpretation failed` with a `message` field. `message` is where `tracing` puts an event's
   own text, and a JSON reader keeps the last duplicate key, so the planned field would have made
   the label unreachable. One event now covers all four faults on that path; three of them
   reported nothing at all as planned.
4. **`dropping subscriber` carries a `reason`, and splits by level.** `full` is a WARN, because
   the subscriber is losing the ledger. `closed` is an INFO, because it hung up on purpose.
5. **Four events have no row in the table below**: `subscription failed`, `subscription ended`,
   the sequence-gap ERROR in `altcanton-view`, and the participant binary's `delivered`.
6. **The startup event is `submission service starting`, not `... listening`**, because the bind
   that can still fail happens after it.
7. **Task 6's code was rewritten against the merged 3c.** `SubmissionService` holds a
   `broadcast::Receiver`, not a `Sender`, and the body calls `resubscribe()`.
8. **The parties are recorded as a comma-joined string**, not with `?`. `Debug` on a
   `Vec<String>` writes escaped Rust syntax into the JSON.

---

## The event table

**Superseded — this is what was planned, not what shipped.** Read the section above for the
eight differences, and `CLAUDE.md` for the contract that holds. Every row is either a span or an
event, and every event names the task that added it.

| Crate | Site | Kind | Level | Name | Fields | Task |
|---|---|---|---|---|---|---|
| `altcanton-sync` | `SequencerHandle::spawn` | span | INFO | `sequencer` | — | 1 |
| `altcanton-sync` | `Command::Subscribe` | event | INFO | `subscribed` | `subscriber` | 1 |
| `altcanton-sync` | `Command::Submit` | event | INFO | `sequenced` | `seq`, `sender`, `bytes` | 1 |
| `altcanton-sync` | subscriber reaped | event | WARN | `dropping subscriber` | `subscriber` | 1 |
| `altcanton-sync` | `main` | event | INFO | `sequencer listening` | `listen` | 2 |
| `altcanton-participant` | `apply_stream` | span | INFO | `participant` | `node` | 3 |
| `altcanton-participant` | `ApplyOutcome::Applied` | event | INFO | `applied` | `seq` | 3 |
| `altcanton-participant` | `ApplyOutcome::Skipped` | event | DEBUG | `skipped` | `seq` | 3 |
| `altcanton-participant` | `ApplyOutcome::Rejected` | event | WARN | `rejected` | `node`, `seq`, `reason` | 3 |
| `altcanton-participant` | undecodable payload | event | WARN | `undecodable payload` | `node`, `seq`, `error` | 3 |
| `altcanton-participant` | store failure | event | ERROR | `store error` | `node`, `seq`, `error` | 3 |
| `altcanton-participant` | queue overrun | event | ERROR | `apply queue overrun` | `node` | 3 |
| `altcanton-participant` | `main` startup | event | INFO | `participant starting` | `node`, `parties`, `synchronizer` | 4 |
| `altcanton-participant` | `main` service bind | event | INFO | `submission service listening` | `node`, `listen` | 4 |
| `altcanton-view` | below the watermark | event | DEBUG | `skipped: below the watermark` | `seq`, `applied` | 5 |
| `altcanton-view` | empty projection | event | DEBUG | `skipped: not witnessed` | `seq` | 5 |
| `altcanton-view` | projection non-empty | event | DEBUG | `projected` | `seq`, `witnessed` | 5 |
| `altcanton-view` | each reject gate | event | DEBUG | `rejecting` | `seq`, `gate`, `reason` | 5 |
| `altcanton-participant` | `submit_commands` | span | INFO | `submit` | `node`, `act_as` | 6 |
| `altcanton-participant` | interpreter failed | event | WARN | `interpretation failed` | `node`, `code`, `message` | 6 |
| `altcanton-participant` | sequencer accepted it | event | INFO | `submitted` | `seq` | 6 |

**Four gates share one event name.** `apply_sequenced` rejects for root authorization, tolerant
consistency, a bad payload, or a contract id this store already holds. All four emit `rejecting`
and differ only in the `gate` field, so a reader counts rejections without knowing the gate list.

**The outcome is reported once, by the apply loop.** The view says which gate fired, at DEBUG.
The apply loop says the transaction was rejected, at WARN. Neither repeats the other's level.

---

## File Structure

| File | Responsibility | Task |
|---|---|---|
| `Cargo.toml` | Modify. `tracing` and `tracing-subscriber` join `[workspace.dependencies]`. | 1 |
| `crates/altcanton-sync/Cargo.toml` | Modify. `tracing`, `tracing-subscriber`, and `serde_json` for the test. | 1 |
| `crates/altcanton-sync/src/sequencer.rs` | Modify. The `sequencer` span and three events. | 1 |
| `crates/altcanton-sync/tests/sequencer_events.rs` | **Create.** One test, capturing real JSON. | 1 |
| `crates/altcanton-sync/src/main.rs` | Modify. The subscriber, and the listening event. | 2 |
| `crates/altcanton-participant/Cargo.toml` | Modify. `tracing`, `tracing-subscriber`, `serde_json`. | 3 |
| `crates/altcanton-participant/src/run.rs` | Modify. The `participant` span and six events. | 3 |
| `crates/altcanton-participant/tests/apply_events.rs` | **Create.** One test over the apply loop. | 3 |
| `crates/altcanton-participant/src/main.rs` | Modify. The subscriber, and two startup events. | 4 |
| `crates/altcanton-participant/examples/demo_layer3.rs` | Modify. The subscriber only. | 4 |
| `crates/altcanton-view/Cargo.toml` | Modify. `tracing`. | 5 |
| `crates/altcanton-view/src/pipeline.rs` | Modify. Seven DEBUG events on the decision path. | 5 |
| `crates/altcanton-view/tests/pipeline.rs` | Modify. One test asserting the `gate` field. | 5 |
| `crates/altcanton-participant/src/submission.rs` | Modify. The `submit` span and two events. | 6 |
| `crates/altcanton-participant/tests/submission_events.rs` | **Create.** One test over the service. | 6 |
| `CHANGELOG.md`, `HANDOVER.md`, `CLAUDE.md` | Modify. | 7 |

**Three test files each hold exactly one test.** `tracing::subscriber::set_global_default` takes
effect once per process, and a Rust integration-test file compiles to its own binary. Two tests in
one file would share one capture buffer and count each other's events.

**The three test files duplicate their harness helpers.** `tests/common/mod.rs` is the idiomatic
way to share them, and this plan does not use it. The reason is scope: `apply_loop.rs`,
`pipeline.rs` and `e2e_multi_participant.rs` already carry their own copies of `start_sequencer`
and `start_store`, and extracting a shared module would rewrite three test files this plan
otherwise leaves alone. Task 7 files a follow-up issue for the extraction.

---

### Task 1: The sequencer's events

**Files:**
- Modify: `Cargo.toml:32` (end of `[workspace.dependencies]`)
- Modify: `crates/altcanton-sync/Cargo.toml`
- Modify: `crates/altcanton-sync/src/sequencer.rs:38-42,74-77,78-101`
- Test: `crates/altcanton-sync/tests/sequencer_events.rs` (create)

**Interfaces:**
- Consumes: nothing.
- Produces: the `sequencer` span and the `subscribed`, `sequenced` and `dropping subscriber`
  events, exactly as the event table names them. Later tasks copy this file's `Buffer` type
  verbatim, so do not rename it.

- [ ] **Step 1: Add the dependencies**

Append to `[workspace.dependencies]` in the root `Cargo.toml`:

```toml
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["json", "env-filter"] }
```

Default features stay on. `fmt` and `std` are among them and the subscriber needs both, and
`tracing-log` is among them too, which routes any `log` record a dependency emits into the same
stream.

Add to `[dependencies]` in `crates/altcanton-sync/Cargo.toml`:

```toml
tracing = { workspace = true }
tracing-subscriber = { workspace = true }
```

Add to `[dev-dependencies]` in the same file:

```toml
serde_json = { workspace = true }
```

`tracing-subscriber` is a real dependency rather than a development one, because `src/main.rs`
builds the subscriber in Task 2 and that binary ships from this crate.

- [ ] **Step 2: Write the failing test**

Create `crates/altcanton-sync/tests/sequencer_events.rs`:

```rust
//! The sequencer's events, read back as the JSON a real subscriber writes.
//!
//! The Layer 3 demo runs the sequencer and both participants in one process, so
//! an event is only useful if it says which node emitted it. That is what the
//! `sequencer` span carries, and this test asserts the span survives into the
//! JSON rather than asserting that some function was called.
//!
//! One test in this file on purpose: `set_global_default` takes effect once per
//! process, and an integration-test file compiles to its own binary. A second
//! test here would write into the same buffer and break these counts.

use altcanton_sync::SequencerHandle;
use std::io::Write;
use std::sync::{Arc, Mutex};

/// A writer the test can read back. `tracing_subscriber` accepts any
/// `Fn() -> impl Write` as its writer factory, so a clone per event is enough.
#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn events(buffer: &Buffer) -> Vec<serde_json::Value> {
    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    captured
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON object"))
        .collect()
}

fn with_message<'a>(events: &'a [serde_json::Value], message: &str) -> Vec<&'a serde_json::Value> {
    events.iter().filter(|e| e["fields"]["message"] == message).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sequencer_reports_the_order_it_assigned_and_the_subscriber_it_dropped() {
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    // Capacity 2, so `slow` fills and is reaped while `fast` keeps up. This is
    // `sequencer_core.rs`'s slow-subscriber shape, driven for its events instead
    // of for its delivery.
    let h = SequencerHandle::spawn(2);
    let mut slow = h.subscribe("slow".into()).await;
    let mut fast = h.subscribe("fast".into()).await;
    for i in 0..10u8 {
        h.submit("x".into(), vec![i]).await;
        fast.recv().await.unwrap();
    }
    while slow.try_recv().is_ok() {}

    let events = events(&buffer);

    assert_eq!(with_message(&events, "subscribed").len(), 2, "one per registration");

    let sequenced = with_message(&events, "sequenced");
    assert_eq!(sequenced.len(), 10, "one event per assigned sequence");
    assert_eq!(sequenced[0]["fields"]["seq"], 0);
    assert_eq!(sequenced[0]["fields"]["sender"], "x");
    assert_eq!(sequenced[0]["fields"]["bytes"], 1);
    assert_eq!(sequenced[9]["fields"]["seq"], 9);
    assert_eq!(
        sequenced[0]["span"]["name"], "sequencer",
        "an event with no node on it cannot be read in the demo, where three nodes share one process"
    );

    let dropped = with_message(&events, "dropping subscriber");
    assert_eq!(dropped.len(), 1, "exactly the slow subscriber");
    assert_eq!(dropped[0]["fields"]["subscriber"], "slow");
    assert_eq!(
        dropped[0]["level"], "WARN",
        "a reaped subscriber stops receiving the ledger, which is not an informational fact"
    );
    assert_eq!(
        dropped[0]["fields"]["subscriber"], "slow",
        "the id is a field and not only a span, because the span is INFO and this is WARN"
    );
}
```

- [ ] **Step 3: Run it and watch it fail**

```sh
cargo test -p altcanton-sync --test sequencer_events
```

Expected: FAIL to compile, because `sequencer.rs` emits no events yet and the test's
`with_message` finds nothing. The first failure you should see is
`assertion `left == right` failed` on the `subscribed` count, left `0`, right `2`.

- [ ] **Step 4: Instrument the sequencer**

In `crates/altcanton-sync/src/sequencer.rs`, add the import beside the existing `use`:

```rust
use tracing::Instrument;
```

Replace the body of `SequencerHandle::spawn` (line 39-41):

```rust
        let (cmds, rx) = mpsc::channel(1024);
        // A spawned task does not inherit the current span, so the actor gets its
        // own. The Layer 3 demo runs this and both participants in one process, and
        // the span is how a reader tells their events apart.
        tokio::spawn(run(rx).instrument(tracing::info_span!("sequencer")));
        SequencerHandle { cmds, sub_capacity }
```

Replace the `Subscribe` arm (line 74-77):

```rust
            Command::Subscribe { subscriber, tx, ack } => {
                tracing::info!(subscriber = %subscriber, "subscribed");
                subs.push(Subscriber { id: subscriber, tx });
                let _ = ack.send(());
            }
```

The event goes before the `push`, because `subscriber` moves into `Subscriber`.

In the `Submit` arm, add the event immediately after `msg` is built (after line 81):

```rust
                tracing::info!(
                    seq = msg.sequence,
                    sender = %msg.sender,
                    bytes = msg.payload.len(),
                    "sequenced"
                );
```

Read the fields off `msg`, not off `sender` and `payload`: both moved into `msg` on the line
above.

Replace the `eprintln!` inside `subs.retain` (line 97):

```rust
                        // `subscriber` is a field and not only the span's, because the
                        // span above is INFO and this is WARN. At the default level the
                        // span is not recorded, and its fields would never reach a reader.
                        tracing::warn!(subscriber = %s.id, "dropping subscriber");
```

- [ ] **Step 5: Run it and watch it pass**

```sh
cargo test -p altcanton-sync --test sequencer_events
```

Expected: PASS, `1 passed`.

- [ ] **Step 6: Prove each assertion can fail**

Delete the `tracing::info!(... "sequenced")` call, run the test, and confirm it goes red on the
`sequenced.len()` assertion. Restore it. Then change `warn!` to `info!` on the reaped-subscriber
event, run, and confirm it goes red on the `"WARN"` assertion. Restore it. Paste both failures.

- [ ] **Step 7: Run the crate's other tests and the lint**

```sh
cargo test -p altcanton-sync
just lint
```

Expected: every existing sequencer test still passes, and `just lint` exits 0 with 7 warnings.

- [ ] **Step 8: Commit**

```bash
git add Cargo.toml Cargo.lock crates/altcanton-sync/Cargo.toml crates/altcanton-sync/src/sequencer.rs crates/altcanton-sync/tests/sequencer_events.rs
git commit -m "feat: give the sequencer a span and three events"
```

Name the new test file explicitly. `git add -u` would skip it.

---

### Task 2: The synchronizer binary's subscriber

**Files:**
- Modify: `crates/altcanton-sync/src/main.rs:1-16`

**Interfaces:**
- Consumes: `tracing` and `tracing-subscriber`, added to this crate in Task 1.
- Produces: the six-line subscriber block that Task 4 copies into the participant binary and into
  the demo. Keep the three copies identical.

- [ ] **Step 1: Replace the binary's `println!` with a subscriber and an event**

Rewrite `crates/altcanton-sync/src/main.rs` as:

```rust
use altcanton_proto::SequencerServer;
use altcanton_sync::{SequencerHandle, SequencerService, SyncConfig};
use tonic::transport::Server;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Newline-delimited JSON on stderr, filtered by RUST_LOG. The default is WARN,
    // so an unconfigured run reports problems and nothing else. There is no shared
    // helper for these six lines: the participant binary and the Layer 3 demo carry
    // the same block, which is what a tokio or tonic binary does.
    tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_writer(std::io::stderr)
        .with_env_filter(
            EnvFilter::builder().with_default_directive(LevelFilter::WARN.into()).from_env_lossy(),
        )
        .init();

    let cfg = SyncConfig::parse(std::env::args().skip(1))?;
    let addr = cfg.listen.parse()?;
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle);
    tracing::info!(listen = %cfg.listen, "sequencer listening");
    Server::builder()
        .add_service(SequencerServer::new(svc))
        .serve(addr)
        .await?;
    Ok(())
}
```

The subscriber is built before the config is parsed, so a bad flag is reported through the same
stream as everything else.

- [ ] **Step 2: Run the binary and read its stderr**

```sh
RUST_LOG=info cargo run -p altcanton-sync -- --listen 127.0.0.1:50099 2> /tmp/sync-events.log &
sleep 5
pkill -f 'altcanton-sync --listen'
cat /tmp/sync-events.log
```

Expected: at least one line of JSON, containing `"message":"sequencer listening"` and
`"listen":"127.0.0.1:50099"`. Paste it.

Do not use `tail -f` here. The background run plus a bounded `cat` is the pattern this repo
requires.

- [ ] **Step 3: Run the binary with RUST_LOG unset**

```sh
cargo run -p altcanton-sync -- --listen 127.0.0.1:50099 2> /tmp/sync-quiet.log &
sleep 5
pkill -f 'altcanton-sync --listen'
wc -c /tmp/sync-quiet.log
```

Expected: zero bytes, or only cargo's own build output. This is the check that the `warn` default
does what decision 4 says it does. If this file holds JSON, the default directive is wrong.

- [ ] **Step 4: Commit**

```bash
git add crates/altcanton-sync/src/main.rs
git commit -m "feat: emit the synchronizer's startup as JSON"
```

---

### Task 3: The apply loop's span and events

**Files:**
- Modify: `crates/altcanton-participant/Cargo.toml`
- Modify: `crates/altcanton-participant/src/run.rs:46-113`
- Test: `crates/altcanton-participant/tests/apply_events.rs` (create)

**Interfaces:**
- Consumes: the `Buffer` type and the `events`/`with_message` helpers from Task 1's test file,
  copied verbatim.
- Produces: the `participant` span, whose one field is `node`, and the six events the table lists
  for this crate's apply loop.

- [ ] **Step 1: Add the dependencies**

Add to `[dependencies]` in `crates/altcanton-participant/Cargo.toml`:

```toml
tracing = { workspace = true }
tracing-subscriber = { workspace = true }
```

Add to `[dev-dependencies]` in the same file:

```toml
serde_json = { workspace = true }
```

`serde_json` is a development dependency here. The 3c plan removed it from `[dependencies]` on
purpose, and nothing on the runtime path needs it back.

- [ ] **Step 2: Write the failing test**

Create `crates/altcanton-participant/tests/apply_events.rs`:

```rust
//! What the apply loop says about each sequence it handles.
//!
//! This is the correlation machinery sub-project 3d needs. A verdict is
//! aggregated from several participants, so reconstructing a wrong one means
//! knowing which node said what about which sequence. The `participant` span
//! carries the node and every event carries the sequence.
//!
//! Needs Docker. One test in this file on purpose: `set_global_default` takes
//! effect once per process, and a second test here would share this buffer.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_participant::{client, run};
use altcanton_proto::{codec, SequencerServer};
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use std::io::Write;
use std::sync::{Arc, Mutex};
use testcontainers_modules::neo4j::{Neo4j, Neo4jImage};
use testcontainers_modules::testcontainers::{runners::AsyncRunner, ContainerAsync};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn events(buffer: &Buffer) -> Vec<serde_json::Value> {
    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    captured
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON object"))
        .collect()
}

fn with_message<'a>(events: &'a [serde_json::Value], message: &str) -> Vec<&'a serde_json::Value> {
    events.iter().filter(|e| e["fields"]["message"] == message).collect()
}

async fn start_sequencer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle);
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    format!("http://{addr}")
}

async fn start_store() -> (ContainerAsync<Neo4jImage>, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect(&uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

fn a_create(cid: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: fm! {"amount" => 1i64},
        })],
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_apply_loop_names_the_node_the_sequence_and_the_reason() {
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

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

    // seq 0 applies: alice signs it and alice submits it.
    client::submit(&mut c, "p1".into(), codec::encode_bytes(&a_create("c0"))).await.unwrap();
    // seq 1 is rejected at the root-authorization gate: alice signs it, bob submits
    // it, and alice witnesses it as a signatory.
    let mut unauthorized = a_create("c1");
    unauthorized.submitters = vec![PartyId("bob".into())];
    client::submit(&mut c, "p1".into(), codec::encode_bytes(&unauthorized)).await.unwrap();

    // Read both verdicts off the broadcast before reading the buffer, so the events
    // are written by the time this asserts on them.
    for _ in 0..2 {
        tokio::time::timeout(std::time::Duration::from_secs(60), rx.recv())
            .await
            .expect("the apply loop should report both sequences")
            .unwrap();
    }

    let events = events(&buffer);

    let applied = with_message(&events, "applied");
    assert_eq!(applied.len(), 1, "one event for the one applied sequence");
    assert_eq!(applied[0]["fields"]["seq"], 0);
    assert_eq!(applied[0]["span"]["name"], "participant");
    assert_eq!(
        applied[0]["span"]["node"], "p1",
        "the demo runs two participants in one process, so an event must name its node"
    );

    let rejected = with_message(&events, "rejected");
    assert_eq!(rejected.len(), 1, "one event for the one rejected sequence");
    assert_eq!(rejected[0]["fields"]["seq"], 1);
    assert_eq!(rejected[0]["level"], "WARN");
    assert_eq!(
        rejected[0]["fields"]["node"], "p1",
        "node is a field here and not only the span's, because the span is INFO and this is WARN"
    );
    assert!(
        rejected[0]["fields"]["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "a rejection with no reason cannot be acted on: {:?}",
        rejected[0]
    );
}
```

- [ ] **Step 3: Run it and watch it fail**

```sh
cargo test -p altcanton-participant --test apply_events
```

Expected: FAIL on `applied.len()`, left `0`, right `1`. Docker must be running.

- [ ] **Step 4: Instrument the apply loop**

In `crates/altcanton-participant/src/run.rs`, add the import beside the existing `use`:

```rust
use tracing::Instrument;
```

Replace lines 53-86 — the channel, the span, and the worker — with:

```rust
    let (tx, mut rx) = tokio::sync::mpsc::channel::<altcanton_proto::SequencedMessage>(QUEUE);

    // A spawned task does not inherit the current span, so the worker is
    // instrumented explicitly. The Layer 3 demo runs both participants and the
    // sequencer in one process, and this span is how a reader tells them apart.
    let node = tracing::info_span!("participant", node = %id);
    // The drain loop below reports the queue overrun and cannot borrow `id`, which
    // moves into the worker.
    let node_id = id.clone();

    // Serial worker: apply in arrival (sequence) order. It returns early only
    // when a store write fails.
    let mut worker = tokio::spawn(
        async move {
            while let Some(msg) = rx.recv().await {
                match codec::decode_bytes(&msg.payload) {
                    Ok(txn) => match apply_sequenced(&store, msg.sequence, &txn, &parties).await {
                        Ok(outcome) => {
                            match &outcome {
                                ApplyOutcome::Applied => {
                                    tracing::info!(seq = msg.sequence, "applied")
                                }
                                ApplyOutcome::Skipped => {
                                    tracing::debug!(seq = msg.sequence, "skipped")
                                }
                                // `node` is a field as well as the span's, because the
                                // span is INFO and this is WARN. At the default level
                                // the span is not recorded, and a rejection that does
                                // not say whose it is cannot be read in the demo.
                                ApplyOutcome::Rejected(r) => tracing::warn!(
                                    node = %id,
                                    seq = msg.sequence,
                                    reason = %r,
                                    "rejected"
                                ),
                            }
                            // A submitting request waits on this. `send` fails only when
                            // nothing is subscribed, which is the ordinary case for a
                            // participant that never submits.
                            let _ = outcomes.send((msg.sequence, outcome));
                        }
                        // A store failure leaves this sequence unapplied and the
                        // watermark unmoved. Delivery is live-only, so nothing
                        // redelivers it, and the next success would advance the
                        // watermark past it. Stop rather than lose it in silence.
                        //
                        // Both the event and the returned error are wanted. The error
                        // is the process's dying message on a terminal; the event is
                        // what reaches a reader of the stream.
                        Err(e) => {
                            tracing::error!(node = %id, seq = msg.sequence, error = ?e, "store error");
                            return Err(format!("[{}] store error at seq {}: {:?}", id, msg.sequence, e));
                        }
                    },
                    // The sequencer hands every subscriber the same bytes, so an
                    // undecodable payload is the sender's problem, not this node's.
                    Err(e) => tracing::warn!(
                        node = %id,
                        seq = msg.sequence,
                        error = %e,
                        "undecodable payload"
                    ),
                }
            }
            Ok(())
        }
        .instrument(node.clone()),
    );
```

Then, in the drain loop, replace the `TrySendError::Full` arm (line 97):

```rust
                    // Durable catch-up is deferred, so a full queue is an error
                    // rather than silent loss.
                    Err(TrySendError::Full(_)) => {
                        tracing::error!(parent: &node, node = %node_id, "apply queue overrun");
                        return Err("participant apply queue overrun".into());
                    }
```

`parent: &node` attaches the event to the span explicitly. The drain loop is not inside it: only
the worker's future was instrumented.

There is no per-sequence span. Every event carries `seq` as a field instead, and
`apply_sequenced` puts the same field on the events Task 5 adds. A nested span would need the
per-message body wrapped in its own `async` block, which is a larger change for the same
information.

- [ ] **Step 5: Run it and watch it pass**

```sh
cargo test -p altcanton-participant --test apply_events
```

Expected: PASS, `1 passed`.

- [ ] **Step 6: Prove each assertion can fail**

Delete the `tracing::warn!(... "rejected")` call, run the test, and confirm it goes red on
`rejected.len()`. Restore it. Then drop the `node = %id` field from that same call, run, and
confirm it goes red on the `fields.node` assertion — this is the one that proves decision 5 is
load-bearing rather than decorative. Restore it. Paste both failures.

- [ ] **Step 7: Run the crate's other tests and the lint**

```sh
cargo test -p altcanton-participant
just lint
```

Expected: every existing participant test still passes, and `just lint` exits 0 with 7 warnings.

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-participant/Cargo.toml Cargo.lock crates/altcanton-participant/src/run.rs crates/altcanton-participant/tests/apply_events.rs
git commit -m "feat: give the apply loop a span and six events"
```

---

### Task 4: The participant binary's and the demo's subscribers

**Files:**
- Modify: `crates/altcanton-participant/src/main.rs:1-15,66-68,89-107`
- Modify: `crates/altcanton-participant/examples/demo_layer3.rs`

**Interfaces:**
- Consumes: the subscriber block written in Task 2. Copy it verbatim.
- Produces: nothing later tasks depend on.

**Why the demo needs one.** Task 3 turned the apply loop's `eprintln!` calls into `warn!` events.
Without a subscriber the demo drops them, so a rejection that used to print would vanish. That is
a regression, and this task is what prevents it.

- [ ] **Step 1: Add the subscriber and the startup events to the binary**

In `crates/altcanton-participant/src/main.rs`, add beside the existing `use` lines:

```rust
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;
```

Replace lines 11-15 with:

```rust
    // The same six lines as the synchronizer binary and the demo. See the comment
    // in crates/altcanton-sync/src/main.rs for why there is no shared helper.
    tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_writer(std::io::stderr)
        .with_env_filter(
            EnvFilter::builder().with_default_directive(LevelFilter::WARN.into()).from_env_lossy(),
        )
        .init();

    let cfg = ParticipantConfig::parse(std::env::args().skip(1))?;
    tracing::info!(
        node = %cfg.id,
        parties = ?cfg.parties,
        synchronizer = %cfg.synchronizer,
        "participant starting"
    );
```

Replace line 68:

```rust
        tracing::info!(node = %cfg.id, listen = %listen, "submission service listening");
```

Replace line 97:

```rust
        tracing::info!(node = %cfg.id, seq, "submitted payload");
```

Replace lines 100-106 — the 3a transport-path print — with:

```rust
        tracing::info!(
            node = %cfg.id,
            seq = m.sequence,
            sender = %m.sender,
            bytes = m.payload.len(),
            "delivered"
        );
```

The 3a path has no store and no apply loop, so this event has no span to sit in. `node` as a
field is what carries the identity there.

- [ ] **Step 2: Add the subscriber to the demo**

In `crates/altcanton-participant/examples/demo_layer3.rs`, add the same block as the first
statement of `main`, with this comment above it:

```rust
    // The demo's own narration stays on stdout as `println!`. This stream is
    // separate, goes to stderr, and is off below WARN unless RUST_LOG says
    // otherwise — so `just demo-layer3-up` still reads as a story, and
    // `RUST_LOG=info just demo-layer3-up` shows every node's decisions.
```

Add the two `use` lines the block needs, in the style of the file's existing imports.

- [ ] **Step 3: Build the workspace including the examples**

```sh
cargo build --workspace --examples
```

Expected: exit 0. A plain `cargo build --workspace` does not compile the demo and would pass with
it broken.

- [ ] **Step 4: Run the demo with the stream off, and read its output**

```sh
just demo-layer3-up 2> /tmp/demo-quiet.log &
sleep 180
pkill -f demo_layer3
just neo4j-layer3-stop
wc -l /tmp/demo-quiet.log
```

Expected: the demo's narration is unchanged from before this branch, and `/tmp/demo-quiet.log`
holds no JSON. Compare the narration against a run from the merge base and paste both.

The `[alice] applied seq=N` lines are gone. That is intended: they were INFO-level facts, and the
demo's own summary — "transactions witnessed: 4 of 5" — is what proves the claim. Say so in the
commit message.

- [ ] **Step 5: Run the demo with the stream on**

```sh
RUST_LOG=info just demo-layer3-up 2> /tmp/demo-events.log &
sleep 180
pkill -f demo_layer3
just neo4j-layer3-stop
grep -c '"name":"participant"' /tmp/demo-events.log
grep -o '"node":"[a-z]*"' /tmp/demo-events.log | sort -u
```

Expected: the second command prints both participants' node ids and nothing else. This is the
payoff the whole plan is for — three logical nodes in one process, told apart by their spans.
Paste the output.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-participant/src/main.rs crates/altcanton-participant/examples/demo_layer3.rs
git commit -m "feat: build the participant's and the demo's subscribers"
```

---

### Task 5: The view pipeline's gate events

**Files:**
- Modify: `crates/altcanton-view/Cargo.toml`
- Modify: `crates/altcanton-view/src/pipeline.rs:126-195`
- Test: `crates/altcanton-view/tests/pipeline.rs` (modify)

**Interfaces:**
- Consumes: the `participant` span from Task 3. `apply_sequenced` is awaited inside the
  instrumented worker, so these events inherit the node without naming it.
- Produces: the `rejecting` event, whose `gate` field takes exactly one of
  `root_authorization`, `consistency`, `payload`, `duplicate_contract`.

- [ ] **Step 1: Add the dependency**

Add to `[dependencies]` in `crates/altcanton-view/Cargo.toml`:

```toml
tracing = { workspace = true }
```

No `tracing-subscriber`: this crate has no binary.

- [ ] **Step 2: Write the failing test**

Append to `crates/altcanton-view/tests/pipeline.rs`. It reuses that file's `start()` and
`create_tx()` helpers.

```rust
/// Four gates can reject a transaction and the apply loop reports only that one
/// did. Without the `gate` field, finding out which one means reading the reason
/// string, and a reason string is prose that changes. 3d aggregates these
/// verdicts across participants, so which gate fired is the question.
///
/// `with_default` rather than `set_global_default`: it is thread-local, so this
/// test does not disturb the others in this file, which run in parallel.
#[tokio::test]
async fn a_rejection_names_the_gate_that_fired() {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let (_c, store) = start().await;
    let alice = [PartyId("alice".into())];
    // Signed by alice, submitted by bob, witnessed by alice as a signatory. This
    // is `root_unauthorized_is_rejected`'s transaction, driven for its event.
    let mut tx = create_tx("c0", "alice");
    tx.submitters = vec![PartyId("bob".into())];

    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();

    let outcome = {
        let _default = tracing::subscriber::set_default(subscriber);
        apply_sequenced(&store, 0, &tx, &alice).await.unwrap()
    };
    assert!(matches!(outcome, ApplyOutcome::Rejected(_)));

    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    let rejecting: Vec<serde_json::Value> = captured
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|e| e["fields"]["message"] == "rejecting")
        .collect();
    assert_eq!(rejecting.len(), 1, "one gate fires, and it says so once");
    assert_eq!(rejecting[0]["fields"]["gate"], "root_authorization");
    assert_eq!(rejecting[0]["fields"]["seq"], 0);
}
```

Add `tracing-subscriber` and `tracing` to `[dev-dependencies]` in
`crates/altcanton-view/Cargo.toml`. `tracing` is already a real dependency from Step 1, so only
`tracing-subscriber` is new there:

```toml
tracing-subscriber = { workspace = true }
```

`serde_json` is already a real dependency of this crate, so the test reaches it.

- [ ] **Step 3: Run it and watch it fail**

```sh
cargo test -p altcanton-view --test pipeline a_rejection_names_the_gate -- --test-threads=3
```

Expected: FAIL on `rejecting.len()`, left `0`, right `1`.

- [ ] **Step 4: Instrument the pipeline**

In `crates/altcanton-view/src/pipeline.rs`, inside `apply_sequenced`, add an event to each
decision.

After the watermark check (line 134-136):

```rust
    if (seq as i64) <= applied {
        tracing::debug!(seq, applied, "skipped: below the watermark");
        return Ok(ApplyOutcome::Skipped);
    }
```

After the empty-projection check (line 161-164):

```rust
    if witnessed.is_empty() {
        tracing::debug!(seq, "skipped: not witnessed");
        set_applied(store, seq).await?; // record progress even for no-op
        return Ok(ApplyOutcome::Skipped);
    }
    tracing::debug!(seq, witnessed = witnessed.len(), "projected");
```

Then each of the four gates. Root authorization (line 167-170):

```rust
    if let Err(r) = check_root_authorization(tx) {
        tracing::debug!(seq, gate = "root_authorization", reason = %r, "rejecting");
        set_applied(store, seq).await?;
        return Ok(ApplyOutcome::Rejected(format!("{}", r)));
    }
```

Consistency (line 171-174):

```rust
    if let Err(r) = check_consistency_tolerant(tx, &snapshot) {
        tracing::debug!(seq, gate = "consistency", reason = %r, "rejecting");
        set_applied(store, seq).await?;
        return Ok(ApplyOutcome::Rejected(format!("{}", r)));
    }
```

Payloads (line 175-178):

```rust
    if let Err(r) = check_payloads(tx, &witnessed) {
        tracing::debug!(seq, gate = "payload", reason = %r, "rejecting");
        set_applied(store, seq).await?;
        return Ok(ApplyOutcome::Rejected(r));
    }
```

The duplicate-contract gate (line 185-190):

```rust
    for cid in &creates {
        if !matches!(held.contract_info(cid)?.status, ContractStatus::Unknown) {
            let reason = format!("contract {} already exists in this store", cid.0);
            tracing::debug!(seq, gate = "duplicate_contract", reason = %reason, "rejecting");
            set_applied(store, seq).await?;
            return Ok(ApplyOutcome::Rejected(reason));
        }
    }
```

These are DEBUG and the apply loop's `rejected` is WARN. One transaction produces one warning and
one debug line, and neither restates the other's level.

- [ ] **Step 5: Run it and watch it pass**

```sh
cargo test -p altcanton-view --test pipeline a_rejection_names_the_gate -- --test-threads=3
```

Expected: PASS.

- [ ] **Step 6: Prove the assertion discriminates**

Change the `gate` value on the root-authorization arm to `"consistency"`, run the test, and
confirm it goes red on the `gate` assertion rather than passing. Restore it. This is what says the
test reads the gate rather than merely counting an event. Paste the failure.

- [ ] **Step 7: Run the crate's whole suite and the lint**

```sh
cargo test -p altcanton-view -- --test-threads=3
just lint
```

Expected: the existing pipeline tests all pass, plus the new one, and `just lint` exits 0 with
7 warnings.

- [ ] **Step 8: Commit**

```bash
git add crates/altcanton-view/Cargo.toml Cargo.lock crates/altcanton-view/src/pipeline.rs crates/altcanton-view/tests/pipeline.rs
git commit -m "feat: name the gate that rejected a transaction"
```

---

### Task 6: The submission service's span and events

**Files:**
- Modify: `crates/altcanton-participant/src/submission.rs:166-204`
- Test: `crates/altcanton-participant/tests/submission_events.rs` (create)

**Interfaces:**
- Consumes: the `Buffer`, `events` and `with_message` helpers from Task 3's test file, and
  `COUNTER_WASM`, `start_sequencer`, `start_store`, `start_participant` and `create_counter` from
  `tests/apply_loop.rs:18,20,35,134,184`. Copy all eight verbatim.
- Produces: the `submit` span and the `submitted` and `interpretation failed` events.

**This test needs the WASM fixtures.** Run `just build-contracts` first if
`crates/altcanton-execution/tests/fixtures/counter.wasm` is absent.

- [ ] **Step 1: Write the failing test**

Create `crates/altcanton-participant/tests/submission_events.rs`. Copy the six helpers named
above, then:

```rust
//! What one submission says about itself.
//!
//! A request crosses the service, the sequencer and this participant's own apply
//! loop. Sub-project 3d adds the mediator to that path, so the span that ties the
//! four together is what makes a wrong verdict readable.
//!
//! Needs Docker and the WASM fixtures. One test in this file on purpose:
//! `set_global_default` takes effect once per process.

#[tokio::test(flavor = "multi_thread")]
async fn a_submission_carries_its_span_from_the_request_to_the_sequence() {
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut client = start_participant(&addr, store, components).await;

    let response = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest {
            act_as: vec!["alice".to_string()],
            seed: vec![0u8; 32],
            commands: vec![create_counter("alice", 1)],
        })
        .await
        .unwrap()
        .into_inner();

    let events = events(&buffer);

    let submitted = with_message(&events, "submitted");
    assert_eq!(submitted.len(), 1, "one event for the one request");
    assert_eq!(
        submitted[0]["fields"]["seq"], response.sequence,
        "the event's sequence is the one the client was told"
    );
    assert_eq!(submitted[0]["span"]["name"], "submit");
    assert_eq!(submitted[0]["span"]["node"], "p1");
    assert_eq!(
        submitted[0]["span"]["act_as"], "[\"alice\"]",
        "the request's parties belong on the span, because a wrong verdict is read party-first"
    );

    // The same sequence appears on the apply loop's own event, under its own span.
    // That pair is the correlation 3d needs: one submission, two actors, one number.
    let applied = with_message(&events, "applied");
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0]["fields"]["seq"], response.sequence);
    assert_eq!(applied[0]["span"]["name"], "participant");
}
```

The `act_as` assertion compares against a `Debug`-formatted string, because the span records the
`Vec<String>` with `?`. If the recorded shape differs, fix the assertion to match what the code
emits, and say so in the commit message.

- [ ] **Step 2: Run it and watch it fail**

```sh
cargo test -p altcanton-participant --test submission_events
```

Expected: FAIL on `submitted.len()`, left `0`, right `1`.

- [ ] **Step 3: Instrument the service**

In `crates/altcanton-participant/src/submission.rs`, add the import beside the existing `use`
lines:

```rust
use tracing::Instrument;
```

Then replace the body of `submit_commands` (lines 175-207 of the merged file) with:

```rust
        let request = request.into_inner();
        // The span is built from the request's own `act_as`, before validation can
        // reject it: a rejected request is exactly the one whose parties a reader
        // wants to see.
        let span = tracing::info_span!("submit", node = %self.id, act_as = ?request.act_as);
        // `.instrument`, not `span.enter()`. The guard `enter` returns is `!Send` by
        // design, and tonic's generated trait requires a `Send` future, so a guard
        // held across the two awaits below does not compile. That is the language
        // enforcing the rule rather than a style preference.
        async move {
            let hosted: Vec<&str> = self.parties.iter().map(String::as_str).collect();
            let (submitters, seed, commands) = validate_request(request, &hosted)?;

            // `Interpreter` is not `Send`: it holds `Rc<ComponentRegistry>` and
            // `Rc<dyn ContractReader>`. Building it and dropping it with no await in
            // between is what keeps that legal, and `block_in_place` gives that shape.
            // `Neo4jReader::resolve` needs a multi-thread worker thread, which is
            // exactly where tonic serves this.
            let store = self.store.clone();
            let components = self.components.clone();
            let handle = tokio::runtime::Handle::current();
            let txn = tokio::task::block_in_place(move || {
                let reader = Rc::new(Neo4jReader::new(Rc::new(store), handle));
                let interp = Interpreter::new(components)
                    .map_err(|e| Status::failed_precondition(format!("no interpreter: {e:#}")))?
                    .with_reader(reader);
                interp.run_commands(submitters, seed, &commands).map_err(status_of)
            })
            .inspect_err(|status| {
                // `node` is a field as well as the span's, because the span is INFO
                // and this is WARN. At the default level the span is not recorded.
                tracing::warn!(
                    node = %self.id,
                    code = ?status.code(),
                    message = %status.message(),
                    "interpretation failed"
                );
            })?;

            // Subscribe before submitting, and only after interpreting. The race cannot
            // begin until the sequencer holds the transaction, and holding the receiver
            // open across the wasm compile would widen the window in which it can lag.
            // `resubscribe` starts from the channel's current tail, exactly as
            // `Sender::subscribe` does, so this request sees no earlier outcome.
            let mut rx = self.outcomes.resubscribe();
            let mut client = self.sequencer.clone();
            let sequence =
                crate::client::submit(&mut client, self.id.clone(), codec::encode_bytes(&txn))
                    .await
                    .map_err(|e| Status::unavailable(format!("the sequencer refused it: {e}")))?;
            tracing::info!(seq = sequence, "submitted");

            let outcome = wait_for_outcome(&mut rx, sequence).await?;
            Ok(Response::new(response_of(sequence, outcome)))
        }
        .instrument(span)
        .await
```

**The existing comments move into the block unchanged.** The only edits to them are the two new
ones above, and the indentation the block adds. Do not rewrite a line whose meaning did not
change.

`async move` moves `request` and the `&self` reference, not `self` itself, so `self.store`,
`self.parties`, `self.id` and `self.outcomes` all stay reachable inside.

- [ ] **Step 4: Run it and watch it pass**

```sh
cargo test -p altcanton-participant --test submission_events
```

Expected: PASS, `1 passed`.

- [ ] **Step 5: Prove the correlation assertion can fail**

Change `tracing::info!(seq = sequence, "submitted")` to report `sequence + 1`, run the test, and
confirm it goes red on the sequence comparison rather than on the count. Restore it. That is what
says the test checks the number and not merely the event's presence. Paste the failure.

- [ ] **Step 6: Run the crate's whole suite and the lint**

```sh
cargo test -p altcanton-participant
just lint
```

Expected: every existing participant test passes, including `apply_loop.rs`'s four, and
`just lint` exits 0 with 7 warnings.

- [ ] **Step 7: Commit**

```bash
git add crates/altcanton-participant/src/submission.rs crates/altcanton-participant/tests/submission_events.rs
git commit -m "feat: give a submission a span from request to sequence"
```

---

### Task 7: Documentation, the sabotage table, and the follow-ups

**Files:**
- Modify: `CHANGELOG.md`
- Modify: `HANDOVER.md`
- Modify: `CLAUDE.md`

- [ ] **Step 1: Regenerate the sabotage table**

```sh
just sabotage
```

Never edit a cell by hand. Paste the diff.

- [ ] **Step 2: Run all five test groups and record the counts**

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
just test-contracts
```

Sum each group with `grep -oE '^test result: ok\. [0-9]+ passed'`. Never append a command after
the one being measured. Record every count against the commit it was measured at.

Expected deltas against the merge base: the non-Docker workspace group gains 2 (Tasks 1 and 3's
files, plus Task 6's), `altcanton-view` gains 1, and the rest are unchanged. Count them; do not
assume them.

- [ ] **Step 3: Add the CHANGELOG entry**

Under `## [Unreleased]` → `### Added`:

```markdown
- Structured logging on the Layer 3 path (`altcanton-sync`, `altcanton-participant`, `altcanton-view`): the nine `println!`/`eprintln!` calls on the service path become `tracing` events, and each binary builds a JSON subscriber writing newline-delimited events to stderr. `RUST_LOG` selects the level and the default is `warn`, so an unconfigured run reports problems and nothing else; `RUST_LOG=info` turns the stream on. Two spans carry identity — `sequencer` on the synchronizer's actor, and `participant` on a participant's apply loop — which is what makes the Layer 3 demo readable, because it runs the sequencer and both participants as tokio tasks in one process. A submission gets a third span, `submit`, so one request can be followed across the service, the sequencer and the apply loop by its sequence number. Every WARN and every ERROR repeats the node identity as a plain field: the spans are INFO, and an INFO span is not recorded at the default level, so a rejection carrying only a span would not say which node rejected. The view's four reject gates each emit a `gate` field — `root_authorization`, `consistency`, `payload`, `duplicate_contract` — so a reader learns which gate fired without parsing a prose reason. The demo's own narration stays on stdout as `println!`, so `just demo-layer3-up` still reads as a story; its `[alice] applied seq=N` lines are gone, because they were INFO-level facts and the demo's own summary is what proves the claim. Three integration tests capture the real JSON a real subscriber writes and assert on it — one per file, because `set_global_default` takes effect once per process. Two new dependencies, `tracing` and `tracing-subscriber`, both from the tokio project. `altcanton-store` is deliberately untouched: its `commit.rs` is Layer 1's write path and nothing in it runs on the Layer 3 path.
```

- [ ] **Step 4: Add the durable facts to CLAUDE.md**

`CLAUDE.md` holds what stays true. Add to "Working in this repo":

```markdown
- **Logging is `tracing`, and the stream is JSON on stderr.** `RUST_LOG` selects the level and
  the default is `warn`, so an unconfigured run is quiet. Each binary builds its own subscriber
  inline in `main`; there is no shared helper, and the three copies must stay identical.
- **A WARN or an ERROR event repeats the node identity as a field.** The `sequencer`,
  `participant` and `submit` spans are INFO, and an INFO span is not recorded at the default
  level. An event that names its node only through a span is unreadable in the demo, where three
  nodes share one process.
- **A test that captures events sets `set_global_default`, so it gets a file to itself.** That is
  why `sequencer_events.rs`, `apply_events.rs` and `submission_events.rs` each hold one test.
- **The demo's narration is `println!` on stdout, and must stay that way.** The event stream is
  stderr. Mixing them makes `just demo-layer3-up` unreadable.
```

- [ ] **Step 5: Rewrite HANDOVER.md**

Replace "Where things stand" and "What is next" with this branch's state. Include the measured
test counts from Step 2, the commit each was measured at, and the demo's before-and-after
narration from Task 4.

- [ ] **Step 6: File the follow-up issues**

Two, both named in this plan:

1. **`altcanton-store::commit`'s rollback is silent.** `commit.rs:60` discards the rollback's own
   result and returns the original error. Layer 1's write path has no event at all. Out of scope
   here because nothing in it runs on the Layer 3 path.
2. **The three event-test files duplicate their harness helpers.** `tests/common/mod.rs` is the
   idiomatic fix, and it would also absorb the copies already in `apply_loop.rs`, `pipeline.rs`
   and `e2e_multi_participant.rs`.

- [ ] **Step 7: Commit**

```bash
git add CHANGELOG.md HANDOVER.md CLAUDE.md
git commit -m "docs: record the logging decisions that stay true"
```

---

## What this plan deliberately does not cover

Each of these is a conceded gap with a disposition, as this repo requires.

- **The three subscriber blocks have no test.** Decision 3 put them inline in each `main`, and
  there is no function to call. **Disposition:** Task 2 Steps 2 and 3 measure both halves by
  running the real binary — one run with `RUST_LOG=info` proving JSON appears, one with it unset
  proving nothing does. Task 4 Steps 4 and 5 do the same for the demo. The evidence is a pasted
  run, not an assertion.
- **The `skipped`, `projected` and `skipped: below the watermark` events have no assertion.**
  They are DEBUG-level facts on paths the pipeline tests already cover for their outcomes.
  **Disposition:** accepted. They are diagnostics, and a wrong one costs a confused reader rather
  than a wrong verdict.
- **The `apply queue overrun` and `store error` events have no assertion.** `apply_loop.rs`
  already drives both paths, but asserting the event there would need a second global subscriber
  in a file that has none. **Disposition:** accepted for now, and worth revisiting when 3d adds
  its own failure paths to the same loop.
- **`altcanton-store` emits nothing.** **Disposition:** Task 7 Step 6 files it as an issue.
- **`altcanton-execution`'s guest `log` import still writes `[guest] {msg}` to stderr**
  (`host.rs:112`). It is a contract author's own print, not a node's event, and routing it
  through `tracing` would let a guest write at whatever level it liked. **Disposition:** accepted,
  unchanged, deliberate.

---

## Self-Review

**1. Coverage.** Every row of the event table maps to a task, and every task that adds an event
also adds or extends a test, except the rows the section above concedes. The six design decisions
each appear in the code they govern: decision 3 in Tasks 2 and 4, decision 4 in Task 2 Step 3,
decision 5 in Tasks 1, 3 and 6, decision 6 in Task 7's follow-up.

**2. Placeholders.** None. Every code step carries the code, every run step carries the command
and the expected output, and every "watch it fail" step names the assertion that must go red.

**3. Type consistency.** The span names are `sequencer`, `participant` and `submit` in the table,
in the code, and in the assertions. The `participant` span's one field is `node` everywhere. The
`Buffer` type is defined in Task 1 and copied unchanged in Tasks 3 and 6, and the helpers are
`events` and `with_message` in all three. The four `gate` values in Task 5's code are the four
Task 5's interface block lists.

**4. Order.** Task 3 turns two `eprintln!` calls into events, and Task 4 gives the demo the
subscriber that keeps them visible. The gap between them is one commit, inside one branch, and
Task 4 Step 4 is where the demo's output is checked against the merge base.
