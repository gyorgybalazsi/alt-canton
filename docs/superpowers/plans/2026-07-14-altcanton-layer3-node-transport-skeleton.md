# Layer 3 (3a) — Multi-process node + transport skeleton with total-ordered sequencing — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Stand up the Layer 3 multi-process substrate — a synchronizer node and participant nodes as independent gRPC binaries — and prove the sequencer's total-ordered broadcast, with no ledger logic.

**Architecture:** Three new workspace crates. `altcanton-proto` holds the `.proto` wire contract and its `tonic`-generated types. `altcanton-sync` is the synchronizer: a single serialization actor (a `tokio` task owning a monotonic counter + the subscriber set, reached over an mpsc) wrapped in a `tonic` gRPC server + binary. `altcanton-participant` is a gRPC client binary. The core sequencing guarantee (total-order **agreement**, monotonic gap-free assignment, full broadcast, slow-subscriber isolation) is proven deterministically at the actor level, then re-exercised over a real localhost gRPC boundary.

**Tech Stack:** Rust 2024, `tonic` 0.14 (gRPC), `prost` 0.14 + `tonic-prost` (protobuf), `tonic-prost-build` + `protoc-bin-vendored` (build-time codegen), `tokio` (mpsc/oneshot actor), `tokio-stream` (`ReceiverStream`/`TcpListenerStream`).

## Global Constraints

- Rust **edition 2024**, workspace **resolver 3**, **MSRV 1.93** — copied from `Cargo.toml`; do not lower.
- **PRs only; the pilot merges.** Never commit to `main`. Work on branch `feature/layer3-node-transport-skeleton` (already checked out).
- **Stage files explicitly** (`git add <path>`); never `git add -A`/`git add .`.
- **`cargo fmt` is NOT enforced — do not reformat** existing or generated code.
- Commit trailer, EXACTLY: `Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>`.
- **No Neo4j / no Docker in 3a** — all tests are gRPC-over-localhost or pure async unit tests. (Neo4j re-enters at 3b.)
- `payload` is **opaque bytes**; node identity is a **plain string**; delivery is **live-only** (no replay/from-offset). These are settled 3a decisions — do not add persistence, validation, or a store.
- New workspace deps go in `[workspace.dependencies]`; crates reference them with `{ workspace = true }`.
- **`Cargo.lock` is tracked** — adding deps/crates changes it. Stage `Cargo.lock` in every commit that touches a `Cargo.toml` (Tasks 1–5). The `git add` lines below already include it.
- **`CHANGELOG.md` is updated before merge** (Keep-a-Changelog; add under `## [Unreleased]` → `### Added`). Done in Task 6.

**Open points resolved by this plan (flag at review):**
- **protoc provisioning (spec §12.1):** vendored via `protoc-bin-vendored`, `PROTOC` set in `build.rs` → self-contained build, no system `protoc` prerequisite.
- **serialization-point shape (spec §12.2):** an **actor task over an mpsc**, not a `tokio::Mutex`. Single-owner state serializes ordering naturally and is unit-testable without gRPC.
- **slow-subscriber isolation (spec §8 crit 4):** verified deterministically at the **actor level** (Task 2). A wire-level version is intentionally omitted — gRPC flow-control buffering makes "fill exactly N slots" nondeterministic and the test would be flaky. Noted here so the omission is a decision, not a gap.

---

### Task 1: `altcanton-proto` — wire contract + codegen + workspace deps

**Files:**
- Modify: `Cargo.toml` (root — add `[workspace.dependencies]`, extend `tokio` features)
- Create: `crates/altcanton-proto/Cargo.toml`
- Create: `crates/altcanton-proto/build.rs`
- Create: `crates/altcanton-proto/proto/sequencer.proto`
- Create: `crates/altcanton-proto/src/lib.rs`
- Test: `crates/altcanton-proto/tests/generated_types.rs`

**Interfaces:**
- Produces (re-exported from `altcanton_proto`): types `SubmitRequest { sender: String, payload: Vec<u8> }`, `SubmitResponse { sequence: u64 }`, `SubscribeRequest { subscriber: String }`, `SequencedMessage { sequence: u64, sender: String, payload: Vec<u8> }`; the server trait `Sequencer` + `SequencerServer<T>`; the client `SequencerClient<T>`.

- [ ] **Step 1: Add workspace dependencies and extend the `tokio` feature set**

In root `Cargo.toml`, inside `[workspace.dependencies]`, add these lines (leave existing entries untouched), and extend the existing `tokio` line to add the `sync` feature (needed for `mpsc`/`oneshot` in Task 2):

```toml
tokio = { version = "1", features = ["macros", "rt-multi-thread", "sync", "net"] }
tonic = "0.14"
prost = "0.14"
tonic-prost = "0.14"
tonic-prost-build = "0.14"
tokio-stream = { version = "0.1", features = ["net"] }
protoc-bin-vendored = "3"
```

(Replace the existing `tokio = { version = "1", features = ["macros", "rt-multi-thread"] }` line in place with the version above — it adds `sync` for the actor's `mpsc`/`oneshot` and `net` for the tests' `tokio::net::TcpListener`. Append the other six as new lines. `tokio-stream`'s `net` feature is required for `TcpListenerStream`; `protoc-bin-vendored` is on the `3.x` line. These exact versions/features were validated by building a spike before this plan was finalized.)

- [ ] **Step 2: Create the proto crate manifest**

Create `crates/altcanton-proto/Cargo.toml`:

```toml
[package]
name = "altcanton-proto"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
tonic = { workspace = true }
prost = { workspace = true }
tonic-prost = { workspace = true }

[build-dependencies]
tonic-prost-build = { workspace = true }
protoc-bin-vendored = { workspace = true }
```

- [ ] **Step 3: Write the `.proto` contract**

Create `crates/altcanton-proto/proto/sequencer.proto`:

```proto
syntax = "proto3";
package altcanton.sequencer;

// Minimal sequencer: total ordering + live broadcast. Payload is opaque in 3a.
service Sequencer {
  // A participant submits an opaque request payload for global ordering.
  rpc Submit(SubmitRequest) returns (SubmitResponse);
  // A participant subscribes to the totally-ordered delivery stream (live-only).
  rpc Subscribe(SubscribeRequest) returns (stream SequencedMessage);
}

message SubmitRequest    { string sender = 1; bytes payload = 2; }
message SubmitResponse   { uint64 sequence = 1; }
message SubscribeRequest { string subscriber = 1; }
message SequencedMessage { uint64 sequence = 1; string sender = 2; bytes payload = 3; }
```

- [ ] **Step 4: Write `build.rs` with vendored protoc**

Create `crates/altcanton-proto/build.rs`. NOTE: under **edition 2024** `std::env::set_var` is `unsafe` — the `unsafe` block is required and is sound here (build scripts are single-threaded at this point):

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Vendor protoc so `cargo build` needs no system protoc (self-contained on CI).
    // SAFETY: build scripts run single-threaded; no other thread reads the env here.
    unsafe {
        std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    }
    tonic_prost_build::configure()
        .compile_protos(&["proto/sequencer.proto"], &["proto"])?;
    Ok(())
}
```

- [ ] **Step 5: Write `lib.rs` re-exporting the generated types**

Create `crates/altcanton-proto/src/lib.rs`:

```rust
//! The Layer 3 sequencer wire contract (gRPC / prost), generated from
//! `proto/sequencer.proto` at build time. See `altcanton-sync` (server) and
//! `altcanton-participant` (client).

pub mod sequencer {
    tonic::include_proto!("altcanton.sequencer");
}

pub use sequencer::{
    sequencer_client::SequencerClient,
    sequencer_server::{Sequencer, SequencerServer},
    SequencedMessage, SubmitRequest, SubmitResponse, SubscribeRequest,
};
```

- [ ] **Step 6: Write the failing codegen test**

Create `crates/altcanton-proto/tests/generated_types.rs`:

```rust
use altcanton_proto::{SequencedMessage, SubmitRequest};

#[test]
fn generated_types_have_expected_fields() {
    let req = SubmitRequest { sender: "p1".into(), payload: vec![1, 2, 3] };
    assert_eq!(req.sender, "p1");
    assert_eq!(req.payload, vec![1, 2, 3]);

    let msg = SequencedMessage { sequence: 7, sender: "p1".into(), payload: vec![] };
    assert_eq!(msg.sequence, 7);
    assert_eq!(msg.sender, "p1");
}
```

- [ ] **Step 7: Run the test to verify codegen works**

Run: `cargo test -p altcanton-proto`
Expected: PASS. (First run downloads `tonic`/`prost`/`protoc-bin-vendored` and compiles the proto. If it fails with a `PROTOC`/protoc error, the vendored-protoc wiring in `build.rs` is wrong — fix before proceeding. If it fails to resolve a `tonic` feature such as `transport`, do NOT add feature flags; `tonic = "0.14"` default features include what we use.)

- [ ] **Step 8: Commit**

```bash
git add Cargo.toml Cargo.lock crates/altcanton-proto/Cargo.toml crates/altcanton-proto/build.rs crates/altcanton-proto/proto/sequencer.proto crates/altcanton-proto/src/lib.rs crates/altcanton-proto/tests/generated_types.rs
git commit -m "feat(proto): add altcanton-proto sequencer wire contract + tonic codegen"
```

---

### Task 2: `altcanton-sync` — the sequencer serialization actor (no gRPC)

**Files:**
- Create: `crates/altcanton-sync/Cargo.toml`
- Create: `crates/altcanton-sync/src/lib.rs`
- Create: `crates/altcanton-sync/src/sequencer.rs`
- Test: `crates/altcanton-sync/tests/sequencer_core.rs`

**Interfaces:**
- Consumes: `altcanton_proto::SequencedMessage`.
- Produces:
  - `SequencerHandle` (`Clone`) with `SequencerHandle::spawn(sub_capacity: usize) -> SequencerHandle`.
  - `async fn submit(&self, sender: String, payload: Vec<u8>) -> u64` — returns the assigned global sequence.
  - `async fn subscribe(&self, subscriber: String) -> tokio::sync::mpsc::Receiver<SequencedMessage>` — returns **after** the actor has registered the channel (registration-before-response).

- [ ] **Step 1: Write the failing core tests**

Create `crates/altcanton-sync/tests/sequencer_core.rs`. These **three** tests cover success criteria 1–4 at the actor level (deterministically, no gRPC — one test covers both criteria 1 and 3):

```rust
use altcanton_proto::SequencedMessage;
use altcanton_sync::SequencerHandle;

// Criterion 2: monotonic, gap-free; Submit's returned seq == the delivered seq.
#[tokio::test]
async fn monotonic_gap_free_and_delivered_equals_assigned() {
    let h = SequencerHandle::spawn(64);
    let mut rx = h.subscribe("a".into()).await;

    let mut assigned = Vec::new();
    for i in 0..5u8 {
        assigned.push(h.submit("a".into(), vec![i]).await);
    }
    assert_eq!(assigned, vec![0, 1, 2, 3, 4]);

    let mut delivered = Vec::new();
    for _ in 0..5 {
        delivered.push(rx.recv().await.unwrap());
    }
    assert_eq!(
        delivered.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        assigned
    );
    assert_eq!(delivered[3].payload, vec![3]);
}

// Criteria 1 + 3: two subscribers observe the identical total order (agreement),
// and both receive every message (broadcast), under concurrent submits.
#[tokio::test]
async fn two_subscribers_agree_on_total_order() {
    let h = SequencerHandle::spawn(64);
    let mut a = h.subscribe("a".into()).await;
    let mut b = h.subscribe("b".into()).await;

    // Concurrent submits: which lands lower is nondeterministic, but the order
    // chosen must be identical for both subscribers (agreement, not a fixed order).
    let mut tasks = Vec::new();
    for i in 0..10u8 {
        let h = h.clone();
        tasks.push(tokio::spawn(async move { h.submit(format!("s{i}"), vec![i]).await }));
    }
    for t in tasks {
        t.await.unwrap();
    }

    let mut va = Vec::new();
    let mut vb = Vec::new();
    for _ in 0..10 {
        va.push(a.recv().await.unwrap());
    }
    for _ in 0..10 {
        vb.push(b.recv().await.unwrap());
    }

    let key = |m: &SequencedMessage| (m.sequence, m.sender.clone(), m.payload.clone());
    assert_eq!(
        va.iter().map(key).collect::<Vec<_>>(),
        vb.iter().map(key).collect::<Vec<_>>(),
        "both subscribers must observe the identical total order"
    );
    // Gap-free global order: delivered in sequence order, seqs are exactly 0..10.
    assert_eq!(
        va.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        (0..10).collect::<Vec<u64>>()
    );
}

// Criterion 4: a subscriber that stops reading is dropped once its bounded
// channel fills; it does not stall sequencing or delivery to others.
#[tokio::test]
async fn slow_subscriber_dropped_others_proceed() {
    let h = SequencerHandle::spawn(2); // tiny per-subscriber capacity
    let mut slow = h.subscribe("slow".into()).await; // never drained in the loop
    let mut fast = h.subscribe("fast".into()).await;

    // Interleave submit + drain-fast on one task: fast never accumulates (stays
    // subscribed); slow fills its 2 slots then is dropped. Fully deterministic
    // because submit().await returns only after the actor has fanned out.
    for i in 0..10u8 {
        let seq = h.submit("x".into(), vec![i]).await; // must not hang
        assert_eq!(seq, i as u64);
        let m = fast.recv().await.unwrap();
        assert_eq!(m.sequence, i as u64);
    }

    // slow filled at 2 (seq 0,1) then was dropped -> at most 2 buffered.
    let mut n = 0;
    while slow.try_recv().is_ok() {
        n += 1;
    }
    assert_eq!(n, 2, "slow subscriber should hold its 2 buffered msgs then have been dropped");
}
```

- [ ] **Step 2: Create the crate manifest**

Create `crates/altcanton-sync/Cargo.toml` (binary/service added in Task 3; this task is the library core only):

```toml
[package]
name = "altcanton-sync"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-proto = { path = "../altcanton-proto" }
tokio = { workspace = true }

[dev-dependencies]
tokio = { workspace = true }
```

Also create a placeholder `crates/altcanton-sync/src/lib.rs` so the crate has a lib target for the failing test to link against (replaced in Step 5):

```rust
//! placeholder — filled in Step 5
```

- [ ] **Step 3: Run the tests to verify they fail**

Run: `cargo test -p altcanton-sync`
Expected: FAIL to compile — `altcanton_sync::SequencerHandle` does not exist yet (unresolved import).

- [ ] **Step 4: Implement the actor**

Create `crates/altcanton-sync/src/sequencer.rs`:

```rust
//! The single serialization point (spec §6). One `tokio` task owns the
//! monotonic counter and the subscriber set; all submits/subscribes reach it
//! over an mpsc, so there is exactly one global order and every subscriber
//! observes it identically.

use altcanton_proto::SequencedMessage;
use tokio::sync::{mpsc, oneshot};

enum Command {
    Submit {
        sender: String,
        payload: Vec<u8>,
        reply: oneshot::Sender<u64>,
    },
    Subscribe {
        subscriber: String,
        tx: mpsc::Sender<SequencedMessage>,
        ack: oneshot::Sender<()>,
    },
}

struct Subscriber {
    id: String,
    tx: mpsc::Sender<SequencedMessage>,
}

/// Handle to the sequencer actor. Cheap to clone (shares the command channel).
#[derive(Clone)]
pub struct SequencerHandle {
    cmds: mpsc::Sender<Command>,
    sub_capacity: usize,
}

impl SequencerHandle {
    /// Spawn the serialization task. `sub_capacity` bounds each subscriber's
    /// delivery channel — the mechanism for slow-subscriber isolation (§7): a
    /// subscriber whose channel fills is dropped rather than stalling ordering.
    pub fn spawn(sub_capacity: usize) -> SequencerHandle {
        let (cmds, rx) = mpsc::channel(1024);
        tokio::spawn(run(rx));
        SequencerHandle { cmds, sub_capacity }
    }

    /// Submit a payload; resolves to the assigned global sequence number.
    pub async fn submit(&self, sender: String, payload: Vec<u8>) -> u64 {
        let (reply, resp) = oneshot::channel();
        self.cmds
            .send(Command::Submit { sender, payload, reply })
            .await
            .expect("sequencer task alive");
        resp.await.expect("sequencer task replied")
    }

    /// Register a subscriber and return its delivery channel. Returns only
    /// AFTER the actor has registered it (registration-before-response, §6),
    /// so a subsequent submit is guaranteed to be delivered.
    pub async fn subscribe(&self, subscriber: String) -> mpsc::Receiver<SequencedMessage> {
        let (tx, rx) = mpsc::channel(self.sub_capacity);
        let (ack, acked) = oneshot::channel();
        self.cmds
            .send(Command::Subscribe { subscriber, tx, ack })
            .await
            .expect("sequencer task alive");
        acked.await.expect("sequencer task acked");
        rx
    }
}

async fn run(mut rx: mpsc::Receiver<Command>) {
    let mut next: u64 = 0;
    let mut subs: Vec<Subscriber> = Vec::new();
    while let Some(cmd) = rx.recv().await {
        match cmd {
            Command::Subscribe { subscriber, tx, ack } => {
                subs.push(Subscriber { id: subscriber, tx });
                let _ = ack.send(());
            }
            Command::Submit { sender, payload, reply } => {
                let sequence = next;
                next += 1;
                let msg = SequencedMessage { sequence, sender, payload };
                // Fan out in sequence order. `try_send` never blocks the actor:
                // a subscriber whose bounded channel is Full, or that has hung up
                // (Closed), is dropped and logged — it cannot stall the global
                // order (§7). Global assignment stays gap-free regardless.
                subs.retain(|s| match s.tx.try_send(msg.clone()) {
                    Ok(()) => true,
                    Err(_) => {
                        eprintln!("sequencer: dropping subscriber {} (channel full or closed)", s.id);
                        false
                    }
                });
                let _ = reply.send(sequence);
            }
        }
    }
}
```

- [ ] **Step 5: Write `lib.rs` exposing the handle**

Replace the placeholder `crates/altcanton-sync/src/lib.rs` with:

```rust
//! Synchronizer node (3a): the sequencer serialization actor and its gRPC
//! service. No ledger logic — total-ordered broadcast only.

pub mod sequencer;

pub use sequencer::SequencerHandle;
```

- [ ] **Step 6: Run the tests to verify they pass**

Run: `cargo test -p altcanton-sync`
Expected: PASS (3 tests).

- [ ] **Step 7: Commit**

```bash
git add Cargo.lock crates/altcanton-sync/Cargo.toml crates/altcanton-sync/src/lib.rs crates/altcanton-sync/src/sequencer.rs crates/altcanton-sync/tests/sequencer_core.rs
git commit -m "feat(sync): sequencer serialization actor (total order, broadcast, slow-subscriber drop)"
```

---

### Task 3: `altcanton-sync` — gRPC service, CLI config, and binary

**Files:**
- Modify: `crates/altcanton-sync/Cargo.toml` (add `tonic`, `tokio-stream`, `[[bin]]`)
- Create: `crates/altcanton-sync/src/config.rs`
- Create: `crates/altcanton-sync/src/service.rs`
- Modify: `crates/altcanton-sync/src/lib.rs` (export `config`, `service`)
- Create: `crates/altcanton-sync/src/main.rs`
- Test: `crates/altcanton-sync/tests/config.rs`
- Test: `crates/altcanton-sync/tests/wire_smoke.rs`

**Interfaces:**
- Consumes: `SequencerHandle` (Task 2); `altcanton_proto::{Sequencer, SequencerServer, SequencerClient, SubmitRequest, SubmitResponse, SubscribeRequest, SequencedMessage}`.
- Produces:
  - `SyncConfig { listen: String }` with `SyncConfig::parse<I: IntoIterator<Item = String>>(args: I) -> Result<SyncConfig, String>` (parses `--listen <addr>`).
  - `SequencerService` with `SequencerService::new(handle: SequencerHandle) -> Self`, implementing the `Sequencer` gRPC trait.
  - Binary `altcanton-sync` (`--listen <addr>`).

- [ ] **Step 1: Write the failing config test**

Create `crates/altcanton-sync/tests/config.rs`:

```rust
use altcanton_sync::SyncConfig;

#[test]
fn parses_listen() {
    let c = SyncConfig::parse(["--listen", "127.0.0.1:50051"].into_iter().map(String::from)).unwrap();
    assert_eq!(c.listen, "127.0.0.1:50051");
}

#[test]
fn missing_listen_errors() {
    assert!(SyncConfig::parse(std::iter::empty::<String>()).is_err());
}

#[test]
fn unknown_arg_errors() {
    let err = SyncConfig::parse(["--nope", "x"].into_iter().map(String::from)).unwrap_err();
    assert!(err.contains("--nope"));
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cargo test -p altcanton-sync --test config`
Expected: FAIL to compile — `SyncConfig` does not exist.

- [ ] **Step 3: Implement the config parser**

Create `crates/altcanton-sync/src/config.rs`:

```rust
//! Minimal CLI config for the synchronizer binary (spec §5): `--listen <addr>`,
//! where `<addr>` is a bare `host:port` (parsed as a `SocketAddr` by the binary).
//! Note the asymmetry with the participant's `--synchronizer`, which is an
//! `http://host:port` URI (a tonic client endpoint).

#[derive(Debug)]
pub struct SyncConfig {
    pub listen: String,
}

impl SyncConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<SyncConfig, String> {
        let mut listen = None;
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--listen" => listen = Some(it.next().ok_or("--listen needs a value")?),
                other => return Err(format!("unexpected arg: {other}")),
            }
        }
        Ok(SyncConfig { listen: listen.ok_or("--listen is required")? })
    }
}
```

- [ ] **Step 4: Add `tonic` + `tokio-stream` deps**

Edit `crates/altcanton-sync/Cargo.toml` to add `tonic` and `tokio-stream` under `[dependencies]`. Do NOT add the `[[bin]]` section yet — it is added in Step 8 alongside `main.rs`, because a declared `[[bin]]` whose `src/main.rs` is missing makes every `cargo` command in the package fail. Manifest after this step:

```toml
[package]
name = "altcanton-sync"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-proto = { path = "../altcanton-proto" }
tokio = { workspace = true }
tonic = { workspace = true }
tokio-stream = { workspace = true }

[dev-dependencies]
tokio = { workspace = true }
```

- [ ] **Step 5: Implement the gRPC service**

Create `crates/altcanton-sync/src/service.rs`:

```rust
//! The `tonic` server adapter: translates the gRPC `Sequencer` service onto
//! the sequencer actor (`SequencerHandle`). Registration-before-response holds
//! because `subscribe` awaits the actor's ack before returning the stream.

use std::pin::Pin;

use altcanton_proto::{
    Sequencer, SequencedMessage, SubmitRequest, SubmitResponse, SubscribeRequest,
};
use tokio_stream::{wrappers::ReceiverStream, Stream, StreamExt};
use tonic::{Request, Response, Status};

use crate::sequencer::SequencerHandle;

pub struct SequencerService {
    handle: SequencerHandle,
}

impl SequencerService {
    pub fn new(handle: SequencerHandle) -> Self {
        Self { handle }
    }
}

#[tonic::async_trait]
impl Sequencer for SequencerService {
    type SubscribeStream = Pin<Box<dyn Stream<Item = Result<SequencedMessage, Status>> + Send>>;

    async fn submit(
        &self,
        request: Request<SubmitRequest>,
    ) -> Result<Response<SubmitResponse>, Status> {
        let req = request.into_inner();
        let sequence = self.handle.submit(req.sender, req.payload).await;
        Ok(Response::new(SubmitResponse { sequence }))
    }

    async fn subscribe(
        &self,
        request: Request<SubscribeRequest>,
    ) -> Result<Response<Self::SubscribeStream>, Status> {
        let req = request.into_inner();
        // Awaits actor registration before returning -> the client's Subscribe
        // call resolves only once it is guaranteed to receive later submits.
        let rx = self.handle.subscribe(req.subscriber).await;
        let stream = ReceiverStream::new(rx).map(Ok::<_, Status>);
        Ok(Response::new(Box::pin(stream)))
    }
}
```

- [ ] **Step 6: Export `config` and `service` from `lib.rs`**

Edit `crates/altcanton-sync/src/lib.rs` to its final form:

```rust
//! Synchronizer node (3a): the sequencer serialization actor and its gRPC
//! service. No ledger logic — total-ordered broadcast only.

pub mod config;
pub mod sequencer;
pub mod service;

pub use config::SyncConfig;
pub use sequencer::SequencerHandle;
pub use service::SequencerService;
```

- [ ] **Step 7: Run the config test to verify it passes**

Run: `cargo test -p altcanton-sync --test config`
Expected: PASS (3 tests).

- [ ] **Step 8: Write the binary and declare it in the manifest**

First add the `[[bin]]` section to `crates/altcanton-sync/Cargo.toml` (place it between `[dependencies]` and `[dev-dependencies]`):

```toml
[[bin]]
name = "altcanton-sync"
path = "src/main.rs"
```

Then create `crates/altcanton-sync/src/main.rs`:

```rust
use altcanton_proto::SequencerServer;
use altcanton_sync::{SequencerHandle, SequencerService, SyncConfig};
use tonic::transport::Server;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = SyncConfig::parse(std::env::args().skip(1))?;
    let addr = cfg.listen.parse()?;
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle);
    println!("synchronizer: sequencer listening on {}", cfg.listen);
    Server::builder()
        .add_service(SequencerServer::new(svc))
        .serve(addr)
        .await?;
    Ok(())
}
```

- [ ] **Step 9: Write the failing wire smoke test**

Create `crates/altcanton-sync/tests/wire_smoke.rs` — one real gRPC client over localhost, subscribe-then-submit-then-receive (proves the service is wired through the actual wire contract, criterion 5 in miniature):

```rust
use altcanton_proto::{SequencerClient, SequencerServer, SubmitRequest, SubscribeRequest};
use altcanton_sync::{SequencerHandle, SequencerService};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

async fn start_server() -> String {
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

#[tokio::test]
async fn submit_then_receive_over_grpc() {
    let addr = start_server().await;
    let mut client = SequencerClient::connect(addr).await.unwrap();

    // Subscribe first (live-only); registration-before-response makes this
    // race-free. `into_inner()` drops the borrow of `client`, so the subsequent
    // `submit` on the same client needs no clone.
    let mut stream = client
        .subscribe(SubscribeRequest { subscriber: "p1".into() })
        .await
        .unwrap()
        .into_inner();

    let resp = client
        .submit(SubmitRequest { sender: "p1".into(), payload: vec![9] })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.sequence, 0);

    let msg = stream.message().await.unwrap().unwrap();
    assert_eq!(msg.sequence, 0);
    assert_eq!(msg.sender, "p1");
    assert_eq!(msg.payload, vec![9]);
}
```

- [ ] **Step 10: Run the whole crate's tests**

Run: `cargo test -p altcanton-sync`
Expected: PASS (3 core + 3 config + 1 wire smoke = 7 tests). Also confirm the binary builds: `cargo build -p altcanton-sync`.

- [ ] **Step 11: Commit**

```bash
git add Cargo.lock crates/altcanton-sync/Cargo.toml crates/altcanton-sync/src/config.rs crates/altcanton-sync/src/service.rs crates/altcanton-sync/src/lib.rs crates/altcanton-sync/src/main.rs crates/altcanton-sync/tests/config.rs crates/altcanton-sync/tests/wire_smoke.rs
git commit -m "feat(sync): gRPC Sequencer service, --listen CLI, and synchronizer binary"
```

---

### Task 4: `altcanton-participant` — client lib + binary

**Files:**
- Create: `crates/altcanton-participant/Cargo.toml`
- Create: `crates/altcanton-participant/src/lib.rs`
- Create: `crates/altcanton-participant/src/config.rs`
- Create: `crates/altcanton-participant/src/client.rs`
- Create: `crates/altcanton-participant/src/main.rs`
- Test: `crates/altcanton-participant/tests/config.rs`

**Interfaces:**
- Consumes: `altcanton_proto::{SequencerClient, SubscribeRequest}`.
- Produces:
  - `config::ParticipantConfig { id: String, parties: Vec<String>, synchronizer: String }` with `ParticipantConfig::parse<I: IntoIterator<Item = String>>(args: I) -> Result<ParticipantConfig, String>` (parses `--id`, `--parties p1,p2`, `--synchronizer <addr>`).
  - `async fn client::connect(addr: String) -> Result<SequencerClient<tonic::transport::Channel>, tonic::transport::Error>`.
  - Binary `altcanton-participant` (`--id <id> --parties <p1,p2,...> --synchronizer <addr>`).

- [ ] **Step 1: Write the failing config test**

Create `crates/altcanton-participant/tests/config.rs`:

```rust
use altcanton_participant::config::ParticipantConfig;

#[test]
fn parses_full_participant_args() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--parties", "alice,bob", "--synchronizer", "http://127.0.0.1:50051"]
            .into_iter()
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.id, "p1");
    assert_eq!(cfg.parties, vec!["alice".to_string(), "bob".to_string()]);
    assert_eq!(cfg.synchronizer, "http://127.0.0.1:50051");
}

#[test]
fn missing_id_is_error() {
    let err = ParticipantConfig::parse(
        ["--synchronizer", "http://x"].into_iter().map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("--id"));
}

#[test]
fn parties_optional_and_empty_ok() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://x"].into_iter().map(String::from),
    )
    .unwrap();
    assert!(cfg.parties.is_empty());
}
```

- [ ] **Step 2: Create the crate manifest**

Create `crates/altcanton-participant/Cargo.toml` (no `[[bin]]` yet — added in Step 8 with `main.rs`, since a declared `[[bin]]` with a missing `src/main.rs` breaks every `cargo` command in the package):

```toml
[package]
name = "altcanton-participant"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-proto = { path = "../altcanton-proto" }
tokio = { workspace = true }
tonic = { workspace = true }
```

Also create a placeholder `crates/altcanton-participant/src/lib.rs` so the crate has a lib target for the failing test to link against (replaced in Step 6):

```rust
//! placeholder — filled in Step 6
```

- [ ] **Step 3: Run the test to verify it fails**

Run: `cargo test -p altcanton-participant --test config`
Expected: FAIL to compile — `ParticipantConfig` does not exist.

- [ ] **Step 4: Implement the config parser**

Create `crates/altcanton-participant/src/config.rs`:

```rust
//! Minimal CLI config for the participant binary (spec §5):
//! `--id <node-id> --parties <p1,p2,...> --synchronizer <addr>`, where `<addr>`
//! is an `http://host:port` URI (a tonic client endpoint — note this differs
//! from the synchronizer's bare-`host:port` `--listen`).
//! `--parties` is carried for node identity/wiring but unused by 3a logic, so
//! it is treated as **optional** here (defaults to empty); it becomes
//! load-bearing in 3b/3d.

#[derive(Debug)]
pub struct ParticipantConfig {
    pub id: String,
    pub parties: Vec<String>,
    pub synchronizer: String,
}

impl ParticipantConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<ParticipantConfig, String> {
        let mut id = None;
        let mut parties: Option<Vec<String>> = None;
        let mut synchronizer = None;
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--id" => id = Some(it.next().ok_or("--id needs a value")?),
                "--parties" => {
                    let raw = it.next().ok_or("--parties needs a value")?;
                    parties = Some(
                        raw.split(',')
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .collect(),
                    );
                }
                "--synchronizer" => synchronizer = Some(it.next().ok_or("--synchronizer needs a value")?),
                other => return Err(format!("unexpected arg: {other}")),
            }
        }
        Ok(ParticipantConfig {
            id: id.ok_or("--id is required")?,
            parties: parties.unwrap_or_default(),
            synchronizer: synchronizer.ok_or("--synchronizer is required")?,
        })
    }
}
```

- [ ] **Step 5: Implement the client helper**

Create `crates/altcanton-participant/src/client.rs`:

```rust
//! gRPC client helpers. In 3a the participant is a pure transport client: it
//! connects, subscribes, and logs the ordered stream (no store, no validation).

use altcanton_proto::SequencerClient;
use tonic::transport::Channel;

/// Connect to the synchronizer at `addr` (e.g. "http://127.0.0.1:50051").
pub async fn connect(addr: String) -> Result<SequencerClient<Channel>, tonic::transport::Error> {
    SequencerClient::connect(addr).await
}
```

- [ ] **Step 6: Write `lib.rs`**

Replace the placeholder `crates/altcanton-participant/src/lib.rs` with:

```rust
//! Participant node (3a): a pure gRPC transport client to the synchronizer.

pub mod client;
pub mod config;
```

- [ ] **Step 7: Run the config test to verify it passes**

Run: `cargo test -p altcanton-participant --test config`
Expected: PASS (3 tests).

- [ ] **Step 8: Write the binary and declare it in the manifest**

First add the `[[bin]]` section to `crates/altcanton-participant/Cargo.toml` (after `[dependencies]`):

```toml
[[bin]]
name = "altcanton-participant"
path = "src/main.rs"
```

Then create `crates/altcanton-participant/src/main.rs`:

```rust
use altcanton_participant::client;
use altcanton_participant::config::ParticipantConfig;
use altcanton_proto::SubscribeRequest;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ParticipantConfig::parse(std::env::args().skip(1))?;
    println!(
        "participant {} (parties: {:?}) connecting to {}",
        cfg.id, cfg.parties, cfg.synchronizer
    );
    let mut c = client::connect(cfg.synchronizer.clone()).await?;
    let mut stream = c
        .subscribe(SubscribeRequest { subscriber: cfg.id.clone() })
        .await?
        .into_inner();
    while let Some(m) = stream.message().await? {
        println!(
            "[{}] seq={} sender={} bytes={}",
            cfg.id,
            m.sequence,
            m.sender,
            m.payload.len()
        );
    }
    Ok(())
}
```

- [ ] **Step 9: Verify both binaries build (criterion 6)**

Run: `cargo build --bin altcanton-sync --bin altcanton-participant`
Expected: both binaries compile.

- [ ] **Step 10: Commit**

```bash
git add Cargo.lock crates/altcanton-participant/Cargo.toml crates/altcanton-participant/src/lib.rs crates/altcanton-participant/src/config.rs crates/altcanton-participant/src/client.rs crates/altcanton-participant/src/main.rs crates/altcanton-participant/tests/config.rs
git commit -m "feat(participant): gRPC client lib + participant binary with CLI config"
```

---

### Task 5: End-to-end gRPC integration test — total-order agreement over the wire

**Files:**
- Modify: `crates/altcanton-sync/Cargo.toml` (add `altcanton-participant` as a dev-dependency)
- Test: `crates/altcanton-sync/tests/sequencing_grpc.rs`

**Interfaces:**
- Consumes: `altcanton_proto::{SequencerClient, SequencerServer, SubmitRequest, SubscribeRequest, SequencedMessage}`; `altcanton_sync::{SequencerHandle, SequencerService}`; `altcanton_participant::client` (to exercise the participant client path over the wire).

This is the criterion-1/2/3/5 end-to-end proof: server + two real gRPC subscriber clients + a submitter client, all over localhost, both subscribers observing the identical total order. (Criterion 4 is proven deterministically in Task 2; a wire version would be flaky — see the Global Constraints note.)

Note: the 6 submits below are **sequential** from one client, so the global order is fully determined (0..6) and this test asserts *agreement + gap-freeness over the wire*. Genuine *concurrent-arrival* agreement (where the chosen order is nondeterministic but must still match across subscribers) is proven at the actor level in Task 2's `two_subscribers_agree_on_total_order`; the same single serialization actor backs both the actor and gRPC paths, so the wire test need not re-prove concurrency.

- [ ] **Step 1: Add the dev-dependency**

Edit `crates/altcanton-sync/Cargo.toml`, adding to `[dev-dependencies]` (no cycle: `altcanton-participant` depends only on `altcanton-proto`):

```toml
[dev-dependencies]
tokio = { workspace = true }
altcanton-participant = { path = "../altcanton-participant" }
```

- [ ] **Step 2: Write the failing integration test**

Create `crates/altcanton-sync/tests/sequencing_grpc.rs`:

```rust
use altcanton_participant::client as participant;
use altcanton_proto::{
    SequencedMessage, SequencerClient, SequencerServer, SubmitRequest, SubscribeRequest,
};
use altcanton_sync::{SequencerHandle, SequencerService};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

async fn start_server() -> String {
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

#[tokio::test]
async fn two_subscribers_observe_identical_order_over_grpc() {
    let addr = start_server().await;

    // Subscriber A via the generated client; subscriber B via the participant
    // crate's connect (so the participant client path is exercised over the wire).
    let mut ca = SequencerClient::connect(addr.clone()).await.unwrap();
    let mut cb = participant::connect(addr.clone()).await.unwrap();

    // Both subscribe BEFORE any submit (live-only). Registration-before-response
    // guarantees each Subscribe call returns only once registered, so no submit
    // is missed.
    let mut a = ca
        .subscribe(SubscribeRequest { subscriber: "A".into() })
        .await
        .unwrap()
        .into_inner();
    let mut b = cb
        .subscribe(SubscribeRequest { subscriber: "B".into() })
        .await
        .unwrap()
        .into_inner();

    // Submit 6 messages from a separate client.
    let mut cs = SequencerClient::connect(addr.clone()).await.unwrap();
    for i in 0..6u8 {
        let resp = cs
            .submit(SubmitRequest { sender: "S".into(), payload: vec![i] })
            .await
            .unwrap()
            .into_inner();
        assert_eq!(resp.sequence, i as u64); // criterion 2: monotonic gap-free
    }

    // Drain 6 from each subscriber.
    let mut va = Vec::new();
    let mut vb = Vec::new();
    for _ in 0..6 {
        va.push(a.message().await.unwrap().unwrap());
    }
    for _ in 0..6 {
        vb.push(b.message().await.unwrap().unwrap());
    }

    // Criterion 1: both subscribers observe the identical total order (agreement).
    let key = |m: &SequencedMessage| (m.sequence, m.sender.clone(), m.payload.clone());
    assert_eq!(
        va.iter().map(key).collect::<Vec<_>>(),
        vb.iter().map(key).collect::<Vec<_>>(),
        "both subscribers must observe the identical total order"
    );
    // Criteria 2 + 3: gap-free 0..6, every submission delivered to every subscriber.
    assert_eq!(
        va.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        (0..6).collect::<Vec<u64>>()
    );
}
```

- [ ] **Step 3: Run the integration test**

Run: `cargo test -p altcanton-sync --test sequencing_grpc`
Expected: PASS (1 test). If it hangs, the likely cause is a subscribe/submit ordering bug (a submit racing ahead of registration) — verify `SequencerService::subscribe` awaits `handle.subscribe(...)` before returning.

- [ ] **Step 4: Run the 3a crates' tests (and, if Docker is up, the full suite)**

Run the three 3a crates — none need Docker:

Run: `cargo test -p altcanton-proto -p altcanton-sync -p altcanton-participant`
Expected: PASS (1 proto codegen + 3 core + 3 sync-config + 1 wire smoke + 1 sequencing_grpc + 3 participant-config = 12 tests).

Then confirm the workspace still builds (cheap, no Docker):

Run: `cargo build --workspace`
Expected: builds clean.

Do NOT rely on a bare `cargo test --workspace` as a pass/fail gate here: the pre-existing `altcanton-store`/`altcanton-ledger`/`altcanton-execution` integration tests need Neo4j via Docker and `-- --test-threads=1` (per the Layer 1–2 workflow) and will fail spuriously without them. 3a adds no Neo4j path, so those tests are unaffected by this work; run the full suite the Docker way only if you want a regression check.

- [ ] **Step 5: Commit**

```bash
git add Cargo.lock crates/altcanton-sync/Cargo.toml crates/altcanton-sync/tests/sequencing_grpc.rs
git commit -m "test(sync): end-to-end gRPC total-order agreement across two subscribers"
```

---

### Task 6: Charter update (`CLAUDE.md`, spec §10) + CHANGELOG entry

**Files:**
- Modify: `CLAUDE.md` (Project Goal section)
- Modify: `CHANGELOG.md` (`## [Unreleased]` → `### Added`)

**Interfaces:** none (documentation only).

- [ ] **Step 1: Update the stale project-goal sentence**

In `CLAUDE.md`, in the **Project Goal** section, replace the sentence:

> This project re-implements that model rather than the full Canton protocol/networking stack.

with:

> This project re-implements that model. From Layer 3 onward it runs as **independent OS processes** — participant nodes and a synchronizer — communicating over a **real gRPC transport**; that transport is deliberately minimal and local (plaintext localhost, no TLS/auth/service-discovery/production hardening). The focus remains the Canton **ledger model**, not a production networking stack.

(This is the wording proposed by the 3a spec §10; adjust only if the pilot prefers different phrasing at the review gate.)

- [ ] **Step 2: Add a CHANGELOG entry**

In `CHANGELOG.md`, append this bullet at the end of the `## [Unreleased]` → `### Added` list (match the existing per-layer bullet style):

```markdown
- Layer 3 (3a) multi-process node + transport skeleton (`altcanton-proto`, `altcanton-sync`, `altcanton-participant`): the synchronizer and participants now run as independent gRPC binaries (tonic/prost, plaintext localhost — the project's first networking stack). Introduces the `Sequencer` service — `Submit` assigns a strictly-increasing, gap-free global sequence and `Subscribe` streams the totally-ordered broadcast — backed by a single serialization actor (monotonic counter + subscriber set over an mpsc). Guarantees total-order *agreement* (every subscriber observes the identical order), registration-before-response (race-free subscribe-then-submit), live-only delivery, and slow-subscriber isolation (a subscriber whose bounded channel fills is dropped without stalling ordering). No ledger logic, per-participant storage, or persistence yet (3b+); `payload` is opaque bytes.
```

- [ ] **Step 3: Commit**

```bash
git add CLAUDE.md CHANGELOG.md
git commit -m "docs: charter + changelog for Layer 3 independent-process gRPC topology"
```

---

## Self-Review

**Spec coverage:**
- §4 wire contract → Task 1 (`sequencer.proto`, generated types). ✓
- §5 three crates (`altcanton-proto` lib; `altcanton-sync` lib+bin; `altcanton-participant` lib+bin) → Tasks 1–4. ✓
- §5 "no store seam" → honored; no storage abstraction introduced anywhere. ✓
- §5 CLI config (`--listen`; `--id/--parties/--synchronizer`) → Tasks 3, 4. ✓
- §6 total-order agreement, monotonic gap-free, broadcast, registration-before-response, live-only → Task 2 (core) + Task 5 (wire). ✓
- §7 slow-subscriber isolation → Task 2 (`slow_subscriber_dropped_others_proceed`). ✓
- §8 success criteria 1–6 → crit 1/3 Task 2+5; crit 2 Task 2+3+5; crit 4 Task 2; crit 5 Task 3+5; crit 6 Task 4 step 9. ✓
- §9 deps (`tonic`/`prost`/`tonic-prost`/build-dep) + self-contained protoc → Task 1. ✓
- §10 charter update → Task 6. ✓
- §11 non-goals → nothing in the plan adds validation/commit/mediator/persistence/store. ✓
- §12 open points → resolved in Global Constraints (protoc vendored; actor over mpsc; live-only; string identity). ✓

**Placeholder scan:** No TBD/TODO/"handle edge cases"/"tests for the above" — every code and test step contains complete code. ✓

**Type consistency:** `SequencerHandle::{spawn, submit, subscribe}`, `SequencerService::new`, `SyncConfig::parse`/`.listen`, `ParticipantConfig::parse`/`.id`/`.parties`/`.synchronizer`, `client::connect`, and the proto types/`SequencerServer`/`SequencerClient` are used with identical names/signatures across Tasks 1–6. Actor delivers `SequencedMessage`; the gRPC layer maps to `Result<SequencedMessage, Status>` at exactly one place (`service.rs`). ✓
