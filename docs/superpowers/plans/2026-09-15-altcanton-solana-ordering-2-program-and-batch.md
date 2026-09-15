# Solana Ordering, Branch Two: the Program and the Batch Commitment — Implementation Plan

**Goal:** a Solana program assigns sequences to batch roots under the design's four rules, and a
batch's per-recipient Merkle commitment exists for branch three's relay and reader to use.
**Architecture:** `altcanton_validation::batch` builds the commitment and verifies a recipient's
delivery against its root. An Anchor program under `solana-programs/ordering/` holds one counter
per relay key, and a test-only probe program attacks it. `altcanton-chain`'s tests run both
committed `.so` files on LiteSVM, and `just build-program` rebuilds them.
**Spec:** `docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`, the second of
the three branches its open questions name.
**Execution:** relay — four tasks in order. Task 3 consumes Task 2's program, harness and recipe,
and Task 4 consumes Task 3's probe. Task 1 consumes nothing, but Tasks 1 and 2 both edit
`CLAUDE.md` and `CHANGELOG.md`, so no two tasks run together.

**Every code block below was compiled and run in a spike on 2026-09-15.** The spike was a local
clone of `main` at `a018469`, kept in the session's scratchpad. None of its code is committed.

- **The spike built the whole branch and failed each test by sabotage.** Program sabotages rebuilt
  the `.so` each time. The tables at the end record every reading.
- **A second clone replayed the program's intermediate states.** Tasks 2, 3 and 4 each run a test
  red before the code that turns it green. Each named red was measured on that task's starting
  state.
  The signer test joined after that replay. It passes in every state, because Task 2's accounts
  struct already carries `Signer`, so each pass count below includes it without a new reading.
- **The addresses changed after the spike.** The spike used two throwaway addresses whose seed
  phrases reached a transcript. This plan's two were generated afterwards, printed without seeds,
  and their keypair files deleted.
- **A last check assembled the plan's own pieces at the real addresses.** Task 2's test file, then
  Task 3's and Task 4's appended blocks, each compiled with zero warnings. The final programs built
  with no ID rewrite and no warning, and all 19 program tests passed.

---

## Scope of this branch

The design says the second branch "takes the program and `batch.rs`, which need no relay". It
also puts the emptiness guards "in the same commit as the batch module". This plan draws the rest
of the boundary.

**In this branch:**

- `altcanton_validation::batch` and its four domain separators (Task 1).
- The emptiness guards on `--id` and `--mediator` (Task 1).
- The Anchor workspace, the program's address, `initialize`, a bare `order`, `just build-program`,
  and the LiteSVM harness (Task 2).
- The receipt check, and the probe that proves the forgery test's control (Task 3).
- Rules 3 and 4, the instructions-sysvar pin and the counter's overflow check (Task 4).

**Not in this branch, and all of it belongs to branch three:**

- `Relay.Store`, `Relay.Fetch`, `relay.proto` and the relay's `--batch-dir`.
- The Solana submitter, the chain reader, `last_signature` in the store, and `apply_stream`'s
  `Stream` bound.
- Every new flag: `--ordering`, `--rpc-url`, `--relay`, `--keypair`, `--member-keys`,
  `--fetch-timeout-ms`, `--poll-interval-ms`, `--relay-keypair` and `--batch-dir`.
- The sixth test group against `solana-test-validator`, the finality measurement, the adversarial
  relay, and `just demo-layer3-up solana`.

---

## Decisions this plan takes

### The pilot's, on 2026-09-15

The author proposed each one with its alternatives, and the pilot took every recommendation.

1. **A leaf commits to its recipient and to a hash of its envelopes.** The design words an absence
   proof as "the inclusion proof of two leaves", and a leaf's inclusion proof carries its
   envelopes. A node asking about itself would then receive its neighbours' payloads, which undoes
   B2's request-path privacy. Here an absence proof carries each neighbour's id and contents hash
   only. **The cost is a fourth domain separator**, `altcanton-batch-contents-v1`, beside the
   design's three. The rejected alternatives were the design's literal wording, and one leaf per
   configured member.
2. **The programs are a Cargo workspace of their own**, at `solana-programs/ordering/`, as the
   design's component table places them. The global rule wants one workspace per repository, and
   the measured reason sits beside the nested `[workspace]` table. Anchor's release profile can
   live only in a workspace root, and in the root it moved `counter_guest.wasm`'s bytes. The
   rejected alternatives were root members without that profile, and root members with it, which
   would rebuild all six fixtures.
3. **Rule 4's match on the out-of-bounds error is a named accept.** The accounts struct pins the
   instructions-sysvar address, so no reachable input produces another error. Replacing the match
   with `Err(_)` left every program test green. The specific match stays as defence in depth, as
   the design words it.
4. **The two PATH lines avm's installer appended stay** in `~/.profile` and `~/.zprofile`. Branch
   three needs Agave 4.2.2's `solana-test-validator` on PATH.

### The author's, which the pilot has not reviewed

Each names its alternative.

5. **The plan's addresses were generated while writing the plan**, not by its first task. The
   design says the address is "generated once by the plan's first task". Generating it here puts a
   literal in every code block, so no executor substitutes a string. The alternative leaves a
   substitution step in Tasks 2 and 3.
6. **The address has three copies, not two.** The design names `declare_id!` and the reader's
   parse check "and nowhere else". `Anchor.toml` is a third copy, because `anchor build` otherwise
   rewrites `declare_id!` to a fresh keypair's address. That rewrite was measured on 2026-09-15.
   `the_three_copies_of_the_program_address_agree` checks all three. `altcanton-chain` holds the
   constant now, and branch three's reader reads it there.
7. **The `.so` files are committed.** The design leaves this to a measurement, and the measurement
   says they reproduce. It held across two paths and across `cargo-build-sbf` 4.1.0 and 4.3.0.
8. **`just build-program` needs a new reason, and it is the toolchain.** The design's line 549 cites
   `rust-src` rewriting fixtures, and PR #137 measured that `rust-src` moves none. Only this recipe
   needs avm, anchor-cli 1.2.0, Agave 4.2.2 and platform-tools v1.57. No test or demo runs it,
   because its outputs are committed.
9. **A test-only probe program joins the real one.** The design asks for a CPI test and for a
   forgery test whose control sends the forgery "to a deliberately unpinned instruction". Neither
   can live in the production program. The probe is a second Anchor program with a second
   committed `.so`, in the way `adversarial-guests/` holds hostile guests.
10. **`initialize` requires its payer to be the relay.** The design says "no other node can create
    the account", and that holds only if `initialize` enforces it. The alternative lets anyone pay
    for any relay's counter, which leaves the account identical but the design's sentence false.
11. **The receipt is the first Ed25519SigVerify instruction before `order`.** The design says the
    program "scans ... for an instruction whose program id is" the precompile's. A later receipt is
    never read. The forgery test pins it: a scan reading only the instruction before `order` read the decoy and failed that test, measured.
12. **The program's tests live in `altcanton-chain` and run in the workspace group.** LiteSVM needs
    no validator and no Docker. The suite therefore stays at five groups in this branch, and branch
    three adds the sixth. The alternative is a group of its own for 19 tests that need nothing.
13. **The program's error enum is declared whole in Task 2.** Anchor numbers errors from 6000 in
    declaration order, and the tests pin the numbers. Growing the enum task by task would renumber
    it. Unused variants raise no warning.
14. **`just lint` gains a line for the Anchor workspace**, with `-D warnings`. The root workspace
    line never reaches a nested workspace. Measured on the final tree: clippy exits 0.

---

## The five facts the design left unmeasured

The design says they "must be measured before the plan's tasks depend on them". Four are measured
here. The first belongs to branch three.

| Fact | Reading on 2026-09-15 | How |
|---|---|---|
| Finality at `--ticks-per-slot 8` | **Not measured.** No task in this branch runs a validator. | Branch three |
| `solana-client` 4.2.2 and `litesvm` 0.16.0 against this lockfile | `litesvm` resolves. It moves one existing package, `thiserror` 2.0.18 to 2.0.20, and adds 269. `solana-client` is branch three's. | Diff of `Cargo.lock` package sets before and after |
| The release trains | Unchanged. `anchor-lang` and `anchor-cli` stable 1.2.0 (2.0.0-rc.1 in flight). `litesvm` 0.16.0. `solana-client` stable 4.2.2. Agave v4.2.2 is still Latest; v4.3.0-rc.1 is not stable. | crates.io API and `gh release list --repo anza-xyz/agave` |
| The client API for an Ed25519SigVerify instruction over an earlier signature | `solana_ed25519_program::new_ed25519_instruction_with_signature(message, signature, pubkey)` in 3.0.0. It sets all three index fields to `u16::MAX`, which is exactly what the program's pins require. | Its source, and every receipt in `tests/program.rs` |
| Whether an Anchor build reproduces | **Yes.** Two paths, and `cargo-build-sbf` 4.1.0 and 4.3.0, gave one hash each for both programs. Every run printed its `Compiling altcanton-ordering` line, which is the control. | `shasum -a 256` over `target/deploy/*.so` |

**Four more facts cost real time, and each changes a task.**

- **avm resolves a Solana CLI per project.** Without `[toolchain] solana_version`, Anchor 1.2.0
  maps to Solana 3.1.10, and the `anchor` proxy installs it on first use. The installer appends a
  PATH line to `~/.profile` and `~/.zprofile`. Source: `avm/src/solana.rs` at v1.2.0.
- **Agave 4.2.2 bundles its own `cargo-build-sbf`, version 4.1.0**, whose default is platform-tools
  v1.54. `anchor build` passes `--tools-version v1.57` explicitly, so the default never applies.
- **`anchor build` rewrites `declare_id!`** when `Anchor.toml` does not name the program and
  `target/deploy` holds no keypair. `--ignore-keys` does not stop it. A fresh checkout has no
  `target/deploy`, so without the `Anchor.toml` table every first build would dirty the tree.
- **The guests' build graph does not move.** `cargo tree -e normal,build --target wasm32-wasip1`
  over the eight guests printed the same 24 packages before and after `litesvm` joined the
  lockfile. No `.wasm` fixture can move in this branch.

---

## Global Constraints

### From the design, verbatim

The design says: "The plan copies this section verbatim, so a vague line here is a vague line in
every task." Several lines govern branch three only.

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

### How this branch reads five of those lines

- **"The program also depends on `solana-instructions-sysvar` 3, `solana-sdk-ids` 3 and
  `solana-instruction` 3".** The program crate depends on exactly those. The probe depends on the
  first two only.
- **"The program's address is one constant ... and nowhere else."** Decision 6 adds `Anchor.toml`
  as a third copy, for a measured reason.
- **"whether it is committed depends on one measurement".** The measurement says reproducible, so
  both `.so` files are committed (decision 7).
- **"Nothing in `example-contracts/` or `adversarial-guests/` changes, so the six `.wasm` fixtures
  keep their bytes."** It holds. This branch also moves no package in the guests' build graph.
- **The design's testing section counts groups on the pre-#143 basis.** Its "six existing groups"
  are five since PR #143, and its "seventh group" is the sixth. This branch adds no group.

### This branch's own

- **The compile gate is `cargo check --workspace --all-targets`: exit 0 and zero warnings.** Test
  targets are not built by `cargo build --workspace`. The spike's final tree printed no warning.
- **The program gate is `just build-program`: exit 0, no `warning:` line, and `git status --short`
  showing only the task's own files.** A rewritten `declare_id!` shows as a modified `lib.rs`.
- **Every line number names the tree it counts from.** A task's numbers count from the tree the
  task before it leaves. Where a range could shift, the step quotes the text it replaces, and the
  text wins over the number.
- **A new test is shown to fail, with the output pasted.** Task 1 introduces the signatures its
  batch tests call, so those tests are written with the code, watched passing, and then failed by
  sabotaging the line each pins. Tasks 1, 2, 3 and 4 run every other test red first. The repo's
  earlier plans set this convention.
- **Before any sabotage, stage the task's files with `git add <files>`.** Restore a sabotaged file
  with `git restore <file>`, which copies it back from the index. **Never restore with
  `git checkout HEAD -- <file>`**, which reads the previous task's commit. A program sabotage also
  rebuilds the fixture, so restore both `lib.rs` and the `.so`, then rerun `just build-program`
  and confirm `git status --short` shows no fixture change.
- **`just lint` exits 0 at exactly the seven pre-existing warning locations:**
  `altcanton-execution/tests/conformance.rs:110`, `altcanton-view/src/pipeline.rs:61` and `:508`,
  `altcanton-view/tests/e2e_multi_participant.rs:73`, `altcanton-ledger/src/lib.rs:28`, and
  `altcanton-ledger/examples/demo.rs:5` and `:7`. It exits 0 whatever the count, so read the count.
- **`cargo fmt` is not a gate.** Never reformat an existing line. Write a new line in the style of
  the file it joins.
- **Run the five groups one at a time**, as `CLAUDE.md` lists them. The participant group runs at
  one thread. Check `docker ps` before and after each Docker group.
- **Run long commands in the foreground, with a 600000 ms timeout.** A relay agent that waited on a
  `run_in_background` notice sat idle for about 70 minutes after its command exited.
- **No command starts with `cd`.** Use absolute paths, `git -C` and `--manifest-path`. A `just`
  recipe may `cd` inside itself, as `build-contracts` does.
- **The toolchain is already installed on this machine:** avm 1.2.0, anchor-cli 1.2.0, Agave 4.2.2
  under `~/.local/share/solana/install/releases/4.2.2`, and platform-tools v1.57. On another
  machine, install avm with `cargo install --git https://github.com/otter-sec/anchor --tag v1.2.0
  avm --locked`, then run `avm install 1.2.0`. The first `anchor build` installs Agave 4.2.2 itself.
- **A commit subject runs to about 70 characters, with no `feat:` or `fix:` prefix.** Every commit
  message ends with the session's attribution lines. No commit message carries a closing keyword.
- **The implementer works in the canonical checkout, `/Users/gyorgybalazsi/alt-canton`**, on
  `feature/ordering-program` branched from `main` after this plan merges. Every command names that
  path. The guest-workspace plan ran the same way.

---

### Task 1: the batch commitment and the empty-name guards

**Files:**
- Create: `crates/altcanton-validation/src/batch.rs`
- Modify: `crates/altcanton-validation/src/hash.rs:26`, `:48` and `:313`
- Modify: `crates/altcanton-validation/src/lib.rs:1`
- Modify: `crates/altcanton-participant/src/config.rs:147` and `:155`
- Modify: `crates/altcanton-participant/tests/config.rs`, appended
- Modify: `crates/altcanton-sync/src/config.rs:71`
- Modify: `crates/altcanton-sync/tests/config.rs`, appended
- Modify: `CLAUDE.md:174` and the `altcanton-validation` row at `:258`
- Modify: `CHANGELOG.md`, under `## [Unreleased]` → `### Added` and `### Changed`

**Interfaces:**
- Consumes: `altcanton_model::canon::{put_bytes, put_str, put_u32}`, existing.
- Produces, for branch three:
  - `pub const altcanton_validation::batch::BROADCAST: &str = ""`
  - `pub struct Delivered { pub position: u32, pub recipients: Vec<String>, pub payload: Vec<u8> }`
  - `pub struct Neighbour { pub index: u32, pub recipient: String, pub contents: Hash, pub siblings: Vec<Hash> }`
  - `pub enum DeliveryProof { Present { leaf_count: u32, index: u32, envelopes: Vec<Delivered>, siblings: Vec<Hash> }, Absent { leaf_count: u32, left: Option<Neighbour>, right: Option<Neighbour> } }`
  - `pub enum BatchError { EmptyRecipient { position: u32 } }` and `pub enum ProofError { RootMismatch, WrongPathLength, IndexOutOfRange { index: u32, leaf_count: u32 }, PositionsOutOfOrder, NotAddressed { position: u32 }, NotAdjacent, NotBracketing, MissingNeighbour }`
  - `impl Batch { pub fn new<'a>(envelopes: impl IntoIterator<Item = (&'a [String], &'a [u8])>) -> Result<Batch, BatchError>; pub fn root(&self) -> Hash; pub fn prove(&self, recipient: &str) -> DeliveryProof }`
  - `pub fn verify(root: &Hash, recipient: &str, proof: &DeliveryProof) -> Result<Vec<Delivered>, ProofError>`
  - `ParticipantConfig::parse` refuses `--id ""` and `--mediator ""`; `SyncConfig::parse` refuses `--mediator ""`.

**`Batch::new` takes pairs of slices, not `altcanton_proto::Envelope`.** `altcanton-proto` depends
on `altcanton-validation`, so the reverse edge would be a cycle. Branch three converts with
`envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice()))`.

- [ ] **Add the four separators to `hash.rs`.** After `const ROOT_DS: &[u8] = b"altcanton-root-v1";`
  at line 26, insert:

```rust
// The batch commitment's four, which `batch.rs` uses. They live here beside the other seven so
// that one test checks all eleven against each other.
pub(crate) const BATCH_CONTENTS_DS: &[u8] = b"altcanton-batch-contents-v1";
pub(crate) const BATCH_LEAF_DS: &[u8] = b"altcanton-batch-leaf-v1";
pub(crate) const BATCH_NODE_DS: &[u8] = b"altcanton-batch-node-v1";
pub(crate) const BATCH_DS: &[u8] = b"altcanton-batch-v1";
```

- [ ] **Open `hash_with` to the crate.** Replace `fn hash_with(ds: &[u8], body: &[u8]) -> Hash {`
  with `pub(crate) fn hash_with(ds: &[u8], body: &[u8]) -> Hash {`.

- [ ] **Add the four to the prefix test.** In `no_domain_separator_is_a_prefix_of_another`, replace
  `            ("root", ROOT_DS)];` with:

```rust
            ("root", ROOT_DS), ("batch-contents", BATCH_CONTENTS_DS), ("batch-leaf", BATCH_LEAF_DS),
            ("batch-node", BATCH_NODE_DS), ("batch", BATCH_DS)];
```

- [ ] **Register the module.** In `crates/altcanton-validation/src/lib.rs`, insert `pub mod batch;`
  after `pub mod authorization;`.

- [ ] **Write `batch.rs`, with its tests** — measured. Every fixture carries a two-recipient
  envelope listed out of order, two broadcasts, a recipient with two envelopes, non-zero
  positions, and a member with no leaf.

```rust
//! The batch commitment of the Solana ordering design: one Merkle leaf per recipient.
//!
//! A chain orders a 32-byte root and a relay delivers the payloads. A recipient checks what the
//! relay hands it against that root, so the relay can withhold a batch but cannot alter one.
//!
//! **A leaf commits to its recipient and to a hash of its contents**, not to the contents
//! directly. An absence proof shows the two leaves that bracket a recipient, and it carries each
//! one's id and contents hash. Carrying the contents would hand the querying node another
//! recipient's envelopes.

use crate::hash::{hash_with, Hash, BATCH_CONTENTS_DS, BATCH_DS, BATCH_LEAF_DS, BATCH_NODE_DS};
use altcanton_model::canon::{put_bytes, put_str, put_u32};
use std::collections::BTreeMap;

/// The recipient key of the broadcast leaf. An envelope with no recipients is a broadcast, as
/// `SequencedMessage` already defines it, and every broadcast envelope sits in this leaf.
pub const BROADCAST: &str = "";

/// One envelope as a recipient receives it, with its position in the batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivered {
    pub position: u32,
    pub recipients: Vec<String>,
    pub payload: Vec<u8>,
}

/// A leaf beside a recipient that has none, proven without its contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Neighbour {
    pub index: u32,
    pub recipient: String,
    pub contents: Hash,
    pub siblings: Vec<Hash>,
}

/// What a relay returns for one recipient of one batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeliveryProof {
    Present { leaf_count: u32, index: u32, envelopes: Vec<Delivered>, siblings: Vec<Hash> },
    Absent { leaf_count: u32, left: Option<Neighbour>, right: Option<Neighbour> },
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BatchError {
    #[error("envelope {position} names the empty recipient, which the broadcast leaf reserves")]
    EmptyRecipient { position: u32 },
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProofError {
    #[error("the proof does not hash to the ordered root")]
    RootMismatch,
    #[error("the proof's sibling count does not fit a tree of its leaf count")]
    WrongPathLength,
    #[error("leaf index {index} is outside a tree of {leaf_count} leaves")]
    IndexOutOfRange { index: u32, leaf_count: u32 },
    #[error("the delivered envelopes are not in batch order")]
    PositionsOutOfOrder,
    #[error("envelope {position} is not addressed to this leaf's recipient")]
    NotAddressed { position: u32 },
    #[error("an absence proof's leaves are not adjacent, or not at the tree's edge")]
    NotAdjacent,
    #[error("an absence proof's leaves do not bracket the recipient")]
    NotBracketing,
    #[error("an absence proof in a non-empty tree names no leaf")]
    MissingNeighbour,
}

/// A batch's leaves and every level of its tree, built once so each proof is a lookup.
pub struct Batch {
    leaves: Vec<(String, Vec<Delivered>)>,
    levels: Vec<Vec<Hash>>,
}

impl Batch {
    /// Envelopes in batch order, each as its recipient list and its payload.
    pub fn new<'a>(envelopes: impl IntoIterator<Item = (&'a [String], &'a [u8])>)
        -> Result<Batch, BatchError>
    {
        let mut by_recipient: BTreeMap<String, Vec<Delivered>> = BTreeMap::new();
        for (i, (recipients, payload)) in envelopes.into_iter().enumerate() {
            let position = i as u32;
            let delivered = Delivered { position, recipients: recipients.to_vec(),
                payload: payload.to_vec() };
            if recipients.is_empty() {
                by_recipient.entry(BROADCAST.to_string()).or_default().push(delivered);
                continue;
            }
            for r in recipients {
                if r.is_empty() { return Err(BatchError::EmptyRecipient { position }); }
                let leaf = by_recipient.entry(r.clone()).or_default();
                // A recipient named twice in one envelope receives it once.
                if leaf.last().map(|d| d.position) != Some(position) {
                    leaf.push(delivered.clone());
                }
            }
        }
        let leaves: Vec<(String, Vec<Delivered>)> = by_recipient.into_iter().collect();
        let mut levels =
            vec![leaves.iter().map(|(r, env)| leaf_hash(r, contents_hash(env))).collect::<Vec<_>>()];
        while levels.last().unwrap().len() > 1 {
            let next = levels.last().unwrap().chunks(2)
                .map(|pair| match pair { [l, r] => node_hash(l, r), [one] => *one, _ => unreachable!() })
                .collect();
            levels.push(next);
        }
        Ok(Batch { leaves, levels })
    }

    pub fn root(&self) -> Hash {
        root_hash(self.leaves.len() as u32, self.levels.last().unwrap().first().copied())
    }

    pub fn prove(&self, recipient: &str) -> DeliveryProof {
        let leaf_count = self.leaves.len() as u32;
        match self.leaves.binary_search_by(|(r, _)| r.as_str().cmp(recipient)) {
            Ok(i) => DeliveryProof::Present {
                leaf_count,
                index: i as u32,
                envelopes: self.leaves[i].1.clone(),
                siblings: self.siblings(i),
            },
            Err(i) => DeliveryProof::Absent {
                leaf_count,
                left: i.checked_sub(1).map(|l| self.neighbour(l)),
                right: (i < self.leaves.len()).then(|| self.neighbour(i)),
            },
        }
    }

    fn neighbour(&self, i: usize) -> Neighbour {
        let (recipient, envelopes) = &self.leaves[i];
        Neighbour { index: i as u32, recipient: recipient.clone(), contents: contents_hash(envelopes),
            siblings: self.siblings(i) }
    }

    /// Bottom-up. A level's last node with no partner is promoted and contributes no sibling.
    fn siblings(&self, mut i: usize) -> Vec<Hash> {
        let mut out = Vec::new();
        for level in &self.levels[..self.levels.len() - 1] {
            if i % 2 == 1 { out.push(level[i - 1]); } else if i + 1 < level.len() { out.push(level[i + 1]); }
            i /= 2;
        }
        out
    }
}

/// The envelopes `proof` delivers to `recipient`, once they are proven against `root`. An absence
/// proof delivers none.
pub fn verify(root: &Hash, recipient: &str, proof: &DeliveryProof) -> Result<Vec<Delivered>, ProofError> {
    match proof {
        DeliveryProof::Present { leaf_count, index, envelopes, siblings } => {
            for pair in envelopes.windows(2) {
                if pair[0].position >= pair[1].position { return Err(ProofError::PositionsOutOfOrder); }
            }
            for e in envelopes {
                let addressed = if recipient == BROADCAST { e.recipients.is_empty() }
                    else { e.recipients.iter().any(|r| r == recipient) };
                if !addressed { return Err(ProofError::NotAddressed { position: e.position }); }
            }
            let tree = fold(leaf_hash(recipient, contents_hash(envelopes)), *index, *leaf_count, siblings)?;
            if root_hash(*leaf_count, Some(tree)) != *root { return Err(ProofError::RootMismatch); }
            Ok(envelopes.clone())
        }
        DeliveryProof::Absent { leaf_count, left, right } => {
            let n = *leaf_count;
            match (left, right) {
                (None, None) => {
                    if n != 0 { return Err(ProofError::MissingNeighbour); }
                    if root_hash(0, None) != *root { return Err(ProofError::RootMismatch); }
                    return Ok(Vec::new());
                }
                (Some(l), None) => {
                    if n == 0 || l.index != n - 1 { return Err(ProofError::NotAdjacent); }
                    if l.recipient.as_str() >= recipient { return Err(ProofError::NotBracketing); }
                }
                (None, Some(r)) => {
                    if r.index != 0 { return Err(ProofError::NotAdjacent); }
                    if recipient >= r.recipient.as_str() { return Err(ProofError::NotBracketing); }
                }
                (Some(l), Some(r)) => {
                    if l.index.checked_add(1) != Some(r.index) { return Err(ProofError::NotAdjacent); }
                    if !(l.recipient.as_str() < recipient && recipient < r.recipient.as_str()) {
                        return Err(ProofError::NotBracketing);
                    }
                }
            }
            for nb in left.iter().chain(right.iter()) {
                let tree = fold(leaf_hash(&nb.recipient, nb.contents), nb.index, n, &nb.siblings)?;
                if root_hash(n, Some(tree)) != *root { return Err(ProofError::RootMismatch); }
            }
            Ok(Vec::new())
        }
    }
}

/// The tree hash a leaf reaches along its path. The index and the leaf count fix each step's
/// direction, so a proof cannot move a leaf to another position.
fn fold(leaf: Hash, index: u32, leaf_count: u32, siblings: &[Hash]) -> Result<Hash, ProofError> {
    if index >= leaf_count { return Err(ProofError::IndexOutOfRange { index, leaf_count }); }
    let (mut h, mut i, mut n) = (leaf, index, leaf_count);
    let mut next = siblings.iter();
    while n > 1 {
        if i % 2 == 1 {
            h = node_hash(next.next().ok_or(ProofError::WrongPathLength)?, &h);
        } else if i + 1 < n {
            h = node_hash(&h, next.next().ok_or(ProofError::WrongPathLength)?);
        }
        i /= 2;
        n = n.div_ceil(2);
    }
    if next.next().is_some() { return Err(ProofError::WrongPathLength); }
    Ok(h)
}

fn contents_hash(envelopes: &[Delivered]) -> Hash {
    let mut out = Vec::new();
    // Accept: no test pins this count or the recipient count below. Every field after each one is
    // length-prefixed, and the one re-split tried against them failed with neither count present.
    // Both stay as defence, the disposition `hash.rs` gives `root_hash_from_parts`'s count.
    put_u32(&mut out, envelopes.len() as u32);
    for e in envelopes {
        put_u32(&mut out, e.position);
        put_u32(&mut out, e.recipients.len() as u32);
        for r in &e.recipients { put_str(&mut out, r); }
        put_bytes(&mut out, &e.payload);
    }
    hash_with(BATCH_CONTENTS_DS, &out)
}

fn leaf_hash(recipient: &str, contents: Hash) -> Hash {
    let mut out = Vec::new();
    put_str(&mut out, recipient);
    put_bytes(&mut out, &contents.0);
    hash_with(BATCH_LEAF_DS, &out)
}

fn node_hash(left: &Hash, right: &Hash) -> Hash {
    let mut out = Vec::new();
    put_bytes(&mut out, &left.0);
    put_bytes(&mut out, &right.0);
    hash_with(BATCH_NODE_DS, &out)
}

/// The root commits to the leaf count, so two tree shapes with one top hash still differ.
fn root_hash(leaf_count: u32, tree: Option<Hash>) -> Hash {
    let mut out = Vec::new();
    put_u32(&mut out, leaf_count);
    if let Some(t) = tree { put_bytes(&mut out, &t.0); }
    hash_with(BATCH_DS, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

    /// Every shape the design asks a fixture to carry: an envelope with two recipients listed out
    /// of order, two broadcasts, a recipient with two envelopes, and non-zero positions. `p4` is a
    /// member with no envelopes, so it has no leaf.
    fn fixture() -> Vec<(Vec<String>, Vec<u8>)> {
        vec![
            (s(&["p2", "p1"]), b"to p1 and p2".to_vec()),
            (s(&[]), b"broadcast one".to_vec()),
            (s(&["p1"]), b"to p1".to_vec()),
            (s(&["p3"]), b"to p3".to_vec()),
            (s(&[]), b"broadcast two".to_vec()),
        ]
    }

    fn batch_of(envelopes: &[(Vec<String>, Vec<u8>)]) -> Batch {
        Batch::new(envelopes.iter().map(|(r, p)| (r.as_slice(), p.as_slice()))).unwrap()
    }

    fn positions(delivered: &[Delivered]) -> Vec<u32> { delivered.iter().map(|d| d.position).collect() }

    #[test]
    fn each_recipient_receives_exactly_its_envelopes_in_batch_order() {
        let b = batch_of(&fixture());
        let root = b.root();
        assert_eq!(positions(&verify(&root, "p1", &b.prove("p1")).unwrap()), vec![0, 2]);
        assert_eq!(positions(&verify(&root, "p2", &b.prove("p2")).unwrap()), vec![0]);
        assert_eq!(positions(&verify(&root, "p3", &b.prove("p3")).unwrap()), vec![3]);
        let broadcast = verify(&root, BROADCAST, &b.prove(BROADCAST)).unwrap();
        assert_eq!(positions(&broadcast), vec![1, 4]);
        assert_eq!(broadcast[1].payload, b"broadcast two".to_vec());
        let p1 = verify(&root, "p1", &b.prove("p1")).unwrap();
        assert_eq!(p1[0].recipients, s(&["p2", "p1"]));
        assert_eq!(p1[1].payload, b"to p1".to_vec());
    }

    #[test]
    fn a_recipient_named_twice_in_one_envelope_receives_it_once() {
        let b = batch_of(&[(s(&["p1", "p1"]), b"x".to_vec())]);
        assert_eq!(positions(&verify(&b.root(), "p1", &b.prove("p1")).unwrap()), vec![0]);
    }

    #[test]
    fn an_envelope_naming_the_broadcast_key_is_refused() {
        let envelopes = [(s(&["p1"]), b"x".to_vec()), (s(&["p2", ""]), b"y".to_vec())];
        let err = Batch::new(envelopes.iter().map(|(r, p)| (r.as_slice(), p.as_slice()))).err();
        assert_eq!(err, Some(BatchError::EmptyRecipient { position: 1 }));
    }

    fn present(proof: DeliveryProof) -> (u32, u32, Vec<Delivered>, Vec<Hash>) {
        match proof {
            DeliveryProof::Present { leaf_count, index, envelopes, siblings } =>
                (leaf_count, index, envelopes, siblings),
            other => panic!("expected a present proof, got {other:?}"),
        }
    }

    #[test]
    fn a_changed_payload_fails_the_root() {
        let b = batch_of(&fixture());
        let (leaf_count, index, mut envelopes, siblings) = present(b.prove("p1"));
        envelopes[1].payload = b"to p1, altered".to_vec();
        let proof = DeliveryProof::Present { leaf_count, index, envelopes, siblings };
        assert_eq!(verify(&b.root(), "p1", &proof), Err(ProofError::RootMismatch));
    }

    #[test]
    fn a_changed_position_fails_the_root() {
        let b = batch_of(&fixture());
        let (leaf_count, index, mut envelopes, siblings) = present(b.prove("p1"));
        envelopes[1].position = 3;
        let proof = DeliveryProof::Present { leaf_count, index, envelopes, siblings };
        assert_eq!(verify(&b.root(), "p1", &proof), Err(ProofError::RootMismatch));
    }

    #[test]
    fn a_dropped_envelope_fails_the_root() {
        let b = batch_of(&fixture());
        let (leaf_count, index, mut envelopes, siblings) = present(b.prove("p1"));
        envelopes.pop();
        let proof = DeliveryProof::Present { leaf_count, index, envelopes, siblings };
        assert_eq!(verify(&b.root(), "p1", &proof), Err(ProofError::RootMismatch));
    }

    /// The replacement keeps the list's length, so the count before the names cannot be what
    /// catches it.
    #[test]
    fn a_changed_recipient_list_fails_the_root() {
        let b = batch_of(&fixture());
        let (leaf_count, index, mut envelopes, siblings) = present(b.prove("p1"));
        envelopes[0].recipients = s(&["p3", "p1"]);
        let proof = DeliveryProof::Present { leaf_count, index, envelopes, siblings };
        assert_eq!(verify(&b.root(), "p1", &proof), Err(ProofError::RootMismatch));
    }

    /// `p2`'s only envelope also names `p1`, so it passes the addressing check for `p1`. Only the
    /// recipient id inside the leaf hash tells the two leaves apart.
    #[test]
    fn another_recipients_leaf_fails_the_root() {
        let b = batch_of(&fixture());
        assert_eq!(verify(&b.root(), "p1", &b.prove("p2")), Err(ProofError::RootMismatch));
    }

    #[test]
    fn a_leaf_moved_to_another_index_fails_the_root() {
        let b = batch_of(&fixture());
        let (leaf_count, _, envelopes, siblings) = present(b.prove("p2"));
        let proof = DeliveryProof::Present { leaf_count, index: 3, envelopes, siblings };
        assert_eq!(verify(&b.root(), "p2", &proof), Err(ProofError::RootMismatch));
    }

    #[test]
    fn envelopes_out_of_batch_order_are_refused() {
        let b = batch_of(&fixture());
        let (leaf_count, index, mut envelopes, siblings) = present(b.prove("p1"));
        envelopes.swap(0, 1);
        let proof = DeliveryProof::Present { leaf_count, index, envelopes, siblings };
        assert_eq!(verify(&b.root(), "p1", &proof), Err(ProofError::PositionsOutOfOrder));
    }

    #[test]
    fn an_envelope_not_addressed_to_the_recipient_is_refused() {
        let b = batch_of(&fixture());
        let (leaf_count, index, mut envelopes, siblings) = present(b.prove("p1"));
        envelopes[1].recipients = s(&["p3"]);
        let proof = DeliveryProof::Present { leaf_count, index, envelopes, siblings };
        assert_eq!(verify(&b.root(), "p1", &proof), Err(ProofError::NotAddressed { position: 2 }));
    }

    /// The broadcast leaf is the other half of the addressing rule: it holds only envelopes with
    /// no recipients.
    #[test]
    fn an_addressed_envelope_in_the_broadcast_leaf_is_refused() {
        let b = batch_of(&fixture());
        let (leaf_count, index, mut envelopes, siblings) = present(b.prove(BROADCAST));
        envelopes[0].recipients = s(&["p1"]);
        let proof = DeliveryProof::Present { leaf_count, index, envelopes, siblings };
        assert_eq!(verify(&b.root(), BROADCAST, &proof), Err(ProofError::NotAddressed { position: 1 }));
    }

    #[test]
    fn a_path_with_a_sibling_too_many_or_too_few_is_refused() {
        let b = batch_of(&fixture());
        let (leaf_count, index, envelopes, mut siblings) = present(b.prove("p1"));
        let extra = siblings[0];
        siblings.push(extra);
        let long = DeliveryProof::Present { leaf_count, index, envelopes: envelopes.clone(),
            siblings: siblings.clone() };
        assert_eq!(verify(&b.root(), "p1", &long), Err(ProofError::WrongPathLength));
        siblings.truncate(1);
        let short = DeliveryProof::Present { leaf_count, index, envelopes, siblings };
        assert_eq!(verify(&b.root(), "p1", &short), Err(ProofError::WrongPathLength));
    }

    #[test]
    fn an_index_outside_the_tree_is_refused() {
        let b = batch_of(&fixture());
        let (leaf_count, _, envelopes, siblings) = present(b.prove("p1"));
        let proof = DeliveryProof::Present { leaf_count, index: 4, envelopes, siblings };
        assert_eq!(verify(&b.root(), "p1", &proof),
            Err(ProofError::IndexOutOfRange { index: 4, leaf_count: 4 }));
    }

    /// Leaf 0 of four leaves and leaf 0 of three take the same two siblings to the same top hash.
    /// Only the count inside the root tells the two trees apart.
    #[test]
    fn the_root_commits_to_the_leaf_count() {
        let b = batch_of(&fixture());
        let (_, index, envelopes, siblings) = present(b.prove(BROADCAST));
        assert_eq!(index, 0);
        let proof = DeliveryProof::Present { leaf_count: 3, index, envelopes, siblings };
        assert_eq!(verify(&b.root(), BROADCAST, &proof), Err(ProofError::RootMismatch));
    }

    /// Three leaves: the third has no partner at the first level and is promoted unchanged.
    #[test]
    fn a_promoted_leaf_proves_with_one_sibling() {
        let b = batch_of(&[(s(&["a"]), b"1".to_vec()), (s(&["b"]), b"2".to_vec()),
            (s(&["c"]), b"3".to_vec())]);
        let (_, index, _, siblings) = present(b.prove("c"));
        assert_eq!((index, siblings.len()), (2, 1));
        assert_eq!(positions(&verify(&b.root(), "c", &b.prove("c")).unwrap()), vec![2]);
    }

    #[test]
    fn absence_is_proven_between_two_leaves_and_at_either_edge() {
        let b = batch_of(&fixture());
        let root = b.root();
        // Between `p1` and `p2`, and `p4` past the last leaf.
        assert_eq!(verify(&root, "p15", &b.prove("p15")), Ok(vec![]));
        assert_eq!(verify(&root, "p4", &b.prove("p4")), Ok(vec![]));
        // With no broadcast leaf, a recipient can sort before every leaf.
        let no_broadcast = batch_of(&[(s(&["p2"]), b"x".to_vec()), (s(&["p3"]), b"y".to_vec())]);
        let proof = no_broadcast.prove("p1");
        assert!(matches!(&proof, DeliveryProof::Absent { left: None, right: Some(_), .. }));
        assert_eq!(verify(&no_broadcast.root(), "p1", &proof), Ok(vec![]));
        // With no broadcast leaf, the broadcast is absent too.
        assert_eq!(verify(&no_broadcast.root(), BROADCAST, &no_broadcast.prove(BROADCAST)), Ok(vec![]));
    }

    #[test]
    fn an_empty_batch_proves_every_recipient_absent() {
        let b = batch_of(&[]);
        assert_eq!(verify(&b.root(), "p1", &b.prove("p1")), Ok(vec![]));
        assert_ne!(b.root(), batch_of(&fixture()).root());
    }

    /// The design's forged absence: a relay brackets `p1`, which has a leaf, with the two leaves
    /// on either side of it.
    #[test]
    fn an_absence_bracketed_by_distant_leaves_is_refused() {
        let b = batch_of(&fixture());
        let DeliveryProof::Absent { left, .. } = b.prove("a") else { panic!() };
        let DeliveryProof::Absent { right, .. } = b.prove("p15") else { panic!() };
        let forged = DeliveryProof::Absent { leaf_count: 4, left, right };
        assert_eq!(verify(&b.root(), "p1", &forged), Err(ProofError::NotAdjacent));
    }

    #[test]
    fn an_absence_whose_leaves_do_not_bracket_the_recipient_is_refused() {
        let b = batch_of(&fixture());
        // `p15` sits between leaves 1 (`p1`) and 2 (`p2`), which do not bracket `p1` itself.
        let forged = b.prove("p15");
        assert_eq!(verify(&b.root(), "p1", &forged), Err(ProofError::NotBracketing));
        // A left-edge proof whose right leaf does not sort after the recipient.
        let no_broadcast = batch_of(&[(s(&["p2"]), b"x".to_vec()), (s(&["p3"]), b"y".to_vec())]);
        assert_eq!(verify(&no_broadcast.root(), "p2", &no_broadcast.prove("p1")),
            Err(ProofError::NotBracketing));
        // A right-edge proof whose left leaf does not sort before the recipient.
        assert_eq!(verify(&b.root(), "p3", &b.prove("p4")), Err(ProofError::NotBracketing));
    }

    #[test]
    fn a_one_sided_absence_away_from_the_edge_is_refused() {
        let b = batch_of(&fixture());
        let DeliveryProof::Absent { left, right, .. } = b.prove("p15") else { panic!() };
        let left_only = DeliveryProof::Absent { leaf_count: 4, left, right: None };
        assert_eq!(verify(&b.root(), "p15", &left_only), Err(ProofError::NotAdjacent));
        let right_only = DeliveryProof::Absent { leaf_count: 4, left: None, right };
        assert_eq!(verify(&b.root(), "p15", &right_only), Err(ProofError::NotAdjacent));
    }

    #[test]
    fn an_absence_naming_no_leaf_in_a_non_empty_tree_is_refused() {
        let b = batch_of(&fixture());
        let forged = DeliveryProof::Absent { leaf_count: 4, left: None, right: None };
        assert_eq!(verify(&b.root(), "p15", &forged), Err(ProofError::MissingNeighbour));
    }

    #[test]
    fn a_neighbour_with_altered_contents_fails_the_root() {
        let b = batch_of(&fixture());
        let DeliveryProof::Absent { leaf_count, left, right } = b.prove("p15") else { panic!() };
        let mut right = right.unwrap();
        right.contents = Hash([9u8; 32]);
        let forged = DeliveryProof::Absent { leaf_count, left, right: Some(right) };
        assert_eq!(verify(&b.root(), "p15", &forged), Err(ProofError::RootMismatch));
    }

    #[test]
    fn an_empty_batch_root_does_not_prove_a_non_empty_one_absent() {
        let b = batch_of(&fixture());
        let forged = DeliveryProof::Absent { leaf_count: 0, left: None, right: None };
        assert_eq!(verify(&b.root(), "p15", &forged), Err(ProofError::RootMismatch));
    }
}
```

- [ ] **Run it, watch it pass.**

```sh
cargo test -p altcanton-validation --lib -- batch:: hash::
```

  Expect `test result: ok. 45 passed; 0 failed` with `54 filtered out`: 24 batch tests and 21 hash
  tests.

- [ ] **Fail each test by sabotage** — measured. `git add` the three validation files first. For
  each row, make the edit, run the command above, read exactly the red tests the row names, and
  `git restore` the file.

| Sabotage in `batch.rs` | Red |
|---|---|
| `root_hash` drops `put_u32(&mut out, leaf_count);` | `the_root_commits_to_the_leaf_count` |
| `leaf_hash` drops `put_str(&mut out, recipient);` | `another_recipients_leaf_fails_the_root` |
| `contents_hash` drops `put_u32(&mut out, e.position);` | `a_changed_position_fails_the_root` |
| `contents_hash` drops `put_bytes(&mut out, &e.payload);` | `a_changed_payload_fails_the_root` |
| `contents_hash` drops the `for r in &e.recipients` line | `a_changed_recipient_list_fails_the_root` |
| `fold`'s odd-index arm hashes `node_hash(&h, sibling)` instead | `a_promoted_leaf_proves_with_one_sibling`, `absence_is_proven_between_two_leaves_and_at_either_edge`, `each_recipient_receives_exactly_its_envelopes_in_batch_order` |
| `verify` drops the `PositionsOutOfOrder` check | `envelopes_out_of_batch_order_are_refused` |
| `verify` drops the `NotAddressed` check | `an_addressed_envelope_in_the_broadcast_leaf_is_refused`, `an_envelope_not_addressed_to_the_recipient_is_refused` |
| The two-leaf arm drops its `NotAdjacent` check | `an_absence_bracketed_by_distant_leaves_is_refused` |
| The two-leaf arm drops its `NotBracketing` check | `an_absence_whose_leaves_do_not_bracket_the_recipient_is_refused` |
| The right-only arm drops `if r.index != 0` | `a_one_sided_absence_away_from_the_edge_is_refused` |
| The left-only arm checks only `n == 0` | `a_one_sided_absence_away_from_the_edge_is_refused` |
| The right-only arm drops its `NotBracketing` check | `an_absence_whose_leaves_do_not_bracket_the_recipient_is_refused` |
| The left-only arm drops its `NotBracketing` check | `an_absence_whose_leaves_do_not_bracket_the_recipient_is_refused` |
| The empty arm drops `if n != 0` | `an_absence_naming_no_leaf_in_a_non_empty_tree_is_refused` |
| The empty arm drops its `RootMismatch` check | `an_empty_batch_root_does_not_prove_a_non_empty_one_absent` |
| The neighbour loop drops its `RootMismatch` check | `a_neighbour_with_altered_contents_fails_the_root` |
| `fold` drops the `IndexOutOfRange` check | `an_index_outside_the_tree_is_refused` |
| `fold` drops the trailing `WrongPathLength` check | `a_path_with_a_sibling_too_many_or_too_few_is_refused` |
| `Batch::new` drops the `EmptyRecipient` check | `an_envelope_naming_the_broadcast_key_is_refused` |
| `Batch::new` pushes a duplicate recipient's envelope twice | `a_recipient_named_twice_in_one_envelope_receives_it_once` |
| The odd node is `node_hash(one, one)` instead of `*one` | `a_promoted_leaf_proves_with_one_sibling` |
| In `hash.rs`, `BATCH_DS` becomes `b"altcanton-batch-"` | `no_domain_separator_is_a_prefix_of_another` |

  **The recipient-list row caught a fixture defect in the spike.** Its test first replaced a
  two-name list with one name, so the count before the names caught the change and the names were
  never tested. The replacement now keeps the length.

- [ ] **Write the participant's two guard tests.** Append to
  `crates/altcanton-participant/tests/config.rs`:

```rust
/// The batch commitment keys its broadcast leaf by the empty string, so a node named `""` would
/// receive every broadcast as its own envelopes.
#[test]
fn an_empty_node_id_is_refused() {
    let err = parse_err(&["--id", "", "--synchronizer", "http://127.0.0.1:1"]);
    assert!(err.contains("--id") && err.contains("empty"), "{err}");
}

#[test]
fn an_empty_mediator_identifier_is_refused() {
    let err = parse_err(&["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--mediator", ""]);
    assert!(err.contains("--mediator") && err.contains("empty"), "{err}");
}
```

- [ ] **Write the synchronizer's guard test.** Append to `crates/altcanton-sync/tests/config.rs`:

```rust
/// The batch commitment keys its broadcast leaf by the empty string.
#[test]
fn an_empty_mediator_identifier_is_refused() {
    let err = SyncConfig::parse(["--listen", "127.0.0.1:9000", "--party-map", "alice=p1",
        "--mediator", ""].map(String::from)).unwrap_err();
    assert!(err.contains("--mediator") && err.contains("empty"), "{err}");
}
```

- [ ] **Run them, watch all three fail.**

```sh
cargo test -p altcanton-participant --test config
cargo test -p altcanton-sync --test config
```

  Expect `an_empty_node_id_is_refused` and `an_empty_mediator_identifier_is_refused` to fail in the
  participant, and `an_empty_mediator_identifier_is_refused` in the synchronizer. Each panics at
  `unwrap_err()` on an `Ok`, because nothing refuses an empty name yet.

- [ ] **Write the participant's guards.** In `crates/altcanton-participant/src/config.rs`, before
  the comment `// §19 point 14. The mediator's identifier must appear in no map value:`, insert:

```rust
        // The Solana ordering design's batch commitment keys its broadcast leaf by the empty
        // string, so no node may take that name. `Topology::parse` refuses an empty participant,
        // and nothing refused an empty `--id` or `--mediator` until this check.
        if mediator.is_empty() {
            return Err("--mediator must not be empty: a batch reserves the empty name for its broadcasts".into());
        }
```

  Then, after `        let id = id.ok_or("--id is required")?;`, insert:

```rust
        if id.is_empty() {
            return Err("--id must not be empty: a batch reserves the empty name for its broadcasts".into());
        }
```

- [ ] **Write the synchronizer's guard.** In `crates/altcanton-sync/src/config.rs`, before
  `        if mediator == SYNCHRONIZER {`, insert:

```rust
        // A batch keys its broadcast leaf by the empty string, so the mediator may not take it.
        if mediator.is_empty() {
            return Err("--mediator must not be empty: a batch reserves the empty name for its broadcasts".into());
        }
```

- [ ] **Run them, watch them pass.** The same two commands. Expect `22 passed` for the
  participant's `config` target and `10 passed` for the synchronizer's.

- [ ] **Cover each guard by sabotage** — measured. Changing each `if ….is_empty() {` to
  `if ….is_empty() && false {` reddens exactly its own test: `an_empty_node_id_is_refused`, and
  `an_empty_mediator_identifier_is_refused` once in each crate.

- [ ] **Update `CLAUDE.md`.** At line 174, replace

```markdown
  so the seven constants in `hash.rs` are the whole guarantee.
```

  with

```markdown
  so the eleven constants in `hash.rs` are the whole guarantee.
```

  In the crate table's `altcanton-validation` row, replace

```markdown
and `reason` (§7.2's closed reason-code set).
```

  with

```markdown
`reason` (§7.2's closed reason-code set), and `batch` (the Solana ordering design's per-recipient Merkle commitment and its delivery proofs).
```

- [ ] **Update `CHANGELOG.md`.** Under `### Added`, after the `altcanton-chain` line, add:

```markdown
- The batch commitment (`altcanton-validation`): `batch::Batch` builds one Merkle leaf per recipient of a batch, with the broadcast envelopes under the reserved key `""`, and `batch::verify` checks a recipient's envelopes, or its absence, against the root. A leaf commits to its recipient and to a hash of its envelopes, so an absence proof reveals no other recipient's payload. Four new domain separators join `hash.rs`.
```

  Under `### Changed`, as its first line, add:

```markdown
- A participant refuses an empty `--id` or `--mediator`, and the synchronizer an empty `--mediator` (`altcanton-participant`, `altcanton-sync`). The batch commitment reserves the empty name for its broadcast leaf.
```

- [ ] **Check the tree.** `cargo check --workspace --all-targets` exits 0 with no warning.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/crates/altcanton-validation/src/batch.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-validation/src/hash.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-validation/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-participant/src/config.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-participant/tests/config.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-sync/src/config.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-sync/tests/config.rs /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/CHANGELOG.md
git -C /Users/gyorgybalazsi/alt-canton commit -m "Add the per-recipient batch commitment and refuse empty node names"
```

---

### Task 2: the Anchor workspace, the counter, and `just build-program`

**Files:**
- Create: `solana-programs/ordering/Anchor.toml`
- Create: `solana-programs/ordering/Cargo.toml`
- Create: `solana-programs/ordering/Cargo.lock` (cargo writes it)
- Create: `solana-programs/ordering/programs/altcanton-ordering/Cargo.toml`
- Create: `solana-programs/ordering/programs/altcanton-ordering/src/lib.rs`
- Create: `crates/altcanton-chain/tests/program.rs`
- Create: `crates/altcanton-chain/tests/fixtures/altcanton_ordering.so` (the recipe writes it)
- Modify: `crates/altcanton-chain/Cargo.toml`, `[dev-dependencies]`
- Modify: `crates/altcanton-chain/src/lib.rs:8`
- Modify: `Cargo.lock` (cargo writes it)
- Modify: `justfile`: `lint` at `:108-118`, and a new `build-program` recipe after `build-contracts`
- Modify: `CLAUDE.md`: the Status paragraph at `:20`, Commands at `:30-34`, the `altcanton-chain`
  crate row, and new bullets under "Working in this repo"
- Modify: `CHANGELOG.md`, under `### Added`

**Interfaces:**
- Consumes: nothing from Task 1.
- Produces:
  - `pub const altcanton_chain::ORDERING_PROGRAM_ID: &str = "3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3"`.
  - The program's instructions `initialize(relay: Pubkey)` with accounts `[payer (signer, mut),
    counter (mut), system_program]`, and `order(batch_root: [u8; 32]) -> u64` with accounts
    `[submitter (signer), counter (mut), instructions]`. Discriminators are
    `sha256("global:initialize")[..8]` and `sha256("global:order")[..8]`.
  - `#[account] Counter { relay: Pubkey, next: u64, bump: u8 }` at the PDA
    `[b"counter", relay]`. After its 8-byte discriminator, `next` sits at bytes 40 to 48.
  - `OrderingError`, whole: `CalledThroughCpi` 6000, `InstructionFollowsOrder` 6001,
    `MissingReceipt` 6002, `MalformedReceipt` 6003, `WrongSignatureCount` 6004, `ReceiptNotInline`
    6005, `WrongReceiptLength` 6006, `WrongRelay` 6007, `WrongRoot` 6008, `WrongSubmitter` 6009,
    `CounterExhausted` 6010, `InitializerIsNotTheRelay` 6011.
  - In `tests/program.rs`: `ordering_id()`, `discriminator(name)`, `counter_address(relay)`,
    `initialize_ix(payer, relay)`, `order_ix(submitter, counter, root)`,
    `order_ix_with_sysvar(submitter, counter, root, sysvar)`, `receipt_ix(signer, message)`,
    `receipt_message(root, submitter)`, `struct Chain { svm, relay, submitter, counter }` with
    `Chain::new()`, `send(payer, ixs, others)`, `order(root)` and `next()`, and
    `custom(result) -> (u8, u32)`.
  - `just build-program`.

- [ ] **Write the Anchor workspace** — measured.

  `solana-programs/ordering/Anchor.toml`:

```toml
[toolchain]
anchor_version = "1.2.0"
# Without this pin avm installs the Solana CLI it maps Anchor 1.2.0 to, which is 3.1.10.
solana_version = "4.2.2"

[features]
resolution = true
skip-lint = false

# `anchor build` rewrites a program's `declare_id!` to a fresh keypair's address when this table
# does not name the program, so it stays. `tests/program.rs` checks this copy against the others.
[programs.localnet]
altcanton_ordering = "3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3"

[provider]
cluster = "localnet"
wallet = "~/.config/solana/id.json"
```

  `solana-programs/ordering/Cargo.toml`:

```toml
# A Cargo workspace of its own, deliberately outside the root one. Anchor's release profile below
# can live only in a workspace root, and in the root it changes every guest's release build:
# adding it there moved `counter_guest.wasm`'s bytes (measured 2026-09-15). No crate here shares
# a symbol with the root workspace, so rust-analyzer loses no reference by the split.
[workspace]
members = ["programs/altcanton-ordering"]
resolver = "2"

[profile.release]
overflow-checks = true
lto = "fat"
codegen-units = 1

[profile.release.build-override]
opt-level = 3
incremental = false
codegen-units = 1
```

  `solana-programs/ordering/programs/altcanton-ordering/Cargo.toml`:

```toml
[package]
name = "altcanton-ordering"
version = "0.1.0"
edition = "2021"
license = "Apache-2.0"

[lib]
crate-type = ["cdylib", "lib"]
name = "altcanton_ordering"

[features]
default = []
cpi = ["no-entrypoint"]
no-entrypoint = []
no-log-ix-name = []
idl-build = ["anchor-lang/idl-build"]
anchor-debug = []
custom-heap = []
custom-panic = []

[dependencies]
anchor-lang = "=1.2.0"
solana-instructions-sysvar = "3"
solana-sdk-ids = "3"
solana-instruction = { version = "3", features = ["syscalls"] }

[package.metadata.solana]
tools-version = "v1.57"

[lints.rust]
unexpected_cfgs = { level = "warn", check-cfg = ['cfg(target_os, values("solana"))'] }
```

- [ ] **Write the bare program** — measured. It holds `initialize` without its payer check, and an
  `order` that enforces no rule. The error enum is whole (decision 13).

  `solana-programs/ordering/programs/altcanton-ordering/src/lib.rs`, first version:

```rust
//! The ordering program: one counter per relay key, advanced by `order`.
//!
//! `order` assigns the counter's current value to a batch root and returns it through
//! return data. Its four rules are the Solana ordering design's, in the order it lists them.

use anchor_lang::prelude::*;

declare_id!("3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3");

#[program]
pub mod altcanton_ordering {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, relay: Pubkey) -> Result<()> {
        let counter = &mut ctx.accounts.counter;
        counter.relay = relay;
        counter.next = 0;
        counter.bump = ctx.bumps.counter;
        Ok(())
    }

    pub fn order(ctx: Context<Order>, _batch_root: [u8; 32]) -> Result<u64> {
        let counter = &mut ctx.accounts.counter;
        let sequence = counter.next;
        counter.next = sequence + 1;
        Ok(sequence)
    }
}

#[account]
#[derive(InitSpace)]
pub struct Counter {
    pub relay: Pubkey,
    pub next: u64,
    pub bump: u8,
}

#[derive(Accounts)]
#[instruction(relay: Pubkey)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(init, payer = payer, space = 8 + Counter::INIT_SPACE,
        seeds = [b"counter", relay.as_ref()], bump)]
    pub counter: Account<'info, Counter>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Order<'info> {
    pub submitter: Signer<'info>,
    #[account(mut, seeds = [b"counter", counter.relay.as_ref()], bump = counter.bump)]
    pub counter: Account<'info, Counter>,
    /// CHECK: nothing reads this account yet. The receipt check reads it through the sysvar crate.
    pub instructions: UncheckedAccount<'info>,
}

/// **Declared whole, in the order the tests pin.** Anchor numbers a program's errors from 6000 in
/// declaration order, so a variant added later in the middle would renumber every one after it.
#[error_code]
pub enum OrderingError {
    #[msg("order must be called at the transaction level, not through CPI")]
    CalledThroughCpi,
    #[msg("an instruction follows order, which could overwrite its return data")]
    InstructionFollowsOrder,
    #[msg("no ed25519 receipt precedes order")]
    MissingReceipt,
    #[msg("the receipt instruction is too short to hold its offsets")]
    MalformedReceipt,
    #[msg("the receipt must carry exactly one signature")]
    WrongSignatureCount,
    #[msg("the receipt's offsets must all point into its own instruction")]
    ReceiptNotInline,
    #[msg("the receipt's message must be exactly root and submitter")]
    WrongReceiptLength,
    #[msg("the receipt is not signed by this counter's relay")]
    WrongRelay,
    #[msg("the receipt covers another batch root")]
    WrongRoot,
    #[msg("the receipt names another submitter")]
    WrongSubmitter,
    #[msg("the counter has assigned every u64")]
    CounterExhausted,
    #[msg("only the relay may create its counter")]
    InitializerIsNotTheRelay,
}
```

- [ ] **Add the recipe.** In `justfile`, after the `build-contracts` recipe's last line, add:

```just

# Build the ordering program with Anchor, and copy its `.so` into the chain crate's fixtures.
#
# A recipe of its own, because only this one needs avm's anchor-cli 1.2.0, Agave 4.2.2 and
# platform-tools v1.57. The `.so` is committed: the build reproduces byte for byte at any path
# (measured 2026-09-15), so no test and no demo runs this recipe.
#
# `--ignore-keys` silences a warning about the deploy keypair `anchor build` writes to
# `target/deploy`. Nothing deploys this program: a test loads the `.so` at its address directly.
build-program:
    cd solana-programs/ordering && anchor build --ignore-keys
    mkdir -p crates/altcanton-chain/tests/fixtures
    cp solana-programs/ordering/target/deploy/altcanton_ordering.so crates/altcanton-chain/tests/fixtures/altcanton_ordering.so
```

- [ ] **Add the lint line.** In the `lint` recipe, append a third command line:

```just
    cargo clippy --manifest-path solana-programs/ordering/Cargo.toml --workspace --all-targets -- -D warnings
```

  Then, after the comment line ending `which the guests depend on and which the workspace line
  already lints.`, add:

```just
# The third line lints the Anchor programs. They are a workspace of their own, so the first line
# never reaches them.
```

- [ ] **Build it.**

```sh
just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-program
```

  Expect exit 0, no `warning:` line, and no `Updating program ids` line. That last line is what
  `anchor build` prints when it rewrites a `declare_id!`.

- [ ] **Add the address constant.** In `crates/altcanton-chain/src/lib.rs`, after
  `use tonic::transport::Channel;` and its blank line, insert:

```rust
/// The ordering program's address, in base58. **It has exactly three copies**: this constant, the
/// program's `declare_id!`, and its `Anchor.toml` entry. `tests/program.rs` checks that they
/// agree. `anchor build` rewrites a `declare_id!` that disagrees with `Anchor.toml`, so the
/// `Anchor.toml` copy cannot be dropped.
pub const ORDERING_PROGRAM_ID: &str = "3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3";

```

- [ ] **Add the test dependencies.** At the end of `[dev-dependencies]` in
  `crates/altcanton-chain/Cargo.toml`, append:

```toml
# The program tests. `litesvm` registers no ed25519 precompile without `precompiles`, and every
# receipt then fails before the program runs. The rest are the majors `litesvm` 0.16.0 itself uses.
litesvm = { version = "=0.16.0", features = ["precompiles"] }
sha2 = { workspace = true }
solana-address = { version = "2.6.1", features = ["curve25519"] }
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

  **`solana-address` needs `curve25519`** for `find_program_address` off-chain. **Measured
  lockfile effect:** `thiserror` and `thiserror-impl` move from 2.0.18 to 2.0.20, no other existing
  package moves, and 269 packages join. The guests' build graph is unchanged.

- [ ] **Write the harness and Task 2's five tests** — measured.

  `crates/altcanton-chain/tests/program.rs`:

```rust
//! The ordering program, run on LiteSVM against its committed `.so`.
//!
//! **Every instruction here is built by hand, from bytes.** `anchor-lang` 1.2.0 and `litesvm`
//! 0.16.0 carry different majors of the address type, so no typed encoder spans both, and the
//! production client builds the same bytes the same way.
//!
//! Each rejection asserts its own error code. A test that only asks whether a transaction failed
//! passes for any reason at all, including a mistake in the test.

use litesvm::LiteSVM;
use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_instruction::error::InstructionError;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signer::Signer;
use solana_transaction::Transaction;
use solana_transaction_error::TransactionError;

const ORDERING_SO: &[u8] = include_bytes!("fixtures/altcanton_ordering.so");

/// Anchor numbers the program's errors from 6000 in `OrderingError`'s declaration order.
const INITIALIZER_IS_NOT_THE_RELAY: u32 = 6011;
/// Anchor's own `AccountNotSigner`.
const ACCOUNT_NOT_SIGNER: u32 = 3010;

fn ordering_id() -> Address { altcanton_chain::ORDERING_PROGRAM_ID.parse().unwrap() }

/// Anchor's instruction discriminator: the first eight bytes of `sha256("global:<name>")`.
fn discriminator(name: &str) -> [u8; 8] {
    Sha256::digest(format!("global:{name}")).as_slice()[..8].try_into().unwrap()
}

fn counter_address(relay: &Address) -> Address {
    Address::find_program_address(&[b"counter", relay.as_ref()], &ordering_id()).0
}

fn initialize_ix(payer: &Address, relay: &Address) -> Instruction {
    let mut data = discriminator("initialize").to_vec();
    data.extend_from_slice(relay.as_ref());
    Instruction {
        program_id: ordering_id(),
        accounts: vec![
            AccountMeta::new(*payer, true),
            AccountMeta::new(counter_address(relay), false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
        data,
    }
}

fn order_ix(submitter: &Address, counter: &Address, root: [u8; 32]) -> Instruction {
    order_ix_with_sysvar(submitter, counter, root, solana_sdk_ids::sysvar::instructions::ID)
}

fn order_ix_with_sysvar(submitter: &Address, counter: &Address, root: [u8; 32], sysvar: Address)
    -> Instruction
{
    let mut data = discriminator("order").to_vec();
    data.extend_from_slice(&root);
    Instruction {
        program_id: ordering_id(),
        accounts: vec![
            AccountMeta::new_readonly(*submitter, true),
            AccountMeta::new(*counter, false),
            AccountMeta::new_readonly(sysvar, false),
        ],
        data,
    }
}

/// The receipt a relay issues: its ed25519 signature over `root ‖ submitter`, in an instruction
/// whose three index fields are `u16::MAX`.
fn receipt_ix(signer: &Keypair, message: &[u8]) -> Instruction {
    let signature: [u8; 64] = signer.sign_message(message).into();
    solana_ed25519_program::new_ed25519_instruction_with_signature(
        message, &signature, &signer.pubkey().to_bytes())
}

fn receipt_message(root: [u8; 32], submitter: &Address) -> Vec<u8> {
    let mut m = root.to_vec();
    m.extend_from_slice(submitter.as_ref());
    m
}

struct Chain {
    svm: LiteSVM,
    relay: Keypair,
    submitter: Keypair,
    counter: Address,
}

impl Chain {
    /// The ordering program loaded, two funded keys, and the relay's counter initialized.
    fn new() -> Chain {
        let mut svm = LiteSVM::new();
        svm.add_program(ordering_id(), ORDERING_SO).unwrap();
        let relay = Keypair::new();
        let submitter = Keypair::new();
        svm.airdrop(&relay.pubkey(), 10_000_000_000).unwrap();
        svm.airdrop(&submitter.pubkey(), 10_000_000_000).unwrap();
        let counter = counter_address(&relay.pubkey());
        let mut chain = Chain { svm, relay, submitter, counter };
        let init = initialize_ix(&chain.relay.pubkey(), &chain.relay.pubkey());
        let relay = chain.relay.insecure_clone();
        chain.send(&relay, &[init], &[]).unwrap();
        chain
    }

    fn send(&mut self, payer: &Keypair, ixs: &[Instruction], others: &[&Keypair])
        -> Result<litesvm::types::TransactionMetadata, TransactionError>
    {
        let mut signers = vec![payer];
        signers.extend_from_slice(others);
        let message = Message::new(ixs, Some(&payer.pubkey()));
        let tx = Transaction::new(&signers, message, self.svm.latest_blockhash());
        let result = self.svm.send_transaction(tx).map_err(|failed| failed.err);
        // Two identical transactions in one blockhash would be a duplicate signature.
        self.svm.expire_blockhash();
        result
    }

    /// A receipt for `root` from this chain's relay, then `order`, signed by the submitter.
    fn order(&mut self, root: [u8; 32]) -> Result<litesvm::types::TransactionMetadata, TransactionError> {
        let submitter = self.submitter.insecure_clone();
        let ixs = [receipt_ix(&self.relay, &receipt_message(root, &submitter.pubkey())),
            order_ix(&submitter.pubkey(), &self.counter, root)];
        self.send(&submitter, &ixs, &[])
    }

    fn next(&self) -> u64 {
        let data = self.svm.get_account(&self.counter).unwrap().data;
        // 8 discriminator bytes, then the 32-byte relay, then `next`.
        u64::from_le_bytes(data[40..48].try_into().unwrap())
    }
}

fn custom(result: Result<litesvm::types::TransactionMetadata, TransactionError>) -> (u8, u32) {
    match result {
        Err(TransactionError::InstructionError(index, InstructionError::Custom(code))) => (index, code),
        other => panic!("expected a custom program error, got {other:?}"),
    }
}

#[test]
fn the_counter_starts_at_zero_and_each_order_returns_its_sequence_little_endian() {
    let mut chain = Chain::new();
    let first = chain.order([1u8; 32]).unwrap();
    assert_eq!(first.return_data.program_id.to_bytes(), ordering_id().to_bytes());
    assert_eq!(first.return_data.data, 0u64.to_le_bytes().to_vec());
    let second = chain.order([2u8; 32]).unwrap();
    assert_eq!(second.return_data.data, 1u64.to_le_bytes().to_vec());
    assert_eq!(chain.next(), 2);
}

/// The error table's row: the address already holds an account. The system program's
/// `AccountAlreadyInUse` is its custom error 0.
#[test]
fn a_second_initialize_fails() {
    let mut chain = Chain::new();
    let relay = chain.relay.insecure_clone();
    let again = initialize_ix(&relay.pubkey(), &relay.pubkey());
    assert_eq!(custom(chain.send(&relay, &[again], &[])), (0, 0));
}

#[test]
fn only_the_relay_may_create_its_counter() {
    let mut chain = Chain::new();
    let intruder = chain.submitter.insecure_clone();
    let relay = Keypair::new().pubkey();
    let init = initialize_ix(&intruder.pubkey(), &relay);
    assert_eq!(custom(chain.send(&intruder, &[init], &[])), (0, INITIALIZER_IS_NOT_THE_RELAY));
}

/// Rule 1: the submitter signs, because a reader maps the signer to a node. Here the relay pays
/// and signs, and the submitter's account travels without a signature.
#[test]
fn an_order_its_submitter_did_not_sign_is_rejected() {
    let mut chain = Chain::new();
    let root = [1u8; 32];
    let submitter = chain.submitter.pubkey();
    let relay = chain.relay.insecure_clone();
    let mut order = order_ix(&submitter, &chain.counter, root);
    order.accounts[0].is_signer = false;
    let ixs = [receipt_ix(&relay, &receipt_message(root, &submitter)), order];
    assert_eq!(custom(chain.send(&relay, &ixs, &[])), (1, ACCOUNT_NOT_SIGNER));
    assert_eq!(chain.next(), 0);
}

/// A mismatch between the program's `declare_id!` and this crate's constant would still load: the
/// test harness puts the `.so` wherever it is told. Anchor's entrypoint then refuses every call,
/// which the other tests would report, but not as this. `Anchor.toml` is the third copy, and only
/// this test reads it.
#[test]
fn the_three_copies_of_the_program_address_agree() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../solana-programs/ordering");
    let source = std::fs::read_to_string(format!("{root}/programs/altcanton-ordering/src/lib.rs")).unwrap();
    let anchor = std::fs::read_to_string(format!("{root}/Anchor.toml")).unwrap();
    let id = altcanton_chain::ORDERING_PROGRAM_ID;
    assert_eq!(source.matches(&format!("declare_id!(\"{id}\")")).count(), 1, "declare_id! differs");
    assert_eq!(anchor.matches(&format!("altcanton_ordering = \"{id}\"")).count(), 1, "Anchor.toml differs");
}
```

- [ ] **Copy the fixture and run it, watch one test fail.** The recipe already copied the `.so`.

```sh
cargo test -p altcanton-chain --test program
```

  Expect `4 passed; 1 failed`. `only_the_relay_may_create_its_counter` fails on `Ok`, because the
  intruder's `initialize` succeeds for another relay's counter — measured on this program state.
  `an_order_its_submitter_did_not_sign_is_rejected` passes from the start, because the accounts
  struct's `Signer` already enforces rule 1. Its sabotage below is what shows it can fail.

- [ ] **Write the payer check.** In the program's `Initialize` accounts, replace
  `    #[account(mut)]` above `pub payer: Signer<'info>,` with:

```rust
    #[account(mut, address = relay @ OrderingError::InitializerIsNotTheRelay)]
```

  The file is now:

```rust
//! The ordering program: one counter per relay key, advanced by `order`.
//!
//! `order` assigns the counter's current value to a batch root and returns it through
//! return data. Its four rules are the Solana ordering design's, in the order it lists them.

use anchor_lang::prelude::*;

declare_id!("3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3");

#[program]
pub mod altcanton_ordering {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, relay: Pubkey) -> Result<()> {
        let counter = &mut ctx.accounts.counter;
        counter.relay = relay;
        counter.next = 0;
        counter.bump = ctx.bumps.counter;
        Ok(())
    }

    pub fn order(ctx: Context<Order>, _batch_root: [u8; 32]) -> Result<u64> {
        let counter = &mut ctx.accounts.counter;
        let sequence = counter.next;
        counter.next = sequence + 1;
        Ok(sequence)
    }
}

#[account]
#[derive(InitSpace)]
pub struct Counter {
    pub relay: Pubkey,
    pub next: u64,
    pub bump: u8,
}

#[derive(Accounts)]
#[instruction(relay: Pubkey)]
pub struct Initialize<'info> {
    #[account(mut, address = relay @ OrderingError::InitializerIsNotTheRelay)]
    pub payer: Signer<'info>,
    #[account(init, payer = payer, space = 8 + Counter::INIT_SPACE,
        seeds = [b"counter", relay.as_ref()], bump)]
    pub counter: Account<'info, Counter>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Order<'info> {
    pub submitter: Signer<'info>,
    #[account(mut, seeds = [b"counter", counter.relay.as_ref()], bump = counter.bump)]
    pub counter: Account<'info, Counter>,
    /// CHECK: nothing reads this account yet. The receipt check reads it through the sysvar crate.
    pub instructions: UncheckedAccount<'info>,
}

/// **Declared whole, in the order the tests pin.** Anchor numbers a program's errors from 6000 in
/// declaration order, so a variant added later in the middle would renumber every one after it.
#[error_code]
pub enum OrderingError {
    #[msg("order must be called at the transaction level, not through CPI")]
    CalledThroughCpi,
    #[msg("an instruction follows order, which could overwrite its return data")]
    InstructionFollowsOrder,
    #[msg("no ed25519 receipt precedes order")]
    MissingReceipt,
    #[msg("the receipt instruction is too short to hold its offsets")]
    MalformedReceipt,
    #[msg("the receipt must carry exactly one signature")]
    WrongSignatureCount,
    #[msg("the receipt's offsets must all point into its own instruction")]
    ReceiptNotInline,
    #[msg("the receipt's message must be exactly root and submitter")]
    WrongReceiptLength,
    #[msg("the receipt is not signed by this counter's relay")]
    WrongRelay,
    #[msg("the receipt covers another batch root")]
    WrongRoot,
    #[msg("the receipt names another submitter")]
    WrongSubmitter,
    #[msg("the counter has assigned every u64")]
    CounterExhausted,
    #[msg("only the relay may create its counter")]
    InitializerIsNotTheRelay,
}
```

- [ ] **Rebuild and run it, watch it pass.** `just build-program`, then the test command. Expect
  `5 passed`.

- [ ] **Cover the paths by sabotage** — measured. Rebuild with `just build-program` after each
  edit, run the tests, then restore `lib.rs`, `Cargo.toml` and the `.so` and rebuild.

| Sabotage | Red |
|---|---|
| `order` returns `Ok(counter.next)` after the increment | `the_counter_starts_at_zero_and_each_order_returns_its_sequence_little_endian` |
| `init` becomes `init_if_needed`, with `anchor-lang`'s `init-if-needed` feature | `a_second_initialize_fails` |
| The payer's `address = relay @ …` constraint is removed | `only_the_relay_may_create_its_counter` |
| `Order`'s `submitter` becomes `UncheckedAccount<'info>`, with a `/// CHECK:` line | `an_order_its_submitter_did_not_sign_is_rejected`, measured on the final program |

  **Not measured: changing the constant.** A different `ORDERING_PROGRAM_ID` fails
  `the_three_copies_of_the_program_address_agree` by its own text comparison. It would also load
  the `.so` at an address its `declare_id!` refuses, so every other test fails in `Chain::new`.

  `a_second_initialize_fails` passed before its sabotage because the system program refuses a
  second `create_account`. Its purpose is the design's error-table row. The `init_if_needed` row is
  what shows it can fail.

- [ ] **Measure reproducibility.** Hash the fixture, delete the build output, rebuild, hash again:

```sh
shasum -a 256 /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so
rm -rf /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/target
just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-program
shasum -a 256 /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so
```

  Read the `Compiling altcanton-ordering` line first, which is the control. Then compare the two
  hashes, which must be equal. **If they differ, stop and report it.** The Constraints then say the
  `.so` is ignored rather than committed, and the later tasks change. `git status` cannot answer
  this here, because the fixture is still untracked.

- [ ] **Update `CLAUDE.md`.**
  - In the Status paragraph at line 20, after `went typed in PRs #48 and #49.`, add the sentence:

```markdown
The Solana ordering program sits under `solana-programs/ordering/`, in a Cargo workspace of its own.
```

  - In Commands, replace the `Lint` bullet's closing words

```markdown
  `-D warnings` pass over those eight.
```

  with

```markdown
  `-D warnings` pass over those eight and one over the Anchor programs.
```

  - After the `Guest fixtures` bullet, add:

```markdown
- Program fixtures: `just build-program` — builds the ordering program with Anchor and copies
  its `.so` into `crates/altcanton-chain/tests/fixtures/`. It needs avm, anchor-cli 1.2.0 and
  Agave 4.2.2; the first `anchor build` installs Agave itself.
```

  - In the crate table's `altcanton-chain` row, before `It exists apart from`, add the sentence:

```markdown
It holds the ordering program's address and the program's LiteSVM tests, which load the committed `.so`.
```
  - At the end of "Working in this repo", add:

```markdown
- **The Anchor programs are a Cargo workspace of their own, on purpose.** Anchor's release
  profile can live only in a workspace root. In the root it changes every guest's release build,
  and it moved `counter_guest.wasm`'s bytes when measured on 2026-09-15. No crate there shares a
  symbol with the root workspace, and its `Cargo.lock` is committed beside it.
- **The `.so` fixtures reproduce byte for byte, at any path.** Two paths, and `cargo-build-sbf`
  4.1.0 and 4.3.0, gave one hash, measured 2026-09-15. **An unchanged hash has two causes here
  too**: read the `Compiling altcanton-ordering` line before the hash.
- **`anchor build` rewrites `declare_id!`** when `Anchor.toml` does not name the program and
  `target/deploy` holds no keypair, and `--ignore-keys` does not stop it. That is why
  `Anchor.toml` keeps the address, and why `the_three_copies_of_the_program_address_agree` exists.
- **avm installs a Solana CLI per project**, from `Anchor.toml`'s `[toolchain] solana_version`.
  Without that pin, Anchor 1.2.0 gets Solana 3.1.10. The installer appends a PATH line to
  `~/.profile` and `~/.zprofile`.
- **The program's errors are numbered by declaration order**, from 6000, and the tests pin the
  numbers. A new variant goes at the end of `OrderingError`.
- **The program's LiteSVM tests run in the workspace group.** They need no validator and no Docker.
```

- [ ] **Update `CHANGELOG.md`.** Under `### Added`, after Task 1's batch line, add:

```markdown
- The ordering program (`solana-programs/ordering`, `altcanton-chain`): an Anchor program holding one counter per relay key, whose `order` instruction assigns the counter's value to a batch root and returns it. `just build-program` builds it, and `altcanton-chain`'s tests run the committed `.so` on LiteSVM.
```

- [ ] **Check the tree.** `cargo check --workspace --all-targets` exits 0 with no warning.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/Anchor.toml /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/Cargo.toml /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/Cargo.lock /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering/Cargo.toml /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/program.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/Cargo.toml /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/src/lib.rs /Users/gyorgybalazsi/alt-canton/Cargo.lock /Users/gyorgybalazsi/alt-canton/justfile /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/CHANGELOG.md
git -C /Users/gyorgybalazsi/alt-canton commit -m "Add the ordering program's counter, its LiteSVM harness and build recipe" -m "Program address: 3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3"
```

  The second `-m` records the address, as the design asks. Append the session's attribution lines
  as a last `-m` on every commit.

---

### Task 3: the receipt

**Files:**
- Create: `solana-programs/ordering/programs/altcanton-ordering-probe/Cargo.toml`
- Create: `solana-programs/ordering/programs/altcanton-ordering-probe/src/lib.rs`
- Create: `crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so` (the recipe writes it)
- Modify: `solana-programs/ordering/programs/altcanton-ordering/src/lib.rs`
- Modify: `solana-programs/ordering/Anchor.toml`, `solana-programs/ordering/Cargo.toml` and
  `solana-programs/ordering/Cargo.lock`
- Modify: `crates/altcanton-chain/tests/program.rs`: `Chain::new`, and an appended block
- Modify: `crates/altcanton-chain/tests/fixtures/altcanton_ordering.so`
- Modify: `justfile`, the `build-program` recipe
- Modify: `CLAUDE.md`: the Status sentence and the Commands bullet Task 2 added

**Interfaces:**
- Consumes: Task 2's program, harness and recipe.
- Produces:
  - The probe program at `6iwJtxKGZ1HwyW5uqXQZRjKrEkg8fCfA8bqoSMGpfEbV`, with `order_unpinned(relay: Pubkey, batch_root: [u8; 32])`
    and accounts `[submitter (signer), instructions]`. Its one error, `ProbeError::Rejected`, is 6000.
  - `probe_id()` and `PROBE_SO` in `tests/program.rs`.
  - `order` enforces the design's rules 1 and 2, with every pin.

- [ ] **Add the probe** — measured. It is test-only (decision 9).

  `solana-programs/ordering/programs/altcanton-ordering-probe/Cargo.toml`:

```toml
[package]
name = "altcanton-ordering-probe"
version = "0.1.0"
edition = "2021"
license = "Apache-2.0"

[lib]
crate-type = ["cdylib", "lib"]
name = "altcanton_ordering_probe"

[features]
default = []
cpi = ["no-entrypoint"]
no-entrypoint = []
no-log-ix-name = []
idl-build = ["anchor-lang/idl-build"]
anchor-debug = []
custom-heap = []
custom-panic = []

[dependencies]
anchor-lang = "=1.2.0"
solana-instructions-sysvar = "3"
solana-sdk-ids = "3"

[package.metadata.solana]
tools-version = "v1.57"

[lints.rust]
unexpected_cfgs = { level = "warn", check-cfg = ['cfg(target_os, values("solana"))'] }
```

  `solana-programs/ordering/programs/altcanton-ordering-probe/src/lib.rs`, first version:

```rust
//! A test-only program that attacks `altcanton_ordering`, the way `adversarial-guests/` attacks
//! the host. It is never deployed outside a test.
//!
//! - `order_unpinned` is `order`'s receipt check without the offset pins. The forgery test sends
//!   one transaction to it and to `order`. This one must accept, which proves the transaction
//!   really is a forgery that the pins, and nothing else, reject.

use anchor_lang::prelude::*;
use solana_instructions_sysvar::{load_current_index_checked, load_instruction_at_checked};

declare_id!("6iwJtxKGZ1HwyW5uqXQZRjKrEkg8fCfA8bqoSMGpfEbV");

#[program]
pub mod altcanton_ordering_probe {
    use super::*;

    /// Reads the receipt's key and message at its offsets, and never asks which instruction those
    /// offsets resolve against.
    pub fn order_unpinned(ctx: Context<OrderUnpinned>, relay: Pubkey, batch_root: [u8; 32]) -> Result<()> {
        let sysvar = ctx.accounts.instructions.to_account_info();
        let current = load_current_index_checked(&sysvar)? as usize;
        let receipt = (0..current)
            .map(|i| load_instruction_at_checked(i, &sysvar))
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .find(|ix| ix.program_id == solana_sdk_ids::ed25519_program::ID)
            .ok_or(ProbeError::Rejected)?;
        let d = &receipt.data;
        let at = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]) as usize;
        let (key_at, msg_at, msg_len) = (at(6), at(10), at(12));
        require!(d[0] == 1 && msg_len == 64, ProbeError::Rejected);
        require!(&d[key_at..key_at + 32] == relay.as_ref(), ProbeError::Rejected);
        require!(&d[msg_at..msg_at + 32] == batch_root.as_slice(), ProbeError::Rejected);
        require!(&d[msg_at + 32..msg_at + 64] == ctx.accounts.submitter.key().as_ref(), ProbeError::Rejected);
        Ok(())
    }
}

#[derive(Accounts)]
pub struct OrderUnpinned<'info> {
    pub submitter: Signer<'info>,
    /// CHECK: the address pin is the whole check.
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions: UncheckedAccount<'info>,
}

#[error_code]
pub enum ProbeError {
    #[msg("the unpinned check rejected the receipt")]
    Rejected,
}
```

  Replace `solana-programs/ordering/Anchor.toml` with:

```toml
[toolchain]
anchor_version = "1.2.0"
# Without this pin avm installs the Solana CLI it maps Anchor 1.2.0 to, which is 3.1.10.
solana_version = "4.2.2"

[features]
resolution = true
skip-lint = false

# `anchor build` rewrites a program's `declare_id!` to a fresh keypair's address when this table
# does not name the program, so it stays. `tests/program.rs` checks this copy against the others.
[programs.localnet]
altcanton_ordering = "3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3"
altcanton_ordering_probe = "6iwJtxKGZ1HwyW5uqXQZRjKrEkg8fCfA8bqoSMGpfEbV"

[provider]
cluster = "localnet"
wallet = "~/.config/solana/id.json"
```

  In `solana-programs/ordering/Cargo.toml`, replace `members = ["programs/altcanton-ordering"]`
  with `members = ["programs/altcanton-ordering", "programs/altcanton-ordering-probe"]`.

  In the `build-program` recipe, append the line:

```just
    cp solana-programs/ordering/target/deploy/altcanton_ordering_probe.so crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so
```

  and replace its first comment line with:

```just
# Build the ordering program and its test probe with Anchor, and copy both `.so` files into the chain crate's fixtures.
```

- [ ] **Load the probe in the harness.** In `Chain::new`, replace
  `    /// The ordering program loaded, two funded keys, and the relay's counter initialized.` with
  `    /// Both programs loaded, two funded keys, and the relay's counter initialized.`, and after
  `        svm.add_program(ordering_id(), ORDERING_SO).unwrap();` insert
  `        svm.add_program(probe_id(), PROBE_SO).unwrap();`.

- [ ] **Write the receipt tests.** Append to `crates/altcanton-chain/tests/program.rs`:

```rust

// Task 3: the receipt.

const PROBE_SO: &[u8] = include_bytes!("fixtures/altcanton_ordering_probe.so");
const PROBE_ID: &str = "6iwJtxKGZ1HwyW5uqXQZRjKrEkg8fCfA8bqoSMGpfEbV";
const MISSING_RECEIPT: u32 = 6002;
const MALFORMED_RECEIPT: u32 = 6003;
const WRONG_SIGNATURE_COUNT: u32 = 6004;
const RECEIPT_NOT_INLINE: u32 = 6005;
const WRONG_RECEIPT_LENGTH: u32 = 6006;
const WRONG_RELAY: u32 = 6007;
const WRONG_ROOT: u32 = 6008;
const WRONG_SUBMITTER: u32 = 6009;
/// The probe's single error.
const PROBE_REJECTED: u32 = 6000;

fn probe_id() -> Address { PROBE_ID.parse().unwrap() }

/// The design permits an instruction before `order` besides the receipt, and names a
/// compute-budget instruction as the one a client adds. It sits between the receipt and `order`
/// here, so a check that reads only the instruction just before `order` fails this test.
#[test]
fn an_instruction_between_the_receipt_and_the_order_is_permitted() {
    let mut chain = Chain::new();
    let root = [3u8; 32];
    let submitter = chain.submitter.insecure_clone();
    let mut limit = vec![2u8];
    limit.extend_from_slice(&200_000u32.to_le_bytes());
    let budget = Instruction { program_id: solana_sdk_ids::compute_budget::ID, accounts: vec![], data: limit };
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey())), budget,
        order_ix(&submitter.pubkey(), &chain.counter, root)];
    let meta = chain.send(&submitter, &ixs, &[]).unwrap();
    assert_eq!(meta.return_data.data, 0u64.to_le_bytes().to_vec());
}

#[test]
fn an_order_with_no_receipt_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let ixs = [order_ix(&submitter.pubkey(), &chain.counter, [1u8; 32])];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (0, MISSING_RECEIPT));
    assert_eq!(chain.next(), 0);
}

#[test]
fn a_receipt_over_another_root_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let ixs = [receipt_ix(&chain.relay, &receipt_message([9u8; 32], &submitter.pubkey())),
        order_ix(&submitter.pubkey(), &chain.counter, [1u8; 32])];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, WRONG_ROOT));
}

#[test]
fn a_receipt_signed_by_another_key_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let stranger = Keypair::new();
    let ixs = [receipt_ix(&stranger, &receipt_message(root, &submitter.pubkey())),
        order_ix(&submitter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, WRONG_RELAY));
}

/// A receipt is 64 public bytes once it lands, so anyone can lift it. It names its submitter,
/// which is what stops a second key re-ordering the same root.
#[test]
fn a_receipt_lifted_by_another_submitter_is_rejected() {
    let mut chain = Chain::new();
    let root = [1u8; 32];
    let lifter = Keypair::new();
    chain.svm.airdrop(&lifter.pubkey(), 1_000_000_000).unwrap();
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &chain.submitter.pubkey())),
        order_ix(&lifter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&lifter, &ixs, &[])), (1, WRONG_SUBMITTER));
}

#[test]
fn a_receipt_over_a_longer_message_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let mut message = receipt_message(root, &submitter.pubkey());
    message.push(0);
    let ixs = [receipt_ix(&chain.relay, &message), order_ix(&submitter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, WRONG_RECEIPT_LENGTH));
}

/// One ed25519 instruction carrying two inline signatures, the relay's first. The precompile
/// verifies both, so only the count pin rejects it.
#[test]
fn a_receipt_with_two_signatures_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let message = receipt_message(root, &submitter.pubkey());
    let other = Keypair::new();
    let one = receipt_ix(&chain.relay, &message).data;
    let two = receipt_ix(&other, &message).data;
    // Each single-signature receipt is 2 header bytes, a 14-byte offsets record, then key,
    // signature and message. Two records push every payload offset 14 bytes further.
    let payload = |d: &[u8]| d[16..].to_vec();
    let record = |d: &[u8], shift: u16| {
        let mut r = d[2..16].to_vec();
        for field in [0usize, 4, 8] {
            let v = u16::from_le_bytes([r[field], r[field + 1]]) + shift;
            r[field..field + 2].copy_from_slice(&v.to_le_bytes());
        }
        r
    };
    let first_len = payload(&one).len() as u16;
    let mut data = vec![2u8, 0];
    data.extend(record(&one, 14));
    data.extend(record(&two, 14 + first_len));
    data.extend(payload(&one));
    data.extend(payload(&two));
    let receipt = Instruction { program_id: solana_sdk_ids::ed25519_program::ID, accounts: vec![], data };
    let ixs = [receipt, order_ix(&submitter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, WRONG_SIGNATURE_COUNT));
}

/// The precompile accepts an instruction with no signatures and no data past its header, so the
/// program reads a receipt too short to hold one offsets record.
#[test]
fn a_receipt_too_short_to_hold_its_offsets_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let empty = Instruction { program_id: solana_sdk_ids::ed25519_program::ID, accounts: vec![],
        data: vec![0, 0] };
    let ixs = [empty, order_ix(&submitter.pubkey(), &chain.counter, [1u8; 32])];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, MALFORMED_RECEIPT));
}

/// The forgery the 2026-09-12 spike proved. Instruction 0 points all three offsets into
/// instruction 1, which carries a stranger's key, signature and message, so the precompile
/// verifies the stranger. Instruction 0's own bytes at those offsets carry the relay's key and
/// the target root. **The control is the first half**: an unpinned check accepts the forgery.
#[test]
fn a_forged_receipt_passes_an_unpinned_check_and_fails_the_pinned_one() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let stranger = Keypair::new();
    let decoy = receipt_ix(&stranger, &receipt_message([7u8; 32], &submitter.pubkey()));
    let mut forged = receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey()));
    // Point the signature, key and message indices (offsets 4, 8 and 14) at instruction 1. The
    // offsets themselves stay: the decoy lays its data out exactly as the forgery does.
    for at in [4usize, 8, 14] { forged.data[at..at + 2].copy_from_slice(&1u16.to_le_bytes()); }

    let mut unpinned_data = discriminator("order_unpinned").to_vec();
    unpinned_data.extend_from_slice(chain.relay.pubkey().as_ref());
    unpinned_data.extend_from_slice(&root);
    let unpinned = Instruction {
        program_id: probe_id(),
        accounts: vec![AccountMeta::new_readonly(submitter.pubkey(), true),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false)],
        data: unpinned_data,
    };
    chain.send(&submitter, &[forged.clone(), decoy.clone(), unpinned], &[])
        .expect("an unpinned check accepts the forgery");

    let ixs = [forged, decoy, order_ix(&submitter.pubkey(), &chain.counter, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (2, RECEIPT_NOT_INLINE));
    assert_eq!(chain.next(), 0);
}

/// The control's own control: the probe's unpinned check does reject a receipt for another root,
/// so its acceptance above is about the pins and not a check that accepts everything.
#[test]
fn the_unpinned_probe_still_rejects_a_receipt_over_another_root() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let mut data = discriminator("order_unpinned").to_vec();
    data.extend_from_slice(chain.relay.pubkey().as_ref());
    data.extend_from_slice(&[1u8; 32]);
    let unpinned = Instruction {
        program_id: probe_id(),
        accounts: vec![AccountMeta::new_readonly(submitter.pubkey(), true),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false)],
        data,
    };
    let ixs = [receipt_ix(&chain.relay, &receipt_message([9u8; 32], &submitter.pubkey())), unpinned];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, PROBE_REJECTED));
}
```

- [ ] **Build and run them, watch eight fail.**

```sh
just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-program
cargo test -p altcanton-chain --test program
```

  Expect `7 passed; 8 failed` — measured. Every one of these fails on `Ok`, because `order` reads
  no receipt: `an_order_with_no_receipt_is_rejected`, `a_receipt_over_another_root_is_rejected`,
  `a_receipt_signed_by_another_key_is_rejected`,
  `a_receipt_lifted_by_another_submitter_is_rejected`,
  `a_receipt_too_short_to_hold_its_offsets_is_rejected`,
  `a_receipt_over_a_longer_message_is_rejected`, `a_receipt_with_two_signatures_is_rejected`,
  and `a_forged_receipt_passes_an_unpinned_check_and_fails_the_pinned_one`. Two new tests pass:
  `an_instruction_between_the_receipt_and_the_order_is_permitted` and
  `the_unpinned_probe_still_rejects_a_receipt_over_another_root`. Both are covered by sabotage below.

- [ ] **Write the receipt's content checks** — measured. Replace the program's `lib.rs` with:

```rust
//! The ordering program: one counter per relay key, advanced by `order`.
//!
//! `order` assigns the counter's current value to a batch root and returns it through
//! return data. Its four rules are the Solana ordering design's, in the order it lists them.

use anchor_lang::prelude::*;
use solana_instructions_sysvar::{load_current_index_checked, load_instruction_at_checked};

declare_id!("3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3");

/// The byte layout Agave's ed25519 precompile reads: a `u8` count, one padding byte, then one
/// 14-byte offsets record per signature.
const OFFSETS_START: usize = 2;
/// `root ‖ submitter`, the exact message a relay signs.
const RECEIPT_LEN: usize = 64;

#[program]
pub mod altcanton_ordering {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, relay: Pubkey) -> Result<()> {
        let counter = &mut ctx.accounts.counter;
        counter.relay = relay;
        counter.next = 0;
        counter.bump = ctx.bumps.counter;
        Ok(())
    }

    pub fn order(ctx: Context<Order>, batch_root: [u8; 32]) -> Result<u64> {
        let sysvar = ctx.accounts.instructions.to_account_info();

        // Rules 1 and 2: the submitter signed (the accounts struct), and the relay's receipt for
        // this root and this submitter sits in an earlier instruction.
        let current = load_current_index_checked(&sysvar)? as usize;
        let receipt = (0..current)
            .map(|i| load_instruction_at_checked(i, &sysvar))
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .find(|ix| ix.program_id == solana_sdk_ids::ed25519_program::ID)
            .ok_or(OrderingError::MissingReceipt)?;
        check_receipt(&receipt.data, &ctx.accounts.counter.relay, &batch_root,
            &ctx.accounts.submitter.key())?;

        let counter = &mut ctx.accounts.counter;
        let sequence = counter.next;
        counter.next = sequence + 1;
        Ok(sequence)
    }
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    let bytes = data.get(at..at + 2).ok_or(OrderingError::MalformedReceipt)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// The receipt names this counter's relay, this root and this submitter.
fn check_receipt(data: &[u8], relay: &Pubkey, root: &[u8; 32], submitter: &Pubkey) -> Result<()> {
    let o = OFFSETS_START;
    let public_key_offset = u16_at(data, o + 4)? as usize;
    let message_offset = u16_at(data, o + 8)? as usize;
    let key = data.get(public_key_offset..public_key_offset + 32).ok_or(OrderingError::MalformedReceipt)?;
    require!(key == relay.as_ref(), OrderingError::WrongRelay);
    let message = data.get(message_offset..message_offset + RECEIPT_LEN)
        .ok_or(OrderingError::MalformedReceipt)?;
    require!(&message[..32] == root, OrderingError::WrongRoot);
    require!(&message[32..] == submitter.as_ref(), OrderingError::WrongSubmitter);
    Ok(())
}

#[account]
#[derive(InitSpace)]
pub struct Counter {
    pub relay: Pubkey,
    pub next: u64,
    pub bump: u8,
}

#[derive(Accounts)]
#[instruction(relay: Pubkey)]
pub struct Initialize<'info> {
    #[account(mut, address = relay @ OrderingError::InitializerIsNotTheRelay)]
    pub payer: Signer<'info>,
    #[account(init, payer = payer, space = 8 + Counter::INIT_SPACE,
        seeds = [b"counter", relay.as_ref()], bump)]
    pub counter: Account<'info, Counter>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Order<'info> {
    pub submitter: Signer<'info>,
    #[account(mut, seeds = [b"counter", counter.relay.as_ref()], bump = counter.bump)]
    pub counter: Account<'info, Counter>,
    /// CHECK: the receipt check reads it through the sysvar crate, which refuses any other account.
    pub instructions: UncheckedAccount<'info>,
}

/// **Declared whole, in the order the tests pin.** Anchor numbers a program's errors from 6000 in
/// declaration order, so a variant added later in the middle would renumber every one after it.
#[error_code]
pub enum OrderingError {
    #[msg("order must be called at the transaction level, not through CPI")]
    CalledThroughCpi,
    #[msg("an instruction follows order, which could overwrite its return data")]
    InstructionFollowsOrder,
    #[msg("no ed25519 receipt precedes order")]
    MissingReceipt,
    #[msg("the receipt instruction is too short to hold its offsets")]
    MalformedReceipt,
    #[msg("the receipt must carry exactly one signature")]
    WrongSignatureCount,
    #[msg("the receipt's offsets must all point into its own instruction")]
    ReceiptNotInline,
    #[msg("the receipt's message must be exactly root and submitter")]
    WrongReceiptLength,
    #[msg("the receipt is not signed by this counter's relay")]
    WrongRelay,
    #[msg("the receipt covers another batch root")]
    WrongRoot,
    #[msg("the receipt names another submitter")]
    WrongSubmitter,
    #[msg("the counter has assigned every u64")]
    CounterExhausted,
    #[msg("only the relay may create its counter")]
    InitializerIsNotTheRelay,
}
```

- [ ] **Rebuild and run, watch three still fail.** Expect `12 passed; 3 failed` —
  measured. The three are the pin tests, each still failing on `Ok`:
  `a_receipt_over_a_longer_message_is_rejected`, `a_receipt_with_two_signatures_is_rejected`, and
  `a_forged_receipt_passes_an_unpinned_check_and_fails_the_pinned_one`.
  `a_receipt_too_short_to_hold_its_offsets_is_rejected` now passes, because `u16_at` finds no
  offsets in a two-byte receipt.

- [ ] **Write the pins** — measured. Replace the program's `lib.rs` with:

```rust
//! The ordering program: one counter per relay key, advanced by `order`.
//!
//! `order` assigns the counter's current value to a batch root and returns it through
//! return data. Its four rules are the Solana ordering design's, in the order it lists them.

use anchor_lang::prelude::*;
use solana_instructions_sysvar::{load_current_index_checked, load_instruction_at_checked};

declare_id!("3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3");

/// The byte layout Agave's ed25519 precompile reads: a `u8` count, one padding byte, then one
/// 14-byte offsets record per signature.
const OFFSETS_START: usize = 2;
const OFFSETS_LEN: usize = 14;
/// The precompile's marker for "resolve this offset inside the ed25519 instruction itself".
const INLINE: u16 = u16::MAX;
/// `root ‖ submitter`, the exact message a relay signs.
const RECEIPT_LEN: usize = 64;

#[program]
pub mod altcanton_ordering {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, relay: Pubkey) -> Result<()> {
        let counter = &mut ctx.accounts.counter;
        counter.relay = relay;
        counter.next = 0;
        counter.bump = ctx.bumps.counter;
        Ok(())
    }

    pub fn order(ctx: Context<Order>, batch_root: [u8; 32]) -> Result<u64> {
        let sysvar = ctx.accounts.instructions.to_account_info();

        // Rules 1 and 2: the submitter signed (the accounts struct), and the relay's receipt for
        // this root and this submitter sits in an earlier instruction.
        let current = load_current_index_checked(&sysvar)? as usize;
        let receipt = (0..current)
            .map(|i| load_instruction_at_checked(i, &sysvar))
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .find(|ix| ix.program_id == solana_sdk_ids::ed25519_program::ID)
            .ok_or(OrderingError::MissingReceipt)?;
        check_receipt(&receipt.data, &ctx.accounts.counter.relay, &batch_root,
            &ctx.accounts.submitter.key())?;

        let counter = &mut ctx.accounts.counter;
        let sequence = counter.next;
        counter.next = sequence + 1;
        Ok(sequence)
    }
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    let bytes = data.get(at..at + 2).ok_or(OrderingError::MalformedReceipt)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// Every pin the design lists. The index pins are what stop a receipt pointing its offsets at
/// another instruction's key and message.
fn check_receipt(data: &[u8], relay: &Pubkey, root: &[u8; 32], submitter: &Pubkey) -> Result<()> {
    require!(data.len() >= OFFSETS_START + OFFSETS_LEN, OrderingError::MalformedReceipt);
    require!(data[0] == 1, OrderingError::WrongSignatureCount);
    let o = OFFSETS_START;
    let public_key_offset = u16_at(data, o + 4)? as usize;
    let message_offset = u16_at(data, o + 8)? as usize;
    let message_len = u16_at(data, o + 10)? as usize;
    require!(u16_at(data, o + 2)? == INLINE && u16_at(data, o + 6)? == INLINE
        && u16_at(data, o + 12)? == INLINE, OrderingError::ReceiptNotInline);
    require!(message_len == RECEIPT_LEN, OrderingError::WrongReceiptLength);
    let key = data.get(public_key_offset..public_key_offset + 32).ok_or(OrderingError::MalformedReceipt)?;
    require!(key == relay.as_ref(), OrderingError::WrongRelay);
    let message = data.get(message_offset..message_offset + RECEIPT_LEN)
        .ok_or(OrderingError::MalformedReceipt)?;
    require!(&message[..32] == root, OrderingError::WrongRoot);
    require!(&message[32..] == submitter.as_ref(), OrderingError::WrongSubmitter);
    Ok(())
}

#[account]
#[derive(InitSpace)]
pub struct Counter {
    pub relay: Pubkey,
    pub next: u64,
    pub bump: u8,
}

#[derive(Accounts)]
#[instruction(relay: Pubkey)]
pub struct Initialize<'info> {
    #[account(mut, address = relay @ OrderingError::InitializerIsNotTheRelay)]
    pub payer: Signer<'info>,
    #[account(init, payer = payer, space = 8 + Counter::INIT_SPACE,
        seeds = [b"counter", relay.as_ref()], bump)]
    pub counter: Account<'info, Counter>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Order<'info> {
    pub submitter: Signer<'info>,
    #[account(mut, seeds = [b"counter", counter.relay.as_ref()], bump = counter.bump)]
    pub counter: Account<'info, Counter>,
    /// CHECK: the receipt check reads it through the sysvar crate, which refuses any other account.
    pub instructions: UncheckedAccount<'info>,
}

/// **Declared whole, in the order the tests pin.** Anchor numbers a program's errors from 6000 in
/// declaration order, so a variant added later in the middle would renumber every one after it.
#[error_code]
pub enum OrderingError {
    #[msg("order must be called at the transaction level, not through CPI")]
    CalledThroughCpi,
    #[msg("an instruction follows order, which could overwrite its return data")]
    InstructionFollowsOrder,
    #[msg("no ed25519 receipt precedes order")]
    MissingReceipt,
    #[msg("the receipt instruction is too short to hold its offsets")]
    MalformedReceipt,
    #[msg("the receipt must carry exactly one signature")]
    WrongSignatureCount,
    #[msg("the receipt's offsets must all point into its own instruction")]
    ReceiptNotInline,
    #[msg("the receipt's message must be exactly root and submitter")]
    WrongReceiptLength,
    #[msg("the receipt is not signed by this counter's relay")]
    WrongRelay,
    #[msg("the receipt covers another batch root")]
    WrongRoot,
    #[msg("the receipt names another submitter")]
    WrongSubmitter,
    #[msg("the counter has assigned every u64")]
    CounterExhausted,
    #[msg("only the relay may create its counter")]
    InitializerIsNotTheRelay,
}
```

- [ ] **Rebuild and run, watch all pass.** Expect `15 passed` — measured.

- [ ] **Cover each check by sabotage** — measured. The same restore rule as Task 2.

| Sabotage in the ordering program | Red |
|---|---|
| The `MissingReceipt` scan tolerates no receipt (`if let Some(receipt)`) | `an_order_with_no_receipt_is_rejected` |
| The relay-key `require!` is removed | `a_receipt_signed_by_another_key_is_rejected` |
| The root `require!` is removed | `a_receipt_over_another_root_is_rejected` |
| The submitter `require!` is removed | `a_receipt_lifted_by_another_submitter_is_rejected` |
| The message-length pin is removed | `a_receipt_over_a_longer_message_is_rejected` |
| The signature-count pin is removed | `a_receipt_with_two_signatures_is_rejected` |
| The three-index `ReceiptNotInline` pin is removed | `a_forged_receipt_passes_an_unpinned_check_and_fails_the_pinned_one` |
| The `data.len()` guard is removed | `a_receipt_too_short_to_hold_its_offsets_is_rejected` |
| The scan reads only `current - 1` | `a_forged_receipt_passes_an_unpinned_check_and_fails_the_pinned_one`, `an_instruction_between_the_receipt_and_the_order_is_permitted` |

  These rows were measured on the final program, which Task 4 finishes. Task 4 adds checks before
  the receipt check, and no receipt test reaches them.

- [ ] **Cover the probe's control by sabotage** — measured. Remove the probe's root `require!`
  and rebuild. Exactly `the_unpinned_probe_still_rejects_a_receipt_over_another_root` fails, and
  the forgery test stays green.

- [ ] **Update `CLAUDE.md`.** In the Status sentence Task 2 added, replace

```markdown
The Solana ordering program sits
```

  with

```markdown
The Solana ordering program and its test probe sit
```

  In the `Program fixtures` bullet, replace

```markdown
builds the ordering program with Anchor and copies
  its `.so` into
```

  with

```markdown
builds the ordering program and its test probe with Anchor and copies
  both `.so` files into
```

- [ ] **Check the tree and commit.** `cargo check --workspace --all-targets` exits 0 with no
  warning, and `just build-program` leaves no unexpected change.

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering-probe/Cargo.toml /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering-probe/src/lib.rs /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering/src/lib.rs /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/Anchor.toml /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/Cargo.toml /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/Cargo.lock /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/program.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so /Users/gyorgybalazsi/alt-canton/justfile /Users/gyorgybalazsi/alt-canton/CLAUDE.md
git -C /Users/gyorgybalazsi/alt-canton commit -m "Enforce the relay's pinned ed25519 receipt in the ordering program" -m "Probe address: 6iwJtxKGZ1HwyW5uqXQZRjKrEkg8fCfA8bqoSMGpfEbV"
```


---

### Task 4: rules 3 and 4

**Files:**
- Modify: `solana-programs/ordering/programs/altcanton-ordering/src/lib.rs`
- Modify: `solana-programs/ordering/programs/altcanton-ordering-probe/src/lib.rs`
- Modify: `crates/altcanton-chain/tests/program.rs`, an appended block
- Modify: both `.so` fixtures

**Interfaces:**
- Consumes: Task 3's probe and harness.
- Produces: `order` enforces rules 3 and 4, pins the instructions-sysvar address, and refuses to
  wrap its counter. The probe gains `call_order(batch_root: [u8; 32])` with accounts
  `[submitter (signer), counter (mut), instructions, ordering]`.

- [ ] **Give the probe its CPI caller** — measured. Replace the probe's `lib.rs` with:

```rust
//! A test-only program that attacks `altcanton_ordering`, the way `adversarial-guests/` attacks
//! the host. It is never deployed outside a test.
//!
//! - `call_order` reaches `order` through CPI, which `order`'s third rule forbids.
//! - `order_unpinned` is `order`'s receipt check without the offset pins. The forgery test sends
//!   one transaction to it and to `order`. This one must accept, which proves the transaction
//!   really is a forgery that the pins, and nothing else, reject.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::invoke;
use anchor_lang::solana_program::instruction::Instruction;
use solana_instructions_sysvar::{load_current_index_checked, load_instruction_at_checked};

declare_id!("6iwJtxKGZ1HwyW5uqXQZRjKrEkg8fCfA8bqoSMGpfEbV");

/// `sha256("global:order")[..8]`, as the ordering program's IDL records it.
const ORDER_DISCRIMINATOR: [u8; 8] = [26, 124, 48, 51, 126, 66, 100, 15];

#[program]
pub mod altcanton_ordering_probe {
    use super::*;

    pub fn call_order(ctx: Context<CallOrder>, batch_root: [u8; 32]) -> Result<()> {
        let mut data = ORDER_DISCRIMINATOR.to_vec();
        data.extend_from_slice(&batch_root);
        let ix = Instruction {
            program_id: ctx.accounts.ordering.key(),
            accounts: vec![
                AccountMeta::new_readonly(ctx.accounts.submitter.key(), true),
                AccountMeta::new(ctx.accounts.counter.key(), false),
                AccountMeta::new_readonly(ctx.accounts.instructions.key(), false),
            ],
            data,
        };
        invoke(&ix, &[
            ctx.accounts.submitter.to_account_info(),
            ctx.accounts.counter.to_account_info(),
            ctx.accounts.instructions.to_account_info(),
            ctx.accounts.ordering.to_account_info(),
        ])?;
        Ok(())
    }

    /// Reads the receipt's key and message at its offsets, and never asks which instruction those
    /// offsets resolve against.
    pub fn order_unpinned(ctx: Context<OrderUnpinned>, relay: Pubkey, batch_root: [u8; 32]) -> Result<()> {
        let sysvar = ctx.accounts.instructions.to_account_info();
        let current = load_current_index_checked(&sysvar)? as usize;
        let receipt = (0..current)
            .map(|i| load_instruction_at_checked(i, &sysvar))
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .find(|ix| ix.program_id == solana_sdk_ids::ed25519_program::ID)
            .ok_or(ProbeError::Rejected)?;
        let d = &receipt.data;
        let at = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]) as usize;
        let (key_at, msg_at, msg_len) = (at(6), at(10), at(12));
        require!(d[0] == 1 && msg_len == 64, ProbeError::Rejected);
        require!(&d[key_at..key_at + 32] == relay.as_ref(), ProbeError::Rejected);
        require!(&d[msg_at..msg_at + 32] == batch_root.as_slice(), ProbeError::Rejected);
        require!(&d[msg_at + 32..msg_at + 64] == ctx.accounts.submitter.key().as_ref(), ProbeError::Rejected);
        Ok(())
    }
}

#[derive(Accounts)]
pub struct CallOrder<'info> {
    pub submitter: Signer<'info>,
    /// CHECK: passed through to the ordering program, which checks it.
    #[account(mut)]
    pub counter: UncheckedAccount<'info>,
    /// CHECK: passed through to the ordering program, which checks it.
    pub instructions: UncheckedAccount<'info>,
    /// CHECK: the program this probe calls.
    pub ordering: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct OrderUnpinned<'info> {
    pub submitter: Signer<'info>,
    /// CHECK: the address pin is the whole check.
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions: UncheckedAccount<'info>,
}

#[error_code]
pub enum ProbeError {
    #[msg("the unpinned check rejected the receipt")]
    Rejected,
}
```

- [ ] **Write rule 3's and rule 4's tests.** Append to `crates/altcanton-chain/tests/program.rs`:

```rust

// Task 4: rules 3 and 4.

const CALLED_THROUGH_CPI: u32 = 6000;
const INSTRUCTION_FOLLOWS_ORDER: u32 = 6001;
const COUNTER_EXHAUSTED: u32 = 6010;
/// Anchor's own `ConstraintAddress`.
const CONSTRAINT_ADDRESS: u32 = 2012;

#[test]
fn an_order_through_cpi_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let mut data = discriminator("call_order").to_vec();
    data.extend_from_slice(&root);
    let call = Instruction {
        program_id: probe_id(),
        accounts: vec![
            AccountMeta::new_readonly(submitter.pubkey(), true),
            AccountMeta::new(chain.counter, false),
            AccountMeta::new_readonly(solana_sdk_ids::sysvar::instructions::ID, false),
            AccountMeta::new_readonly(ordering_id(), false),
        ],
        data,
    };
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey())), call];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, CALLED_THROUGH_CPI));
    assert_eq!(chain.next(), 0);
}

#[test]
fn an_order_followed_by_another_instruction_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let receipt = receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey()));
    let ixs = [receipt.clone(), order_ix(&submitter.pubkey(), &chain.counter, root), receipt];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, INSTRUCTION_FOLLOWS_ORDER));
}

/// Rule 4 reads the instructions sysvar, and a wrong account there must not read as "nothing
/// follows". The accounts struct's address pin rejects it first.
#[test]
fn an_order_given_another_account_for_the_instructions_sysvar_is_rejected() {
    let mut chain = Chain::new();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey())),
        order_ix_with_sysvar(&submitter.pubkey(), &chain.counter, root, solana_sdk_ids::sysvar::clock::ID)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, CONSTRAINT_ADDRESS));
}

#[test]
fn an_exhausted_counter_refuses_to_order() {
    let mut chain = Chain::new();
    let mut account: solana_account::Account = chain.svm.get_account(&chain.counter).unwrap();
    account.data[40..48].copy_from_slice(&u64::MAX.to_le_bytes());
    let counter = chain.counter;
    chain.svm.set_account(counter, account).unwrap();
    assert_eq!(custom(chain.order([1u8; 32])), (1, COUNTER_EXHAUSTED));
}
```

- [ ] **Build and run them, watch four fail** — measured. Expect `15 passed; 4 failed`:
  - `an_order_through_cpi_is_rejected` and `an_order_followed_by_another_instruction_is_rejected`
    fail on `Ok`.
  - `an_order_given_another_account_for_the_instructions_sysvar_is_rejected` fails with
    `expected a custom program error, got Err(InstructionError(1, UnsupportedSysvar))`.
  - `an_exhausted_counter_refuses_to_order` fails with
    `expected a custom program error, got Err(InstructionError(1, ProgramFailedToComplete))`,
    because the overflow panics under `overflow-checks`.

- [ ] **Write the rules** — measured. Replace the program's `lib.rs` with:

```rust
//! The ordering program: one counter per relay key, advanced by `order`.
//!
//! `order` assigns the counter's current value to a batch root and returns it through
//! return data. Its four rules are the Solana ordering design's, in the order it lists them.

use anchor_lang::prelude::*;
use solana_instruction::{syscalls::get_stack_height, TRANSACTION_LEVEL_STACK_HEIGHT};
use solana_instructions_sysvar::{get_instruction_relative, load_current_index_checked,
    load_instruction_at_checked};

declare_id!("3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3");

/// The byte layout Agave's ed25519 precompile reads: a `u8` count, one padding byte, then one
/// 14-byte offsets record per signature.
const OFFSETS_START: usize = 2;
const OFFSETS_LEN: usize = 14;
/// The precompile's marker for "resolve this offset inside the ed25519 instruction itself".
const INLINE: u16 = u16::MAX;
/// `root ‖ submitter`, the exact message a relay signs.
const RECEIPT_LEN: usize = 64;

#[program]
pub mod altcanton_ordering {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, relay: Pubkey) -> Result<()> {
        let counter = &mut ctx.accounts.counter;
        counter.relay = relay;
        counter.next = 0;
        counter.bump = ctx.bumps.counter;
        Ok(())
    }

    pub fn order(ctx: Context<Order>, batch_root: [u8; 32]) -> Result<u64> {
        // Rule 3: at the transaction level, never through CPI.
        require!(get_stack_height() == TRANSACTION_LEVEL_STACK_HEIGHT, OrderingError::CalledThroughCpi);

        let sysvar = ctx.accounts.instructions.to_account_info();

        // Rule 4: nothing follows `order`. Only the out-of-bounds error means that.
        match get_instruction_relative(1, &sysvar) {
            Err(ProgramError::InvalidArgument) => {}
            Ok(_) => return err!(OrderingError::InstructionFollowsOrder),
            Err(e) => return Err(e.into()),
        }

        // Rules 1 and 2: the submitter signed (the accounts struct), and the relay's receipt for
        // this root and this submitter sits in an earlier instruction.
        let current = load_current_index_checked(&sysvar)? as usize;
        let receipt = (0..current)
            .map(|i| load_instruction_at_checked(i, &sysvar))
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .find(|ix| ix.program_id == solana_sdk_ids::ed25519_program::ID)
            .ok_or(OrderingError::MissingReceipt)?;
        check_receipt(&receipt.data, &ctx.accounts.counter.relay, &batch_root,
            &ctx.accounts.submitter.key())?;

        let counter = &mut ctx.accounts.counter;
        let sequence = counter.next;
        counter.next = sequence.checked_add(1).ok_or(OrderingError::CounterExhausted)?;
        Ok(sequence)
    }
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    let bytes = data.get(at..at + 2).ok_or(OrderingError::MalformedReceipt)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// Every pin the design lists. The index pins are what stop a receipt pointing its offsets at
/// another instruction's key and message.
fn check_receipt(data: &[u8], relay: &Pubkey, root: &[u8; 32], submitter: &Pubkey) -> Result<()> {
    require!(data.len() >= OFFSETS_START + OFFSETS_LEN, OrderingError::MalformedReceipt);
    require!(data[0] == 1, OrderingError::WrongSignatureCount);
    let o = OFFSETS_START;
    let public_key_offset = u16_at(data, o + 4)? as usize;
    let message_offset = u16_at(data, o + 8)? as usize;
    let message_len = u16_at(data, o + 10)? as usize;
    require!(u16_at(data, o + 2)? == INLINE && u16_at(data, o + 6)? == INLINE
        && u16_at(data, o + 12)? == INLINE, OrderingError::ReceiptNotInline);
    require!(message_len == RECEIPT_LEN, OrderingError::WrongReceiptLength);
    let key = data.get(public_key_offset..public_key_offset + 32).ok_or(OrderingError::MalformedReceipt)?;
    require!(key == relay.as_ref(), OrderingError::WrongRelay);
    let message = data.get(message_offset..message_offset + RECEIPT_LEN)
        .ok_or(OrderingError::MalformedReceipt)?;
    require!(&message[..32] == root, OrderingError::WrongRoot);
    require!(&message[32..] == submitter.as_ref(), OrderingError::WrongSubmitter);
    Ok(())
}

#[account]
#[derive(InitSpace)]
pub struct Counter {
    pub relay: Pubkey,
    pub next: u64,
    pub bump: u8,
}

#[derive(Accounts)]
#[instruction(relay: Pubkey)]
pub struct Initialize<'info> {
    #[account(mut, address = relay @ OrderingError::InitializerIsNotTheRelay)]
    pub payer: Signer<'info>,
    #[account(init, payer = payer, space = 8 + Counter::INIT_SPACE,
        seeds = [b"counter", relay.as_ref()], bump)]
    pub counter: Account<'info, Counter>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Order<'info> {
    pub submitter: Signer<'info>,
    #[account(mut, seeds = [b"counter", counter.relay.as_ref()], bump = counter.bump)]
    pub counter: Account<'info, Counter>,
    /// CHECK: the address pin is the whole check; rule 4 reads it through the sysvar crate.
    #[account(address = solana_instructions_sysvar::ID)]
    pub instructions: UncheckedAccount<'info>,
}

/// **Declared whole, in the order the tests pin.** Anchor numbers a program's errors from 6000 in
/// declaration order, so a variant added later in the middle would renumber every one after it.
#[error_code]
pub enum OrderingError {
    #[msg("order must be called at the transaction level, not through CPI")]
    CalledThroughCpi,
    #[msg("an instruction follows order, which could overwrite its return data")]
    InstructionFollowsOrder,
    #[msg("no ed25519 receipt precedes order")]
    MissingReceipt,
    #[msg("the receipt instruction is too short to hold its offsets")]
    MalformedReceipt,
    #[msg("the receipt must carry exactly one signature")]
    WrongSignatureCount,
    #[msg("the receipt's offsets must all point into its own instruction")]
    ReceiptNotInline,
    #[msg("the receipt's message must be exactly root and submitter")]
    WrongReceiptLength,
    #[msg("the receipt is not signed by this counter's relay")]
    WrongRelay,
    #[msg("the receipt covers another batch root")]
    WrongRoot,
    #[msg("the receipt names another submitter")]
    WrongSubmitter,
    #[msg("the counter has assigned every u64")]
    CounterExhausted,
    #[msg("only the relay may create its counter")]
    InitializerIsNotTheRelay,
}
```

- [ ] **Rebuild and run, watch all pass.** Expect `19 passed` — measured.

- [ ] **Cover each rule by sabotage** — measured.

| Sabotage in the ordering program | Red |
|---|---|
| Rule 3's `require!` becomes `let _ = get_stack_height();` | `an_order_through_cpi_is_rejected` |
| Rule 4's `Ok(_)` arm becomes `Ok(_) => {}` | `an_order_followed_by_another_instruction_is_rejected` |
| The instructions account loses `#[account(address = …)]` | `an_order_given_another_account_for_the_instructions_sysvar_is_rejected` |
| `checked_add` becomes `wrapping_add` | `an_exhausted_counter_refuses_to_order` |
| Rule 4's `Err(ProgramError::InvalidArgument)` becomes `Err(_)` | **none — the pilot's named accept, decision 3** |

- [ ] **Check the finished branch's program state.**

```sh
shasum -a 256 /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so
rm -rf /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/target
just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-program
shasum -a 256 /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so
git -C /Users/gyorgybalazsi/alt-canton status --short
just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton lint
```

  The build prints both programs' `Compiling` lines, and each hash equals its earlier reading. The
  status lists only this task's files. Both `-D warnings` lint lines exit 0, and the workspace line
  prints the seven known locations.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering/src/lib.rs /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering-probe/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/program.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so
git -C /Users/gyorgybalazsi/alt-canton commit -m "Forbid CPI and trailing instructions around the ordering program's order"
```

---

## After Task 4: the main session's checks

The relay agents do not run these. They need the Docker window, and the counts need one reader.

1. **Five groups, one at a time** — measured in the spike for two of them.

| Group | Before | After | Source of "after" |
|---|---|---|---|
| workspace | 536 | 580 | measured at 579 before the signer test joined: +24 batch, +19 program, +1 synchronizer config |
| `altcanton-participant` | 100 | 102 | measured: +2 config |
| `altcanton-store` | 18 | 18 | not rerun; no change reaches its tests |
| `altcanton-view` | 28 | 28 | not rerun; no change reaches its tests |
| `altcanton-ledger` | 6 | 6 | not rerun; no change reaches its tests |
| **total** | **688** | **734** | |

   Sum with `grep -oE '^test result: ok\. [0-9]+ passed'`, and check
   `grep 'test result' <log> | grep -v '; 0 filtered out;'` prints nothing.
2. **`just lint`** at the seven locations, with both `-D warnings` lines exiting 0.
3. **`git diff --stat main -- crates/altcanton-execution/tests/fixtures`** prints nothing.
4. **`/code-review high`**, then a lens scoped to whatever that review's fixes change.

---

## Accepted gaps and open items

- **Rule 4's specific error match is untested by construction.** The pilot accepted it on
  2026-09-15 (decision 3).
- **No test pins `contents_hash`'s two counts**, the envelope count and each recipient count.
  Removing both left all 24 batch tests green, measured. One re-split was tried against them,
  and length prefixes defeated it without either count. **This accept is the author's, and the
  pilot has not reviewed it.** `batch.rs` carries it as a comment, in the form `hash.rs` already
  uses for `root_hash_from_parts`.
- **Finality at `--ticks-per-slot 8` is not measured.** Branch three needs it and measures it.
- **Three obligations still pass to branch three** from branch one: bound the chain's finality
  wait, treat an aborted submit as possibly landed, and revisit issue #84's two verdicts for one
  root.
- **Three sentences of the design are now false**, and this plan records the corrections rather
  than editing the design: the "three" separators, the address "nowhere else", and line 549's
  reason for the recipe. The absence proof's wording is a fourth. A design amendment can carry all
  four after the branch merges.
