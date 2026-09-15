# Solana Ordering, Branch Two: the Program and the Batch Commitment — Implementation Plan

**Goal:** a Solana program assigns sequences to batch roots under the design's four rules, and a
batch's per-member Merkle commitment exists for branch three's relay and reader to use.
**Architecture:** `altcanton_validation::batch` builds the commitment over a fixed member list and
verifies one member's delivery against its root. An Anchor program under
`solana-programs/ordering/` holds one counter per relay key, and a test-only probe program attacks
it. `altcanton-chain`'s tests run both committed `.so` files on LiteSVM, and `just build-program`
rebuilds them.
**Spec:** `docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`, the second of
the three branches its open questions name.
**Execution:** relay — four tasks in order. Task 3 consumes Task 2's program, harness and recipe,
and Task 4 consumes Task 3's probe. Task 1 consumes nothing, but Tasks 1 and 2 both edit
`CLAUDE.md` and `CHANGELOG.md`, so no two tasks run together.

**Every code block below was compiled and run in a spike on 2026-09-15.** The spike was a local
clone of `main` at `a018469`, kept in the session's scratchpad. None of its code is committed.

- **The spike built the whole branch and failed each test by sabotage.** Program sabotages rebuilt
  the `.so` each time. The tables in each task record every reading.
- **A second clone replayed the program's intermediate states.** Tasks 2, 3 and 4 each run tests
  red before the code that turns them green, and each named red was measured on that state. Three
  program tests joined after that replay: the signer test and the two `seeds` tests. Task 2's
  accounts structs already enforce all three, so they pass in every state, and each pass count
  below includes them without a new reading.
- **Three fresh-context lenses then reviewed the plan**, and one of them executed all four tasks
  literally in its own clone. Every predicted count matched. Their findings changed the batch
  commitment and repaired about thirty statements; the pilot's decisions of that round are
  decisions 1 and 2.
- **A fourth lens reviewed that repair alone.** It found that global envelope positions still
  revealed the envelope count, and that a verifier did not check the whole member list. Both are
  fixed in `batch.rs`, and its tests and every sabotage row were measured again.
- **A fifth lens reviewed the second repair.** It found the merge's tie rule unstated, so a reader
  could deliver an order the sequencer never delivers. On the pilot's choice, `batch::interleave`
  now does the merge, with tests against the sequencer's own delivery order. A sixth lens found the
  merge's tail unpinned, and a new test and two sabotage rows pin it.
- **The addresses changed after the spike.** The spike used two throwaway addresses whose seed
  phrases reached a transcript. This plan's two were generated afterwards, printed without seeds,
  and their keypair files deleted. The literal executor built and tested with these two.

---

## Scope of this branch

The design says the second branch "takes the program and `batch.rs`, which need no relay". It
also puts the emptiness guards "in the same commit as the batch module". This plan draws the rest
of the boundary.

**In this branch:**

- `altcanton_validation::batch` and its three domain separators (Task 1).
- The emptiness guards on `--id` and `--mediator` (Task 1).
- The Anchor workspace, the program's address, `initialize`, a bare `order`, `just build-program`,
  and the LiteSVM harness (Task 2).
- The receipt check, and the probe that proves the forgery test's control (Task 3).
- Rules 3 and 4, the instructions-sysvar pin and the counter's overflow check (Task 4).

**Not in this branch, and all of it belongs to branch three:**

- `Relay.Store`, `Relay.Fetch`, `relay.proto` and the relay's `--batch-dir`. **Decision 1 adds
  two obligations there**: `Store` carries one salt per leaf, and `Fetch` returns a leaf's salt.
- The Solana submitter, the chain reader, `last_signature` in the store, and `apply_stream`'s
  `Stream` bound. **The submitter draws each salt from the operating system's RNG.** The reader
  builds its `Members` from `--member-keys`, verifies its own leaf and the broadcast leaf, and
  merges them with `batch::interleave`. It stops the node on `BeyondBroadcasts`.
- Every new flag: `--ordering`, `--rpc-url`, `--relay`, `--keypair`, `--member-keys`,
  `--fetch-timeout-ms`, `--poll-interval-ms`, `--relay-keypair` and `--batch-dir`.
- The sixth test group against `solana-test-validator`, the finality measurement, the adversarial
  relay, and `just demo-layer3-up solana`.

---

## Decisions this plan takes

### The pilot's, on 2026-09-15

The author proposed each one with its alternatives, and the pilot took every recommendation.

1. **The batch commits one leaf per configured member, at a fixed position, with a salt in each
   leaf.** It replaces the design's per-recipient tree and its absence proofs. The tree covers
   every member in `--member-keys` plus the broadcast leaf `""`, sorted by id, and a member with no
   envelopes gets an empty leaf. Each leaf hashes `key ‖ salt ‖ envelopes`. The submitter draws a
   32-byte salt per leaf, and only that leaf's member receives it; everyone receives the broadcast
   leaf's salt. **What it fixes, found by the first review round:**
   - An absence proof showed a node its neighbours' ids, and every proof showed the recipient
     count. Now no absence proof exists, and a verifier derives the tree's size from its own list.
   - Sibling hashes are salted, so a node cannot tell that a neighbour's leaf is empty.
   - A global envelope position told each member the batch's envelope count. Now an envelope
     records only how many broadcasts precede it, which is enough to interleave a member's own
     envelopes with the broadcasts it already sees. The pilot chose this in a second round, and in
     a third chose `batch::interleave` to do that merge: an own envelope counting `k` broadcasts
     comes before broadcast `k`.
   - A verifier holding another member list of the same length could still verify. Now the root
     commits to every key of the list.
   - A relay colluding with a submitter could order a tree with two broadcast leaves, or an
     unsorted one. Now every node checks the broadcast leaf at position 0 against one root, and a
     proof carries no leaf position or leaf count to lie about. An envelope's broadcasts-before
     count could still be inflated by collusion, and `interleave` refuses one above the broadcast
     leaf's length.
   - **The costs:** every node's member list must be identical, or every delivery fails; branch
     three's `Store` carries the salts. The design's three separators suffice again.
   - The rejected alternative kept recipient-keyed leaves and absence proofs, with salts and a
     padded tree. Neighbour ids still leaked, and the canonical-tree assumption stayed.
2. **One residue is a named accept.** A submitter colluding with the relay could still give two
   recipients of one multi-recipient envelope different bytes, because each recipient's leaf holds
   its own copy. A malicious submitter could already send them different envelopes. 3d stops such
   a transaction committing: a recipient checks its view against the root hash
   (`spine.rs:109-126`), and the mediator ignores a response under another root (`mediator.rs:405`
   and `:748`). The rejected alternative committed each envelope once, in a second tree whose size
   would reveal the envelope count that decision 1 hides, unless padded.
3. **The programs are a Cargo workspace of their own**, at `solana-programs/ordering/`, as the
   design's component table places them. The global rule wants one workspace per repository, and
   the measured reason sits beside the nested `[workspace]` table. Anchor's release profile can
   live only in a workspace root, and in the root it moved `counter_guest.wasm`'s bytes. The
   rejected alternatives were root members without that profile, and root members with it, which
   would rebuild all six fixtures.
4. **Rule 4's match on the out-of-bounds error is a named accept.** The accounts struct pins the
   instructions-sysvar address, so no reachable input produces another error. Replacing the match
   with `Err(_)` left every program test green. The specific match stays as defence in depth, as
   the design words it.
5. **The two PATH lines avm's installer appended stay** in `~/.profile` and `~/.zprofile`. Branch
   three needs Agave 4.2.2's `solana-test-validator` on PATH.

### The author's, which the pilot has not reviewed

Each names its alternative.

6. **The plan's addresses were generated while writing the plan**, not by its first task. The
   design says the address is "generated once by the plan's first task". Generating it here puts a
   literal in every code block, so no executor substitutes a string. The alternative leaves a
   substitution step in Tasks 2 and 3.
7. **The address has three copies, not two.** The design names `declare_id!` and the reader's
   parse check "and nowhere else". `Anchor.toml` is a third copy, because `anchor build` otherwise
   rewrites `declare_id!` to a fresh keypair's address. That rewrite was measured on 2026-09-15.
   `the_three_copies_of_the_program_address_agree` checks all three. `altcanton-chain` holds the
   constant now, and branch three's reader reads it there.
8. **The `.so` files are committed.** The design leaves this to a measurement, and the measurement
   says they reproduce. It held across three checkout paths on one machine, under one `CARGO_HOME`,
   and across `cargo-build-sbf` 4.1.0 and 4.3.0.
9. **`just build-program` keeps a recipe of its own, for a narrower reason than the design's.** Of
   the design's line 549, only the clause "on a machine that has `rust-src`" is stale: PR #137
   measured that `rust-src` moves no fixture. Its point stands: no other recipe runs this build, so
   no second silent fixture rewrite exists. The recipe also needs a toolchain no other recipe does.
10. **The recipe puts Agave's bin directory on PATH itself.** avm's `anchor` proxy calls
    `agave-install`, and a shell without that directory on PATH failed Task 2's first build.
    Measured: with it in the recipe, a PATH lacking the directory built both programs to their
    known hashes. The alternative is a constraint telling every shell to export it.
11. **A test-only probe program joins the real one.** The design asks for a CPI test and for a
    forgery test whose control sends the forgery "to a deliberately unpinned instruction". Neither
    can live in the production program. The probe is a second Anchor program with a second
    committed `.so`, in the way `adversarial-guests/` holds hostile guests.
12. **`initialize` requires its payer to be the relay.** The design says "no other node can create
    the account", and that holds only if `initialize` enforces it. The alternative lets anyone pay
    for any relay's counter, which leaves the account identical but the design's sentence false.
13. **The receipt is the first Ed25519SigVerify instruction before `order`.** The design says the
    program "scans ... for an instruction whose program id is" the precompile's. A later receipt is
    never read. A scan reading only the instruction before `order` read the forgery test's decoy
    and failed that test, measured.
14. **The program's tests live in `altcanton-chain` and run in the workspace group.** LiteSVM needs
    no validator and no Docker. The suite therefore stays at five groups in this branch, and branch
    three adds the sixth. The alternative is a group of its own for 21 tests that need nothing.
15. **The program's error enum is declared whole in Task 2.** Anchor numbers errors from 6000 in
    declaration order, and the tests pin the numbers. Growing the enum task by task would renumber
    it. Unused variants raise no warning.
16. **`just lint` gains a line for the Anchor workspace**, with `-D warnings`, and every task runs
    `just lint`. The root workspace line never reaches a nested workspace. Measured at the end
    state of Tasks 2, 3 and 4: that line exits 0.

---

## The five facts the design left unmeasured

The design says they "must be measured before the plan's tasks depend on them". Four are measured
here. The first belongs to branch three.

| Fact | Reading on 2026-09-15 | How |
|---|---|---|
| Finality at `--ticks-per-slot 8` | **Not measured.** No task in this branch runs a validator. | Branch three |
| `solana-client` 4.2.2 and `litesvm` 0.16.0 against this lockfile | `litesvm` resolves. It moves one existing package, `thiserror` 2.0.18 to 2.0.20, and adds 267 others. `solana-client` is branch three's. | Diff of `Cargo.lock` package sets before and after |
| The release trains | Unchanged. `anchor-lang` and `anchor-cli` stable 1.2.0 (2.0.0-rc.1 in flight). `litesvm` 0.16.0. `solana-client` stable 4.2.2. Agave v4.2.2 is still Latest; v4.3.0-rc.1 is not stable. | crates.io API and `gh release list --repo anza-xyz/agave` |
| The client API for an Ed25519SigVerify instruction over an earlier signature | `solana_ed25519_program::new_ed25519_instruction_with_signature(message, signature, pubkey)` in 3.0.0. It sets all three index fields to `u16::MAX`, which is exactly what the program's pins require. | Its source, and every receipt in `tests/program.rs` |
| Whether an Anchor build reproduces | **Yes, on one machine.** Three checkout paths, and `cargo-build-sbf` 4.1.0 and 4.3.0, gave one hash each for both programs. Every run printed its `Compiling altcanton-ordering v` line, which is the control. A different `CARGO_HOME` is not measured. | `shasum -a 256` over the fixtures |

**Five more facts cost real time, and each changes a task.**

- **avm resolves a Solana CLI per project.** Without `[toolchain] solana_version`, Anchor 1.2.0
  maps to Solana 3.1.10, and the `anchor` proxy installs it on first use. The installer appends a
  PATH line to `~/.profile` and `~/.zprofile`. Source: `avm/src/solana.rs` at v1.2.0.
- **Running `anchor` outside `solana-programs/ordering` switches the machine's active Solana to
  3.1.10.** The next build inside the project switches it back to 4.2.2. The literal executor
  observed both switches.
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
- **"The program's address is one constant ... and nowhere else."** Decision 7 adds `Anchor.toml`
  as a third copy, for a measured reason.
- **"whether it is committed depends on one measurement".** The measurement says reproducible, so
  both `.so` files are committed (decision 8).
- **"Nothing in `example-contracts/` or `adversarial-guests/` changes, so the six `.wasm` fixtures
  keep their bytes."** It holds. This branch also moves no package in the guests' build graph.
- **The design's testing section counts groups on the pre-#143 basis.** Its "six existing groups"
  are five since PR #143, and its "seventh group" is the sixth. This branch adds no group.

### This branch's own

- **The compile gate is `cargo check --workspace --all-targets`: exit 0 and zero warnings.** Test
  targets are not built by `cargo build --workspace`. The spike's final tree printed no warning.
- **The lint gate runs at the end of every task:** `just --justfile /Users/gyorgybalazsi/alt-canton/justfile
  --working-directory /Users/gyorgybalazsi/alt-canton lint`. It exits 0, its workspace line prints
  exactly the seven pre-existing warning locations, and each `-D warnings` line exits 0. The seven
  are `altcanton-execution/tests/conformance.rs:110`, `altcanton-view/src/pipeline.rs:61` and
  `:508`, `altcanton-view/tests/e2e_multi_participant.rs:73`, `altcanton-ledger/src/lib.rs:28`, and
  `altcanton-ledger/examples/demo.rs:5` and `:7`. The recipe exits 0 whatever the count, so read it.
- **The program gate is `just build-program`: exit 0, no `warning:` line, and no `Updating program
  ids` line.** `anchor build` prints that last line when it rewrites a `declare_id!`.
- **The build control is the line `Compiling altcanton-ordering v`, with the `v`.** Without it the
  pattern also matches `altcanton-ordering-probe`, so a probe-only build would pass the control.
- **Never run `anchor` outside `solana-programs/ordering`.** It switches the machine's active Solana
  install to 3.1.10. The recipe runs it inside the project, which switches it back.
- **Every line number names the tree it counts from.** A task's numbers count from the tree the
  task before it leaves. Where a range could shift, the step quotes the text it replaces, and the
  text wins over the number.
- **A new test is shown to fail, with the output pasted.** Task 1's batch tests call signatures the
  task introduces, so they are written with the code, watched passing, and then failed by
  sabotaging the line each pins. Every other test runs red first, or is sabotaged where the step
  says it passes from the start. The repo's earlier plans set this convention.
- **Before any sabotage, stage the task's files.** Restore a sabotaged file from the index with
  `git -C /Users/gyorgybalazsi/alt-canton restore <absolute path>`. **Never restore with
  `git checkout HEAD -- <file>`**, which reads the previous task's commit. A program sabotage also
  rebuilds a fixture, so restore the edited source and every `.so` fixture that exists at that
  task, rerun `just build-program`, and compare the fixture hashes with their readings before the
  sabotage.
- **`cargo fmt` is not a gate.** Never reformat an existing line. Write a new line in the style of
  the file it joins.
- **Run the five groups one at a time**, as `CLAUDE.md` lists them. The participant group runs at
  one thread. Check `docker ps` before and after each Docker group.
- **Run long commands in the foreground, with a 600000 ms timeout.** A relay agent that waited on a
  `run_in_background` notice sat idle for about 70 minutes after its command exited.
- **No command starts with `cd`.** Use absolute paths for every file argument, `git -C`,
  `--manifest-path`, and `just --justfile … --working-directory …`. A `just` recipe may `cd` inside
  itself, as `build-contracts` does. A plain `cargo test -p …` runs from the checkout.
- **The toolchain is already installed on this machine:** avm 1.2.0, anchor-cli 1.2.0, Agave 4.2.2
  under `~/.local/share/solana/install/releases/4.2.2`, and platform-tools v1.57. On another
  machine, install avm with `cargo install --git https://github.com/otter-sec/anchor --tag v1.2.0
  avm --locked`, then run `avm install 1.2.0`. The first `just build-program` installs Agave 4.2.2.
- **A commit subject runs to about 70 characters, with no `feat:` or `fix:` prefix.** Every commit
  message ends with the session's attribution lines, as a last `-m`. No commit message carries a
  closing keyword.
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
  - `pub const altcanton_validation::batch::BROADCAST: &str = ""` and `pub type Salt = [u8; 32]`
  - `pub struct Delivered { pub broadcasts_before: u32, pub recipients: Vec<String>, pub payload: Vec<u8> }`
  - `pub struct DeliveryProof { pub salt: Salt, pub envelopes: Vec<Delivered>, pub siblings: Vec<Hash> }`
  - `pub enum BatchError { EmptyMember, DuplicateMember { member: String }, SaltCount { leaves: usize, salts: usize }, EmptyRecipient { envelope: u32 }, UnknownRecipient { envelope: u32, recipient: String } }`
  - `pub enum ProofError { NotAMember { recipient: String }, RootMismatch, WrongPathLength, OutOfOrder, NotAddressed { index: u32 }, BeyondBroadcasts { count: u32, broadcasts: u32 } }`
  - `impl Members { pub fn new<S: Into<String>>(ids: impl IntoIterator<Item = S>) -> Result<Members, BatchError>; pub fn leaf_count(&self) -> usize; pub fn position_of(&self, key: &str) -> Option<usize> }`
  - `impl Batch { pub fn new<'a>(members: &Members, salts: &[Salt], envelopes: impl IntoIterator<Item = (&'a [String], &'a [u8])>) -> Result<Batch, BatchError>; pub fn root(&self) -> Hash; pub fn prove(&self, key: &str) -> Option<DeliveryProof> }`
  - `pub fn verify(root: &Hash, members: &Members, key: &str, proof: &DeliveryProof) -> Result<Vec<Delivered>, ProofError>`
  - `pub fn interleave(own: &[Delivered], broadcasts: &[Delivered]) -> Result<Vec<Delivered>, ProofError>`
  - `ParticipantConfig::parse` refuses `--id ""` and `--mediator ""`; `SyncConfig::parse` refuses `--mediator ""`.

**`Batch::new` takes pairs of slices, not `altcanton_proto::Envelope`.** `altcanton-proto` depends
on `altcanton-validation`, so the reverse edge would be a cycle. Branch three converts with
`envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice()))`.

**`batch.rs` draws no randomness.** The caller passes the salts, so the module stays deterministic
and its tests fix every salt.

- [ ] **Add the three separators to `hash.rs`.** After `const ROOT_DS: &[u8] = b"altcanton-root-v1";`
  at line 26, insert:

```rust
// The batch commitment's three, which `batch.rs` uses. They live here beside the other seven so
// that one test checks all ten against each other.
pub(crate) const BATCH_LEAF_DS: &[u8] = b"altcanton-batch-leaf-v1";
pub(crate) const BATCH_NODE_DS: &[u8] = b"altcanton-batch-node-v1";
pub(crate) const BATCH_DS: &[u8] = b"altcanton-batch-v1";
```

- [ ] **Open `hash_with` to the crate.** Replace `fn hash_with(ds: &[u8], body: &[u8]) -> Hash {`
  with `pub(crate) fn hash_with(ds: &[u8], body: &[u8]) -> Hash {`.

- [ ] **Add the three to the prefix test.** In `no_domain_separator_is_a_prefix_of_another`, replace
  `            ("root", ROOT_DS)];` with:

```rust
            ("root", ROOT_DS), ("batch-leaf", BATCH_LEAF_DS), ("batch-node", BATCH_NODE_DS),
            ("batch", BATCH_DS)];
```

- [ ] **Register the module.** In `crates/altcanton-validation/src/lib.rs`, insert `pub mod batch;`
  after `pub mod authorization;`.

- [ ] **Write `batch.rs`, with its tests** — measured. The shared fixture carries a two-recipient
  envelope listed out of order, two broadcasts, a member with two envelopes, non-zero
  broadcasts-before counts, and a member with no envelopes. Ten tests build their own batch or their
  own delivered lists, and each says why.

```rust
//! The batch commitment of the Solana ordering design: one Merkle leaf per member.
//!
//! A chain orders a 32-byte root and a relay delivers the payloads. A member checks what the relay
//! hands it against that root, so the relay can withhold a batch but cannot alter one.
//!
//! **Every configured member has a leaf in every batch, at a position its id fixes.** A member
//! with no envelopes gets an empty leaf, so no proof of absence exists, and every verifier derives
//! a leaf's position and the tree's size from its own member list. A proof therefore reveals
//! nothing about how many recipients a batch has, and it cannot claim another position or shape.
//!
//! **Each leaf hashes a random salt**, which the submitter chooses and only that leaf's member
//! receives. A sibling hash in a proof then says nothing about the leaf behind it, even for an
//! empty leaf whose id is public. The broadcast leaf's salt reaches every member, because every
//! member checks that leaf.
//!
//! **An envelope records how many broadcasts precede it, not its place in the batch.** A global
//! position would tell every member how many envelopes the batch holds. The broadcasts-before count
//! is enough to rebuild a member's own envelopes interleaved with the broadcasts, which is all a
//! member receives, and it says nothing about any other member's envelopes.

use crate::hash::{hash_with, Hash, BATCH_DS, BATCH_LEAF_DS, BATCH_NODE_DS};
use altcanton_model::canon::{put_bytes, put_str, put_u32};

/// The broadcast leaf's key. An envelope with no recipients is a broadcast, as `SequencedMessage`
/// already defines it, and every broadcast envelope sits in this leaf.
pub const BROADCAST: &str = "";

/// A leaf's salt. The submitter draws one per leaf, per batch.
pub type Salt = [u8; 32];

/// One envelope as a member receives it. `broadcasts_before` is the number of broadcast envelopes
/// that precede it in the batch; a broadcast's own is its index among the broadcasts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivered {
    pub broadcasts_before: u32,
    pub recipients: Vec<String>,
    pub payload: Vec<u8>,
}

/// What a relay returns for one member's leaf. The member's own id and member list supply the
/// position, so the proof carries none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryProof {
    pub salt: Salt,
    pub envelopes: Vec<Delivered>,
    pub siblings: Vec<Hash>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BatchError {
    #[error("the member list names the empty id, which the broadcast leaf reserves")]
    EmptyMember,
    #[error("the member list names {member} twice")]
    DuplicateMember { member: String },
    #[error("a batch over {leaves} leaves needs {leaves} salts, and {salts} were given")]
    SaltCount { leaves: usize, salts: usize },
    #[error("envelope {envelope} names the empty recipient, which the broadcast leaf reserves")]
    EmptyRecipient { envelope: u32 },
    #[error("envelope {envelope} names {recipient}, who is not a member")]
    UnknownRecipient { envelope: u32, recipient: String },
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProofError {
    #[error("{recipient} is not a member, so no leaf of this batch is theirs")]
    NotAMember { recipient: String },
    #[error("the proof does not hash to the ordered root")]
    RootMismatch,
    #[error("the proof's sibling count does not fit this member list's tree")]
    WrongPathLength,
    #[error("the delivered envelopes' broadcasts-before counts are not in batch order")]
    OutOfOrder,
    #[error("delivered envelope {index} is not addressed to this leaf's member")]
    NotAddressed { index: u32 },
    #[error("an envelope counts {count} broadcasts before it, and the broadcast leaf holds {broadcasts}")]
    BeyondBroadcasts { count: u32, broadcasts: u32 },
}

/// The configured members, sorted, with the broadcast key first. The root commits to the whole
/// list, so a node holding any other list fails every delivery rather than accepting one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Members {
    leaves: Vec<String>,
}

impl Members {
    pub fn new<S: Into<String>>(ids: impl IntoIterator<Item = S>) -> Result<Members, BatchError> {
        let mut sorted: Vec<String> = ids.into_iter().map(Into::into).collect();
        sorted.sort();
        for pair in sorted.windows(2) {
            if pair[0] == pair[1] { return Err(BatchError::DuplicateMember { member: pair[0].clone() }); }
        }
        if sorted.first().is_some_and(|m| m == BROADCAST) { return Err(BatchError::EmptyMember); }
        let mut leaves = vec![BROADCAST.to_string()];
        leaves.extend(sorted);
        Ok(Members { leaves })
    }

    /// The number of leaves: every member, plus the broadcast leaf.
    pub fn leaf_count(&self) -> usize { self.leaves.len() }

    /// A key's leaf position. The broadcast key sorts before every member id, so it is always 0.
    pub fn position_of(&self, key: &str) -> Option<usize> {
        self.leaves.binary_search_by(|l| l.as_str().cmp(key)).ok()
    }
}

/// A batch's leaves and every level of its tree, built once so each proof is a lookup.
pub struct Batch {
    members: Members,
    leaves: Vec<(Salt, Vec<Delivered>)>,
    levels: Vec<Vec<Hash>>,
}

impl Batch {
    /// `salts` holds one salt per leaf, in `members`' leaf order. `envelopes` are in batch order,
    /// each as its recipient list and its payload.
    pub fn new<'a>(
        members: &Members,
        salts: &[Salt],
        envelopes: impl IntoIterator<Item = (&'a [String], &'a [u8])>,
    ) -> Result<Batch, BatchError> {
        if salts.len() != members.leaf_count() {
            return Err(BatchError::SaltCount { leaves: members.leaf_count(), salts: salts.len() });
        }
        let mut leaves: Vec<(Salt, Vec<Delivered>)> = salts.iter().map(|s| (*s, Vec::new())).collect();
        let mut broadcasts = 0u32;
        for (i, (recipients, payload)) in envelopes.into_iter().enumerate() {
            let envelope = i as u32;
            let delivered = Delivered { broadcasts_before: broadcasts, recipients: recipients.to_vec(),
                payload: payload.to_vec() };
            if recipients.is_empty() {
                leaves[0].1.push(delivered);
                broadcasts += 1;
                continue;
            }
            for (j, r) in recipients.iter().enumerate() {
                if r.is_empty() { return Err(BatchError::EmptyRecipient { envelope }); }
                let at = members.position_of(r)
                    .ok_or_else(|| BatchError::UnknownRecipient { envelope, recipient: r.clone() })?;
                // A recipient named twice in one envelope receives it once.
                if !recipients[..j].contains(r) {
                    leaves[at].1.push(delivered.clone());
                }
            }
        }
        let mut levels = vec![leaves.iter().zip(&members.leaves)
            .map(|((salt, env), key)| leaf_hash(key, salt, env)).collect::<Vec<_>>()];
        while levels.last().unwrap().len() > 1 {
            let next = levels.last().unwrap().chunks(2)
                .map(|pair| match pair { [l, r] => node_hash(l, r), [one] => *one, _ => unreachable!() })
                .collect();
            levels.push(next);
        }
        Ok(Batch { members: members.clone(), leaves, levels })
    }

    pub fn root(&self) -> Hash {
        root_hash(&self.members, self.levels.last().unwrap()[0])
    }

    /// The proof for one key's leaf, or `None` for a key that is not a member.
    pub fn prove(&self, key: &str) -> Option<DeliveryProof> {
        let i = self.members.position_of(key)?;
        let (salt, envelopes) = &self.leaves[i];
        Some(DeliveryProof { salt: *salt, envelopes: envelopes.clone(), siblings: self.siblings(i) })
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

/// The envelopes `proof` delivers to `key`, once they are proven against `root`. An empty leaf
/// delivers none.
pub fn verify(root: &Hash, members: &Members, key: &str, proof: &DeliveryProof)
    -> Result<Vec<Delivered>, ProofError>
{
    let index = members.position_of(key)
        .ok_or_else(|| ProofError::NotAMember { recipient: key.to_string() })?;
    if key == BROADCAST {
        // The broadcast leaf counts its own envelopes: the n-th has n broadcasts before it.
        for (i, e) in proof.envelopes.iter().enumerate() {
            if e.broadcasts_before != i as u32 { return Err(ProofError::OutOfOrder); }
        }
    } else {
        for pair in proof.envelopes.windows(2) {
            if pair[0].broadcasts_before > pair[1].broadcasts_before { return Err(ProofError::OutOfOrder); }
        }
    }
    for (i, e) in proof.envelopes.iter().enumerate() {
        let addressed = if key == BROADCAST { e.recipients.is_empty() }
            else { e.recipients.iter().any(|r| r == key) };
        if !addressed { return Err(ProofError::NotAddressed { index: i as u32 }); }
    }
    let tree = fold(leaf_hash(key, &proof.salt, &proof.envelopes), index, members.leaf_count(),
        &proof.siblings)?;
    if root_hash(members, tree) != *root { return Err(ProofError::RootMismatch); }
    Ok(proof.envelopes.clone())
}

/// A member's envelopes merged with the broadcasts, in the order the batch holds them, which is the
/// order the in-memory sequencer delivers today. Pass each list after `verify` has accepted it.
///
/// **An own envelope with count `k` comes before broadcast `k`.** It had exactly `k` broadcasts
/// before it, so broadcast `k` was not one of them. The mediator's verdict batch is this tie: each
/// verdict counts 0 and the settlement notice is broadcast 0, and the sequencer delivers the verdict
/// first. `run.rs` handles the other order too (issue #120's test), so the rule is about delivering
/// what the sequencer delivers, not about a consumer that needs it.
///
/// `verify` checks one leaf at a time, so only here can a count above the broadcast leaf's length
/// be seen. A submitter colluding with the relay could order such a leaf.
pub fn interleave(own: &[Delivered], broadcasts: &[Delivered]) -> Result<Vec<Delivered>, ProofError> {
    let mut out = Vec::with_capacity(own.len() + broadcasts.len());
    let mut mine = own.iter().peekable();
    for (k, broadcast) in broadcasts.iter().enumerate() {
        while let Some(e) = mine.next_if(|e| e.broadcasts_before as usize <= k) { out.push(e.clone()); }
        out.push(broadcast.clone());
    }
    for e in mine {
        if e.broadcasts_before as usize > broadcasts.len() {
            return Err(ProofError::BeyondBroadcasts { count: e.broadcasts_before,
                broadcasts: broadcasts.len() as u32 });
        }
        out.push(e.clone());
    }
    Ok(out)
}

/// The tree hash a leaf reaches along its path. The index and the leaf count fix each step's
/// direction, and the verifier supplies both.
fn fold(leaf: Hash, index: usize, leaf_count: usize, siblings: &[Hash]) -> Result<Hash, ProofError> {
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

/// The key, then the salt, then the envelopes. The salt is fixed-width, so it needs no prefix.
fn leaf_hash(key: &str, salt: &Salt, envelopes: &[Delivered]) -> Hash {
    let mut out = Vec::new();
    // Accept: no test pins the key. The root commits to the member list, and the verifier derives
    // the position from that list, so a leaf is already bound to one member; the key is defence.
    put_str(&mut out, key);
    out.extend_from_slice(salt);
    // Accept: no test pins this count. The recipient count below makes each record
    // self-delimiting, so this one is defence, the disposition `hash.rs` gives
    // `root_hash_from_parts`'s count.
    put_u32(&mut out, envelopes.len() as u32);
    for e in envelopes {
        put_u32(&mut out, e.broadcasts_before);
        // Load-bearing: without it, one leaf's bytes re-split into other envelopes, and
        // `a_re_split_of_one_leafs_bytes_fails_the_root` pins it.
        put_u32(&mut out, e.recipients.len() as u32);
        for r in &e.recipients { put_str(&mut out, r); }
        put_bytes(&mut out, &e.payload);
    }
    hash_with(BATCH_LEAF_DS, &out)
}

fn node_hash(left: &Hash, right: &Hash) -> Hash {
    let mut out = Vec::new();
    put_bytes(&mut out, &left.0);
    put_bytes(&mut out, &right.0);
    hash_with(BATCH_NODE_DS, &out)
}

/// The root commits to every leaf's key, so a verifier holding any other member list rejects the
/// proof, even one whose own position and leaf count agree. `a_proof_from_another_member_list_fails`
/// pins it.
fn root_hash(members: &Members, tree: Hash) -> Hash {
    let mut out = Vec::new();
    // Accept: no test pins this count. The design has the root commit to the leaf count, and the
    // key list the verifier supplies already fixes it.
    put_u32(&mut out, members.leaves.len() as u32);
    for key in &members.leaves { put_str(&mut out, key); }
    put_bytes(&mut out, &tree.0);
    hash_with(BATCH_DS, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

    /// Four members and the broadcast leaf make five leaves, so the last one is promoted.
    fn members() -> Members { Members::new(["p3", "p1", "p4", "p2"]).unwrap() }

    /// A distinct, non-zero salt per leaf, so no salt equals what a dropped salt would read as.
    fn salts(n: usize) -> Vec<Salt> { (0..n).map(|i| [i as u8 + 1; 32]).collect() }

    /// The shared fixture: an envelope with two recipients listed out of order, two broadcasts, a
    /// member with two envelopes, non-zero broadcasts-before counts, and `p4`, a member with no
    /// envelopes. Ten tests build their own batch or their own delivered lists, and each says why.
    fn fixture() -> Vec<(Vec<String>, Vec<u8>)> {
        vec![
            (s(&["p2", "p1"]), b"to p1 and p2".to_vec()),
            (s(&[]), b"broadcast one".to_vec()),
            (s(&["p1"]), b"to p1".to_vec()),
            (s(&["p3"]), b"to p3".to_vec()),
            (s(&[]), b"broadcast two".to_vec()),
        ]
    }

    fn batch_of(m: &Members, envelopes: &[(Vec<String>, Vec<u8>)]) -> Batch {
        Batch::new(m, &salts(m.leaf_count()), envelopes.iter().map(|(r, p)| (r.as_slice(), p.as_slice())))
            .unwrap()
    }

    fn before(delivered: &[Delivered]) -> Vec<u32> { delivered.iter().map(|d| d.broadcasts_before).collect() }

    fn proof(b: &Batch, key: &str) -> DeliveryProof { b.prove(key).unwrap() }

    #[test]
    fn each_member_receives_exactly_its_envelopes_in_batch_order() {
        let m = members();
        let b = batch_of(&m, &fixture());
        let root = b.root();
        assert_eq!(before(&verify(&root, &m, "p1", &proof(&b, "p1")).unwrap()), vec![0, 1]);
        assert_eq!(before(&verify(&root, &m, "p2", &proof(&b, "p2")).unwrap()), vec![0]);
        assert_eq!(before(&verify(&root, &m, "p3", &proof(&b, "p3")).unwrap()), vec![1]);
        assert_eq!(verify(&root, &m, "p4", &proof(&b, "p4")), Ok(vec![]));
        let broadcast = verify(&root, &m, BROADCAST, &proof(&b, BROADCAST)).unwrap();
        assert_eq!(before(&broadcast), vec![0, 1]);
        assert_eq!(broadcast[1].payload, b"broadcast two".to_vec());
        let p1 = verify(&root, &m, "p1", &proof(&b, "p1")).unwrap();
        assert_eq!(p1[0].recipients, s(&["p2", "p1"]));
        assert_eq!(p1[1].payload, b"to p1".to_vec());
    }

    /// Its own shape: no envelope at all, so every leaf is empty.
    #[test]
    fn an_empty_batch_proves_an_empty_leaf_for_every_member() {
        let m = members();
        let b = batch_of(&m, &[]);
        for key in [BROADCAST, "p1", "p2", "p3", "p4"] {
            assert_eq!(verify(&b.root(), &m, key, &proof(&b, key)), Ok(vec![]));
        }
        assert_ne!(b.root(), batch_of(&m, &fixture()).root());
    }

    /// Its own shape: one envelope naming one member twice.
    #[test]
    fn a_recipient_named_twice_in_one_envelope_receives_it_once() {
        let m = members();
        let b = batch_of(&m, &[(s(&["p1", "p1"]), b"x".to_vec())]);
        assert_eq!(before(&verify(&b.root(), &m, "p1", &proof(&b, "p1")).unwrap()), vec![0]);
    }

    #[test]
    fn a_member_list_naming_the_broadcast_key_or_a_member_twice_is_refused() {
        assert_eq!(Members::new(["p1", ""]), Err(BatchError::EmptyMember));
        assert_eq!(Members::new(["p2", "p1", "p2"]), Err(BatchError::DuplicateMember { member: "p2".into() }));
    }

    /// Its own shape: no envelope, because the salt count is checked before any envelope is read.
    #[test]
    fn a_batch_with_the_wrong_number_of_salts_is_refused() {
        let m = members();
        let err = Batch::new(&m, &salts(4), std::iter::empty()).err();
        assert_eq!(err, Some(BatchError::SaltCount { leaves: 5, salts: 4 }));
    }

    /// Its own shape: the fixture names no empty recipient, so this batch adds one.
    #[test]
    fn an_envelope_naming_the_broadcast_key_is_refused() {
        let m = members();
        let envelopes = [(s(&["p1"]), b"x".to_vec()), (s(&["p2", ""]), b"y".to_vec())];
        let err = Batch::new(&m, &salts(5), envelopes.iter().map(|(r, p)| (r.as_slice(), p.as_slice()))).err();
        assert_eq!(err, Some(BatchError::EmptyRecipient { envelope: 1 }));
    }

    /// Its own shape: the fixture names no stranger, so this batch adds one.
    #[test]
    fn an_envelope_naming_a_stranger_is_refused() {
        let m = members();
        let envelopes = [(s(&["p1"]), b"x".to_vec()), (s(&["p9"]), b"y".to_vec())];
        let err = Batch::new(&m, &salts(5), envelopes.iter().map(|(r, p)| (r.as_slice(), p.as_slice()))).err();
        assert_eq!(err, Some(BatchError::UnknownRecipient { envelope: 1, recipient: "p9".into() }));
    }

    #[test]
    fn a_stranger_gets_no_proof_and_verifies_none() {
        let m = members();
        let b = batch_of(&m, &fixture());
        assert_eq!(b.prove("p9"), None);
        assert_eq!(verify(&b.root(), &m, "p9", &proof(&b, "p1")),
            Err(ProofError::NotAMember { recipient: "p9".into() }));
    }

    #[test]
    fn a_changed_payload_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes[1].payload = b"to p1, altered".to_vec();
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    /// The change keeps the leaf's counts non-decreasing, so the order check cannot be what catches it.
    #[test]
    fn a_changed_broadcasts_before_count_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes[1].broadcasts_before = 2;
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    #[test]
    fn a_dropped_envelope_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes.pop();
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    /// The replacement keeps the list's length, so the count before the names cannot be what
    /// catches it.
    #[test]
    fn a_changed_recipient_list_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes[0].recipients = s(&["p3", "p1"]);
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    #[test]
    fn a_changed_salt_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.salt = [0u8; 32];
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    /// `p2`'s only envelope also names `p1`, so it passes the addressing check for `p1`. The
    /// position `p1`'s member list gives it is what the moved leaf fails against.
    #[test]
    fn another_members_proof_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        assert_eq!(verify(&b.root(), &m, "p1", &proof(&b, "p2")), Err(ProofError::RootMismatch));
    }

    /// Without the recipient count, `{0, [p1, x], y}` then `{0, [p1], "w"}` and `{0, [p1], "x"}`
    /// then `{10, [p1], tail}` write the same bytes, with the same envelope count. The first field of
    /// each is its broadcasts-before count. `y` is chosen to
    /// read as a second recipient and a length prefix that swallows the honest second envelope.
    #[test]
    fn a_re_split_of_one_leafs_bytes_fails_the_root() {
        let m = Members::new(["p1", "x"]).unwrap();
        let y = vec![0, 0, 0, 2, b'p', b'1', 0, 0, 0, 15];
        let b = batch_of(&m, &[(s(&["p1", "x"]), y), (s(&["p1"]), b"w".to_vec())]);
        let mut p = proof(&b, "p1");
        let tail = vec![0, 0, 0, 0, 0, 0, 0, 2, b'p', b'1', 0, 0, 0, 1, b'w'];
        p.envelopes = vec![
            Delivered { broadcasts_before: 0, recipients: s(&["p1"]), payload: b"x".to_vec() },
            Delivered { broadcasts_before: 10, recipients: s(&["p1"]), payload: tail },
        ];
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    #[test]
    fn a_members_envelopes_out_of_batch_order_are_refused() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes.swap(0, 1);
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::OutOfOrder));
    }

    /// The broadcast leaf's counts must be exactly 0, 1, 2 and so on. `[0, 2]` is still increasing,
    /// so only the exact rule catches it.
    #[test]
    fn a_broadcast_leaf_that_skips_a_count_is_refused() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, BROADCAST);
        p.envelopes[1].broadcasts_before = 2;
        assert_eq!(verify(&b.root(), &m, BROADCAST, &p), Err(ProofError::OutOfOrder));
    }

    #[test]
    fn an_envelope_not_addressed_to_the_member_is_refused() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes[1].recipients = s(&["p3"]);
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::NotAddressed { index: 1 }));
    }

    /// The broadcast leaf is the other half of the addressing rule: it holds only envelopes with
    /// no recipients.
    #[test]
    fn an_addressed_envelope_in_the_broadcast_leaf_is_refused() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, BROADCAST);
        p.envelopes[0].recipients = s(&["p1"]);
        assert_eq!(verify(&b.root(), &m, BROADCAST, &p), Err(ProofError::NotAddressed { index: 0 }));
    }

    #[test]
    fn a_path_with_a_sibling_too_many_or_too_few_is_refused() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        let extra = p.siblings[0];
        p.siblings.push(extra);
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::WrongPathLength));
        p.siblings.truncate(1);
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::WrongPathLength));
    }

    /// A proof built over one member list does not verify against another. The longer list keeps
    /// `p1`'s path, and the same-length list keeps `p1`'s position and the leaf count, so only the
    /// root's commitment to the keys refuses either.
    #[test]
    fn a_proof_from_another_member_list_fails() {
        let m = members();
        let b = batch_of(&m, &fixture());
        let wider = Members::new(["p1", "p2", "p3", "p4", "p5"]).unwrap();
        assert_eq!(verify(&b.root(), &wider, "p1", &proof(&b, "p1")), Err(ProofError::RootMismatch));
        let renamed = Members::new(["p1", "p2", "p3", "p5"]).unwrap();
        assert_eq!(verify(&b.root(), &renamed, "p1", &proof(&b, "p1")), Err(ProofError::RootMismatch));
    }

    /// Five leaves: `p4` at index 4 has no partner at the first two levels.
    #[test]
    fn the_promoted_leaf_proves_with_one_sibling() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let p = proof(&b, "p4");
        assert_eq!(p.siblings.len(), 1);
        assert_eq!(verify(&b.root(), &m, "p4", &p), Ok(vec![]));
    }

    /// What the in-memory sequencer's `addressed_to` delivers to `key`: the batch's envelopes that
    /// name it or name nobody, in batch order.
    fn addressed_to(envelopes: &[(Vec<String>, Vec<u8>)], key: &str) -> Vec<Vec<u8>> {
        envelopes.iter().filter(|(r, _)| r.is_empty() || r.iter().any(|x| x == key))
            .map(|(_, p)| p.clone()).collect()
    }

    fn merged(b: &Batch, m: &Members, key: &str) -> Vec<Vec<u8>> {
        let own = verify(&b.root(), m, key, &proof(b, key)).unwrap();
        let broadcasts = verify(&b.root(), m, BROADCAST, &proof(b, BROADCAST)).unwrap();
        interleave(&own, &broadcasts).unwrap().into_iter().map(|d| d.payload).collect()
    }

    /// Every member's merge reproduces the sequencer's order, for the fixture and for a batch with no
    /// broadcast at all. `p1`, `p2` and `p3` each hold a tie in the fixture: an own envelope counting
    /// as many broadcasts as a broadcast's index. The second batch is every envelope past the last
    /// broadcast, which is the shape of a confirmation request.
    #[test]
    fn interleave_reproduces_the_order_the_sequencer_delivers() {
        let m = members();
        let no_broadcast = vec![(s(&["p1"]), b"view one".to_vec()), (s(&["p2", "p1"]), b"view two".to_vec())];
        for envelopes in [fixture(), no_broadcast] {
            let b = batch_of(&m, &envelopes);
            for key in ["p1", "p2", "p3", "p4"] {
                assert_eq!(merged(&b, &m, key), addressed_to(&envelopes, key), "{key}");
            }
        }
    }

    /// Its own shape: the mediator's verdict batch, one verdict per participant and then the
    /// settlement notice. The sequencer delivers each participant its verdict before the notice.
    #[test]
    fn a_verdict_precedes_the_notice_that_follows_it() {
        let m = Members::new(["p1", "p2"]).unwrap();
        let envelopes = vec![(s(&["p1"]), b"verdict for p1".to_vec()), (s(&["p2"]), b"verdict for p2".to_vec()),
            (s(&[]), b"notice".to_vec())];
        let b = batch_of(&m, &envelopes);
        assert_eq!(merged(&b, &m, "p1"), vec![b"verdict for p1".to_vec(), b"notice".to_vec()]);
    }

    /// Its own lists: no batch can produce this count, so the test builds the delivered lists
    /// directly, as a colluding submitter and relay could.
    #[test]
    fn a_count_beyond_the_broadcasts_is_refused() {
        let own = vec![Delivered { broadcasts_before: 3, recipients: s(&["p1"]), payload: b"x".to_vec() }];
        let broadcasts: Vec<Delivered> = (0..2)
            .map(|i| Delivered { broadcasts_before: i, recipients: vec![], payload: b"b".to_vec() }).collect();
        assert_eq!(interleave(&own, &broadcasts), Err(ProofError::BeyondBroadcasts { count: 3, broadcasts: 2 }));
    }

    /// Its own lists: an own envelope counting every broadcast goes after the last one, and with no
    /// broadcast at all the own envelopes come back unchanged. Both run through the loop after the
    /// broadcasts, which the batches above never reach with a count equal to the broadcast length.
    #[test]
    fn an_envelope_after_the_last_broadcast_is_placed_last() {
        let d = |count: u32, payload: &[u8], recipients: &[&str]| Delivered { broadcasts_before: count,
            recipients: s(recipients), payload: payload.to_vec() };
        let broadcasts = vec![d(0, b"b0", &[]), d(1, b"b1", &[])];
        let own = vec![d(1, b"middle", &["p1"]), d(2, b"last", &["p1"])];
        let order: Vec<Vec<u8>> = interleave(&own, &broadcasts).unwrap().into_iter().map(|e| e.payload).collect();
        assert_eq!(order, vec![b"b0".to_vec(), b"middle".to_vec(), b"b1".to_vec(), b"last".to_vec()]);
        let alone = vec![d(0, b"one", &["p1"]), d(0, b"two", &["p1"])];
        assert_eq!(interleave(&alone, &[]), Ok(alone.clone()));
    }

    /// The leak the salt closes. `p2`'s first sibling is `p3`'s leaf, and `p3` has no envelope in
    /// this batch. Without the salt, `p2` could compute that empty leaf's hash from the public id
    /// alone and learn that `p3` received nothing.
    #[test]
    fn an_empty_leaf_cannot_be_recognised_without_its_salt() {
        let m = Members::new(["p1", "p2", "p3"]).unwrap();
        let b = batch_of(&m, &[(s(&["p1", "p2"]), b"x".to_vec())]);
        let p = proof(&b, "p2");
        let guessed = leaf_hash("p3", &[0u8; 32], &[]);
        assert_ne!(p.siblings[0], guessed);
    }
}
```

- [ ] **Run it, watch it pass.**

```sh
cargo test -p altcanton-validation --lib -- batch:: hash::
```

  Expect `test result: ok. 48 passed; 0 failed` with `54 filtered out`: 27 batch tests and 21 hash
  tests.

- [ ] **Fail each test by sabotage** — measured. Stage the three files first:
  `git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/crates/altcanton-validation/src/batch.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-validation/src/hash.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-validation/src/lib.rs`.
  For each row, make the edit, run the command above, read exactly the red tests the row names,
  and restore the file.

| Sabotage | Red |
|---|---|
| `leaf_hash` replaces `out.extend_from_slice(salt);` with `let _ = salt;` | `a_changed_salt_fails_the_root`, `an_empty_leaf_cannot_be_recognised_without_its_salt` |
| `leaf_hash` drops `put_u32(&mut out, e.broadcasts_before);` | `a_changed_broadcasts_before_count_fails_the_root` |
| `leaf_hash` drops `put_bytes(&mut out, &e.payload);` | `a_changed_payload_fails_the_root` |
| `leaf_hash` drops the `for r in &e.recipients` line | `a_changed_recipient_list_fails_the_root` |
| `leaf_hash` drops `put_u32(&mut out, e.recipients.len() as u32);` | `a_re_split_of_one_leafs_bytes_fails_the_root` |
| `root_hash` drops `for key in &members.leaves { put_str(&mut out, key); }` | `a_proof_from_another_member_list_fails` |
| `fold`'s odd-index arm hashes `node_hash(&h, sibling)` instead | `a_recipient_named_twice_in_one_envelope_receives_it_once`, `an_empty_batch_proves_an_empty_leaf_for_every_member`, `each_member_receives_exactly_its_envelopes_in_batch_order`, `the_promoted_leaf_proves_with_one_sibling` |
| The odd node is `node_hash(one, one)` instead of `*one` | `an_empty_batch_proves_an_empty_leaf_for_every_member`, `each_member_receives_exactly_its_envelopes_in_batch_order`, `the_promoted_leaf_proves_with_one_sibling` |
| `verify` drops the member leaf's `OutOfOrder` check | `a_members_envelopes_out_of_batch_order_are_refused` |
| `verify` drops the broadcast leaf's `OutOfOrder` check | `a_broadcast_leaf_that_skips_a_count_is_refused` |
| `verify` drops the `NotAddressed` check | `an_addressed_envelope_in_the_broadcast_leaf_is_refused`, `an_envelope_not_addressed_to_the_member_is_refused` |
| `verify` takes `members.position_of(key).unwrap_or(0)` | `a_stranger_gets_no_proof_and_verifies_none` |
| `fold` drops the trailing `WrongPathLength` check | `a_path_with_a_sibling_too_many_or_too_few_is_refused` |
| `Batch::new` drops the `SaltCount` check | `a_batch_with_the_wrong_number_of_salts_is_refused` |
| `Batch::new` drops `broadcasts += 1;` | `a_members_envelopes_out_of_batch_order_are_refused`, `an_addressed_envelope_in_the_broadcast_leaf_is_refused`, `each_member_receives_exactly_its_envelopes_in_batch_order` |
| `Batch::new` drops the `EmptyRecipient` check | `an_envelope_naming_the_broadcast_key_is_refused` |
| `Batch::new` skips a stranger with `let Some(at) = members.position_of(r) else { continue };` | `an_envelope_naming_a_stranger_is_refused` |
| `Batch::new` pushes a duplicate recipient's envelope twice | `a_recipient_named_twice_in_one_envelope_receives_it_once` |
| `Members::new` drops the `EmptyMember` check | `a_member_list_naming_the_broadcast_key_or_a_member_twice_is_refused` |
| `Members::new` drops the `DuplicateMember` check | `a_member_list_naming_the_broadcast_key_or_a_member_twice_is_refused` |
| `interleave` takes own envelopes while `(e.broadcasts_before as usize) < k` instead of `<= k` | `a_verdict_precedes_the_notice_that_follows_it`, `an_envelope_after_the_last_broadcast_is_placed_last`, `interleave_reproduces_the_order_the_sequencer_delivers` |
| `interleave` deletes its `for (k, broadcast)` loop and pushes every broadcast after the tail loop, with `out.extend(broadcasts.iter().cloned());` before `Ok(out)` | `an_envelope_after_the_last_broadcast_is_placed_last`, `interleave_reproduces_the_order_the_sequencer_delivers` |
| `interleave`'s tail loop drops `out.push(e.clone());` | `an_envelope_after_the_last_broadcast_is_placed_last`, `interleave_reproduces_the_order_the_sequencer_delivers` |
| `interleave`'s refusal compares `>=` instead of `>` | `an_envelope_after_the_last_broadcast_is_placed_last`, `interleave_reproduces_the_order_the_sequencer_delivers` |
| `interleave` never refuses: the comparison becomes `> usize::MAX - 1` | `a_count_beyond_the_broadcasts_is_refused` |
| In `hash.rs`, `BATCH_DS` becomes `b"altcanton-batch-"` | `no_domain_separator_is_a_prefix_of_another` |
| `leaf_hash` replaces `put_str(&mut out, key);` with `let _ = key;` | **none — accept, see below** |
| `leaf_hash` drops `put_u32(&mut out, envelopes.len() as u32);` | **none — accept, see below** |
| `root_hash` drops `put_u32(&mut out, members.leaves.len() as u32);` | **none — accept, see below** |

  **Three sabotages leave every test green, and `batch.rs` says so beside each line.** The root
  commits to the member list and a verifier derives each position from it, so the leaf's key is
  defence. The recipient count makes each record self-delimiting, so the envelope count is defence.
  The member keys fix the leaf count, so the root's count is defence. **Two tests pin no single
  line:** `another_members_proof_fails_the_root` and `a_dropped_envelope_fails_the_root`. Each
  fails only when two independent bindings break together.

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
  so the ten constants in `hash.rs` are the whole guarantee.
```

  In the crate table's `altcanton-validation` row, replace

```markdown
and `reason` (§7.2's closed reason-code set).
```

  with

```markdown
`reason` (§7.2's closed reason-code set), and `batch` (the Solana ordering design's per-member Merkle commitment, with a salted leaf for every configured member, and its delivery proofs).
```

- [ ] **Update `CHANGELOG.md`.** Under `### Added`, after the `altcanton-chain` line, add:

```markdown
- The batch commitment (`altcanton-validation`): `batch::Batch` builds one salted Merkle leaf per configured member of a batch, empty or not, plus a broadcast leaf under the reserved key `""`, and `batch::verify` checks one member's envelopes against a root that commits to the member list. A proof carries no leaf position and no leaf count, a sibling hash reveals nothing about the leaf behind it, and an envelope records only how many broadcasts precede it. `batch::interleave` merges a member's envelopes with the broadcasts in the order the sequencer delivers them. Three new domain separators join `hash.rs`.
```

  Under `### Changed`, as its first line, add:

```markdown
- A participant refuses an empty `--id` or `--mediator`, and the synchronizer an empty `--mediator` (`altcanton-participant`, `altcanton-sync`). The batch commitment reserves the empty name for its broadcast leaf.
```

- [ ] **Check the tree.** `cargo check --workspace --all-targets` exits 0 with no warning, and the
  lint gate holds.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/crates/altcanton-validation/src/batch.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-validation/src/hash.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-validation/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-participant/src/config.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-participant/tests/config.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-sync/src/config.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-sync/tests/config.rs /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/CHANGELOG.md
git -C /Users/gyorgybalazsi/alt-canton commit -m "Add the per-member batch commitment and refuse empty node names"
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
  `order` that enforces no rule. The error enum is whole (decision 15).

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
# A recipe of its own: no other recipe runs this build, so no second silent fixture rewrite exists,
# and only this one needs avm's anchor-cli 1.2.0, Agave 4.2.2 and platform-tools v1.57. The `.so`
# is committed, because the build reproduces byte for byte (measured 2026-09-15).
#
# The PATH prefix is there because avm's `anchor` proxy calls `agave-install`, and a shell without
# Agave's bin directory fails the build. `--ignore-keys` silences a warning about the deploy keypair
# `anchor build` writes to `target/deploy`. Nothing deploys this program: a test loads the `.so`.
build-program:
    cd solana-programs/ordering && PATH="$HOME/.local/share/solana/install/active_release/bin:$PATH" anchor build --ignore-keys
    mkdir -p crates/altcanton-chain/tests/fixtures
    cp solana-programs/ordering/target/deploy/altcanton_ordering.so crates/altcanton-chain/tests/fixtures/altcanton_ordering.so
```

- [ ] **Add the lint line.** In the `lint` recipe, append a third command line:

```just
    cargo clippy --manifest-path solana-programs/ordering/Cargo.toml --workspace --all-targets -- -D warnings
```

  Then, after the comment line `# guests depend on and which the workspace line already lints.`,
  add:

```just
# The third line lints the Anchor programs. They are a workspace of their own, so the first line
# never reaches them.
```

- [ ] **Build it.**

```sh
just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-program
```

  The program gate holds: exit 0, no `warning:` line, and no `Updating program ids` line.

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
  package moves, and 267 others join. The guests' build graph is unchanged.

- [ ] **Write the harness and Task 2's seven tests** — measured.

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
/// Anchor's own `ConstraintSeeds`.
const CONSTRAINT_SEEDS: u32 = 2006;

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

/// `Initialize`'s seeds: a counter at any address but the relay's PDA is refused, even when that
/// address signs for its own creation.
#[test]
fn a_counter_created_away_from_its_address_is_refused() {
    let mut chain = Chain::new();
    let relay = Keypair::new();
    chain.svm.airdrop(&relay.pubkey(), 1_000_000_000).unwrap();
    let elsewhere = Keypair::new();
    let mut init = initialize_ix(&relay.pubkey(), &relay.pubkey());
    init.accounts[1] = AccountMeta::new(elsewhere.pubkey(), true);
    assert_eq!(custom(chain.send(&relay, &[init], &[&elsewhere])), (0, CONSTRAINT_SEEDS));
}

/// `Order`'s seeds: a byte-for-byte copy of the counter at another address is refused, so nobody
/// orders against a counter the program did not create.
#[test]
fn an_order_against_a_copied_counter_is_refused() {
    let mut chain = Chain::new();
    let copy = Keypair::new().pubkey();
    let account = chain.svm.get_account(&chain.counter).unwrap();
    chain.svm.set_account(copy, account).unwrap();
    let submitter = chain.submitter.insecure_clone();
    let root = [1u8; 32];
    let ixs = [receipt_ix(&chain.relay, &receipt_message(root, &submitter.pubkey())),
        order_ix(&submitter.pubkey(), &copy, root)];
    assert_eq!(custom(chain.send(&submitter, &ixs, &[])), (1, CONSTRAINT_SEEDS));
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

- [ ] **Run it, watch one test fail.** The recipe already copied the `.so`.

```sh
cargo test -p altcanton-chain --test program
```

  Expect `6 passed; 1 failed`. `only_the_relay_may_create_its_counter` fails on `Ok`, because the
  intruder's `initialize` succeeds for another relay's counter — measured on this program state.
  The signer test and the two `seeds` tests pass from the start, because Task 2's accounts structs
  already carry `Signer` and `seeds`. Their sabotage rows below show that each can fail.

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

- [ ] **Rebuild and run it, watch it pass.** Run the `build-program` command above, then the test
  command. Expect `7 passed`.

- [ ] **Cover the paths by sabotage** — measured. Record both fixture hashes first. After each edit,
  rebuild and run the tests. Then restore the edited file, rebuild, and compare the hashes.

| Sabotage | Red |
|---|---|
| `order` returns `Ok(counter.next)` after the increment | `the_counter_starts_at_zero_and_each_order_returns_its_sequence_little_endian` |
| In `solana-programs/ordering/programs/altcanton-ordering/Cargo.toml`, `anchor-lang` gains `features = ["init-if-needed"]`, and `init` becomes `init_if_needed` | `a_second_initialize_fails` |
| The payer's `address = relay @ …` constraint is removed | `only_the_relay_may_create_its_counter` |
| `Order`'s `submitter` becomes `UncheckedAccount<'info>`, with a `/// CHECK:` line | `an_order_its_submitter_did_not_sign_is_rejected` |
| `Order`'s counter account loses `seeds = [b"counter", counter.relay.as_ref()], bump = counter.bump` | `an_order_against_a_copied_counter_is_refused` |
| `Initialize`'s counter loses `seeds = [b"counter", relay.as_ref()], bump`, and `counter.bump = ctx.bumps.counter;` becomes `counter.bump = 0;` | every test that calls `Chain::new`, including `a_counter_created_away_from_its_address_is_refused`, because the harness's own `initialize` can no longer create the PDA |
| In `solana-programs/ordering/Anchor.toml`, the address's first character changes; no rebuild | `the_three_copies_of_the_program_address_agree` |

  The last four rows were measured on the final program, whose accounts structs are Task 2's. The
  `seeds` row for `Initialize` reddened 20 of 21 tests; only the address-agreement test survives it.

- [ ] **Measure reproducibility.** Hash the fixture, delete the build output, rebuild, hash again:

```sh
shasum -a 256 /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so
rm -rf /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/target
just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-program
shasum -a 256 /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so
```

  Read the `Compiling altcanton-ordering v` line first, which is the control. Then compare the two
  hashes, which must be equal. **If they differ, stop and report it.** The Constraints then say the
  `.so` is ignored rather than committed, and the later tasks change.

- [ ] **Update `CLAUDE.md`.**
  - Append this sentence to the line that ends `went typed in PRs #48 and #49.`, after one space:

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
  Agave 4.2.2; the first run installs Agave itself.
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
- **The `.so` fixtures reproduce byte for byte on this machine.** Three checkout paths, and
  `cargo-build-sbf` 4.1.0 and 4.3.0, gave one hash, measured 2026-09-15 under one `CARGO_HOME`.
  **An unchanged hash has two causes here too**: read the `Compiling altcanton-ordering v` line
  before the hash, with the `v`, because the probe's name also matches without it.
- **`anchor build` rewrites `declare_id!`** when `Anchor.toml` does not name the program and
  `target/deploy` holds no keypair, and `--ignore-keys` does not stop it. That is why
  `Anchor.toml` keeps the address, and why `the_three_copies_of_the_program_address_agree` exists.
- **avm installs a Solana CLI per project**, from `Anchor.toml`'s `[toolchain] solana_version`.
  Without that pin, Anchor 1.2.0 gets Solana 3.1.10. **Never run `anchor` outside
  `solana-programs/ordering`**: it switches the machine's active Solana to 3.1.10. `just
  build-program` switches it back, and puts Agave's bin directory on PATH itself.
- **The program's errors are numbered by declaration order**, from 6000, and the tests pin the
  numbers. A new variant goes at the end of `OrderingError`.
- **The program's LiteSVM tests run in the workspace group.** They need no validator and no Docker.
```

- [ ] **Update `CHANGELOG.md`.** Under `### Added`, after Task 1's batch line, add:

```markdown
- The ordering program (`solana-programs/ordering`, `altcanton-chain`): an Anchor program holding one counter per relay key, whose `order` instruction assigns the counter's value to a batch root and returns it. `just build-program` builds it, and `altcanton-chain`'s tests run the committed `.so` on LiteSVM.
```

- [ ] **Check the tree.** `cargo check --workspace --all-targets` exits 0 with no warning, and the
  lint gate holds.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/Anchor.toml /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/Cargo.toml /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/Cargo.lock /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering/Cargo.toml /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/program.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/Cargo.toml /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/src/lib.rs /Users/gyorgybalazsi/alt-canton/Cargo.lock /Users/gyorgybalazsi/alt-canton/justfile /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/CHANGELOG.md
git -C /Users/gyorgybalazsi/alt-canton commit -m "Add the ordering program's counter, its LiteSVM harness and build recipe" -m "Program address: 3NSz6X49CBjTFPvY7fudNKBQ8X1t2mqQHCYQWQJokTS3"
```

  The second `-m` records the address, as the design asks.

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

- [ ] **Add the probe** — measured. It is test-only (decision 11).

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

  Replace the whole `build-program` recipe, its comment included, with:

```just
# Build the ordering program and its test probe with Anchor, and copy both `.so` files into the
# chain crate's fixtures.
#
# A recipe of its own: no other recipe runs this build, so no second silent fixture rewrite exists,
# and only this one needs avm's anchor-cli 1.2.0, Agave 4.2.2 and platform-tools v1.57. Both `.so`
# files are committed, because the build reproduces byte for byte (measured 2026-09-15).
#
# The PATH prefix is there because avm's `anchor` proxy calls `agave-install`, and a shell without
# Agave's bin directory fails the build. `--ignore-keys` silences a warning about the deploy keypair
# `anchor build` writes to `target/deploy`. Nothing deploys these programs: a test loads the `.so`.
build-program:
    cd solana-programs/ordering && PATH="$HOME/.local/share/solana/install/active_release/bin:$PATH" anchor build --ignore-keys
    mkdir -p crates/altcanton-chain/tests/fixtures
    cp solana-programs/ordering/target/deploy/altcanton_ordering.so crates/altcanton-chain/tests/fixtures/altcanton_ordering.so
    cp solana-programs/ordering/target/deploy/altcanton_ordering_probe.so crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so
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

  Expect `9 passed; 8 failed` — measured. Every one of these fails on `Ok`, because `order` reads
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

- [ ] **Rebuild and run, watch three still fail.** Expect `14 passed; 3 failed` — measured. The
  three are the pin tests, each still failing on `Ok`:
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

- [ ] **Rebuild and run, watch all pass.** Expect `17 passed` — measured.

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
| The probe's root `require!` is removed | `the_unpinned_probe_still_rejects_a_receipt_over_another_root`, while the forgery test stays green |

  The program rows were measured on the final program, and the literal executor re-measured every
  row. Task 4 adds checks before the receipt check, and no receipt test reaches them.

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

- [ ] **Check the tree.** `cargo check --workspace --all-targets` exits 0 with no warning, the lint
  gate holds, and a last `just build-program` passes the program gate.

- [ ] **Commit.**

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
- Modify: `CHANGELOG.md`, the ordering program's line under `### Added`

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

- [ ] **Build and run them, watch four fail** — measured. Expect `17 passed; 4 failed`:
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

- [ ] **Rebuild and run, watch all pass.** Expect `21 passed` — measured.

- [ ] **Cover each rule by sabotage** — measured.

| Sabotage in the ordering program | Red |
|---|---|
| Rule 3's `require!` becomes `let _ = get_stack_height();` | `an_order_through_cpi_is_rejected` |
| Rule 4's `Ok(_)` arm becomes `Ok(_) => {}` | `an_order_followed_by_another_instruction_is_rejected` |
| The instructions account loses `#[account(address = …)]` | `an_order_given_another_account_for_the_instructions_sysvar_is_rejected` |
| The whole line `counter.next = sequence.checked_add(1).ok_or(OrderingError::CounterExhausted)?;` becomes `counter.next = sequence.wrapping_add(1);` | `an_exhausted_counter_refuses_to_order` |
| Rule 4's `Err(ProgramError::InvalidArgument)` becomes `Err(_)` | **none — the pilot's named accept, decision 4** |

- [ ] **Update `CHANGELOG.md`.** Replace the ordering program's line Task 2 added with:

```markdown
- The ordering program (`solana-programs/ordering`, `altcanton-chain`): an Anchor program holding one counter per relay key, whose `order` instruction assigns the counter's value to a batch root and returns it. `order` requires the relay's ed25519 receipt over the root and the submitter, pinned to its own instruction, and refuses a call through CPI, a trailing instruction and a wrapped counter. A test-only probe program attacks it. `just build-program` builds both, and `altcanton-chain`'s tests run the committed `.so` files on LiteSVM.
```

- [ ] **Check the finished branch's program state.**

```sh
shasum -a 256 /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so
rm -rf /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/target
just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-program
shasum -a 256 /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so
git -C /Users/gyorgybalazsi/alt-canton status --short
```

  The build prints both programs' `Compiling` lines, and each hash equals its earlier reading. The
  status lists only this task's files. `cargo check --workspace --all-targets` exits 0 with no
  warning, and the lint gate holds.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering/src/lib.rs /Users/gyorgybalazsi/alt-canton/solana-programs/ordering/programs/altcanton-ordering-probe/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/program.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering.so /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/fixtures/altcanton_ordering_probe.so /Users/gyorgybalazsi/alt-canton/CHANGELOG.md
git -C /Users/gyorgybalazsi/alt-canton commit -m "Forbid CPI and trailing instructions around the ordering program's order"
```

---

## After Task 4: the main session's checks

The relay agents do not run these. They need the Docker window, and the counts need one reader.

1. **Five groups, one at a time.**

| Group | Before | After | Source of "after" |
|---|---|---|---|
| workspace | 536 | 585 | +27 batch, +21 program, +1 synchronizer config. The literal executor measured 580 on the first revision, whose batch and program counts were 24 and 19. |
| `altcanton-participant` | 100 | 102 | measured in the spike: +2 config |
| `altcanton-store` | 18 | 18 | not rerun; no change reaches its tests |
| `altcanton-view` | 28 | 28 | not rerun; no change reaches its tests |
| `altcanton-ledger` | 6 | 6 | not rerun; no change reaches its tests |
| **total** | **688** | **739** | |

   Sum with `grep -oE '^test result: ok\. [0-9]+ passed'`, and check
   `grep 'test result' <log> | grep -v '; 0 filtered out;'` prints nothing.
2. **The lint gate.**
3. **`git -C /Users/gyorgybalazsi/alt-canton diff --stat main -- /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures`**
   prints nothing.
4. **`/code-review high`**, then a lens scoped to whatever that review's fixes change.

---

## Accepted gaps and open items

**The pilot's accepts, 2026-09-15:**

- **Rule 4's specific error match is untested by construction** (decision 4).
- **A submitter colluding with the relay can give two recipients of one envelope different bytes**
  (decision 2). 3d's root-hash checks stop the transaction committing.
- **Every node's member list must be identical**, or every delivery fails. This is the same class
  as the static `--member-keys` and `--party-map` maps the design already accepts (its accept 3).

**The author's accepts, which the pilot has not reviewed:**

- **`batch.rs`'s leaf key, envelope count and root leaf count are unpinned defence.** Each sabotage
  left every test green, measured, and each line carries its reason as a comment.
- **Two batch tests pin no single line:** `another_members_proof_fails_the_root` and
  `a_dropped_envelope_fails_the_root`.
- **The program's two `MalformedReceipt` checks on `.get()` are unreachable.** Agave's precompile
  refuses an inline offset outside its instruction before `order` runs, so no test reaches them.
- **Reproducibility under a different `CARGO_HOME` is not measured.** The pilot stopped that run
  on 2026-09-15. Cargo passes absolute registry paths to rustc, so a panic location in a dependency
  could embed the user's home directory.

**Open items:**

- **Finality at `--ticks-per-slot 8` is not measured.** Branch three needs it and measures it.
- **Three obligations still pass to branch three** from branch one: bound the chain's finality
  wait, treat an aborted submit as possibly landed, and revisit issue #84's two verdicts for one
  root.
- **Decision 1 gives branch three four more:** `Relay.Store` carries a salt per leaf, `Relay.Fetch`
  returns a leaf's salt, and the submitter draws salts from the operating system's RNG. The reader
  merges with `batch::interleave` and stops the node on `BeyondBroadcasts`.
- **Several design sentences are now false**, and this plan records the corrections rather than
  editing the design. A design amendment can carry all of them after the branch merges:
  - the per-recipient tree, its global positions and its absence proof (design lines 364-396),
    replaced by decision 1;
  - "The per-recipient Merkle commitment, its proofs" in the component table (223);
  - "a changed position", "a wrong recipient id, a forged absence" and "non-zero positions" among
    the `batch.rs` tests (557-560), which become the broadcasts-before count, a member's own leaf,
    and non-zero counts;
  - "claims a false absence" for branch three's adversarial relay (579), an attack that no longer
    exists;
  - the reader's two leaves, its own and the broadcast leaf (445-448), which still holds, with an
    empty leaf where the design had an absence proof;
  - the address "nowhere else" (line 113), and "generated once by the plan's first task" (112);
  - "the measurement the plan's first task makes" (119), which Task 2 makes;
  - "outside the workspace as `example-contracts/` is" (222), false since PR #143;
  - the clause "on a machine that has `rust-src`" (548-549);
  - "six existing groups" and "a seventh group" (536-541, 552-554 and 606), which are five and a
    sixth;
  - the error table (488-499), which needs a case for `BeyondBroadcasts`: it belongs with row 490,
    a delivery the node cannot apply, and the node stops.
