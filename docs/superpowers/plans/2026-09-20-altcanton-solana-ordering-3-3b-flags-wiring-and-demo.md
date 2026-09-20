# Solana Ordering, Branch 3.3b: the Flags, the Wiring and the Demo — Implementation Plan

**Goal:** both binaries run the Solana ordering path under `--ordering solana`, the demo runs on a
local validator, and a participant that restarts more than one history page behind applies every
order it missed.
**Architecture:** one parser, `altcanton_chain::config`, owns the nine flags both binaries take.
Each binary keeps its own argument loop and hands an unrecognised flag to that parser. The
participant builds a chain reader and a `SolanaOrderer` where it built a gRPC stream and a
`SequencerClient`, and one generic function serves both. The synchronizer binds `--listen` to the
relay, calls `initialize` at start-up, and feeds its mediator from the chain.
**Spec:** `docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`, "Configuration",
"Data flow: reading" point 6, and the testing bullets "An adversarial relay", "The reader and the
finality gate" and "End to end".
**Execution:** relay — eight tasks, and Tasks 5 to 8 consume what Tasks 2 to 4 produce. One
`implementer` agent per task, dispatched in order, reviewed between. Task 8's detail alone is
larger than this session should hold.

**Two spikes stand behind this plan.** The first built Tasks 2 to 6 before a line of it was
written. The second built Task 8's `Net` and both its tests, after two rounds of review lenses
found that half unbuildable as specified. **Neither spike's code is kept** — its value is the code
blocks and the measurements below.

**A spike on 2026-09-20 built Tasks 2 to 6 in a worktree of `main` at `f1c145c`**, on the local
branch `worktree-spike-3-3b`.

**Which blocks ran, exactly.** `altcanton_chain::config`, both `config.rs` edits, both `main.rs`
files and the `testing` module move all compiled. **A lens diffed two of those blocks against the
spike's files** — `altcanton-chain/src/config.rs` and `altcanton-participant/src/main.rs` — and
found them byte-identical.

**Five blocks did not run, and two lenses named each by reading the worktree.** Task 2's append to
`crates/altcanton-sync/tests/config.rs`, which is unmodified in the spike; Task 3's `fund`/`fund_at`
split, which still holds the unsplit `fund`; Task 4's WARN arm and its tests; Task 4's
`already_created`, which repairs added after the spike, so the spike still carries the inline
`Err(OrderError::Failed { error, .. }) if error == ALREADY_IN_USE` arm; and Task 6's
`check_relay_key`, which is why `altcanton-sync/src/main.rs` is **not** in the byte-identical list
above — the spike holds `if relay_key != chain.relay_key` there instead.

**No test in Tasks 4 or 7 ran**: each needs a validator, Docker, or both.

**Task 8 is different: a second spike built and ran it**, on 2026-09-20, after round two of the
lenses found its `Net` unbuildable. Its `Net`, both tests and sabotage row F2 all ran, and the
numbers are in the facts table. **Step 1's mediator and verdicts were not built**, and Task 8 says
so where it matters.

**Nine parse tests ran and passed**, in a throwaway `tests/spike_config.rs` that was deleted, not
in `tests/config.rs`. **Task 2 specifies twelve for that file**, because repairs added a
defaults test and a `--finality-timeout-ms` test, and three of the nine were renamed. The nine are
the subset the spike proved, not the set Task 2 asks for.

- `cargo check --workspace --all-targets` exits 0 with no `warning` line.
- `cargo clippy --workspace --all-targets` warns at **seven locations**, the seven `CLAUDE.md`
  records. None sits in a file this branch touches.
- **The blast radius of making `--synchronizer` optional is three lines, and `git grep` is what
  says so.** `git grep -n '\.synchronizer' f1c145c` names `main.rs:50`, `main.rs:53` and
  `tests/config.rs:14`. **An earlier draft of this plan said one line**, because the spike measured
  it with Task 5's rewritten `main.rs` already in the tree. A number measured in one tree state
  does not hold in another, and a lens caught it. Task 2 therefore adapts the two `main.rs` lines
  as well, so that every commit on this branch compiles.
- **The workspace group passes 648 at `f1c145c`, and 652 from Task 2 on.** The spike also passed
  648, which is why an earlier draft of this line said Tasks 2 to 6 add no test to that group.
  **That was true of the spike and false of the plan**: the spike never wrote Task 2's four
  `altcanton-sync/tests/config.rs` tests, and `altcanton-sync` is in the workspace group. Measured
  by Task 2's own run. It then runs 655 after Task 4, and **662 after Task 6**: Task 4 adds three
  non-`#[ignore]`d tests, Task 5 three, and Task 6 four. **Recount at each task rather than
  quoting this line** — every task so far has moved it, and every brief that quoted a stale
  figure was wrong by the time it was read.
  **Plan 3.3a recorded 647 for this group**, measured in its own worktree before the merge. The
  number on `main` is 648, and that is the baseline a later task compares against.
- **1001 orders took 19.62 s**, in waves of 200 concurrent submits, with zero failures. A wave of
  50 took 2.62 s and a wave of 200 took 3.42 s, so a wave costs about one finality round trip
  whatever its size. This is what makes Task 8 affordable.
- Nine parse tests ran and passed. **One of them went red first and found a real defect**, which
  Task 2 carries: `resolve()` reported a missing `--keypair` before the `--synchronizer` conflict,
  so the error named a flag the operator never typed.

---

## Scope of this branch

**The pilot split branch 3.3 in two on 2026-09-19.** This is the second half. Plan 3.3a took
issue #161 and issue #84, and merged as `f1c145c`.

**In this branch:**

- The design amendment: `--relay-key`, and the decisions this plan records (Task 1).
- The nine shared flags, and both binaries' parsers (Task 2).
- The validator harness, moved so that two crates share one copy (Task 3).
- `initialize` at start-up, and the wrong-key WARN (Task 4).
- The participant binary's wiring, `--fetch-timeout-ms` included (Task 5).
- The synchronizer binary's wiring: the relay, the mediator's chain inbox, no sequencer (Task 6).
- `cargo xtask validator`, `validator-stop`, and `cargo xtask demo-layer3-up solana` (Task 7).
- The end-to-end resume past `PAGE`, as a seventh test group (Task 8).

**Not in this branch:** issue #151, which the pilot left out on 2026-09-19. Issues #62, #128,
#165, #166 and #167 stay open, and the Accepted gaps section names each one.

---

## Decisions this plan takes

### The pilot's

**Decisions 1, 2 and 3 are recorded in `current-state.md`, not in the design or in 3.3a's plan.**
The pilot took them on 2026-09-19, after 3.3a's plan was written, and the session that executed
3.3a relayed them. Task 1 does not move them into the design, because the design describes the
piece and these three describe how this branch is tested and driven.

1. **The resume test is a seventh test group in `altcanton-participant`, marked `#[ignore]`, run
   alone** (2026-09-19). It needs a validator and Docker together, which no existing group allows.
2. **The validator harness moves into a feature-gated `testing` module of `altcanton-chain`**
   (2026-09-19), so both crates share one copy rather than two that drift.
3. **New `cargo xtask validator` and `validator-stop` tasks run the demo's chain**, as the Neo4j
   tasks do (2026-09-19). `demo-layer3-up solana` calls the first.
4. **`--finality-timeout-ms` is a flag, default 30000** (2026-09-19).
5. **The design's decision 10 is the pilot's**: the submitter's status poll shares
   `--poll-interval-ms` (2026-09-19). Plan 3.3a's Task 1 already recorded it.
6. **The synchronizer takes `--relay`, as the design's flag list says** (2026-09-20). It points
   the flag at its own `--listen`. The alternative derived the address from `--listen`, which the
   3.3a session preferred. The pilot chose the flag: it breaks under `--listen 0.0.0.0:port`, and
   piece 2 moves the relay into its own process without a flag change. **The cost is a redundant
   flag two operators can make disagree**, and no parse-time check can compare a URI to a bare
   `host:port`.

7. **A ninth flag, `--relay-key <pubkey>`, joins the design's eight** (2026-09-20). **The design has no way for
   a participant to learn the relay's public key**, and three places need it: the counter's
   address derives from it (`reader.rs:165`), the submitter verifies the receipt under it
   (`solana.rs:202`), and the order instruction names it (`solana.rs:210`). A participant takes no
   `--relay-keypair`, and `--member-keys` names members rather than the relay. The alternatives
   were a reserved id inside `--member-keys`, which would give the relay a leaf in every batch and
   change the tree, and a relay that reports its key, which changes `relay.proto` and which the
   design's own wrong-key accept rules out. **The design's wrong-key WARN already assumes this
   flag exists**: a participant can only derive the wrong address from a key it was configured
   with. Task 1 amends the design.
8. **One module, `altcanton_chain::config`, holds the nine flags** (2026-09-20). Each binary keeps its own
   argument loop and calls `ChainOptions::parse_arg` for a flag it does not know. The alternative
   copies the nine into both parsers, as the three tracing blocks are copied. **Duplication is the
   wrong call here**: the two binaries must agree on every default, and a node whose poll interval
   differs from its synchronizer's is a fault nothing reports. **This creates one new source
   file**, which `CLAUDE.md` says to ask about, and the pilot approved it. The rejected
   alternatives were a copy in each parser, and a home in `relay.rs`, whose stated job is what the
   relay and its members agree on rather than CLI parsing.

### The author's, which the pilot has not reviewed

Each names its alternative.

9. **`ChainConfig::orderer`, `::reader` and `::rpc` build the clients**, so neither binary names
   `solana-client`, `solana-commitment-config` or `tonic::Endpoint`. The alternative builds them
   in each `main`. Measured: without these three the participant binary needed three new direct
   dependencies, and the synchronizer two. **The commitment level is the reason**: it is the one
   setting this design refuses to make configurable, and two copies could disagree.
10. **A binary's own flags are checked before `resolve()`.** The participant refuses
    `--synchronizer` under `--ordering solana` first, and the synchronizer refuses a missing
    `--relay-keypair` first. **The spike found this by watching a test fail.** An error about a
    flag the operator typed beats an error about a flag they left out.
11. **`altcanton-chain` dev-depends on itself to enable its own `testing` feature.** Measured:
    `cargo tree --duplicates` lists no second copy of the crate, and all seven of its test targets
    build. The alternative adds `--features testing` to the command line `CLAUDE.md` records, and
    a run that forgets the flag fails to compile for a reason that names no flag.
12. **`initialize_if_absent` reads the counter first, then tolerates `AccountAlreadyInUse`.** The
    read is the ordinary path, and the tolerance covers the start whose confirmation was lost. The
    alternative calls `initialize` every time and reads the error. Two guards on one condition
    normally leave both unpinned, and these two answer different questions, so each gets a test.
13. **The mediator's chain inbox waits rather than dropping.** §7 drops a slow gRPC subscriber, and
    the pump in Task 6 does not: a full inbox holds the reader, whose own channel then holds its
    RPC paging. The alternative drops, and a lost sequence would leave the mediator's deadlines
    counting a tree it never saw.
14. **A store whose watermark moved off the chain starts at `Live`.** The reader pages by
    signature, and such a store holds none. Accepted gap 6 records what that costs.

---

## Facts measured for this plan

Every row was measured on 2026-09-20, in a worktree of `main` at `f1c145c`, on Darwin 25.5.0 arm64.

| Fact | How |
|---|---|
| 1001 orders take 19.62 s, in waves of 200, with zero failures | a throwaway `tests/spike_throughput.rs`, deleted |
| A wave of 50 takes 2.62 s and a wave of 200 takes 3.42 s | the same probe, at `SPIKE_W=50` and `SPIKE_W=200` |
| `altcanton-chain` dev-depending on itself builds no second copy | `cargo tree --duplicates` names no `altcanton-chain` root; all seven test targets link |
| Making `--synchronizer` optional breaks three lines | `git grep -n '\.synchronizer' f1c145c`: `main.rs:50`, `main.rs:53`, `tests/config.rs:14`. **The spike's own `cargo check` saw only the third**, because Task 5's `main.rs` was already written; a lens caught the mismatch |
| `counter_now` runs `reader.rs:207-229`, and its `None` arm sits at `reader.rs:215` | `git show f1c145c:crates/altcanton-chain/src/reader.rs` |
| `cargo clippy --workspace --all-targets` warns at seven locations | the seven `CLAUDE.md` records, none in a file this branch touches |
| `solana_keypair::read_keypair_file` needs no feature | `solana-keypair-3.1.2/src/lib.rs:204`, and the crate's `[features]` names only `seed-derivable` |
| `apply_stream`'s `M` and `E` need `+ Send + 'static` at a generic call site | E0310 from the spike's `serve`, fixed by adding both bounds |
| `solana-test-validator` on this machine is 4.2.2 | `solana-test-validator --version` |
| The workspace group passes 648 on `main` at `f1c145c`, and **652 from Task 2 on** | three runs of the group's own command, summed with `grep -oE '^test result: ok\. [0-9]+ passed'`. Task 2's four `altcanton-sync` tests are the difference |
| **Task 8's two tests pass together in 80.4 s**, against one validator and two Neo4j containers | the second spike, `cargo test -p altcanton-participant --test chain_resume -- --ignored --test-threads=1` |
| **1001 orders take 22.7 s with two apply loops running**, and bob applies them in 4.1 s | the same run's `SPIKE MEASURED` lines |
| **Sabotage F2 reddens in 88 s with `ReadError::Gap`** when the loop's error is surfaced, and takes 674 s saying "watermark stuck" when it is not | two runs of the same test, with `pass`'s page break sabotaged |
| `ParticipantStore` is not `Clone`, and a node's apply loop may start twice | `store.rs:26`; the resume test restarts bob |

---

## Global Constraints

### From the design, verbatim

- **The workspace keeps rustc 1.98.1.** `rust-toolchain.toml` does not change.
- **The program uses `anchor-lang` 1.2.0**, and **the chain is Agave v4.2.2**.
- **The workspace never depends on `anchor-lang` or `anchor-client`.**
- **The off-chain client uses `solana-client` 4.2.2.**
- **`tonic` 0.14.6 and `prost` 0.14.4 do not move.**
- **The commitment level is finalized, and it is not configurable.**
- **The program's address is one constant**, with exactly three copies.
- **Nothing in `example-contracts/` or `adversarial-guests/` changes**, so the six `.wasm`
  fixtures keep their bytes.

### This branch's own

- **No new runtime dependency**, with one exception: Task 7 gives `xtask` a dependency on
  `altcanton-chain`, for `ORDERING_PROGRAM_ID`. Task 2 adds one `solana-*` dev-dependency to
  `altcanton-participant` (`solana-keypair`) and Task 3 adds two more (`solana-address`,
  `solana-signer`), all at the versions `altcanton-chain` already names. Task 4 adds
  `tracing-subscriber` to `altcanton-chain`. **The workspace gains no crate it did not already
  build.**
- **No `.wasm` or `.so` fixture changes.** If `git status` shows one modified, restore it with
  `git checkout -- crates/altcanton-execution/tests/fixtures/` and never commit it.
- **Never reformat an existing line.** `cargo fmt --all --check` is not a gate.
- **Run the suite in its groups, one at a time.** Run `docker ps -q` before and after a Docker
  group, and expect no output both times.
- **Sum counts with `grep -oE '^test result: ok\. [0-9]+ passed'`**, and check that
  `grep 'test result' <log> | grep -v '; 0 filtered out;'` prints nothing for a full-group run.
- **Absolute paths in every command.** The examples below write the repository root as `$R`. Put
  the literal path in its place when running.
- **`cargo xtask lint` is the gate, and no task runs a `cargo check` beside it.** `CLAUDE.md`
  records that the lint gate subsumes the compile gate: its first line is
  `cargo clippy --workspace --all-targets`, which compiles everything a `cargo check` would.
  **The design names `cargo check --workspace --all-targets` at spec:655-657 and spec:760-761**,
  and `cargo xtask lint` satisfies that sentence while also linting. Where a step below says to
  run the gate, run `cargo xtask lint`.
- **The gate must keep warning at exactly seven locations**, listed with
  `cargo clippy --workspace --all-targets 2>&1 | rg '^warning' -A 3 | rg '^\s+-->' | sort | uniq`.
  A new location is a regression, whichever task introduced it.
- **Run the gate at the end of every task**, not only at the end of the branch. The design's
  passing-state criterion 5 asks for it, and a warning found eight tasks later costs a bisect.

---

### Task 1: the design amendment

**Files:**
- Modify: `docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`

**Interfaces:**
- Consumes: nothing.
- Produces: nothing in code. Later tasks cite the amended sentences.

- [ ] **Add `--relay-key` to the "Configuration" flag list**, after the `--relay` line:

  ```markdown
  - `--relay-key <pubkey>` — the relay's public key. **The counter's address derives from it**
    (`reader.rs:165`), the submitter verifies each receipt under it (`solana.rs:202`), and the
    order instruction names it (`solana.rs:210`). An earlier draft of this document left it out,
    and a participant then had no way to learn that key: it takes no `--relay-keypair`, and
    `--member-keys` names members rather than the relay. Branch 3.3b found the gap by compiling.
  ```

- [ ] **Correct the sentence that counts the flags.** Replace "Both binaries gain the same flags."
      with "Both binaries gain the same nine flags."

- [ ] **Record the pilot's `--relay` decision.** In the paragraph that adds the synchronizer's two
      extra flags, append:

  ```markdown
  **The synchronizer takes `--relay` too, pointing it at its own `--listen`** (the pilot,
  2026-09-20). The alternative derived the address from `--listen`. The flag breaks under
  `--listen 0.0.0.0:port`, and piece 2 moves the relay into its own process without a flag change.
  The cost is a redundant flag two operators can make disagree, and no parse-time check can
  compare a URI to a bare `host:port`.
  ```

- [ ] **Record the release-train recheck**, which spec:923-926 asks for on the day a plan
      starts. It was done on 2026-09-20 and the trains had moved. Replace the "Open:" bullet in
      "Five facts were to be measured" with:

  ```markdown
  - **The release trains, rechecked 2026-09-20: the stable release is still Agave v4.2.2.**
    `gh release list --repo anza-xyz/agave` marks v4.2.2 `Latest` and v4.3.0 `Pre-release`. The
    4.3.0 tag was cut on 2026-09-18, where this document recorded 4.3.0-rc.1 in flight on
    2026-09-12, so that train advanced without being promoted. **Read the status column, not the
    date**: a first reading of this recheck saw 2026-09-18 and called 4.3.0 released. **This
    project stays on 4.2.2**, which is both the validator this machine runs and the version the
    two `.so` fixtures were built against. Moving to 4.3.0 is a pin change and gets a commit of
    its own.
  ```

- [ ] **Add a row to "The facts this design rests on".** That section is a table and holds no
      prose sentence about throughput, which an earlier draft of this plan assumed it did:

  | **1001 orders take 19.62 s on this machine**, in waves of 200 concurrent submits, with zero failures | branch 3.3b's throwaway throughput probe, deleted after it ran | 2026-09-20 |

- [ ] **Correct the last paragraph's split sentence.** It says plan 3.3b "takes the flags, both
      binaries' wiring, `initialize`, the wrong-key WARN, the demo and the end-to-end resume".
      Append: "It also moves the validator harness into `altcanton-chain`, so that
      `altcanton-participant`'s resume test shares one copy."

- [ ] **Fix the two counts the new facts row makes stale.** The paragraph below that table opens
      "Thirty-two rows stand above" and says "Twelve were established by building or running
      something". Adding a row makes those thirty-three and thirteen, and 13 + 1 + 19 = 33 must
      still hold. **The design's own history records a miscount in that very sentence**, so
      recount rather than trusting either number.

- [ ] **No CHANGELOG entry.** `CLAUDE.md` records that a docs-only change skips it, because the
      CHANGELOG records behaviour.

- [ ] **Commit** —
      `git add docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`

  ```
  Add --relay-key to the Solana ordering design's flag list

  A participant derives the ordering counter's address from the relay's
  public key, and the design named no flag that carries it. It takes no
  --relay-keypair, and --member-keys names members rather than the relay.
  Branch 3.3b found the gap by compiling the wiring.

  Also records the pilot's decision that the synchronizer takes --relay,
  and the measured cost of ordering 1001 sequences.
  ```

---

### Task 2: the nine flags

**Files:**
- Create: `crates/altcanton-chain/src/config.rs`
- Modify: `crates/altcanton-chain/src/lib.rs`
- Modify: `crates/altcanton-participant/src/config.rs`
- Modify: `crates/altcanton-participant/src/main.rs:50,53` — two temporary lines, so that this
  commit compiles. Task 5 replaces the file.
- Modify: `crates/altcanton-sync/src/config.rs`
- Modify: `crates/altcanton-participant/Cargo.toml` — one dev-dependency, `solana-keypair`.
  **`altcanton-sync` needs none**: it already carries that crate as a normal dependency.
- Test: `crates/altcanton-participant/tests/config.rs`, `crates/altcanton-sync/tests/config.rs`

**Interfaces:**
- Consumes: nothing.
- Produces: `altcanton_chain::config::{Ordering, ChainOptions, ChainConfig, parse_member_keys,
  DEFAULT_FINALITY_TIMEOUT}`; `ChainOptions::parse_arg(&mut self, &str, &mut impl
  Iterator<Item = String>) -> Result<bool, String>`; `ChainOptions::resolve(self) ->
  Result<Option<ChainConfig>, String>`; `ChainConfig::orderer(&self, &str) ->
  Result<SolanaOrderer, String>`; `ChainConfig::rpc(&self) -> RpcClient`;
  `ChainConfig::reader(&self, &str) -> ReaderConfig`. `ParticipantConfig` gains `ordering`,
  `chain`, and its `synchronizer` becomes `Option<String>`. `SyncConfig` gains `ordering`,
  `chain`, `relay_keypair`, `batch_dir`.

- [ ] **Add the dev-dependency first.** Both test blocks below write a keypair file, so this
      step comes before them and not after. In `crates/altcanton-participant/Cargo.toml`, under
      `[dev-dependencies]`:

  ```toml
  # `ChainOptions::resolve` reads a keypair file, so a test of its success arm writes one.
  # The version is the one `altcanton-chain` names.
  solana-keypair = "3.1.2"
  ```

  **`altcanton-sync` needs no line**: it already carries `solana-keypair = "3.1.2"` as a normal
  dependency (`altcanton-sync/Cargo.toml:13`), which its integration tests reach. **Task 3 must
  not add `solana-keypair` again** — two identical keys in one `[dev-dependencies]` table is a
  TOML parse error, and cargo then refuses to build anything at all. **`Cargo.lock` moves**,
  gaining `solana-keypair` under `altcanton-participant`.

- [ ] **Write the failing tests** — append to `crates/altcanton-participant/tests/config.rs`:

  ```rust
  use altcanton_chain::config::Ordering;

  const KEYS: &str =
      "p1=11111111111111111111111111111112,mediator=11111111111111111111111111111113";

  fn chain_args(extra: &[&str]) -> Vec<String> {
      let mut v: Vec<String> = ["--id", "p1"].iter().map(|s| s.to_string()).collect();
      v.extend(extra.iter().map(|s| s.to_string()));
      v
  }

  #[test]
  fn the_default_ordering_is_grpc_and_no_chain_config_is_built() {
      let cfg =
          ParticipantConfig::parse(chain_args(&["--synchronizer", "http://127.0.0.1:50051"]))
              .unwrap();
      assert_eq!(cfg.ordering, Ordering::Grpc);
      assert!(cfg.chain.is_none());
  }

  /// **The conflict is reported before any missing flag.** An error about a flag the operator
  /// typed beats one about a flag they left out, and `resolve` only knows the second kind.
  #[test]
  fn ordering_solana_refuses_a_synchronizer() {
      let e =
          ParticipantConfig::parse(chain_args(&["--ordering", "solana", "--synchronizer", "http://x"]))
              .unwrap_err();
      assert!(e.contains("--synchronizer is not supported with --ordering solana"), "{e}");
  }

  #[test]
  fn ordering_solana_requires_a_keypair() {
      let e = ParticipantConfig::parse(chain_args(&["--ordering", "solana"])).unwrap_err();
      assert_eq!(e, "--ordering solana requires --keypair");
  }

  #[test]
  fn ordering_is_neither_grpc_nor_solana() {
      let e = ParticipantConfig::parse(chain_args(&["--ordering", "raft"])).unwrap_err();
      assert_eq!(e, "--ordering: not grpc or solana: raft");
  }

  #[test]
  fn a_timeout_that_is_not_a_number_names_its_flag() {
      let e = ParticipantConfig::parse(chain_args(&["--fetch-timeout-ms", "soon"])).unwrap_err();
      assert_eq!(e, "--fetch-timeout-ms: not a number: soon");
  }

  /// The map parses under `grpc` too. `resolve` drops it, and a bad map must still be refused
  /// where the message can name the flag.
  #[test]
  fn member_keys_parse_under_grpc_as_well() {
      let cfg =
          ParticipantConfig::parse(chain_args(&["--synchronizer", "http://x", "--member-keys", KEYS]))
              .unwrap();
      assert_eq!(cfg.ordering, Ordering::Grpc);
  }

  #[test]
  fn a_member_key_that_is_not_an_address_names_the_member() {
      let e = ParticipantConfig::parse(chain_args(&["--member-keys", "p1=nonsense"])).unwrap_err();
      assert!(e.starts_with("--member-keys: p1's key is not an address"), "{e}");
  }

  #[test]
  fn a_member_entry_without_an_equals_sign_is_refused() {
      let e = ParticipantConfig::parse(chain_args(&["--member-keys", "p1"])).unwrap_err();
      assert_eq!(e, "--member-keys: not <id>=<pubkey>: p1");
  }

  /// The participant does not run the relay, so the synchronizer's two flags stay unknown here.
  #[test]
  fn the_synchronizers_own_flags_are_unknown_to_the_participant() {
      let e = ParticipantConfig::parse(chain_args(&["--relay-keypair", "k.json"])).unwrap_err();
      assert_eq!(e, "unexpected arg: --relay-keypair");
  }

  #[test]
  fn a_relay_key_that_is_not_an_address_is_refused() {
      let e = ParticipantConfig::parse(chain_args(&["--relay-key", "nonsense"])).unwrap_err();
      assert!(e.starts_with("--relay-key: not an address"), "{e}");
  }
  ```

  And append to `crates/altcanton-sync/tests/config.rs`:

  ```rust
  use altcanton_chain::config::Ordering;

  // **Two helpers, written here, because the workspace has no `tempfile` crate.**
  // `rg tempfile */Cargo.toml` returns nothing, and this branch adds no dependency for two
  // tests. The process id keeps two test binaries run back to back apart, the way
  // `altcanton-chain/src/testing.rs` names its ledger.
  fn tempdir(tag: &str) -> std::path::PathBuf {
      let dir = std::env::temp_dir().join(format!("altcanton-{tag}-{}", std::process::id()));
      std::fs::create_dir_all(&dir).unwrap();
      dir
  }

  /// A throwaway keypair on disk, which is all `ChainOptions::resolve` reads.
  fn write_keypair(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
      let path = dir.join(name);
      solana_keypair::write_keypair_file(&solana_keypair::Keypair::new(), &path).unwrap();
      path
  }

  fn sync_args(extra: &[&str]) -> Vec<String> {
      let mut v: Vec<String> =
          ["--listen", "127.0.0.1:50051", "--party-map", "alice=p1"].iter().map(|s| s.to_string()).collect();
      v.extend(extra.iter().map(|s| s.to_string()));
      v
  }

  #[test]
  fn the_synchronizers_default_ordering_is_grpc() {
      let cfg = SyncConfig::parse(sync_args(&[])).unwrap();
      assert_eq!(cfg.ordering, Ordering::Grpc);
      assert!(cfg.chain.is_none());
      assert!(cfg.relay_keypair.is_none());
      assert!(cfg.batch_dir.is_none());
  }

  /// **This binary's own two flags come first.** It runs the relay, and the relay cannot sign a
  /// receipt without its key.
  #[test]
  fn ordering_solana_requires_a_relay_keypair_before_the_shared_flags() {
      let e = SyncConfig::parse(sync_args(&["--ordering", "solana"])).unwrap_err();
      assert!(e.starts_with("--ordering solana requires --relay-keypair"), "{e}");
  }

  #[test]
  fn ordering_solana_requires_a_batch_dir() {
      let e = SyncConfig::parse(sync_args(&["--ordering", "solana", "--relay-keypair", "r.json"]))
          .unwrap_err();
      assert!(e.starts_with("--ordering solana requires --batch-dir"), "{e}");
  }

  /// The shared parser is the same one the participant calls, so one flag's spelling cannot drift.
  ///
  /// **It asserts the parsed value, not a default.** An earlier draft asserted only
  /// `cfg.ordering == Grpc`, which is true whether or not `--poll-interval-ms` was read at all.
  /// A test whose assertion holds for the unparsed case proves nothing, which is the fixture
  /// lesson `CLAUDE.md` records.
  #[test]
  fn the_synchronizer_takes_the_shared_flags_too() {
      let dir = tempdir("sync-config");
      let key = write_keypair(&dir, "mediator.json");
      let cfg = SyncConfig::parse(sync_args(&[
          "--ordering", "solana",
          "--relay-keypair", key.to_str().unwrap(),
          "--batch-dir", dir.to_str().unwrap(),
          "--rpc-url", "http://127.0.0.1:8899",
          "--relay", "http://127.0.0.1:50051",
          "--relay-key", "11111111111111111111111111111114",
          "--keypair", key.to_str().unwrap(),
          "--member-keys", "mediator=11111111111111111111111111111113",
          // The three this test is about. Each differs from its default, so a flag that went
          // unread would fail the assertion below.
          "--poll-interval-ms", "50",
          "--fetch-timeout-ms", "1234",
          "--finality-timeout-ms", "5678",
      ]))
      .unwrap();
      let chain = cfg.chain.expect("--ordering solana resolves a chain config");
      assert_eq!(chain.poll_interval, Duration::from_millis(50));
      assert_eq!(chain.fetch_timeout, Duration::from_millis(1234));
      assert_eq!(chain.finality_timeout, Duration::from_millis(5678));
  }
  ```

- [ ] **Run them, watch them fail** — from `$R`:

  ```sh
  cargo test -p altcanton-participant --test config
  cargo test -p altcanton-sync --test config
  ```

  Both fail to compile: `altcanton_chain::config` does not exist, and `ParticipantConfig` has no
  `ordering` field. **A test that cannot compile has not failed for its own reason**, so read the
  errors and check that each names a name this task introduces.

- [ ] **Write `crates/altcanton-chain/src/config.rs`** — the whole file:

  ```rust
  //! The Solana ordering design's flags, in one place because both binaries take them.
  //!
  //! **One parser, two callers.** `altcanton-participant` and `altcanton-sync` each keep their own
  //! argument loop and their own error strings, and hand an unrecognised flag to
  //! [`ChainOptions::parse_arg`]. A second copy of these nine flags would let the two binaries
  //! disagree about a default, and a node whose poll interval differs from its synchronizer's is a
  //! configuration fault nothing reports.

  use crate::relay::MemberKeys;
  use solana_address::Address;
  use solana_keypair::Keypair;
  use std::path::PathBuf;
  use std::time::Duration;

  /// Which ordering path a node runs. `grpc` is the default, so every command line that worked
  /// before the Solana ordering design still works.
  #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
  pub enum Ordering {
      #[default]
      Grpc,
      Solana,
  }

  /// The nine flags both binaries take, as parsed. Every one except `--ordering` is unused under
  /// `--ordering grpc`, and [`ChainOptions::resolve`] is what refuses a missing one under `solana`.
  #[derive(Debug)]
  pub struct ChainOptions {
      pub ordering: Ordering,
      pub rpc_url: Option<String>,
      pub relay: Option<String>,
      /// The relay's public key. **The counter's address derives from it**, so a node with the
      /// wrong one reads another counter, or none. The design's flag list missed it: a participant
      /// takes no `--relay-keypair`, and `--member-keys` names members rather than the relay.
      pub relay_key: Option<Address>,
      pub keypair: Option<PathBuf>,
      pub member_keys: Option<MemberKeys>,
      pub fetch_timeout: Duration,
      pub finality_timeout: Duration,
      pub poll_interval: Duration,
  }

  impl Default for ChainOptions {
      fn default() -> ChainOptions {
          ChainOptions {
              ordering: Ordering::Grpc,
              rpc_url: None,
              relay: None,
              relay_key: None,
              keypair: None,
              member_keys: None,
              fetch_timeout: crate::reader::DEFAULT_FETCH_TIMEOUT,
              finality_timeout: DEFAULT_FINALITY_TIMEOUT,
              poll_interval: crate::reader::DEFAULT_POLL_INTERVAL,
          }
      }
  }

  /// How long a submitter waits for its order to resolve, when `--finality-timeout-ms` is not given.
  /// One submit measured 2.39 s to 2.73 s from call to finalized sequence, and a send that never
  /// reached the cluster expired after 11.1 s to 12.4 s, so this is about twice the slowest case.
  pub const DEFAULT_FINALITY_TIMEOUT: Duration = Duration::from_millis(30_000);

  impl ChainOptions {
      /// Read one flag. `Ok(false)` means the flag is not one of these, and the caller reports it.
      pub fn parse_arg(
          &mut self,
          flag: &str,
          it: &mut impl Iterator<Item = String>,
      ) -> Result<bool, String> {
          let mut value = |flag: &str| it.next().ok_or(format!("{flag} needs a value"));
          match flag {
              "--ordering" => {
                  self.ordering = match value(flag)?.as_str() {
                      "grpc" => Ordering::Grpc,
                      "solana" => Ordering::Solana,
                      other => return Err(format!("--ordering: not grpc or solana: {other}")),
                  }
              }
              "--rpc-url" => self.rpc_url = Some(value(flag)?),
              "--relay" => self.relay = Some(value(flag)?),
              "--relay-key" => {
                  let raw = value(flag)?;
                  self.relay_key =
                      Some(raw.parse().map_err(|e| format!("--relay-key: not an address: {e}"))?);
              }
              "--keypair" => self.keypair = Some(PathBuf::from(value(flag)?)),
              "--member-keys" => {
                  let spec = value(flag)?;
                  self.member_keys =
                      Some(parse_member_keys(&spec).map_err(|e| format!("--member-keys: {e}"))?);
              }
              "--fetch-timeout-ms" => self.fetch_timeout = millis(flag, &value(flag)?)?,
              "--finality-timeout-ms" => self.finality_timeout = millis(flag, &value(flag)?)?,
              "--poll-interval-ms" => self.poll_interval = millis(flag, &value(flag)?)?,
              _ => return Ok(false),
          }
          Ok(true)
      }

      /// Everything `--ordering solana` needs, or `None` under `--ordering grpc`.
      ///
      /// **It reads the keypair file here**, so a node with an unreadable key fails at start-up
      /// rather than at its first submit, where the failure would read as a chain fault.
      pub fn resolve(self) -> Result<Option<ChainConfig>, String> {
          if self.ordering == Ordering::Grpc {
              return Ok(None);
          }
          let path = self.keypair.ok_or("--ordering solana requires --keypair")?;
          let keypair = solana_keypair::read_keypair_file(&path)
              .map_err(|e| format!("--keypair {}: {e}", path.display()))?;
          Ok(Some(ChainConfig {
              rpc_url: self.rpc_url.ok_or("--ordering solana requires --rpc-url")?,
              relay: self.relay.ok_or("--ordering solana requires --relay")?,
              relay_key: self.relay_key.ok_or("--ordering solana requires --relay-key")?,
              keypair,
              members: self.member_keys.ok_or("--ordering solana requires --member-keys")?,
              fetch_timeout: self.fetch_timeout,
              finality_timeout: self.finality_timeout,
              poll_interval: self.poll_interval,
          }))
      }
  }

  /// A node's chain configuration, with every flag `--ordering solana` needs present.
  ///
  /// **Nothing here checks that `members` gives `keypair`'s key to this node.**
  /// [`crate::solana::SolanaOrderer::new`] and [`crate::reader::read`] both do, and a third copy of
  /// one condition leaves each of the three unpinned by any test.
  #[derive(Debug)]
  pub struct ChainConfig {
      pub rpc_url: String,
      pub relay: String,
      pub relay_key: Address,
      pub keypair: Keypair,
      pub members: MemberKeys,
      pub fetch_timeout: Duration,
      pub finality_timeout: Duration,
      pub poll_interval: Duration,
  }

  impl ChainConfig {
      /// This node's submitter: a lazy relay channel and an RPC client at finalized.
      ///
      /// **Built here, not in each binary.** Both would otherwise name `solana-client`,
      /// `solana-commitment-config` and `tonic::Endpoint` directly, and the two copies could
      /// disagree about the commitment level, which is the one setting this design does not make
      /// configurable.
      pub fn orderer(&self, id: &str) -> Result<crate::solana::SolanaOrderer, String> {
          let channel = tonic::transport::Endpoint::from_shared(self.relay.clone())
              .map_err(|e| format!("--relay {}: {e}", self.relay))?
              .connect_lazy();
          crate::solana::SolanaOrderer::new(
              id.to_string(),
              self.keypair.insecure_clone(),
              self.relay_key,
              self.members.clone(),
              altcanton_proto::relay_proto::relay_client::RelayClient::new(channel),
              self.rpc(),
              crate::solana::Timing {
                  finality_timeout: self.finality_timeout,
                  poll_interval: self.poll_interval,
              },
          )
      }

      /// An RPC client at finalized, the only commitment this design uses.
      pub fn rpc(&self) -> solana_client::nonblocking::rpc_client::RpcClient {
          solana_client::nonblocking::rpc_client::RpcClient::new_with_commitment(
              self.rpc_url.clone(),
              solana_commitment_config::CommitmentConfig::finalized(),
          )
      }

      /// This node's reader configuration.
      pub fn reader(&self, id: &str) -> crate::reader::ReaderConfig {
          crate::reader::ReaderConfig {
              id: id.to_string(),
              keypair: self.keypair.insecure_clone(),
              relay_key: self.relay_key,
              members: self.members.clone(),
              relay_uri: self.relay.clone(),
              rpc_url: self.rpc_url.clone(),
              poll_interval: self.poll_interval,
              fetch_timeout: self.fetch_timeout,
          }
      }
  }

  fn millis(flag: &str, raw: &str) -> Result<Duration, String> {
      raw.parse().map(Duration::from_millis).map_err(|_| format!("{flag}: not a number: {raw}"))
  }

  /// `id=pubkey,id=pubkey,...`, the map every reader uses to name a chain signer.
  pub fn parse_member_keys(spec: &str) -> Result<MemberKeys, String> {
      let mut pairs = Vec::new();
      for entry in spec.split(',').filter(|s| !s.is_empty()) {
          let (id, key) = entry.split_once('=').ok_or(format!("not <id>=<pubkey>: {entry}"))?;
          let key = key.parse().map_err(|e| format!("{id}'s key is not an address: {e}"))?;
          pairs.push((id.to_string(), key));
      }
      MemberKeys::new(pairs).map_err(|e| e.to_string())
  }
  ```

- [ ] **Declare the module** — in `crates/altcanton-chain/src/lib.rs`, above `pub mod reader;`:

  ```rust
  pub mod config;
  ```

- [ ] **Wire `ParticipantConfig`** — in `crates/altcanton-participant/src/config.rs`:

  Add the import above `#[derive(Debug)] pub struct ParticipantConfig`:

  ```rust
  use altcanton_chain::config::{ChainConfig, ChainOptions, Ordering};
  ```

  Replace the `synchronizer` field with these three:

  ```rust
      /// The synchronizer's gRPC endpoint. **`None` under `--ordering solana`**, where this node
      /// talks to the relay and the chain instead and the synchronizer runs no sequencer.
      pub synchronizer: Option<String>,
      /// Which ordering path this node runs. `grpc` is the default.
      pub ordering: Ordering,
      /// Everything `--ordering solana` needs, and `None` under `--ordering grpc`.
      pub chain: Option<ChainConfig>,
  ```

  Add the accumulator beside `let mut mediator = "mediator".to_string();`:

  ```rust
          let mut chain = ChainOptions::default();
  ```

  Replace the loop's last arm:

  ```rust
                  // The Solana ordering design's nine shared flags. `altcanton-sync` hands its own
                  // unrecognised flags to the same parser, so the two binaries cannot drift.
                  other => {
                      if !chain.parse_arg(other, &mut it)? {
                          return Err(format!("unexpected arg: {other}"));
                      }
                  }
  ```

  Insert above the final `Ok(ParticipantConfig {`:

  ```rust
          let ordering = chain.ordering;
          // **Before `resolve`**, which reports a flag that is missing. An error about a flag the
          // operator did type beats one about a flag they left out.
          // Under `--ordering solana` the synchronizer starts no sequencer, so there is nothing to
          // dial. Refused rather than ignored: a node given both would look connected to a process
          // it never talks to.
          let synchronizer = match ordering {
              Ordering::Grpc => Some(synchronizer.ok_or("--synchronizer is required")?),
              Ordering::Solana => {
                  if synchronizer.is_some() {
                      return Err("--synchronizer is not supported with --ordering solana: this node reads the chain and fetches from the relay".into());
                  }
                  None
              }
          };
          let chain = chain.resolve()?;
  ```

  And replace the `synchronizer:` line in the struct literal with:

  ```rust
              synchronizer,
              ordering,
              chain,
  ```

- [ ] **Wire `SyncConfig`** — in `crates/altcanton-sync/src/config.rs`:

  Add beside the existing imports:

  ```rust
  use altcanton_chain::config::{ChainConfig, ChainOptions, Ordering};
  use std::path::PathBuf;
  ```

  Add to the struct, after `pub mediator: String,`:

  ```rust
      /// Which ordering path this synchronizer runs. `grpc` is the default.
      pub ordering: Ordering,
      /// Everything `--ordering solana` needs, and `None` under `--ordering grpc`. The mediator
      /// submits its verdicts through it, and reads the chain for the trees it settles.
      pub chain: Option<ChainConfig>,
      /// The key the receipts are signed with, and the key the counter PDA derives from. Required
      /// with `--ordering solana`, because this process runs the relay.
      pub relay_keypair: Option<PathBuf>,
      /// Where the relay writes batches. Required with `--ordering solana`.
      pub batch_dir: Option<PathBuf>,
  ```

  Add the accumulators beside `let mut mediator = "mediator".to_string();`:

  ```rust
          let mut relay_keypair: Option<PathBuf> = None;
          let mut batch_dir: Option<PathBuf> = None;
          let mut chain = ChainOptions::default();
  ```

  Replace the loop's last arm:

  ```rust
                  "--relay-keypair" => {
                      relay_keypair =
                          Some(PathBuf::from(it.next().ok_or("--relay-keypair needs a value")?));
                  }
                  "--batch-dir" => {
                      batch_dir = Some(PathBuf::from(it.next().ok_or("--batch-dir needs a value")?));
                  }
                  // The Solana ordering design's nine shared flags. `altcanton-participant` hands
                  // its own unrecognised flags to the same parser, so the two binaries cannot drift.
                  other => {
                      if !chain.parse_arg(other, &mut it)? {
                          return Err(format!("unexpected arg: {other}"));
                      }
                  }
  ```

  Replace the final `Ok(SyncConfig { ... })` line with:

  ```rust
          let ordering = chain.ordering;
          // **Before `resolve`**, so that this binary's own two flags are reported before the nine
          // it shares with the participant. `ParticipantConfig::parse` orders its own check the
          // same way.
          //
          // This process runs the relay under `--ordering solana`, and the relay cannot sign a
          // receipt without its key or store a batch without a directory.
          if ordering == Ordering::Solana {
              if relay_keypair.is_none() {
                  return Err("--ordering solana requires --relay-keypair: this process runs the relay".into());
              }
              if batch_dir.is_none() {
                  return Err("--ordering solana requires --batch-dir: the relay writes every batch before it signs a receipt".into());
              }
          }
          let chain = chain.resolve()?;
          Ok(SyncConfig { listen, parties, deadline_offset, deadline_backstop_ms, mediator, ordering,
              chain, relay_keypair, batch_dir })
  ```

- [ ] **Fix the three lines the change breaks.** `git grep -n '\.synchronizer' f1c145c` names all
      three, and **every one must be fixed in this commit**: Task 2 is a commit of its own, and a
      commit that does not compile breaks `git bisect` and the design's own gate at spec:655-657.

  In `crates/altcanton-participant/tests/config.rs:14`:

  ```rust
      assert_eq!(cfg.synchronizer.as_deref(), Some("http://127.0.0.1:50051"));
  ```

  In `crates/altcanton-participant/src/main.rs:50`:

  ```rust
          synchronizer = %cfg.synchronizer.clone().unwrap_or_default(),
  ```

  In `crates/altcanton-participant/src/main.rs:53`:

  ```rust
      let mut c = client::connect(
          cfg.synchronizer.clone().ok_or("--ordering grpc requires --synchronizer")?,
      )
      .await?;
  ```

  **These two `main.rs` edits are temporary**, and Task 5 replaces the whole file. They exist so
  that Tasks 2, 3 and 4 each leave a tree that compiles. `ok_or` yields `Result<String, &str>`,
  and `&str` converts into this function's `Box<dyn std::error::Error>`.

- [ ] **Run them, watch them pass** — from `$R`:

  ```sh
  cargo xtask lint
  cargo test -p altcanton-participant --test config
  cargo test -p altcanton-sync --test config
  ```

  `cargo xtask lint` exits 0, and its workspace line warns at the same seven locations.

- [ ] **Cover the paths, not just the outcome.** `parse_arg` has ten arms and `resolve` has two.
      The tests above reach `--ordering` (both values and a bad one), `--relay-key` (bad),
      `--member-keys` (two bad shapes and one good), `--fetch-timeout-ms` (bad), and
      `--poll-interval-ms` (good).

  **Three arms take a string and cannot fail**: `--rpc-url`, `--relay` and `--keypair`. Each is
  covered by the `resolve` error that names it. **`--finality-timeout-ms` is not one of them** —
  it goes through `millis` and fails on a non-number exactly as `--fetch-timeout-ms` does, which
  an earlier draft of this step denied. `millis` is one function serving three flags, so one bad
  value per flag is over-testing; **the arm worth its own test is the one that proves `millis`
  reads the right flag name into its message**. `a_timeout_that_is_not_a_number_names_its_flag`
  does that for `--fetch-timeout-ms`; add the same for `--finality-timeout-ms`, because those two
  share a default and a swapped pair would otherwise pass every test here:

  ```rust
  #[test]
  fn the_finality_timeout_names_its_own_flag_when_it_is_not_a_number() {
      let e = ParticipantConfig::parse(chain_args(&["--finality-timeout-ms", "soon"])).unwrap_err();
      assert_eq!(e, "--finality-timeout-ms: not a number: soon");
  }
  ```

  Then add one test per binary that reaches `resolve`'s success arm, writing a keypair file with
  `solana_keypair::write_keypair_file`.

- [ ] **Test the defaults, so row A2 can redden.** The three tests above pass explicit values, so
      a wrong default would pass every one of them. **The defaults are the plan's own claim** —
      30000, 30000 and 400 — and a claim with no test is the fixture fault `CLAUDE.md` records.

  ```rust
  /// **Every default, read back.** `--ordering solana` with no timing flag must give the three
  /// values the design's "Configuration" section names. A default that drifted from the design
  /// would otherwise reach a node with nothing to catch it.
  #[test]
  fn the_timing_flags_default_to_the_values_the_design_names() {
      let dir = tempdir("participant-config");
      let key = write_keypair(&dir, "p1.json");
      let cfg = ParticipantConfig::parse(solana_args(&key, &[])).unwrap();
      let chain = cfg.chain.expect("--ordering solana resolves a chain config");
      assert_eq!(chain.fetch_timeout, Duration::from_millis(30_000));
      assert_eq!(chain.finality_timeout, Duration::from_millis(30_000));
      assert_eq!(chain.poll_interval, Duration::from_millis(400));
  }
  ```

  `solana_args(&key, extra)` is a helper this file writes: the minimum `--ordering solana` command
  line — `--id`, `--ordering solana`, `--rpc-url`, `--relay`, `--relay-key`, `--keypair`,
  `--member-keys` — plus whatever `extra` adds. Every `--ordering solana` test below uses it.
  **It takes no directory**: the keypair path is already absolute, so a `dir` parameter would go
  unused and `unused_variables` would make it an eighth warning location.
  **`tempdir` and `write_keypair` go in this file too**, in the same shape as the synchronizer's
  copy above. Two small copies beat a new workspace dependency for two tests, and `CLAUDE.md`
  records the same call for the three tracing blocks.

  **`--member-keys` must name this node's own id**, or `resolve` succeeds and the later
  `SolanaOrderer::new` fails instead. Give `solana_args` the keypair's own public key for `p1`.

- [ ] **Sabotage rows** — run each, and record what it reddened:

  | Row | Edit | Red | Green |
  |---|---|---|---|
  | A1 | `resolve()` moves back above the `--synchronizer` check | `ordering_solana_refuses_a_synchronizer` | the other config tests |
  | A5 | `--finality-timeout-ms`'s arm passes the literal `"--fetch-timeout-ms"` to `millis` | `the_finality_timeout_names_its_own_flag_when_it_is_not_a_number`. **It settles that `millis` reads each flag's own name**, which matters because those two flags share a default and a swapped pair would pass every other test. Task 2's implementer wrote this row; the plan had none for that test. | the rest |
  | A2 | `ChainOptions::default` gives `fetch_timeout` a literal `Duration::from_millis(0)` | `the_timing_flags_default_to_the_values_the_design_names`. **An earlier draft predicted this green**, correctly, because no test read a default. The test above is what changes that, and writing it was the right answer rather than accepting the gap. | the rest |
  | A3 | `parse_arg`'s `_ => return Ok(false)` becomes `_ => return Ok(true)` | `the_synchronizers_own_flags_are_unknown_to_the_participant`, **and `altcanton-sync`'s pre-existing `unknown_arg_errors`**. Measured by Task 2: an unknown flag stops being an error in both binaries, so the older test reddens too. An earlier draft said "the rest" stay green. | the rest |
  | A4 | the sync parser's two required-flag checks move below `resolve()` | `ordering_solana_requires_a_relay_keypair_before_the_shared_flags` **and `ordering_solana_requires_a_batch_dir`**. Measured by Task 2: both tests assert on an error that `resolve` now pre-empts, so both redden. An earlier draft named only the first. | the rest |

- [ ] **Commit** — `git add Cargo.lock crates/altcanton-chain/src/config.rs
      crates/altcanton-chain/src/lib.rs crates/altcanton-participant/Cargo.toml
      crates/altcanton-participant/src/config.rs crates/altcanton-participant/src/main.rs
      crates/altcanton-participant/tests/config.rs crates/altcanton-sync/src/config.rs
      crates/altcanton-sync/tests/config.rs`

  **Stage the new file by name.** `git status --short | grep -v '^??'` drops an untracked file,
  and `crates/altcanton-chain/src/config.rs` is one. `CLAUDE.md` records a commit on PR #49 that
  described a test file it did not contain.

  ```
  Give both binaries the Solana ordering design's nine flags

  One parser, altcanton_chain::config, owns --ordering, --rpc-url,
  --relay, --relay-key, --keypair, --member-keys, --fetch-timeout-ms,
  --finality-timeout-ms and --poll-interval-ms. Each binary keeps its own
  argument loop and hands an unrecognised flag to it, so the two cannot
  disagree about a default.

  --synchronizer becomes optional, and --ordering solana refuses it.
  ```

---

### Task 3: the validator harness moves into `altcanton-chain`

**Files:**
- Create: `crates/altcanton-chain/src/testing.rs` (moved with `git mv`)
- Delete: `crates/altcanton-chain/tests/common/mod.rs`
- Modify: `crates/altcanton-chain/src/lib.rs`, `crates/altcanton-chain/Cargo.toml`
- Modify: `crates/altcanton-chain/tests/solana_orderer.rs`,
  `crates/altcanton-chain/tests/chain_reader.rs`
- Modify: `crates/altcanton-participant/Cargo.toml`

**Interfaces:**
- Consumes: nothing.
- Produces: `altcanton_chain::testing::{Validator, validator, rpc, fund, fund_at,
  VALIDATOR_VERSION, TICKS_PER_SLOT}`, behind the `testing` feature.

- [ ] **Move the file** — from `$R`:

  ```sh
  git mv crates/altcanton-chain/tests/common/mod.rs crates/altcanton-chain/src/testing.rs
  rmdir crates/altcanton-chain/tests/common
  ```

- [ ] **Point its one crate reference at itself** — in `crates/altcanton-chain/src/testing.rs`,
      replace `altcanton_chain::ORDERING_PROGRAM_ID` with `crate::ORDERING_PROGRAM_ID`. That is
      the only line that names the crate. `env!("CARGO_MANIFEST_DIR")` still resolves to
      `crates/altcanton-chain`, so `fixture()` keeps finding `tests/fixtures/`.

- [ ] **Split `fund`, so the demo can use it too.** Replace the existing `fund` with:

  ```rust
  /// Airdrop to `key` and wait until the balance is visible at finalized, where every preflight
  /// here simulates.
  pub async fn fund(v: &Validator, key: &Address) { fund_at(&rpc(v), key).await }

  /// The same, against any client. **The Layer 3 demo calls this one**: it takes its RPC endpoint
  /// from `--rpc-url` and never starts a validator of its own.
  pub async fn fund_at(client: &RpcClient, key: &Address) {
      client.request_airdrop(key, 10_000_000_000).await.unwrap();
      let started = Instant::now();
      while client.get_balance_with_commitment(key, CommitmentConfig::finalized()).await.unwrap().value == 0 {
          assert!(started.elapsed() < Duration::from_secs(30), "an airdrop to {key} did not finalize in 30 s");
          tokio::time::sleep(Duration::from_millis(100)).await;
      }
  }
  ```

- [ ] **Declare the module** — in `crates/altcanton-chain/src/lib.rs`, after `pub mod solana;`:

  ```rust
  /// The `solana-test-validator` harness, behind the `testing` feature.
  #[cfg(feature = "testing")]
  pub mod testing;
  ```

- [ ] **Add the feature and the self dev-dependency** — in `crates/altcanton-chain/Cargo.toml`,
      after the `[package]` block:

  ```toml
  [features]
  # The validator harness, which `altcanton-participant`'s resume test shares.
  testing = []
  ```

  and at the end of `[dev-dependencies]`:

  ```toml
  # The validator harness lives behind the `testing` feature, so that a normal build of this
  # crate carries no test-only code. A package may dev-depend on itself, which is how the feature
  # reaches this crate's own integration tests without a flag on every command line. Measured
  # 2026-09-20: `cargo tree --duplicates` lists no second copy, and all seven test targets link.
  altcanton-chain = { path = ".", features = ["testing"] }
  ```

- [ ] **Point the two test files at the module** — in `crates/altcanton-chain/tests/solana_orderer.rs`
      and `crates/altcanton-chain/tests/chain_reader.rs`, replace `mod common;` with:

  ```rust
  use altcanton_chain::testing as common;
  ```

  **Keep the `use common::{fund, rpc, validator};` line below it unchanged.** Renaming the import
  would touch every call site for nothing.

- [ ] **Let `altcanton-participant` reach it** — in `crates/altcanton-participant/Cargo.toml`,
      inside `[dev-dependencies]`:

  ```toml
  # The resume test runs against a `solana-test-validator`, and this feature carries the one
  # harness that starts it. `altcanton-chain` is a normal dependency above; this line only adds
  # the feature, and cargo builds one copy of the crate with it on for the test profile.
  altcanton-chain = { path = "../altcanton-chain", features = ["testing"] }
  # The resume test reads each node's address and signs with its key. Task 2 already added
  # `solana-keypair` to this table, so these are the two that are missing. The versions are the
  # ones `altcanton-chain` names.
  solana-address = { version = "2.6.1", features = ["curve25519"] }
  solana-signer = "3.0.1"
  ```

  **Do not re-add `solana-keypair` here.** Task 2 put it in this same table, and a duplicate key
  makes the manifest unparseable.

- [ ] **Run it, watch it pass** — from `$R`:

  ```sh
  cargo test -p altcanton-chain --no-run
  cargo xtask lint
  cargo tree --duplicates 2>&1 | rg '^altcanton-chain'
  ```

  The first two exit 0. **The third must print nothing**, which is what says one copy of the crate
  exists. The spike measured all three.

- [ ] **Prove the harness still starts one validator** — from `$R`:

  ```sh
  cargo test -p altcanton-chain --test solana_orderer --test chain_reader -- --ignored
  ```

  This is the sixth suite group, unchanged. It must pass with the same count it had at `f1c145c`.
  Run `pgrep -fl solana-test-validator` 30 s afterwards and expect nothing.

- [ ] **No sabotage row.** This task moves code and changes no behaviour. The `cargo tree` check
      above is the claim that needed settling, and a command settles it.

- [ ] **Commit** — `git add Cargo.lock crates/altcanton-chain/Cargo.toml
      crates/altcanton-chain/src/lib.rs crates/altcanton-chain/src/testing.rs
      crates/altcanton-chain/tests/chain_reader.rs crates/altcanton-chain/tests/solana_orderer.rs
      crates/altcanton-participant/Cargo.toml`

  **`Cargo.lock` moves, and the repository commits it. Three entries, measured:**
  `altcanton-chain` into its own dependency list (the self dev-dependency), and
  `solana-address 2.6.1` and `solana-signer` into `altcanton-participant`'s. **This task adds two
  `solana-*` dev-dependencies**, not three: Task 2 already put `solana-keypair` there, and
  `altcanton-participant` already lists `altcanton-chain` as a normal dependency, so the
  feature-bearing dev-dependency line adds no lock entry of its own. Check with
  `git diff --stat Cargo.lock` before staging; if it has not moved, a manifest edit was missed.
  Tasks 2, 4 and 7 each move it too, for the same reason.

  ```
  Share the validator harness through altcanton-chain's testing feature

  tests/common/mod.rs becomes src/testing.rs, behind a testing feature.
  altcanton-chain dev-depends on itself to turn the feature on for its
  own integration tests, so no command line changes. altcanton-participant
  turns it on for the resume test branch 3.3b adds next.

  cargo tree --duplicates lists no second copy of the crate.
  ```

---

### Task 4: `initialize` at start-up, and the wrong-key WARN

**Files:**
- Modify: `crates/altcanton-chain/src/solana.rs`
- Modify: `crates/altcanton-chain/Cargo.toml` — one dev-dependency, `tracing-subscriber`
- Modify: `crates/altcanton-chain/src/reader.rs:215` — the `None` arm of `counter_now`, which
  runs `reader.rs:207-229` at `f1c145c`
- Test: `crates/altcanton-chain/tests/solana_orderer.rs`,
  `crates/altcanton-chain/tests/reader_offline.rs`

**Interfaces:**
- Consumes: nothing.
- Produces: `altcanton_chain::solana::initialize_if_absent(&RpcClient, &Keypair) ->
  Result<bool, OrderError>`.

- [ ] **Write the failing tests** — append to `crates/altcanton-chain/tests/solana_orderer.rs`:

  ```rust
  /// The ordinary path: the counter is missing, so this call creates it.
  #[tokio::test]
  #[ignore = "needs solana-test-validator; the validator group runs it"]
  async fn initialize_if_absent_creates_a_counter_that_does_not_exist() {
      let v = validator().await;
      let relay = Keypair::new();
      fund(v, &relay.pubkey()).await;
      assert!(solana::initialize_if_absent(&rpc(v), &relay).await.unwrap());
  }

  /// The restart path: the counter is already there, so this call sends nothing.
  #[tokio::test]
  #[ignore = "needs solana-test-validator; the validator group runs it"]
  async fn initialize_if_absent_leaves_a_counter_that_exists() {
      let v = validator().await;
      let relay = Keypair::new();
      fund(v, &relay.pubkey()).await;
      solana::initialize(&rpc(v), &relay).await.unwrap();
      assert!(!solana::initialize_if_absent(&rpc(v), &relay).await.unwrap());
  }

  /// **The classification, tested without a chain.** `already_created` is what decides whether a
  /// failed `initialize` means "another process got there first". The race that produces it
  /// cannot be staged deterministically, so this test stages the error instead.
  #[test]
  fn already_created_recognises_the_system_programs_account_already_in_use() {
      use solana_instruction::error::InstructionError;
      use solana_transaction_error::TransactionError;
      let signature = "s".to_string();
      let already = OrderError::Failed {
          signature: signature.clone(),
          error: TransactionError::InstructionError(0, InstructionError::Custom(0)),
      };
      assert!(solana::already_created(&already));
  }

  /// **Every other failure is a failure.** A second instruction's error 0, a different error
  /// code, and a non-instruction error must each escape rather than read as "already created".
  #[test]
  fn already_created_refuses_every_other_failure() {
      use solana_instruction::error::InstructionError;
      use solana_transaction_error::TransactionError;
      let s = || "s".to_string();
      for error in [
          // The receipt's own instruction, not Anchor's `init`.
          TransactionError::InstructionError(1, InstructionError::Custom(0)),
          // Anchor's own error space starts at 6000; error 0 there is not the system program's.
          TransactionError::InstructionError(0, InstructionError::Custom(6000)),
          TransactionError::InstructionError(0, InstructionError::InvalidAccountData),
      ] {
          let e = OrderError::Failed { signature: s(), error };
          assert!(!solana::already_created(&e), "{e}");
      }
      assert!(!solana::already_created(&OrderError::Chain("no rpc".into())));
  }
  ```

  **First add the one dev-dependency this test needs**, to
  `crates/altcanton-chain/Cargo.toml`. `altcanton-chain` does not have it at `f1c145c`, so without
  it the test does not compile:

  ```toml
  # The WARN test reads this crate's own event stream, the way `altcanton-view/tests/pipeline.rs`
  # and `altcanton-sync/tests/mediator_events.rs` read theirs.
  tracing-subscriber = { workspace = true }
  ```

  `serde_json` is already a dev-dependency of this crate, so it needs no line.

  And append to `crates/altcanton-chain/tests/reader_offline.rs` — **the WARN's test**. It reads
  the event stream, as `crates/altcanton-sync/tests/mediator_events.rs:20-42` does. **The writer
  type is called `Buffer`** in all six files that define one; do not invent a second name.
  **Their constructors differ**: `mediator_events.rs` builds it literally and only
  `altcanton-view/tests/pipeline.rs:25` defines a `new()`. Copy one file's whole shape:

  ```rust
  /// **A counter that does not exist reads as 0, and says so once.** A participant may start
  /// before the synchronizer calls `initialize`, and a `--relay-key` naming the wrong relay looks
  /// exactly the same. The WARN names the address this node derived, which is the only thing that
  /// tells an operator the two apart.
  #[tokio::test]
  async fn a_missing_counter_warns_once_and_names_the_address_it_derived() {
      // **`with_writer` takes a `MakeWriter`, not a writer.** Every event test here passes a
      // closure that clones the buffer, and `Buffer` itself implements only `std::io::Write`.
      // `with_writer(buffer.clone())` does not compile.
      let buffer = Buffer(std::sync::Arc::new(std::sync::Mutex::new(Vec::new())));
      let writer = buffer.clone();
      let subscriber = tracing_subscriber::fmt()
          .json()
          .with_max_level(tracing::Level::WARN)
          .with_writer(move || writer.clone())
          .finish();
      // `set_default`, not `set_global_default`, so this test can share its file with the
      // others. CLAUDE.md records why a `set_global_default` test needs a file to itself.
      let _guard = tracing::subscriber::set_default(subscriber);

      // An RPC endpoint that answers "no such account" for every getAccountInfo.
      let url = serve_absent_account().await;
      let relay = Address::new_unique();
      // **`config` already exists** at `reader_offline.rs:135`. It hard-codes `relay_key` and
      // `rpc_url`, so this test overrides both rather than adding a second helper.
      let keypair = Keypair::new();
      let keys = MemberKeys::new([("p1", keypair.pubkey())]).unwrap();
      let mut config = config("p1", keypair.insecure_clone(), keys, NOWHERE);
      config.relay_key = relay;
      config.rpc_url = url;
      let counter = altcanton_chain::solana::counter_address(&relay);

      // `read` at `Live` reads the counter, so it is what reaches the WARN.
      let _stream = altcanton_chain::reader::read(config, Start::Live).await.unwrap();

      // `events` and `with_message` are free functions in this idiom, not methods.
      let events = events(&buffer);
      let warns = with_message(&events, "no ordering counter at this address yet");
      assert_eq!(warns.len(), 1, "{events:#?}");
      assert_eq!(warns[0]["fields"]["counter"], counter.to_string());
      assert_eq!(warns[0]["fields"]["node"], "p1");
  }
  ```

  **Two helpers do not exist yet, and this task writes both.** They are the plan's one
  remaining placeholder, and each names its model:

  - **`Buffer`, `events` and `with_message`** — copy
    `crates/altcanton-sync/tests/mediator_events.rs:20-42` verbatim: the tuple struct, its
    `Clone`, its `std::io::Write` impl, and the two free functions. **Take all three from that one
    file.** `altcanton-view/tests/pipeline.rs` has a different shape — `with_message` is a method
    there and there is no `events` — and mixing the two is how this test first failed to compile.
    Neither `Buffer` has a `Default`.

    **One line cannot be copied verbatim, and Task 4 measured why.** `reader_offline.rs` imports
    `tokio::io::AsyncWriteExt` for its RPC stub, and that trait also gives `Vec<u8>` a `write`, so
    `mediator_events.rs`'s `self.0.lock().unwrap().write(bytes)` is an E0034 ambiguity here.
    Qualify it:

    ```rust
    std::io::Write::write(&mut *self.0.lock().unwrap(), bytes)
    ```

    `CLAUDE.md` records the same class for `T::from_leaves` under `#[derive(Payload)]`: two traits
    in scope declaring one method name.
  - **No new config helper.** `reader_offline.rs:135` already defines
    `fn config(id: &str, keypair: Keypair, keys: MemberKeys, relay_uri: &str) -> ReaderConfig`,
    and `NOWHERE` beside it at `:133`. The test calls that function and assigns the two fields it
    needs to change. **An earlier draft of this plan asked for an `offline_config(id)`
    extraction**, which would have been a second helper beside an existing one.
  - **`serve_absent_account()`** — bind a `tokio::net::TcpListener` on port 0, spawn a task, and
    return `format!("http://{addr}")`. The reader only calls `getAccountInfo` on this path, so one
    canned answer suffices. `chain_reader.rs:406-424` is the precedent: `rpc_proxy` reads the raw
    request at `:417` and splits the headers at `:419`. **An earlier draft cited
    `chain_reader.rs:507`**, which is a comment inside a different test.

    **Two things the body alone does not give you, and both stop the test dead.**

    - **It must accept in a loop.** `RpcClient` opens more than one connection, and a task that
      serves one and exits leaves the next call hanging until the fetch timeout. The test then
      fails on a timeout rather than on its assertion.
    - **It must write the HTTP framing**, not just the JSON. Without `Content-Length` the client
      waits for a body that never ends:

    ```rust
    let body = r#"{"jsonrpc":"2.0","result":{"context":{"apiVersion":"4.2.2","slot":1},"value":null},"id":1}"#;
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    ```

    Read the request first and discard it — a client that cannot write its body may not read the
    response.

- [ ] **Run them, watch them fail** — from `$R`:

  ```sh
  cargo test -p altcanton-chain --test reader_offline
  cargo test -p altcanton-chain --test solana_orderer already_created
  cargo test -p altcanton-chain --test solana_orderer -- --ignored
  ```

  The first fails on the missing WARN. The second and third fail to compile, because
  `already_created` does not exist.

  **The middle command is not optional.** The two `already_created` tests carry no `#[ignore]`,
  and `-- --ignored` runs ignored tests *only*, so the validator command never touches them. A
  filter by name is what reaches them, and they need no validator.

- [ ] **Write `initialize_if_absent`** — in `crates/altcanton-chain/src/solana.rs`, above
      `fn chain`:

  ```rust
  /// Create the relay's counter unless the chain already holds it. `true` when this call created it.
  ///
  /// **Two guards, and they answer different questions.** The read is the ordinary path: a
  /// synchronizer restarting against a live chain finds its counter and sends nothing. The error
  /// tolerance covers the start whose confirmation was lost, and the second synchronizer racing the
  /// first. `AccountAlreadyInUse` is the system program's error 0, raised by Anchor's `init` in
  /// instruction 0, which `a_second_initialize_fails` pins.
  pub async fn initialize_if_absent(rpc: &RpcClient, relay: &Keypair) -> Result<bool, OrderError> {
      let counter = counter_address(&relay.pubkey());
      let found = rpc
          .get_account_with_commitment(&counter, CommitmentConfig::finalized())
          .await
          .map_err(chain)?;
      if found.value.is_some() {
          return Ok(false);
      }
      match initialize(rpc, relay).await {
          Ok(_) => Ok(true),
          Err(e) if already_created(&e) => Ok(false),
          Err(e) => Err(e),
      }
  }

  /// Does this failed `initialize` mean another process created the counter first?
  ///
  /// **A function of its own, because the race that produces it cannot be staged.** Two
  /// `initialize_if_absent` calls at once build byte-identical transactions — `initialize` draws
  /// no nonce and no salt (`solana.rs:87-90`) — so they share one signature and the cluster
  /// deduplicates them. Both can then answer `Ok`. A test that raced two calls and asserted that
  /// exactly one created would be flaky, and an earlier draft of this plan wrote one.
  /// Classifying here instead makes the decision testable with no chain at all, while
  /// `a_second_initialize_fails` keeps pinning that the chain really produces this error.
  pub fn already_created(e: &OrderError) -> bool {
      matches!(e, OrderError::Failed { error, .. } if *error == ALREADY_IN_USE)
  }

  /// The system program's `AccountAlreadyInUse`, from Anchor's `init` in instruction 0.
  /// `a_second_initialize_fails` (`solana_orderer.rs:180-187`) pins the value.
  const ALREADY_IN_USE: solana_transaction_error::TransactionError =
      solana_transaction_error::TransactionError::InstructionError(
          0,
          solana_instruction::error::InstructionError::Custom(0),
      );
  ```

- [ ] **Write the WARN** — in `crates/altcanton-chain/src/reader.rs`, inside `counter_now`
      (`reader.rs:207-229` at `f1c145c`), replace the `None => return Ok(0),` arm at
      `reader.rs:215` with:

  ```rust
                      None => {
                          // **The design's accepted gap, made visible** (the pilot, 2026-09-19). A
                          // participant may start before the synchronizer calls `initialize`, and a
                          // `--relay-key` naming another relay derives an address no counter will
                          // ever hold. The two read the same, and the address is the only thing
                          // that tells an operator them apart. Refusing the second would need the
                          // relay to report its key, which changes `relay.proto`.
                          //
                          // **Once, not once per poll.** This arm returns, so the loop runs at most
                          // one iteration past it.
                          tracing::warn!(node = %self.config.id, counter = %self.counter,
                              "no ordering counter at this address yet");
                          return Ok(0);
                      }
  ```

- [ ] **Run them, watch them pass** — all three commands above.

- [ ] **Cover the paths, not just the outcome.** `initialize_if_absent` has four exits: the
      account is present; the send succeeds; the send fails and `already_created` says yes; the
      send fails and it says no. **Five tests cover them**, and none races.

  | Exit | Test |
  |---|---|
  | the account is present | `initialize_if_absent_leaves_a_counter_that_exists` |
  | the send succeeds | `initialize_if_absent_creates_a_counter_that_does_not_exist` |
  | the send fails, `already_created` says yes | `already_created_recognises_the_system_programs_account_already_in_use`, plus `a_second_initialize_fails` for the chain half |
  | the send fails, `already_created` says no | `already_created_refuses_every_other_failure`, and `initialize_if_absent_passes_a_failure_that_is_not_already_in_use_through` for the wiring |

  **Why the split, and what an earlier draft got wrong.** The third exit needs a real race: one
  process must create the counter between another's read and its send. An earlier draft staged
  that with `tokio::join!` over two `initialize_if_absent` calls and asserted that exactly one
  created. **That test is flaky.** `initialize` draws no nonce and no salt (`solana.rs:87-90`), so
  two concurrent calls build byte-identical transactions from the same finalized blockhash, share
  one signature, and the cluster deduplicates them — both can answer `Ok`, and `assert_ne!` then
  fails. **A lens found it by reading `initialize`, not by running it.**

  **`already_created` is the seam that removes the need for the race.** The two unit tests above
  pin the classification with no chain. `a_second_initialize_fails`
  (`solana_orderer.rs:180-187`) already pins that the chain really produces that error. Together
  they cover what the race would have, and they cover it every run.

  **One thing the seam does not cover: that `initialize_if_absent` consults it at all.** The fifth
  test closes that, and it needs no race either — an unfunded relay cannot pay the counter's rent,
  so its `initialize` fails for a reason `already_created` must reject:

  ```rust
  /// **A failure that is not `AccountAlreadyInUse` escapes.** Reading every failure as "already
  /// created" would let a synchronizer start against a counter that does not exist, and every
  /// participant would then idle on an empty history at sequence 0.
  #[tokio::test]
  #[ignore = "needs solana-test-validator; the validator group runs it"]
  async fn initialize_if_absent_passes_a_failure_that_is_not_already_in_use_through() {
      let v = validator().await;
      // Never funded, so the payer cannot pay the counter's rent.
      let relay = Keypair::new();
      let err = solana::initialize_if_absent(&rpc(v), &relay).await.unwrap_err();
      // **Read the error.** An `unwrap_err` that never looks passes for any reason at all.
      // Measured 2026-09-20: the RPC rejects this at preflight and the client maps it to
      // `Failed`, not `Chain`, because the payer's account does not exist.
      assert!(matches!(&err, OrderError::Failed { error: TransactionError::AccountNotFound, .. }),
          "{err:?}");
      assert!(!solana::already_created(&err), "{err}");
  }
  ```

- [ ] **Sabotage rows** — run each:

  | Row | Edit | Red | Green |
  |---|---|---|---|
  | B1 | the `found.value.is_some()` early return is deleted | **predicted green** — and that is the finding. The call then falls through to `initialize`, which fails with `InstructionError(0, Custom(0))` (pinned by `solana_orderer.rs:180-187`), which the next arm maps to `Ok(false)`. **The read guard and the error tolerance are two guards on one condition**, so deleting either leaves every test green. This is issue #159's shape, and `CLAUDE.md` records it. The read guard's real job is to save a transaction fee on every restart, which no test can see. Record it as an accept rather than adding a test that cannot distinguish them. |  |
  | B2 | `already_created`'s body becomes `matches!(e, OrderError::Failed { .. })`, dropping the error comparison | `already_created_refuses_every_other_failure`, on the loop's first case, **and `initialize_if_absent_passes_a_failure_that_is_not_already_in_use_through`**. Measured by Task 4. An earlier draft named only the unit test, because the fifth chain test was added to this task after the row was written. | `already_created_recognises_...`, and the two `initialize_if_absent_*counter*` tests |
  | B3 | the `None` arm's `return Ok(0)` becomes a fallthrough that sets `last` and retries | `a_missing_counter_warns_once_and_names_the_address_it_derived`. **Read how it fails.** The mock answers `null` every time, so `counter_now` never returns `Ok` and stops at `fetch_timeout`, which `config` sets to 300 ms. `read(..).await.unwrap()` then panics on `ReadError::Unreadable` **before the count assertion runs**. The row still settles that the `return` bounds the WARN, but it reddens by panic, not by the count. An earlier draft claimed the count reddens, and an earlier one still moved the WARN above the `match`, which cannot redden at all. | the rest |
  | B4 | the WARN's `counter` field becomes `self.config.relay_key` | the same test's address assertion | the count assertion |
  | B5 | `ALREADY_IN_USE`'s instruction index changes from 0 to 1 | `already_created_recognises_the_system_programs_account_already_in_use`, and the first case of `already_created_refuses_every_other_failure`. **It settles that the index is load-bearing**, which matters because the receipt is instruction 0 in an `order` transaction and Anchor's `init` is instruction 0 here. | the chain tests |

- [ ] **Commit** — `git add Cargo.lock crates/altcanton-chain/Cargo.toml
      crates/altcanton-chain/src/reader.rs crates/altcanton-chain/src/solana.rs
      crates/altcanton-chain/tests/reader_offline.rs crates/altcanton-chain/tests/solana_orderer.rs`

  ```
  Create the ordering counter at start-up, and warn when none exists

  initialize_if_absent reads the counter before it sends, and reads
  AccountAlreadyInUse as "already created" for the start whose
  confirmation was lost. A reader that finds no counter logs one WARN
  naming the address it derived, which is what tells an operator a
  wrong --relay-key from a synchronizer that has not started yet.
  ```

---

### Task 5: the participant binary's wiring

**Files:**
- Modify: `crates/altcanton-participant/src/main.rs` (rewritten)

**Interfaces:**
- Consumes: `ParticipantConfig::{ordering, chain, synchronizer}` and
  `ChainConfig::{orderer, reader, fetch_timeout}` from Task 2.
- Produces: nothing other tasks import. Task 7's demo and Task 8's test drive the same wiring
  through their own code.

**The whole file is below, and it ran.** Four functions replace one: `main` picks the ordering,
`on_grpc` and `on_chain` build the stream and the orderer, and `serve` and `report` are generic
over both.

- [ ] **Write the failing test** — this task's deliverable is a binary, and the repository has no
      test that runs one. **The gate is the compiler plus Task 8**, which drives this exact wiring
      end to end. Write no test here, and say so in the commit. **Task 8 is where this task fails
      if it is wrong**, which is why the two tasks sit in one branch.

- [ ] **Replace `crates/altcanton-participant/src/main.rs`** with the file below. It keeps every
      comment the old file carried, because each one still explains its line.

  ```rust
  use altcanton_chain::config::ChainConfig;
  use altcanton_chain::reader::{self, Start};
  use altcanton_chain::{Delivery, Orderer};
  use altcanton_participant::client;
  use altcanton_participant::config::ParticipantConfig;
  use altcanton_participant::run;
  use altcanton_participant::submission::SubmissionService;
  use altcanton_proto::participant::submission_server::SubmissionServer;
  use altcanton_proto::{Envelope, SubscribeRequest};
  use altcanton_store::Neo4jStore;
  use altcanton_view::ParticipantStore;
  use std::time::Duration;
  use tokio_stream::Stream;
  use tonic::transport::Server;
  use tracing_subscriber::filter::LevelFilter;
  use tracing_subscriber::EnvFilter;

  type BoxError = Box<dyn std::error::Error>;

  #[tokio::main]
  async fn main() -> Result<(), BoxError> {
      // The same block as the synchronizer binary and the demo. See the comment in
      // crates/altcanton-sync/src/main.rs for why there is no shared helper, and for
      // the two ways stderr can carry a line that is not JSON.
      let filter = EnvFilter::builder()
          .with_default_directive(LevelFilter::INFO.into())
          .from_env_lossy();
      // neo4rs talks at INFO about its connection pool — eight lines per demo run
      // about pool sizes and new connections, none of them about the ledger. This
      // cuts that target to WARN, which keeps every warning it raises: the
      // client-side-routing notice, and the two that matter, telling an operator that
      // a store URI's embedded credentials and its path are being ignored. An earlier
      // revision used `neo4rs=error` here and lost those two.
      //
      // Applied only when RUST_LOG carries directives, so the variable stays
      // authoritative. Tested for a non-empty value rather than for presence:
      // `RUST_LOG=` is set but supplies nothing, and `from_env_lossy` then yields the
      // same filter as an unset one. Matching on presence alone would drop this cut
      // for a shell wrapper or a compose file that exports the name empty.
      let filter = match std::env::var("RUST_LOG") {
          Ok(directives) if !directives.trim().is_empty() => filter,
          _ => filter.add_directive("neo4rs=warn".parse().expect("a literal directive")),
      };
      tracing_subscriber::fmt()
          .json()
          .with_current_span(true)
          .with_span_list(true)
          .with_writer(std::io::stderr)
          .with_env_filter(filter)
          .init();

      let mut cfg = ParticipantConfig::parse(std::env::args().skip(1))?;
      // Joined rather than recorded with `?`, for the reason submission.rs gives:
      // `Debug` on a `Vec<String>` puts escaped Rust syntax into the JSON.
      tracing::info!(
          node = %cfg.id,
          parties = %cfg.parties.join(","),
          // The chain path has no synchronizer to name, and the relay is what it talks to.
          synchronizer = %cfg.synchronizer.clone().unwrap_or_default(),
          ordering = ?cfg.ordering,
          "participant starting"
      );
      match cfg.chain.take() {
          Some(chain) => on_chain(cfg, chain).await,
          None => on_grpc(cfg).await,
      }
  }

  /// `--ordering grpc`: subscribe to the synchronizer and order through it.
  async fn on_grpc(cfg: ParticipantConfig) -> Result<(), BoxError> {
      let synchronizer = cfg.synchronizer.clone().expect("--ordering grpc requires --synchronizer");
      let mut c = client::connect(synchronizer).await?;

      if let Some(uri) = cfg.store_uri.clone() {
          let store = connect_store(&cfg, &uri).await?;
          // Delivery is live-only. A submission sequenced before this participant
          // subscribes never reaches it, and the request then waits for an outcome
          // that cannot arrive. So register first, and bind the listener only after.
          let stream = run::subscribe(&mut c, &cfg.id, &cfg.parties)
              .await
              .map_err(|e| -> BoxError { e })?;
          // The gRPC stream carries no cursor, so no delivery ever reads this bound. The chain
          // path passes `--fetch-timeout-ms` instead.
          return serve(cfg, store, stream, c, reader::DEFAULT_FETCH_TIMEOUT).await;
      }

      // 3a behaviour: subscribe first (live-only), so the node observes its own
      // submission in the ordered stream, then report what arrives.
      let stream = c
          .subscribe(SubscribeRequest { subscriber: cfg.id.clone(), parties: cfg.parties.clone() })
          .await?
          .into_inner();
      report(cfg, stream, c).await
  }

  /// `--ordering solana`: read the chain and order on it. The synchronizer runs no sequencer here,
  /// so nothing is dialled but the relay and the RPC endpoint.
  async fn on_chain(cfg: ParticipantConfig, chain: ChainConfig) -> Result<(), BoxError> {
      let orderer = chain.orderer(&cfg.id)?;

      if let Some(uri) = cfg.store_uri.clone() {
          let store = connect_store(&cfg, &uri).await?;
          // **A persisted store resumes, a fresh one starts live, and a mixed one is refused.**
          // The watermark alone is not enough: the reader pages by signature.
          let start = match (store.applied_seq().await?, store.last_signature().await?) {
              (applied, Some(signature)) if applied >= 0 => {
                  Start::After { next: applied as u64 + 1, signature: signature.parse()? }
              }
              // **A watermark with no signature moved off the chain**, under `--ordering grpc`.
              // Starting at `Live` would skip every sequence between, and the next delivery would
              // read as a hole: `check_watermark` stops the node with a gap, naming a cause that
              // is not the real one. Refuse here, where the message can say what happened.
              (applied, None) if applied >= 0 => {
                  return Err(format!(
                      "this store's watermark is at {applied} with no chain signature beside it, \
                       so it was written under --ordering grpc; the chain reader has nothing to \
                       resume from. Use a fresh store, or keep this one on --ordering grpc."
                  )
                  .into());
              }
              _ => Start::Live,
          };
          tracing::info!(node = %cfg.id, start = ?start, "reading the chain");
          let stream = reader::read(chain.reader(&cfg.id), start).await?;
          return serve(cfg, store, stream, orderer, chain.fetch_timeout).await;
      }

      let stream = reader::read(chain.reader(&cfg.id), Start::Live).await?;
      report(cfg, stream, orderer).await
  }

  async fn connect_store(cfg: &ParticipantConfig, uri: &str) -> Result<ParticipantStore, BoxError> {
      let store = ParticipantStore::connect(
          &cfg.id,
          uri,
          cfg.store_user.as_deref().unwrap_or("neo4j"),
          cfg.store_pass.as_deref().unwrap_or("neo4j"),
      )
      .await?;
      store.bootstrap().await?;
      Ok(store)
  }

  /// The 3b view path: project, validate and apply every delivery, and serve submissions when
  /// `--listen` is given. **One function for both orderings**, because only the stream and the
  /// orderer differ between them.
  async fn serve<S, M, E, O>(
      cfg: ParticipantConfig,
      store: ParticipantStore,
      stream: S,
      orderer: O,
      queue_wait: Duration,
  ) -> Result<(), BoxError>
  where
      S: Stream<Item = Result<M, E>> + Unpin + Send + 'static,
      M: Into<Delivery> + Send + 'static,
      E: Into<Box<dyn std::error::Error + Send + Sync>> + Send + 'static,
      O: Orderer + Clone + Send + Sync + 'static,
  {
      // The view path owns the subscription and never returns, so it cannot
      // also submit. Say so rather than accepting the flag and ignoring it.
      if cfg.submit.is_some() {
          return Err("--submit is not supported with --store-uri: a node applying the stream cannot also submit".into());
      }
      let parties: Vec<altcanton_model::PartyId> =
          cfg.parties.iter().cloned().map(altcanton_model::PartyId).collect();

      let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
      // Taken before `store` moves into the apply loop. `Neo4jStore` clones as a
      // handle onto one pool, so the service opens no second connection.
      let submission_store: Neo4jStore = store.inner.clone();

      // The apply loop takes the sender itself, not a clone, so it holds the last
      // one. A broadcast channel closes only when every sender drops, and a sender
      // kept here would leave a request waiting on a loop that has stopped.
      // Subscribed only when `--listen` is given: without it nothing would ever read
      // it, and a live, never-read receiver would make `send`'s "nothing is
      // subscribed" comment in `run.rs` false for this binary.
      let submission_outcomes = cfg.listen.is_some().then(|| outcomes.subscribe());

      let mut apply = tokio::spawn(run::apply_stream(
          stream,
          store,
          cfg.id.clone(),
          parties,
          cfg.mediator.clone(),
          cfg.components.clone(),
          orderer.clone(),
          outcomes,
          queue_wait,
      ));

      let Some(listen) = cfg.listen.clone() else {
          return apply.await?.map_err(|e| -> BoxError { e });
      };

      let svc = SubmissionService::new(
          cfg.id.clone(),
          cfg.parties.clone(),
          cfg.party_map.clone(),
          cfg.mediator.clone(),
          submission_store,
          cfg.components.clone(),
          orderer,
          submission_outcomes.expect("--listen was Some, so outcomes was subscribed above"),
      );
      // Worded as a start, not a success: the bind that could still fail happens
      // inside the spawned `serve` below, after this reports.
      tracing::info!(node = %cfg.id, listen = %listen, "submission service starting");
      let addr = listen.parse()?;
      let mut serving =
          tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc)).serve(addr));

      // A participant whose apply loop stopped would accept submissions whose
      // outcome it can never report, answering every one with Aborted. Stop
      // instead, with the apply loop's own error.
      tokio::select! {
          applied = &mut apply => {
              applied?.map_err(|e| -> BoxError { e })?;
              Ok(())
          }
          served = &mut serving => {
              served??;
              Ok(())
          }
      }
  }

  /// The 3a transport path: submit once if asked, then report what arrives. No store, no apply.
  ///
  /// Every event below is INFO, and so is the default filter. This path's whole
  /// output is one event per delivered message, and it printing nothing on an
  /// unconfigured run is what settled the default level — see CLAUDE.md, "Logging
  /// is `tracing`".
  async fn report<S, M, E, O>(cfg: ParticipantConfig, mut stream: S, orderer: O) -> Result<(), BoxError>
  where
      S: Stream<Item = Result<M, E>> + Unpin,
      M: Into<Delivery>,
      E: std::error::Error + Send + Sync + 'static,
      O: Orderer,
  {
      use tokio_stream::StreamExt;
      if let Some(payload) = cfg.submit.clone() {
          let seq = orderer
              .submit(cfg.id.clone(), vec![Envelope::broadcast(payload.into_bytes())])
              .await?;
          tracing::info!(node = %cfg.id, seq, "submitted payload");
      }
      while let Some(item) = stream.next().await {
          let m = item?.into().message;
          // The 3a path has no store and no apply loop, so this event has no span to
          // sit in. `node` as a field is what carries the identity here.
          tracing::info!(
              node = %cfg.id,
              seq = m.sequence,
              sender = %m.sender,
              envelopes = m.envelopes.len(),
              bytes = m.envelopes.iter().map(|e| e.payload.len()).sum::<usize>(),
              "delivered"
          );
      }
      Ok(())
  }
  ```

- [ ] **Test the store this node refuses.** The pilot chose on 2026-09-20 to refuse a store
      whose watermark moved under `--ordering grpc`, rather than start at `Live` and stop later
      with a gap that names the wrong cause. **The check is four lines in `on_chain` and no test
      runs a binary**, so extract the decision:

  ```rust
  // crates/altcanton-chain/src/reader.rs, beside `Start`.
  /// Where a store's own watermark says this reader should begin.
  ///
  /// **A watermark with no signature beside it moved off the chain**, under `--ordering grpc`.
  /// The reader pages by signature, so it has nothing to resume from, and starting at `Live`
  /// would skip every sequence between and stop the node with a gap that names the wrong cause.
  pub fn start_from(applied: i64, signature: Option<&str>) -> Result<Start, String> {
      match (applied, signature) {
          (applied, Some(s)) if applied >= 0 => Ok(Start::After {
              next: applied as u64 + 1,
              signature: s.parse().map_err(|e| format!("the stored signature {s}: {e}"))?,
          }),
          (applied, None) if applied >= 0 => Err(format!(
              "this store's watermark is at {applied} with no chain signature beside it, so it \
               was written under --ordering grpc; the chain reader has nothing to resume from"
          )),
          _ => Ok(Start::Live),
      }
  }
  ```

  Its three arms, in `crates/altcanton-chain/tests/reader_offline.rs`:

  ```rust
  #[test]
  fn a_fresh_store_starts_live() {
      assert_eq!(start_from(-1, None).unwrap(), Start::Live);
  }

  #[test]
  fn a_store_with_a_signature_resumes_after_it() {
      // **Not `Signature::new_unique()`**: it sits behind solana-signature's `rand` feature,
      // which this workspace does not enable. `reader_offline.rs` already uses the byte form.
      let signature = Signature::from([9; 64]).to_string();
      let start = start_from(41, Some(&signature)).unwrap();
      assert_eq!(start, Start::After { next: 42, signature: signature.parse().unwrap() });
  }

  /// A store applied under `--ordering grpc` has a watermark and no signature.
  #[test]
  fn a_watermark_with_no_signature_is_refused_and_says_why() {
      let e = start_from(41, None).unwrap_err();
      assert!(e.contains("written under --ordering grpc"), "{e}");
      assert!(e.contains("41"), "{e}");
  }
  ```

  `on_chain` then reads `start_from(store.applied_seq().await?, store.last_signature().await?.as_deref())?`.

- [ ] **Run it, watch it pass** — from `$R`:

  ```sh
  cargo xtask lint
  cargo test -p altcanton-chain --test reader_offline
  cargo clippy --workspace --all-targets 2>&1 | rg '^warning' -A 3 | rg '^\s+-->' | sort | uniq
  ```

  The first exits 0. The second prints the same seven locations, and no line naming `main.rs`.

- [ ] **Prove the gRPC path did not move** — from `$R`, the participant group:

  ```sh
  docker ps -q
  cargo test -p altcanton-participant -- --test-threads=1
  docker ps -q
  ```

  It must pass with its count at `f1c145c` plus Task 2's new config tests. Both `docker ps -q`
  print nothing.

- [ ] **Sabotage row** — run it:

  | Row | Edit | Red | Green |
  |---|---|---|---|
  | C1 | `on_chain` passes `reader::DEFAULT_FETCH_TIMEOUT` to `serve` instead of `chain.fetch_timeout`, so `--fetch-timeout-ms` no longer reaches the apply queue's bound | **predicted green** — no test runs the binary, so nothing sees which value arrives. **It names the one wiring change plan 3.3a deliberately left to this branch**, and says that wiring is unproven. Accepted gap 4 covers it. The two values are equal by default, so even a test of the default could not tell them apart: only a run with a non-default `--fetch-timeout-ms` could. |  |

  **An earlier draft's C1 was different and worse.** It passed `Duration::ZERO` on the *gRPC* path
  and predicted green. That is green by construction: `timeout` is reached only for a delivery
  whose cursor is `Some`, and no gRPC delivery has one, so no value changes anything. A row whose
  outcome the code's shape fixes in advance measures nothing. Plan 3.3a's row S3 already pinned
  the real claim there.

- [ ] **Commit** — `git add crates/altcanton-chain/src/reader.rs
      crates/altcanton-chain/tests/reader_offline.rs crates/altcanton-participant/src/main.rs`

  **All three, not just `main.rs`.** This task adds `start_from` to the reader and its three
  tests, and a commit holding a `main.rs` that calls a `start_from` it does not contain would not
  build. `Cargo.lock` does not move here.

  ```
  Run the participant on either ordering

  --ordering solana builds a chain reader and a SolanaOrderer where
  --ordering grpc builds a subscription and a SequencerClient. One
  generic function serves both, so the view path, the submission service
  and the 3a transport path each have one copy.

  reader::start_from decides where a store resumes. One holding a chain
  signature resumes after it. A fresh store starts at the counter's
  current value. One whose watermark moved off the chain under --ordering
  grpc is refused, because the reader pages by signature and has none;
  starting live would stop the node later with a gap that names the wrong
  cause. The pilot chose that on 2026-09-20.

  The chain path passes --fetch-timeout-ms as the apply queue's wait
  bound, which plan 3.3a left to this branch.

  No test covers a binary. Task 8's resume test drives this wiring.
  ```

---

### Task 6: the synchronizer binary's wiring

**Files:**
- Modify: `crates/altcanton-sync/src/main.rs` (rewritten)
- Modify: `crates/altcanton-chain/src/config.rs` — `check_relay_key`, added to the module Task 2
  created
- Modify: `crates/altcanton-sync/src/lib.rs` — `pub async fn pump`
- Test: `crates/altcanton-chain/tests/reader_offline.rs` — `check_relay_key`'s two arms
- Create: `crates/altcanton-sync/tests/pump.rs` — the pump's two tests

**Interfaces:**
- Consumes: `SyncConfig::{ordering, chain, relay_keypair, batch_dir}` from Task 2, and
  `solana::initialize_if_absent` from Task 4.
- Produces: nothing other tasks import.

**Under `--ordering solana` this process runs the relay and the mediator, and starts no
sequencer.** `--listen` binds the relay. The mediator reads the chain instead of subscribing.

- [ ] **Write the failing test** — as in Task 5, the deliverable is a binary and no test runs one.
      **The gate is the compiler, Task 7's demo and Task 8's test.**

- [ ] **Replace `crates/altcanton-sync/src/main.rs`** with the file below. `on_grpc` is today's
      `main` unchanged but for the `INBOX` constant, which names the 1024 that was a literal.

  ```rust
  use altcanton_chain::config::{ChainConfig, Ordering};
  use altcanton_chain::reader::{self, Start};
  use altcanton_chain::solana;
  use altcanton_proto::relay_proto::relay_server::RelayServer;
  use altcanton_proto::{SequencedMessage, SequencerServer};
  use altcanton_sync::{RelayService, SequencerHandle, SequencerService, SyncConfig, SYNCHRONIZER};
  use std::sync::Arc;
  use tokio::sync::mpsc;
  use tonic::transport::Server;
  // **No `tokio_stream::StreamExt` here.** The pump owns the `next()` loop now and lives in
  // `lib.rs`, so importing it in `main.rs` would fire `unused_imports` and make an eighth
  // warning location. An earlier draft of this listing carried the line.
  use tracing_subscriber::filter::LevelFilter;
  use tracing_subscriber::EnvFilter;

  type BoxError = Box<dyn std::error::Error>;

  /// How many deliveries wait for the mediator before the chain reader waits for it. It matches the
  /// depth `SequencerHandle::spawn` gives the mediator's subscription on the gRPC path.
  const INBOX: usize = 1024;

  #[tokio::main]
  async fn main() -> Result<(), BoxError> {
      // Newline-delimited JSON on stderr, filtered by RUST_LOG. The default is INFO,
      // so an unconfigured run reports what each node did as well as what went wrong.
      // A node that says nothing is then a node that did nothing, which is what the
      // 3a transport path needs: its whole output is one event per delivered message. There is no shared
      // helper for this block: the three copies are identical, which is what a tokio
      // or tonic binary does.
      //
      // Two lines can still reach stderr without being JSON. A config error, or a
      // mediator that stopped, leaves `main` with an `Err`, and Rust's `Termination`
      // writes `Error: <Debug>` itself.
      // And an unparseable RUST_LOG makes `from_env_lossy` print `ignoring ...` and
      // then run at the default, so a typo'd level shows neither events nor a
      // machine-readable reason.
      let filter = EnvFilter::builder()
          .with_default_directive(LevelFilter::INFO.into())
          .from_env_lossy();
      // neo4rs talks at INFO about its connection pool — eight lines per demo run
      // about pool sizes and new connections, none of them about the ledger. This
      // cuts that target to WARN, which keeps every warning it raises: the
      // client-side-routing notice, and the two that matter, telling an operator that
      // a store URI's embedded credentials and its path are being ignored. An earlier
      // revision used `neo4rs=error` here and lost those two.
      //
      // Applied only when RUST_LOG carries directives, so the variable stays
      // authoritative. Tested for a non-empty value rather than for presence:
      // `RUST_LOG=` is set but supplies nothing, and `from_env_lossy` then yields the
      // same filter as an unset one. Matching on presence alone would drop this cut
      // for a shell wrapper or a compose file that exports the name empty.
      let filter = match std::env::var("RUST_LOG") {
          Ok(directives) if !directives.trim().is_empty() => filter,
          _ => filter.add_directive("neo4rs=warn".parse().expect("a literal directive")),
      };
      tracing_subscriber::fmt()
          .json()
          .with_current_span(true)
          .with_span_list(true)
          .with_writer(std::io::stderr)
          .with_env_filter(filter)
          .init();

      let mut cfg = SyncConfig::parse(std::env::args().skip(1))?;
      match cfg.ordering {
          Ordering::Grpc => on_grpc(cfg).await,
          Ordering::Solana => {
              let chain = cfg.chain.take().expect("--ordering solana resolves a chain config");
              on_chain(cfg, chain).await
          }
      }
  }

  /// `--ordering grpc`: the in-memory sequencer serves `--listen`, and the mediator subscribes to it.
  async fn on_grpc(cfg: SyncConfig) -> Result<(), BoxError> {
      let addr = cfg.listen.parse()?;
      let handle = SequencerHandle::spawn(INBOX);
      // Subscribe, then spawn. Delivery is live-only, so a mediator that subscribed
      // inside its own spawned future could miss a tree submitted meanwhile: the
      // rule `altcanton_participant::run::subscribe` states, applied here. The event
      // sits between the two, so a line saying the mediator subscribed is written
      // only once it has.
      let mediator_cfg = cfg.mediator_config();
      let inbox = handle.subscribe(mediator_cfg.mediator.clone()).await;
      tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, "mediator subscribed");
      let mut mediator =
          tokio::spawn(altcanton_sync::mediator::run(handle.clone(), mediator_cfg, inbox));
      let svc = SequencerService::new(handle, cfg.parties.clone());
      // `node` here too. This event is outside the actor, so it has no span, and it
      // is the one event a reader of this binary's stream sees first.
      tracing::info!(node = SYNCHRONIZER, listen = %cfg.listen, "sequencer listening");
      let serving = Server::builder().add_service(SequencerServer::new(svc)).serve(addr);
      // **A stopped mediator stops the binary.** It returns when a verdict fails to
      // order, which can strand every recipient's locks, or when its inbox closes. The
      // inbox closes when the sequencer drops the mediator as a slow subscriber (§7),
      // or when the sequencer stops. A synchronizer serving submits with no mediator
      // behind it would sequence requests that never draw a verdict.
      tokio::select! {
          served = serving => served?,
          stopped = &mut mediator => {
              stopped??;
              return Err("the mediator's inbox closed".into());
          }
      }
      Ok(())
  }

  /// `--ordering solana`: `--listen` serves the relay, the chain assigns every sequence, and the
  /// mediator reads the chain rather than an in-process subscription. **No sequencer runs here.**
  async fn on_chain(cfg: SyncConfig, chain: ChainConfig) -> Result<(), BoxError> {
      let addr = cfg.listen.parse()?;
      let relay_keypair = cfg.relay_keypair.as_ref().expect("--ordering solana requires it");
      let relay_keypair = Arc::new(
          solana_keypair::read_keypair_file(relay_keypair)
              .map_err(|e| format!("--relay-keypair {}: {e}", relay_keypair.display()))?,
      );
      // **The relay's key derives the counter**, so a `--relay-key` naming another one would point
      // every reader at a counter this process never writes. Refused here, where the message can
      // name both keys, rather than leaving every participant idling on an empty history.
      //
      // The comparison lives in `altcanton_chain::config` because that module already imports
      // `solana_address::Address`, and because a free function can be tested without a binary.
      let relay_key = solana_signer::Signer::pubkey(relay_keypair.as_ref());
      altcanton_chain::config::check_relay_key(&chain.relay_key, &relay_key)?;
      let batch_dir = cfg.batch_dir.clone().expect("--ordering solana requires it");
      // `RelayService::new` needs the directory to exist. Created here, with its parents, because
      // refusing to start over a missing directory helps nobody.
      std::fs::create_dir_all(&batch_dir)
          .map_err(|e| format!("--batch-dir {}: {e}", batch_dir.display()))?;

      let created = solana::initialize_if_absent(&chain.rpc(), &relay_keypair).await?;
      tracing::info!(node = SYNCHRONIZER, counter = %solana::counter_address(&relay_key), created,
          "the ordering counter is ready");

      // The mediator's own submitter and its own view of the chain. It reads at `Live`: this piece
      // persists no mediator state, so a restart settles only what the chain orders after it.
      let orderer = chain.orderer(&cfg.mediator)?;
      let stream = reader::read(chain.reader(&cfg.mediator), Start::Live).await?;
      let (tx, inbox) = mpsc::channel::<SequencedMessage>(INBOX);
      // The pump is `altcanton_sync::pump`, a function rather than a block, so that a test can
      // drive it. Nothing in this repository runs a binary.
      let mut reading = tokio::spawn(altcanton_sync::pump(stream, tx));
      tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, "mediator reading the chain");
      let mut mediator =
          tokio::spawn(altcanton_sync::mediator::run(orderer, cfg.mediator_config(), inbox));

      let svc = RelayService::new(relay_keypair, chain.members.clone(), batch_dir);
      tracing::info!(node = SYNCHRONIZER, listen = %cfg.listen, "relay listening");
      let serving = Server::builder().add_service(RelayServer::new(svc)).serve(addr);
      tokio::select! {
          served = serving => served?,
          stopped = &mut mediator => {
              stopped??;
              return Err("the mediator's inbox closed".into());
          }
          read = &mut reading => {
              read??;
              return Err("the chain reader ended".into());
          }
      }
      Ok(())
  }
  ```

- [ ] **Run it, watch it pass** — from `$R`:

  ```sh
  cargo xtask lint
  cargo test -p altcanton-sync --test config
  ```

- [ ] **Prove the gRPC path did not move** — the workspace group, which holds every
      `altcanton-sync` test:

  ```sh
  cargo test --workspace --exclude altcanton-store --exclude altcanton-view \
      --exclude altcanton-ledger --exclude altcanton-participant
  ```

- [ ] **Write `pump`, and test that it waits.** The pilot chose this on 2026-09-20, against
      leaving the pump inline and accepting that nothing tests it. In
      `crates/altcanton-sync/src/lib.rs`, beside the other `pub mod` lines:

  ```rust
  /// Feed a mediator from a stream of chain deliveries.
  ///
  /// **It waits rather than dropping.** §7 drops a slow gRPC subscriber, and this does not: a
  /// full inbox holds the reader, whose own channel then holds its RPC paging. Losing a sequence
  /// would leave the mediator's deadlines counting a tree it never saw.
  ///
  /// **A function rather than a block inside `main`**, because nothing in this repository runs a
  /// binary, and an invariant no test can reach is an invariant held up by reading alone.
  pub async fn pump<S, E>(mut stream: S, tx: mpsc::Sender<SequencedMessage>) -> Result<(), E>
  where
      S: Stream<Item = Result<altcanton_chain::Delivery, E>> + Unpin,
  {
      while let Some(item) = stream.next().await {
          // The mediator stopped; its own error is the one that matters, so this ends quietly.
          if tx.send(item?.message).await.is_err() {
              return Ok(());
          }
      }
      Ok(())
  }
  ```

  Then two tests, in a new `crates/altcanton-sync/tests/pump.rs`. **Neither needs a chain**: the
  stream is `tokio_stream::iter`.

  ```rust
  /// **A full inbox holds the pump; it never drops a sequence.** This is the Solana ordering
  /// design's back-pressure rule, and row D2 is what proves the rule is load-bearing.
  #[tokio::test]
  async fn a_full_inbox_holds_the_pump_rather_than_losing_a_sequence() {
      let (tx, mut inbox) = mpsc::channel::<SequencedMessage>(2);
      let deliveries: Vec<Result<Delivery, ReadError>> =
          (0..5).map(|sequence| Ok(delivery(sequence))).collect();
      let mut pumping = tokio::spawn(pump(tokio_stream::iter(deliveries), tx));

      // The inbox holds two. The pump must still be running, because three have nowhere to go.
      tokio::time::sleep(Duration::from_millis(100)).await;
      assert!(!pumping.is_finished(), "the pump ran past a full inbox");

      // Drain, and every sequence arrives in order, none lost.
      let mut seen = Vec::new();
      while seen.len() < 5 {
          seen.push(inbox.recv().await.expect("the pump is still sending").sequence);
      }
      assert_eq!(seen, vec![0, 1, 2, 3, 4]);
      (&mut pumping).await.unwrap().unwrap();
  }

  /// A read error ends the pump and reaches its caller, which is what stops the synchronizer.
  #[tokio::test]
  async fn a_read_error_ends_the_pump_and_is_returned() {
      let (tx, _inbox) = mpsc::channel::<SequencedMessage>(8);
      let deliveries: Vec<Result<Delivery, ReadError>> =
          vec![Ok(delivery(0)), Err(ReadError::Unreadable { last: "no rpc".into() })];
      let e = pump(tokio_stream::iter(deliveries), tx).await.unwrap_err();
      assert!(matches!(e, ReadError::Unreadable { .. }), "{e}");
  }

  fn delivery(sequence: u64) -> Delivery {
      Delivery {
          message: SequencedMessage { sequence, sender: "alice".into(), envelopes: vec![] },
          cursor: Some(format!("sig{sequence}")),
      }
  }
  ```

  **Watch the first test fail before `pump` waits.** Change `tx.send(..).await` to `let _ =
  tx.try_send(..)`: the pump then drops three deliveries and runs to the end of the stream.
  **It fails at the `is_finished` assertion, not at `recv`** — measured by Task 6. The pump
  finishes and drops its sender, so `recv` would return `None` rather than hang, but the test
  never reaches it. That is row D2, which this task turns from permanently green into a real
  row.

- [ ] **Cover the paths, not just the outcome.** `on_chain` has **seven** early exits before
      its `select!`: `--listen` does not parse; the keypair file does not read; `--relay-key`
      disagrees with it; `--batch-dir` cannot be created; `initialize_if_absent` fails;
      `chain.orderer` fails; `reader::read` fails. **Three are this task's own invention** — the
      key comparison, the directory creation, and the `initialize` call — and the other four
      belong to functions Tasks 2 and 4 already test.

  **The key comparison is the one worth a test here.** Extract it into a free function and test
  it there.

  **It goes in `crates/altcanton-chain/src/config.rs`, not in `altcanton-sync`.** That module
  already imports `solana_address::Address`; `altcanton-sync` does not, and it lists only
  `solana-keypair` and `solana-signer`. Putting it there would mean a new dependency for one
  comparison.

  ```rust
  /// The relay's key must be the one every reader derives its counter from. A synchronizer whose
  /// `--relay-key` names another key would point every reader at a counter it never writes.
  pub fn check_relay_key(configured: &Address, held: &Address) -> Result<(), String> {
      if configured == held {
          return Ok(());
      }
      Err(format!("--relay-key names {configured}, and --relay-keypair holds {held}"))
  }
  ```

  Call it from `altcanton-sync/src/main.rs::on_chain` in place of the inline `if`, and test both
  arms in `crates/altcanton-chain/tests/reader_offline.rs`, which needs no validator.
  **Both the function and its tests live in `altcanton-chain`**, so `altcanton-sync` gains no
  file in this task beyond its own `main.rs`:

  ```rust
  #[test]
  fn a_relay_key_that_matches_the_keypair_passes() {
      let key = Address::new_unique();
      assert!(altcanton_chain::config::check_relay_key(&key, &key).is_ok());
  }

  #[test]
  fn a_relay_key_that_disagrees_with_the_keypair_names_both() {
      let (configured, held) = (Address::new_unique(), Address::new_unique());
      let e = altcanton_chain::config::check_relay_key(&configured, &held).unwrap_err();
      assert_eq!(e, format!("--relay-key names {configured}, and --relay-keypair holds {held}"));
  }
  ```

  **The `on_chain` listing above already calls it**, so there is one copy of this comparison and
  not two. **The spike compiled an inline `if` instead**, and a lens found that the plan then
  carried both forms as things to do. If a step below still shows the inline `if`, the listing is
  the one to follow.

- [ ] **Sabotage rows** — run each:

  | Row | Edit | Red | Green |
  |---|---|---|---|
  | D1 | `check_relay_key`'s `==` becomes `!=` | both of its tests |  |
  | D2 | `pump`'s `tx.send(..).await` becomes `let _ = tx.try_send(..)` | `a_full_inbox_holds_the_pump_rather_than_losing_a_sequence`, which loses three of five deliveries and fails at its `is_finished` assertion — **not at `recv`**, measured by Task 6. **The pilot chose on 2026-09-20 to extract `pump` so this row could exist**; an earlier draft left it inline and the row was permanently green. | `a_read_error_ends_the_pump_and_is_returned` |

- [ ] **Commit** — `git add crates/altcanton-chain/src/config.rs
      crates/altcanton-chain/tests/reader_offline.rs crates/altcanton-sync/src/lib.rs
      crates/altcanton-sync/src/main.rs crates/altcanton-sync/tests/pump.rs`

  **`altcanton-sync/src/config.rs` and `altcanton-sync/tests/config.rs` are not staged here.**
  Task 2 edited both and committed them; this task edits neither. An earlier draft staged both
  and omitted the two `altcanton-chain` files this task does edit.

  ```
  Run the synchronizer's relay and mediator on the chain

  Under --ordering solana, --listen binds the relay service, the process
  calls initialize at start-up, and the mediator reads the chain instead
  of subscribing to a sequencer. No sequencer runs on that path.

  A --relay-key that disagrees with --relay-keypair stops the start-up:
  it would point every reader at a counter this process never writes.
  ```

---

### Task 7: the validator tasks and the demo

**Files:**
- Modify: `xtask/src/main.rs`
- Modify: `xtask/Cargo.toml` — one dependency, `altcanton-chain`, for `ORDERING_PROGRAM_ID`
- Modify: `crates/altcanton-participant/examples/demo_layer3.rs`
- Modify: `CHANGELOG.md` — the branch's one entry, under `## [Unreleased]`, `### Added`
- Modify: `CLAUDE.md` (the Commands section)

**Interfaces:**
- Consumes: Tasks 2 to 6.
- Produces: `cargo xtask validator`, `cargo xtask validator-stop`,
  `cargo xtask demo-layer3-up solana`.

- [ ] **Write the failing test** — the demo is an example, and the repository tests no example.
      **Run it, and read what it prints.** The demo's own `wait_for` assertions are its test: it
      fails when a participant's witnessed count does not reach its target.

- [ ] **Add the two validator tasks** — in `xtask/src/main.rs`, beside the Neo4j pair:

  ```rust
  // The demo's chain. It mirrors `neo4j-layer3`: one task starts it, one stops it, and
  // `demo-layer3-up solana` calls the first. The ledger goes under the system temporary
  // directory, so `validator-stop` can delete it by name.
  const VALIDATOR_LEDGER: &str = "altcanton-demo-ledger";
  const VALIDATOR_RPC_PORT: &str = "8899";
  ```

  Add the rows to `TASKS`:

  ```rust
      ("validator", "Start a local solana-test-validator for the Solana ordering demo (RPC: http://127.0.0.1:8899)"),
      ("validator-stop", "Stop the validator started by `validator` and delete its ledger"),
  ```

  Add the arms to `run`:

  ```rust
          Some("validator") => validator(&sh)?,
          Some("validator-stop") => validator_stop(&sh),
  ```

  And take the demo's ordering as a positional argument:

  ```rust
          Some("demo-layer3-up") => {
              // `cargo xtask demo-layer3-up` runs the gRPC demo, and `... solana` runs it on the
              // chain. The argument defaults to `grpc`, so the command that worked before this
              // branch still works.
              let ordering = std::env::args().nth(2).unwrap_or_else(|| "grpc".to_string());
              if ordering != "grpc" && ordering != "solana" {
                  return Err(format!("demo-layer3-up takes grpc or solana, not {ordering}").into());
              }
              neo4j_layer3(&sh)?;
              println!("Waiting for both Neo4j databases to accept connections...");
              wait_for_neo4j(&sh, &[NEO4J_ALICE, NEO4J_BOB])?;
              if ordering == "solana" {
                  validator(&sh)?;
              }
              build_contracts(&sh)?;
              cmd!(sh, "cargo run -p altcanton-participant --example demo_layer3 -- --ordering {ordering}")
                  .run()?;
          }
  ```

  And the two functions, beside `neo4j_layer3`:

  ```rust
  // **`--reset` and a named ledger.** The demo starts from sequence 0 every run, and the relay
  // key it generates is fresh anyway, so a stale ledger would only cost disk. The program is
  // preloaded at its constant address, exactly as the validator group does it, so nothing deploys
  // and no deploy keypair exists.
  //
  // It runs in the background and this task does not wait for it. **The demo waits instead.**
  //
  // **A lens argued the wait belongs here, and this plan puts it in the demo.** Both readings are
  // defensible, so the reason is recorded rather than the choice alone. Three facts decide it.
  // `xtask` depends on `xshell` and nothing else: it has no tokio and no HTTP client, and
  // `RpcClient` is async, so a poll here costs this task a runtime. The demo already has both.
  // And the demo is the only consumer that must not race: a person running `cargo xtask
  // validator` by hand then `cargo xtask demo-layer3` gets the wait either way, because it lives
  // in the thing that talks to the chain. **The cost is that this task returns before the chain
  // is up**, so the two `println!`s below say so.
  //
  // The false sentence an earlier draft carried is gone: `ChainConfig::rpc` is a constructor and
  // retries nothing. Only `Reader::counter_now` retries, and no reader has started when the demo
  // first calls the chain.
  // **`std::process::Command`, not xshell.** `xshell` 0.2.7's `Cmd` offers `run`, `output`,
  // `ignore_status` and `quiet`, and every one of them waits for the child. This task must not
  // wait, so it spawns the process itself.
  //
  // **It is not the shape `testing.rs::start` uses**, which an earlier draft claimed. That
  // function spawns `sh -c` with a watchdog script, because a test binary cannot kill a process
  // it never drops. This task has `validator-stop` instead, so it spawns the validator directly
  // and needs no watchdog.
  #[allow(clippy::zombie_processes)]
  fn validator(_sh: &Shell) -> Result<()> {
      let ledger = std::env::temp_dir().join(VALIDATOR_LEDGER);
      let so = "crates/altcanton-chain/tests/fixtures/altcanton_ordering.so";
      std::process::Command::new("solana-test-validator")
          .args(["--reset", "--quiet", "--ledger"])
          .arg(&ledger)
          .args(["--bind-address", "127.0.0.1", "--rpc-port", VALIDATOR_RPC_PORT,
                 "--ticks-per-slot", "8", "--bpf-program",
                 altcanton_chain::ORDERING_PROGRAM_ID, so])
          .stdin(std::process::Stdio::null())
          .stdout(std::process::Stdio::null())
          .stderr(std::process::Stdio::null())
          .spawn()?;
      println!("solana-test-validator starting on http://127.0.0.1:{VALIDATOR_RPC_PORT}");
      println!("Its ledger is {}; `cargo xtask validator-stop` removes both.", ledger.display());
      Ok(())
  }

  // A failed stop is ignored: no validator to kill is not an error here. The pattern matches the
  // ledger path, which is what makes it this demo's validator rather than any other.
  fn validator_stop(sh: &Shell) {
      let _ = cmd!(sh, "pkill -f {VALIDATOR_LEDGER}").run();
      let _ = std::fs::remove_dir_all(std::env::temp_dir().join(VALIDATOR_LEDGER));
  }
  ```

  **`xtask` gains `altcanton-chain` as a dependency**, for `ORDERING_PROGRAM_ID`. In
  `xtask/Cargo.toml`:

  ```toml
  # For `ORDERING_PROGRAM_ID`, which `validator` preloads the program at. The design's rule is
  # that the address has exactly three copies. **No test enforces it outside two files**:
  # `the_three_copies_of_the_program_address_agree` (`program.rs:245-252`) reads only the
  # program's `lib.rs` and `Anchor.toml`, so a fourth copy here would stay green. The rule is the
  # reason, not the test.
  altcanton-chain = { path = "../crates/altcanton-chain" }
  ```

  **This makes `cargo xtask` slower to build**, because `altcanton-chain` pulls the Solana client.
  `CLAUDE.md` records that `cargo xtask` builds itself before it runs, and takes 0.3 s on an
  unchanged tree. **Measure the new figure and record it**, and if it is bad, fall back to
  repeating the constant with a comment naming it as a fourth copy and add it to
  `the_three_copies_of_the_program_address_agree`.

- [ ] **Give the demo an `--ordering` argument** — in
      `crates/altcanton-participant/examples/demo_layer3.rs`, replace `start_sequencer` with a
      branch. Under `solana` the demo:

  1. reads `--rpc-url`, defaulting to `http://127.0.0.1:8899`, **and waits for the chain to
     finalize a slot before it does anything else**. **`wait_for_chain` takes `&ChainConfig`, not
     `&RpcClient`** — measured by Task 7: the `RpcClient` form would make `solana-client` a new
     dev-dependency of `altcanton-participant`, and `ChainConfig::rpc()` already builds one. `cargo xtask validator` returns as soon as it
     has spawned the process, so without this wait the demo's `initialize_if_absent` races the
     validator's start. Copy the loop from `crates/altcanton-chain/src/testing.rs::start`, which
     polls `get_slot_with_commitment(finalized)` until it exceeds 0, bounded at 60 s:

     ```rust
     /// Wait until the chain has finalized a slot. A preflight at finalized needs a finalized
     /// bank that holds the ordering program, so "healthy" is not enough.
     async fn wait_for_chain(rpc: &RpcClient) -> Result<(), BoxError> {
         let started = std::time::Instant::now();
         loop {
             if let Ok(slot) = rpc.get_slot_with_commitment(CommitmentConfig::finalized()).await
                 && slot > 0 { return Ok(()); }
             if started.elapsed() > std::time::Duration::from_secs(60) {
                 return Err("the validator did not finalize a slot within 60 s; is `cargo xtask validator` running?".into());
             }
             tokio::time::sleep(std::time::Duration::from_millis(100)).await;
         }
     }
     ```
  2. generates four keypairs — the relay, `alice-node`, `bob-node` and the mediator — with
     `Keypair::new()`, and funds each with `altcanton_chain::testing::fund_at`. **No key is
     committed**, per the design;
  3. calls `altcanton_chain::solana::initialize_if_absent`;
  4. binds a `RelayService` on an ephemeral port, as `start_sequencer` binds the sequencer;
  5. builds a `MemberKeys` over the three node ids, and a `ChainConfig` per node;
  6. starts the mediator on `ChainConfig::orderer` and a `Start::Live` reader, with the same pump
     Task 6's `on_chain` uses;
  7. gives each participant `ChainConfig::orderer` and a `Start::Live` reader in place of
     `run::subscribe`'s stream and the gRPC client.

  **One function in the demo must become generic, and the plan names it rather than leaving it to
  be discovered.** `start_submission` declares its orderer concretely at `f1c145c`:

  ```rust
  async fn start_submission(
      id: String,
      /* … */
      sequencer: altcanton_proto::SequencerClient<Channel>,
      outcomes: tokio::sync::broadcast::Receiver<(altcanton_validation::Hash, u64, ApplyOutcome)>,
  ) -> Result<String, BoxError>
  ```

  It passes that argument straight into `SubmissionService::new`, which is already generic. So the
  change is the signature alone:

  ```rust
  async fn start_submission<O: Orderer + Clone + Send + Sync + 'static>(
      /* … */
      orderer: O,
      /* … */
  ) -> Result<String, BoxError>
  ```

  **`run::apply_stream` needs no change**: it is generic already. **`scenario` needs none either**:
  it takes a `SubmissionClient`, which is the demo's own client of the service and not an orderer.

  **`alice_client` and `bob_client` each serve three roles today** — `run::subscribe`'s argument,
  `run::apply_stream`'s orderer, and `start_submission`'s. On the chain path the first is replaced
  by a reader and the other two take a `SolanaOrderer`. **Write `main`'s tail once, generic over
  the stream and the orderer**, as Task 5's `serve` does for the binary, rather than duplicating
  the two-participant block per ordering.

  **The demo reaches `testing::fund_at` because cargo links dev-dependencies into examples**,
  always — not only under `cargo test`, which an earlier draft gave as the reason. And
  Task 3 turned the `testing` feature on in `altcanton-participant`'s dev-dependencies. That is
  the one place outside a test that uses it, and the reason belongs in a comment beside the call.

  **`--ordering` defaults to `grpc` when absent**, because `demo_layer3.rs` reads no arguments at
  all today and the `demo-layer3` task at `xtask/src/main.rs:107-109` still passes none. That arm
  keeps its command unchanged, so `cargo xtask demo-layer3` runs the gRPC demo exactly as it does
  now. **Only `demo-layer3-up` takes the positional argument.**

- [ ] **Run it, watch it pass** — from `$R`:

  ```sh
  cargo xtask demo-layer3-up solana
  ```

  Every transaction must draw a verdict, which is the design's first passing-state criterion.
  Then stop everything:

  ```sh
  pkill -f demo_layer3
  cargo xtask validator-stop
  cargo xtask neo4j-layer3-stop
  ```

- [ ] **Prove the gRPC demo still runs** — `cargo xtask demo-layer3-up`, with no argument. **This
      is the control.** Without it, a green solana run proves only that one path works.

- [ ] **Quit Neo4j Desktop first, or the demo cannot reach its own containers.** Measured
      2026-09-20: a Desktop instance binds `127.0.0.1:7687` and `7688`, exactly where
      `neo4j-layer3` publishes alice and bob. The demo dials Desktop and dies with
      `Backend("The client is unauthorized due to authentication failure.")` — an error naming
      authentication, not the port. **It hits both orderings equally**, so a demo failing this way
      on `solana` and on `grpc` is this, not the branch. Check with
      `lsof -nP -iTCP:7687 -sTCP:LISTEN`: a `com.docker` line is the container, a `java` line is
      Desktop.

- [ ] **Remove the batch directory by hand.** The demo writes
      `$TMPDIR/altcanton-demo-batches-<pid>` and never removes it, because it parks forever and
      has no exit path. `validator-stop` does not know about it. Issue #128 carries the relay's
      unpruned directory, and this is the demo's version of it.

- [ ] **Check the fixtures did not move** — `git status --short crates/altcanton-execution/tests/fixtures/`
      must print nothing. The demo rebuilds them, and `CLAUDE.md` records why six modified `.wasm`
      files mean the path or the pin differs.

- [ ] **Write the CHANGELOG entry.** `CLAUDE.md` requires one before anything merges to `main`,
      and this branch changes behaviour in both binaries. **One entry, in Task 7**, because this is
      the task at which the feature becomes usable end to end; Tasks 2 to 6 are its parts and
      Task 8 adds tests, which are not behaviour. Under `## [Unreleased]`, `### Added`, in the
      style of the entries already there — one paragraph, naming the crates it touches:

  ```markdown
  - The Solana ordering path, end to end (`altcanton-chain`, `altcanton-participant`,
    `altcanton-sync`, `xtask`). `--ordering solana` makes a participant read the chain and order
    on it, and makes the synchronizer run the relay and its mediator with no in-memory sequencer.
    Both binaries take the same nine flags through one parser, `altcanton_chain::config`:
    `--ordering`, `--rpc-url`, `--relay`, `--relay-key`, `--keypair`, `--member-keys`,
    `--fetch-timeout-ms`, `--finality-timeout-ms` and `--poll-interval-ms`. The synchronizer adds
    `--relay-keypair` and `--batch-dir`, creates the ordering counter at start-up, and refuses a
    `--relay-key` that disagrees with its own keypair. A participant with a persisted store
    resumes at the chain signature beside its watermark; one with a fresh store, and the mediator,
    start at the counter's current value, and a participant that finds no counter warns once and
    names the address it derived. `--ordering grpc` stays the default, so every existing command
    line behaves as it did. `cargo xtask validator` and `validator-stop` run the demo's chain, and
    `cargo xtask demo-layer3-up solana` runs the Layer 3 demo on it.
  ```

  **Read the surrounding entries before writing this one.** They are one long paragraph each,
  they name the crates in brackets, and they say what changed rather than which task changed it.

- [ ] **Update `CLAUDE.md`'s Commands section** — the Layer 3 demo line becomes:

  ```markdown
  - Layer 3 demo: `cargo xtask demo-layer3-up` for the gRPC ordering, or
    `cargo xtask demo-layer3-up solana` for the Solana one. Stop it with
    `pkill -f demo_layer3 && cargo xtask neo4j-layer3-stop`, and add
    `&& cargo xtask validator-stop` after a solana run.
  ```

- [ ] **Sabotage row** — run it:

  | Row | Edit | Red | Green |
  |---|---|---|---|
  | E1 | `demo-layer3-up`'s argument check accepts any string and passes it through | **green, measured by Task 7, and running it by hand found more than the row asked.** Nothing reddened, because no test runs xtask. `cargo xtask demo-layer3-up raft` then **started both Neo4j containers, waited for them, rebuilt the six WASM fixtures, and only then** let the demo's own `args()` refuse it — leaving the containers up. **The demo is a second guard on one condition, and it fires minutes too late.** Keep the xtask guard; know that nothing tests it. |  |

- [ ] **Commit** — `git add Cargo.lock CHANGELOG.md CLAUDE.md xtask/Cargo.toml
      xtask/src/main.rs crates/altcanton-participant/examples/demo_layer3.rs`

  **`Cargo.lock` gains one entry**, `altcanton-chain` under `xtask`, whose only current
  dependency is `xshell`.

  ```
  Run the Layer 3 demo on a local Solana validator

  cargo xtask validator starts the demo's chain and validator-stop stops
  it, as the neo4j tasks do for the databases. demo-layer3-up takes the
  ordering as a positional argument, defaulting to grpc, and starts the
  validator for solana.

  The demo generates every keypair at start-up and funds it from the
  local faucet. No key is committed.
  ```

---

### Task 8: the end-to-end resume past `PAGE`

**Files:**
- Create: `crates/altcanton-participant/tests/chain_resume.rs`
- Modify: `CLAUDE.md` (the test-group recipe)

**Interfaces:**
- Consumes: every earlier task.
- Produces: nothing.

**A second spike built this task's hard half on 2026-09-20, and it runs.** The `plan` skill
asks for exactly this when a second review round still finds unbuildable code, and round two did.

**What the spike proved, with numbers.** Both tests pass together in **80.4 s**, against one
`solana-test-validator` and two Neo4j containers. `an_ordered_sequence_reaches_the_store` is the
join branch 3.2 left to 3.3. `a_participant_resumes_past_one_history_page` orders 1001 sequences
in **22.7 s** and applies them in **4.1 s** after bob restarts from his stored cursor. Sabotage
row F2 reddened and the smoke test stayed green. `docker ps -q` printed nothing afterwards and no
validator survived.

**What the spike did NOT build: step 1's mediator and its verdicts.** It ran two participants over
broadcast envelopes with no mediator, no components and no real transactions. That half is the
lower risk — `apply_loop.rs` and the Layer 3 demo both do it already — but it is unproven here,
and the executor should expect to find work there that this plan does not describe.

**It does NOT run the design's whole end-to-end sentence, and this plan overclaimed that it
does.** Spec:741-746 asks for two participants and the mediator settling real transactions to a
verdict each, *and then* a stop and a resume past `PAGE`. **This task covers the second half
only.** Its step 1 orders one broadcast envelope and waits for both participants to apply it:
`parties` is `vec![]`, `components` is `vec![]`, there is no mediator and no transaction. **Task
7's demo covers the first half** — five transactions, five verdicts, both stores matching the
gRPC control.

**So the design's sentence is met by two artefacts rather than one run**, and nothing proves a
resume inside a network that is settling transactions. Accepted gap 11 records it. An earlier
draft of this paragraph claimed otherwise, and Task 8's implementer caught the contradiction
against the task's own code blocks.

- [ ] **Write the smoke test first** — `crates/altcanton-participant/tests/chain_resume.rs`:

  ```rust
  //! The chain reader, `apply_stream` and a Neo4j store, joined.
  //!
  //! **The seventh test group.** It needs a `solana-test-validator` and Docker at once, which no
  //! other group allows, so it runs alone:
  //!
  //! ```sh
  //! cargo test -p altcanton-participant --test chain_resume -- --ignored --test-threads=1
  //! ```

  use altcanton_chain::config::ChainConfig;
  use altcanton_chain::testing::{fund, rpc, validator};
  // ... the rest of the imports the body needs.

  /// **The design's network, not a lone participant** (spec:741-746): a relay, an initialized
  /// counter, a mediator, and two participants, each with its own funded key and its own Neo4j
  /// store. `solana_orderer.rs::net` is the shape to copy for the chain half; the store half
  /// copies `altcanton-view/tests/e2e_multi_participant.rs`.
  async fn net() -> Net { /* … */ }
  ```

  **`Net` cannot hold one `ChainConfig`, and this is the constraint that shapes it.**
  `ChainConfig` holds exactly one `keypair`, and `reader::read` refuses a config whose `members`
  entry for `id` is not that keypair's key (`reader.rs:154-159`). Alice, bob and the mediator each
  order under their own key, so one config cannot serve all three. **`ChainConfig` is not `Clone`
  either**, because `Keypair` is not. So `Net` holds the parts and builds a config per call.

  **This block was built and run**, on 2026-09-20, in the spike this plan's header describes:

  ```rust
  struct Net {
      relay: Arc<Keypair>,
      relay_url: String,
      rpc_url: String,
      /// One funded keypair per id.
      keys: BTreeMap<String, Keypair>,
      /// The map naming every id, which every root commits to.
      members: MemberKeys,
      /// The reader handle, for assertions. Borrowed, never moved.
      stores: BTreeMap<String, ParticipantStore>,
      /// Each node's bolt URI, so a fresh handle can be connected per apply loop.
      uris: BTreeMap<String, String>,
      outcomes: BTreeMap<String, broadcast::Sender<(Hash, u64, ApplyOutcome)>>,
      /// Held so the containers outlive the test.
      _containers: Vec<ContainerAsync<Neo4jImage>>,
      dir: PathBuf,
  }

  impl Drop for Net {
      fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
  }

  impl Net {
      /// That node's own chain configuration, built fresh because `ChainConfig` is not `Clone`.
      fn chain(&self, id: &str) -> ChainConfig {
          ChainConfig {
              rpc_url: self.rpc_url.clone(),
              relay: self.relay_url.clone(),
              relay_key: self.relay.pubkey(),
              keypair: self.keys[id].insecure_clone(),
              members: self.members.clone(),
              fetch_timeout: Duration::from_secs(30),
              finality_timeout: Duration::from_secs(60),
              poll_interval: Duration::from_millis(50),
          }
      }

      fn store(&self, id: &str) -> &ParticipantStore { &self.stores[id] }

      /// A handle of this loop's own. **Connected fresh per call**, because a node's apply loop
      /// may start more than once: the resume test stops bob and starts him again.
      async fn connect(&self, id: &str) -> ParticipantStore {
          ParticipantStore::connect(id, &self.uris[id], "neo4j", "password").await.unwrap()
      }

      fn outcomes(&self, id: &str) -> broadcast::Sender<(Hash, u64, ApplyOutcome)> {
          self.outcomes[id].clone()
      }

      /// The counter's `next`. **`rpc()` is already at finalized**, so plain `get_account` needs
      /// no `CommitmentConfig` and this crate needs no fourth `solana-*` dev-dependency.
      async fn counter_next(&self) -> u64 {
          let address = solana::counter_address(&self.relay.pubkey());
          let account = rpc(validator().await).get_account(&address).await.unwrap();
          u64::from_le_bytes(account.data[40..48].try_into().unwrap())
      }

      /// Spawn one apply loop. **It returns the loop's own error**, because a reader that stops
      /// is otherwise invisible: the watermark simply never moves, and every failure reads as a
      /// timeout on whatever the test was waiting for. Measured: with the error swallowed,
      /// sabotage row F2 took 674 s to fail and said only "watermark stuck at 0". With it
      /// surfaced, it fails in 88 s and names `ReadError::Gap`.
      async fn run_apply_loop(&self, id: &str, start: Start) -> tokio::task::JoinHandle<String> {
          let stream = reader::read(self.chain(id).reader(id), start).await.unwrap();
          let store = self.connect(id).await;
          let orderer = self.chain(id).orderer(id).unwrap();
          let outcomes = self.outcomes(id);
          let id = id.to_string();
          tokio::spawn(async move {
              match run::apply_stream(stream, store, id, vec![], "mediator".to_string(), vec![],
                  orderer, outcomes, Duration::from_secs(30)).await
              {
                  Ok(()) => "the apply loop ended cleanly".to_string(),
                  Err(e) => e.to_string(),
              }
          })
      }
  }
  ```

  **An earlier draft of this plan had `take_store` hand out a pre-made handle once per node, from
  a `Mutex<Option<..>>`.** Building it proved that wrong: **the resume test starts bob's apply
  loop twice**, so once-only cannot work. Connecting per call also removes the `Mutex`, the
  `Option`, and the E0509 concern about moving a field out of a type with `Drop`.

  **Every store access goes through `store(id)` or `connect(id)`.** An earlier draft wrote
  `net.store` as a bare field in one test and `net.store("bob")` in the other.

  ```rust

  /// The join branch 3.2 left to 3.3: an order on the chain reaches a Neo4j store.
  ///
  /// **Measured 2026-09-20: passes in 23.4 s alone**, 80.4 s with the resume test beside it.
  #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
  #[ignore = "needs solana-test-validator and Docker; the seventh group runs it"]
  async fn an_ordered_sequence_reaches_the_store() {
      let net = net(&["alice"]).await;
      let mut apply = net.run_apply_loop("alice", Start::Live).await;
      let seq = net.submit_one("alice").await;
      wait_for_watermark(net.store("alice"), seq as i64, &mut apply).await;
      assert_eq!(net.counter_next().await, seq + 1);
      apply.abort();
  }
  ```

- [ ] **Run it, watch it fail** — from `$R`:

  ```sh
  docker ps -q
  cargo test -p altcanton-participant --test chain_resume -- --ignored --test-threads=1
  docker ps -q
  ```

  It fails to compile until `Net`, `net`, and `wait_for_watermark` exist. **Write them, then watch
  the test fail for its own reason** by pointing the reader at a `--relay-key` no counter uses:
  the watermark then never moves and the test times out.

- [ ] **Write the resume test** — in the same file:

  ```rust
  /// **A participant that restarts more than one history page behind applies every order it
  /// missed.** `PAGE` is 1000 (`reader.rs:51`), so this orders 1001 while the participant is
  /// stopped. Branch 3.2's accept 7 recorded that no test pages past one page; this is that test.
  ///
  /// **The orders go out in waves of 200.** Measured 2026-09-20: 1001 orders take 19.62 s that
  /// way, and a wave costs about one finality round trip whatever its size. One at a time would
  /// take 45 minutes.
  #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
  #[ignore = "needs solana-test-validator and Docker; the seventh group runs it"]
  async fn a_participant_resumes_past_one_history_page() {
      let net = net(&["alice", "bob"]).await;
      let mut alice = net.run_apply_loop("alice", Start::Live).await;
      let mut bob = net.run_apply_loop("bob", Start::Live).await;

      // 1. One order, applied by both.
      let seq = net.submit_one("alice").await;
      wait_for_watermark(net.store("alice"), seq as i64, &mut alice).await;
      wait_for_watermark(net.store("bob"), seq as i64, &mut bob).await;

      // 2. Stop bob and read where he stopped. `abort()` is asynchronous, so await the task.
      //    The counter assertion pins what step 5's arithmetic rests on: without it, a bob who
      //    lags by one fails later in a way that reads exactly like a paging bug.
      bob.abort();
      let _ = bob.await;
      let stopped_at = net.store("bob").applied_seq().await.unwrap();
      let resumed_from = net.store("bob").last_signature().await.unwrap()
          .expect("an applied order writes its signature beside the watermark");
      assert_eq!(net.counter_next().await, stopped_at as u64 + 1,
          "bob must be level with the counter before the backlog starts");

      // 3. Order 1001 more while bob applies nothing. **Waves of 200**: measured 22.7 s here,
      //    against 45 minutes one at a time.
      let started = Instant::now();
      for _ in 0..5 {
          let mut set = tokio::task::JoinSet::new();
          for _ in 0..200 {
              let orderer = net.chain("alice").orderer("alice").unwrap();
              set.spawn(async move {
                  orderer.submit("alice".into(), vec![Envelope::broadcast(b"x".to_vec())]).await
              });
          }
          while let Some(r) = set.join_next().await { r.unwrap().unwrap(); }
      }
      net.submit_one("alice").await;
      eprintln!("MEASURED 1001 orders in {:?}", started.elapsed());

      // 4. Restart bob from the stored cursor, exactly as `main.rs::on_chain` does.
      let start = Start::After {
          next: stopped_at as u64 + 1,
          signature: resumed_from.parse().unwrap(),
      };
      let mut bob = net.run_apply_loop("bob", start).await;

      // 5. Every missed order applies. Measured 4.1 s.
      let last = stopped_at as u64 + 1001;
      let applying = Instant::now();
      wait_for_watermark(net.store("bob"), last as i64, &mut bob).await;
      eprintln!("MEASURED bob applied 1001 orders in {:?}", applying.elapsed());

      // 6. The design's passing-state criterion 2: bob's watermark is the counter's last
      //    assigned sequence.
      assert_eq!(net.counter_next().await, last + 1);

      alice.abort();
      bob.abort();
  }
  ```

  **`stopped_at` is read, not assumed.** An earlier draft resumed at `next: 1`, which is right only
  when the network settled exactly one sequence before bob stopped. The verdicts in step 1 make
  that false.

  **`Start::After`'s two fields must agree, and the failure is a gap rather than a duplicate.**
  `signature` is the transaction that ordered `next - 1`, and the reader pages strictly after it
  (`reader.rs`, `pass`'s `until: cursor`). So a `next` one too low makes the reader expect a
  sequence the history no longer lists, and `deliver` holds its cursor until `--fetch-timeout-ms`
  passes and answers `ReadError::Gap`. **It does not re-deliver an applied sequence**, which is
  what an earlier draft of this paragraph claimed: `check_watermark` answers `AlreadyPassed` and
  skips such a delivery silently (`pipeline.rs:333-338`), so a duplicate would hide rather than
  fail. Row F3 reddens through the gap, and the executor must read the error to confirm it.

  **Bound the whole test at 180 s, and make a stopped loop fail at once.** Measured 2026-09-20,
  running both tests in this file together: **80.4 s**, of which 22.7 s orders the backlog and
  4.1 s applies it. 180 s is about twice the whole pair, and the spike's first draft used 600 s
  for no reason but caution.

  **The bound is the wrong tool for a stopped reader, and `wait_for_watermark` needs the loop's
  handle to say so.** Measured: with the loop's error swallowed, sabotage row F2 ran the full
  bound and reported "watermark stuck at 0, wanted 1001" after 674 s. With the handle, it fails in
  88 s and names the cause.

  ```rust
  /// Wait for a watermark, and **stop at once if the apply loop stops first**, reporting its own
  /// error. Without this, every reader fault reads as "watermark stuck" after the whole bound.
  async fn wait_for_watermark(
      store: &ParticipantStore,
      target: i64,
      loop_handle: &mut tokio::task::JoinHandle<String>,
  ) {
      let started = Instant::now();
      loop {
          if loop_handle.is_finished() {
              let why = loop_handle.await.unwrap();
              let applied = store.applied_seq().await.unwrap();
              panic!("the apply loop stopped at watermark {applied}, wanted {target}: {why}");
          }
          let applied = store.applied_seq().await.unwrap();
          if applied >= target { return; }
          assert!(started.elapsed() < Duration::from_secs(180),
              "watermark stuck at {applied}, wanted {target}");
          tokio::time::sleep(Duration::from_millis(100)).await;
      }
  }
  ```

  **Two Neo4j containers run in this test**, one per participant, as
  `altcanton-view/tests/e2e_multi_participant.rs` already does. Run `docker ps -q` before and
  after, and expect nothing both times. `CLAUDE.md` records that an orphaned container survives a
  killed run for days.

- [ ] **Run it, watch it pass** — the command above. **Record what it printed**, because the
      `MEASURED` line is the number the next reader needs.

- [ ] **Cover the paths, not just the outcome.** The resume test reaches `Start::After`, the
      reader's paging loop past `PAGE`, `apply_stream`'s cursor branch, and `record_skipped`'s
      cursor write. **`Start::Live` has the smoke test.** The gap this task leaves is the
      `ReadError::LedgerGone` path on a resume, which `chain_reader.rs` already covers without a
      store.

- [ ] **Sabotage rows** — run each:

  | Row | Edit | Red | Green |
  |---|---|---|---|
  | F1 | **deleted.** An earlier draft set `PAGE` to 2000 and predicted green. `PAGE` is the RPC's own `limit` (`reader.rs:285`), and `getSignaturesForAddress` rejects a limit above 1000, so every pass would answer `Fault::Retry` and the reader would stop with `Unreadable`. The row would redden for a reason that has nothing to do with paging. **F2 is the row that proves paging matters**, and it reddens exactly when the backlog exceeds one page. |  |  |
  | F2 | `pass`'s `if page.len() < PAGE { break; }` becomes an unconditional `break` | the resume test, **measured red on 2026-09-20** in 88 s: `the apply loop stopped at watermark 0, wanted 1001: the chain history holds sequence 2 and not 1, the next this node expects`. That is `ReadError::Gap`, and sequence 2 is the oldest the newest page reaches in a 1001-order backlog. **This is the row that proves the backlog crosses a page**, which is why F1 was deleted rather than repaired. | the smoke test, measured green in the same run |
  | F3 | the resume test's own `next: stopped_at as u64 + 1` becomes `stopped_at as u64` | the resume test, with `ReadError::Gap` after the fetch timeout — **not** a duplicate, which `check_watermark` would skip in silence (`pipeline.rs:333-338`). **Read the error**, because a test that only asserts failure passes for any reason. **The row edits the test, not `main.rs`**: no test runs a binary, so a row on `on_chain` could not redden. It still settles the arithmetic, because the test and `on_chain` compute the resume point the same way. | the smoke test |
  | F4 | `deliver`'s `*next += 1` is deleted | the resume test, which then stops at the first sequence. **It settles that the watermark assertion reads progress rather than a constant.** | the smoke test |

- [ ] **Add the seventh group to `CLAUDE.md`** — after the sixth in the suite recipe:

  ```sh
  cargo test -p altcanton-participant --test chain_resume -- --ignored --test-threads=1
  ```

  with a sentence above it:

  ```markdown
  **The seventh group needs a validator and Docker at once**, which is why no other group holds
  it. It orders 1001 sequences, which took 19.62 s when measured on 2026-09-20, and applies them
  through two Neo4j containers, one per participant.
  ```

- [ ] **Commit** — `git add CLAUDE.md crates/altcanton-participant/tests/chain_resume.rs`

  ```
  Apply every order a restarted participant missed, past one page

  A seventh test group joins the chain reader, apply_stream and a Neo4j
  store, which branch 3.2 left to 3.3. One test proves an ordered
  sequence reaches the store. The other stops a participant, orders 1001
  sequences, and restarts it from the signature beside its watermark.

  PAGE is 1000, so the resume pages twice. Branch 3.2's accept 7 recorded
  that no test reached that; this closes it.
  ```

---

## Sabotage rows

**Sixteen live rows**, listed with their tasks above: A1–A4, B1–B5, C1, D1–D2, E1, F2–F4. **One
row was written and then deleted**, F1, and one was rewritten, C1. Each entry says why: a row whose
outcome the code's shape fixes in advance measures nothing, and a row that reddens for the wrong
reason is worse than none.

**Three are predicted green**, and each claims that something is untested. **A fourth, D2, was
green until the pilot chose on 2026-09-20 to extract `pump` so a test could reach it.**

| Row | What its green says |
|---|---|
| B1 | the read guard and the error tolerance are two guards on one condition (issue #159's shape) |
| C1 | `--fetch-timeout-ms` reaching the apply queue's bound is unproven; no test runs the binary |
| E1 | `cargo xtask demo-layer3-up`'s argument guard is unreachable from any test, and the demo's own guard fires minutes too late |

**Two of the three name the same hole**: nothing in this repository runs a binary. C1 and E1 are
that hole seen from two places, and accepted gap 4 carries it. **D2 used to be the third**, and
extracting `pump` is what removed it — which is the answer this plan prefers wherever the
extraction is cheap. **Writing them anyway is
the point** — a green row is how the plan says where its own coverage ends.

**This number has been wrong twice, and the second time was the correction.** A first draft said
fourteen rows and five green; sixteen were written, and B2 was green while Task 4 also claimed a
test for it. The correction said sixteen and five — still five, because A2 had by then gained
`the_timing_flags_default_to_the_values_the_design_names` and turned red, and nobody recounted.
**A summary that nobody recounts drifts from the table above it**, and `CLAUDE.md`'s "counting is
not searching" covers exactly this. Recount both numbers against the row tables before trusting
this paragraph.

The executor runs every live row and records what each one reddened in the PR body.

**Four rows have now reddened for a mechanism other than the one written beside them** — B3, C1's
predecessor, F2 and D2. Each was right that the row goes red and wrong about how. **A row's Red
column is a prediction about a failure path, not just a colour**, and predicting the path from
reading is what keeps failing. Where a row's mechanism matters, run it and write down what
actually happened.

---

## Accepted gaps

1. **A ninth flag joins the design's eight** (decision 7). Task 1 amends the design. The pilot
   took this on 2026-09-20, against a reserved id in `--member-keys` and a relay that reports its
   key over gRPC.
2. **One new source file, `crates/altcanton-chain/src/config.rs`** (decision 8). The pilot
   approved it on 2026-09-20, against a copy in each parser and a home in `relay.rs`.
3. **The synchronizer's `--relay` can disagree with its own `--listen`**, and no parse-time check
   can compare a URI to a bare `host:port`. The pilot accepted this on 2026-09-20. A
   misconfiguration shows as a mediator that never settles anything.
4. **No test runs either binary.** Tasks 5 and 6 rest on the compiler, Task 7's demo and Task 8's
   test. The repository has tested no binary since 3a, so this is not new in kind.
5. **The wrong relay key still reads as a counter not yet created.** The WARN names the derived
   address and the node keeps waiting, which is the design's accepted gap of 2026-09-19. Refusing
   it needs the relay to report its key, which changes `relay.proto`.
6. **A store applied under `--ordering grpc` and then switched to `solana` is refused, and this
   gap is closed.** Its watermark holds no chain signature, so the reader has nothing to page
   from. An earlier draft accepted that such a node starts at `Live` and stops later with a gap,
   which is the right outcome reported as the wrong cause. **The pilot chose on 2026-09-20 to
   refuse it at start-up instead**, through `reader::start_from`, whose three arms
   `reader_offline.rs` tests without a chain.
7. **The mediator persists nothing across a restart**, so it reads at `Live` and settles only what
   the chain orders after it. §17 puts persisted pending state outside this piece.
8. **The design's open fact is now closed: the release trains were rechecked on 2026-09-20, and
   the stable release has not moved.** Spec:923-926 asks for exactly that on the day a plan
   starts. `gh release list --repo anza-xyz/agave` marks **v4.2.2 `Latest` and v4.3.0
   `Pre-release`**. The 4.3.0 tag was cut on 2026-09-18, where the design recorded `4.3.0-rc.1`
   in flight on 2026-09-12, so the train advanced without being promoted.

   **A first reading of this recheck got it wrong**, and Task 1's implementer caught it: the
   command's output carries a status column beside the date, and reading the date alone turned
   "tagged" into "released". `CLAUDE.md`'s "counting is not searching" is the same fault in
   another costume — read what the output actually says, not the field you went looking for.

   **This branch stays on 4.2.2** regardless: it is the validator this machine runs and the
   version the `.so` fixtures were built against. Moving to 4.3.0 is a pin change and belongs in
   a commit of its own, per `CLAUDE.md`. Task 1 records the row.

   **This branch pins no new version and bumps none**: every `solana-*` dependency it adds copies
   the version `altcanton-chain` already names, and every one resolves to a package `Cargo.lock`
   already holds. **`Cargo.lock` does move**, in Tasks 2, 3, 4 and 7, and each of those commits
   stages it. What moves is a dependency edge, never a version. Check it with
   `git diff Cargo.lock | rg '^\+version'`, which must print nothing.
9. **The synchronizer's reader pump is now tested, and this gap is closed.** An earlier draft
   accepted that nothing could reach it, because it lived inside `altcanton-sync`'s `main.rs` and
   nothing here runs a binary. **The pilot chose on 2026-09-20 to extract it** into
   `altcanton_sync::pump`, where `crates/altcanton-sync/tests/pump.rs` drives it with
   `tokio_stream::iter` and a channel of depth 2. Row D2 went from permanently green to a real
   row. **The lesson generalises**: where a binary-only invariant can be lifted into a function
   for a few lines, lift it rather than accept it.
10. **The design's end-to-end sentence is met by two artefacts, not one run.** Spec:741-746 asks
    for two participants and the mediator settling real transactions, then a stop and a resume
    past `PAGE`. **Task 7's demo does the first half and Task 8's test does the second**, and
    neither does both. What goes unproven is a resume inside a network that is concurrently
    settling transactions — the queue interactions between a resuming reader's backlog and a
    mediator's live traffic. **Joining them means giving Task 8's `Net` components, party maps and
    a mediator**, which is most of the demo's 744 lines again. Author's accept, for the pilot to
    confirm, and a follow-up issue should carry it.
11. **The open issues this branch does not close**: #62 (a blocked stderr defeats #161's bound),
   #128 (the batch directory is never pruned), #151 (a member-list change strands stored batches,
   which the pilot left out on 2026-09-19), #165 (the settled-root record is bounded at 10,000 and
   a restart forgets it), #166 (a colluding relay can force a final `MalformedTree` reject), #167
   (the hand-off timing is untested).

---

## Design sentences this branch changes

Task 1 carries all of them: the flag list gains `--relay-key`, "Both binaries gain the same
flags" gains the word "nine", the synchronizer's extra-flags paragraph records the pilot's
`--relay` decision, and the facts table gains the throughput row. **"What does not change" stays
true**: `SequencedMessage` keeps its three fields, and the apply loop, the mediator's aggregation,
the view tree and the confirmation codec keep their logic.

---

## Self-review

**Design coverage.**

| Requirement | Where |
|---|---|
| `--ordering grpc\|solana`, default grpc | Task 2 |
| `--rpc-url`, `--relay`, `--keypair`, `--member-keys` | Task 2 |
| `--fetch-timeout-ms`, default 30000 | Task 2; Task 5 passes it to `apply_stream` |
| `--finality-timeout-ms`, default 30000 | Task 2, `DEFAULT_FINALITY_TIMEOUT` |
| `--poll-interval-ms`, default 400, shared by reader and submitter | Task 2, through `ChainConfig::orderer`'s `Timing` |
| The synchronizer's `--relay-keypair` and `--batch-dir` | Task 2; Task 6 creates the directory |
| `--synchronizer` optional under `--ordering solana` | Task 2 |
| All three submit paths take an `Orderer` | Already true at `f1c145c`; Task 5 passes a `SolanaOrderer` into each |
| The synchronizer calls `initialize` at start-up and reads a second call as "already created" | Task 4; Task 6 calls it |
| A wrong relay key warns and keeps waiting | Task 4 |
| In `--ordering solana` the synchronizer runs the relay and the mediator, and starts no sequencer | Task 6 |
| A participant with a persisted store resumes at its watermark; a fresh one and the mediator start live | Task 5; Task 8 proves it |
| `cargo xtask demo-layer3-up solana` | Task 7 |
| The demo generates and funds every keypair | Task 7 |
| End to end: two participants and the mediator, each transaction to a verdict | Task 8, step 1; Task 7's demo runs the same shape by hand |
| Then one participant stops, more than `PAGE` orders pass, and it resumes from its cursor | Task 8, steps 2 to 5 |
| Passing-state 2: applied sequences match the counter's own order | Task 8, step 6 |
| Passing-state 3: the gate exits 0 and no earlier test is lost | every task's gate step. **Task 3 reruns the sixth group** (the validator group), **Tasks 5 and 6 rerun the participant and workspace groups**, and **Task 7 reruns the demo**, on both orderings. Task 2 runs two `--test config` commands, which are not a group. |
| Passing-state 5: `cargo xtask lint` exits 0 at seven locations | the Global Constraints, and every task's gate step |
| The existing suite does not change | Tasks 2, 5, 6 and 7 each rerun a group |

**Placeholders.** Task 7's demo step and Task 8's test bodies are the two places this plan
describes rather than writes. **Both are named, and the reason is stated**: the demo is 744 lines
and its solana branch mirrors Task 6's `on_chain`, which is written out in full; Task 8's helpers
mirror `solana_orderer.rs::net`, which exists. **Every other step carries its code.**

**Names.** `Ordering`, `ChainOptions`, `ChainConfig`, `parse_arg`, `resolve`, `orderer`, `reader`,
`rpc`, `initialize_if_absent`, `check_relay_key`, `on_grpc`, `on_chain`, `serve`, `report`,
`connect_store`, `fund_at`, `validator`, `validator_stop` and `chain_resume` are each spelled one
way throughout.

**Execution shape.** Tasks 5 to 8 consume Tasks 2 to 4, so relay is right and swarm is wrong.
Tasks 2, 3 and 4 have empty Consumes and could run together; they are small, and the review
between them is worth more than the wall-clock.

**Undisposed silences.** **Ten accepted gaps above**, each with an owner, counted by
enumerating the numbered list. The two that were asks — the ninth flag and the new source file —
the pilot decided on 2026-09-20, so no task waits on an answer. **Gaps 6, 8 and 9 stay author's
accepts**, and each ends with that sentence.
