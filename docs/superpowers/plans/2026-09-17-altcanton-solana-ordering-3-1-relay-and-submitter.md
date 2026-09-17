# Solana Ordering, Branch 3.1: the Relay and the Submitter — Implementation Plan

**Goal:** a member stores a batch at a relay that proves it holds the batch, and then orders the
batch's root on a local Solana validator, getting back the finalized sequence.
**Architecture:** `relay.proto` declares `Store` and `Fetch`. `altcanton_chain::relay` holds what
the relay and its members sign and the wire's conversions, and `altcanton_sync::RelayService`
serves both calls over a batch directory. `altcanton_chain::solana::SolanaOrderer` implements
`Orderer`: it stores, checks the receipt, sends one transaction, and resolves it to a sequence or
to a named failure. A sixth test group runs the submitter against `solana-test-validator`.
**Spec:** `docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`. Its batch
commitment is superseded by branch two's plan,
`docs/superpowers/plans/2026-09-15-altcanton-solana-ordering-2-program-and-batch.md`.
**Execution:** relay — four tasks in order. Task 2 consumes Task 1's `relay` module and wire,
Task 3 consumes both, and Task 4 replaces Task 3's submitter and test file.

**Every code block below ran.** A spike on 2026-09-17 built the branch in a clone of `main` at
`a4b4eef`. A second clone then replayed the four tasks literally from this plan's own files, one
commit per task. Each count below is that replay's reading, unless a line names the spike.

- **The replay's heads were** `a92b031` (Task 1), `30b6f6c` (Task 2), `2958b15` (Task 3) and
  `6479c40` (Task 4). A fifth commit, `6a187a4`, renamed one Task 1 test, and this plan uses the
  new name.
- **Every sabotage row ran in the spike.** The spike's code differs from the plan's in two places
  only, and no row touches either: the crate doc of `altcanton-chain`, and the call `initialize`
  sends through. The spike used the client's spinner form, and the plan does not (decision 12).
- **Task 4's five red readings ran twice**, on the spike's Task 3 state and again in the replay.
  Both runs failed the same five tests with the same messages.

---

## Scope of this branch

**The pilot split branch three into three sub-branches on 2026-09-17.** This is the first.

**In this branch:**

- `relay.proto`, and the relay's shared half in `altcanton_chain::relay` (Task 1).
- `RelayService`: `Store` and `Fetch` over a batch directory (Task 2).
- `SolanaOrderer` and `initialize`, the validator harness, and the sixth test group (Task 3).
- The submitter's fault paths: a lying relay, a lost send, expiry, and a failure after preflight
  (Task 4).
- Two of branch one's three obligations: bound the finality wait (Task 3), and treat an aborted
  submit as possibly landed (`OrderError::Unresolved`, and an accept below).
- The finality measurement at `--ticks-per-slot 8` that branch two passed on.

**Branch 3.2 owns:** the chain reader, `apply_stream`'s `Stream` bound, `last_signature` beside the
watermark, the `--poll-interval-ms` behaviour, and the adversarial relay that attacks a reader.

**Branch 3.3 owns:** every flag, both binaries' wiring, the synchronizer calling `initialize` when
the counter does not exist, `just demo-layer3-up solana`, the end-to-end test, issue #84's verdict
swap, and the design amendment.

---

## Decisions this plan takes

### The pilot's, on 2026-09-17

1. **Branch three runs as three sub-branches**, each with its own plan and pull request: 3.1 the
   relay and the submitter, 3.2 the reader, 3.3 the wiring and the demo. The rejected alternatives
   were two sub-branches, or one plan and one pull request.
2. **One `solana-test-validator` runs per test binary**, shared by its tests. Each test isolates
   itself with a fresh relay key, because the counter's address derives from that key. The
   rejected alternatives were one validator per test, and one validator started by a `just` recipe
   outside `cargo test`.

### The author's, which the pilot has not reviewed

Each names its alternative.

3. **`Store` accepts only a member's key, and only a request that key signed.** The design leaves
   `Store` unauthenticated. Without the key check, a stranger gets a receipt and can order, which
   is issue #86's junk traffic. Without the signature, anyone who knows a member's public key can
   fill the batch directory. The alternative leaves both open until issue #128.
4. **One `Fetch` returns both leaves**, the member's own and the broadcast leaf. The design has the
   reader ask for two leaves, and one call halves the round trips. The alternative is one call per
   leaf.
5. **A signed request starts with a fixed prefix**, `altcanton-relay-store-v1` or
   `altcanton-relay-fetch-v1`. These are signature domains rather than hash domains, so they do not
   join the ten separators `hash.rs` checks. `neither_signing_prefix_is_a_prefix_of_the_other`
   checks the two against each other. The alternative adds them to `hash.rs`'s list.
6. **`relay.proto` imports `altcanton.sequencer.Envelope`** rather than declaring a second envelope
   type. prost generates `super::sequencer::Envelope`, so a submitter passes its envelopes
   straight through.
7. **The relay writes one file per root, `<hex root>.batch`, holding the `StoreRequest`'s protobuf
   bytes.** It reads the file and rebuilds the tree on every `Fetch`, with no cache. The file's
   bytes must hash back to its name, or `Fetch` answers `Internal`. The alternative keeps an
   in-memory cache, which a restart empties anyway.
8. **`MemberKeys` refuses one key under two ids.** The design says nothing. A shared key would let
   the chain attribute one member's order to the other.
9. **The validator tests are `#[ignore]`d, and the sixth group runs them with `--ignored`.** The
   workspace group then compiles them and runs none. The alternative is a Cargo feature with
   `required-features`, which `cargo check --workspace --all-targets` would skip, so the compile
   gate would never see them.
10. **The harness stops the validator with a shell watchdog.** A static is never dropped, so no Rust
    destructor can kill the process. The alternative is a `just` recipe that owns the validator,
    which decision 2 rejected.
11. **`SolanaOrderer::new` refuses an id whose key is not the keypair's, and `submit` refuses another
    sender.** The chain attributes an order to its signing key, so a mismatched name could only
    mislabel it. The alternative ignores `sender`.
12. **`initialize` uses `send_and_confirm_transaction_with_config`, not the client's spinner form.**
    The spinner form draws an `indicatif` progress bar on stderr, which the source shows. Every
    binary here writes JSON events to stderr, and 3.3 calls `initialize` from the synchronizer.
13. **`Timing` is a constructor argument with no default.** The design has no flag for the finality
    timeout, and 3.3 chooses one. The measurements below are that choice's input.
14. **The submitter checks the relay's root and receipt itself before it pays a fee.** The chain
    would refuse a bad receipt too: Task 4's red readings show the ed25519 precompile refusing it. The alternative leaves the check
    to the chain and reports its error.
15. **Preflight and the blockhash both run at finalized.** Every account the order reads was
    finalized before the order was built: the counter by `initialize`, and the payer's balance by
    the airdrop. The alternative is confirmed, which the design's commitment rule rejects.
16. **`OrderError` gains every variant in Task 3**, including the two only Task 4 constructs. An
    unconstructed variant of a public enum raises no warning, and Task 4 then changes no type.
17. **Faults are injected through an HTTP proxy in the test file.** It can hang up on one JSON-RPC
    method, forward it and then hang up, or forward it with preflight skipped. The alternative waits
    for real outages, which no test can schedule.
18. **A timeout before the transaction is signed also reports `Unresolved`, with no signature.** No
    transaction exists then, so nothing can land. The alternative is a separate variant. The
    variant's doc states both meanings.

---

## Facts measured for this plan

| Fact | Reading on 2026-09-17 | How |
|---|---|---|
| `solana-client = "=4.2.2"` against this lockfile | Resolves. It adds 145 packages and moves none. `tokio` 1.52.3, `tonic` 0.14.6 and `prost` 0.14.4 stay. | Package sets of `Cargo.lock` before and after, in a scratch clone of `a4b4eef` |
| The guests' build graph | Unchanged: 28 packages before and after the branch. | `cargo tree -p <guest> -e normal,build --target wasm32-wasip1 --prefix none` per guest, sorted and diffed |
| A slot at `--ticks-per-slot 8` | **About 73 ms, not the 50 ms the design derived.** The processed slot advanced 73 → 148 over 5.5 s. | `getSlot` sampled once a second |
| Finalized trails processed | About 30 slots, so about 2.2 s. | The same samples |
| One submit, call to finalized sequence | **2.55 s** in the first spike run, 2.60 s in the second. Three in a row took 7.8 s. | `orders_take_sequences_from_zero_in_the_order_they_finalize` |
| A send that never reaches the cluster | **Expires after 12.3 s.** | `a_send_that_never_reaches_the_cluster_expires_with_no_sequence` |
| Sequence 0's return data | **Arrives as 8 bytes.** The RPC does not trim it to empty. | The first order in every test reads 0 |
| The RPC answers after spawn | 0.33 s to a healthy `getHealth`; the first finalized slot comes later. | Timed with `curl` |
| A validator's resident memory | About 440 MB. | `ps -o rss` |
| The watchdog after a SIGKILL of the test binary | Stopped the validator and deleted its ledger within 4 s. | `kill -9` on a running `solana_orderer` binary, then `pgrep` and `ls` |
| A program rejection at preflight | Returns `TransactionError::InstructionError(1, Custom(3012))`, Anchor's `AccountNotInitialized`, through `ClientError::get_transaction_error`. | `an_order_against_a_counter_never_initialized_fails_with_the_programs_error` |
| A receipt the precompile rejects | Fails at instruction 0 with custom error 2 before `order` runs. | Task 4's red readings |
| The client's `..._with_spinner_...` methods | Draw an `indicatif` progress bar. | `solana-rpc-client-4.2.2/src/spinner.rs` |

---

## Global Constraints

### From the design, verbatim, where this branch touches them

- **The workspace keeps rustc 1.98.1.** `rust-toolchain.toml` does not change. PR #127 moved the
  pin from 1.97.1 on 2026-09-12 and rebuilt the six `.wasm` fixtures with it, so this piece starts
  from a tree whose pin and artifacts agree.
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
  code talks to, and its manifest is the compatibility statement.
- **The workspace does not take `solana-sdk` 5.0.0.**
- **`tokio` 1.52.3, `tonic` 0.14.6 and `prost` 0.14.4 do not move.**
- **One chain transaction holds at most 1232 bytes.** The v1 transaction format raises that to
  4096, and this design does not need it.
- **The commitment level is finalized, and it is not configurable.**
- **Nothing in `example-contracts/` or `adversarial-guests/` changes**, so the six `.wasm`
  fixtures keep their bytes.

### How this branch reads four of those lines

- **"The umbrella owns that set".** `altcanton-chain` still names the solana crates it imports
  directly, because Rust needs a direct dependency to name a crate. Each line names the major that
  `solana-client` 4.2.2 resolves, and `solana-transaction-status-client-types` is pinned `=4.2.2`
  beside it.
- **The design's testing section counts groups on the pre-#143 basis.** Its "seventh group" is the
  sixth.
- **The design's `--ticks-per-slot 8` makes "a slot 50 ms".** Measured, a slot takes about 73 ms
  on this machine. The group keeps `--ticks-per-slot 8`. Branch 3.2 owns `--poll-interval-ms`.
- **"`initialize` ... A second call fails, because the address already holds an account."** It
  holds, and `a_second_initialize_fails` checks it.

### This branch's own

- **The compile gate is `cargo check --workspace --all-targets`: exit 0 and zero warnings.**
- **The lint gate runs at the end of every task:** `just --justfile /Users/gyorgybalazsi/alt-canton/justfile
  --working-directory /Users/gyorgybalazsi/alt-canton lint`. It exits 0, its workspace line prints
  exactly the seven pre-existing warning locations, and each `-D warnings` line exits 0. The seven
  are `altcanton-execution/tests/conformance.rs:110`, `altcanton-view/src/pipeline.rs:61` and
  `:508`, `altcanton-view/tests/e2e_multi_participant.rs:73`, `altcanton-ledger/src/lib.rs:28`, and
  `altcanton-ledger/examples/demo.rs:5` and `:7`. The recipe exits 0 whatever the count, so read it.
- **The validator group needs `solana-test-validator` 4.2.2 on PATH.** The harness asserts the
  version. Check with `solana-test-validator --version`.
- **After every validator run, `pgrep -fl solana-test-validator` prints nothing within three
  seconds.** The watchdog polls once a second. A validator still running after a killed test
  binary is killed with `pkill -f 'solana-test-validator --reset --quiet --ledger'`.
- **Never run the validator group beside a Docker group.** A validator holds about 440 MB and
  spawns many threads.
- **A new test is shown to fail, with the output pasted.** Tasks 1, 2 and 3 introduce the
  signatures their tests call, so those tests are written with the code, watched passing, and then
  failed by sabotaging the line each pins. Task 4's tests run red first. The repo's earlier plans
  set this convention.
- **Before any sabotage, stage the task's files.** Restore a sabotaged file from the index with
  `git -C /Users/gyorgybalazsi/alt-canton restore <absolute path>`. **Never restore with
  `git checkout HEAD -- <file>`**, which reads the previous task's commit.
- **`cargo fmt` is not a gate.** Never reformat an existing line. Write a new line in the style of
  the file it joins.
- **Run long commands in the foreground, with a 600000 ms timeout.**
- **No command starts with `cd`.** Use absolute paths, `git -C`, `--manifest-path`, and
  `just --justfile … --working-directory …`.
- **A rust-analyzer instance can hold the shared `target/`.** If a `cargo` command waits on the
  build directory lock for more than a minute, set `CARGO_TARGET_DIR` to a scratchpad path for
  the rest of the task.
- **A commit subject runs to about 70 characters, with no `feat:` or `fix:` prefix.** Every commit
  message ends with the session's attribution lines, as a last `-m`. No commit message carries a
  closing keyword.
- **The implementer works in the canonical checkout, `/Users/gyorgybalazsi/alt-canton`**, on
  `feature/relay-and-submitter` branched from `main` after this plan merges.

---

### Task 1: the relay wire, and what the relay and its members sign

**Files:**
- Create: `crates/altcanton-proto/proto/relay.proto`
- Modify: `crates/altcanton-proto/build.rs`, the `compile_protos` list
- Modify: `crates/altcanton-proto/src/lib.rs`, after `pub mod confirmation_proto`
- Modify: `crates/altcanton-chain/Cargo.toml`, replaced whole
- Modify: `crates/altcanton-chain/src/lib.rs`, the crate doc and one `pub mod`
- Create: `crates/altcanton-chain/src/relay.rs`
- Test: `crates/altcanton-chain/tests/relay_wire.rs`
- Modify: `CLAUDE.md`, the `altcanton-chain` row of the crate table

**Interfaces:**
- Consumes: `altcanton_validation::batch::{Delivered, DeliveryProof, Members, Salt, BatchError}`
  and `altcanton_validation::Hash`, from branch two.
- Produces:
  - `altcanton_proto::relay_proto::{StoreRequest, StoreResponse, FetchRequest, FetchResponse, Leaf, Delivered}`,
    `relay_client::RelayClient<T>` and `relay_server::{Relay, RelayServer}`.
    `StoreRequest { submitter: Vec<u8>, envelopes: Vec<altcanton_proto::Envelope>, salts: Vec<Vec<u8>>, signature: Vec<u8> }`,
    `StoreResponse { root: Vec<u8>, receipt: Vec<u8> }`,
    `FetchRequest { root: Vec<u8>, member: String, signature: Vec<u8> }`,
    `FetchResponse { own: Option<Leaf>, broadcast: Option<Leaf> }`.
  - `pub const altcanton_chain::relay::STORE_DS: &[u8]` and `FETCH_DS: &[u8]`.
  - `pub fn store_message(root: &Hash) -> Vec<u8>`, `pub fn fetch_message(root: &Hash, member: &str) -> Vec<u8>`,
    `pub fn receipt_message(root: &Hash, submitter: &Address) -> [u8; 64]`.
  - `pub struct MemberKeys` with `new<S: Into<String>>(pairs: impl IntoIterator<Item = (S, Address)>) -> Result<MemberKeys, MemberKeysError>`,
    `members(&self) -> Members`, `key_of(&self, id: &str) -> Option<&Address>`, `id_of(&self, key: &Address) -> Option<&str>`.
  - `pub enum MemberKeysError { EmptyId, DuplicateId { id: String }, DuplicateKey { key: String, first: String, second: String } }`.
  - `pub enum WireError { SaltLength(usize), HashLength(usize), KeyLength(usize), SignatureLength(usize), MissingLeaf(&'static str), Batch(BatchError) }`.
  - `pub fn salt_of(b: &[u8]) -> Result<Salt, WireError>`, `hash_of(b: &[u8]) -> Result<Hash, WireError>`,
    `key_of(b: &[u8]) -> Result<Address, WireError>`, `signature_of(b: &[u8]) -> Result<solana_signature::Signature, WireError>`.
  - `pub fn leaf_to_wire(proof: &DeliveryProof) -> relay_proto::Leaf` and
    `leaf_from_wire(leaf: relay_proto::Leaf) -> Result<DeliveryProof, WireError>`.
  - `Address` is `solana_address::Address` 2.6.1, the type `solana_keypair::Keypair::pubkey` returns.

- [ ] **Write the proto.** Create `crates/altcanton-proto/proto/relay.proto`:

```protobuf
syntax = "proto3";
package altcanton.relay;

import "sequencer.proto";

// The relay of the Solana ordering design. A chain orders a batch's 32-byte root, and the relay
// holds the payloads that root commits to. `altcanton_validation::batch` defines the commitment.
service Relay {
  // A member hands over one batch. The relay recomputes the root, writes the batch to disk, and
  // signs `root ‖ submitter`, the receipt the ordering program demands.
  rpc Store(StoreRequest) returns (StoreResponse);
  // A member asks for its own leaf and the broadcast leaf of one ordered root.
  rpc Fetch(FetchRequest) returns (FetchResponse);
}

// `salts` holds one 32-byte salt per leaf, in leaf order: the broadcast leaf first, then every
// member sorted by id. `signature` is the submitter's over "altcanton-relay-store-v1" ‖ root.
message StoreRequest {
  bytes submitter = 1;
  repeated altcanton.sequencer.Envelope envelopes = 2;
  repeated bytes salts = 3;
  bytes signature = 4;
}
message StoreResponse { bytes root = 1; bytes receipt = 2; }

// `signature` is the member's over "altcanton-relay-fetch-v1" ‖ root ‖ member.
message FetchRequest { bytes root = 1; string member = 2; bytes signature = 3; }
message FetchResponse { Leaf own = 1; Leaf broadcast = 2; }
message Leaf { bytes salt = 1; repeated Delivered envelopes = 2; repeated bytes siblings = 3; }
message Delivered { uint32 broadcasts_before = 1; repeated string recipients = 2; bytes payload = 3; }
```

- [ ] **Compile it.** In `crates/altcanton-proto/build.rs`, replace:

```rust
              "proto/confirmation.proto"],
```

  with:

```rust
              "proto/confirmation.proto", "proto/relay.proto"],
```

- [ ] **Expose it.** In `crates/altcanton-proto/src/lib.rs`, replace:

```rust
pub mod confirmation_proto {
    tonic::include_proto!("altcanton.confirmation");
}
```

  with:

```rust
pub mod confirmation_proto {
    tonic::include_proto!("altcanton.confirmation");
}

pub mod relay_proto {
    tonic::include_proto!("altcanton.relay");
}
```

- [ ] **Give `altcanton-chain` its new dependencies.** Replace `crates/altcanton-chain/Cargo.toml`
  whole. `solana-address` moves from `[dev-dependencies]` to `[dependencies]`, with its feature.

```toml
[package]
name = "altcanton-chain"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-proto = { path = "../altcanton-proto" }
altcanton-validation = { path = "../altcanton-validation" }
solana-address = { version = "2.6.1", features = ["curve25519"] }
# `verify` is what lets the relay and a member check an ed25519 signature.
solana-signature = { version = "3.4", features = ["verify"] }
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
# The program tests. `litesvm` registers no ed25519 precompile without `precompiles`, and every
# receipt then fails before the program runs. The rest are the majors `litesvm` 0.16.0 itself uses.
litesvm = { version = "=0.16.0", features = ["precompiles"] }
sha2 = { workspace = true }
solana-account = "4.3.0"
solana-ed25519-program = "3.0.0"
solana-instruction = "3.4.0"
solana-keypair = "3.1.2"
solana-message = "4.2.4"
solana-sdk-ids = "3.1.0"
solana-signer = "3.0.1"
solana-transaction = "4.1.5"
solana-transaction-error = "3.3.1"
```

- [ ] **Register the module.** Replace `crates/altcanton-chain/src/lib.rs`'s first eight lines, the
  crate doc through `use tonic::transport::Channel;`, with:

```rust
//! Ordering, behind one seam. A node hands a batch of envelopes to an [`Orderer`] and gets back
//! the sequence the network assigned it. The synchronizer's gRPC client implements it here. The
//! Solana ordering design adds a chain behind the same trait, and [`relay`] holds what that
//! design's relay and its members agree on. This crate exists apart from
//! `altcanton-sync` and `altcanton-participant` because both need the trait, and neither may
//! depend on the other.

use altcanton_proto::{Envelope, SequencerClient, SubmitRequest};
use tonic::transport::Channel;

pub mod relay;
```

- [ ] **Write `relay.rs`.** Create `crates/altcanton-chain/src/relay.rs`:

```rust
//! What the relay and its members agree on: the bytes each one signs, the member-key map, and the
//! wire's conversions to `altcanton_validation::batch`.
//!
//! **Both halves read this module.** The relay service lives in `altcanton-sync` and the submitter
//! lives here. A signed message built in two places could drift, and every store or fetch would
//! then fail with a signature error that names neither copy.

use altcanton_proto::relay_proto;
use altcanton_validation::batch::{Delivered, DeliveryProof, Members, Salt, BatchError};
use altcanton_validation::Hash;
use solana_address::Address;
use std::collections::BTreeMap;

/// The prefix a submitter signs before a batch root, to store that batch.
pub const STORE_DS: &[u8] = b"altcanton-relay-store-v1";
/// The prefix a member signs before a root and its own id, to fetch its leaf.
pub const FETCH_DS: &[u8] = b"altcanton-relay-fetch-v1";

/// What a submitter signs to store a batch.
pub fn store_message(root: &Hash) -> Vec<u8> {
    let mut m = STORE_DS.to_vec();
    m.extend_from_slice(&root.0);
    m
}

/// What a member signs to fetch its leaf. The id is the last field, so it needs no length prefix.
pub fn fetch_message(root: &Hash, member: &str) -> Vec<u8> {
    let mut m = FETCH_DS.to_vec();
    m.extend_from_slice(&root.0);
    m.extend_from_slice(member.as_bytes());
    m
}

/// The receipt: `root ‖ submitter`, the exact 64 bytes the ordering program pins.
pub fn receipt_message(root: &Hash, submitter: &Address) -> [u8; 64] {
    let mut m = [0u8; 64];
    m[..32].copy_from_slice(&root.0);
    m[32..].copy_from_slice(submitter.as_ref());
    m
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum MemberKeysError {
    #[error("the member-key map names the empty id, which the broadcast leaf reserves")]
    EmptyId,
    #[error("the member-key map names {id} twice")]
    DuplicateId { id: String },
    #[error("the member-key map gives {key} to both {first} and {second}")]
    DuplicateKey { key: String, first: String, second: String },
}

/// Every member's id and its Solana public key. A reader maps a chain signer back to an id with
/// it, and the relay checks a signature against it.
///
/// **One key belongs to one id.** A key shared by two ids would let the chain attribute one
/// member's order to the other, so the map refuses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberKeys {
    by_id: BTreeMap<String, Address>,
}

impl MemberKeys {
    pub fn new<S: Into<String>>(pairs: impl IntoIterator<Item = (S, Address)>)
        -> Result<MemberKeys, MemberKeysError>
    {
        let mut by_id: BTreeMap<String, Address> = BTreeMap::new();
        for (id, key) in pairs {
            let id = id.into();
            if id.is_empty() { return Err(MemberKeysError::EmptyId); }
            if let Some((first, _)) = by_id.iter().find(|(_, k)| **k == key) {
                return Err(MemberKeysError::DuplicateKey { key: key.to_string(), first: first.clone(),
                    second: id });
            }
            if by_id.insert(id.clone(), key).is_some() {
                return Err(MemberKeysError::DuplicateId { id });
            }
        }
        Ok(MemberKeys { by_id })
    }

    /// The batch commitment's member list. It cannot fail: the map already refused an empty id
    /// and a duplicate one, which are the two things `Members::new` refuses.
    pub fn members(&self) -> Members {
        Members::new(self.by_id.keys().cloned()).expect("MemberKeys refuses what Members refuses")
    }

    pub fn key_of(&self, id: &str) -> Option<&Address> { self.by_id.get(id) }

    pub fn id_of(&self, key: &Address) -> Option<&str> {
        self.by_id.iter().find(|(_, k)| *k == key).map(|(id, _)| id.as_str())
    }
}

/// A wire value that does not decode into the batch commitment's types.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("a salt must be 32 bytes, and one was {0}")]
    SaltLength(usize),
    #[error("a hash must be 32 bytes, and one was {0}")]
    HashLength(usize),
    #[error("a public key must be 32 bytes, and one was {0}")]
    KeyLength(usize),
    #[error("a signature must be 64 bytes, and one was {0}")]
    SignatureLength(usize),
    #[error("the response carries no {0} leaf")]
    MissingLeaf(&'static str),
    #[error(transparent)]
    Batch(#[from] BatchError),
}

pub fn salt_of(b: &[u8]) -> Result<Salt, WireError> {
    b.try_into().map_err(|_| WireError::SaltLength(b.len()))
}

pub fn hash_of(b: &[u8]) -> Result<Hash, WireError> {
    Ok(Hash(b.try_into().map_err(|_| WireError::HashLength(b.len()))?))
}

pub fn key_of(b: &[u8]) -> Result<Address, WireError> {
    let a: [u8; 32] = b.try_into().map_err(|_| WireError::KeyLength(b.len()))?;
    Ok(Address::from(a))
}

pub fn signature_of(b: &[u8]) -> Result<solana_signature::Signature, WireError> {
    let a: [u8; 64] = b.try_into().map_err(|_| WireError::SignatureLength(b.len()))?;
    Ok(solana_signature::Signature::from(a))
}

pub fn leaf_to_wire(proof: &DeliveryProof) -> relay_proto::Leaf {
    relay_proto::Leaf {
        salt: proof.salt.to_vec(),
        envelopes: proof.envelopes.iter().map(|e| relay_proto::Delivered {
            broadcasts_before: e.broadcasts_before,
            recipients: e.recipients.clone(),
            payload: e.payload.clone(),
        }).collect(),
        siblings: proof.siblings.iter().map(|h| h.0.to_vec()).collect(),
    }
}

pub fn leaf_from_wire(leaf: relay_proto::Leaf) -> Result<DeliveryProof, WireError> {
    Ok(DeliveryProof {
        salt: salt_of(&leaf.salt)?,
        envelopes: leaf.envelopes.into_iter().map(|e| Delivered {
            broadcasts_before: e.broadcasts_before,
            recipients: e.recipients,
            payload: e.payload,
        }).collect(),
        siblings: leaf.siblings.iter().map(|s| hash_of(s)).collect::<Result<_, _>>()?,
    })
}
```

- [ ] **Write the tests.** Create `crates/altcanton-chain/tests/relay_wire.rs`. The leaf fixture has
  two envelopes, a two-recipient list out of order, non-zero broadcasts-before counts, a non-zero
  salt and two siblings, so no field equals what a dropped field decodes to.

```rust
//! The relay's shared half: the member-key map, the signed messages, and the leaf conversions.

use altcanton_chain::relay::{self, MemberKeys, MemberKeysError, WireError};
use altcanton_proto::relay_proto;
use altcanton_validation::batch::{Delivered, DeliveryProof};
use altcanton_validation::Hash;
use solana_keypair::Keypair;
use solana_signer::Signer;

#[test]
fn the_map_refuses_the_empty_id() {
    assert_eq!(MemberKeys::new([("", Keypair::new().pubkey())]).unwrap_err(), MemberKeysError::EmptyId);
}

#[test]
fn the_map_refuses_an_id_named_twice() {
    let err = MemberKeys::new([("p1", Keypair::new().pubkey()), ("p1", Keypair::new().pubkey())]).unwrap_err();
    assert_eq!(err, MemberKeysError::DuplicateId { id: "p1".into() });
}

#[test]
fn the_map_refuses_one_key_for_two_ids() {
    let key = Keypair::new().pubkey();
    let err = MemberKeys::new([("p1", key), ("p2", key)]).unwrap_err();
    assert!(matches!(err, MemberKeysError::DuplicateKey { ref first, ref second, .. }
        if first == "p1" && second == "p2"), "{err}");
}

#[test]
fn the_map_looks_up_both_ways_and_yields_the_batch_member_list() {
    let (a, b) = (Keypair::new().pubkey(), Keypair::new().pubkey());
    let keys = MemberKeys::new([("p2", b), ("p1", a)]).unwrap();
    assert_eq!(keys.key_of("p1"), Some(&a));
    assert_eq!(keys.id_of(&b), Some("p2"));
    assert_eq!(keys.id_of(&Keypair::new().pubkey()), None);
    let members = keys.members();
    assert_eq!(members.leaf_count(), 3);
    assert_eq!(members.position_of("p1"), Some(1));
    assert_eq!(members.position_of("p2"), Some(2));
}

#[test]
fn neither_signing_prefix_is_a_prefix_of_the_other() {
    assert!(!relay::STORE_DS.starts_with(relay::FETCH_DS));
    assert!(!relay::FETCH_DS.starts_with(relay::STORE_DS));
}

#[test]
fn each_signed_message_is_bound_to_what_it_names() {
    let root = Hash([1; 32]);
    let base = relay::fetch_message(&root, "p1");
    assert_ne!(base, relay::fetch_message(&Hash([2; 32]), "p1"));
    assert_ne!(base, relay::fetch_message(&root, "p2"));
    assert_ne!(relay::store_message(&root), relay::store_message(&Hash([2; 32])));
}

#[test]
fn the_receipt_is_root_then_submitter() {
    let key = Keypair::new().pubkey();
    let m = relay::receipt_message(&Hash([4; 32]), &key);
    assert_eq!(&m[..32], &[4; 32]);
    assert_eq!(&m[32..], key.as_ref());
}

#[test]
fn a_leaf_survives_the_wire_with_every_field() {
    let proof = DeliveryProof {
        salt: [7; 32],
        envelopes: vec![
            Delivered { broadcasts_before: 2, recipients: vec!["p2".into(), "p1".into()], payload: b"one".to_vec() },
            Delivered { broadcasts_before: 3, recipients: vec!["p1".into()], payload: b"two".to_vec() },
        ],
        siblings: vec![Hash([8; 32]), Hash([9; 32])],
    };
    assert_eq!(relay::leaf_from_wire(relay::leaf_to_wire(&proof)).unwrap(), proof);
}

#[test]
fn a_leaf_with_a_short_salt_or_sibling_does_not_decode() {
    let leaf = |salt: Vec<u8>, sibling: Vec<u8>| relay_proto::Leaf { salt, envelopes: vec![], siblings: vec![sibling] };
    assert_eq!(relay::leaf_from_wire(leaf(vec![7; 31], vec![8; 32])).unwrap_err(), WireError::SaltLength(31));
    assert_eq!(relay::leaf_from_wire(leaf(vec![7; 32], vec![8; 33])).unwrap_err(), WireError::HashLength(33));
}
```

- [ ] **Run them, watch them pass.**
  `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-chain --test relay_wire`
  Expected: `test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`.

- [ ] **Fail each by sabotage.** Stage the task's files first. Apply one row, run the command above,
  read the red, restore the file from the index, and take the next row. All in
  `crates/altcanton-chain/src/relay.rs`. Measured in the spike:

| Row | Replace | With | Red |
|---|---|---|---|
| W1 | `            if id.is_empty() { return Err(MemberKeysError::EmptyId); }` | nothing (delete the line) | 1: `the_map_refuses_the_empty_id` |
| W2 | `by_id.iter().find(\|(_, k)\| **k == key)` | `by_id.iter().find(\|(_, k)\| **k == key && false)` | 1: `the_map_refuses_one_key_for_two_ids` |
| W3 | `if by_id.insert(id.clone(), key).is_some() {` | `if by_id.insert(id.clone(), key).is_some() && false {` | 1: `the_map_refuses_an_id_named_twice` |
| W4 | `    m.extend_from_slice(member.as_bytes());` | `    let _ = member;` | 1: `each_signed_message_is_bound_to_what_it_names` |
| W5 | in `store_message`, `    m.extend_from_slice(&root.0);` | `    let _ = root;` | 1: `each_signed_message_is_bound_to_what_it_names` |
| W6 | in `leaf_to_wire`, `broadcasts_before: e.broadcasts_before,` | `broadcasts_before: 0,` | 1: `a_leaf_survives_the_wire_with_every_field` |
| W7 | `m[..32].copy_from_slice(&root.0);` and `m[32..].copy_from_slice(submitter.as_ref());` | the two slices swapped: `m[..32]` takes `submitter.as_ref()`, `m[32..]` takes `&root.0` | 1: `the_receipt_is_root_then_submitter` |
| W8 | `        siblings: leaf.siblings.iter().map(\|s\| hash_of(s)).collect::<Result<_, _>>()?,` | `        siblings: { let _ = leaf.siblings; Vec::new() },` | 2: `a_leaf_with_a_short_salt_or_sibling_does_not_decode`, `a_leaf_survives_the_wire_with_every_field` |

  **From Task 2 on, four rows redden more.** W5 also reddens
  `a_store_whose_signature_covers_another_root_is_refused`. W6 and W8 each also redden
  `a_restarted_relay_serves_a_batch_it_stored_before`,
  `a_stored_batch_is_fetched_back_and_verifies_against_the_root` and
  `each_member_fetches_its_own_leaf`. W4 and W7 redden nothing in `relay_service.rs`, because the
  relay and its client call the same function.

- [ ] **Update `CLAUDE.md`.** In `CLAUDE.md`, replace:

```markdown
It holds the ordering program's address and the program's LiteSVM tests, which load the committed `.so`.
```

  with:

```markdown
It holds the ordering program's address and the program's LiteSVM tests, which load the committed `.so`. `altcanton_chain::relay` holds what the Solana ordering design's relay and its members agree on: the bytes each one signs, the member-key map, and the wire's conversions to the batch commitment.
```

- [ ] **Run the compile gate and the lint gate.** `cargo check --manifest-path
  /Users/gyorgybalazsi/alt-canton/Cargo.toml --workspace --all-targets` exits 0 with no `warning`
  line. The lint gate prints the seven locations. `Cargo.lock` gains two lines.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/Cargo.lock /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/Cargo.toml /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/src/relay.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/relay_wire.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-proto/build.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-proto/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-proto/proto/relay.proto
git -C /Users/gyorgybalazsi/alt-canton commit -m "Add the relay wire and what the relay and its members sign" -m "<attribution lines>"
```

---

### Task 2: the relay service

**Files:**
- Modify: `crates/altcanton-sync/Cargo.toml`, `[dependencies]`
- Modify: `crates/altcanton-sync/src/lib.rs`, one `pub mod` and one `pub use`
- Create: `crates/altcanton-sync/src/relay.rs`
- Test: `crates/altcanton-sync/tests/relay_service.rs`
- Modify: `CLAUDE.md`, the `altcanton-sync` row of the crate table
- Modify: `CHANGELOG.md`, under `## [Unreleased]` → `### Added`

**Interfaces:**
- Consumes: everything Task 1 produces.
- Produces:
  - `pub struct altcanton_sync::RelayService`, re-exported from `altcanton_sync::relay`.
  - `impl RelayService { pub fn new(keypair: Arc<Keypair>, keys: MemberKeys, dir: PathBuf) -> RelayService }`.
    `dir` must exist.
  - `impl altcanton_proto::relay_proto::relay_server::Relay for RelayService`, answering:
    `Store` with `PermissionDenied` for a key outside the map, `InvalidArgument` for a malformed
    field, a salt count off by any amount or a recipient outside the map, `Unauthenticated` for a
    signature that does not verify, and `Internal` when the write fails; `Fetch` with
    `PermissionDenied` for an id outside the map (the broadcast key `""` included),
    `Unauthenticated` for a bad signature, `NotFound` for a root never stored, and `Internal` for a
    file that does not decode or no longer hashes to its name.
  - A batch file at `<dir>/<hex root>.batch`, written through `<dir>/<hex root>.<pid>.tmp`.

- [ ] **Add the dependencies.** In `crates/altcanton-sync/Cargo.toml`, replace:

```toml
altcanton-validation = { path = "../altcanton-validation" }
tokio = { workspace = true }
```

  with:

```toml
altcanton-validation = { path = "../altcanton-validation" }
prost = { workspace = true }
solana-keypair = "3.1.2"
solana-signer = "3.0.1"
tokio = { workspace = true }
```

- [ ] **Register the module.** In `crates/altcanton-sync/src/lib.rs`, replace:

```rust
pub mod mediator;
pub mod sequencer;
```

  with:

```rust
pub mod mediator;
pub mod relay;
pub mod sequencer;
``` Then in `crates/altcanton-sync/src/lib.rs`, replace:

```rust
pub use config::SyncConfig;
```

  with:

```rust
pub use config::SyncConfig;
pub use relay::RelayService;
```

- [ ] **Write `relay.rs`.** Create `crates/altcanton-sync/src/relay.rs`:

```rust
//! The relay of the Solana ordering design, as a gRPC service.
//!
//! **The relay proves it holds a batch before the batch can be ordered.** `Store` writes the
//! batch to disk and only then signs `root ‖ submitter`, the receipt the ordering program demands.
//! A member that later cannot fetch an ordered batch therefore knows the fault is the relay's.
//!
//! **Nothing prunes the batch directory.** The pilot accepted that on 2026-09-12, and issue #128
//! carries the retention rule.

use altcanton_chain::relay::{self, MemberKeys};
use altcanton_proto::relay_proto::relay_server::Relay;
use altcanton_proto::relay_proto::{FetchRequest, FetchResponse, StoreRequest, StoreResponse};
use altcanton_validation::batch::{Batch, Members, BROADCAST};
use altcanton_validation::Hash;
use prost::Message;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::PathBuf;
use std::sync::Arc;
use tonic::{Request, Response, Status};

use crate::sequencer::SYNCHRONIZER;

pub struct RelayService {
    keypair: Arc<Keypair>,
    keys: MemberKeys,
    members: Members,
    dir: PathBuf,
}

impl RelayService {
    /// `dir` must exist. The service writes one file per root into it.
    pub fn new(keypair: Arc<Keypair>, keys: MemberKeys, dir: PathBuf) -> RelayService {
        let members = keys.members();
        RelayService { keypair, keys, members, dir }
    }

    fn path_of(&self, root: &Hash) -> PathBuf { self.dir.join(format!("{root}.batch")) }

    /// The batch a stored request commits to, rebuilt from its envelopes and salts.
    fn batch_of(&self, stored: &StoreRequest) -> Result<Batch, Status> {
        let salts = stored.salts.iter().map(|s| relay::salt_of(s)).collect::<Result<Vec<_>, _>>()
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        Batch::new(&self.members, &salts,
            stored.envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice())))
            .map_err(|e| Status::invalid_argument(e.to_string()))
    }

    /// Write-then-rename, so a relay that dies mid-write leaves no partial batch under the root's
    /// name. `sync_all` before the rename, so the receipt never names bytes still in a buffer.
    fn persist(&self, root: &Hash, stored: &StoreRequest) -> std::io::Result<()> {
        let path = self.path_of(root);
        if path.exists() {
            // The root commits to every envelope and every salt, so an existing file under this
            // name holds this batch already.
            return Ok(());
        }
        let tmp = self.dir.join(format!("{root}.{}.tmp", std::process::id()));
        let mut file = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut file, &stored.encode_to_vec())?;
        file.sync_all()?;
        std::fs::rename(&tmp, &path)
    }
}

#[tonic::async_trait]
impl Relay for RelayService {
    async fn store(&self, request: Request<StoreRequest>) -> Result<Response<StoreResponse>, Status> {
        let stored = request.into_inner();
        let submitter = relay::key_of(&stored.submitter).map_err(|e| Status::invalid_argument(e.to_string()))?;
        // Only a member may store. A stranger would otherwise fill the directory, and holding a
        // receipt would let it order.
        let Some(id) = self.keys.id_of(&submitter).map(str::to_string) else {
            return Err(Status::permission_denied(format!("{submitter} is not a member's key")));
        };
        let root = self.batch_of(&stored)?.root();
        let signature = relay::signature_of(&stored.signature)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        if !signature.verify(submitter.as_ref(), &relay::store_message(&root)) {
            return Err(Status::unauthenticated(format!("the store signature does not verify under {id}'s key")));
        }
        if let Err(e) = self.persist(&root, &stored) {
            tracing::error!(node = SYNCHRONIZER, %root, error = %e, "the relay could not write a batch");
            return Err(Status::internal(format!("writing batch {root}: {e}")));
        }
        let receipt = self.keypair.sign_message(&relay::receipt_message(&root, &submitter));
        tracing::info!(node = SYNCHRONIZER, submitter = %id, %root, "relay stored a batch");
        Ok(Response::new(StoreResponse { root: root.0.to_vec(), receipt: receipt.as_ref().to_vec() }))
    }

    async fn fetch(&self, request: Request<FetchRequest>) -> Result<Response<FetchResponse>, Status> {
        let req = request.into_inner();
        let root = relay::hash_of(&req.root).map_err(|e| Status::invalid_argument(e.to_string()))?;
        let Some(key) = self.keys.key_of(&req.member) else {
            return Err(Status::permission_denied(format!("{} is not a member", req.member)));
        };
        let signature = relay::signature_of(&req.signature)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        if !signature.verify(key.as_ref(), &relay::fetch_message(&root, &req.member)) {
            return Err(Status::unauthenticated(format!("the fetch signature does not verify under {}'s key",
                req.member)));
        }
        let bytes = match std::fs::read(self.path_of(&root)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Status::not_found(format!("no batch under root {root}")));
            }
            Err(e) => return Err(Status::internal(format!("reading batch {root}: {e}"))),
        };
        let stored = StoreRequest::decode(bytes.as_slice())
            .map_err(|e| Status::internal(format!("batch {root} does not decode: {e}")))?;
        let batch = self.batch_of(&stored)?;
        // A file whose bytes no longer hash to its name was damaged on disk.
        if batch.root() != root {
            return Err(Status::internal(format!("batch {root} on disk hashes to {}", batch.root())));
        }
        let own = batch.prove(&req.member).expect("a member of the map is a member of the batch");
        let broadcast = batch.prove(BROADCAST).expect("every batch has a broadcast leaf");
        Ok(Response::new(FetchResponse {
            own: Some(relay::leaf_to_wire(&own)),
            broadcast: Some(relay::leaf_to_wire(&broadcast)),
        }))
    }
}
```

- [ ] **Write the tests.** Create `crates/altcanton-sync/tests/relay_service.rs`. The fixture's
  salts are distinct and non-zero, one envelope has two recipients listed out of order, three
  members each receive something, and the broadcasts-before counts include 1.

```rust
//! The relay service over a real gRPC connection, with no chain. A submitter's store and a
//! member's fetch are built by hand here, so every refusal can be aimed at one field.
//!
//! **Every fixture value differs from what a dropped field decodes to.** The salts are distinct and
//! non-zero, one envelope has two recipients, and the broadcasts-before counts are not all zero.

use altcanton_chain::relay::{self, MemberKeys};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::RelayServer;
use altcanton_proto::relay_proto::{FetchRequest, StoreRequest};
use altcanton_proto::Envelope;
use altcanton_sync::RelayService;
use altcanton_validation::batch::{self, Batch, Delivered, Salt, BROADCAST};
use altcanton_validation::Hash;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::PathBuf;
use std::sync::Arc;
use tonic::transport::{Channel, Server};
use tonic::Code;

struct Net {
    relay: Arc<Keypair>,
    alice: Keypair,
    bob: Keypair,
    mediator: Keypair,
    keys: MemberKeys,
    dir: PathBuf,
}

impl Net {
    fn new() -> Net {
        let (alice, bob, mediator) = (Keypair::new(), Keypair::new(), Keypair::new());
        let keys = MemberKeys::new([("p1", alice.pubkey()), ("p2", bob.pubkey()),
            ("mediator", mediator.pubkey())]).unwrap();
        let dir = std::env::temp_dir().join(format!("altcanton-relay-{}", Keypair::new().pubkey()));
        std::fs::create_dir(&dir).unwrap();
        Net { relay: Arc::new(Keypair::new()), alice, bob, mediator, keys, dir }
    }

    /// A relay on a fresh port over this net's directory. A second call is a restarted relay.
    async fn serve(&self) -> RelayClient<Channel> {
        serve_at(RelayService::new(self.relay.clone(), self.keys.clone(), self.dir.clone())).await
    }
}

impl Drop for Net {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

async fn serve_at(service: RelayService) -> RelayClient<Channel> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(RelayServer::new(service))
        .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)));
    RelayClient::connect(format!("http://{addr}")).await.unwrap()
}

fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

fn envelopes() -> Vec<Envelope> {
    vec![
        Envelope::to(s(&["p2", "p1"]), b"to p1 and p2".to_vec()),
        Envelope::broadcast(b"broadcast one".to_vec()),
        Envelope::to(s(&["p1"]), b"to p1".to_vec()),
        Envelope::to(s(&["mediator"]), b"to the mediator".to_vec()),
        Envelope::broadcast(b"broadcast two".to_vec()),
    ]
}

/// Four leaves: the broadcast leaf and three members.
fn salts() -> Vec<Salt> { (0..4).map(|i| [i as u8 + 7; 32]).collect() }

fn root_of(net: &Net, envelopes: &[Envelope], salts: &[Salt]) -> Hash {
    Batch::new(&net.keys.members(), salts,
        envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice()))).unwrap().root()
}

fn store_request(submitter: &Keypair, signer: &Keypair, root: &Hash, envelopes: Vec<Envelope>,
    salts: &[Salt]) -> StoreRequest
{
    StoreRequest {
        submitter: submitter.pubkey().to_bytes().to_vec(),
        envelopes,
        salts: salts.iter().map(|s| s.to_vec()).collect(),
        signature: signer.sign_message(&relay::store_message(root)).as_ref().to_vec(),
    }
}

fn fetch_request(signer: &Keypair, root: &Hash, member: &str) -> FetchRequest {
    FetchRequest {
        root: root.0.to_vec(),
        member: member.to_string(),
        signature: signer.sign_message(&relay::fetch_message(root, member)).as_ref().to_vec(),
    }
}

/// Store the fixture as `p1`, and return its root.
async fn store_fixture(net: &Net, client: &mut RelayClient<Channel>) -> Hash {
    let root = root_of(net, &envelopes(), &salts());
    client.store(store_request(&net.alice, &net.alice, &root, envelopes(), &salts())).await.unwrap();
    root
}

fn delivered(before: u32, recipients: &[&str], payload: &[u8]) -> Delivered {
    Delivered { broadcasts_before: before, recipients: s(recipients), payload: payload.to_vec() }
}

#[tokio::test]
async fn a_stored_batch_is_fetched_back_and_verifies_against_the_root() {
    let net = Net::new();
    let mut client = net.serve().await;
    let root = root_of(&net, &envelopes(), &salts());

    let stored = client.store(store_request(&net.alice, &net.alice, &root, envelopes(), &salts()))
        .await.unwrap().into_inner();
    assert_eq!(relay::hash_of(&stored.root).unwrap(), root);
    let receipt = relay::signature_of(&stored.receipt).unwrap();
    assert!(receipt.verify(net.relay.pubkey().as_ref(), &relay::receipt_message(&root, &net.alice.pubkey())),
        "the receipt must be the relay's signature over root and submitter");

    let fetched = client.fetch(fetch_request(&net.bob, &root, "p2")).await.unwrap().into_inner();
    let members = net.keys.members();
    let own = batch::verify(&root, &members, "p2",
        &relay::leaf_from_wire(fetched.own.unwrap()).unwrap()).unwrap();
    let broadcasts = batch::verify(&root, &members, BROADCAST,
        &relay::leaf_from_wire(fetched.broadcast.unwrap()).unwrap()).unwrap();
    assert_eq!(batch::interleave(&own, &broadcasts).unwrap(), vec![
        delivered(0, &["p2", "p1"], b"to p1 and p2"),
        delivered(0, &[], b"broadcast one"),
        delivered(1, &[], b"broadcast two"),
    ]);
}

#[tokio::test]
async fn each_member_fetches_its_own_leaf() {
    let net = Net::new();
    let mut client = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    let fetched = client.fetch(fetch_request(&net.mediator, &root, "mediator")).await.unwrap().into_inner();
    let own = batch::verify(&root, &net.keys.members(), "mediator",
        &relay::leaf_from_wire(fetched.own.unwrap()).unwrap()).unwrap();
    assert_eq!(own, vec![delivered(1, &["mediator"], b"to the mediator")]);
}

#[tokio::test]
async fn a_restarted_relay_serves_a_batch_it_stored_before() {
    let net = Net::new();
    let root = store_fixture(&net, &mut net.serve().await).await;
    let mut restarted = net.serve().await;
    let fetched = restarted.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap().into_inner();
    let own = batch::verify(&root, &net.keys.members(), "p1",
        &relay::leaf_from_wire(fetched.own.unwrap()).unwrap()).unwrap();
    assert_eq!(own.len(), 2);
}

#[tokio::test]
async fn a_store_from_a_key_outside_the_map_is_refused() {
    let net = Net::new();
    let mut client = net.serve().await;
    let stranger = Keypair::new();
    let root = root_of(&net, &envelopes(), &salts());
    let err = client.store(store_request(&stranger, &stranger, &root, envelopes(), &salts())).await.unwrap_err();
    assert_eq!(err.code(), Code::PermissionDenied, "{err}");
}

#[tokio::test]
async fn a_store_signed_by_another_members_key_is_refused() {
    let net = Net::new();
    let mut client = net.serve().await;
    let root = root_of(&net, &envelopes(), &salts());
    let err = client.store(store_request(&net.alice, &net.bob, &root, envelopes(), &salts())).await.unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
}

#[tokio::test]
async fn a_store_whose_signature_covers_another_root_is_refused() {
    let net = Net::new();
    let mut client = net.serve().await;
    let other = root_of(&net, &envelopes()[..1], &salts());
    let err = client.store(store_request(&net.alice, &net.alice, &other, envelopes(), &salts())).await.unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
}

#[tokio::test]
async fn a_store_with_a_salt_missing_is_refused() {
    let net = Net::new();
    let mut client = net.serve().await;
    let root = root_of(&net, &envelopes(), &salts());
    let err = client.store(store_request(&net.alice, &net.alice, &root, envelopes(), &salts()[..3]))
        .await.unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(err.message().contains("salts"), "{err}");
}

#[tokio::test]
async fn a_store_naming_a_recipient_outside_the_map_is_refused() {
    let net = Net::new();
    let mut client = net.serve().await;
    let mut bad = envelopes();
    bad.push(Envelope::to(s(&["p9"]), b"to nobody".to_vec()));
    let err = client.store(store_request(&net.alice, &net.alice, &Hash([1; 32]), bad, &salts()))
        .await.unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(err.message().contains("p9"), "{err}");
}

#[tokio::test]
async fn a_relay_that_cannot_write_the_batch_issues_no_receipt() {
    let net = Net::new();
    let missing = net.dir.join("absent");
    let mut client = serve_at(RelayService::new(net.relay.clone(), net.keys.clone(), missing)).await;
    let root = root_of(&net, &envelopes(), &salts());
    let err = client.store(store_request(&net.alice, &net.alice, &root, envelopes(), &salts())).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal, "{err}");
}

#[tokio::test]
async fn a_store_writes_the_batch_under_its_root() {
    let net = Net::new();
    let root = store_fixture(&net, &mut net.serve().await).await;
    assert!(net.dir.join(format!("{root}.batch")).is_file());
    let names: Vec<_> = std::fs::read_dir(&net.dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 1, "no temporary file may remain: {names:?}");
}

#[tokio::test]
async fn a_fetch_signed_by_another_member_is_refused() {
    let net = Net::new();
    let mut client = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    let err = client.fetch(fetch_request(&net.bob, &root, "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
}

#[tokio::test]
async fn a_fetch_whose_signature_covers_another_root_is_refused() {
    let net = Net::new();
    let mut client = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    let mut request = fetch_request(&net.alice, &Hash([3; 32]), "p1");
    request.root = root.0.to_vec();
    let err = client.fetch(request).await.unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
}

#[tokio::test]
async fn a_fetch_for_a_non_member_or_the_broadcast_key_is_refused() {
    let net = Net::new();
    let mut client = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    for member in ["p9", BROADCAST] {
        let err = client.fetch(fetch_request(&net.alice, &root, member)).await.unwrap_err();
        assert_eq!(err.code(), Code::PermissionDenied, "{member:?}: {err}");
    }
}

#[tokio::test]
async fn a_fetch_for_a_root_never_stored_is_not_found() {
    let net = Net::new();
    let mut client = net.serve().await;
    let err = client.fetch(fetch_request(&net.alice, &Hash([5; 32]), "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::NotFound, "{err}");
}

#[tokio::test]
async fn a_batch_damaged_on_disk_is_not_served() {
    let net = Net::new();
    let mut client = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    let other = root_of(&net, &envelopes()[..2], &salts());
    client.store(store_request(&net.alice, &net.alice, &other, envelopes()[..2].to_vec(), &salts()))
        .await.unwrap();
    std::fs::copy(net.dir.join(format!("{other}.batch")), net.dir.join(format!("{root}.batch"))).unwrap();
    let err = client.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal, "{err}");
}
```

- [ ] **Run them, watch them pass.**
  `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-sync --test relay_service`
  Expected: `test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`.

- [ ] **Fail each by sabotage.** The same procedure as Task 1. All in
  `crates/altcanton-sync/src/relay.rs`. Measured in the spike:

| Row | Replace | With | Red |
|---|---|---|---|
| R1 | the `let Some(id) = self.keys.id_of(&submitter).map(str::to_string) else { … };` block | `let id = self.keys.id_of(&submitter).map(str::to_string).unwrap_or_default();` | 1: `a_store_from_a_key_outside_the_map_is_refused` |
| R2 | `if !signature.verify(submitter.as_ref(), &relay::store_message(&root)) {` | `if false && !signature.verify(submitter.as_ref(), &relay::store_message(&root)) {` | 2: `a_store_whose_signature_covers_another_root_is_refused`, `a_store_signed_by_another_members_key_is_refused` |
| R3 | `        if let Err(e) = self.persist(&root, &stored) {` | `        let _ = self.persist(&root, &stored);` then, on the next line, `        if let Err(e) = Ok::<(), std::io::Error>(()) {` | 1: `a_relay_that_cannot_write_the_batch_issues_no_receipt` |
| R4 | `let tmp = self.dir.join(format!("{root}.{}.tmp", std::process::id()));` | `let tmp = path.clone();` | **0, a named accept** |
| R5 | `        if path.exists() {` | `        if false {` | **0, a named accept** |
| R6 | `        file.sync_all()?;` | nothing (delete the line) | **0, a named accept** |
| R7 | `let receipt = self.keypair.sign_message(&relay::receipt_message(&root, &submitter));` | `let receipt = self.keypair.sign_message(&root.0);` | 1: `a_stored_batch_is_fetched_back_and_verifies_against_the_root` |
| R8 | `if !signature.verify(key.as_ref(), &relay::fetch_message(&root, &req.member)) {` | `if false && !signature.verify(key.as_ref(), &relay::fetch_message(&root, &req.member)) {` | 2: `a_fetch_signed_by_another_member_is_refused`, `a_fetch_whose_signature_covers_another_root_is_refused` |
| R9 | `        if batch.root() != root {` | `        if false {` | 1: `a_batch_damaged_on_disk_is_not_served` |
| R10 | `let own = batch.prove(&req.member)` | `let own = batch.prove(BROADCAST)` | 3: `a_restarted_relay_serves_a_batch_it_stored_before`, `a_stored_batch_is_fetched_back_and_verifies_against_the_root`, `each_member_fetches_its_own_leaf` |
| R11 | `Err(e) if e.kind() == std::io::ErrorKind::NotFound => {` | `Err(e) if e.kind() == std::io::ErrorKind::NotFound && false => {` | 1: `a_fetch_for_a_root_never_stored_is_not_found` |
| R12 | `let Some(key) = self.keys.key_of(&req.member) else {` | `let fallback = self.keys.key_of("p1").copied();` then, on the next line, `let Some(key) = self.keys.key_of(&req.member).or(fallback.as_ref()) else {` | 1: `a_fetch_for_a_non_member_or_the_broadcast_key_is_refused` |

- [ ] **Update `CLAUDE.md`.** In `CLAUDE.md`, replace:

```markdown
`altcanton-sync::mediator` holds the informee tree's checks, the aggregation, the deadlines and the verdict. |
```

  with:

```markdown
`altcanton-sync::mediator` holds the informee tree's checks, the aggregation, the deadlines and the verdict. `altcanton-sync::relay` holds the Solana ordering design's relay service: it writes a batch to disk before it signs a receipt, and serves a member its own leaf and the broadcast leaf. |
```

- [ ] **Add the CHANGELOG entry.** In `CHANGELOG.md`, replace:

```markdown
- Layer 2 contract-author model layer (`altcanton-contract`)
```

  with:

```markdown
- The relay service (`altcanton-sync`, `altcanton-chain`, `altcanton-proto`). `crates/altcanton-proto/proto/relay.proto` declares the Solana ordering design's `Relay` service. `Store` takes a batch's envelopes and one salt per leaf from a member, recomputes the batch root, writes the batch to a directory, and returns the root with the relay's ed25519 signature over `root ‖ submitter`, the receipt the ordering program demands. It refuses a submitter key the member-key map does not name, and a store the submitter did not sign. `Fetch` returns a member's own leaf and the broadcast leaf with their proofs, and only to a request that member signed. The batch reaches disk through a temporary file and a rename, before the receipt is signed. `altcanton_chain::relay` holds the bytes each side signs, `MemberKeys`, and the wire conversions. Nothing prunes the directory yet; issue #128 carries the retention rule.
- Layer 2 contract-author model layer (`altcanton-contract`)
```

- [ ] **Run the compile gate and the lint gate.** Both as in Task 1.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/CHANGELOG.md /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/Cargo.lock /Users/gyorgybalazsi/alt-canton/crates/altcanton-sync/Cargo.toml /Users/gyorgybalazsi/alt-canton/crates/altcanton-sync/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-sync/src/relay.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-sync/tests/relay_service.rs
git -C /Users/gyorgybalazsi/alt-canton commit -m "Add the relay service: Store writes a batch before its receipt" -m "<attribution lines>"
```

---

### Task 3: the Solana submitter and the validator group

**Files:**
- Modify: `crates/altcanton-chain/Cargo.toml`, replaced whole
- Modify: `crates/altcanton-chain/src/lib.rs`, the crate doc, a second `pub mod`, and `OrderError`
- Create: `crates/altcanton-chain/src/solana.rs`
- Create: `crates/altcanton-chain/tests/common/mod.rs`
- Test: `crates/altcanton-chain/tests/solana_orderer_offline.rs`
- Test: `crates/altcanton-chain/tests/solana_orderer.rs`
- Modify: `CLAUDE.md`, the suite groups, a measurement bullet, and the `altcanton-chain` row

**Interfaces:**
- Consumes: Task 1's `relay` module and wire; Task 2's `RelayService`, in tests only;
  `altcanton_chain::{Orderer, ORDERING_PROGRAM_ID}` and the committed
  `tests/fixtures/altcanton_ordering.so`, from branches one and two.
- Produces, for Task 4, 3.2 and 3.3:
  - `pub mod altcanton_chain::solana` with `program_id() -> Address`, `discriminator(name: &str) -> [u8; 8]`,
    `counter_address(relay: &Address) -> Address`, `initialize_instruction(relay: &Address) -> Instruction`,
    `order_instruction(submitter: &Address, relay: &Address, root: &Hash) -> Instruction`,
    `receipt_instruction(relay: &Address, receipt: &[u8; 64], signature: &Signature) -> Instruction`.
  - `pub async fn initialize(rpc: &RpcClient, relay: &Keypair) -> Result<Signature, OrderError>`.
  - `pub struct Timing { pub finality_timeout: Duration, pub poll_interval: Duration }`.
  - `pub struct SolanaOrderer`, `Clone`, with `new(id: String, keypair: Keypair, relay_key: Address, members: MemberKeys, relay: RelayClient<Channel>, rpc: RpcClient, timing: Timing) -> Result<SolanaOrderer, String>`,
    and `impl Orderer for SolanaOrderer`.
  - `OrderError` gains `WrongSender { sender: String, id: String }`, `Batch(BatchError)`,
    `Relay(tonic::Status)`, `RelayRootMismatch { ours: Hash, relay: Hash }`, `BadReceipt(String)`,
    `Chain(String)`, `Failed { signature: String, error: TransactionError }`,
    `Expired { signature: String }`, `Unresolved { signature: Option<String> }` and
    `NoReturnData { signature: String }`.
  - The harness `tests/common/mod.rs`: `validator() -> &'static Validator` (async),
    `rpc(v: &Validator) -> RpcClient`, and `fund(v: &Validator, key: &Address)` (async).
  - The sixth group: `cargo test -p altcanton-chain --test solana_orderer -- --ignored`.

**Task 3's submitter is deliberately partial.** It has no root or receipt check, no send-error
resolution, no expiry and no on-chain failure. Task 4's tests fail against exactly this file, and
Task 4 replaces it.

- [ ] **Replace `crates/altcanton-chain/Cargo.toml` whole.** Every solana crate that
  `[dev-dependencies]` held, except `solana-account`, moves to `[dependencies]`, and `sha2` moves
  with them.

```toml
[package]
name = "altcanton-chain"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
altcanton-proto = { path = "../altcanton-proto" }
altcanton-validation = { path = "../altcanton-validation" }
base64 = "0.22"
# The submitter draws each batch's salts from the operating system's RNG.
getrandom = "0.3"
sha2 = { workspace = true }
solana-address = { version = "2.6.1", features = ["curve25519"] }
# The Solana ordering design's client: the crate Solana's own client documentation names, pinned
# exactly to the Agave release the chain runs. It owns the versions of the solana crates below it,
# and each line below names the major that `solana-client` 4.2.2 itself resolves.
solana-client = "=4.2.2"
solana-commitment-config = "3.1.1"
solana-ed25519-program = "3.0.0"
solana-instruction = "3.4.0"
solana-keypair = "3.1.2"
solana-message = "4.2.4"
solana-sdk-ids = "3.1.0"
# `verify` is what lets the relay and a member check an ed25519 signature.
solana-signature = { version = "3.4", features = ["verify"] }
solana-signer = "3.0.1"
solana-transaction = "4.1.5"
solana-transaction-error = "3.3.1"
solana-transaction-status-client-types = "=4.2.2"
thiserror = { workspace = true }
tokio = { workspace = true }
tonic = { workspace = true }
tracing = { workspace = true }

[dev-dependencies]
# The integration test orders through a real synchronizer. A dev-dependency cycle is legal, and
# only an integration test may use it: `altcanton-sync` depends on this crate, so a `--lib` unit
# test pulling it back in would build two distinct copies of `Orderer`.
altcanton-sync = { path = "../altcanton-sync" }
altcanton-model = { path = "../altcanton-model" }
# The validator tests' RPC proxy reads raw HTTP, forwards it with `reqwest`, and reads the method
# off the JSON body.
reqwest = { version = "0.12", default-features = false }
serde_json = { workspace = true }
tokio = { workspace = true, features = ["io-util"] }
tokio-stream = { workspace = true }
# The program tests. `litesvm` registers no ed25519 precompile without `precompiles`, and every
# receipt then fails before the program runs. The rest are the majors `litesvm` 0.16.0 itself uses.
litesvm = { version = "=0.16.0", features = ["precompiles"] }
solana-account = "4.3.0"
```

- [ ] **Replace the crate doc and the imports.** Replace the first eleven lines of
  `crates/altcanton-chain/src/lib.rs`, the crate doc through `pub mod relay;`, with:

```rust
//! Ordering, behind one seam. A node hands a batch of envelopes to an [`Orderer`] and gets back
//! the sequence the network assigned it. The synchronizer's gRPC client implements it here, and
//! [`solana::SolanaOrderer`] implements it for the Solana ordering design's chain. [`relay`] holds
//! what that design's relay and its members agree on. This crate exists apart from
//! `altcanton-sync` and `altcanton-participant` because both need the trait, and neither may
//! depend on the other.

use altcanton_proto::{Envelope, SequencerClient, SubmitRequest};
use altcanton_validation::batch::BatchError;
use altcanton_validation::Hash;
use tonic::transport::Channel;

pub mod relay;
pub mod solana;
```

- [ ] **Grow `OrderError`.** In the same file, replace:

```rust
    #[error("the synchronizer's submit call failed: {0}")]
    Rpc(tonic::Status),
}
```

  with:

```rust
    #[error("the synchronizer's submit call failed: {0}")]
    Rpc(tonic::Status),
    /// A Solana submitter was handed another node's name. The chain attributes an order to the
    /// key that signs it, so the name cannot change who the order comes from.
    #[error("this submitter orders as {id}, and was asked to order as {sender}")]
    WrongSender { sender: String, id: String },
    /// The envelopes name a recipient the member-key map does not, so no batch commits to them.
    #[error("the envelopes do not form a batch: {0}")]
    Batch(BatchError),
    /// The relay's `Store` call failed. Nothing was ordered.
    #[error("the relay's store call failed: {0}")]
    Relay(tonic::Status),
    /// The relay answered with another root than the one this submitter computed. Nothing was
    /// ordered.
    #[error("the relay stored root {relay}, and this submitter computed {ours}")]
    RelayRootMismatch { ours: Hash, relay: Hash },
    /// The relay's receipt is malformed or does not verify. Nothing was ordered.
    #[error("the relay's receipt is unusable: {0}")]
    BadReceipt(String),
    /// A chain call failed before the order transaction was built. Nothing was ordered.
    #[error("the chain call failed: {0}")]
    Chain(String),
    /// The chain executed the order transaction and it failed, so no sequence was assigned.
    #[error("order transaction {signature} failed: {error}")]
    Failed { signature: String, error: solana_transaction_error::TransactionError },
    /// The blockhash expired with no status for the transaction, so no sequence was assigned.
    #[error("order transaction {signature} expired unprocessed")]
    Expired { signature: String },
    /// **The order may still land.** The finality timeout passed before the transaction was
    /// resolved either way. `signature` is `None` when the timeout passed before the transaction
    /// was built.
    #[error("the order was not resolved within the finality timeout (transaction {signature:?})")]
    Unresolved { signature: Option<String> },
    /// The finalized transaction carries no 8-byte return data from the ordering program.
    #[error("order transaction {signature} carries no sequence")]
    NoReturnData { signature: String },
}
```

- [ ] **Write the submitter.** Create `crates/altcanton-chain/src/solana.rs`:

```rust
//! The Solana submitter: an [`Orderer`] that stores a batch at the relay and orders its root on
//! the chain.
//!
//! **Every instruction is built by hand, from bytes.** The workspace never depends on
//! `anchor-lang`, so the discriminators and account lists below mirror the program's
//! `#[derive(Accounts)]` structs, and `tests/program.rs` runs the same bytes on LiteSVM.

use crate::relay::{self, MemberKeys};
use crate::{OrderError, Orderer, ORDERING_PROGRAM_ID};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::StoreRequest;
use altcanton_proto::Envelope;
use altcanton_validation::batch::{Batch, Salt};
use altcanton_validation::Hash;
use base64::Engine;
use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_client::rpc_config::{RpcSendTransactionConfig, RpcTransactionConfig};
use solana_commitment_config::{CommitmentConfig, CommitmentLevel};
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::Transaction;
use solana_transaction_status_client_types::{option_serializer::OptionSerializer,
    TransactionConfirmationStatus, UiTransactionEncoding};
use std::sync::Arc;
use std::time::Duration;
use tonic::transport::Channel;

pub fn program_id() -> Address { ORDERING_PROGRAM_ID.parse().expect("a valid base58 constant") }

/// Anchor's instruction discriminator: the first eight bytes of `sha256("global:<name>")`.
pub fn discriminator(name: &str) -> [u8; 8] {
    Sha256::digest(format!("global:{name}")).as_slice()[..8].try_into().expect("a sha256 is 32 bytes")
}

/// The relay's counter. Its seeds hold the relay's key, so a new relay key starts a new sequence.
pub fn counter_address(relay: &Address) -> Address {
    Address::find_program_address(&[b"counter", relay.as_ref()], &program_id()).0
}

/// `Initialize`'s accounts: the payer, who must be the relay; the counter; the system program.
pub fn initialize_instruction(relay: &Address) -> Instruction {
    let mut data = discriminator("initialize").to_vec();
    data.extend_from_slice(relay.as_ref());
    Instruction {
        program_id: program_id(),
        accounts: vec![
            AccountMeta::new(*relay, true),
            AccountMeta::new(counter_address(relay), false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
        data,
    }
}

/// `Order`'s accounts: the submitter, the counter, the instructions sysvar.
pub fn order_instruction(submitter: &Address, relay: &Address, root: &Hash) -> Instruction {
    let mut data = discriminator("order").to_vec();
    data.extend_from_slice(&root.0);
    Instruction {
        program_id: program_id(),
        accounts: vec![
            AccountMeta::new_readonly(*submitter, true),
            AccountMeta::new(counter_address(relay), false),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false),
        ],
        data,
    }
}

/// The relay's receipt as the program demands it: one signature, every offset inline.
pub fn receipt_instruction(relay: &Address, receipt: &[u8; 64], signature: &Signature) -> Instruction {
    let signature: [u8; 64] = (*signature).into();
    solana_ed25519_program::new_ed25519_instruction_with_signature(receipt, &signature, &relay.to_bytes())
}

/// Create the relay's counter, paid for by the relay. A second call fails, because the address
/// already holds an account. Waits for finalized.
///
/// **Not the client's `..._with_spinner_...` form**, which draws a progress bar on stderr. Every
/// binary here writes JSON events to stderr, and a spinner would break that stream.
pub async fn initialize(rpc: &RpcClient, relay: &Keypair) -> Result<Signature, OrderError> {
    let blockhash = rpc.get_latest_blockhash_with_commitment(CommitmentConfig::finalized()).await
        .map_err(chain)?.0;
    let message = Message::new(&[initialize_instruction(&relay.pubkey())], Some(&relay.pubkey()));
    let tx = Transaction::new(&[relay], message, blockhash);
    let config = RpcSendTransactionConfig {
        preflight_commitment: Some(CommitmentLevel::Finalized),
        ..RpcSendTransactionConfig::default()
    };
    rpc.send_and_confirm_transaction_with_config(&tx, CommitmentConfig::finalized(), config)
        .await
        .map_err(|e| match e.get_transaction_error() {
            Some(error) => OrderError::Failed { signature: tx.signatures[0].to_string(), error },
            None => chain(e),
        })
}

fn chain(e: impl std::fmt::Display) -> OrderError { OrderError::Chain(e.to_string()) }

/// How long a submit may wait, and how often it asks.
#[derive(Clone, Debug)]
pub struct Timing {
    /// The bound on one submit, from the relay call to the finalized return data. When it passes
    /// with the transaction unresolved, `submit` returns [`OrderError::Unresolved`].
    pub finality_timeout: Duration,
    /// How often a submit asks for its transaction's status.
    pub poll_interval: Duration,
}

struct Inner {
    id: String,
    keypair: Keypair,
    relay_key: Address,
    members: MemberKeys,
    relay: RelayClient<Channel>,
    rpc: RpcClient,
    timing: Timing,
}

/// A member's submitter. It clones as a handle onto one keypair, one relay channel and one RPC
/// client.
#[derive(Clone)]
pub struct SolanaOrderer {
    inner: Arc<Inner>,
}

impl SolanaOrderer {
    /// `id` must be this keypair's id in `members`, or every submit would be attributed to
    /// another member.
    pub fn new(id: String, keypair: Keypair, relay_key: Address, members: MemberKeys,
        relay: RelayClient<Channel>, rpc: RpcClient, timing: Timing) -> Result<SolanaOrderer, String>
    {
        match members.key_of(&id) {
            Some(key) if *key == keypair.pubkey() => {}
            Some(key) => return Err(format!("--member-keys gives {id} the key {key}, not this keypair's")),
            None => return Err(format!("--member-keys does not name {id}")),
        }
        Ok(SolanaOrderer { inner: Arc::new(Inner { id, keypair, relay_key, members, relay, rpc, timing }) })
    }
}

impl Orderer for SolanaOrderer {
    fn submit(
        &self,
        sender: String,
        envelopes: Vec<Envelope>,
    ) -> impl Future<Output = Result<u64, OrderError>> + Send {
        let inner = self.inner.clone();
        async move {
            if sender != inner.id {
                return Err(OrderError::WrongSender { sender, id: inner.id.clone() });
            }
            let deadline = tokio::time::Instant::now() + inner.timing.finality_timeout;
            inner.order(envelopes, deadline).await
        }
    }
}

impl Inner {
    /// **Two stages, one deadline.** Until the transaction is signed, a timeout proves nothing was
    /// sent. After it, a timeout names the signature, because the order may still land.
    async fn order(&self, envelopes: Vec<Envelope>, deadline: tokio::time::Instant) -> Result<u64, OrderError> {
        let tx = tokio::time::timeout_at(deadline, self.prepare(envelopes)).await
            .unwrap_or(Err(OrderError::Unresolved { signature: None }))?;
        let signature = tx.signatures[0];
        tokio::time::timeout_at(deadline, self.send_and_resolve(&tx)).await
            .unwrap_or_else(|_| Err(OrderError::Unresolved { signature: Some(signature.to_string()) }))
    }

    /// Store the batch, check the receipt, and sign the order transaction.
    async fn prepare(&self, envelopes: Vec<Envelope>) -> Result<Transaction, OrderError> {
        let members = self.members.members();
        let salts = fresh_salts(members.leaf_count());
        let root = Batch::new(&members, &salts,
            envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice())))
            .map_err(OrderError::Batch)?
            .root();

        let submitter = self.keypair.pubkey();
        let response = self.relay.clone().store(StoreRequest {
            submitter: submitter.to_bytes().to_vec(),
            envelopes,
            salts: salts.iter().map(|s| s.to_vec()).collect(),
            signature: self.keypair.sign_message(&relay::store_message(&root)).as_ref().to_vec(),
        }).await.map_err(OrderError::Relay)?.into_inner();

        let receipt = relay::receipt_message(&root, &submitter);
        let signature = relay::signature_of(&response.receipt)
            .map_err(|e| OrderError::BadReceipt(e.to_string()))?;

        let blockhash = self.rpc
            .get_latest_blockhash_with_commitment(CommitmentConfig::finalized()).await.map_err(chain)?.0;
        let message = Message::new(
            &[receipt_instruction(&self.relay_key, &receipt, &signature),
              order_instruction(&submitter, &self.relay_key, &root)],
            Some(&submitter));
        Ok(Transaction::new(&[&self.keypair], message, blockhash))
    }

    async fn send_and_resolve(&self, tx: &Transaction) -> Result<u64, OrderError> {
        let tx_signature = tx.signatures[0];

        let config = RpcSendTransactionConfig {
            preflight_commitment: Some(CommitmentLevel::Finalized),
            ..RpcSendTransactionConfig::default()
        };
        if let Err(e) = self.rpc.send_transaction_with_config(tx, config).await {
            // A preflight rejection is final: the RPC simulated the transaction and never
            // forwarded it.
            if let Some(error) = e.get_transaction_error() {
                return Err(OrderError::Failed { signature: tx_signature.to_string(), error });
            }
            return Err(chain(e));
        }
        self.resolve(tx_signature).await
    }

    /// Wait until the transaction is finalized. An RPC error retries, and the caller's
    /// `finality_timeout` bounds the retries.
    async fn resolve(&self, signature: Signature) -> Result<u64, OrderError> {
        loop {
            match self.rpc.get_signature_statuses_with_history(&[signature]).await {
                Ok(response) => {
                    let finalized = response.value.into_iter().next().flatten().is_some_and(|status|
                        status.confirmation_status == Some(TransactionConfirmationStatus::Finalized));
                    if finalized { return self.sequence_of(&signature).await; }
                }
                Err(e) => tracing::warn!(node = %self.id, %signature, error = %e,
                    "reading the order's status failed; retrying"),
            }
            tokio::time::sleep(self.timing.poll_interval).await;
        }
    }

    /// The sequence `order` returned, read from the finalized transaction's return data.
    async fn sequence_of(&self, signature: &Signature) -> Result<u64, OrderError> {
        let config = RpcTransactionConfig {
            encoding: Some(UiTransactionEncoding::Base64),
            commitment: Some(CommitmentConfig::finalized()),
            max_supported_transaction_version: Some(0),
        };
        let tx = self.rpc.get_transaction_with_config(signature, config).await.map_err(chain)?;
        let meta = tx.transaction.meta.ok_or_else(|| OrderError::NoReturnData { signature: signature.to_string() })?;
        let OptionSerializer::Some(data) = meta.return_data else {
            return Err(OrderError::NoReturnData { signature: signature.to_string() });
        };
        if data.program_id != ORDERING_PROGRAM_ID {
            return Err(OrderError::NoReturnData { signature: signature.to_string() });
        }
        let bytes = base64::engine::general_purpose::STANDARD.decode(&data.data.0)
            .map_err(|_| OrderError::NoReturnData { signature: signature.to_string() })?;
        let bytes: [u8; 8] = bytes.try_into()
            .map_err(|_| OrderError::NoReturnData { signature: signature.to_string() })?;
        Ok(u64::from_le_bytes(bytes))
    }
}

/// One salt per leaf, from the operating system's RNG.
fn fresh_salts(n: usize) -> Vec<Salt> {
    (0..n).map(|_| {
        let mut salt = [0u8; 32];
        getrandom::fill(&mut salt).expect("the operating system's RNG is available");
        salt
    }).collect()
}
```

- [ ] **Write the harness.** Create `crates/altcanton-chain/tests/common/mod.rs`:

```rust
//! One `solana-test-validator` per test binary, shared by every test in it.
//!
//! **Each test isolates itself with a fresh relay key.** The counter's address derives from the
//! relay's key, so a new key starts a new sequence at 0 on the same validator.
//!
//! **The validator outlives nothing.** A static is never dropped, so the harness cannot kill the
//! process from Rust. A shell watchdog does it instead: it polls the test binary's pid, and kills
//! the validator and deletes its ledger once the test binary has exited.

#![allow(dead_code)]

use solana_address::Address;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_commitment_config::CommitmentConfig;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::OnceCell;

pub const VALIDATOR_VERSION: &str = "solana-test-validator 4.2.2";
/// Eight ticks make a slot about 73 ms on this machine, measured 2026-09-17.
pub const TICKS_PER_SLOT: &str = "8";

pub struct Validator {
    pub rpc_url: String,
    pub ledger: PathBuf,
}

static VALIDATOR: OnceCell<Validator> = OnceCell::const_new();

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

pub async fn validator() -> &'static Validator {
    VALIDATOR.get_or_init(start).await
}

async fn start() -> Validator {
    let version = std::process::Command::new("solana-test-validator").arg("--version").output()
        .expect("solana-test-validator is on PATH: the validator group needs Agave 4.2.2");
    let version = String::from_utf8_lossy(&version.stdout);
    assert!(version.starts_with(VALIDATOR_VERSION), "the validator group needs {VALIDATOR_VERSION}, found {version}");

    let (rpc, faucet, gossip) = (free_port(), free_port(), free_port());
    // The dynamic range must not overlap the three ports above, which the OS hands out from 49152
    // on this machine. A start between 20000 and 48900 that derives from this process id keeps two
    // test binaries run back to back apart.
    let base = 20_000 + (std::process::id() % 290) as u16 * 100;
    let ledger = std::env::temp_dir().join(format!("altcanton-validator-{}", std::process::id()));
    let log = ledger.with_extension("log");
    let program = format!("{} {}", altcanton_chain::ORDERING_PROGRAM_ID,
        fixture("altcanton_ordering.so").display());
    let script = format!(
        "solana-test-validator --reset --quiet --ledger {ledger} --bind-address 127.0.0.1 \
         --rpc-port {rpc} --faucet-port {faucet} --gossip-port {gossip} \
         --dynamic-port-range {base}-{end} --ticks-per-slot {TICKS_PER_SLOT} --bpf-program {program} \
         >{log} 2>&1 & v=$!; \
         while kill -0 {parent} 2>/dev/null; do sleep 1; done; \
         kill $v; wait $v; rm -rf {ledger} {log}",
        ledger = ledger.display(), log = log.display(), end = base + 99, parent = std::process::id());
    // Never waited on, deliberately: the watchdog must outlive this call, because it is what stops
    // the validator once the test binary exits.
    #[allow(clippy::zombie_processes)]
    std::process::Command::new("sh").arg("-c").arg(script)
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn().expect("sh starts");

    let rpc_url = format!("http://127.0.0.1:{rpc}");
    let client = RpcClient::new(rpc_url.clone());
    let started = Instant::now();
    // Healthy is not enough: a preflight at finalized needs a finalized bank that holds the
    // program, so wait for the first finalized slot.
    loop {
        if let Ok(slot) = client.get_slot_with_commitment(CommitmentConfig::finalized()).await
            && slot > 0 { break; }
        assert!(started.elapsed() < Duration::from_secs(60),
            "the validator did not finalize a slot within 60 s; its log is {}", log.display());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Validator { rpc_url, ledger }
}

/// A client at finalized, the only commitment this design uses.
pub fn rpc(v: &Validator) -> RpcClient {
    RpcClient::new_with_commitment(v.rpc_url.clone(), CommitmentConfig::finalized())
}

/// Airdrop to `key` and wait until the balance is visible at finalized, where every preflight
/// here simulates.
pub async fn fund(v: &Validator, key: &Address) {
    let client = rpc(v);
    client.request_airdrop(key, 10_000_000_000).await.unwrap();
    let started = Instant::now();
    while client.get_balance_with_commitment(key, CommitmentConfig::finalized()).await.unwrap().value == 0 {
        assert!(started.elapsed() < Duration::from_secs(30), "an airdrop to {key} did not finalize in 30 s");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
```

- [ ] **Write the offline tests.** Create `crates/altcanton-chain/tests/solana_orderer_offline.rs`:

```rust
//! The Solana submitter's refusals that happen before any network call. No validator, no relay.

use altcanton_chain::relay::MemberKeys;
use altcanton_chain::solana::{SolanaOrderer, Timing};
use altcanton_chain::{OrderError, Orderer};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::Envelope;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::time::Duration;

const TIMING: Timing = Timing { finality_timeout: Duration::from_secs(5), poll_interval: Duration::from_millis(50) };

/// Nothing listens at either address, and no test here reaches a call that would dial one.
fn nowhere() -> (RelayClient<tonic::transport::Channel>, RpcClient) {
    (RelayClient::new(tonic::transport::Endpoint::from_static("http://127.0.0.1:9").connect_lazy()),
        RpcClient::new("http://127.0.0.1:9".into()))
}

#[tokio::test]
async fn a_submitter_whose_id_the_map_does_not_name_is_refused() {
    let key = Keypair::new();
    let keys = MemberKeys::new([("p2", Keypair::new().pubkey())]).unwrap();
    let (relay, rpc) = nowhere();
    let err = SolanaOrderer::new("p1".into(), key, Keypair::new().pubkey(), keys, relay, rpc, TIMING)
        .err().unwrap();
    assert!(err.contains("does not name p1"), "{err}");
}

#[tokio::test]
async fn a_submitter_whose_keypair_is_not_its_ids_key_is_refused() {
    let keys = MemberKeys::new([("p1", Keypair::new().pubkey())]).unwrap();
    let (relay, rpc) = nowhere();
    let err = SolanaOrderer::new("p1".into(), Keypair::new(), Keypair::new().pubkey(), keys, relay, rpc, TIMING)
        .err().unwrap();
    assert!(err.contains("not this keypair's"), "{err}");
}

fn orderer() -> SolanaOrderer {
    let key = Keypair::new();
    let keys = MemberKeys::new([("p1", key.pubkey()), ("p2", Keypair::new().pubkey())]).unwrap();
    let (relay, rpc) = nowhere();
    SolanaOrderer::new("p1".into(), key, Keypair::new().pubkey(), keys, relay, rpc, TIMING).unwrap()
}

#[tokio::test]
async fn a_submit_under_another_members_name_is_refused() {
    let err = orderer().submit("p2".into(), vec![Envelope::broadcast(b"x".to_vec())]).await.unwrap_err();
    assert!(matches!(&err, OrderError::WrongSender { sender, id } if sender == "p2" && id == "p1"), "{err}");
}

#[tokio::test]
async fn a_batch_naming_a_recipient_outside_the_map_is_refused_before_the_relay_is_called() {
    let err = orderer().submit("p1".into(), vec![Envelope::to(vec!["p9".into()], b"x".to_vec())])
        .await.unwrap_err();
    assert!(matches!(err, OrderError::Batch(_)), "{err}");
}
```

- [ ] **Write the validator tests.** Create `crates/altcanton-chain/tests/solana_orderer.rs`:

```rust
//! The Solana submitter against a real `solana-test-validator` and a real relay.
//!
//! **Every test here is `#[ignore]`d, and the validator group runs them with `--ignored`.** The
//! workspace group then compiles them without starting a validator.
//!
//! **Faults are injected, not waited for.** A proxy sits between the submitter and the RPC endpoint,
//! and can hang up on a chosen method instead of forwarding it.

mod common;

use altcanton_chain::relay::MemberKeys;
use altcanton_chain::solana::{self, SolanaOrderer, Timing};
use altcanton_chain::{OrderError, Orderer};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::{Relay, RelayServer};
use altcanton_proto::Envelope;
use altcanton_sync::RelayService;
use common::{fund, rpc, validator};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction_error::TransactionError;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tonic::transport::Server;

struct Net {
    relay: Arc<Keypair>,
    p1: Keypair,
    p2: Keypair,
    keys: MemberKeys,
    relay_url: String,
    dir: std::path::PathBuf,
}

impl Drop for Net {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

async fn serve<R: Relay>(relay: R) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(RelayServer::new(relay))
        .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)));
    format!("http://{addr}")
}

/// A funded relay with its counter initialized, two funded members, and an honest relay service.
async fn net() -> Net {
    let v = validator().await;
    let (relay, p1, p2) = (Arc::new(Keypair::new()), Keypair::new(), Keypair::new());
    let (r, a, b) = (relay.pubkey(), p1.pubkey(), p2.pubkey());
    tokio::join!(fund(v, &r), fund(v, &a), fund(v, &b));
    solana::initialize(&rpc(v), &relay).await.unwrap();
    let keys = MemberKeys::new([("p1", p1.pubkey()), ("p2", p2.pubkey())]).unwrap();
    let dir = std::env::temp_dir().join(format!("altcanton-relay-{}", relay.pubkey()));
    std::fs::create_dir(&dir).unwrap();
    let relay_url = serve(RelayService::new(relay.clone(), keys.clone(), dir.clone())).await;
    Net { relay, p1, p2, keys, relay_url, dir }
}

const TIMING: Timing = Timing { finality_timeout: Duration::from_secs(60), poll_interval: Duration::from_millis(50) };

async fn orderer(net: &Net, id: &str, key: &Keypair, relay_url: &str, rpc_url: &str, timing: Timing)
    -> SolanaOrderer
{
    SolanaOrderer::new(id.to_string(), key.insecure_clone(), net.relay.pubkey(), net.keys.clone(),
        RelayClient::connect(relay_url.to_string()).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(rpc_url.to_string()), timing).unwrap()
}

fn batch() -> Vec<Envelope> {
    vec![Envelope::to(vec!["p2".into()], b"to p2".to_vec()), Envelope::broadcast(b"to all".to_vec())]
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn orders_take_sequences_from_zero_in_the_order_they_finalize() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let p2 = orderer(&net, "p2", &net.p2, &net.relay_url, &url, TIMING).await;
    let started = Instant::now();
    assert_eq!(p1.submit("p1".into(), batch()).await.unwrap(), 0);
    let first = started.elapsed();
    assert_eq!(p2.submit("p2".into(), batch()).await.unwrap(), 1);
    assert_eq!(p1.submit("p1".into(), batch()).await.unwrap(), 2);
    // Three batches with identical envelopes, and three files: each batch drew fresh salts, so
    // no two roots agree.
    let stored = std::fs::read_dir(&net.dir).unwrap().filter(|e| {
        e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".batch")
    }).count();
    assert_eq!(stored, 3, "identical envelopes must still give distinct roots");
    // A measurement, not an assertion: the design's finality figure was arithmetic.
    eprintln!("MEASURED first submit to finalized sequence: {first:?}; three: {:?}", started.elapsed());
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn concurrent_submits_take_distinct_contiguous_sequences() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let p2 = orderer(&net, "p2", &net.p2, &net.relay_url, &url, TIMING).await;
    let (a, b, c, d) = tokio::join!(p1.submit("p1".into(), batch()), p2.submit("p2".into(), batch()),
        p1.submit("p1".into(), batch()), p2.submit("p2".into(), batch()));
    let mut got = vec![a.unwrap(), b.unwrap(), c.unwrap(), d.unwrap()];
    got.sort();
    assert_eq!(got, vec![0, 1, 2, 3]);
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_second_initialize_fails() {
    let net = net().await;
    let err = solana::initialize(&rpc(validator().await), &net.relay).await.unwrap_err();
    assert!(matches!(err, OrderError::Failed { .. }), "{err}");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_against_a_counter_never_initialized_fails_with_the_programs_error() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let uninitialized = Arc::new(Keypair::new());
    let relay_url = serve(RelayService::new(uninitialized.clone(), net.keys.clone(), net.dir.clone())).await;
    let p1 = SolanaOrderer::new("p1".into(), net.p1.insecure_clone(), uninitialized.pubkey(), net.keys.clone(),
        RelayClient::connect(relay_url).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(url), TIMING).unwrap();
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    // Anchor's `AccountNotInitialized`, on the counter, in instruction 1.
    let OrderError::Failed { error, .. } = &err else { panic!("{err}") };
    assert_eq!(*error, TransactionError::InstructionError(1,
        solana_instruction::error::InstructionError::Custom(3012)), "{err}");
}

/// What the proxy does with one JSON-RPC method.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rule { Forward, HangUp }

type Rules = Arc<Mutex<Box<dyn Fn(&str) -> Rule + Send>>>;

/// A plain HTTP/1.1 proxy in front of the validator's RPC port. Each request is read whole, by its
/// `content-length`, and the method is read off the JSON body.
async fn proxy(target: String, rules: Rules) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let http = reqwest::Client::new();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (target, rules, http) = (target.clone(), rules.clone(), http.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                loop {
                    let Some(end) = read_request(&mut socket, &mut buf).await else { return };
                    let request: Vec<u8> = buf.drain(..end).collect();
                    let split = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    let json: serde_json::Value = serde_json::from_slice(&request[split..]).unwrap();
                    let rule = (rules.lock().unwrap())(json["method"].as_str().unwrap_or(""));
                    if rule == Rule::HangUp { return; }
                    let body = request[split..].to_vec();
                    let answer = http.post(&target).header("content-type", "application/json").body(body)
                        .send().await.unwrap().bytes().await.unwrap();
                    let head = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                        answer.len());
                    if socket.write_all(head.as_bytes()).await.is_err() { return; }
                    if socket.write_all(&answer).await.is_err() { return; }
                }
            });
        }
    });
    format!("http://{addr}")
}

/// The length of the first whole request in `buf`, reading more as needed. `None` at end of stream.
async fn read_request(socket: &mut tokio::net::TcpStream, buf: &mut Vec<u8>) -> Option<usize> {
    loop {
        if let Some(split) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..split]).to_ascii_lowercase();
            let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:"))
                .map(|v| v.trim().parse().unwrap()).unwrap_or(0);
            if buf.len() >= split + 4 + len { return Some(split + 4 + len); }
        }
        let mut chunk = [0u8; 8192];
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

fn rules(f: impl Fn(&str) -> Rule + Send + 'static) -> Rules { Arc::new(Mutex::new(Box::new(f))) }

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_that_cannot_be_resolved_in_time_is_unresolved_and_names_its_transaction() {
    let net = net().await;
    let url = proxy(validator().await.rpc_url.clone(),
        rules(|m| if m == "getSignatureStatuses" { Rule::HangUp } else { Rule::Forward })).await;
    let timing = Timing { finality_timeout: Duration::from_secs(5), ..TIMING };
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, timing).await;
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::Unresolved { signature: Some(_) }), "{err}");
    // It landed, which is why the error says it may have.
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &validator().await.rpc_url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 1, "the unresolved order took sequence 0");
}
```

- [ ] **Run the offline tests, watch them pass.**
  `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-chain --test solana_orderer_offline`
  Expected: `test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`.

- [ ] **Run the validator tests, watch them pass.**
  `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-chain --test solana_orderer -- --ignored`
  Expected: `test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`, in about
  15 s. Then `pgrep -fl solana-test-validator` prints nothing within three seconds.

- [ ] **Fail each by sabotage.** The same procedure. All in `crates/altcanton-chain/src/solana.rs`.
  S8 and S9 run the offline command, and the rest run the validator command. Measured in the spike,
  whose rows S5, S10 and S12 ran on Task 4's file; the lines they replace are identical in Task 3's:

| Row | Replace | With | Red |
|---|---|---|---|
| S8 | `            if sender != inner.id {` | `            if sender != inner.id && false {` | 1: `a_submit_under_another_members_name_is_refused` |
| S9 | `            Some(key) if *key == keypair.pubkey() => {}` | `            Some(key) if *key == keypair.pubkey() \|\| true => {}` | 1: `a_submitter_whose_keypair_is_not_its_ids_key_is_refused` |
| S5 | `Err(OrderError::Unresolved { signature: Some(signature.to_string()) })` | `Err(OrderError::Unresolved { signature: None })` | 1: `an_order_that_cannot_be_resolved_in_time_is_unresolved_and_names_its_transaction` |
| S10 | `        getrandom::fill(&mut salt).expect("the operating system's RNG is available");` | `        let _ = getrandom::fill;` | 2: `concurrent_submits_take_distinct_contiguous_sequences`, `orders_take_sequences_from_zero_in_the_order_they_finalize` |
| S12 | `        Ok(u64::from_le_bytes(bytes))` | `        Ok(u64::from_be_bytes(bytes))` | 3: `concurrent_submits_take_distinct_contiguous_sequences`, `orders_take_sequences_from_zero_in_the_order_they_finalize`, `an_order_that_cannot_be_resolved_in_time_is_unresolved_and_names_its_transaction` |

  **S10 reddens the concurrent test for a second reason.** With every salt zero, one member's two
  identical batches build one identical transaction, and the cluster drops the duplicate.

- [ ] **Update `CLAUDE.md`, three places.** First, in `CLAUDE.md`, replace:

````markdown
**Run the suite in five groups, never one command.** Four need Docker, and running two
Docker groups at once produces `WaitContainer(StartupTimeout)` failures that read like code
faults:

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
```
````

  with:

````markdown
**Run the suite in six groups, never one command.** Four need Docker, and running two
Docker groups at once produces `WaitContainer(StartupTimeout)` failures that read like code
faults. The sixth needs a Solana validator:

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
cargo test -p altcanton-chain --test solana_orderer -- --ignored
```

**The validator group's tests are `#[ignore]`d**, so the workspace group compiles them and runs
none. It reports them as ignored. `--ignored` runs exactly those. The group needs
`solana-test-validator` 4.2.2 on PATH, and the harness refuses any other version.

**One validator runs per test binary, and a shell watchdog stops it.** `tests/common/mod.rs`
starts it once and shares it. Each test isolates itself with a fresh relay key, because the
counter's address derives from that key. A static is never dropped, so a watchdog shell polls the
test binary's pid, and kills the validator and deletes its ledger after the binary exits. That
held after a `kill -9` of the binary, measured 2026-09-17. It cannot hold if the watchdog shell
dies first, so run `pgrep -fl solana-test-validator` after any killed run.
````

  Second, in `CLAUDE.md`, replace:

```markdown
- **The program's LiteSVM tests run in the workspace group.** They need no validator and no Docker.
```

  with:

```markdown
- **The program's LiteSVM tests run in the workspace group.** They need no validator and no Docker.
- **At `--ticks-per-slot 8` a slot takes about 73 ms, not the 50 ms the design derived.** One
  submit took 2.55 s from call to finalized sequence, and a send that never reached the cluster
  expired after 12.3 s. Measured 2026-09-17 on this machine, in the spike for branch 3.1's plan.
```

  Third, in `CLAUDE.md`, replace:

```markdown
`altcanton_chain::relay` holds what the Solana ordering design's relay and its members agree on: the bytes each one signs, the member-key map, and the wire's conversions to the batch commitment.
```

  with:

```markdown
`altcanton_chain::relay` holds what the Solana ordering design's relay and its members agree on: the bytes each one signs, the member-key map, and the wire's conversions to the batch commitment. `altcanton_chain::solana` holds the Solana submitter, `SolanaOrderer`, and `initialize`.
```

- [ ] **Run the compile gate and the lint gate.** Both as in Task 1.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/Cargo.lock /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/Cargo.toml /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/src/solana.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/common/mod.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/solana_orderer.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/solana_orderer_offline.rs
git -C /Users/gyorgybalazsi/alt-canton commit -m "Add the Solana submitter and the validator test group" -m "<attribution lines>"
```

---

### Task 4: a lying relay, a lost send, expiry, and a failure after preflight

**Files:**
- Test: `crates/altcanton-chain/tests/solana_orderer.rs`, replaced whole
- Modify: `crates/altcanton-chain/src/solana.rs`, replaced whole
- Modify: `CHANGELOG.md`, under `## [Unreleased]` → `### Added`

**Interfaces:**
- Consumes: everything Task 3 produces.
- Produces: no new name. `SolanaOrderer::submit` now returns `RelayRootMismatch`, `BadReceipt`,
  `Expired` and `Failed` from the chain's status, and resolves a failed send by signature.

- [ ] **Write the failing tests.** Replace `crates/altcanton-chain/tests/solana_orderer.rs` whole.
  It keeps Task 3's five tests and adds five, a lying relay, and two proxy rules:

```rust
//! The Solana submitter against a real `solana-test-validator` and a real relay.
//!
//! **Every test here is `#[ignore]`d, and the validator group runs them with `--ignored`.** The
//! workspace group then compiles them without starting a validator.
//!
//! **Faults are injected, not waited for.** A proxy sits between the submitter and the RPC endpoint,
//! and can hang up on a chosen method after forwarding it, or before.

mod common;

use altcanton_chain::relay::{self, MemberKeys};
use altcanton_chain::solana::{self, SolanaOrderer, Timing};
use altcanton_chain::{OrderError, Orderer};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::{Relay, RelayServer};
use altcanton_proto::relay_proto::{FetchRequest, FetchResponse, StoreRequest, StoreResponse};
use altcanton_proto::Envelope;
use altcanton_sync::RelayService;
use common::{fund, rpc, validator};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction_error::TransactionError;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tonic::transport::Server;

struct Net {
    relay: Arc<Keypair>,
    p1: Keypair,
    p2: Keypair,
    keys: MemberKeys,
    relay_url: String,
    dir: std::path::PathBuf,
}

impl Drop for Net {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

async fn serve<R: Relay>(relay: R) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(RelayServer::new(relay))
        .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)));
    format!("http://{addr}")
}

/// A funded relay with its counter initialized, two funded members, and an honest relay service.
async fn net() -> Net {
    let v = validator().await;
    let (relay, p1, p2) = (Arc::new(Keypair::new()), Keypair::new(), Keypair::new());
    let (r, a, b) = (relay.pubkey(), p1.pubkey(), p2.pubkey());
    tokio::join!(fund(v, &r), fund(v, &a), fund(v, &b));
    solana::initialize(&rpc(v), &relay).await.unwrap();
    let keys = MemberKeys::new([("p1", p1.pubkey()), ("p2", p2.pubkey())]).unwrap();
    let dir = std::env::temp_dir().join(format!("altcanton-relay-{}", relay.pubkey()));
    std::fs::create_dir(&dir).unwrap();
    let relay_url = serve(RelayService::new(relay.clone(), keys.clone(), dir.clone())).await;
    Net { relay, p1, p2, keys, relay_url, dir }
}

const TIMING: Timing = Timing { finality_timeout: Duration::from_secs(60), poll_interval: Duration::from_millis(50) };

async fn orderer(net: &Net, id: &str, key: &Keypair, relay_url: &str, rpc_url: &str, timing: Timing)
    -> SolanaOrderer
{
    SolanaOrderer::new(id.to_string(), key.insecure_clone(), net.relay.pubkey(), net.keys.clone(),
        RelayClient::connect(relay_url.to_string()).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(rpc_url.to_string()), timing).unwrap()
}

fn batch() -> Vec<Envelope> {
    vec![Envelope::to(vec!["p2".into()], b"to p2".to_vec()), Envelope::broadcast(b"to all".to_vec())]
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn orders_take_sequences_from_zero_in_the_order_they_finalize() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let p2 = orderer(&net, "p2", &net.p2, &net.relay_url, &url, TIMING).await;
    let started = Instant::now();
    assert_eq!(p1.submit("p1".into(), batch()).await.unwrap(), 0);
    let first = started.elapsed();
    assert_eq!(p2.submit("p2".into(), batch()).await.unwrap(), 1);
    assert_eq!(p1.submit("p1".into(), batch()).await.unwrap(), 2);
    // Three batches with identical envelopes, and three files: each batch drew fresh salts, so
    // no two roots agree.
    let stored = std::fs::read_dir(&net.dir).unwrap().filter(|e| {
        e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".batch")
    }).count();
    assert_eq!(stored, 3, "identical envelopes must still give distinct roots");
    // A measurement, not an assertion: the design's finality figure was arithmetic.
    eprintln!("MEASURED first submit to finalized sequence: {first:?}; three: {:?}", started.elapsed());
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn concurrent_submits_take_distinct_contiguous_sequences() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let p2 = orderer(&net, "p2", &net.p2, &net.relay_url, &url, TIMING).await;
    let (a, b, c, d) = tokio::join!(p1.submit("p1".into(), batch()), p2.submit("p2".into(), batch()),
        p1.submit("p1".into(), batch()), p2.submit("p2".into(), batch()));
    let mut got = vec![a.unwrap(), b.unwrap(), c.unwrap(), d.unwrap()];
    got.sort();
    assert_eq!(got, vec![0, 1, 2, 3]);
}

/// A relay that answers `Store` with the honest relay's receipt over a root of its choosing.
struct LyingRelay { honest: RelayService, key: Arc<Keypair>, lie: Lie }

#[derive(Clone, Copy)]
enum Lie { AnotherRoot, ReceiptByAnotherKey }

#[tonic::async_trait]
impl Relay for LyingRelay {
    async fn store(&self, request: tonic::Request<StoreRequest>) -> Result<tonic::Response<StoreResponse>, tonic::Status> {
        let submitter = relay::key_of(&request.get_ref().submitter).unwrap();
        let mut response = self.honest.store(request).await?.into_inner();
        match self.lie {
            Lie::AnotherRoot => {
                let root = altcanton_validation::Hash([9; 32]);
                response.root = root.0.to_vec();
                response.receipt = self.key.sign_message(&relay::receipt_message(&root, &submitter)).as_ref().to_vec();
            }
            Lie::ReceiptByAnotherKey => {
                let root = relay::hash_of(&response.root).unwrap();
                response.receipt = Keypair::new().sign_message(&relay::receipt_message(&root, &submitter))
                    .as_ref().to_vec();
            }
        }
        Ok(tonic::Response::new(response))
    }
    async fn fetch(&self, request: tonic::Request<FetchRequest>) -> Result<tonic::Response<FetchResponse>, tonic::Status> {
        self.honest.fetch(request).await
    }
}

async fn lying_relay_url(net: &Net, lie: Lie) -> String {
    serve(LyingRelay { honest: RelayService::new(net.relay.clone(), net.keys.clone(), net.dir.clone()),
        key: net.relay.clone(), lie }).await
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_stores_another_root_is_refused_and_nothing_is_ordered() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let lying = lying_relay_url(&net, Lie::AnotherRoot).await;
    let p1 = orderer(&net, "p1", &net.p1, &lying, &url, TIMING).await;
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::RelayRootMismatch { .. }), "{err}");
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 0, "the refused order must not take a sequence");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_receipt_by_another_key_is_refused_and_nothing_is_ordered() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let lying = lying_relay_url(&net, Lie::ReceiptByAnotherKey).await;
    let p1 = orderer(&net, "p1", &net.p1, &lying, &url, TIMING).await;
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::BadReceipt(_)), "{err}");
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 0, "the refused order must not take a sequence");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_second_initialize_fails() {
    let net = net().await;
    let err = solana::initialize(&rpc(validator().await), &net.relay).await.unwrap_err();
    assert!(matches!(err, OrderError::Failed { .. }), "{err}");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_against_a_counter_never_initialized_fails_with_the_programs_error() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let uninitialized = Arc::new(Keypair::new());
    let relay_url = serve(RelayService::new(uninitialized.clone(), net.keys.clone(), net.dir.clone())).await;
    let p1 = SolanaOrderer::new("p1".into(), net.p1.insecure_clone(), uninitialized.pubkey(), net.keys.clone(),
        RelayClient::connect(relay_url).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(url), TIMING).unwrap();
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    // Anchor's `AccountNotInitialized`, on the counter, in instruction 1.
    let OrderError::Failed { error, .. } = &err else { panic!("{err}") };
    assert_eq!(*error, TransactionError::InstructionError(1,
        solana_instruction::error::InstructionError::Custom(3012)), "{err}");
}

/// What the proxy does with one JSON-RPC method.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rule { Forward, ForwardThenHangUp, HangUp, ForwardSkippingPreflight }

type Rules = Arc<Mutex<Box<dyn Fn(&str) -> Rule + Send>>>;

/// A plain HTTP/1.1 proxy in front of the validator's RPC port. Each request is read whole, by its
/// `content-length`, and the method is read off the JSON body.
async fn proxy(target: String, rules: Rules) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let http = reqwest::Client::new();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (target, rules, http) = (target.clone(), rules.clone(), http.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                loop {
                    let Some(end) = read_request(&mut socket, &mut buf).await else { return };
                    let request: Vec<u8> = buf.drain(..end).collect();
                    let split = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    let mut json: serde_json::Value = serde_json::from_slice(&request[split..]).unwrap();
                    let rule = (rules.lock().unwrap())(json["method"].as_str().unwrap_or(""));
                    if rule == Rule::HangUp { return; }
                    if rule == Rule::ForwardSkippingPreflight {
                        json["params"][1]["skipPreflight"] = serde_json::Value::Bool(true);
                    }
                    let body = serde_json::to_vec(&json).unwrap();
                    let answer = http.post(&target).header("content-type", "application/json").body(body)
                        .send().await.unwrap().bytes().await.unwrap();
                    if rule == Rule::ForwardThenHangUp { return; }
                    let head = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                        answer.len());
                    if socket.write_all(head.as_bytes()).await.is_err() { return; }
                    if socket.write_all(&answer).await.is_err() { return; }
                }
            });
        }
    });
    format!("http://{addr}")
}

/// The length of the first whole request in `buf`, reading more as needed. `None` at end of stream.
async fn read_request(socket: &mut tokio::net::TcpStream, buf: &mut Vec<u8>) -> Option<usize> {
    loop {
        if let Some(split) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..split]).to_ascii_lowercase();
            let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:"))
                .map(|v| v.trim().parse().unwrap()).unwrap_or(0);
            if buf.len() >= split + 4 + len { return Some(split + 4 + len); }
        }
        let mut chunk = [0u8; 8192];
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

fn rules(f: impl Fn(&str) -> Rule + Send + 'static) -> Rules { Arc::new(Mutex::new(Box::new(f))) }

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_send_whose_answer_is_lost_resolves_by_signature_to_its_sequence() {
    let net = net().await;
    let url = proxy(validator().await.rpc_url.clone(),
        rules(|m| if m == "sendTransaction" { Rule::ForwardThenHangUp } else { Rule::Forward })).await;
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    assert_eq!(p1.submit("p1".into(), batch()).await.unwrap(), 0);
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_that_cannot_be_resolved_in_time_is_unresolved_and_names_its_transaction() {
    let net = net().await;
    let url = proxy(validator().await.rpc_url.clone(),
        rules(|m| if m == "getSignatureStatuses" { Rule::HangUp } else { Rule::Forward })).await;
    let timing = Timing { finality_timeout: Duration::from_secs(5), ..TIMING };
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, timing).await;
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::Unresolved { signature: Some(_) }), "{err}");
    // It landed, which is why the error says it may have.
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &validator().await.rpc_url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 1, "the unresolved order took sequence 0");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_send_that_never_reaches_the_cluster_expires_with_no_sequence() {
    let net = net().await;
    let url = proxy(validator().await.rpc_url.clone(),
        rules(|m| if m == "sendTransaction" { Rule::HangUp } else { Rule::Forward })).await;
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let started = Instant::now();
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::Expired { .. }), "{err}");
    eprintln!("MEASURED expiry after {:?}", started.elapsed());
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &validator().await.rpc_url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 0, "the expired order must not take a sequence");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_that_fails_on_chain_after_preflight_reports_the_programs_error() {
    let net = net().await;
    let v = validator().await;
    // Preflight would refuse this order, so the proxy skips it and the chain executes it.
    let url = proxy(v.rpc_url.clone(),
        rules(|m| if m == "sendTransaction" { Rule::ForwardSkippingPreflight } else { Rule::Forward })).await;
    let uninitialized = Arc::new(Keypair::new());
    let relay_url = serve(RelayService::new(uninitialized.clone(), net.keys.clone(), net.dir.clone())).await;
    let p1 = SolanaOrderer::new("p1".into(), net.p1.insecure_clone(), uninitialized.pubkey(), net.keys.clone(),
        RelayClient::connect(relay_url).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(url), TIMING).unwrap();
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    let OrderError::Failed { error, .. } = &err else { panic!("{err}") };
    assert_eq!(*error, TransactionError::InstructionError(1,
        solana_instruction::error::InstructionError::Custom(3012)), "{err}");
}
```

- [ ] **Run them, watch five fail.**
  `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-chain --test solana_orderer -- --ignored`
  Expected `test result: FAILED. 5 passed; 5 failed`, and each failure for its own reason. The
  transaction signatures and the port numbers differ per run:

```
a_relay_that_stores_another_root_is_refused_and_nothing_is_ordered
    order transaction <signature> failed: Error processing Instruction 0: custom program error: 0x2
a_receipt_by_another_key_is_refused_and_nothing_is_ordered
    order transaction <signature> failed: Error processing Instruction 0: custom program error: 0x2
a_send_that_never_reaches_the_cluster_expires_with_no_sequence
    the chain call failed: error sending request for url (http://127.0.0.1:<port>/)
a_send_whose_answer_is_lost_resolves_by_signature_to_its_sequence
    called `Result::unwrap()` on an `Err` value: Chain("error sending request for url (http://127.0.0.1:<port>/)")
an_order_that_fails_on_chain_after_preflight_reports_the_programs_error
    order transaction <signature> carries no sequence
```

  **The first two fail at the ed25519 precompile**, instruction 0, before `order` runs. That is the
  chain refusing what Task 4 refuses before paying a fee.

- [ ] **Write the implementation.** Replace `crates/altcanton-chain/src/solana.rs` whole:

```rust
//! The Solana submitter: an [`Orderer`] that stores a batch at the relay and orders its root on
//! the chain.
//!
//! **Every instruction is built by hand, from bytes.** The workspace never depends on
//! `anchor-lang`, so the discriminators and account lists below mirror the program's
//! `#[derive(Accounts)]` structs, and `tests/program.rs` runs the same bytes on LiteSVM.

use crate::relay::{self, MemberKeys};
use crate::{OrderError, Orderer, ORDERING_PROGRAM_ID};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::StoreRequest;
use altcanton_proto::Envelope;
use altcanton_validation::batch::{Batch, Salt};
use altcanton_validation::Hash;
use base64::Engine;
use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_client::rpc_config::{RpcSendTransactionConfig, RpcTransactionConfig};
use solana_commitment_config::{CommitmentConfig, CommitmentLevel};
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::Transaction;
use solana_transaction_status_client_types::{option_serializer::OptionSerializer,
    TransactionConfirmationStatus, UiTransactionEncoding};
use std::sync::Arc;
use std::time::Duration;
use tonic::transport::Channel;

pub fn program_id() -> Address { ORDERING_PROGRAM_ID.parse().expect("a valid base58 constant") }

/// Anchor's instruction discriminator: the first eight bytes of `sha256("global:<name>")`.
pub fn discriminator(name: &str) -> [u8; 8] {
    Sha256::digest(format!("global:{name}")).as_slice()[..8].try_into().expect("a sha256 is 32 bytes")
}

/// The relay's counter. Its seeds hold the relay's key, so a new relay key starts a new sequence.
pub fn counter_address(relay: &Address) -> Address {
    Address::find_program_address(&[b"counter", relay.as_ref()], &program_id()).0
}

/// `Initialize`'s accounts: the payer, who must be the relay; the counter; the system program.
pub fn initialize_instruction(relay: &Address) -> Instruction {
    let mut data = discriminator("initialize").to_vec();
    data.extend_from_slice(relay.as_ref());
    Instruction {
        program_id: program_id(),
        accounts: vec![
            AccountMeta::new(*relay, true),
            AccountMeta::new(counter_address(relay), false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
        data,
    }
}

/// `Order`'s accounts: the submitter, the counter, the instructions sysvar.
pub fn order_instruction(submitter: &Address, relay: &Address, root: &Hash) -> Instruction {
    let mut data = discriminator("order").to_vec();
    data.extend_from_slice(&root.0);
    Instruction {
        program_id: program_id(),
        accounts: vec![
            AccountMeta::new_readonly(*submitter, true),
            AccountMeta::new(counter_address(relay), false),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false),
        ],
        data,
    }
}

/// The relay's receipt as the program demands it: one signature, every offset inline.
pub fn receipt_instruction(relay: &Address, receipt: &[u8; 64], signature: &Signature) -> Instruction {
    let signature: [u8; 64] = (*signature).into();
    solana_ed25519_program::new_ed25519_instruction_with_signature(receipt, &signature, &relay.to_bytes())
}

/// Create the relay's counter, paid for by the relay. A second call fails, because the address
/// already holds an account. Waits for finalized.
///
/// **Not the client's `..._with_spinner_...` form**, which draws a progress bar on stderr. Every
/// binary here writes JSON events to stderr, and a spinner would break that stream.
pub async fn initialize(rpc: &RpcClient, relay: &Keypair) -> Result<Signature, OrderError> {
    let blockhash = rpc.get_latest_blockhash_with_commitment(CommitmentConfig::finalized()).await
        .map_err(chain)?.0;
    let message = Message::new(&[initialize_instruction(&relay.pubkey())], Some(&relay.pubkey()));
    let tx = Transaction::new(&[relay], message, blockhash);
    let config = RpcSendTransactionConfig {
        preflight_commitment: Some(CommitmentLevel::Finalized),
        ..RpcSendTransactionConfig::default()
    };
    rpc.send_and_confirm_transaction_with_config(&tx, CommitmentConfig::finalized(), config)
        .await
        .map_err(|e| match e.get_transaction_error() {
            Some(error) => OrderError::Failed { signature: tx.signatures[0].to_string(), error },
            None => chain(e),
        })
}

fn chain(e: impl std::fmt::Display) -> OrderError { OrderError::Chain(e.to_string()) }

/// How long a submit may wait, and how often it asks.
#[derive(Clone, Debug)]
pub struct Timing {
    /// The bound on one submit, from the relay call to the finalized return data. When it passes
    /// with the transaction unresolved, `submit` returns [`OrderError::Unresolved`].
    pub finality_timeout: Duration,
    /// How often a submit asks for its transaction's status.
    pub poll_interval: Duration,
}

struct Inner {
    id: String,
    keypair: Keypair,
    relay_key: Address,
    members: MemberKeys,
    relay: RelayClient<Channel>,
    rpc: RpcClient,
    timing: Timing,
}

/// A member's submitter. It clones as a handle onto one keypair, one relay channel and one RPC
/// client.
#[derive(Clone)]
pub struct SolanaOrderer {
    inner: Arc<Inner>,
}

impl SolanaOrderer {
    /// `id` must be this keypair's id in `members`, or every submit would be attributed to
    /// another member.
    pub fn new(id: String, keypair: Keypair, relay_key: Address, members: MemberKeys,
        relay: RelayClient<Channel>, rpc: RpcClient, timing: Timing) -> Result<SolanaOrderer, String>
    {
        match members.key_of(&id) {
            Some(key) if *key == keypair.pubkey() => {}
            Some(key) => return Err(format!("--member-keys gives {id} the key {key}, not this keypair's")),
            None => return Err(format!("--member-keys does not name {id}")),
        }
        Ok(SolanaOrderer { inner: Arc::new(Inner { id, keypair, relay_key, members, relay, rpc, timing }) })
    }
}

impl Orderer for SolanaOrderer {
    fn submit(
        &self,
        sender: String,
        envelopes: Vec<Envelope>,
    ) -> impl Future<Output = Result<u64, OrderError>> + Send {
        let inner = self.inner.clone();
        async move {
            if sender != inner.id {
                return Err(OrderError::WrongSender { sender, id: inner.id.clone() });
            }
            let deadline = tokio::time::Instant::now() + inner.timing.finality_timeout;
            inner.order(envelopes, deadline).await
        }
    }
}

impl Inner {
    /// **Two stages, one deadline.** Until the transaction is signed, a timeout proves nothing was
    /// sent. After it, a timeout names the signature, because the order may still land.
    async fn order(&self, envelopes: Vec<Envelope>, deadline: tokio::time::Instant) -> Result<u64, OrderError> {
        let (tx, last_valid) = tokio::time::timeout_at(deadline, self.prepare(envelopes)).await
            .unwrap_or(Err(OrderError::Unresolved { signature: None }))?;
        let signature = tx.signatures[0];
        tokio::time::timeout_at(deadline, self.send_and_resolve(&tx, last_valid)).await
            .unwrap_or_else(|_| Err(OrderError::Unresolved { signature: Some(signature.to_string()) }))
    }

    /// Store the batch, check the receipt, and sign the order transaction.
    async fn prepare(&self, envelopes: Vec<Envelope>) -> Result<(Transaction, u64), OrderError> {
        let members = self.members.members();
        let salts = fresh_salts(members.leaf_count());
        let root = Batch::new(&members, &salts,
            envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice())))
            .map_err(OrderError::Batch)?
            .root();

        let submitter = self.keypair.pubkey();
        let response = self.relay.clone().store(StoreRequest {
            submitter: submitter.to_bytes().to_vec(),
            envelopes,
            salts: salts.iter().map(|s| s.to_vec()).collect(),
            signature: self.keypair.sign_message(&relay::store_message(&root)).as_ref().to_vec(),
        }).await.map_err(OrderError::Relay)?.into_inner();

        // The relay recomputed the root. A different one is a relay that stored another batch.
        let relay_root = relay::hash_of(&response.root).map_err(|e| OrderError::BadReceipt(e.to_string()))?;
        if relay_root != root {
            return Err(OrderError::RelayRootMismatch { ours: root, relay: relay_root });
        }
        let receipt = relay::receipt_message(&root, &submitter);
        let signature = relay::signature_of(&response.receipt)
            .map_err(|e| OrderError::BadReceipt(e.to_string()))?;
        // Checked here, where it costs nothing. The program would refuse it too, after a fee.
        if !signature.verify(self.relay_key.as_ref(), &receipt) {
            return Err(OrderError::BadReceipt("the receipt does not verify under the relay's key".into()));
        }

        let (blockhash, last_valid) = self.rpc
            .get_latest_blockhash_with_commitment(CommitmentConfig::finalized()).await.map_err(chain)?;
        let message = Message::new(
            &[receipt_instruction(&self.relay_key, &receipt, &signature),
              order_instruction(&submitter, &self.relay_key, &root)],
            Some(&submitter));
        Ok((Transaction::new(&[&self.keypair], message, blockhash), last_valid))
    }

    async fn send_and_resolve(&self, tx: &Transaction, last_valid: u64) -> Result<u64, OrderError> {
        let tx_signature = tx.signatures[0];

        let config = RpcSendTransactionConfig {
            preflight_commitment: Some(CommitmentLevel::Finalized),
            ..RpcSendTransactionConfig::default()
        };
        if let Err(e) = self.rpc.send_transaction_with_config(tx, config).await {
            // A preflight rejection is final: the RPC simulated the transaction and never
            // forwarded it. Any other error may have come after the transaction reached the
            // cluster, so the status loop below resolves it.
            if let Some(error) = e.get_transaction_error() {
                return Err(OrderError::Failed { signature: tx_signature.to_string(), error });
            }
            tracing::warn!(node = %self.id, signature = %tx_signature, error = %e,
                "sending the order failed; resolving it by signature");
        }
        self.resolve(tx_signature, last_valid).await
    }

    /// Wait until the transaction is finalized or provably never will be.
    ///
    /// **Only two outcomes end the wait without a sequence.** The transaction failed, or the
    /// finalized block height passed the blockhash's last valid height with no status, so no
    /// validator can include it any more. An RPC error proves neither, so it retries, and the
    /// caller's `finality_timeout` bounds the retries.
    async fn resolve(&self, signature: Signature, last_valid: u64) -> Result<u64, OrderError> {
        loop {
            match self.rpc.get_signature_statuses_with_history(&[signature]).await {
                Ok(response) => match response.value.into_iter().next().flatten() {
                    Some(status) => {
                        if let Some(error) = status.err {
                            return Err(OrderError::Failed { signature: signature.to_string(), error });
                        }
                        if status.confirmation_status == Some(TransactionConfirmationStatus::Finalized) {
                            return self.sequence_of(&signature).await;
                        }
                    }
                    None => match self.rpc.get_block_height_with_commitment(CommitmentConfig::finalized()).await {
                        Ok(height) if height > last_valid => {
                            return Err(OrderError::Expired { signature: signature.to_string() });
                        }
                        Ok(_) => {}
                        Err(e) => tracing::warn!(node = %self.id, %signature, error = %e,
                            "reading the finalized block height failed; retrying"),
                    },
                },
                Err(e) => tracing::warn!(node = %self.id, %signature, error = %e,
                    "reading the order's status failed; retrying"),
            }
            tokio::time::sleep(self.timing.poll_interval).await;
        }
    }

    /// The sequence `order` returned, read from the finalized transaction's return data.
    async fn sequence_of(&self, signature: &Signature) -> Result<u64, OrderError> {
        let config = RpcTransactionConfig {
            encoding: Some(UiTransactionEncoding::Base64),
            commitment: Some(CommitmentConfig::finalized()),
            max_supported_transaction_version: Some(0),
        };
        let tx = self.rpc.get_transaction_with_config(signature, config).await.map_err(chain)?;
        let meta = tx.transaction.meta.ok_or_else(|| OrderError::NoReturnData { signature: signature.to_string() })?;
        let OptionSerializer::Some(data) = meta.return_data else {
            return Err(OrderError::NoReturnData { signature: signature.to_string() });
        };
        if data.program_id != ORDERING_PROGRAM_ID {
            return Err(OrderError::NoReturnData { signature: signature.to_string() });
        }
        let bytes = base64::engine::general_purpose::STANDARD.decode(&data.data.0)
            .map_err(|_| OrderError::NoReturnData { signature: signature.to_string() })?;
        let bytes: [u8; 8] = bytes.try_into()
            .map_err(|_| OrderError::NoReturnData { signature: signature.to_string() })?;
        Ok(u64::from_le_bytes(bytes))
    }
}

/// One salt per leaf, from the operating system's RNG.
fn fresh_salts(n: usize) -> Vec<Salt> {
    (0..n).map(|_| {
        let mut salt = [0u8; 32];
        getrandom::fill(&mut salt).expect("the operating system's RNG is available");
        salt
    }).collect()
}
```

- [ ] **Run them, watch them pass.** The same command. Expected
  `test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`, in about 23 s.
  Then `pgrep -fl solana-test-validator` prints nothing within three seconds.

- [ ] **Fail each by sabotage.** The same procedure, the validator command. All in
  `crates/altcanton-chain/src/solana.rs`. Measured in the spike:

| Row | Replace | With | Red |
|---|---|---|---|
| S1 | `        if relay_root != root {` | `        if false {` | 1: `a_relay_that_stores_another_root_is_refused_and_nothing_is_ordered` |
| S2 | `        if !signature.verify(self.relay_key.as_ref(), &receipt) {` | `        if false {` | 1: `a_receipt_by_another_key_is_refused_and_nothing_is_ordered` |
| S3 | the two-line `tracing::warn!(… "sending the order failed; resolving it by signature");` | `            return Err(chain(e));` | 2: `a_send_whose_answer_is_lost_resolves_by_signature_to_its_sequence`, `a_send_that_never_reaches_the_cluster_expires_with_no_sequence` |
| S4 | `Ok(height) if height > last_valid => {` | `Ok(height) if height > last_valid && false => {` | 1: `a_send_that_never_reaches_the_cluster_expires_with_no_sequence`, after the 60 s finality timeout |
| S6 | the three-line `if let Some(error) = status.err { return Err(OrderError::Failed { … }); }` | `                        if let Some(_error) = status.err {}` | 1: `an_order_that_fails_on_chain_after_preflight_reports_the_programs_error` |
| S7 | `        if data.program_id != ORDERING_PROGRAM_ID {` | `        if false {` | **0, a named accept** |
| S11 | the three-line `if let Some(error) = e.get_transaction_error() { return Err(OrderError::Failed { … }); }` | `            let _ = e.get_transaction_error();` | 1: `an_order_against_a_counter_never_initialized_fails_with_the_programs_error` |

- [ ] **Add the CHANGELOG entry.** In `CHANGELOG.md`, replace:

```markdown
- Layer 2 contract-author model layer (`altcanton-contract`)
```

  with:

```markdown
- The Solana submitter (`altcanton-chain`). `solana::SolanaOrderer` implements `Orderer` for the Solana ordering design. It draws one salt per leaf from the operating system's RNG, stores the batch at the relay, and refuses a relay that answers with another root or a receipt that does not verify. It then sends one transaction holding the receipt and `order`, and waits for finalized. A send that fails without a preflight rejection is resolved by the transaction's signature, because it may have reached the cluster. The wait ends in a sequence, in `Failed` when the chain executed the transaction and it failed, in `Expired` once the finalized block height passes the blockhash's last valid height, or in `Unresolved` when `Timing::finality_timeout` passes first. `Unresolved` names the transaction, because the order may still land. `solana::initialize` creates a relay's counter. Ten tests run against a local `solana-test-validator`, in a sixth test group.
- Layer 2 contract-author model layer (`altcanton-contract`)
```

- [ ] **Run the compile gate and the lint gate.** Both as in Task 1.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/CHANGELOG.md /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/src/solana.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/solana_orderer.rs
git -C /Users/gyorgybalazsi/alt-canton commit -m "Resolve a lost send, detect expiry, and refuse a lying relay" -m "<attribution lines>"
```

---

## After Task 4: the main session's checks

The relay agents do not run these. They need the Docker window and one reader for the counts.

1. **Six groups, one at a time.** Check `docker ps` before and after each Docker group, and
   `pgrep -fl solana-test-validator` after the sixth.

| Group | Before | After | Source of "after" |
|---|---|---|---|
| workspace | 586 | 614 | +9 wire, +15 relay service, +4 offline. **Measured** at the replay's `6479c40`: 614 passed, 15 ignored (5 before, +10 validator). |
| `altcanton-participant` | 102 | 102 | not rerun; no test changes, and its build gains only the relay module |
| `altcanton-store` | 18 | 18 | not rerun; no change reaches its tests |
| `altcanton-view` | 28 | 28 | not rerun; no change reaches its tests |
| `altcanton-ledger` | 6 | 6 | not rerun; no change reaches its tests |
| validator | — | 10 | **Measured** at the replay's `6479c40` |
| **total** | **740** | **778** | |

   Sum with `grep -oE '^test result: ok\. [0-9]+ passed'`, and check
   `grep 'test result' <log> | grep -v '; 0 filtered out;'` prints nothing.
2. **The compile gate and the lint gate.**
3. **`git -C /Users/gyorgybalazsi/alt-canton diff --stat main -- /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures`**
   prints nothing.
4. **`/code-review high`**, then a lens scoped to whatever that review's fixes change.

---

## Accepted gaps and open items

**The author's accepts, which the pilot has not reviewed:**

- **The relay's crash-consistency steps are unpinned.** Writing in place instead of through a
  temporary file (R4), rewriting an existing batch (R5), and dropping `sync_all` (R6) each left
  every test green. Each matters only when the process dies mid-write, and no test kills one.
- **The return data's program id check is unpinned** (S7). Rules 3 and 4 of the program already
  make `order`'s return data the transaction's last, so no reachable transaction carries another
  program's.
- **The preflight commitment level is unpinned.** No test tells finalized preflight from
  confirmed.
- **An aborted submit may still land**, which is branch one's second obligation. The mediator drops
  its in-flight verdicts when it stops, and a dropped task can abandon a transaction already sent.
  That verdict may then reach every node after the mediator has stopped. It is still the verdict
  the mediator decided, so a node that applies it applies a correct result. `Unresolved` states
  the same for a submit that times out.
- **A member can store batches it never orders**, which grows the directory. Decision 3 closes this
  to strangers only. Issue #128's retention rule covers it.
- **`Unresolved { signature: None }` means "nothing was sent"** (decision 18). A reader must know the
  variant's doc to tell its two meanings apart.

**The pilot's earlier accepts that this branch relies on:** the unpruned batch directory (#128), and
a replayable signed `Fetch`, both from 2026-09-12.

**Branch one's third obligation, issue #84's two verdicts for one root, passes to 3.3.**

**Passes to 3.2, the reader:**

- The reader builds its member list with `MemberKeys::members`, maps a signer with
  `MemberKeys::id_of`, signs with `relay::fetch_message`, and decodes with `relay::leaf_from_wire`.
- A new validator test binary joins the sixth group's command, and uses `tests/common/mod.rs`.
- Sequence 0 arrives as 8 bytes of return data, measured. The design's parse rule can require them.
- A slot takes about 73 ms at `--ticks-per-slot 8`, so the design's `--poll-interval-ms 50` samples
  faster than a slot. The reader's plan decides the value.

**Passes to 3.3, the wiring:**

- **The design has no flag for `Timing::finality_timeout`.** It must exceed expiry plus finality:
  about 15 s at `--ticks-per-slot 8`, measured, and more at the default slot time, which is not
  measured.
- The synchronizer calls `initialize` only when the counter account does not exist, as the design
  says, because a second call fails.
- `--relay-keypair` and `--keypair` load a keypair file, and `--member-keys` parses into
  `MemberKeys`.
- `RelayService::new` needs its directory to exist; `--batch-dir` creates it or refuses.

**Design sentences this branch makes false, for 3.3's amendment:**

- "a slot 50 ms" in the Constraints: about 73 ms, measured.
- "`Relay.Store` returns an ed25519 signature over `root ‖ submitter`" holds, and `Store` now also
  requires a member's key and signature (decision 3).
- "It calls `Relay.Store` with the envelopes and its own public key": the request also carries the
  salts and a signature.
- "The arithmetic gives 1.6 s" for finality: a submit measured 2.55 s.

---

## Self-review

**Design coverage, for the items this branch owns.**

| Design requirement | Task |
|---|---|
| `Relay.Store` recomputes the root, writes the batch, returns the receipt over `root ‖ submitter` | 2 |
| The relay writes each batch to `--batch-dir` before it answers `Store` | 2 (`a_relay_that_cannot_write_the_batch_issues_no_receipt`) |
| `Store` carries one salt per leaf; `Fetch` returns a leaf's salt (branch two's decision 1) | 1, 2 |
| `Fetch` is signed with the node's own key and checked against `--member-keys` | 1, 2 |
| The reader asks for two leaves, its own and the broadcast leaf | 2, one call (decision 4) |
| The relay restarts and still serves a batch whose root is already ordered | 2 (`a_restarted_relay_serves_a_batch_it_stored_before`) |
| The node checks that the returned root equals its own | 4 |
| A transaction holding the Ed25519SigVerify instruction and `order`, nothing after, index fields `u16::MAX` | 3 (`receipt_instruction`, `new_ed25519_instruction_with_signature`) |
| Wait for finalized, read the sequence from return data | 3 |
| The submitter draws each salt from the operating system's RNG | 3 (S10) |
| A blockhash that expires: no sequence, `submit` returns an error | 4 |
| A lost RPC connection: resolve by signature before reporting failure | 4 |
| The program rejects an `order`: no sequence, the counter does not move | 3 (preflight), 4 (on chain) |
| A second `initialize` fails | 3 |
| A relay returning another root is refused at submit time | 4 |
| Branch one: bound the finality wait | 3 (`Timing`, `Unresolved`) |
| Branch one: treat an aborted submit as possibly landed | accept above, and `Unresolved`'s doc |
| The finality time at `--ticks-per-slot 8` | measured above |
| The validator group: `--reset`, `--bpf-program`, `--ticks-per-slot 8` | 3 (harness) |
| `--poll-interval-ms 50` for the group's nodes | 3.2 |
| The synchronizer calls `initialize` at start-up | 3.3 |

**Placeholders.** None. `<attribution lines>` stands for the session's attribution, which the
constraints name. `<signature>` and `<port>` mark values that change per run.

**Names.** The test names in every sabotage table were copied from the replay's test output.
