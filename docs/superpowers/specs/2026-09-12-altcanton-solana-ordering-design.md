# Solana ordering design — the synchronizer's order moves onto a chain

**Goal:** a Solana program assigns every sequence this network uses, and each node verifies that
order against the chain itself rather than believing the process that delivers its payloads.

**Status:** approved 2026-09-12. Amended 2026-09-19 for branch 3.3.

**The 2026-09-19 amendment makes this document true of what branches two, 3.1 and 3.2 built.**
Each of those plans lists the sentences here that it made false, and this amendment corrects all
of them in place. The largest correction is the batch commitment. Branch two's plan replaced the
per-recipient tree, its absence proofs and its global positions with a salted per-member tree.
The amendment also designs one change the pilot put into branch 3.3, issue #161. A delivery that
carries a chain cursor waits for room in the apply queue rather than stopping the node. The
amendment also turns `just` recipes into `cargo xtask` tasks, and moves measured facts from the
open questions into the facts table. A review round then found gaps the plans had left to 3.3,
and the pilot decided six of them on 2026-09-19. The six are #161's two synthetic tests, an
end-to-end resume past one page, a bound on #161's wait, a `--finality-timeout-ms` flag, #151 left
out, and a WARN for a wrong relay key. **Every
code reference this amendment adds was read at
`dd943de`.** Line numbers that it did not add keep the commit that their sentence names.

**"The chain" means a Solana cluster**, and in this piece a `solana-test-validator` running on the
developer's own machine. The validator runs Agave, the implementation mainnet runs, so the program
is the one mainnet would run. The network is not: this piece reaches neither devnet nor mainnet.

**"Validator" always means Solana's**: a node that produces blocks and votes on them. Canton Network
gives the word a different meaning, a participant node with a Canton Coin wallet, and that meaning
never appears here. This repository also calls its consistency, authorization and conformance
checks *validators*, and those are functions rather than nodes.

**Every `§N` refers to the 3d design**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, as it does
everywhere in this repository. This document names its own sections in prose.

---

## What this piece is, and what it is not

**The end goal has five pieces, and this is the first.** [[alt-canton-endgoal-multidomain]] and §5A
describe a Canton-Network-style topology of several synchronizers, ordered by Solana. That goal
decomposes into work that can land one piece at a time:

1. **Solana orders the one existing synchronizer.** This document.
2. **Several synchronizers**, with a domain id on the wire, contract reassignment, and a causal
   summary such as vector clocks. `docs/theory/ledger-model-foundations.md` §2 says why that piece
   needs them and this one does not.
3. **The topology ledger**, where the party-to-participant map comes from sequenced topology
   transactions rather than from `--party-map`.
4. **Conflict detection at order time**, per §5A's seventh rule, which would replace §11's
   in-memory locks with a nullifier set the program holds.
5. **Keys and signatures for parties**, which §4 keeps addable and §17 lists as a non-goal.

**This piece builds none of pieces 2 to 5.** It also does not encrypt a payload, does not give a
party a key, and does not persist a participant's pending state across a restart.

**What it does change.** Today `Sequencer.Submit` assigns a sequence and delivers the payloads in
one call (`crates/altcanton-sync/src/sequencer.rs:128-198`). A chain can order and it cannot
deliver, so §5A's first rule requires those two jobs to part. After this piece, a Solana program
orders a 32-byte commitment, and a relay delivers the payloads that commitment covers.

---

## Constraints

Each line states an exact value. The plan copies this section verbatim, so a vague line here is a
vague line in every task.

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
- **`tonic` 0.14.6 and `prost` 0.14.4 do not move.** `tokio` stood at 1.52.3 when this design was
  written. PR #163 moved it to 1.53.1 in a `cargo update` of the whole root lock file.
- **One chain transaction holds at most 1232 bytes.** The v1 transaction format raises that to
  4096, and this design does not need it.
- **The commitment level is finalized, and it is not configurable.** The rejected alternatives
  below record why.
- **The chain reader polls every 400 ms**, which is one slot at the default tick rate, and
  `--poll-interval-ms` overrides it. A reader with no interval is a loop with no rate, which the
  first draft of this document left unsaid. **The tests against the validator poll at 50 ms.**
  The validator group runs `--ticks-per-slot 8`. An earlier draft said that makes a slot 50 ms,
  and it does not: a slot there takes about 73 ms, measured on 2026-09-17 and 2026-09-18. The
  tests keep 50 ms anyway, per branch 3.2's decision 21. Polling faster than a slot costs only RPC
  calls on a local validator, and it keeps every latency assertion on the chain rather than on the
  poll timer. One test sets 200 ms, because it counts pages.
- **The program's address is one constant, generated once by branch two's plan.** It has exactly
  four copies: `ORDERING_PROGRAM_ID` in `crates/altcanton-chain/src/lib.rs`, the program's
  `declare_id!`, its entry in `Anchor.toml`, and `ORDERING_PROGRAM_ID` in `xtask/src/main.rs`.
  **Branch 3.3b added the fourth**, because `cargo xtask validator` preloads the program and
  depending on `altcanton-chain` for one `&str` took xtask's dependency tree from 3 crates to 692
  — and `cargo xtask` builds itself before every dev task. `the_four_copies_of_the_program_address_agree`
  reads all four, so the count is enforced rather than asserted in prose. An earlier draft said two copies and "nowhere
  else". `anchor build` rewrites a `declare_id!` that `Anchor.toml` does not name, so the third
  copy cannot be dropped. `the_four_copies_of_the_program_address_agree` checks that they match.
  A test and the demo preload the program at that address with `--bpf-program`, so no deploy
  keypair exists and none is committed.
- **The built `.so` files are committed fixtures** in `crates/altcanton-chain/tests/fixtures/`:
  `altcanton_ordering.so`, and the test probe that branch two added. Branch two measured the
  build as byte-reproducible on this machine on 2026-09-15. Three checkout paths and
  `cargo-build-sbf` 4.1.0 and 4.3.0 gave one hash. `cargo xtask build-program` rebuilds both
  files.
- **Node and Yarn are not used.** They are needed for `anchor init` and for TypeScript test
  templates, and this piece writes the project files by hand and tests in Rust.
- **Nothing in `example-contracts/` or `adversarial-guests/` changes**, so the six `.wasm`
  fixtures keep their bytes.

---

## Approach

### The guarantee this piece buys

**A node believes the chain about order, and believes nobody else about it.** Each participant and
the mediator reads the program's transaction history itself. It checks every delivered payload
against the commitment that was ordered. The relay can delay a payload or withhold it, and a node
then stops with an error that names the relay. The relay cannot reorder, cannot forge a sender, and
cannot show two nodes different orders.

**Three mechanisms carry that guarantee.**

1. **Each node signs its own `order` transaction.** The chain records the signer, so a Solana
   signature authenticates the `sender` field that §17 leaves unauthenticated today. This matters
   in two places that trust `sender` now: `run.rs:147` treats a message as a verdict when the
   sender equals the mediator, and `mediator.rs:663` credits a response to the participant the
   sender names.
2. **The relay proves it holds a batch before that batch can be ordered.** `Relay.Store` returns an
   ed25519 signature over `root ‖ submitter`. The `order` transaction carries it in an
   Ed25519SigVerify instruction, and the program refuses an `order` without one. A node that cannot
   fetch an ordered batch therefore knows the relay is at fault, because the relay signed for it.

   **The check must pin the precompile's offsets, and an earlier draft did not.** It said only that
   the program "compares those bytes itself", and a spike on 2026-09-12 proved that version
   forgeable: the offsets carry three instruction-index fields, so an attacker has the precompile
   verify its own key over its own message in another instruction while the program reads planted
   bytes. The program section states the pins, and the testing section keeps the forgery as a test.

   **The message names the submitter for a second reason.** A signature over the bare root is
   32 public bytes that anyone can lift off the chain and re-order, which would start a second
   aggregation for a settled transaction.
3. **A member's delivery is proven against the commitment.** The commitment is a Merkle root
   with one salted leaf for every configured member, and one for the broadcasts. A member with
   nothing addressed to it still has a leaf, which is empty. The relay returns a member's leaf and
   the broadcast leaf, each with its path to that root. A withheld envelope cannot pass as "nothing
   addressed here", because an empty leaf hashes differently from one that holds the envelope.
   An earlier draft had one leaf per recipient and a proof of absence for everyone else. Branch
   two's plan replaced both, and "The batch commitment" below says why.

### What the approach costs

**The chain publishes which key ordered each sequence, and which keys answered it.** Parties never
appear, and payloads never appear. §19's first point accepted a leak of a different kind: a volume,
namely how many transactions the network carries. **This one is a graph.** §8 runs a request, then
the responses, then the verdict, on consecutive sequences, so an observer groups those sequences
back into ledger transactions. It then reads off who submitted each transaction and how many nodes
confirmed it. A participant usually maps to one organization, and a key is easy to attach to its
owner through its funding, its addresses, or a published topology.

**The pilot accepted this on 2026-09-11, and the accept is bounded to a local chain.** The
constraints put the chain on a local `solana-test-validator`, which nobody observes. The open
questions carry the same leak as piece 2's first decision, because a public chain makes it real
and permanent.

**The relay stays trusted for availability.** It can refuse a receipt, which stops a submitter, and
it can stop serving payloads, which stops every node. That is the premise of the chosen guarantee,
not an oversight. Piece 2 is where several relays become possible.

**Every node needs a funded keypair**, and the configuration gains a map from node id to public
key. That map is a stopgap of the same shape as `--party-map`, and piece 3 replaces both.

### Considered and rejected

- **The relay reads the chain and reports the order to each node.** Rejected: the relay could then
  lie about the order, so the chain would add a public log and remove no trust.
- **The relay signs every chain transaction, and nodes sign their commitments off-chain.** Rejected:
  it hides which node is active, but the relay then chooses the order of pending submissions and can
  censor one submitter. That is the power this piece exists to remove.
- **The relay co-signs each `order` transaction, instead of issuing a receipt.** Rejected for the
  same reason in a smaller form: the relay sees the transaction before it is ordered, so it can
  delay one submitter and let another through. The receipt is issued at store time, so the
  submitter alone decides when to order.
- **A configurable commitment level, with confirmed available for speed.** Rejected on 2026-09-12:
  a confirmed block can roll back, and nothing here undoes a lock, a response or a store write.
  Test speed comes from `--ticks-per-slot` on the local validator instead, which changes the chain
  and not the safety rule.
- **A flat list of leaf hashes instead of a Merkle tree.** Rejected: it needs no proof code, but
  every delivery would then carry every member's leaf hash, which grows with the membership. A
  tree's proof grows with its logarithm. The first draft's reason, that a flat list reveals how
  many recipients a batch has, no longer applies. Every member now has a leaf, so the leaf count
  is the member count, which every node already knows.
- **The ordering trait and Solana client inside `altcanton-proto`.** Rejected: that crate holds the
  wire and its codec, and every crate that depends on it would then build an RPC client.
- **Building the program with `cargo-build-sbf` directly.** Rejected: Solana's own installation
  documentation recommends avm, and `anchor build` pins the same platform-tools version this
  design wants.
- **Testing only on LiteSVM, with no validator.** Rejected: LiteSVM has no RPC and no commitment
  levels, so the chain reader and the finality gate — the two parts that carry the guarantee —
  would never run.

---

## Design

### Components

| Unit | Where | Owns |
|---|---|---|
| **`altcanton_ordering`** | `solana-programs/ordering/`, new, in a Cargo workspace of its own. An earlier draft said "outside the workspace as `example-contracts/` is", which PR #143 made false: the guests are root members now. The program stays apart because Anchor's release profile can live only in a workspace root. | The counter, the receipt check, and the rule that keeps the assigned sequence readable. |
| **`batch`** | `crates/altcanton-validation/src/batch.rs`, new module | The salted per-member Merkle commitment, its delivery proofs, `interleave`, and three of the ten domain separators. |
| **`altcanton-chain`** | `crates/altcanton-chain/`, a new crate | The `Orderer` trait, its implementation for `SequencerClient<Channel>`, the Solana submitter, the chain reader, and the relay client. |
| **`relay`** | `crates/altcanton-sync/src/relay.rs` and `crates/altcanton-proto/proto/relay.proto`, both new | `Store`, which recomputes the root and returns the receipt, and `Fetch`, which returns a member's own leaf and the broadcast leaf in one reply. |
| **The three submit paths** | `altcanton-participant`: `submission.rs`, `run.rs`, `main.rs`, plus `config.rs` | All three take an `Orderer` rather than a `SequencerClient`, and `--synchronizer` becomes optional when `--ordering solana` is given. An earlier draft routed only the apply loop's, which would have left a submitter talking gRPC to a sequencer this design does not start. |

**`altcanton-chain` is a new crate because no existing crate can hold it.** The mediator lives in
`altcanton-sync` and the apply loop lives in `altcanton-participant`. Both need this code. Neither
can depend on the other, because each already lists the other under `[dev-dependencies]`, and a
normal dependency would close that cycle.

**The trait, with the `Send` bound that makes it usable.**

```rust
pub trait Orderer {
    /// The assigned sequence, once the order is final.
    fn submit(
        &self,
        sender: String,
        envelopes: Vec<Envelope>,
    ) -> impl Future<Output = Result<u64, OrderError>> + Send;
}
```

**The `async fn` form does not compile at any call site, and that was measured, not reasoned.** A
spike on 2026-09-12 wrote the trait exactly as an earlier draft of this document gave it, and the
compiler answered *"`impl Future<Output = Result<u64, String>>` cannot be sent between threads
safely"* at `tokio::spawn`. Every caller here is a `tokio::spawn`. The form above compiled in the
same file, which is why it is the form specified.

**Callers take `impl Orderer`, never `dyn Orderer`**, because a trait with a return-position
`impl Future` is not dyn-compatible, and no caller needs a trait object.

`altcanton-sync` implements it for `SequencerHandle`, and `altcanton-chain` implements it for
`SequencerClient<Channel>` and for the Solana client.

**An earlier draft got several call-site facts wrong. The bullets below give the measured ones.**

- **`apply_stream` did not take "any stream" when this design was written.** Its parameter was
  `tonic::Streaming<SequencedMessage>`, driven by the inherent `.message()`. Branch 3.2 widened
  it. At `dd943de` it takes `S: Stream<Item = Result<M, E>> + Unpin` with `M: Into<Delivery>`
  (`run.rs:87`). `Delivery` is `altcanton_chain::Delivery`, a `SequencedMessage` and an optional
  cursor. Every production caller passes its gRPC stream unchanged, because a `SequencedMessage`
  converts into a delivery with no cursor. One test harness, `apply_items` in
  `altcanton-participant/tests/apply_loop.rs:827`, already passes deliveries that carry a cursor.
- **Widening `submit` to a `Result` changes call sites, and an earlier draft had the shape of that
  change backwards.** `SequencerHandle::submit` returned a bare `u64` when this was written (`sequencer.rs:82`). Branch
  one widened it, and at `dd943de` it returns `Result<u64, OrderError>` (`sequencer.rs:89`).
  Measured at `842656e` with `rg -n '\.submit\(' crates/*/tests crates/*/src`: **44 sites, 40 in
  tests and four in `src/`**. Five of the 44 name `SubmitRequest` on the same line and belong to
  the gRPC client, which leaves **39 `SequencerHandle::submit` sites**.
- **Five of those 39 stop compiling, and 34 raise `unused_must_use`.** The five that fail are a
  `push` at `sequencer_core.rs:12`, `let` bindings at `:84`, `:107` and `:160`, and
  `service.rs:39`, which puts the value straight into a `SubmitResponse`. The near miss is the
  tail expression at `sequencer_core.rs:41`. `for t in tasks { t.await.unwrap(); }` never binds or
  compares its value, so that site warns rather than fails.
- **The 34 warnings still need edits, and an earlier draft implied they did not.** No command
  fails on them. The workspace line of `cargo xtask lint` carries no `-D warnings`, and the comment
  above `lint` in `xtask/src/main.rs` says seven warnings stand there on purpose. The `justfile`
  this sentence first cited is gone. **The gate is a number a reader checks, not a command that
  exits non-zero.** `CLAUDE.md` records those seven locations, so 34 more have to be silenced or
  explained. The task therefore touches 39 sites, not five.
- **The five gRPC `SubmitRequest` sites change for a different reason, if at all.** They are
  `client.rs:21`, `sequencing_grpc.rs:53`, `wire_smoke.rs:38`, `apply_loop.rs:136` and
  `altcanton-view/tests/e2e_multi_participant.rs:156`. Three of them assert on the sequence they
  get back, and `client.rs:21` returns it to its caller. An earlier draft named three of the five
  and missed the `altcanton-view` one.
- **Three greps of mine gave three different answers**, which is why these lines name the command
  and the commit rather than a number on its own. **The mediator also needs somewhere to report a
  verdict that fails to order**, since `submit_verdict` and `submit_addressed_verdict` both return
  `()` and a stranded verdict leaves every recipient locked.
- **A third submit path exists and this design missed it.** `SubmissionService` holds a concrete
  `SequencerClient<Channel>` (`submission.rs:176`), `main.rs:155` submits on the 3a path, and
  `--synchronizer` is required at `config.rs:162` and dialled at `main.rs:52` before any mode
  branch. Without routing those through `Orderer`, a node under `--ordering solana` still submits
  over gRPC to a sequencer this design does not start.

**The counts, with the command that produced them.** `rg -n 'mediator::run\(' crates/ | rg -v '//'`
gives 24, and `rg -n 'apply_stream\(' crates/ | rg -v '//'` gives 9, one of which is the definition.
Both are scoped to `crates/`. **Repository-wide at `842656e` they are 38 and 20.** An earlier draft
printed 39 and 21, which were true until the repair deleted the sentence that itself contained those
literals — so the number stopped being reproducible at the commit that printed it. **A count a
reader cannot reproduce is not evidence**, which is why the gate is
`cargo check --workspace --all-targets`.

### The program

```rust
#[account]
pub struct Counter { pub relay: Pubkey, pub next: u64, pub bump: u8 }
// PDA seeds: [b"counter", relay.as_ref()]

pub fn initialize(ctx: Context<Initialize>, relay: Pubkey) -> Result<()>;
pub fn order(ctx: Context<Order>, batch_root: [u8; 32]) -> Result<u64>;
```

**`order` returns the counter's current value and then increments it.** Sequences therefore start
at 0, exactly as `SequencerHandle`'s `next` does today. Anchor serializes a non-unit return value
with borsh and passes it to `set_return_data`, so the caller reads 8 little-endian bytes.

**`order` enforces four rules.**

1. **The submitter signs.** Its public key is what a reader maps to a node id.
2. **The relay's receipt is in the same transaction, and the program pins it.** It scans the
   instructions sysvar for an instruction whose program id is
   `Ed25519SigVerify111111111111111111111111111`, and then requires **all** of:

   - `num_signatures == 1`, so no second entry supplies the bytes it is about to read;
   - `signature_instruction_index`, `public_key_instruction_index` and `message_instruction_index`
     all equal `u16::MAX`, which is the precompile's marker for "in this instruction";
   - `message_data_size == 64`, the exact length of `root ‖ submitter`;
   - the public key at its offset equals `counter.relay`;
   - the message's first 32 bytes equal `batch_root`, and its last 32 equal the submitter's key.

   **Every one of those pins is load-bearing, and the offsets one was proven so.** Agave's
   `precompiles/src/ed25519.rs` resolves each offset against `instruction_datas[index]` unless the
   index is `u16::MAX`. A spike on 2026-09-12 built a transaction whose ed25519 instruction points
   its offsets at a second ed25519 instruction carrying the attacker's own key, signature and
   message, while its own bytes at those offsets name the relay and the target root. **The check as
   this document first worded it accepted that transaction.** The pinned check rejected it with the
   index guard itself.
3. **`order` runs at the transaction level, never through CPI.** A calling program could otherwise
   set return data after `order` returned.
4. **No instruction follows `order`.** The runtime keeps only the most recent return data, so a
   later instruction can erase the assigned sequence. The program calls
   `get_instruction_relative(1, …)` and requires **the out-of-bounds error specifically**. Treating
   any `Err` as "nothing follows" would pass vacuously when the caller supplies the wrong account,
   which is why the accounts struct also pins that account's address to the instructions sysvar.

   **An instruction may precede `order`**, and one always does: the receipt. The rule bans only
   trailing instructions, so a compute-budget instruction is permitted where a client puts one.

**Rules 3 and 4 exist because a lost sequence is unrecoverable.** A reader that cannot read the
sequence sees a gap it can never fill, and `check_watermark` then stops the node
(`altcanton-view/src/pipeline.rs:340-362`).

**The synchronizer calls `initialize` at start-up when the counter does not exist**, paying with
its relay keypair. It is the one process that holds that key, so no other node can create the
account. A second call fails, because the address already holds an account. **The synchronizer
must read that failure as "already created".** A start-up whose confirmation was lost can leave the
counter created, and the next start's call then fails with `AccountAlreadyInUse` (branch 3.1's
accepts). `a_second_initialize_fails` pins the error.

**The PDA's seeds include the relay key**, so a new relay key gives a fresh counter starting at 0.
That is what lets each test run and each demo run start from a clean sequence on a validator whose
ledger persists. There is no instruction that changes `counter.relay`.

### The batch commitment

**One salted leaf for every configured member, and one for the broadcasts.** The reserved key
`""` holds the batch's broadcast envelopes and always takes position 0. The members follow,
sorted by id. The member list comes from `--member-keys`, so every node derives every leaf's
position and the tree's shape from its own configuration. This is branch two's decision 1, which
the pilot took on 2026-09-15. It replaced one leaf per recipient, the global
envelope positions and the absence proof of an earlier draft. Each of those told a member
something about envelopes addressed to others.

**Reserving it needs a new guard, and an earlier draft cited the wrong one.** It said
`Topology::parse` rejects an empty participant, which is true (`topology.rs:49-56`) and is not what
names a node. A node's identity comes from `--id`, taken unchecked at
`altcanton-participant/src/config.rs:73`, and the mediator's from `--mediator` at `:103`; both
collision guards pass for `""` because `parties_of("")` is empty. **The synchronizer has no `--id`
at all**, and its own `--mediator` sits at `crates/altcanton-sync/src/config.rs:58` behind different
guards. **So `ParticipantConfig::parse` gains an emptiness check on `--id` and `--mediator`, and
`SyncConfig::parse` gains one on `--mediator`**, in the same commit as the batch module, with a
test per flag. An earlier draft said both parsers guard "those two flags", which is true of neither
binary.

- **A leaf's body** holds the member's id, the leaf's salt, and then each envelope addressed to
  that member in batch order. Each envelope carries its broadcasts-before count, its full
  recipient list, and its payload. A member with nothing addressed to it gets an empty leaf.
- **Each leaf hashes a 32-byte salt.** The submitter draws one per leaf, per batch, from the
  operating system's RNG. Of the members, only that leaf's member receives it. The relay holds every
  salt, because `Store` carries them all. A sibling hash in a proof then
  says nothing about the leaf behind it, even for an empty leaf whose key is public. Every member
  receives the broadcast leaf's salt, because every member checks that leaf.
- **An envelope records how many broadcasts precede it, not its place in the batch.** A global
  position would tell every member how many envelopes the batch holds. The count is enough for
  `batch::interleave` to merge a member's own envelopes with the broadcasts in the batch's order.
  That order is the order `SequencedMessage.envelopes` has today.
- **The tree** hashes pairs of children, and a level with an odd number of nodes promotes the last
  node unchanged. **The root commits to the whole member list**, which fixes the leaf count, as
  well as to the tree. A node holding another member list therefore fails every delivery rather
  than accepting one.
- **Three domain separators are the batch's**: `altcanton-batch-leaf-v1`,
  `altcanton-batch-node-v1` and `altcanton-batch-v1`. They are three of the ten in `hash.rs`, and
  `no_domain_separator_is_a_prefix_of_another` checks all ten. Each goes through `canon`'s
  length-prefixed writer, as every hash in this project does.
- **No proof of absence exists.** Every member has a leaf, so a proof always names a position that
  the verifier derives itself. A proof cannot claim another position or another shape.

`batch.rs` lives in `altcanton-validation` because that crate owns every hash this project computes,
and because `altcanton-chain` and `altcanton-sync` both need it.

### Data flow: submitting

A participant submitting a request, a participant answering the mediator, and the mediator issuing
a verdict all take this path.

1. The node builds its envelopes exactly as it does today. It draws one fresh salt per leaf and
   computes the batch root itself.
2. It calls `Relay.Store` with the envelopes, **its own public key, the salts, and its signature
   over `altcanton-relay-store-v1` ‖ root**. The relay refuses a key that `--member-keys` does not
   name, and a request that key did not sign (branch 3.1's decision 3). An earlier draft left
   `Store` open, so a stranger could get a receipt and order. The relay recomputes the root,
   writes the batch, and returns the root with an ed25519 signature over `root ‖ submitter`.
   **The node checks that the returned root equals its own.** When it does not, `submit` returns
   `OrderError::RelayRootMismatch`.
3. It builds a transaction holding the Ed25519SigVerify instruction and `order(batch_root)`, in
   that order and with nothing after them, signs it with its own keypair, and sends it. The
   ed25519 instruction's three index fields are `u16::MAX` and its message is the 64 bytes the
   relay signed, because the program refuses anything else.
4. It waits for finalized, then reads the assigned sequence from the confirmed transaction's return
   data and returns it to the caller.

### Data flow: reading

Every participant and the mediator runs this loop.

1. The reader pages `getSignaturesForAddress` on the counter PDA at finalized, from the last
   signature it processed, and calls `getTransaction` for each result. **The store therefore keeps
   that signature beside the watermark.** An earlier draft had the reader resume at a sequence while
   paging by signature, with nothing mapping one to the other; `write_projection`'s counter node
   gains a `last_signature` property so a restart can page from where it stopped.
2. **A transaction counts only if it is one of ours, and the parse says so.** `getSignaturesForAddress`
   returns every transaction that so much as mentions the counter, so the reader requires: a
   top-level instruction whose program id is this design's `declare_id!` value; an 8-byte prefix
   equal to `sha256("global:order")[..8]`; the counter PDA among that instruction's accounts; and
   return data whose program id is the same program. **Without those four, a stranger's transaction
   forges a sequence, a root and a sender**, and a forged sequence stops the node for good through
   `check_watermark`. Branch 3.2 pinned "among that instruction's accounts" to one place. The
   counter must be the instruction's account at index 1, where `Order`'s accounts put it, and the
   account at index 0 must have signed. The parse also refuses a failed transaction, and data
   that is not 40 bytes (`parse_order`, `reader.rs:109`).
3. It reads the sequence from the return data, the batch root from the instruction data, and the
   submitter from the instruction's account at index 0. **It orders the results by that sequence, never
   by their position in the list**, because the RPC documentation does not define the order within
   a slot. Each pass delivers only the consecutive run that starts at the next sequence it expects
   (branch 3.2's decision 10). A later order with an earlier one missing holds the cursor, so the
   next pass lists the missing one again.
4. **A signer the configuration does not name** produces a delivery with no envelopes, whose
   `sender` is the public key in base58. §5A's ninth rule keeps a recipient identifier opaque, and
   nothing parses this one either.
5. **A signer it does name** leads to `Relay.Fetch`, signed with the node's own key over
   `altcanton-relay-fetch-v1` ‖ root ‖ member. The reader checks both returned leaves against the
   root that was ordered and merges them with `batch::interleave`. It then builds
   `SequencedMessage { sequence, sender, envelopes }` and hands it to the pipeline that exists.

   **It checks two leaves, not one: its own and the broadcast leaf `""`.** One `Fetch` returns both
   (branch 3.1's decision 4). The relay answers only a member that `--member-keys` names, and
   that map refuses the empty id, so no node can ask for `""` as its own leaf. Each leaf arrives as its
   salt, its envelopes and its path. An empty leaf stands where an earlier draft had a proof of
   absence. An earlier draft checked only the node's own leaf. That let a relay serve a
   valid-looking delivery while it silently omitted a verdict. Every verdict is a broadcast, so
   that is the one envelope class every node depends on. **A reply that lacks either leaf, or
   carries one that fails its proof, is a lie** (`ReadError::Lied`), and the node stops at once. A
   refusal or a silence is retried until the fetch timeout, which reports `ReadError::Unserved`.
6. **Where the reader starts.** A participant with a persisted store resumes at its watermark, using
   the signature stored beside it. A participant with a fresh store, and the mediator, start at the
   counter's current value, which reproduces today's live-only behaviour. **A counter that does not
   exist yet reads as 0** (branch 3.2's decision 8), because a participant may start before the
   synchronizer calls `initialize`. The cost is that a wrong relay key also reads as a counter not
   yet created, and the reader idles. The open questions record the accept.
7. **A delivery that carries a cursor waits for room in the apply queue** (issue #161, added
   2026-09-19). `run::apply_stream` moves each delivery onto its worker's queue, which holds
   `run::QUEUE = 1024` deliveries (`run.rs:30`). At `dd943de` it used `try_send`, and a full queue stopped the
   node with "apply queue overrun" (`run.rs:437-446`). That rule suits the synchronizer's live
   gRPC stream, which must drain promptly, because §7 drops a subscriber whose channel is full. A
   resumed chain reader breaks the rule. It pages its whole backlog out of finalized history as
   fast as the RPC answers, while the worker applies each delivery through Neo4j. A participant
   that restarts more than `run::QUEUE` orders behind can fill the queue and exit. That is the case
   the cursor exists for. **Whether a real reader outruns the worker is not measured.** Each
   delivery also costs a relay `Fetch`. The rule holds whichever side is faster.

   **The rule is decided per delivery, by its cursor.** A `Delivery` whose `cursor` is `Some` goes
   onto the queue with `tx.send(..).await`, and so waits for room. A delivery with no cursor keeps
   `try_send` and the fatal overrun. Every delivery the chain reader builds carries a cursor
   (`reader.rs:400`), and every `SequencedMessage` converts into a delivery without one. So the
   gRPC path does not change. **Every caller of `apply_stream` passes the bound below**, as a new
   last argument, and plan 3.3a corrects an earlier sentence that said no caller changes. The reader has nothing
   upstream that drops it, and its own channel already waits on its consumer (`reader.rs:363`).
   The wait therefore reaches the RPC paging, which is where it belongs.

   **A worker that fails while the loop waits still stops the node.** The failed worker drops the
   queue's receiver, so the pending `send` returns `Err`. The loop then reaches the worker's own
   error, as the `Closed` arm does today.

   **The wait is bounded by `--fetch-timeout-ms`.** Without a bound, a worker that hangs without
   failing would stall a node fed by the chain, and nothing would report it. Today the overrun
   stops that node. A pending send frees as soon as one apply finishes. A send still waiting when
   the timeout passes therefore means one apply has taken that long. The node then stops with an
   ERROR saying that the apply worker made no progress. The pilot chose this bound on 2026-09-19.
   **The bound does not cover a blocked stderr.** The worker writes its events to stderr
   synchronously (`run.rs:5-11`), so a reader that stops draining that pipe stalls it. The bound's
   own ERROR then blocks on the same pipe, so that node neither stops nor reports. Issue #62
   carries that cause, and it predates this piece.

   **Four comments become false and must change with the code**: the doc comment on
   `Delivery.cursor`, which must say that a cursor also means "this delivery may wait"; the module
   doc at `run.rs:1-4`, "Local-queue overrun surfaces as an error"; `run.rs:439`, "Durable catch-up
   is deferred, so a full queue is an error"; and `run.rs:345-348`, which says an inline submit
   makes "the drain loop's queue" overrun. For a cursor delivery, that becomes the no-progress
   stop.

**A restart recovers the sequences it missed READING**, as long as the relay still holds the
payloads. **It does not recover a transaction it was in the middle of.** This piece persists no
pending state and no locks, per §17, so a replayed request is re-validated from scratch and
re-answered, and the mediator logs "response names no live aggregation" for a root it has already
settled. Nothing deduplicates that today. The open questions carry it.

### Configuration

Both binaries gain the same nine flags. `--ordering grpc` is the default, so every existing command line
behaves as it does today.

- `--ordering grpc|solana`
- `--rpc-url <url>` — the chain's JSON-RPC endpoint.
- `--relay <uri>` — the relay's gRPC endpoint.
- `--relay-key <pubkey>` — the relay's public key. **The counter's address derives from it**
  (`reader.rs:165`), the submitter verifies each receipt under it (`solana.rs:202`), and the
  order instruction names it (`solana.rs:210`). An earlier draft of this document left it out,
  and a participant then had no way to learn that key: it takes no `--relay-keypair`, and
  `--member-keys` names members rather than the relay. Branch 3.3b found the gap by compiling.
- `--keypair <path>` — this node's Solana keypair.
- `--member-keys <id=pubkey,...>` — the node-id-to-key map every reader uses.
- `--fetch-timeout-ms <n>` — how long a reader retries a fetch, a chain read, or a gap before it
  stops (branch 3.2's decision 11), and how long a delivery with a cursor waits for room in the
  apply queue. Default 30000.
- `--finality-timeout-ms <n>` — how long a submitter waits for its order to be resolved before it
  returns `OrderError::Unresolved`. Default 30000. It must exceed a blockhash's expiry plus
  finality, which measured about 15 s on this machine. It sets `Timing::finality_timeout`, which
  branch 3.1 left as a constructor argument with no default (its decision 13). The pilot chose the
  flag and the default on 2026-09-19. `Timing`'s other field, `poll_interval` (`solana.rs:112`),
  takes `--poll-interval-ms`, so the submitter polls for its order's status as often as the
  reader pages. That is decision 10 below.
- `--poll-interval-ms <n>` — how often the reader pages the signature history, and how often a
  submitter polls its order's status. Default 400.

The synchronizer gains two more, because it runs the relay:

- `--relay-keypair <path>` — the key the receipts are signed with, and the key the counter PDA is
  derived from.
- `--batch-dir <path>` — where the relay writes batches. The synchronizer creates the directory
  and its parents when it is missing, because `RelayService::new` needs it to exist. It refuses to
  start only when that creation fails.

**The synchronizer takes `--relay` too, pointing it at its own `--listen`** (the pilot,
2026-09-20). The alternative derived the address from `--listen`. The flag breaks under
`--listen 0.0.0.0:port`, and piece 2 moves the relay into its own process without a flag change.
The cost is a redundant flag two operators can make disagree, and no parse-time check can
compare a URI to a bare `host:port`.

**The demo and the tests generate every keypair at start-up and fund them from the local faucet.**
No key is committed to this repository. A deployment outside the demo funds its own keys, and a
node whose key holds too few lamports fails its first `order` with the RPC's own error.

**In `--ordering solana` the synchronizer runs the relay and the mediator, and starts no in-memory
sequencer.** The mediator keeps §13's four settings, including the wall-clock backstop: §5A's sixth
rule drops that clock only when several mediators exist, and this piece still has one.

### Error handling

| Fault | What happens |
|---|---|
| A delivery fails its proof, or the relay returns another batch | The node stops with an ERROR naming the sequence, the root and the relay, and exits non-zero. The relay lied, and applying anything further would apply what the chain never ordered. The reader reports it as `ReadError::Lied`. |
| A member's envelope counts more broadcasts before it than the broadcast leaf holds | `batch::interleave` answers `BeyondBroadcasts`, and the reader stops the node with `ReadError::Lied`, as in the row above. `verify` checks one leaf at a time, so only the merge can see this. Only a submitter colluding with the relay can order such a batch. |
| `Relay.Fetch` answers with any refusal, or the relay is silent or unreachable | The reader retries until `--fetch-timeout-ms`, then stops the node with `ReadError::Unserved`. The relay signed a receipt for this root, so any refusal to serve it is the relay's fault. An earlier draft retried only NotFound (branch 3.2's decision 12). The error names the relay's last answer, not the deadline's silence. |
| The RPC endpoint is unreachable | The reader retries in the same window, then stops with `ReadError::Unreadable`. The watermark does not move, and nothing is skipped. The same window bounds a gap too (branch 3.2's decision 11). |
| A later sequence is finalized and an earlier one is missing from the history | The reader holds its cursor and lists again. If the gap lasts past `--fetch-timeout-ms`, it stops the node with `ReadError::Gap` (branch 3.2's decision 10). The counter assigns sequences one at a time, so the chain holds the missing order and the history hides it. |
| `getSignaturesForAddress` rejects the remembered signature with error -32020 | The node stops. The ledger it remembers is gone, which a validator reset causes. |
| The `order` transaction's blockhash expires before it lands | No sequence is assigned, `submit` returns an error, and `SubmitCommands` reports it. The relay keeps a batch no sequence will ever name, which issue #128's retention rule must cover. |
| The submitter loses the RPC connection while waiting for finality | **This is not expiry, and an earlier draft conflated the two.** The transaction may still land. The submitter resolves it by signature before reporting failure, because otherwise it reports an error for a transaction every other node applies. If the finality timeout passes first, `submit` returns `OrderError::Unresolved`. With a signature, it says the order may still land. With none, the timeout passed before any transaction was built, and nothing was sent (branch 3.1's decision 18). **An earlier draft called a retry idempotent, and it is not.** Every submit draws fresh salts, so a resubmitted batch has a different root and takes a second sequence. A caller must not resubmit after an error as if nothing was ordered. Issue #152 carries a re-send of the one signed transaction, which the cluster would deduplicate by its signature. |
| A transaction mentions the counter but fails the reader's parse | The reader ignores it and does not advance its watermark. It is a stranger's transaction, not a gap. The same holds for a transaction that `getTransaction` cannot return at version 0, and for one that does not decode (branch 3.2's decision 20). Retrying those would let one stranger's transaction stop every node. |
| The apply queue is full | A delivery with a cursor waits for room ("Data flow: reading", point 7), for at most `--fetch-timeout-ms`, and the node then stops because the apply worker made no progress. A delivery without one, from the synchronizer's gRPC stream, stops the node with "apply queue overrun", as it does today. |
| The mediator's verdict fails to order | The mediator stops with an ERROR naming the root. A verdict that never reaches the chain strands every recipient's locks, and continuing would hide that behind ordinary traffic. |
| A signer the configuration does not name | A delivery with no envelopes, and one WARN. The mediator's deadline counts the sequence, as it counts every sequence today. |
| The program rejects an `order` | The transaction fails, no sequence is assigned, and the counter does not move. Failed transactions appear in the signature history, and the reader ignores them. |

**The relay writes each batch to `--batch-dir` before it answers `Store`.** A relay that restarts
would otherwise lose payloads whose roots are already ordered, and every node would then stop at
that sequence for good. **Nothing prunes that directory in this piece**, which the pilot accepted on
2026-09-12, and issue #128 carries the retention rule.

### What does not change

- **`SequencedMessage` keeps its three fields.** §7.1 says no further field is coming, and the
  reader builds the message locally rather than extending the wire.
- **The apply loop, the mediator's aggregation, the view tree and the confirmation codec keep their
  logic.** The store's schema gains one property, the reader's last signature. **The apply loop
  changes in three places and keeps its logic otherwise.** `apply_stream` takes any stream of
  deliveries, which the call-site facts above record. Its own submissions run in a spawned task,
  per the timing bullet below. PR #136 built that. A delivery with a cursor waits for queue room, per "Data flow: reading",
  point 7, and the gRPC path keeps its fatal overrun.
- **Their TIMING does change, and this is a design decision rather than a note.** `submit` now waits
  for finality, and both loops call it inline. **The mediator calls it from two places, and the two
  sit at different depths.** `submit_verdict` (`:775`) is called at `mediator.rs:652`, inside
  `handle_payload`. `run` awaits `handle_payload` at `:592`, in the body of the `select!` arm that
  `inbox.recv()` completes. `submit_addressed_verdict` (`:721`) is called at `:794`, inside
  `settle_finished` (`:786`). `run` awaits `settle_finished` at `:604`, after the arms and in the
  same iteration. **Neither call blocks a `recv()` already in flight.** Both hold the loop before it
  reaches the next one, which is the harm. **Three earlier drafts each got this wrong.** The first
  put both calls in the `select!`. The second put neither there. The third had the inner call
  blocking `inbox.recv()` itself. All three reached the right conclusion, because both calls stall
  the loop whichever way the shape is described. `run.rs:329` is inline in the apply loop. A
  mediator that blocks for a finality wait drains no inbox, runs no `on_sequence` and services no
  tick. Its deadlines then fire late and its bounded channel can fill, and §7 drops a subscriber
  whose channel answers `Full`. **So ordering moves off the loop.** Each loop hands the submission
  to a task and continues. The reader's own stream is what tells it the submission landed.
  **The line numbers above were read at `842656e`, and decision 9 is now built.** At `dd943de` the
  apply loop spawns its response submit (`run.rs:344-356`). Both of the mediator's verdict paths
  spawn onto its `in_flight` set: `submit_addressed_verdict` (`mediator.rs:796`) and
  `submit_verdict` (`mediator.rs:852`). Neither loop awaits a submit inline any more.
- **`check_watermark` keeps its meaning**, because every node still sees every sequence, and a
  sequence with nothing addressed to it still advances the watermark.
- **§19's first point stands.** Its reasoning was that a chain publishes the transaction count
  regardless, and this piece is that chain.

---

## Testing

**The gate for the existing suite is that it does not change.** `cargo check --workspace
--all-targets` exits 0, and no test that existed before this piece is lost. An earlier draft
said the groups keep their counts, which new tests in those groups make false. **That command is the gate,
not a call-site count**: test targets are not built by `cargo build --workspace`, so a count can
look right while the suite does not compile.

**A validator group runs against a local Solana validator, and it runs alone.** An earlier draft
called it the seventh group, which was right when written. Six groups existed then, and the
sixth was `just test-contracts`. That group has since joined the workspace group, and `CLAUDE.md`
now lists the validator group as the sixth. `solana-test-validator` starts with `--reset`,
`--bpf-program <address> <so>` and `--ticks-per-slot 8`. The group's tests poll at 50 ms,
except the one that counts pages, for the reason the Constraints give. Two Docker groups already fail when run together, and a
validator is one more heavy process.

**`cargo xtask build-program` builds the program and its test probe, and copies both `.so` files
into the fixture directory.** No other task runs it. `cargo xtask demo-layer3-up` already
rebuilds the six `.wasm` fixtures, and `CLAUDE.md` records how much confusion that causes. A
second silent fixture rewrite would double it. **Both `.so` files are committed**, because branch
two measured the build as byte-reproducible. So the validator group needs no build step of its
own. An earlier draft said the demo rewrites the `.wasm` fixtures only "on a machine that has
`rust-src`". Issue #30 measured that `rust-src` moves no byte of today's six guests.

- **`batch.rs`, unit tests.** One sabotage per path: a changed payload, a changed
  broadcasts-before count, a changed salt, a dropped envelope, another member's proof, and a proof
  checked against another member list. An earlier draft listed a changed position, a wrong recipient
  id and a forged absence, which the per-member tree has no place for. **Every fixture carries a
  multi-recipient envelope, a broadcast, a member with no envelopes, and non-zero
  broadcasts-before counts.** A fixture whose value equals what a dropped field decodes to proves
  nothing, which is the lesson of five separate defects recorded in `CLAUDE.md`.
- **The program, on LiteSVM 0.16.0 with its `precompiles` feature**, loading the built `.so`.
  **The test builds instruction bytes by hand**, the way the production client must, because Anchor
  and LiteSVM carry different majors of the address type and no typed encoder spans both.
  One test per rule: the counter starts at 0, the return value is little-endian, a missing receipt
  is rejected, a receipt over another root is rejected, a receipt by another key is rejected, a call
  through CPI is rejected, and an `order` followed by another instruction is rejected.
- **Two of those tests exist already, in throwaway form, and their shape is what the plan should
  reproduce.** A spike on 2026-09-12 wrote both against the real program and the real precompile.
  **The forgery test carries its own control**: the same transaction is sent to a deliberately
  unpinned instruction, which must accept it, and to the pinned one, which must reject it with the
  index guard. Without the accepting half, a green test proves only that something failed. **The
  replay test asserts the specific error**, not merely that the transaction failed, because an
  `is_err()` that never reads the error passes for any reason at all.
- **The reader and the finality gate, against the validator.** A reconnect replays without a gap,
  several orders in one slot are applied in counter order, an unknown signer yields an empty
  delivery, and a transaction that is confirmed but not yet finalized is not delivered.
- **An adversarial relay**, in the way `adversarial-guests/` supplies adversarial guests. It
  tampers with a payload, drops an envelope, returns another batch, and
  **withholds the broadcast leaf while serving a valid proof for the node's own** — which is the
  attack that hides a verdict. It also serves an own leaf whose count runs past the broadcasts.
  Each must stop the node with the error the error-handling table names. An earlier draft had it
  claim a false absence, an attack the per-member tree removed.
- **The paths the error table and the prose promise, each with a test.** From the table: a fetch
  that never answers stops the node at `--fetch-timeout-ms`; a pruned ledger answering `-32020`
  stops the node; an unreachable chain stops the reader at the same timeout; a hidden order stops
  it with `Gap`; a transaction the RPC cannot return as an order is skipped; an order not resolved
  in time is `Unresolved`; and a gRPC delivery that finds the queue full stops the node with the
  overrun. From the prose: the relay restarts and still serves a batch whose root is already
  ordered; a second `initialize` fails; and a relay returning a root that differs from the
  submitter's own is refused at submit time. Branches 3.1 and 3.2 built all of these except the
  gRPC overrun, which the #161 tests below cover.
- **The three rows the repair added, which an earlier draft left untested.** A submitter that loses
  its RPC connection resolves the transaction by signature before reporting failure, and does not
  report an error for a transaction that landed. A transaction mentioning the counter but failing
  the parse is ignored without moving the watermark. **A verdict that fails to order stops the
  mediator** — that row is the only safety net decision 9 leaves, so it is the one test that must
  exist before decision 9 can stand.
- **A backlog larger than the apply queue, three times** (issue #161). Each test drives
  `apply_stream` with a stream of `4 × run::QUEUE` deliveries, which is 4096, with no envelopes
  and a Neo4j store. **Each holds the worker on delivery 0 by making the store hang**, for example
  by pausing its container. A store that refuses a connection is the wrong fault: it fails the
  worker, which is the worker-failure path, not the bound. The hold makes each outcome
  deterministic. Without it, the result depends on whether the drain outruns thousands of Neo4j
  writes. That is likely, since `tokio_stream::iter` yields only through tokio's cooperative
  budget, but nothing guarantees it.
  1. **No cursor, the control.** The node must stop with the overrun. This is also the first test
     of the gRPC overrun, which no test reaches today.
  2. **Every delivery carries a cursor, and the store is released after a pause.** Every sequence
     must apply, and the watermark must reach the last one. A sabotage row restores `try_send` for
     a delivery with a cursor, and this test must then fail with the overrun.
  3. **Every delivery carries a cursor, and the store is never released.** The node must stop with
     the no-progress error once `--fetch-timeout-ms` passes.

  None of them needs a validator, so all three run in the `altcanton-participant` group. The pilot
  chose the 4096-delivery shape on 2026-09-19. The hold came from the second review round. The
  harness `apply_items` wraps its run in a 60 s timeout (`apply_loop.rs:834`), and nobody has
  measured how long 4096 applies take. The plan measures it and sizes that timeout.
- **End to end**: two participants and the mediator on the validator, running the demo's
  transactions to a verdict each. **Then one participant stops, more than `PAGE` orders pass, and it
  resumes from its cursor**, applying every missed order. `PAGE` is 1000 (`reader.rs:51`). This run
  joins the reader, `apply_stream` and a Neo4j store, which branch 3.2 left to 3.3. It also covers
  paging past one page, which no test reaches today (branch 3.2's accept 7). The pilot chose this
  on 2026-09-19.

**Every test is watched failing, either before its code or by sabotage after it.** A test for one
of the program's four rules is worth nothing until that rule's absence turns it red. An earlier
draft asked for red before the code every time. Branches two, 3.1 and 3.2 wrote each test with
its code, and then failed it by sabotage (branch 3.2's decision 22). A test that calls a signature
its own task introduces cannot fail before that code exists, except by not compiling.

### What a passing state looks like

1. `cargo xtask demo-layer3-up solana` runs the demo against a local validator, and every transaction
   draws a verdict. The task takes the ordering as a parameter, defaulting to `grpc`, and passes
   it to the example as `--ordering`.
2. Each participant's applied sequences match the counter's own order.
3. No test that existed before this piece is lost, and `cargo check --workspace --all-targets`
   exits 0.
4. An adversarial relay cannot make a node apply anything, and it always stops the node.
5. `cargo xtask lint` exits 0, and its workspace line warns at the seven pre-existing locations
   and no others.

---

## Open questions and accepted gaps

**Piece 2 must decide the submitter graph before it puts an ordering account on a public chain.**
On a local validator the leak costs nothing, and that is the only chain this piece allows. A public
chain records, for ever, which pseudonym submitted each transaction and how many answered it.

**Three properties cannot all hold at once, and this design took the first and the third.**

1. A public chain decides the order.
2. Observers cannot link submissions to a submitter.
3. The relay takes no part in ordering.

A fresh key per order buys the second property, and then somebody must pay that key's fees. If the
relay pays, it signs, and a relay that signs can delay one submitter: the third property goes.
**The mitigation that keeps all three in reach is to move sender authentication off the chain**,
into a signature inside the delivered message, checked against `--member-keys`. The chain key is
then a throwaway, and only the fee payer decides how much unlinkability survives.

**Nothing in this piece forecloses that.** The wire does not change, §4 keeps signatures additive,
and the `Orderer` trait is where a different submission path would sit.

**Five accepts carry the date 2026-09-12.** Three were the open questions the pilot took as
proposed, and they are the numbered points immediately below. Two more came out of the repair — a
restart re-answering a transaction, and a replayable signed `Fetch` — and sit at the end of this
section. Each is recorded with what it accepts and why.

1. **The relay persists batches to `--batch-dir`, and nothing prunes them.** I chose persistence
   while writing this document, because an in-memory relay that restarts stops the whole network at
   the next sequence. Pruning needs a retention rule, and a node offline longer than the retention
   window cannot recover. **Accepted by the pilot, 2026-09-12: the directory grows in this piece,
   and issue #128 carries the rule.** That issue must answer three things — how long a batch is
   kept, whether the window is measured in time or in sequences, and what a node does when it asks
   for a batch that was pruned. Today it retries to its timeout and then stops, which it cannot
   tell apart from a relay that is lying.
2. **`initialize` has no authority and no update path.** The first caller sets `counter.relay`, and
   a new relay key means a new counter that starts at 0. **Accepted by the pilot, 2026-09-12.**
   Rotating that key silently starts a second sequence space, and nodes pointed at the two counters
   would disagree about everything with no error anywhere. The accept holds because the property is
   also what gives each test run a clean sequence, and because piece 2 rewrites this account when
   several relays arrive. A production deployment needs the authority and the update path first.
3. **The `--member-keys` map is a second static map beside `--party-map`.** Two processes configure
   both, and nothing compares them, which is the same weakness §20 already records for the party
   map and the mediator's identifier. **Accepted by the pilot, 2026-09-12**, on the ground that only
   the topology ledger closes it. **The accept's cost changed after it was taken.** The pilot took
   it when a wrong row would misattribute a sender or skip a member's sequences as an unknown
   signer. Since branch two, the batch root commits to the member list. A missing or extra row
   therefore changes that node's list. Every delivery it reads fails its proof, so that node stops,
   and the relay refuses its own `Store` calls. Nodes whose maps agree continue. A wrong key
   under a right id still misattributes or skips. A start-up cross-check catches some mismatches
   and not the ones that matter, which is the argument §19's fourteenth point already made. **Issue
   #151 is related and open**: a member-list change strands every stored batch. Its fix changes
   `relay.proto`, and the pilot left it out of branch 3.3 on 2026-09-19.

**Ten decisions were mine — eight taken while writing, the ninth while repairing, and the tenth in
the 2026-09-19 amendment. The pilot took the tenth on 2026-09-19, and none of the others.** Each
names its alternative. Decision 7 is now settled by a measurement, and the others remain
proposals.

**All ten are built into the Design.** The flag list gives decisions 1 and 4 as defaults, gives
decision 6 in the line that adds the synchronizer's two extra flags, and gives decision 10 in its
`--poll-interval-ms` line. The error table gives
decision 3 and the Constraints give decision 2. The PDA seeds give decision 5, the trait gives
decision 8, and the timing bullet in "What does not change" gives the ninth. Overturning any of
those edits the Design as well as this list. The seventh joined them when branch two measured the
`.so` build as reproducible, and the Constraints now commit it. An earlier draft claimed the ninth
alone was built in, and called the other eight proposals.

1. **The project keeps two ordering paths.** `--ordering grpc` stays the default, and the in-memory
   sequencer stays beside the chain. The alternative is to replace it, leaving one path.
   **Proposed: keep both**, because every group except the validator group then runs without a validator. Piece 2
   revisits it.
2. **The reader polls, and never subscribes.** The alternative is `logsSubscribe` for latency, with
   paging as the repair path after a disconnect. **Proposed: poll in this piece.** A subscription
   cannot replay, so the paging path has to exist either way.
3. **Every fault stops the node.** The alternative is to retry without limit and stay up.
   **Proposed: stop.** A node that continues past a lie applies what the chain never ordered. Issue
   #61's complaint, that a stopping participant exits like an orderly shutdown, applies unchanged.
4. **`--fetch-timeout-ms` defaults to 30000.** Branch 3.2 measured one `Fetch` at 1.1 ms against
   this machine's honest relay, and left the default to 3.3. **Proposed: keep 30000**, because the
   timeout also bounds a chain read, a gap and the wait for apply-queue room, and none of those
   is measured.
5. **The counter's address derives from the relay's key.** A new relay key therefore starts a fresh
   sequence space at 0. That is what test isolation wants and what a production network must never
   do by accident. The alternative is a fixed address with an update instruction. **Proposed: keep
   it for this piece**, beside open question 2.
6. **The relay runs inside the synchronizer process.** The alternative is its own binary.
   **Proposed: keep one process**, and expect piece 2 to split it, because several relays are that
   piece's point.
7. **The built `.so` is committed as a fixture, because it reproduces.** The alternative is to
   build it during the test run and ignore it in git. The measurement decided it: three checkout
   paths and two `cargo-build-sbf` versions gave one hash on 2026-09-15. The six `.wasm` fixtures
   depend on the absolute build path, which is issue #30, and the `.so` files do not.
8. **`Orderer` carries only `submit`.** Reading sits outside the trait, so each caller wires its own
   stream. The alternative is a trait with both halves. **Proposed: keep one method**, because the
   two implementations differ in shape on the reading side and nothing yet needs them uniform.
9. **Ordering moves off the mediator's loop and the apply loop.** I took this while revising, after
   a lens showed that `submit` now waits for finality and both loops call it inline. The alternative
   is to keep the inline call and argue the wait is bounded. **Proposed: hand the submission to a
   task**, because a blocked mediator misses its own deadlines and can be dropped as a slow
   subscriber. The cost is that a submission's failure arrives out of band, which is why the error
   table now gives the mediator a stop.
10. **The submitter polls its order's status at `--poll-interval-ms`.** Branch 3.1 left
    `Timing::poll_interval` without a flag or a default. The alternative is a flag of its own.
    **The pilot took it on 2026-09-19: share the reader's flag**, because both poll the same chain
    at the same slot rate, and one flag fewer is one mismatch fewer.

**One gap this revision opens, and the pilot accepted it on 2026-09-12.**

- **A restart re-answers a transaction it was in the middle of.** No pending state and no locks
  persist, so a replayed request is validated again and responded to again, and the mediator logs
  a response naming no live aggregation for a root it has settled. Nothing deduplicates it.
  **Accepted by the pilot, 2026-09-12.** The cost is bounded: a duplicate response reaches a
  mediator that ignores it with a warning, and the re-validation is work rather than a wrong
  answer. It is not new in kind either — delivery was live-only before, so a restarting node simply
  missed those sequences — but a chain that replays order makes it reachable where it was not.
  Persisted pending state is what closes it, and §17 puts that outside this piece.

**Two gaps the 2026-09-19 amendment found.**

- **A wrong relay key reads as a counter not yet created.** A missing counter reads as 0, so a
  participant may start before the synchronizer initializes, and a key that derives the wrong
  address looks the same. **Accepted by the pilot, 2026-09-19, with a WARN.** A participant that
  finds no counter logs one WARN naming the address it derived, and keeps waiting. A check that
  refuses a wrong key would need the relay to report its key, which changes `relay.proto`.
- **A worker that hangs without failing would stall a node fed by the chain.** #161's rule opened
  this gap. **The pilot closed it on 2026-09-19** with a bound on the wait, given in "Data flow:
  reading", point 7.

**One limit is inherited, and one is introduced.**

- **Inherited: the transport has no TLS and no authentication (§17).** The relay is also trusted for
  availability, which is the premise of the guarantee this approach buys.
- **Introduced: a signed `Fetch` can be replayed by whoever can read the network.** The signature
  stops a stranger from asking for another node's envelopes, and it does not stop a replay of a
  request already seen. No signed `Fetch` existed before this piece, so this piece opens that window rather than
  inheriting it. **Accepted by the pilot, 2026-09-12.** Closing it needs a nonce or a challenge,
  which costs a round trip on every fetch. The accept holds because the transport is plaintext
  localhost with no TLS at all, so an attacker who can replay a request can already read the reply
  it replays — the signature raises the bar from "anyone who knows a node id" to "anyone on the
  wire", and TLS is what raises it further.

**Five facts were to be measured before the plans depended on them.** Branches two to 3.2 answered
four, and the facts table records them. One stays open.

- **The finality time at `--ticks-per-slot 8`: measured.** An earlier draft derived 1.6 s from the
  default tick rate: 8 ticks of 6.25 ms make a 50 ms slot, and 32 slots make 1.6 s. That figure is
  false. A slot there takes about 73 ms, and one submit took 2.39 s to 2.73 s from call to
  finalized sequence, over five runs.
- **The resolve of `solana-client` 4.2.2 and `litesvm` 0.16.0 against this workspace's lockfile:
  settled.** Branch 3.1 locked both in the root `Cargo.lock`, and the workspace builds.
- **The client API for an Ed25519SigVerify instruction with a signature made earlier: settled.**
  `solana-ed25519-program` 3.0.0 provides `new_ed25519_instruction_with_signature`
  (`solana.rs:78`).
- **Whether an Anchor build is byte-reproducible on this machine: measured, and it is.** The
  Constraints give the measurement, and both `.so` files are committed.
- **The release trains, rechecked 2026-09-20: the stable release is still Agave v4.2.2.**
  `gh release list --repo anza-xyz/agave` marks v4.2.2 `Latest` and v4.3.0 `Pre-release`. The
  4.3.0 tag was cut on 2026-09-18, where this document recorded 4.3.0-rc.1 in flight on
  2026-09-12, so that train advanced without being promoted. **Read the status column, not the
  date**: a first reading of this recheck saw 2026-09-18 and called 4.3.0 released. **This
  project stays on 4.2.2**, which is both the validator this machine runs and the version the two
  `.so` fixtures were built against. Moving to 4.3.0 is a pin change and gets a commit of its own.

**The plan should run this in three branches, as 3d ran in four.** The first takes the `Orderer`
trait and proves the existing suite unchanged. The second takes the program and `batch.rs`, which
need no relay. The third takes the relay, the reader and the demo. Each is independently
reviewable, and only the third needs a validator. The third ran as three plans. Plan 3.1 took the
relay and the submitter, and plan 3.2 took the reader and its cursor. **The pilot split 3.3 in two
on 2026-09-19.** Plan 3.3a takes issue #161 and issue #84's verdict swap, which need no validator.
The 3d design's §10 records how #84 closes. Plan 3.3b takes the flags, both binaries' wiring,
`initialize`, the wrong-key WARN, the demo and the end-to-end resume. It also moves the
validator harness into `altcanton-chain`, so that `altcanton-participant`'s resume test shares
one copy.

---

## The facts this design rests on

**This section exists because the facts move.** §5A asks for exactly this recheck, because its own
four facts were read on 2026-08-24 and three of them had changed by 2026-09-11. Each row below
names what was read and when.

| Fact | Source | Read |
|---|---|---|
| A transaction holds at most 1232 bytes; the v1 format raises it to 4096 | solana.com/upgrades/larger-transaction-sizes | 2026-09-11 |
| Finalized is the only irreversible level, about 32 slots after confirmed | solana.com/docs/rpc | 2026-09-11 |
| An account subscription sends at most one notification per slot, and no subscription replays after a disconnect | `rpc/src/rpc_subscriptions.rs` at agave v4.2 | 2026-09-11 |
| `getSignaturesForAddress` pages newest first, and defines no order within a slot | solana.com/docs/rpc/http/getsignaturesforaddress | 2026-09-11 |
| Agave v4.2.2 ships `solana-release-aarch64-apple-darwin.tar.bz2` | `gh release view v4.2.2 --repo anza-xyz/agave` | 2026-09-11 |
| `--bpf-program`, `--reset` and `--ticks-per-slot` exist | `validator/src/cli.rs` at agave v4.2.2 | 2026-09-11 |
| `anchor build` defaults to `--tools-version v1.57` | `cli/src/lib.rs:82` at otter-sec/anchor v1.2.0 | 2026-09-12 |
| avm resolves only the Anchor version, from `Anchor.toml`, `.anchorversion`, the program manifest, or the global default | `avm/src/resolve.rs` at v1.2.0 | 2026-09-12 |
| `anchor build` needs no Node; every Node call sits in `init`, gated on the test template | `cli/src/lib.rs` at v1.2.0 | 2026-09-12 |
| Anchor serializes a non-unit return value with borsh into `set_return_data` | `lang/syn/src/codegen/program/handlers.rs` at v1.2.0 | 2026-09-11 |
| `anchor-client` 1.2.0 requires `solana-rpc-client ^3.0.14` | crates.io API | 2026-09-11 |
| Agave pins the 4.x majors of `solana-message`, `solana-transaction` and `solana-program`, at v4.2.2, at 4.3.0-rc.1 and on `master` | agave `Cargo.toml` at v4.2.2 and at `master`; crates.io dependency listing for `solana-rpc-client` 4.3.0-rc.1 | 2026-09-12 |
| `solana-client` is the crate Solana's Rust client documentation names, and `solana-sdk` 5.0.0 requires the 5.x majors no published client or LiteSVM accepts | solana.com/docs/clients/rust; crates.io dependency listings for `solana-client` 4.2.2, `solana-sdk` 5.0.0 and `litesvm` 0.16.0 | 2026-09-12 |
| The Ed25519 precompile is `Ed25519SigVerify111111111111111111111111111`, is not callable by CPI, and must be checked by instruction introspection | solana.com/docs/core/programs/precompiles | 2026-09-12 |
| The instructions sysvar offers `load_current_index_checked`, `load_instruction_at_checked` and `get_instruction_relative` | docs.rs/solana-instructions-sysvar | 2026-09-12 |
| Solana's installation documentation recommends avm | solana.com/docs/intro/installation/dependencies | 2026-09-12 |
| **The ed25519 offsets carry three instruction-index fields, and `get_data_slice` resolves each against another instruction unless it is `u16::MAX`** | `precompiles/src/ed25519.rs:81-95` at agave v4.2.2 | 2026-09-12 |
| **A receipt check that reads the bytes without pinning those indices ACCEPTS a forged receipt; pinning them rejects it with the index guard** | a throwaway Anchor program and LiteSVM tests, kept nowhere | 2026-09-12 |
| **A relay signature over the bare root is replayable by any submitter; signing `root ‖ submitter` is not** | the same spike, rejecting with the submitter guard | 2026-09-12 |
| **LiteSVM registers no Ed25519SigVerify program without its `precompiles` feature**, and every transaction carrying a receipt then fails `InvalidProgramForExecution` | the same spike | 2026-09-12 |
| **`anchor-lang` 1.2.0 and `litesvm` 0.16.0 carry two majors of `solana-address`, `solana-instructions-sysvar` and `solana-pubkey`** | `cargo tree -d` on a scratch crate holding both | 2026-09-12 |
| **`anchor-lang`'s `solana_program::sysvar::instructions` has no `ID` and no introspection, and there is no `ed25519_program` module**; both live in `solana-instructions-sysvar` and `solana-sdk-ids` | the compiler, building the spike | 2026-09-12 |
| **An `async fn` trait method yields a future that is not `Send`, so `tokio::spawn` rejects it; `fn … -> impl Future + Send` compiles** | the compiler, on a ten-line crate | 2026-09-12 |
| `get_instruction_relative` returns an error when the relative index is out of bounds, and a different one when the account is not the sysvar | docs.rs/solana-instructions-sysvar | 2026-09-12 |
| `anchor build` writes its TypeScript IDL through a pure-Rust `idl_ts`, so it needs no Node | `cli/src/lib.rs:3704` at v1.2.0 | 2026-09-12 |
| `TRANSACTION_LEVEL_STACK_HEIGHT` is 1 and sits at the crate root; `get_stack_height` sits behind the `syscalls` feature | docs.rs/solana-instruction/3.0.0 | 2026-09-12 |
| **At `--ticks-per-slot 8` a slot takes about 73 ms, and one submit takes 2.39 s to 2.73 s from call to finalized sequence** | branch 3.1's validator tests on this machine. Plan 3.1 gives 2.39 s to 2.60 s from its own runs; `CLAUDE.md` gives the range over five runs, quoted here | 2026-09-17 and 2026-09-18 |
| **A send that never reaches the cluster expires after 11.1 s to 12.4 s** | `a_send_that_never_reaches_the_cluster_expires_with_no_sequence`, over the five runs `CLAUDE.md` records. Plan 3.1 gives 11.0 s to 12.3 s from its own runs | 2026-09-17 and 2026-09-18 |
| **`getSignaturesForAddress` with `until` keeps the counter's order within a slot on Agave 4.2.2**: six orders landed in one slot, and a reader resumed after any one of them received exactly the rest | branch 3.2's validator tests | 2026-09-19 |
| **The two `.so` fixtures build byte for byte alike** across three checkout paths and `cargo-build-sbf` 4.1.0 and 4.3.0 | branch two, rebuilding under one `CARGO_HOME` | 2026-09-15 |
| **`solana-client` 4.2.2 and `litesvm` 0.16.0 resolve together in the root `Cargo.lock`** | branch 3.1, building the workspace; both versions stand in `Cargo.lock` at `dd943de` | 2026-09-17 |
| **`solana-ed25519-program` 3.0.0's `new_ed25519_instruction_with_signature` builds the receipt instruction from a signature made earlier** | branch 3.1's submitter (`solana.rs:78`), whose orders the program accepts in the validator tests | 2026-09-17 |
| **1001 orders take 19.62 s on this machine**, in waves of 200 concurrent submits, with zero failures | branch 3.3b's throwaway throughput probe, deleted after it ran | 2026-09-20 |

**At least three claims in this document rest on reasoning, not measurement.** One: a resumed
reader can outrun the apply worker, which is why #161's rule exists. The rule holds either way,
and the reasoning about when a queue send frees rests on tokio's documented channel semantics.
Two: the 30000 ms defaults. `--finality-timeout-ms` is about twice the slowest measured case. A
fetch measured 1.1 ms, so `--fetch-timeout-ms` is far above it, and it is unmeasured where it
bounds a chain read, a gap or the queue wait. Three: the
within-slot order that `getSignaturesForAddress` returns, which is Agave's behaviour, not a
documented guarantee. The reader therefore sorts by sequence and stops on a gap rather than
trusting it. The 1.6 s finality figure was the one inference in the first draft, and it was
measured false.

**An earlier draft disclaimed a second inference that the body no longer makes** — that the whole
transitive dependency tree adds no second major of hyper, http, rustls or prost. The Constraints
now name `solana-client` as the umbrella that owns its own component set, so that sentence had no
target left. A correction pointing at nothing is worse than none, because the next reader spends
the time looking for what it corrects.

**How this document's claims were established, counted.** Thirty-three rows stand above. **Thirteen
were established by building or running something and watching what happened** — the forged
receipt accepted and then rejected, the replay, LiteSVM's missing precompile, the split crate
majors, Anchor's absent re-exports, the non-`Send` future, the six rows the 2026-09-19
amendment added, and branch 3.3b's throughput measurement. One comes from a release listing. The
other nineteen come from reading a primary
source.

**Before any branch was built, every defect worth the name came from the first six of those
rows.** Four verification lenses read the prose first and reached the receipt's weakness by
argument; only building it proved the argument right. Building the branches then found more: the
73 ms slot, the retry that is not idempotent, the open `Store`, and the third copy of the program
address. An earlier draft of this paragraph said
fourteen and seven, which accounted for twenty-one of twenty-six rows — a miscount in the very
sentence claiming to count.
