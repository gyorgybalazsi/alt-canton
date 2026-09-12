# Solana Ordering, Branch One: the `Orderer` Trait — Implementation Plan

**Goal:** every submit in the project goes through one `Orderer` trait, and the two loops that
submit no longer wait for an order inline.
**Architecture:** a new crate, `altcanton-chain`, holds the trait, its error type and its
implementation for the synchronizer's gRPC client. `altcanton-sync` implements it for
`SequencerHandle`, and the mediator and the participant take a generic `O: Orderer`. The mediator
orders each verdict in a task it watches and stops when one fails; the apply loop hands each
confirmation response to a task.
**Spec:** `docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`, the first of
the three branches its open questions name.
**Execution:** relay — five tasks, and each one consumes a signature the one before it produces.

**Every code block below was compiled and run in a spike, at base `653ac77`, on 2026-09-12.** The
spike ran in a throwaway worktree, and none of its code was kept. Its measurements are here: the
failure output each sabotage printed, the six groups' counts, and three compile facts the design
did not know. A block quoted from the spike is marked as measured.

**Every task's end state was also compiled on its own.** The spike ran only the final tree, so a
replay rebuilt the tree as it stands after Tasks 1, 2, 3 and 4 and ran
`cargo check --workspace --all-targets` on each. All four exited 0 with no warning. Two blocks
exist only in those intermediate states, and each is marked "compiled in the replay": Task 2's
temporary `expect` in the mediator, and Task 4's inline submit in the apply loop.

---

## Scope of this branch

The design splits the work into three branches and says the first "takes the `Orderer` trait and
proves the existing suite unchanged". That sentence does not fix the boundary, so this plan draws
it. **The boundary is the author's decision, taken while the pilot was away, and it waits for the
pilot's review.**

**In this branch:**

- The `Orderer` trait, `OrderError`, and the gRPC client's implementation (Task 1).
- `SequencerHandle::submit` widened to a `Result`, its trait implementation, and every call site
  (Task 2).
- The mediator through `Orderer`, with decision 9 and the stop on a failed verdict (Task 3).
- The participant's three submit paths through `Orderer` (Task 4).
- Decision 9 for the apply loop (Task 5).

**Not in this branch, and where each item goes:**

- `apply_stream` accepting a `Stream` rather than `tonic::Streaming`. Branch three, beside the
  chain reader that needs it. Decision 8 keeps reading outside the trait.
- `--ordering`, `--rpc-url` and the other new flags, and `--synchronizer` becoming optional. Branch
  three.
- The emptiness guards on `--id` and `--mediator`. Branch two, which the design puts "in the same
  commit as the batch module".

---

## Decisions this plan takes

The design leaves four choices open for this branch. The pilot was away when the plan was written,
so each one is the author's. Each names its alternative.

1. **Decision 9 runs one task per submission, not one serial submitter per loop.** The mediator
   holds its tasks in a `JoinSet` that its `select!` watches; the apply loop spawns each response
   and logs a failure, as it logs one today. **The alternative** is one long-lived submitter task
   per loop, fed by a queue. It keeps each loop's submissions in the order the loop issued them.
   It also puts every later submission behind a stuck one, which moves the harm decision 9 removes
   rather than removing it. `the_mediator_keeps_its_loop_while_a_verdict_is_ordering` would fail
   against it.
   **What this costs:** two verdicts that settle in one iteration may take their sequences in
   either order. The design gives no rule that orders verdicts for different roots, and every
   existing test passed under it (522 and 100, below).
2. **The mediator waits for verdicts still ordering when its inbox closes.** The alternative
   returns at the close and drops them, which reports a clean stop over a verdict that may be
   failing.
3. **`altcanton_participant::client::submit` is deleted.** Every caller now orders through the
   trait, so the helper would be a second copy of the gRPC implementation. Its four remaining
   callers, all tests, call `altcanton_chain::Orderer::submit`.
4. **`SequencerHandle::submit` maps a stopped actor to `OrderError::SequencerStopped` instead of
   panicking.** The design widens the signature and names no error, and a `Result` whose `Err`
   arm is a panic would be a `Result` in name only. `subscribe` keeps its two `expect`s, because
   nothing here changes it.

---

## Global Constraints

### From the design, verbatim

The design says: "The plan copies this section verbatim, so a vague line here is a vague line in
every task." Most of these lines govern branches two and three.

- **The workspace keeps rustc 1.98.1.** `rust-toolchain.toml` does not change. PR #127 moved the
  pin from 1.97.1 on 2026-09-12 and rebuilt the six `.wasm` fixtures with it, so this piece starts
  from a tree whose pin and artifacts agree.
- **The program uses `anchor-lang` 1.2.0**, with `anchor-cli` 1.2.0 installed by
  `avm install 1.2.0` and recorded as `[toolchain] anchor_version = "1.2.0"` in `Anchor.toml`.
- **The program compiles with platform-tools v1.57, which is Rust 1.95.0.** The program manifest
  pins it as `[package.metadata.solana] tools-version = "v1.57"`, and `anchor build` defaults to
  the same value.
- **The program also depends on `solana-instructions-sysvar` 3, `solana-sdk-ids` 3 and
  `solana-instruction` 3 with its `syscalls` feature**, at the majors `anchor-lang` 1.2.0 pins.
  The third crate holds `TRANSACTION_LEVEL_STACK_HEIGHT` at its root and `get_stack_height` behind
  that feature. The program's third `order` rule, which bans CPI, reads both. An earlier draft
  named only the first two crates.
- **Anchor's `solana_program` re-export does not carry the instructions-sysvar items, which an
  earlier draft assumed it did.** Its `sysvar::instructions` module holds only
  `BorrowedAccountMeta`, `BorrowedInstruction` and `construct_instructions_data`, with no `ID` and
  no introspection, and there is no `ed25519_program` module at all. Measured by compiling,
  2026-09-12. Nothing here was measured about `solana-instruction`'s own items.
- **The chain is Agave v4.2.2**, installed from `https://release.anza.xyz/v4.2.2/install`. The
  macOS asset is `solana-release-aarch64-apple-darwin.tar.bz2`.
- **The workspace never depends on `anchor-lang` or `anchor-client`.** `anchor-client` 1.2.0
  requires `solana-rpc-client ^3.0.14`, which is a third release train. This workspace's client
  pins that same crate to 4.2.2, so the two cannot meet.
- **The off-chain client uses `solana-client` 4.2.2**, which Solana's own client documentation
  names. That crate pins `solana-rpc-client` and `solana-rpc-client-api` to exactly 4.2.2, and it
  requires `solana-commitment-config` ^3.1.1, `solana-keypair` ^3.1.2, `solana-message` 4.2.x,
  `solana-pubkey` 4.2.x, `solana-signature` 3.4.x, `solana-signer` ^3.0.1, `solana-transaction`
  4.1.x and `solana-transaction-error` 3.3.x. **The umbrella owns that set**, so nothing here
  assembles ten crates by hand.
- **The client tracks the crates Agave pins, not the highest version number.** Agave is what this
  code talks to, and its manifest is the compatibility statement. Measured on 2026-09-12: Agave
  v4.2.2, the 4.3.0-rc.1 candidate and `master` all pin the 4.x majors of `solana-message`,
  `solana-transaction` and `solana-program`. The `solana-sdk` umbrella at 5.0.0 runs on a separate
  release train and requires the 5.x majors, which no published client or LiteSVM accepts.
- **The program's own tests use `litesvm` 0.16.0 with its `precompiles` feature.** Without that
  feature LiteSVM registers no Ed25519SigVerify program, and every transaction carrying a receipt
  fails `InvalidProgramForExecution` before any program of ours runs. Measured 2026-09-12.
- **`anchor-lang` 1.2.0 and `litesvm` 0.16.0 do NOT share a release train**, and an earlier draft
  of this document said they did. `cargo tree -d` reports two majors of `solana-address` (1.1.0 and
  2.6.1), of `solana-instructions-sysvar` (3.0.1 and 4.0.0) and of `solana-pubkey` (3.0.0 and
  4.2.1). The graph resolves, so the crates coexist, but their address types are distinct. **A test
  therefore builds instruction bytes by hand**, exactly as the production client does, rather than
  sharing a typed encoder with the program.
- **The workspace does not take `solana-sdk` 5.0.0.** The SDK is a separate release train from
  Agave's client crates, and 5.0.0 requires `solana-message ^5` and `solana-transaction ^5`. The
  client line and LiteSVM both sit on the 4.x majors of those crates, so the types would not meet.
- **`tokio` 1.52.3, `tonic` 0.14.6 and `prost` 0.14.4 do not move.**
- **One chain transaction holds at most 1232 bytes.** The v1 transaction format raises that to
  4096, and this design does not need it.
- **The commitment level is finalized, and it is not configurable.** The rejected alternatives
  below record why.
- **The chain reader polls every 400 ms**, which is one slot at the default tick rate, and
  `--poll-interval-ms` overrides it. A reader with no interval is a loop with no rate, which the
  first draft of this document left unsaid. **The seventh test group, which the testing section
  adds, must pass `--poll-interval-ms 50`.** That group runs `--ticks-per-slot 8`, which makes a
  slot 50 ms. The default would then sample once per eight slots. Every latency assertion would
  wait on the poll timer rather than on the chain. The override keeps the reader at one slot, which
  is what the default already means.
- **The program's address is one constant, generated once by the plan's first task** and written
  into `declare_id!`, into the reader's parse check, and nowhere else. A test and the demo preload
  the program at that address with `--bpf-program`, so no deploy keypair exists and none is
  committed. The task records the base58 value in its commit message, so a reader can check the
  three copies agree.
- **The built `.so` goes to
  `crates/altcanton-chain/tests/fixtures/altcanton_ordering.so`, and whether it is committed
  depends on one measurement the plan's first task makes.** If an Anchor build reproduces
  byte-for-byte at a fixed path, it is committed as the six `.wasm` fixtures are. If it does not,
  it is built by the test run and ignored by git, because a fixture that changes on every developer's
  machine dirties every tree. The open questions carry that measurement.
- **Node and Yarn are not used.** They are needed for `anchor init` and for TypeScript test
  templates, and this piece writes the project files by hand and tests in Rust.
- **Nothing in `example-contracts/` or `adversarial-guests/` changes**, so the six `.wasm`
  fixtures keep their bytes.

**Two of those lines name "the plan's first task", and they mean branch two's plan.** The program
and its address arrive there. This branch builds no program and generates no address.

### This branch's own

- **The compile gate is `cargo check --workspace --all-targets`: exit 0 and zero warnings.** Test
  targets and examples are not built by `cargo build --workspace`, so a task that skips this gate
  can report success over a suite that does not compile. The spike's final state printed no
  warning at all.
- **No external crate is added.** `altcanton-chain` uses `thiserror`, `tonic` and `tokio`, which
  the lockfile already holds. Measured: the spike's `Cargo.lock` diff adds the new crate's own
  entry and two edges to it, and no other package.
- **A new test is shown to fail by sabotage of the line it pins, with the output pasted.** Every
  task here introduces a signature that the test calls, so a test written first fails to compile,
  which proves nothing about behaviour. The repo's previous plan
  (`2026-09-10-altcanton-tolerated-inputs-after-verdict.md`) set this convention, and each
  sabotage below was run in the spike with its output recorded.
- **`just lint` exits 0 at exactly the seven pre-existing warning locations:**
  `altcanton-execution/tests/conformance.rs:110`, `altcanton-view/src/pipeline.rs:61` and `:508`,
  `altcanton-view/tests/e2e_multi_participant.rs:73`, `altcanton-ledger/src/lib.rs:28`, and
  `altcanton-ledger/examples/demo.rs:5` and `:7`. `just lint` exits 0 whatever the count, so the
  count is read, not trusted.
- **Never write `use altcanton_chain::Orderer;` in a file that calls the generated gRPC client's
  `submit` on an owned client.** Method syntax then finds the trait's `&self` method before the
  generated `&mut self` one, and the call fails with E0061. Measured by adding the import to
  `crates/altcanton-sync/tests/sequencing_grpc.rs` and to
  `crates/altcanton-participant/tests/apply_loop.rs`: the calls at `653ac77`'s
  `sequencing_grpc.rs:53` and `apply_loop.rs:136` then fail. Such a file names the trait by its
  full path instead.
- **`cargo fmt` is not a gate.** Never reformat an existing line. Write a new line in the style of
  the file it joins.
- **Run the six groups one at a time**, as `CLAUDE.md` lists them. The participant group runs at
  one thread. Check `docker ps` before and after each Docker group.
- **A commit subject runs to about 70 characters, with no `feat:` or `fix:` prefix.** Every commit
  message ends with the session's attribution lines.
- **The implementer works in a worktree.** Enter it with `EnterWorktree` and the name
  `orderer-trait`, then rename its branch with
  `git branch -m worktree-orderer-trait feature/orderer-trait`.

---

### Task 1: the `altcanton-chain` crate and the gRPC client's `Orderer`

**Files:**
- Create: `crates/altcanton-chain/Cargo.toml`
- Create: `crates/altcanton-chain/src/lib.rs`
- Create: `crates/altcanton-chain/tests/grpc_orderer.rs`
- Modify: `Cargo.lock` (cargo writes it)
- Modify: `CLAUDE.md:13`, `:18`, `:228` and the crate table at `:230-241`, and one new bullet under
  "Working in this repo"
- Modify: `CHANGELOG.md`, under `## [Unreleased]` → `### Added`

**Interfaces:**
- Consumes: `altcanton_proto::{Envelope, SequencerClient, SubmitRequest}`, all existing.
- Produces:
  - `pub trait altcanton_chain::Orderer { fn submit(&self, sender: String, envelopes:
    Vec<Envelope>) -> impl Future<Output = Result<u64, OrderError>> + Send; }`
  - `pub enum altcanton_chain::OrderError { SequencerStopped, Rpc(Box<tonic::Status>) }`, deriving
    `Debug` and `thiserror::Error`.
  - `impl Orderer for SequencerClient<Channel>`.

The workspace manifest's `members = ["crates/*"]` picks the new crate up with no edit.

- [ ] **Write the manifest** — measured.

```toml
[package]
name = "altcanton-chain"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-proto = { path = "../altcanton-proto" }
thiserror = { workspace = true }
tonic = { workspace = true }

[dev-dependencies]
# The integration test orders through a real synchronizer. A dev-dependency cycle is legal, and
# only an integration test may use it: `altcanton-sync` depends on this crate, so a `--lib` unit
# test pulling it back in would build two distinct copies of `Orderer`.
altcanton-sync = { path = "../altcanton-sync" }
altcanton-model = { path = "../altcanton-model" }
tokio = { workspace = true }
tokio-stream = { workspace = true }
```

**No cycle exists until Task 2.** This crate dev-depends on `altcanton-sync`, and Task 2 adds the
reverse normal edge. Cargo permits that cycle for an integration test. Measured in the replay: the
tree after Task 1 checks clean, and `grpc_orderer`'s two tests pass against the unchanged
synchronizer.

- [ ] **Write the library** — measured.

```rust
//! Ordering, behind one seam. A node hands a batch of envelopes to an [`Orderer`] and gets back
//! the sequence the network assigned it. Today the only orderer is the synchronizer's in-memory
//! sequencer, reached in process or over gRPC. The Solana ordering design adds a chain behind the
//! same trait, which is why this crate exists apart from `altcanton-sync` and
//! `altcanton-participant`: both need it, and neither may depend on the other.

use altcanton_proto::{Envelope, SequencerClient, SubmitRequest};
use tonic::transport::Channel;

/// Why a batch got no sequence.
#[derive(Debug, thiserror::Error)]
pub enum OrderError {
    /// The in-process sequencer's task has stopped. Only a runtime shutting down stops it, because
    /// every `SequencerHandle` holds the sender its loop reads.
    #[error("the sequencer task has stopped")]
    SequencerStopped,
    /// The synchronizer's gRPC call failed, at the transport or in the service. Boxed, because a
    /// `tonic::Status` is large enough that every `Result` carrying it bare trips
    /// `clippy::result_large_err`.
    #[error("the synchronizer's submit call failed: {0}")]
    Rpc(Box<tonic::Status>),
}

/// Assigns a sequence to one batch.
///
/// **The method returns `impl Future + Send` rather than being an `async fn`.** An `async fn` in a
/// trait yields a future the compiler cannot prove `Send`, and every caller here moves the call
/// into `tokio::spawn`. A spike on 2026-09-12 measured both forms. **So callers take
/// `impl Orderer` or a generic `O: Orderer`, never `dyn Orderer`**: a return-position
/// `impl Future` is not dyn-compatible.
pub trait Orderer {
    /// The assigned sequence, once the order is final. One batch gets one sequence (§7.1).
    fn submit(
        &self,
        sender: String,
        envelopes: Vec<Envelope>,
    ) -> impl Future<Output = Result<u64, OrderError>> + Send;
}

impl Orderer for SequencerClient<Channel> {
    fn submit(
        &self,
        sender: String,
        envelopes: Vec<Envelope>,
    ) -> impl Future<Output = Result<u64, OrderError>> + Send {
        // tonic's generated client takes `&mut self`, and a clone is a second handle onto the same
        // channel.
        let mut client = self.clone();
        async move {
            // **The path form, not `client.submit(...)`.** With this trait in scope, method syntax
            // on an owned client finds `Orderer::submit(&self)` at the `&` autoref step, before the
            // generated `submit(&mut self)` at the `&mut` step, and the call no longer compiles.
            let response = SequencerClient::submit(&mut client, SubmitRequest { sender, envelopes })
                .await
                .map_err(|status| OrderError::Rpc(Box::new(status)))?;
            Ok(response.into_inner().sequence)
        }
    }
}
```

**No `use std::future::Future;`.** Edition 2024's prelude carries `Future`. Measured: the crate
checks clean without the import.

**The path form is load-bearing.** Measured: `client.submit(SubmitRequest { sender, envelopes })`
in its place fails with `error[E0061]: this method takes 2 arguments but 1 argument was supplied`
at the call, pointing at the trait's declaration.

**Unmeasured: whether a bare `tonic::Status` actually trips `clippy::result_large_err`.** The box
is safe either way, and `just lint` in the finishing section reads the count.

- [ ] **Write the test** — measured.

```rust
//! `Orderer` for the synchronizer's gRPC client, against a real synchronizer.

use altcanton_chain::{OrderError, Orderer};
use altcanton_model::Topology;
use altcanton_proto::{Envelope, SequencerClient, SequencerServer};
use altcanton_sync::{SequencerHandle, SequencerService};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Endpoint, Server};

/// A synchronizer on a free port. The handle comes back too, so a test can watch the order it
/// delivers as well as the sequence the client reads.
async fn start_synchronizer() -> (String, SequencerHandle) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(64);
    let svc = SequencerService::new(handle.clone(), Topology::parse("alice=p1").unwrap());
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    (format!("http://{addr}"), handle)
}

/// **Two submits, so a constant cannot pass.** An implementation returning the first sequence
/// for every call reads 0 twice. The watcher proves the sequence returned is the one delivered,
/// under the sender the caller named.
#[tokio::test]
async fn the_grpc_client_returns_the_sequence_the_synchronizer_delivers() {
    let (addr, handle) = start_synchronizer().await;
    let mut watcher = handle.subscribe("watcher".into()).await;
    let client = SequencerClient::connect(addr).await.unwrap();

    let first = Orderer::submit(&client, "p1".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap();
    let second = Orderer::submit(&client, "p1".into(), vec![Envelope::broadcast(vec![2])]).await.unwrap();

    assert_eq!((first, second), (0, 1));
    for (expected, payload) in [(0u64, vec![1u8]), (1, vec![2])] {
        let m = watcher.recv().await.unwrap();
        assert_eq!(m.sequence, expected);
        assert_eq!(m.sender, "p1");
        assert_eq!(m.envelopes[0].payload, payload);
    }
}

/// **A port bound and released, so nothing listens there.** `connect_lazy` defers the dial to the
/// first call, which is what makes the failure land in `submit` rather than in the connect.
#[tokio::test]
async fn an_unreachable_synchronizer_is_an_rpc_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let channel = Endpoint::from_shared(format!("http://{addr}")).unwrap().connect_lazy();
    let client = SequencerClient::new(channel);

    let err = Orderer::submit(&client, "p1".into(), vec![Envelope::broadcast(vec![1])])
        .await
        .expect_err("nothing listens at that address");

    match err {
        OrderError::Rpc(status) => assert_eq!(status.code(), tonic::Code::Unavailable, "{status}"),
        other => panic!("expected an RPC error, got {other:?}"),
    }
}
```

**`SequencerHandle::submit` still returns a bare `u64` during this task.** The test never calls it,
because `handle.subscribe` is the only handle method it uses. Task 2 widens it.

- [ ] **Run it, watch it pass.**

```sh
cargo test -p altcanton-chain --test grpc_orderer; echo "exit $?"
```

Expect `exit 0` and `test result: ok. 2 passed`.

- [ ] **Sabotage it, watch both tests fail.** Replace the `let response … Ok(response.into_inner().sequence)`
  block in `lib.rs` with a constant answer:

```rust
            let _ = (&mut client, sender, envelopes, SubmitRequest::default());
            Ok(0)
```

Run the same command. Measured output:

```text
test an_unreachable_synchronizer_is_an_rpc_error ... FAILED
test the_grpc_client_returns_the_sequence_the_synchronizer_delivers ... FAILED
thread 'an_unreachable_synchronizer_is_an_rpc_error' panicked at crates/altcanton-chain/tests/grpc_orderer.rs:61:10:
thread 'the_grpc_client_returns_the_sequence_the_synchronizer_delivers' panicked at crates/altcanton-chain/tests/grpc_orderer.rs:40:5:
  left: (0, 0)
 right: (0, 1)
test result: FAILED. 0 passed; 2 failed
```

Restore with `git checkout -- crates/altcanton-chain/src/lib.rs`, then rerun and read `2 passed`.

- [ ] **Run the compile gate.**

```sh
cargo check --workspace --all-targets; echo "exit $?"
```

Expect `exit 0` and no `warning` line.

- [ ] **Update `CLAUDE.md`.** Three counts change from twelve to thirteen: "twelve focused crates"
  at `:13`, "Twelve crates, three layers" at `:18`, and "Twelve crates, roughly by layer" at `:228`.
  Add this row to the table, after the `altcanton-proto` row:

```markdown
| `altcanton-chain` | The `Orderer` trait, which assigns a sequence to a batch of envelopes, its error type, and its implementation for the synchronizer's gRPC client. `altcanton-sync` implements it for `SequencerHandle`. The Solana ordering design puts a chain behind the same trait. It exists apart from `altcanton-sync` and `altcanton-participant` because both need it and neither may depend on the other. |
```

  Add this bullet at the end of "Working in this repo":

```markdown
- **Never `use altcanton_chain::Orderer;` in a file that calls a generated gRPC client's `submit`
  on an owned client.** Method syntax finds the trait's `&self` method at the `&` autoref step,
  before the generated `&mut self` one, and the call fails with E0061. Name the trait by its full
  path there instead: `altcanton_chain::Orderer::submit(&client, sender, envelopes)`. Measured on
  `sequencing_grpc.rs` and `apply_loop.rs` while planning the first Solana branch.
```

- [ ] **Add the CHANGELOG entry** under `## [Unreleased]` → `### Added`, as the first bullet:

```markdown
- `altcanton-chain`, a new crate holding the `Orderer` trait (`altcanton-chain`). A node hands a batch of envelopes to an `Orderer` and gets back the sequence the network assigned, or an `OrderError`. The synchronizer's gRPC client implements it here. The trait's method returns `impl Future + Send` rather than being an `async fn`, because an `async fn` in a trait yields a future `tokio::spawn` rejects. It is the seam the Solana ordering design puts a chain behind.
```

- [ ] **Commit.**

```sh
git add crates/altcanton-chain/Cargo.toml crates/altcanton-chain/src/lib.rs crates/altcanton-chain/tests/grpc_orderer.rs Cargo.lock CLAUDE.md CHANGELOG.md
git commit
```

Subject: `Add altcanton-chain with the Orderer trait and its gRPC implementation`.

---

### Task 2: `SequencerHandle` orders through `Orderer`, and a stopped actor is an error

**Files:**
- Modify: `crates/altcanton-sync/Cargo.toml:7-15`
- Modify: `crates/altcanton-sync/src/sequencer.rs:17-18` and `:80-89`, and append an impl after
  `:104`
- Modify: `crates/altcanton-sync/src/service.rs:39`
- Modify: `crates/altcanton-sync/src/mediator.rs:765` and `:778`
- Modify: 36 test lines, listed in the step below
- Test: `crates/altcanton-sync/tests/sequencer_core.rs` (append two tests),
  `crates/altcanton-sync/tests/sequencing_grpc.rs` (append one test)
- Modify: `CHANGELOG.md`, `### Changed`

**Interfaces:**
- Consumes: `altcanton_chain::{Orderer, OrderError}` from Task 1.
- Produces:
  - `pub async fn SequencerHandle::submit(&self, sender: String, envelopes: Vec<Envelope>) ->
    Result<u64, OrderError>`
  - `impl Orderer for SequencerHandle`.

Line numbers are at `653ac77`. Task 1 touches none of these files.

- [ ] **Add the dependencies.** In `crates/altcanton-sync/Cargo.toml`, add
  `altcanton-chain = { path = "../altcanton-chain" }` as the first line under `[dependencies]`, and
  `thiserror = { workspace = true }` directly after `tonic = { workspace = true }`. Task 3 uses
  `thiserror`, and adding both edges here keeps the manifest edit in one commit.

- [ ] **Widen `submit` and implement the trait** — measured. In `sequencer.rs`, the imports at
  `:17-18` become:

```rust
use altcanton_chain::{OrderError, Orderer};
use altcanton_proto::{Envelope, SequencedMessage};
use tokio::sync::{mpsc, oneshot};
```

  `submit` at `:80-89` becomes:

```rust
    /// Submit a batch of addressed envelopes; resolves to the assigned global
    /// sequence number, shared by the whole batch.
    ///
    /// **An error, not a panic, when the actor has stopped.** Both awaits fail for
    /// that one reason, and only a runtime shutting down causes it, because this
    /// handle holds the sender the actor's loop reads. A caller ordering through
    /// `Orderer` decides what a failed order means; the mediator stops on one.
    pub async fn submit(&self, sender: String, envelopes: Vec<Envelope>) -> Result<u64, OrderError> {
        let (reply, resp) = oneshot::channel();
        self.cmds
            .send(Command::Submit { sender, envelopes, reply })
            .await
            .map_err(|_| OrderError::SequencerStopped)?;
        resp.await.map_err(|_| OrderError::SequencerStopped)
    }
```

  After the closing brace of `impl SequencerHandle` at `:104`, append:

```rust

impl Orderer for SequencerHandle {
    fn submit(
        &self,
        sender: String,
        envelopes: Vec<Envelope>,
    ) -> impl Future<Output = Result<u64, OrderError>> + Send {
        // The inherent method, which path resolution finds before this one.
        SequencerHandle::submit(self, sender, envelopes)
    }
}
```

- [ ] **Map the error in the gRPC service** — measured. `service.rs:39` becomes:

```rust
        let sequence = self
            .handle
            .submit(req.sender, req.envelopes)
            .await
            .map_err(|e| Status::unavailable(e.to_string()))?;
```

- [ ] **Keep the mediator's two submits panicking, for one task** — compiled in the replay. Task 3
  replaces both lines. Today the panic sits inside `submit`; this moves it to the call and changes
  nothing else. `mediator.rs:765` becomes:

```rust
    handle.submit(cfg.mediator.clone(), envelopes).await
        .expect("the in-process sequencer outlives the mediator");
```

  and the call at `:778-779` becomes:

```rust
    handle.submit(cfg.mediator.clone(),
        vec![Envelope::broadcast(encode_verdict_bytes(verdict))]).await
        .expect("the in-process sequencer outlives the mediator");
```

- [ ] **Unwrap the 36 test sites.** At each line below a `SequencerHandle::submit` call begins. The
  first `.await` after that `.submit(` closes the call. Append `.unwrap()` to that `.await`, and
  change nothing else. Some calls span lines, so the `.await` can sit one to three lines lower.

  - `crates/altcanton-sync/tests/verdict_audit.rs`: 143, 155, 198, 211
  - `crates/altcanton-sync/tests/sequencer_events.rs`: 69, 133
  - `crates/altcanton-sync/tests/sequencer_core.rs`: 12, 41, 84, 107, 130, 160, 178
  - `crates/altcanton-sync/tests/mediator_service.rs`: 85, 98, 123, 155, 164, 177, 208, 209, 253,
    258, 261, 273, 300, 345, 351, 354, 375, 378, 517, 537, 690
  - `crates/altcanton-participant/tests/privacy.rs`: 146
  - `crates/altcanton-participant/tests/apply_loop.rs`: 653

  **The list is the command's output minus the gRPC client's calls.** At `653ac77`,
  `rg -n '\.submit\(' crates/*/tests crates/*/src` prints 44 lines. Five name `SubmitRequest` on
  that line or belong to a gRPC client: `client.rs:21`, `sequencing_grpc.rs:53`, `wire_smoke.rs:38`,
  `apply_loop.rs:136` and `e2e_multi_participant.rs:156`. The three in `src/` are the steps above.
  The remaining 36 are these.

  **The design counts five of the 39 that fail to compile without the edit, and 34 that warn.**
  Four of the five are here (`sequencer_core.rs:12`, `:84`, `:107` and `:160`), and the fifth is
  `service.rs:39`. This plan did not re-measure that split, because it edits all 39 the same way.
  `sequencer_core.rs:41` sits inside a spawned task; with `.unwrap()` the task yields a `u64`, and
  `t.await.unwrap();` then discards a value that is not `must_use`.

  Check the edit before adding any test:

```sh
git diff -U0 -- crates/altcanton-sync/tests crates/altcanton-participant/tests | rg '^-[^-]' | wc -l
git diff -U0 -- crates/altcanton-sync/tests crates/altcanton-participant/tests | rg '^\+[^+]' | rg -vc '\.await\.unwrap\(\)'
```

  Expect `36` from the first. The second counts added lines without `.await.unwrap()`; expect it to
  print nothing, because `rg -c` prints nothing for zero.

- [ ] **Run the compile gate.**

```sh
cargo check --workspace --all-targets; echo "exit $?"
```

  Expect `exit 0` and no `warning` line.

- [ ] **Write the two sequencer tests** — measured. Append to `sequencer_core.rs`:

```rust

/// **An error, not a panic, once the actor is gone.** The mediator orders its
/// verdicts through this call and stops on a failure, which it can do only if the
/// failure is a value.
///
/// The actor is spawned on a runtime that is then dropped, which drops the task
/// and the receiver the handle sends to. A runtime cannot be dropped from inside
/// async code, so this is a plain `#[test]` that builds its own two.
#[test]
fn a_submit_to_a_stopped_sequencer_is_an_error() {
    let doomed = tokio::runtime::Runtime::new().unwrap();
    let h = doomed.block_on(async { SequencerHandle::spawn(8) });
    drop(doomed);
    let rt = tokio::runtime::Runtime::new().unwrap();

    let result = rt.block_on(h.submit("s".into(), vec![Envelope::broadcast(vec![1])]));

    assert!(
        matches!(result, Err(altcanton_chain::OrderError::SequencerStopped)),
        "{result:?}"
    );
}

/// The trait forwards to the handle. Two calls, so an implementation answering a
/// constant cannot pass, and a generic function, so the call cannot reach the
/// inherent method instead.
#[tokio::test]
async fn the_handle_orders_through_the_orderer_trait() {
    async fn order_twice<O: altcanton_chain::Orderer>(o: &O) -> (u64, u64) {
        let a = o.submit("s".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap();
        let b = o.submit("s".into(), vec![Envelope::broadcast(vec![2])]).await.unwrap();
        (a, b)
    }
    let h = SequencerHandle::spawn(8);
    let mut rx = h.subscribe("a".into()).await;

    assert_eq!(order_twice(&h).await, (0, 1));
    assert_eq!(rx.recv().await.unwrap().envelopes[0].payload, vec![1]);
    assert_eq!(rx.recv().await.unwrap().envelopes[0].payload, vec![2]);
}
```

- [ ] **Write the service test** — measured. Append to `sequencing_grpc.rs`:

```rust

/// **The service answers a stopped sequencer with `Unavailable`**, where the
/// handle used to panic. The service is called directly rather than over a socket:
/// the stopped actor needs a dropped runtime, and a server on that runtime would be
/// dropped with it.
#[test]
fn a_stopped_sequencer_answers_submit_with_unavailable() {
    use altcanton_proto::Sequencer;
    let doomed = tokio::runtime::Runtime::new().unwrap();
    let handle = doomed.block_on(async { SequencerHandle::spawn(8) });
    drop(doomed);
    let svc = SequencerService::new(handle, Topology::parse("alice=p1").unwrap());
    let rt = tokio::runtime::Runtime::new().unwrap();

    let status = rt
        .block_on(svc.submit(tonic::Request::new(SubmitRequest {
            sender: "p1".into(),
            envelopes: vec![Envelope::broadcast(vec![1])],
        })))
        .expect_err("a stopped sequencer assigns nothing");

    assert_eq!(status.code(), tonic::Code::Unavailable, "{status}");
}
```

  The `use altcanton_proto::Sequencer;` sits inside the function. `Sequencer` is implemented for
  `SequencerService` only, so it cannot capture the client calls elsewhere in the file.

- [ ] **Run them, watch them pass.**

```sh
cargo test -p altcanton-sync --test sequencer_core --test sequencing_grpc; echo "exit $?"
```

  Expect `exit 0`, `9 passed` for `sequencer_core` and `3 passed` for `sequencing_grpc`.

- [ ] **Sabotage each promise, one at a time**, restoring the file with `git checkout -- <file>`
  after each. Commit first, so the restore is exact.

  1. **The panic returns.** In `sequencer.rs`, replace the two `map_err` lines with
     `.expect("sequencer task alive");` and `Ok(resp.await.expect("sequencer task replied"))`.
     Run `cargo test -p altcanton-sync --test sequencer_core stopped` and then
     `cargo test -p altcanton-sync --test sequencing_grpc stopped` — separately, because cargo stops
     at the first failing target. Measured, for each: `FAILED`, panicked in
     `crates/altcanton-sync/src/sequencer.rs` at the `expect("sequencer task alive")` line. The spike
     read `:94:14`, with an import this plan drops above it, so the plan's tree reads `:93:14`.
  2. **The trait answers a constant.** Replace the impl's body with
     `let _ = (sender, envelopes);` and `async { Ok(0) }`. Run
     `cargo test -p altcanton-sync --test sequencer_core orders_through`. Measured: `left: (0, 0)`,
     `right: (0, 1)`.
  3. **The service reports the wrong code.** Replace `Status::unavailable` with `Status::internal`
     in `service.rs`. Run `cargo test -p altcanton-sync --test sequencing_grpc stopped`. Measured:
     `left: Internal`, `right: Unavailable`.

  Restore, and rerun the passing command above.

- [ ] **Add the CHANGELOG entry** under `### Changed`, as the first bullet:

```markdown
- `SequencerHandle::submit` returns `Result<u64, OrderError>` and implements `Orderer` (`altcanton-sync`). A stopped sequencer task used to panic inside the call; it is now `OrderError::SequencerStopped`, and the gRPC service answers it with `Unavailable`. Only a runtime shutting down stops that task. Every caller unwraps or maps the result.
```

- [ ] **Commit.**

```sh
git add crates/altcanton-sync/Cargo.toml crates/altcanton-sync/src/sequencer.rs crates/altcanton-sync/src/service.rs crates/altcanton-sync/src/mediator.rs crates/altcanton-sync/tests/verdict_audit.rs crates/altcanton-sync/tests/sequencer_events.rs crates/altcanton-sync/tests/sequencer_core.rs crates/altcanton-sync/tests/mediator_service.rs crates/altcanton-sync/tests/sequencing_grpc.rs crates/altcanton-participant/tests/privacy.rs crates/altcanton-participant/tests/apply_loop.rs Cargo.lock CHANGELOG.md
git commit
```

  Subject: `Order through SequencerHandle's Orderer, and report a stopped actor`.

---

### Task 3: the mediator orders each verdict off its loop, and stops on a failed one

**Files:**
- Modify: `crates/altcanton-sync/src/mediator.rs` — imports at `:7-20`; `run` at `:547-607`;
  `handle_payload` at `:626-628` and its `submit_verdict` call at `:652-653`;
  `submit_addressed_verdict` at `:721-723` and its last line; `submit_verdict` at `:775-780`;
  `settle_finished` at `:782-796`
- Modify: `crates/altcanton-sync/src/lib.rs:14-15`
- Modify: `crates/altcanton-sync/src/main.rs:59-68`
- Test: `crates/altcanton-sync/tests/mediator_service.rs` (append helpers and three tests)
- Modify: `CHANGELOG.md`, `### Changed`

**Interfaces:**
- Consumes: `Orderer`, `OrderError` (Task 1); `impl Orderer for SequencerHandle` (Task 2).
- Produces:
  - `pub async fn altcanton_sync::mediator::run<O>(orderer: O, cfg: MediatorConfig, inbox:
    mpsc::Receiver<SequencedMessage>) -> Result<(), VerdictNotOrdered> where O: Orderer + Clone +
    Send + Sync + 'static`
  - `pub struct altcanton_sync::mediator::VerdictNotOrdered { pub root_hash: Hash, pub error:
    OrderError }`, re-exported from `altcanton_sync`.

**The 24 `tokio::spawn(mediator::run(handle.clone(), cfg, inbox))` sites do not change.** A
`SequencerHandle` satisfies the bounds, and a dropped `JoinHandle` of a `Result` raises no warning.
Measured: `cargo check --workspace --all-targets` printed nothing.

- [ ] **Change the imports** — measured. Delete `use crate::sequencer::SequencerHandle;`. Add
  `use altcanton_chain::{OrderError, Orderer};` before `use altcanton_model::{PartyId, Topology};`,
  and `use tokio::task::{JoinError, JoinSet};` after `use tokio::sync::mpsc;`.

- [ ] **Rewrite `run`** — measured. Its doc comment keeps every existing line and gains a final
  paragraph. The whole function, from the signature to the closing brace, becomes:

```rust
///
/// **It returns only when its inbox closes or a verdict fails to order.** The
/// second is an error naming the root, and the binary exits on it: a verdict that
/// never reaches the order strands every recipient's locks, and a mediator that
/// carried on would hide that behind ordinary traffic.
pub async fn run<O>(orderer: O, cfg: MediatorConfig,
    mut inbox: mpsc::Receiver<SequencedMessage>) -> Result<(), VerdictNotOrdered>
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    let mut live: BTreeMap<Hash, Aggregator> = BTreeMap::new();
    // **Every verdict orders in a task of its own, and this set holds the tasks.**
    // An orderer may wait for finality before it answers. Awaited inline, that wait
    // holds this loop: no inbox is drained, no `on_sequence` runs, no tick is
    // serviced, the deadlines fire late, and the sequencer drops a subscriber whose
    // channel fills (§7). The Solana ordering design, decision 9.
    let mut in_flight: InFlight = JoinSet::new();
    // §13 names four settings and no tick, so the tick derives from the backstop
    // rather than becoming a fifth one a deployment can mis-set. The floor keeps
    // a small backstop from spinning the loop.
    let mut tick = tokio::time::interval(
        Duration::from_millis((cfg.deadline_backstop_ms / 10).max(10)));
    loop {
        tokio::select! {
            msg = inbox.recv() => {
                // (every existing line of this arm, unchanged, down to the call below)
                        if env.recipients.iter().any(|r| r == &cfg.mediator) {
                            handle_payload(&orderer, &cfg, &mut live, &mut in_flight, &msg,
                                &env.payload);
                        }
                // (the arm's closing braces, unchanged)
            }
            // §13's wall-clock backstop. `on_sequence` cannot fire on a silent
            // network, and a silent network is the only case the backstop is for.
            _ = tick.tick() => {
                let now = now_ms();
                for agg in live.values_mut() { agg.on_clock(now); }
            }
            // A verdict that finished ordering. Guarded, because `join_next` on an
            // empty set answers `None` at once and would spin this loop.
            Some(joined) = in_flight.join_next(), if !in_flight.is_empty() => ordered(joined)?,
        }
        settle_finished(&orderer, &cfg, &mut live, &mut in_flight);
    }
    // **The inbox closed, and a verdict already handed to the orderer still
    // counts.** Returning now would drop the set, abort those tasks, and report a
    // clean stop over a verdict that may be failing.
    while let Some(joined) = in_flight.join_next().await {
        ordered(joined)?;
    }
    Ok(())
}

/// The verdicts still ordering. Each task answers for one root.
type InFlight = JoinSet<Result<(), VerdictNotOrdered>>;

/// A verdict the orderer did not accept, and the root it was for.
#[derive(Debug, thiserror::Error)]
#[error("the verdict for root {root_hash} failed to order: {error}")]
pub struct VerdictNotOrdered {
    pub root_hash: Hash,
    #[source]
    pub error: OrderError,
}

/// One finished ordering task. A panic inside the task is raised again here
/// rather than read as a failed order, because it is a bug, not a refusal.
fn ordered(joined: Result<Result<(), VerdictNotOrdered>, JoinError>)
    -> Result<(), VerdictNotOrdered>
{
    match joined {
        Ok(result) => result,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// Order one verdict batch under the mediator's own identifier. The ERROR is
/// written here, where the root is known, and the loop stops on the value.
async fn order<O: Orderer>(orderer: O, mediator: String, root_hash: Hash,
    envelopes: Vec<Envelope>) -> Result<(), VerdictNotOrdered>
{
    match orderer.submit(mediator.clone(), envelopes).await {
        Ok(_) => Ok(()),
        Err(error) => {
            tracing::error!(node = %mediator, root_hash = %root_hash, error = %error,
                "a verdict failed to order; the mediator stops");
            Err(VerdictNotOrdered { root_hash, error })
        }
    }
}
```

  The two parenthesised lines stand for the recv arm's body at `:568-598`, which does not change
  except for the one call shown. `Hash` is already imported at `:13-14`.

- [ ] **Make the four helpers synchronous and generic** — measured. None of them awaits anything
  once the submit becomes a spawn.

  `handle_payload`'s signature at `:626-628`:

```rust
fn handle_payload<O>(orderer: &O, cfg: &MediatorConfig,
    live: &mut BTreeMap<Hash, Aggregator>, in_flight: &mut InFlight, msg: &SequencedMessage,
    payload: &[u8])
where
    O: Orderer + Clone + Send + Sync + 'static,
{
```

  Its `submit_verdict` call at `:652-653`:

```rust
            submit_verdict(orderer, cfg, in_flight, &Verdict { root_hash: tree.root_hash,
                approve: false, reason: Some(rejection), counted: Vec::new(),
                reject_view_hash: None });
```

  `submit_addressed_verdict`'s signature at `:721-723`:

```rust
fn submit_addressed_verdict<O>(orderer: &O, cfg: &MediatorConfig, in_flight: &mut InFlight,
    verdict: &Verdict, recipients: &BTreeMap<String, BTreeSet<Hash>>)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
```

  Its last line, which Task 2 left as `handle.submit(...).await.expect(...)`:

```rust
    in_flight.spawn(order(orderer.clone(), cfg.mediator.clone(), verdict.root_hash, envelopes));
```

  `submit_verdict` at `:775-780`, whole:

```rust
fn submit_verdict<O>(orderer: &O, cfg: &MediatorConfig, in_flight: &mut InFlight,
    verdict: &Verdict)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    tracing::info!(node = %cfg.mediator, root_hash = %verdict.root_hash,
        approve = verdict.approve, counted = verdict.counted.len(), "verdict");
    in_flight.spawn(order(orderer.clone(), cfg.mediator.clone(), verdict.root_hash,
        vec![Envelope::broadcast(encode_verdict_bytes(verdict))]));
}
```

  `settle_finished` at `:782-796`. Its doc comment says "Run after both arms of the loop"; the
  loop now has three, so the first sentence becomes "Run after every arm of the loop". The
  function:

```rust
fn settle_finished<O>(orderer: &O, cfg: &MediatorConfig,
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
}
```

- [ ] **Re-export the error** — measured. `lib.rs:14-15` becomes:

```rust
pub use mediator::{check_tree, Aggregator, ConfirmationResponse, CountedResponse, Ignored,
    Verdict, VerdictNotOrdered, ViewResponse};
```

- [ ] **Stop the binary when the mediator stops** — measured. In `crates/altcanton-sync/src/main.rs`,
  `:59-68` become:

```rust
    let mut mediator =
        tokio::spawn(altcanton_sync::mediator::run(handle.clone(), mediator_cfg, inbox));
    let svc = SequencerService::new(handle, cfg.parties.clone());
    // `node` here too. This event is outside the actor, so it has no span, and it
    // is the one event a reader of this binary's stream sees first.
    tracing::info!(node = SYNCHRONIZER, listen = %cfg.listen, "sequencer listening");
    let serving = Server::builder().add_service(SequencerServer::new(svc)).serve(addr);
    // **A stopped mediator stops the binary.** It returns only when a verdict fails
    // to order, which strands every recipient's locks, or when its inbox closes,
    // which only a stopped sequencer causes. A synchronizer serving submits with no
    // mediator behind it would sequence requests that never draw a verdict.
    tokio::select! {
        served = serving => served?,
        stopped = &mut mediator => {
            stopped??;
            return Err("the mediator's inbox closed".into());
        }
    }
    Ok(())
}
```

- [ ] **Run the compile gate**, and expect `exit 0` with no `warning` line.

- [ ] **Write the tests** — measured. Append to `mediator_service.rs`:

```rust

/// A tree `check_tree` rejects, with a root of its own. `node` varies the core's
/// seed, which the view hash and so the root hash cover. The threshold edit is the
/// one `a_malformed_tree_is_rejected_without_waiting_for_a_response` makes.
fn malformed_tree(node: u8) -> altcanton_validation::informee::InformeeTree {
    let mut view = one_party_view();
    view.core[0].node_seed = seed(node);
    let mut tree = informee_tree(&[view], &[p("alice")]);
    tree.views[0].threshold += 1;
    tree
}

/// Refuses every batch, the way an orderer does whose chain rejected the transaction.
#[derive(Clone)]
struct Refusing;

impl altcanton_chain::Orderer for Refusing {
    fn submit(&self, _sender: String, _envelopes: Vec<Envelope>)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        std::future::ready(Err(altcanton_chain::OrderError::SequencerStopped))
    }
}

/// Records every batch it is handed and never answers, the way a finality wait
/// looks from a caller that awaits it.
#[derive(Clone)]
struct NeverFinal {
    handed: mpsc::UnboundedSender<Vec<Envelope>>,
}

impl altcanton_chain::Orderer for NeverFinal {
    fn submit(&self, _sender: String, envelopes: Vec<Envelope>)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        let _ = self.handed.send(envelopes);
        std::future::pending()
    }
}

/// Refuses every batch, but only once the test releases it.
#[derive(Clone)]
struct RefusesWhenReleased {
    release: std::sync::Arc<tokio::sync::Notify>,
}

impl altcanton_chain::Orderer for RefusesWhenReleased {
    fn submit(&self, _sender: String, _envelopes: Vec<Envelope>)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        let release = self.release.clone();
        async move {
            release.notified().await;
            Err(altcanton_chain::OrderError::SequencerStopped)
        }
    }
}

/// **The Solana ordering design's error table: a verdict that fails to order stops
/// the mediator.** That verdict strands every recipient's locks, so a mediator that
/// carried on would hide the fault behind ordinary traffic.
///
/// **The handle stays alive for the whole test**, so the inbox never closes. A
/// mediator that returned for that reason would return `Ok`, and the assertion
/// below reads the error it returns.
#[tokio::test]
async fn a_verdict_that_fails_to_order_stops_the_mediator() {
    let handle = SequencerHandle::spawn(1024);
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let mediator = tokio::spawn(mediator::run(Refusing, cfg, inbox));

    let tree = malformed_tree(1);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();

    let stopped = tokio::time::timeout(Duration::from_secs(5), mediator)
        .await
        .expect("the mediator must stop once a verdict fails to order")
        .unwrap();
    let err = stopped.expect_err("a stop over a failed verdict is an error");
    assert_eq!(err.root_hash, tree.root_hash, "the error names the stranded root");
}

/// **Decision 9: ordering moves off the mediator's loop.** The first verdict's order
/// never finishes, and the loop must still reach the second tree and hand its
/// verdict over. Awaited inline, the first wait holds the loop, and the second
/// batch never arrives.
#[tokio::test]
async fn the_mediator_keeps_its_loop_while_a_verdict_is_ordering() {
    let handle = SequencerHandle::spawn(1024);
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let (handed, mut batches) = mpsc::unbounded_channel();
    tokio::spawn(mediator::run(NeverFinal { handed }, cfg, inbox));

    let (first, second) = (malformed_tree(1), malformed_tree(2));
    assert_ne!(first.root_hash, second.root_hash, "two transactions, not one twice");
    for tree in [&first, &second] {
        handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
            encode_informee_tree_bytes(tree))]).await.unwrap();
    }

    let mut roots = Vec::new();
    for _ in 0..2 {
        let batch = tokio::time::timeout(Duration::from_secs(5), batches.recv())
            .await
            .expect("both verdicts are handed over while the first is still ordering")
            .unwrap();
        roots.push(decode_verdict_bytes(&batch[0].payload).unwrap().root_hash);
    }
    roots.sort();
    let mut expected = vec![first.root_hash, second.root_hash];
    expected.sort();
    assert_eq!(roots, expected);
}

/// **A verdict still ordering when the inbox closes is waited for, and its failure
/// is still reported.** Dropping the handle stops the sequencer, which closes the
/// inbox. A mediator that returned at the close would drop the task and report a
/// clean stop over a verdict that failed.
///
/// **The 200 ms wait is what makes that mediator visible, and it bounds a negative
/// observation rather than papering over a race.** The orderer cannot refuse before
/// the test releases it, so a mediator that waits is still running at 200 ms
/// whatever the scheduler does. One that does not wait has returned `Ok` by then.
/// Released at once instead, the refusal could land before the loop reads the
/// close, and that mediator would pass for the wrong reason.
#[tokio::test]
async fn a_verdict_failing_after_the_inbox_closes_still_stops_the_mediator() {
    let handle = SequencerHandle::spawn(1024);
    let cfg = test_config();
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let orderer = RefusesWhenReleased { release: release.clone() };
    let mut mediator = tokio::spawn(mediator::run(orderer, cfg, inbox));

    let tree = malformed_tree(1);
    handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()],
        encode_informee_tree_bytes(&tree))]).await.unwrap();
    // The last handle, so the actor's loop ends and the mediator's inbox closes
    // behind the tree already delivered to it.
    drop(handle);
    let early = tokio::time::timeout(Duration::from_millis(200), &mut mediator).await;
    assert!(early.is_err(), "the mediator returned while a verdict was ordering: {early:?}");
    release.notify_one();

    let stopped = tokio::time::timeout(Duration::from_secs(5), mediator)
        .await
        .expect("the mediator must finish once its inbox closes")
        .unwrap();
    let err = stopped.expect_err("the verdict failed, so the stop is an error");
    assert_eq!(err.root_hash, tree.root_hash);
}
```

  **The trait is named by its full path here too**, for consistency with the two files where an
  import breaks the build. This file's `handle.submit` calls would survive an import, because a
  `SequencerHandle`'s inherent method wins at the same autoref step; that was reasoned, not
  measured.

- [ ] **Run them, watch them pass.**

```sh
cargo test -p altcanton-sync --test mediator_service; echo "exit $?"
```

  Expect `exit 0` and `19 passed`: the file's sixteen tests and these three.

- [ ] **Sabotage each promise, one at a time**, restoring `mediator.rs` after each.

  1. **The loop ignores a failed order.** Replace the join arm's `=> ordered(joined)?,` with
     `=> { let _ = ordered(joined); }`. Run
     `cargo test -p altcanton-sync --test mediator_service fails_to_order`. Measured: `FAILED` after
     5.01 s, `the mediator must stop once a verdict fails to order: Elapsed(())`.
  2. **Every submission is awaited inline again.** Directly after the `handle_payload(...)` call,
     add `while let Some(j) = in_flight.join_next().await { ordered(j)?; }`. Run
     `cargo test -p altcanton-sync --test mediator_service keeps_its_loop`. Measured: `FAILED` after
     5.01 s, at the `expect("both verdicts are handed over while the first is still ordering")`.
  3. **The loop returns at the close.** Delete the `while let Some(joined) = in_flight.join_next()`
     loop after `loop { … }`, keeping `Ok(())`. Run
     `cargo test -p altcanton-sync --test mediator_service after_the_inbox`. Measured three times,
     failing every time: `the mediator returned while a verdict was ordering: Ok(Ok(Ok(())))`.

  Restore, and rerun the passing command.

- [ ] **Add the CHANGELOG entry** under `### Changed`, as the first bullet:

```markdown
- The mediator orders each verdict in a task of its own, and stops when one fails to order (`altcanton-sync`). `mediator::run` takes any `Orderer` and returns `Result<(), VerdictNotOrdered>`. An orderer may wait for finality, and awaited inline that wait held the loop: no inbox drained, no deadline advanced, and the sequencer could drop the mediator as a slow subscriber. A verdict that fails to order strands every recipient's locks, so the mediator writes an ERROR naming the root and returns the error, and the synchronizer binary exits on it. When the inbox closes, the mediator waits for verdicts still ordering. Two verdicts settled in one iteration may now take their sequences in either order. This is the Solana ordering design's decision 9.
```

- [ ] **Commit.**

```sh
git add crates/altcanton-sync/src/mediator.rs crates/altcanton-sync/src/lib.rs crates/altcanton-sync/src/main.rs crates/altcanton-sync/tests/mediator_service.rs CHANGELOG.md
git commit
```

  Subject: `Order verdicts off the mediator's loop, and stop on one that fails`.

---

### Task 4: the participant's three submit paths go through `Orderer`

This task changes no behaviour. Its gate is the compile gate and the unchanged test counts of the
workspace group and the participant group.

**Files:**
- Modify: `crates/altcanton-participant/Cargo.toml:6-8`
- Modify: `crates/altcanton-participant/src/client.rs` (whole file)
- Modify: `crates/altcanton-participant/src/submission.rs:60`, `:64`, `:167-199`, `:202-203`,
  `:310-313`
- Modify: `crates/altcanton-participant/src/run.rs:13-14`, `:75-89`, `:328-341`
- Modify: `crates/altcanton-participant/src/main.rs:1`, `:155-160`
- Modify: `crates/altcanton-participant/tests/apply_loop.rs:196-201`
- Modify: `crates/altcanton-participant/tests/apply_events.rs:256-257`
- Modify: `crates/altcanton-sync/tests/sequencing_grpc.rs:97-101`
- Modify: `CHANGELOG.md`, `### Changed`

**Interfaces:**
- Consumes: `Orderer`, `OrderError`, `impl Orderer for SequencerClient<Channel>` (Task 1).
- Produces:
  - `pub struct SubmissionService<O>`, with `pub fn new(id: String, parties: Vec<String>,
    party_map: Topology, mediator: String, store: Neo4jStore, components: Vec<(String, PathBuf)>,
    orderer: O, outcomes: Receiver<(Hash, u64, ApplyOutcome)>) -> Self`, and
    `impl<O> Submission for SubmissionService<O> where O: Orderer + Send + Sync + 'static`.
  - `pub async fn run::apply_stream<O>(stream: tonic::Streaming<SequencedMessage>, store:
    ParticipantStore, id: String, parties: Vec<PartyId>, mediator: String, components: Vec<(String,
    PathBuf)>, orderer: O, outcomes: broadcast::Sender<(Hash, u64, ApplyOutcome)>) -> Result<(),
    BoxError> where O: Orderer + Clone + Send + Sync + 'static`.
  - `altcanton_participant::client::submit` no longer exists.

**Every existing caller of `SubmissionService::new` and `apply_stream` compiles unchanged**, because
each passes a `SequencerClient<Channel>` and the type parameter infers from it. That covers
`main.rs`, the demo, five `apply_stream` calls in tests and four `SubmissionService::new` calls in
tests.

**Seven callers of `client::submit` exist, and a search for `client::submit` finds six.**
`sequencing_grpc.rs:1` imports the module as `participant`, so its call reads
`participant::submit`. The spike's compile gate found it. The command that finds all seven:
`rg -n '(client|participant)::submit\(' crates/`.

- [ ] **Add the dependency.** In `crates/altcanton-participant/Cargo.toml`, add as the first entry
  under `[dependencies]`:

```toml
# The `Orderer` trait. Every submit this node makes goes through it: a client's
# request, a confirmation response, and the 3a path's payload.
altcanton-chain = { path = "../altcanton-chain" }
```

- [ ] **Delete the helper** — measured. `client.rs` becomes, whole:

```rust
//! gRPC client helpers. A submit goes through `altcanton_chain::Orderer`, which
//! `SequencerClient<Channel>` implements, so the one helper left is the connect.

use altcanton_proto::SequencerClient;
use tonic::transport::Channel;

/// Connect to the synchronizer at `addr` (e.g. "http://127.0.0.1:50051").
pub async fn connect(addr: String) -> Result<SequencerClient<Channel>, tonic::transport::Error> {
    SequencerClient::connect(addr).await
}
```

- [ ] **Make the submission service generic** — measured. In `submission.rs`:

  `:60` becomes two lines:

```rust
use altcanton_chain::Orderer;
use altcanton_proto::{codec, transaction as tx};
```

  Delete `use tonic::transport::Channel;` at `:64`; nothing else in the file names it.

  `pub struct SubmissionService {` becomes `pub struct SubmissionService<O> {`, and its field
  `sequencer: SequencerClient<Channel>,` becomes:

```rust
    /// Where this node's requests are ordered: the synchronizer today, over gRPC.
    orderer: O,
```

  `impl SubmissionService {` becomes `impl<O> SubmissionService<O> {`. In `new`, the parameter
  `sequencer: SequencerClient<Channel>,` becomes `orderer: O,`, and the body becomes
  `Self { id, parties, party_map, mediator, store, components, orderer, outcomes }`.

  `impl Submission for SubmissionService {` becomes:

```rust
impl<O> Submission for SubmissionService<O>
where
    O: Orderer + Send + Sync + 'static,
{
```

  The two lines at `:310-311` (`let mut client = self.sequencer.clone();` and the
  `crate::client::submit` call) become:

```rust
            let sequence = self
                .orderer
                .submit(self.id.clone(), envelopes)
```

  The `.await` and the `map_err` below them stay as they are, including the text "the sequencer
  refused it". Branch three may reword it once a chain can refuse.

- [ ] **Make the apply loop generic, still inline** — compiled in the replay, and no test ran
  against it. Task 5 moves the submit into a task. In `run.rs`, add
  `use altcanton_chain::Orderer;` after `use crate::apply::ApplyState;`. Keep
  `SequencerClient` and `Channel` in the imports: `subscribe` at `:40-49` still uses both.

  The doc sentence "**`sequencer` is a client of this node's own**, because a confirmation response
  is a submit like any other." becomes "**`orderer` is where this node's own submits go**, because a
  confirmation response is a submit like any other."

  The signature at `:80-89` becomes:

```rust
pub async fn apply_stream<O>(
    mut stream: tonic::Streaming<altcanton_proto::SequencedMessage>,
    store: ParticipantStore,
    id: String,
    parties: Vec<PartyId>,
    mediator: String,
    components: Vec<(String, std::path::PathBuf)>,
    orderer: O,
    outcomes: tokio::sync::broadcast::Sender<(Hash, u64, ApplyOutcome)>,
) -> Result<(), BoxError>
where
    O: Orderer + Clone + Send + Sync + 'static,
{
```

  The submit at `:328-341` becomes:

```rust
                        if let Err(e) = orderer
                            .submit(
                                id.clone(),
                                vec![Envelope::to(
                                    vec![mediator.clone()],
                                    encode_confirmation_response_bytes(&response),
                                )],
                            )
                            .await
                        {
                            tracing::error!(node = %id, seq = msg.sequence, error = %e,
                                "the sequencer refused this participant's response");
                        }
```

- [ ] **Route the 3a path** — measured. In `main.rs`, add `use altcanton_chain::Orderer;` as the
  first line. The call at `:155-156` becomes:

```rust
        let seq = Orderer::submit(
            &c,
```

  The three lines after it do not change. `c` stays `mut`, because `c.subscribe(...)` at `:150`
  needs it. `main.rs` calls no generated `submit`, so the import is safe here.

- [ ] **Update the four test callers** — measured. Each names the trait by its full path, for the
  reason the Global Constraints give.

  `apply_loop.rs:196-201` become the block below. Those six lines run from `let mut raw` through the
  loop to the first line of the third call:

```rust
    //
    // **The trait by its full path, never imported.** With `Orderer` in scope,
    // `submitter.submit(SubmitRequest { .. })` in `a_store_failure_stops_the_loop`
    // resolves to the trait's `&self` method before the generated client's
    // `&mut self` one, and stops compiling.
    let raw = client::connect(addr.clone()).await.unwrap();
    for _ in 0..2 {
        altcanton_chain::Orderer::submit(&raw, "p2".into(),
            vec![Envelope::to(vec!["p2".into()], vec![0xff])]).await.unwrap();
    }
    altcanton_chain::Orderer::submit(&raw, "p2".into(),
```

  The comment's first `//` continues the comment block above `:196`. The line after, carrying
  `vec![Envelope::to(vec!["p1".into()], vec![0xff])]).await.unwrap();`, does not change.

  `apply_events.rs:256-257` become:

```rust
    let raw = client::connect(addr.clone()).await.unwrap();
    altcanton_chain::Orderer::submit(&raw, "p2".into(),
```

  `sequencing_grpc.rs:97-101` become:

```rust
    // A participant submits the way the participant crate does, through `Orderer`
    // on its connected client — exercises the participant Submit path over real
    // gRPC (spec §5). The trait by its full path: imported, it would capture
    // `cs.submit(SubmitRequest { .. })` above.
    let pc = participant::connect(addr.clone()).await.unwrap();
    let seq = altcanton_chain::Orderer::submit(&pc, "P".into(), vec![Envelope::broadcast(vec![42])])
```

  **`let mut` becomes `let` in all three files.** `Orderer::submit` takes `&self`, so a `mut` left
  behind raises `unused_mut`.

- [ ] **Run the compile gate**, and expect `exit 0` with no `warning` line.

- [ ] **Run the two groups this task touches, one after the other.**

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant > /tmp/g1.log 2>&1; echo "exit $?"
docker ps
cargo test -p altcanton-participant -- --test-threads=1 > /tmp/g2.log 2>&1; echo "exit $?"
docker ps
```

  Sum each with `grep -oE '^test result: ok\. [0-9]+ passed' <log>`. Expect **522** for the first:
  514 at the base, plus two from Task 1, three from Task 2 and three from Task 3. Expect **99** for
  the second, unchanged from the base. `grep 'test result' <log> | grep -v '0 filtered out'` must
  print nothing for each.

  **These two numbers are predicted, not measured.** The spike measured 522 with Task 5's test
  absent from the workspace group, which is this state for that group. It measured the
  participant group only with Task 5's test present.

- [ ] **Add the CHANGELOG entry** under `### Changed`, as the first bullet:

```markdown
- The participant orders every submit through `Orderer` (`altcanton-participant`). `SubmissionService` and `run::apply_stream` take any `Orderer` in place of a `SequencerClient<Channel>`, and the 3a `--submit` path calls `Orderer::submit` on its client. `client::submit` is removed; `client::connect` stays. Every existing caller passes a `SequencerClient<Channel>`, which implements `Orderer`, so none changes.
```

- [ ] **Commit.**

```sh
git add crates/altcanton-participant/Cargo.toml crates/altcanton-participant/src/client.rs crates/altcanton-participant/src/submission.rs crates/altcanton-participant/src/run.rs crates/altcanton-participant/src/main.rs crates/altcanton-participant/tests/apply_loop.rs crates/altcanton-participant/tests/apply_events.rs crates/altcanton-sync/tests/sequencing_grpc.rs Cargo.lock CHANGELOG.md
git commit
```

  Subject: `Route the participant's three submit paths through Orderer`.

---

### Task 5: a confirmation response orders off the apply loop

**Files:**
- Modify: `crates/altcanton-participant/src/run.rs`, the inline submit Task 4 wrote
- Test: `crates/altcanton-participant/tests/apply_loop.rs` — split `start_participant` at
  `:224-272`, and append two helpers and one test at the end of the file
- Modify: `CHANGELOG.md`, `### Changed`

**Interfaces:**
- Consumes: `apply_stream<O>` (Task 4); `Orderer`, `OrderError` (Task 1).
- Produces: no signature. `apply_stream`'s responses now order in spawned tasks.

- [ ] **Hand the response to a task** — measured. Replace the `if let Err(e) = orderer.submit(...)`
  block Task 4 wrote with:

```rust
                        //
                        // **Handed to a task, never awaited here.** An orderer may
                        // wait for finality before it answers, and this worker is
                        // the node's only applier: awaited inline, one response holds
                        // every later sequence, and the drain loop's queue overruns.
                        // The Solana ordering design, decision 9.
                        let orderer = orderer.clone();
                        let (id, seq) = (id.clone(), msg.sequence);
                        let envelopes = vec![Envelope::to(
                            vec![mediator.clone()],
                            encode_confirmation_response_bytes(&response),
                        )];
                        tokio::spawn(
                            async move {
                                if let Err(e) = orderer.submit(id.clone(), envelopes).await {
                                    tracing::error!(node = %id, seq, error = %e,
                                        "the sequencer refused this participant's response");
                                }
                            }
                            .in_current_span(),
                        );
```

  The `//` line continues the comment block above the old block, which ends "for the reason
  `handle_payload` records." `.in_current_span()` comes from `tracing::Instrument`, which `run.rs`
  already imports. It keeps the spawned event inside the worker's `participant` span; the `node`
  field carries the identity regardless.

- [ ] **Split the harness** — measured. In `apply_loop.rs`, the signature and first line of
  `start_participant` at `:229-237` become two functions:

```rust
async fn start_participant(
    seq_addr: &str,
    store: ParticipantStore,
    components: Vec<(String, std::path::PathBuf)>,
) -> (
    altcanton_proto::participant::submission_client::SubmissionClient<tonic::transport::Channel>,
    tokio::task::JoinHandle<Result<(), Box<dyn std::error::Error + Send + Sync>>>,
) {
    let responder = client::connect(seq_addr.to_string()).await.unwrap();
    start_participant_responding_through(seq_addr, store, components, responder).await
}

/// The same participant, with its confirmation responses ordered through
/// `responder` rather than through the synchronizer. Its client requests still go
/// to the synchronizer, so a request is sequenced whatever `responder` does.
/// One body, so the two harnesses cannot drift.
async fn start_participant_responding_through<O>(
    seq_addr: &str,
    store: ParticipantStore,
    components: Vec<(String, std::path::PathBuf)>,
    responder: O,
) -> (
    altcanton_proto::participant::submission_client::SubmissionClient<tonic::transport::Channel>,
    tokio::task::JoinHandle<Result<(), Box<dyn std::error::Error + Send + Sync>>>,
)
where
    O: altcanton_chain::Orderer + Clone + Send + Sync + 'static,
{
    use altcanton_proto::participant::submission_server::SubmissionServer;
```

  The existing doc comment above stays on `start_participant`. In the body, which now belongs to
  `start_participant_responding_through`, the `apply_stream` call's argument `c.clone()` becomes
  `responder`. `c` still feeds `run::subscribe` and `SubmissionService::new`. Everything else in the
  body is unchanged.

- [ ] **Write the test** — measured. Append at the end of `apply_loop.rs`:

```rust

/// Hands nothing on and never answers, the way a finality wait looks from a
/// caller that awaits it.
#[derive(Clone)]
struct NeverFinal;

impl altcanton_chain::Orderer for NeverFinal {
    fn submit(&self, _sender: String, _envelopes: Vec<Envelope>)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        std::future::pending()
    }
}

/// The first informee tree this test's mediator inbox carries: the request the
/// participant's submission service sequenced.
async fn next_informee_tree(
    inbox: &mut tokio::sync::mpsc::Receiver<altcanton_proto::SequencedMessage>,
) -> altcanton_validation::informee::InformeeTree {
    while let Some(msg) = inbox.recv().await {
        for env in &msg.envelopes {
            if !env.recipients.iter().any(|r| r == "mediator") {
                continue;
            }
            if let Ok(tree) = decode_informee_tree_bytes(&env.payload) {
                return tree;
            }
        }
    }
    panic!("the sequencer dropped this subscription before the request arrived");
}

/// **The Solana ordering design, decision 9: a confirmation response orders off the
/// apply loop.** This node's response never finishes ordering, and its worker must
/// still reach the settlement notice sequenced after the request.
///
/// **A notice, not a verdict**, because no verdict can be built: the response it
/// would credit never reaches the inbox. The notice needs only the root, which the
/// informee tree carries, and `on_settlement_notice` answers a pending request
/// `Skipped`. Awaited inline, the response's wait holds the worker before it reads
/// the notice, and the request answers nothing within the minute.
#[tokio::test(flavor = "multi_thread")]
async fn a_response_still_ordering_does_not_hold_the_apply_loop() {
    let (addr, handle) = start_sequencer_without_mediator().await;
    let (_container, store) = start_store().await;
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let mut inbox = handle.subscribe("mediator".to_string()).await;
    let (mut client, _apply) =
        start_participant_responding_through(&addr, store, components, NeverFinal).await;

    let mut submitted = tokio::spawn(async move {
        client
            .submit_commands(altcanton_proto::participant::SubmitCommandsRequest {
                act_as: vec!["alice".into()],
                seed: vec![10u8; 32],
                commands: vec![create_counter("alice", 0)],
            })
            .await
    });
    // Watched beside the inbox for the reason `a_notice_before_its_verdict_in_one_batch_still_applies`
    // gives: a finished handle here is a failed submission, not a slow one.
    let tree = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        tokio::select! {
            tree = next_informee_tree(&mut inbox) => tree,
            ended = &mut submitted => panic!("the submission ended before its request was read: {ended:?}"),
        }
    })
    .await
    .expect("the participant must sequence its request");

    let notice = SettlementNotice { root_hash: tree.root_hash, rejected: None };
    handle
        .submit("mediator".to_string(),
            vec![Envelope::broadcast(encode_settlement_notice_bytes(&notice))])
        .await
        .unwrap();

    let resp = tokio::time::timeout(std::time::Duration::from_secs(60), submitted)
        .await
        .expect("the worker must reach the notice while its response is still ordering")
        .unwrap()
        .unwrap()
        .into_inner();
    assert_eq!(
        resp.outcome,
        altcanton_proto::participant::Outcome::Skipped as i32,
        "a notice with no verdict settles the request as skipped: {}",
        resp.reason
    );
}
```

  Every name it uses is already imported at the top of `apply_loop.rs`: `Envelope`,
  `SettlementNotice`, `decode_informee_tree_bytes` and `encode_settlement_notice_bytes`.

- [ ] **Run it, watch it pass.** Check `docker ps` first.

```sh
cargo test -p altcanton-participant --test apply_loop a_response_still_ordering -- --test-threads=1; echo "exit $?"
```

  Measured: `exit 0`, `1 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out`, in 11.32 s.

- [ ] **Sabotage it.** Replace the `tokio::spawn( … .in_current_span(), );` statement with the same
  `async move { … }` block followed by `.await;`, which awaits the response inline again. Run the
  same command. Measured: `FAILED` after 67.61 s, at
  `the worker must reach the notice while its response is still ordering: Elapsed(())`. Restore
  `run.rs`, and check `docker ps` for a leaked container.

- [ ] **Run the compile gate**, and expect `exit 0` with no `warning` line.

- [ ] **Add the CHANGELOG entry** under `### Changed`, as the first bullet:

```markdown
- A participant's confirmation response orders in a task of its own (`altcanton-participant`). The apply loop's worker is the node's only applier, and an orderer may wait for finality; awaited inline, one response held every later sequence behind it. A response that fails to order still writes the same ERROR it wrote before. This is the Solana ordering design's decision 9, applied to the second of its two loops.
```

- [ ] **Commit.**

```sh
git add crates/altcanton-participant/src/run.rs crates/altcanton-participant/tests/apply_loop.rs CHANGELOG.md
git commit
```

  Subject: `Order a confirmation response off the apply loop`.

---

## Finishing the branch

- [ ] **Run the six groups, one at a time, with `docker ps` between the Docker groups.** Measured in
  the spike's final state on 2026-09-12:

| Group | Base `653ac77` | Spike |
|---|---|---|
| workspace | 514 | 522 |
| `altcanton-participant`, one thread | 99 | 100 |
| `altcanton-store`, three threads | 18 | 18 |
| `altcanton-view`, three threads | 28 | 28 |
| `altcanton-ledger` | 6 | 6 |
| `just test-contracts` | 8 | 8 |
| **total** | **673** | **682** |

  Every group exited 0. No `test result` line in any log carried a non-zero filter count. Sum each
  log with `grep -oE '^test result: ok\. [0-9]+ passed'`.

  **The design's gate says the six groups "keep their current counts".** They grow by the nine
  tests this branch adds, eight in the workspace group and one in the participant group. Every test
  that existed at the base still runs and passes.

- [ ] **Run `just lint`**, and read the warning locations. Expect exactly the seven the Global
  Constraints list.

- [ ] **Leave the `.wasm` fixtures alone.** `git status --short crates/altcanton-execution/tests/fixtures/`
  must print nothing. No task runs `just build-contracts` or the demo.

- [ ] **Rewrite `HANDOVER.md`** for this branch: what merged, the measured counts, and the next step,
  which is branch two's plan. `just sabotage` need not run, because no task touches the helpers its
  table covers; say so in the handover.

- [ ] **Review with `/code-review`** before opening the pull request.

---

## Accepted gaps

Each gap below is the author's accept, taken while the pilot was away. Each waits for the pilot.

1. **`SequencerHandle::submit`'s second failure point has no test.** The reply channel fails only if
   the actor drops a command it already received, which only a runtime shutting down between the
   two awaits causes. It maps to the same variant as the first point, which
   `a_submit_to_a_stopped_sequencer_is_an_error` pins.
2. **The mediator's ERROR event on a failed verdict has no event-capture test.** The returned error
   carries the root and is tested. An event test needs a file of its own, because it sets a global
   subscriber.
3. **The synchronizer binary's new `select!` has no test.** No binary in this repository has one:
   `rg CARGO_BIN_EXE crates/` finds nothing.
4. **`SubmissionService` with an orderer other than the gRPC client runs in no test until branch
   three.** Its generic body calls one trait method, and the compile gate covers it.
5. **A participant response that fails to order still logs and continues**, as it did before. The
   design's error table gives a stop only to the mediator's verdict.

---

## Self-review

**Design coverage, for the items this branch owns.**

| Design requirement | Task |
|---|---|
| The trait, with `impl Future + Send`, taken as `impl Orderer` and never `dyn` | 1 |
| `altcanton-chain` implements it for `SequencerClient<Channel>` | 1 |
| `altcanton-sync` implements it for `SequencerHandle` | 2 |
| `submit` widened to a `Result`; five sites fail to compile and 34 warn | 2, 36 test sites plus 3 in `src/` |
| The five gRPC `SubmitRequest` sites change "for a different reason, if at all" | none change; measured |
| The mediator needs somewhere to report a verdict that fails to order | 3 |
| The third submit path: `SubmissionService` and `main.rs:155` | 4 |
| Decision 9 for the mediator | 3 |
| Decision 9 for the apply loop | 5 |
| "A verdict that fails to order stops the mediator", a test that must exist | 3 |
| `cargo check --workspace --all-targets` is the gate | every task |
| `just lint` at seven warning locations | Finishing |

**Items the design names that this branch does not own**, and their branch: `apply_stream`'s
`Stream` bound (three), `--synchronizer` optional under `--ordering solana` (three), the emptiness
guards on `--id` and `--mediator` (two).

**The design's call-site census, checked against the spike.** The 39 `SequencerHandle::submit`
sites hold at `653ac77`. The design did not count `client::submit`'s seven callers, because it did
not delete the helper; this plan does, and the compiler found the seventh.

**Execution shape.** Task 2 consumes Task 1's trait. Task 3 consumes Task 2's impl. Task 4 consumes
Task 1's gRPC impl and edits `sequencing_grpc.rs`, which Task 2 also edits. Task 5 consumes Task 4's
generic `apply_stream`. Every task consumes an earlier one, so the shape is relay.
