# Solana Ordering, Branch 3.2: the Chain Reader — Implementation Plan

**Goal:** a node reads every sequence the ordering program assigned, in counter order, with the
envelopes the relay delivers for it proven against the ordered root, and stops when the relay lies.
**Architecture:** `altcanton_chain::reader` pages the counter's signature history at finalized,
parses each transaction itself, and fetches the node's own leaf and the broadcast leaf from the
relay. It yields `Delivery` values, a `SequencedMessage` beside the signature that ordered it.
`apply_stream` accepts any stream of deliveries, and the participant's store writes that signature
beside its watermark, so a restart resumes where applying stopped.
**Spec:** `docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`. Branch two's plan,
`docs/superpowers/plans/2026-09-15-altcanton-solana-ordering-2-program-and-batch.md`, supersedes its
batch commitment, and branch 3.1's plan,
`docs/superpowers/plans/2026-09-17-altcanton-solana-ordering-3-1-relay-and-submitter.md`, supersedes
its `Store` and its two-call `Fetch`.
**Execution:** relay — four tasks in order. Task 2 consumes Task 1's signatures, Task 3 consumes
Task 2's `Delivery`, and Task 4 appends to Task 3's test file.

**Every code block below ran.** A spike on 2026-09-19 built the branch in a worktree of `main` at
`b523eaa`, on the local branch `spike/3-2-chain-reader`. Every count in this plan is that spike's
reading unless a line names another source.

- **The spike's head is `ae044e3`.** At that commit `cargo check --workspace --all-targets` exits 0
  with no `warning` line, and `cargo xtask lint` exits 0 at the seven known locations.
- **All six groups pass, run one at a time: 644 + 106 + 18 + 33 + 6 + 43 = 850.** The groups were
  628 + 102 + 18 + 28 + 6 + 12 = 794 before. The workspace group also reports 48 ignored: the 43
  validator tests and five doc examples. `docker ps -q` printed nothing before and after each Docker
  group, and no validator was left after the sixth.
- **Every sabotage row ran: 62 rows, over 171 runs.** The first revision's 46 rows ran first. Two
  repairs to the reader and two review rounds re-measured every row whose code or tests they
  touched, and one flaky run of P3 was measured again. **55 read red and 7 read green**, and each
  green row is a named accept below: C1, C2, C14, C16, C18, C21 and C27. Counted from the run log,
  one line per run, the last reading of each row kept. The validator rows last ran at `ae044e3`, and
  no row's log holds the reordered-slot test's "measured nothing" precondition failure.
- **Each task's own intermediate state was compiled** in the first revision, and a literal executor
  then replayed all four tasks from this plan's text to a tree byte-identical to the spike's. The
  review round changed Task 3's and Task 4's code blocks since; they are spliced from the spike.
- **Four fresh-context lenses read the first revision, and a fifth read the repair.** "What the
  review round changed" and "What the second review changed", at the end, record what they found
  and what this revision did about each.

---

## Scope of this branch

**The pilot split branch three into three sub-branches on 2026-09-17.** This is the second.

**In this branch:**

- The cursor beside the watermark: `record_skipped` and `apply_views` take the signature that
  ordered a sequence and write it in the same statement as the watermark, and
  `ParticipantStore::last_signature` reads it back (Task 1).
- `Delivery`, and `apply_stream` over any stream of deliveries. Every existing caller passes its
  `tonic::Streaming<SequencedMessage>` unchanged (Task 2).
- The chain reader, `altcanton_chain::reader`: its parse, its start positions, its poll interval,
  its fetch timeout, and every stop the design's error table gives it (Task 3).
- `batch::interleave`'s stop on `BeyondBroadcasts`, through a new `Batch::from_leaves`, and the
  adversarial relay that attacks a reader (Task 4).

**Branch 3.3 owns:** every flag, `--poll-interval-ms` and `--fetch-timeout-ms` among them; both
binaries' wiring, the mediator's included; the synchronizer calling `initialize`; the end-to-end
test that joins the reader, `apply_stream` and a Neo4j store; `cargo xtask demo-layer3-up solana`; issue
#84's verdict swap; and the design amendment.

**The pilot put the composition test in 3.3 on 2026-09-19.** It needs a Neo4j container and a
validator in one group, and this repository keeps those groups apart. Here the reader is tested
against the validator, and the cursor's write against Neo4j, each in the group it already runs in.

---

## Decisions this plan takes

### The pilot's, on 2026-09-19

1. **The cursor travels with the delivery, and the store writes it beside the watermark.**
   `apply_stream` accepts any item that converts into a `Delivery`, so its existing call sites do not
   change. The rejected alternative stored nothing: a restart would page back from the head until it
   found a sequence below the watermark, and a reset ledger would be caught by the cluster's genesis
   hash instead of by error -32020.
2. **The test that joins the reader, `apply_stream` and a real store belongs to 3.3.** The rejected
   alternative put it here, in a seventh group holding Docker and a validator at once.

**After the review round, the pilot also took two more, on 2026-09-19.** Issue #154, the submitter's
expiry boundary, stays out of this branch, because this branch changes no submitter code. Row P3's
container flake earns no issue, because it is the repository's recorded testcontainers class.

### The author's, which the pilot has not reviewed

Each names its alternative.

3. **`Delivery` lives in `altcanton-chain`, beside `Orderer`.** The reader produces it and
   `altcanton-participant` consumes it, and both already depend on that crate. The alternative puts
   it in `altcanton-proto`, which holds the wire, and a delivery never crosses the wire.
4. **`apply_stream` is generic over the item and the error.** It takes any
   `Stream<Item = Result<M, E>> + Unpin` whose `M` converts into a `Delivery` and whose `E` converts
   into its boxed error. So the eight existing call sites compile unchanged. The alternative takes
   one concrete item type, and every call site maps its stream.
5. **A `None` cursor removes the stored one.** The cursor names the transaction that ordered the
   sequence the watermark covers. A cursor kept from an earlier write would name another sequence.
   Cypher removes a property set to `null`, so one statement does both. The alternative leaves the old
   value in place.
6. **The reader runs as a spawned task behind a bounded channel**, and `read` returns the channel's
   `ReceiverStream`. The apply loop's drain arm then waits only on a channel. The alternative is a
   stream the consumer polls, which would run RPC calls inside the drain loop's `select!`.
7. **`read` fixes a live start before it returns.** It reads the counter at finalized first, so an
   order submitted after `read` returns is delivered. `run::subscribe` states the same rule for the
   synchronizer. The alternative reads the counter inside the task, which races the first submit.
8. **A counter that does not exist yet reads as 0.** `initialize` writes 0, and 3.3 may start a
   participant before the synchronizer initializes. `a_live_reader_started_before_initialize_reads_from_zero`
   pins it. **The cost is that a wrong relay key reads as a counter not yet created**, and that reader
   idles without an error; 3.3's configuration check is where a wrong key belongs. The alternative
   refuses to start, which turns a start-up order into a failure.
9. **Each pass pages newest first, with `until` set to the cursor, and stops at the first slot older
   than an order below `next`.** A live start has no cursor, and every older slot was ordered before
   that order. **It waits for an older slot, not for the next entry**, because the RPC does not define
   the order within a slot: an order at `next` may be listed below one under it. Three review lenses
   found that the first form, stopping at the entry itself, depended on Agave's order within a slot.
   **It fails when a later order sits in a later slot**: the first form collects that order, breaks on
   the moved one, and reads a gap, which holds the cursor, so every pass breaks the same way and the
   reader stops with a false `Gap`. `a_slot_listed_out_of_counter_order_still_delivers_every_order`
   builds exactly that, and row C13 reddens it. The alternative pages the whole history on a live
   start.
10. **Each pass sorts its orders by sequence and delivers only the consecutive run from `next`.** A
    later order with an earlier one missing holds the cursor, so the next pass lists the missing one
    again. After the fetch timeout the reader stops with `ReadError::Gap`. The alternative delivers in
    list order, which the RPC does not define within a slot.
11. **The fetch timeout bounds every retry**: a fetch, a chain read and a gap. The design says the
    RPC case "retries in the same window". The alternative gives each its own bound, and no flag
    exists for two of them.
12. **A fetch retries every status, not only `NotFound`, and one guard ends it.** The relay signed a
    receipt for the root, so any refusal to serve it is the relay's fault until the timeout says
    otherwise. `timeout_at` on each call is the only deadline check: a deadline that passes during the
    pause ends the next call as soon as that call waits. The error names the relay's last answer, not the
    deadline's silence. The alternative stops at once on a status other than `NotFound`.
13. **The reader dials the relay lazily and takes its URI, not a client.** An unreachable relay is
    then a fetch failure inside the timeout rather than a start failure, and every error the reader
    blames on the relay can name it. `SolanaOrderer` takes a client, and 3.3 builds both from one
    flag. The alternative takes a `RelayClient` and names no relay.
14. **`parse_order` is public, pure, and takes the failure as a flag.** The offline tests then pin each
    of its checks without a validator. The reader does not also check the listing's `err`, because a
    second guard on one condition leaves each unpinned. **One such pair remains, and it is an accept
    below**: a failed order carries no return data from the ordering program, so `parse_order` refuses
    it at the return data too, and the `failed` flag `order_at` passes is pinned only offline. The
    alternative checks the listing's `err` as well and pins neither.
15. **An order by a key no member holds is delivered empty without asking the relay.** The relay would
    refuse the fetch anyway, and the design gives that sender as the key in base58. The alternative
    asks and waits out the fetch timeout.
16. **`Batch::from_leaves` is public.** It is what `Batch::new` calls, and it is the only way a test can
    build a leaf whose count exceeds the broadcast leaf, which a submitter colluding with the relay can
    order. The alternatives are a Cargo feature, which `cargo check --workspace --all-targets` would
    not see, and a test that re-implements the leaf hash and its domain separators.
17. **The reader's validator tests are a second binary, `tests/chain_reader.rs`.** The sixth group
    then runs two binaries, one validator each, in sequence. The alternative appends them to
    `solana_orderer.rs`, which is the submitter's.
18. **The adversarial relay is a test-side `Relay` implementation.** It stores through the honest
    service, so every order holds a genuine receipt, and serves proofs from the batches it recorded.
    The alternative is a crate of its own, as `adversarial-guests/` is, for a type one test file uses.
19. **The executor works in the canonical checkout, and stops if it is not clean.** A peer session
    held it dirty until 2026-09-19. The alternative is `EnterWorktree`, where a session refuses commands
    with computed arguments, and every command here would change path.
20. **A transaction the RPC cannot return as one of ours is not an order.** A `getTransaction` that
    answers -32015, a version this read does not ask for, and a transaction that does not decode both
    stay so on every retry. Retrying them would let a stranger's transaction stop every node at the
    fetch timeout, where the design says the reader ignores it. Our own orders are legacy
    transactions, so only a faulty RPC can skip one this way. The next order then reads as a gap and
    stops the reader, and until one is ordered the reader waits (accepted gap 13). The alternative
    retries, which a review lens showed turns one stranger into a network-wide stop.
21. **Every validator test polls at 50 ms, although a slot here takes about 73 ms**, except the
    poll-interval test, which sets 200 ms to count pages. The design asks
    its validator group for 50 ms. Polling faster than a slot costs only RPC calls on a local
    validator, and it keeps every latency in these tests on the chain rather than on the poll timer.
    Plan 3.1 left this value to this plan. The alternative is 75 ms, one measured slot.
22. **Each test is written with its code, watched passing, and then failed by sabotage.** The design
    says every test is watched failing before the code that makes it pass. These tests call the
    signatures their own task introduces, so no test can fail before its code exists except by not
    compiling. A sabotage row per guarded line gives the red instead, and plans two and 3.1 did the
    same. The alternative writes each test against a stub first.

---

## Facts measured for this plan

| Fact | Reading on 2026-09-19 | How |
|---|---|---|
| `getSignaturesForAddress` with an `until` the ledger does not hold | **Error -32020**, `JSON_RPC_SERVER_ERROR_FILTER_TRANSACTION_NOT_FOUND`. The design's error table named the code; this measured it. | `a_cursor_the_ledger_does_not_hold_stops_the_reader`, with a signature of 64 bytes of 7 |
| Orders submitted at once | **All six landed in one slot**, in each of four runs: slots 231, 267, 268 and 367. | `orders_that_share_a_slot_arrive_in_counter_order_and_resume_from_any_of_them`, with `--nocapture` |
| `until` within a slot | **It keeps the counter's order.** A reader resumed after each of the five cursors that share a slot with the next order received exactly the orders after it. | The same test |
| The listing's own fields | Each entry also carries `transaction_index`, the position within its slot. The reader does not use it. | `solana-rpc-client-types` 4.2.2, `response.rs:506-515` |
| An idle reader at a 200 ms interval | **10 history pages in 2 s.** | `an_idle_reader_pages_the_history_once_per_poll_interval`, through a counting proxy |
| An order with no receipt, preflight skipped | Fails on chain and **stays in the counter's history**. | `a_failed_order_in_the_history_is_skipped` |
| A system transfer that lists the counter as a spare account | Succeeds, and **stays in the counter's history**. | `a_transaction_that_names_the_counter_and_is_not_an_order_is_skipped` |
| A confirmed order, 500 ms after the counter moved at confirmed | The finalized counter still read 0, so the window between the two is wider than 500 ms here. | `a_confirmed_order_is_not_delivered_before_it_is_finalized` |
| The reader's validator tests | 31 in 36.90 s, sharing one validator. With `solana_orderer`'s 12, the sixth group takes about a minute plus two validator starts. | The sixth group's own result lines |
| One `Fetch` from the honest relay | **1.1 ms**, reading the batch from disk and rebuilding its tree. The design's decision 4 asked for this number as the input to `--fetch-timeout-ms`. | `an_honest_adversary_is_believed`, with `--nocapture` |
| A neo4rs 0.8 parameter of `None` | Removes the property it sets, and `get::<Option<String>>` reads the absent property as `None`. | `a_skip_writes_its_cursor_and_a_passed_sequence_writes_none` |
| The view group's `pipeline` binary | 31 tests in 171 s to 224 s at three threads; a sabotaged run took up to 345 s. | Its own result line |
| The participant's `apply_loop` binary | 12 tests in 163 s at one thread. | Its own result line |
| A workspace `cargo check --all-targets` | 8 to 12 minutes, with another session's cargo-mutants run holding the load average at 14 to 26. | Wall clock |
| `Cargo.lock` | **Does not change.** `tokio-stream` moves from `[dev-dependencies]` to `[dependencies]` in two crates, and the lock already lists it for both. | `git status` after the build |

---

## Global Constraints

### From the design, verbatim, where this branch touches them

- **The workspace keeps rustc 1.98.1.** `rust-toolchain.toml` does not change.
- **The chain is Agave v4.2.2**, installed from `https://release.anza.xyz/v4.2.2/install`.
- **The workspace never depends on `anchor-lang` or `anchor-client`.**
- **The off-chain client uses `solana-client` 4.2.2**, which Solana's own client documentation
  names. **The umbrella owns that set**, so nothing here assembles ten crates by hand.
- **`tokio` 1.52.3, `tonic` 0.14.6 and `prost` 0.14.4 do not move.**
- **The commitment level is finalized, and it is not configurable.**
- **The chain reader polls every 400 ms**, which is one slot at the default tick rate, and
  `--poll-interval-ms` overrides it.
- **`SequencedMessage` keeps its three fields.** §7.1 says no further field is coming, and the
  reader builds the message locally rather than extending the wire.
- **Every fault stops the node** (the design's decision 3).
- **Nothing in `example-contracts/` or `adversarial-guests/` changes**, so the six `.wasm`
  fixtures keep their bytes.

### How this branch reads four of those lines

- **"The chain reader polls every 400 ms".** This branch gives the reader `poll_interval` and
  `reader::DEFAULT_POLL_INTERVAL`, 400 ms. The flag is 3.3's. Every validator test here passes 50 ms,
  as the design asks of its validator group, except the poll-interval test, which counts pages at
  200 ms.
- **"`--fetch-timeout-ms` ... Default 30000".** The same shape: `fetch_timeout` and
  `reader::DEFAULT_FETCH_TIMEOUT`, 30 s. The validator tests pass 5 s.
- **"Every fault stops the node".** The reader ends its stream with one `Err`, and `apply_stream`
  returns that error. Stopping the process is 3.3's wiring.
- **The design's "seventh group" is this repository's sixth**, as plan 3.1 records. This branch adds
  a second test binary to it.

### This branch's own

- **Before Task 1, the canonical checkout is clean, and the branch starts from `origin/main`.**
  `git -C /Users/gyorgybalazsi/alt-canton status --short` prints nothing. If it prints anything,
  stop and ask the pilot: a peer session held that checkout dirty until 2026-09-19, and a `git add`
  that names the wrong file would commit its work. **Local `main` is stale**, at `3b549df` on
  2026-09-19, which lacks plan 3.1's code, so branch from the remote:
  `git -C /Users/gyorgybalazsi/alt-canton fetch origin`, then
  `git -C /Users/gyorgybalazsi/alt-canton switch -c feature/chain-reader origin/main`.
  `git -C /Users/gyorgybalazsi/alt-canton log --oneline -1` must print this plan's merge commit, or
  a later one. If it prints `3b549df`, stop.
- **Every "Append" step adds one blank line before its block**, after the file's last item.
- **The compile gate is `cargo check --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml
  --workspace --all-targets`: exit 0 and zero `warning` lines.** It runs at the end of every task.
  Test targets are not built by `cargo build --workspace`, so a green build proves nothing about them.
- **The lint gate runs at the end of every task:** `cargo run --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml
  -p xtask -- lint`, which is `cargo xtask lint` without a `cd`. It exits 0, its workspace line prints
  exactly the seven pre-existing warning locations, and each `-D warnings` line exits 0. The seven
  are `altcanton-execution/tests/conformance.rs:110`, `altcanton-view/src/pipeline.rs:61` and
  `:508`, `altcanton-view/tests/e2e_multi_participant.rs:73`, `altcanton-ledger/src/lib.rs:28`, and
  `altcanton-ledger/examples/demo.rs:5` and `:7`. **One of them moves**: Task 1 adds lines to
  `pipeline.rs` above `:508`, which the spike measured at `:522` from Task 1 on. Read the location's
  text, not only its number. The task exits 0 whatever the count, so read it.
- **The validator tests need `solana-test-validator` 4.2.2 on PATH.** The harness checks the version.
- **Never run a Docker group and a validator group at once, and never chain two Docker groups.**
  `WaitContainer(StartupTimeout)` reads exactly like a code fault. After a Docker run, `docker ps -q`
  prints nothing; after a validator run, `pgrep -fl solana-test-validator` prints nothing within
  three seconds.
- **Commit or stage a task's files before sabotaging anything.** Restore a sabotaged file from the
  index with `git -C /Users/gyorgybalazsi/alt-canton restore <absolute path>`. **Never restore with
  `git checkout HEAD -- <file>`**, which reads the previous task's commit.
- **A new test is shown to fail, with the output pasted.** Every task here introduces the signatures
  its tests call, so each test is written with the code, watched passing, and then failed by
  sabotaging the line it pins. Plans 3.1 and two set this convention.
- **A measurement an `eprintln!` prints needs `--nocapture`**, because libtest captures a passing
  test's output.
- **`cargo fmt` is not a gate.** Never reformat an existing line. Write a new line in the style of
  the file it joins.
- **Run long commands in the foreground, with a 600000 ms timeout.** A test build took 8 to 12
  minutes on 2026-09-19, with another session's cargo-mutants run loading the machine.
- **No command starts with `cd`.** Use absolute paths, `git -C`, `--manifest-path`, and
  `cargo run --manifest-path … -p xtask -- <task>`.
- **A rust-analyzer instance can hold the shared `target/`.** If a `cargo` command waits on the
  build directory lock for more than a minute, wait for `[ -z "$(pgrep -x rustc)" ]` and rerun.
- **A commit subject runs to about 70 characters, with no `feat:` or `fix:` prefix.** Every commit
  message ends with the session's attribution lines, as a last `-m`. No commit message carries an
  issue number, so no closing keyword can bind.

---
### Task 1: the cursor beside the watermark

**Files:**
- Modify: `crates/altcanton-view/src/pipeline.rs` — `apply_sequenced`, `apply_views`, `record_skipped`,
  `set_applied`, `write_projection`
- Modify: `crates/altcanton-view/src/store.rs` — one method added to `ParticipantStore`
- Modify: `crates/altcanton-participant/src/run.rs` — the two calls into `altcanton-view`, which pass
  `None` until Task 2
- Test: `crates/altcanton-view/tests/pipeline.rs` — six call sites, and five tests appended

**Interfaces:**
- Consumes: nothing from this branch.
- Produces, for Task 2 and 3.3:
  - `pub async fn record_skipped(store: &ParticipantStore, seq: u64, cursor: Option<&str>) -> Result<(), StoreError>`
  - `pub async fn apply_views(store: &ParticipantStore, seq: u64, root_hash: Hash, submitters: &[PartyId], subtrees: Vec<Action>, discarded: usize, cursor: Option<&str>) -> Result<ApplyOutcome, StoreError>`
  - `pub async fn ParticipantStore::last_signature(&self) -> Result<Option<String>, StoreError>`
  - The `Counter {name:'applied_seq'}` node gains the property `last_signature`, a base58 string or
    absent.

- [ ] **Thread the cursor through `apply_sequenced`.** It is a test-only entry point and has no
  cursor. In `crates/altcanton-view/src/pipeline.rs`, inside `pub async fn apply_sequenced`, replace
  each of the **five** occurrences of

```rust
set_applied(store, seq)
```

  with

```rust
set_applied(store, seq, None)
```

  and replace its one call

```rust
    write_projection(store, seq, tx, &witnessed, &snapshot, None).await?;
```

  with

```rust
    write_projection(store, seq, tx, &witnessed, &snapshot, None, None).await?;
```

- [ ] **Give `apply_views` a cursor.** Replace:

```rust
/// the watermark: it was delivered, it just held nothing to apply.
pub async fn apply_views(
    store: &ParticipantStore,
    seq: u64,
    root_hash: altcanton_validation::Hash,
    submitters: &[PartyId],
    subtrees: Vec<Action>,
    discarded: usize,
) -> Result<ApplyOutcome, StoreError> {
```

  with:

```rust
/// the watermark: it was delivered, it just held nothing to apply.
///
/// `cursor` is the chain signature that ordered `seq`, or `None` off the chain.
/// Every path that moves the watermark writes it beside the watermark, in the
/// same statement, so a restart resumes reading exactly where applying stopped.
pub async fn apply_views(
    store: &ParticipantStore,
    seq: u64,
    root_hash: altcanton_validation::Hash,
    submitters: &[PartyId],
    subtrees: Vec<Action>,
    discarded: usize,
    cursor: Option<&str>,
) -> Result<ApplyOutcome, StoreError> {
```

  Then, inside `apply_views` only, replace each of the **three** remaining `set_applied(store, seq)`
  with `set_applied(store, seq, cursor)`, and replace

```rust
    write_projection(store, seq, &tx, &witnessed, &snapshot, Some(root_hash)).await?;
```

  with

```rust
    write_projection(store, seq, &tx, &witnessed, &snapshot, Some(root_hash), cursor).await?;
```

- [ ] **Give `record_skipped` and `set_applied` a cursor.** Replace:

```rust
/// watermark over sequences it never received.
pub async fn record_skipped(store: &ParticipantStore, seq: u64) -> Result<(), StoreError> {
    match check_watermark(store, seq).await? {
        Position::AlreadyPassed => Ok(()),
        Position::Next => set_applied(store, seq).await,
    }
}

/// Advance the watermark. The counter holds the *next expected* sequence, so it
/// stores `seq + 1` (see the store module docs for why it never goes negative).
async fn set_applied(store: &ParticipantStore, seq: u64) -> Result<(), StoreError> {
    store
        .inner
        .graph
        .run(query("MERGE (c:Counter {name:'applied_seq'}) SET c.value = $v").param("v", seq as i64 + 1))
        .await
        .map_err(|e| StoreError::Backend(e.to_string()))
}
```

  with:

```rust
/// watermark over sequences it never received.
///
/// `cursor` is written beside the watermark, as `apply_views` writes it. A
/// sequence already passed writes neither.
pub async fn record_skipped(store: &ParticipantStore, seq: u64, cursor: Option<&str>) -> Result<(), StoreError> {
    match check_watermark(store, seq).await? {
        Position::AlreadyPassed => Ok(()),
        Position::Next => set_applied(store, seq, cursor).await,
    }
}

/// Advance the watermark. The counter holds the *next expected* sequence, so it
/// stores `seq + 1` (see the store module docs for why it never goes negative).
///
/// **The cursor is written in the same statement, and `None` removes it.** It
/// names the chain transaction that ordered the sequence the watermark covers,
/// so a cursor left behind by an earlier write would name another sequence.
async fn set_applied(store: &ParticipantStore, seq: u64, cursor: Option<&str>) -> Result<(), StoreError> {
    store
        .inner
        .graph
        .run(query("MERGE (c:Counter {name:'applied_seq'}) SET c.value = $v, c.last_signature = $sig")
            .param("v", seq as i64 + 1).param("sig", cursor))
        .await
        .map_err(|e| StoreError::Backend(e.to_string()))
}
```

- [ ] **Give `write_projection` a cursor.** Replace:

```rust
    root_hash: Option<altcanton_validation::Hash>,
) -> Result<(), StoreError> {
    let s = seq as i64;
```

  with:

```rust
    root_hash: Option<altcanton_validation::Hash>,
    cursor: Option<&str>,
) -> Result<(), StoreError> {
    let s = seq as i64;
```

  and replace its step 5's watermark write:

```rust
    txn.run(query("MERGE (c:Counter {name:'applied_seq'}) SET c.value = $next").param("next", s + 1)).await
```

  with:

```rust
    txn.run(query("MERGE (c:Counter {name:'applied_seq'}) SET c.value = $next, c.last_signature = $sig")
        .param("next", s + 1).param("sig", cursor)).await
```

- [ ] **Check the counts.** Each command names the file in full:
  `rg -c 'set_applied\(store, seq, None\)' /Users/gyorgybalazsi/alt-canton/crates/altcanton-view/src/pipeline.rs`
  prints 5; `rg -c 'set_applied\(store, seq, cursor\)' /Users/gyorgybalazsi/alt-canton/crates/altcanton-view/src/pipeline.rs`
  prints 4, three in `apply_views` and one in `record_skipped`; and
  `rg -c 'set_applied\(store, seq\)' /Users/gyorgybalazsi/alt-canton/crates/altcanton-view/src/pipeline.rs`
  prints nothing.

- [ ] **Read the cursor back.** In `crates/altcanton-view/src/store.rs`, replace the end of
  `impl ParticipantStore`:

```rust
            None => Ok(-1),
        }
    }
}
```

  with:

```rust
            None => Ok(-1),
        }
    }

    /// The chain signature that ordered the last sequence applied, or `None` when
    /// the watermark was last moved off the chain or nothing is applied yet. The
    /// Solana ordering design's reader resumes from it after a restart.
    ///
    /// Only ever reads, for the reason `applied_seq` gives.
    pub async fn last_signature(&self) -> Result<Option<String>, StoreError> {
        let mut rows = self
            .inner
            .graph
            .execute(query("MATCH (c:Counter {name:'applied_seq'}) RETURN c.last_signature AS s"))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        let row = rows.next().await.map_err(|e| StoreError::Backend(e.to_string()))?;
        match row {
            Some(r) => r.get::<Option<String>>("s").map_err(|e| StoreError::Backend(e.to_string())),
            None => Ok(None),
        }
    }
}
```

- [ ] **Keep the participant compiling.** In `crates/altcanton-participant/src/run.rs`, replace

```rust
    match record_skipped(store, seq).await {
```

  with

```rust
    match record_skipped(store, seq, None).await {
```

  and replace

```rust
                                            settled.discarded.len() + settled.dropped_views,
                                        )
```

  with

```rust
                                            settled.discarded.len() + settled.dropped_views,
                                            None,
                                        )
```

  Task 2 replaces both `None`s with the delivery's cursor.

- [ ] **Update the six existing test calls.** In `crates/altcanton-view/tests/pipeline.rs`, replace
  `record_skipped(&store, 7)`, `record_skipped(&store, 1)` and `record_skipped(&store, 0)` with
  `record_skipped(&store, 7, None)`, `record_skipped(&store, 1, None)` and
  `record_skipped(&store, 0, None)`. Then replace the three `apply_views` argument-list endings:
  `vec![a_create_action("c0")], 0)` with `vec![a_create_action("c0")], 0, None)`,
  `vec![a_create_action("kept")], 2)` with `vec![a_create_action("kept")], 2, None)`, and
  `vec![], 3)` with `vec![], 3, None)`. Each of the six texts occurs once in the file.

- [ ] **Write the tests.** Append to `crates/altcanton-view/tests/pipeline.rs`. Every fixture cursor is
  distinct per sequence, so a write that kept an earlier cursor reads as the wrong one, and no fixture
  cursor is `None`, the value a dropped write reads back as. `a_skip_...` then writes `None` on
  purpose, to pin the removal.

```rust
/// The Solana ordering design's reader resumes from the signature stored beside
/// the watermark. Each path through `apply_views` that moves the watermark gets a
/// test of its own below, because each writes it at a different line.
async fn cursor(store: &ParticipantStore) -> Option<String> {
    store.last_signature().await.unwrap()
}

#[tokio::test]
async fn an_applied_view_writes_its_cursor_beside_the_watermark() {
    let (_c, store) = start().await;
    assert_eq!(cursor(&store).await, None, "a fresh store holds no cursor");
    let out = apply_views(&store, 0, Hash([3u8; 32]), &[p("alice")], vec![a_create_action("c0")], 0,
        Some("sig-0")).await.unwrap();
    assert_eq!(out, ApplyOutcome::Applied);
    assert_eq!(store.applied_seq().await.unwrap(), 0);
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-0"));
    // The same write with no cursor removes the one before it, which ordered another sequence.
    apply_views(&store, 1, Hash([8u8; 32]), &[p("alice")], vec![a_create_action("c1")], 0, None).await.unwrap();
    assert_eq!(store.applied_seq().await.unwrap(), 1);
    assert_eq!(cursor(&store).await, None);
}

#[tokio::test]
async fn a_view_with_nothing_left_to_apply_writes_its_cursor() {
    let (_c, store) = start().await;
    apply_views(&store, 0, Hash([4u8; 32]), &[p("alice")], vec![], 2, Some("sig-0")).await.unwrap();
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-0"));
}

#[tokio::test]
async fn a_view_rejected_for_its_payload_writes_its_cursor() {
    let (_c, store) = start().await;
    let mut action = a_create_action("c0");
    if let Action::Create(c) = &mut action {
        c.arguments = fm! {"contract_id" => "stolen"};
    }
    let out = apply_views(&store, 0, Hash([5u8; 32]), &[p("alice")], vec![action], 0, Some("sig-0"))
        .await.unwrap();
    assert!(matches!(out, ApplyOutcome::Rejected(ref r) if r.code == ReasonCode::Payload), "got {out:?}");
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-0"));
}

/// The second sequence carries its own signature, so a write that kept the first
/// one's would read `sig-0` here.
#[tokio::test]
async fn a_view_rejected_as_a_duplicate_writes_its_cursor() {
    let (_c, store) = start().await;
    apply_views(&store, 0, Hash([6u8; 32]), &[p("alice")], vec![a_create_action("c0")], 0, Some("sig-0"))
        .await.unwrap();
    let out = apply_views(&store, 1, Hash([7u8; 32]), &[p("alice")], vec![a_create_action("c0")], 0,
        Some("sig-1")).await.unwrap();
    assert!(matches!(out, ApplyOutcome::Rejected(ref r) if r.code == ReasonCode::DuplicateContract),
        "got {out:?}");
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-1"));
}

/// A skip moves the cursor with the watermark. A sequence already passed moves
/// neither, and a skip with no cursor removes the one before it, because that
/// signature ordered another sequence.
#[tokio::test]
async fn a_skip_writes_its_cursor_and_a_passed_sequence_writes_none() {
    let (_c, store) = start().await;
    record_skipped(&store, 0, Some("sig-0")).await.unwrap();
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-0"));
    record_skipped(&store, 0, Some("sig-late")).await.unwrap();
    assert_eq!(cursor(&store).await.as_deref(), Some("sig-0"), "a passed sequence writes nothing");
    record_skipped(&store, 1, None).await.unwrap();
    assert_eq!(store.applied_seq().await.unwrap(), 1);
    assert_eq!(cursor(&store).await, None);
}
```

- [ ] **Run them, watch them pass.** Docker must be idle: `docker ps -q` prints nothing.
  `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-view --test pipeline -- --test-threads=3`
  Expected: `test result: ok. 31 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`. It took
  224 s in the spike. Then `docker ps -q` prints nothing.

- [ ] **Fail each by sabotage.** Stage the task's files first. Apply one row, run the command above,
  read the red, restore the file from the index, and take the next row. Each block is the file's own
  text at column 0, so it can be searched for literally. Every red reading below was measured over
  the whole `pipeline` test binary.

**V1, `set_applied` writes no cursor.** In `crates/altcanton-view/src/pipeline.rs`. Red: `pipeline.rs` — `a_skip_writes_its_cursor_and_a_passed_sequence_writes_none`, `a_view_with_nothing_left_to_apply_writes_its_cursor`, `a_view_rejected_for_its_payload_writes_its_cursor`, `a_view_rejected_as_a_duplicate_writes_its_cursor`.

Replace:

```rust
SET c.value = $v, c.last_signature = $sig")
```

with:

```rust
SET c.value = $v")
```

**V2, `write_projection` writes no cursor.** In `crates/altcanton-view/src/pipeline.rs`. Red: `pipeline.rs` — `an_applied_view_writes_its_cursor_beside_the_watermark`.

Replace:

```rust
SET c.value = $next, c.last_signature = $sig")
```

with:

```rust
SET c.value = $next")
```

**V3, an empty `apply_views` drops its cursor.** In `crates/altcanton-view/src/pipeline.rs`. Red: `pipeline.rs` — `a_view_with_nothing_left_to_apply_writes_its_cursor`.

Replace:

```rust
if subtrees.is_empty() {
        set_applied(store, seq, cursor)
```

with:

```rust
if subtrees.is_empty() {
        set_applied(store, seq, None)
```

**V4, a payload rejection drops its cursor.** In `crates/altcanton-view/src/pipeline.rs`. Red: `pipeline.rs` — `a_view_rejected_for_its_payload_writes_its_cursor`.

Replace:

```rust
gate = "payload", reason = %r, "rejecting");
        set_applied(store, seq, cursor)
```

with:

```rust
gate = "payload", reason = %r, "rejecting");
        set_applied(store, seq, None)
```

**V5, a duplicate rejection drops its cursor.** In `crates/altcanton-view/src/pipeline.rs`. Red: `pipeline.rs` — `a_view_rejected_as_a_duplicate_writes_its_cursor`.

Replace:

```rust
gate = "duplicate_contract", reason = %reason, "rejecting");
            set_applied(store, seq, cursor)
```

with:

```rust
gate = "duplicate_contract", reason = %reason, "rejecting");
            set_applied(store, seq, None)
```

**V6, `apply_views` hands `write_projection` no cursor.** In `crates/altcanton-view/src/pipeline.rs`. Red: `pipeline.rs` — `an_applied_view_writes_its_cursor_beside_the_watermark`.

Replace:

```rust
Some(root_hash), cursor)
```

with:

```rust
Some(root_hash), None)
```

**V7, `record_skipped` drops its cursor.** In `crates/altcanton-view/src/pipeline.rs`. Red: `pipeline.rs` — `a_skip_writes_its_cursor_and_a_passed_sequence_writes_none`.

Replace:

```rust
Position::Next => set_applied(store, seq, cursor).await,
```

with:

```rust
Position::Next => set_applied(store, seq, None).await,
```

**V8, `last_signature` reads nothing.** In `crates/altcanton-view/src/store.rs`. Red: `pipeline.rs` — `a_skip_writes_its_cursor_and_a_passed_sequence_writes_none`, `a_view_rejected_for_its_payload_writes_its_cursor`, `a_view_with_nothing_left_to_apply_writes_its_cursor`, `a_view_rejected_as_a_duplicate_writes_its_cursor`, `an_applied_view_writes_its_cursor_beside_the_watermark`.

Replace:

```rust
Some(r) => r.get::<Option<String>>("s").map_err(|e| StoreError::Backend(e.to_string())),
```

with:

```rust
Some(_) => Ok(None),
```

**V9, `write_projection` keeps an old cursor when given none.** In `crates/altcanton-view/src/pipeline.rs`. Red: `pipeline.rs` — `an_applied_view_writes_its_cursor_beside_the_watermark`.

Replace:

```rust
c.last_signature = $sig")
        .param("next"
```

with:

```rust
c.last_signature = coalesce($sig, c.last_signature)")
        .param("next"
```


- [ ] **Run the compile gate and the lint gate**, as the Global Constraints give them.

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/crates/altcanton-view/src/pipeline.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-view/src/store.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-view/tests/pipeline.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-participant/src/run.rs
git -C /Users/gyorgybalazsi/alt-canton commit -m "Write the chain cursor beside the participant's watermark" -m "<attribution lines>"
```

---
### Task 2: `Delivery`, and `apply_stream` over any stream of deliveries

**Files:**
- Modify: `crates/altcanton-chain/src/lib.rs` — one import, and `Delivery` after the `pub mod` lines
- Modify: `crates/altcanton-participant/Cargo.toml` — `tokio-stream` moves to `[dependencies]`
- Modify: `crates/altcanton-participant/src/run.rs` — `apply_stream`'s signature, its worker, its drain arm
- Test: `crates/altcanton-chain/tests/reader_offline.rs` — created, one test
- Test: `crates/altcanton-participant/tests/apply_loop.rs` — the harness gains a `cursors` switch,
  and four tests appended

**Interfaces:**
- Consumes, from Task 1: `record_skipped(store, seq, cursor)` and `apply_views(..., cursor)`.
- Produces, for Task 3 and 3.3:
  - `pub struct altcanton_chain::Delivery { pub message: SequencedMessage, pub cursor: Option<String> }`,
    `Clone + Debug + PartialEq`, and `impl From<SequencedMessage> for Delivery` with `cursor: None`.
  - `pub async fn apply_stream<S, M, E, O>(stream: S, store, id, parties, mediator, components, orderer: O, outcomes) -> Result<(), BoxError>`
    where `S: Stream<Item = Result<M, E>> + Unpin`, `M: Into<Delivery>`, `E: Into<BoxError>`. The
    other seven parameters are unchanged.

- [ ] **Add `Delivery`.** In `crates/altcanton-chain/src/lib.rs`, replace:

```rust
use altcanton_proto::{Envelope, SequencerClient, SubmitRequest};
use altcanton_validation::batch::BatchError;
use altcanton_validation::Hash;
use tonic::transport::Channel;

pub mod relay;
pub mod solana;
```

  with:

```rust
use altcanton_proto::{Envelope, SequencedMessage, SequencerClient, SubmitRequest};
use altcanton_validation::batch::BatchError;
use altcanton_validation::Hash;
use tonic::transport::Channel;

pub mod relay;
pub mod solana;

/// One sequenced message, and where the chain ordered it.
///
/// **`cursor` is the signature of the transaction that ordered the message**, and a participant
/// stores it beside its watermark, so a restart resumes reading after it. Off the chain there is
/// none, and every `SequencedMessage` converts into a delivery without one. `SequencedMessage`
/// itself keeps its three fields, as §7.1 and the Solana ordering design both require.
#[derive(Clone, Debug, PartialEq)]
pub struct Delivery {
    pub message: SequencedMessage,
    pub cursor: Option<String>,
}

impl From<SequencedMessage> for Delivery {
    fn from(message: SequencedMessage) -> Delivery { Delivery { message, cursor: None } }
}
```

- [ ] **Move `tokio-stream` into the participant's dependencies.** In
  `crates/altcanton-participant/Cargo.toml`, replace:

```toml
tokio = { workspace = true }
tonic = { workspace = true }
tracing = { workspace = true }
tracing-subscriber = { workspace = true }

[dev-dependencies]
```

  with:

```toml
tokio = { workspace = true }
# `apply_stream` drains any stream of deliveries: the synchronizer's subscription, and from the
# Solana ordering design the chain reader.
tokio-stream = { workspace = true }
tonic = { workspace = true }
tracing = { workspace = true }
tracing-subscriber = { workspace = true }

[dev-dependencies]
```

  and delete the line `tokio-stream = { workspace = true }` under `altcanton-sync = { path = "../altcanton-sync" }`
  in `[dev-dependencies]`. `Cargo.lock` does not change: it already lists the crate for this package.

- [ ] **Import what the loop now names.** In `crates/altcanton-participant/src/run.rs`, replace
  `use altcanton_chain::Orderer;` with `use altcanton_chain::{Delivery, Orderer};`, and replace

```rust
use tokio::sync::mpsc::error::TrySendError;
use tonic::transport::Channel;
```

  with

```rust
use tokio::sync::mpsc::error::TrySendError;
use tokio_stream::{Stream, StreamExt};
use tonic::transport::Channel;
```

- [ ] **Give `skip` the cursor.** Replace:

```rust
async fn skip(store: &ParticipantStore, id: &str, seq: u64) -> Result<(), String> {
    match record_skipped(store, seq, None).await {
```

  with:

```rust
async fn skip(store: &ParticipantStore, id: &str, seq: u64, cursor: Option<&str>) -> Result<(), String> {
    match record_skipped(store, seq, cursor).await {
```

- [ ] **Widen `apply_stream`.** Replace:

```rust
/// confirmation response is a submit like any other.
// Args are the loop's own inputs, one per collaborator; grouping them into a
// struct isn't worth it. `builder.rs::record_exercise` draws the same line.
#[allow(clippy::too_many_arguments)]
pub async fn apply_stream<O>(
    mut stream: tonic::Streaming<altcanton_proto::SequencedMessage>,
```

  with:

```rust
/// confirmation response is a submit like any other.
///
/// **`stream` is any stream of deliveries.** The synchronizer's subscription
/// yields `SequencedMessage`s, which convert into deliveries with no cursor, and
/// the Solana ordering design's reader yields deliveries carrying one. An `Err`
/// item stops the loop with that error, whichever source raised it.
// Args are the loop's own inputs, one per collaborator; grouping them into a
// struct isn't worth it. `builder.rs::record_exercise` draws the same line.
#[allow(clippy::too_many_arguments)]
pub async fn apply_stream<S, M, E, O>(
    mut stream: S,
```

  then replace:

```rust
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    let (tx, mut rx) = tokio::sync::mpsc::channel::<altcanton_proto::SequencedMessage>(QUEUE);
```

  with:

```rust
where
    S: Stream<Item = Result<M, E>> + Unpin,
    M: Into<Delivery>,
    E: Into<BoxError>,
    O: Orderer + Clone + Send + Sync + 'static,
{
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Delivery>(QUEUE);
```

- [ ] **Carry the cursor through the worker.** Replace:

```rust
            while let Some(msg) = rx.recv().await {
```

  with:

```rust
            while let Some(Delivery { message: msg, cursor }) = rx.recv().await {
                // Every write of the watermark below writes the cursor beside it.
                let cursor = cursor.as_deref();
```

  Replace **both** occurrences of `skip(&store, &id, msg.sequence).await?;` with
  `skip(&store, &id, msg.sequence, cursor).await?;`. One is the empty delivery's arm, before
  `continue;`; the other is the loop's last line. Then replace Task 1's

```rust
                                            settled.discarded.len() + settled.dropped_views,
                                            None,
```

  with

```rust
                                            settled.discarded.len() + settled.dropped_views,
                                            cursor,
```

- [ ] **Drain any stream.** Replace:

```rust
            incoming = stream.message() => match incoming.inspect_err(|e| {
                tracing::error!(parent: &node, node = %node_id, error = %e, "subscription failed");
            })? {
                Some(msg) => match tx.try_send(msg) {
```

  with:

```rust
            //
            // `transpose` turns the stream's `Option<Result>` into the `Result<Option>`
            // these arms were written against when this was tonic's `.message()`.
            incoming = stream.next() => match incoming.transpose().map_err(Into::<BoxError>::into).inspect_err(|e| {
                tracing::error!(parent: &node, node = %node_id, error = %e, "subscription failed");
            })? {
                Some(msg) => match tx.try_send(msg.into()) {
```

- [ ] **Check that no caller changed.** `cargo check --manifest-path
  /Users/gyorgybalazsi/alt-canton/Cargo.toml --workspace --all-targets` exits 0 with no `warning`
  line, and `git -C /Users/gyorgybalazsi/alt-canton diff --stat` names no file outside this task's
  list. The eight existing `apply_stream` callers pass `tonic::Streaming<SequencedMessage>`, and it
  satisfies the new bound.

- [ ] **Pin the conversion.** Create `crates/altcanton-chain/tests/reader_offline.rs`. Task 3 replaces
  it whole, and keeps this test.

```rust
//! The chain reader's parse and its refusals, with no validator and no relay.
//!
//! **One parse test per check.** A stranger's transaction that names the counter is in the
//! history like any other, and each check is what keeps one shape of it from forging a sequence.

use altcanton_chain::Delivery;

/// The synchronizer's subscription carries no signature, so its messages reach the apply loop
/// with no cursor, and the store then holds none.
#[test]
fn a_sequenced_message_becomes_a_delivery_with_no_cursor() {
    let message = altcanton_proto::SequencedMessage { sequence: 3, sender: "p1".into(), envelopes: vec![] };
    assert_eq!(Delivery::from(message.clone()), Delivery { message, cursor: None });
}
```

- [ ] **Give the participant harness a `cursors` switch.** In
  `crates/altcanton-participant/tests/apply_loop.rs`, add `use altcanton_chain::Delivery;` as the
  first `use` line, replace `use altcanton_proto::{codec, Envelope, SequencerServer, SubmitRequest};`
  with `use altcanton_proto::{codec, Envelope, SequencedMessage, SequencerServer, SubmitRequest};`, and
  add `use tokio_stream::StreamExt;` after `use tokio_stream::wrappers::TcpListenerStream;`. Then
  replace:

```rust
/// One body, so the two harnesses cannot drift.
async fn start_participant_responding_through<O>(
    seq_addr: &str,
    store: ParticipantStore,
    components: Vec<(String, std::path::PathBuf)>,
    responder: O,
) -> (
```

  with:

```rust
/// One body, so the two harnesses cannot drift.
///
/// `cursors` gives each delivery the cursor `sig-<sequence>`, as the Solana
/// ordering design's reader gives each its signature. Without it every delivery
/// carries none, which is what the synchronizer's subscription converts into.
async fn start_participant_responding_through<O>(
    seq_addr: &str,
    store: ParticipantStore,
    components: Vec<(String, std::path::PathBuf)>,
    responder: O,
    cursors: bool,
) -> (
```

  and inside it replace:

```rust
    let stream = run::subscribe(&mut c, "p1", &["alice".to_string()]).await.unwrap();
    let apply = tokio::spawn(run::apply_stream(
```

  with:

```rust
    let stream = run::subscribe(&mut c, "p1", &["alice".to_string()]).await.unwrap()
        .map(move |item| item.map(|message| {
            let cursor = cursors.then(|| format!("sig-{}", message.sequence));
            Delivery { message, cursor }
        }));
    let apply = tokio::spawn(run::apply_stream(
```

  Its two callers pass `false`: `start_participant`'s
  `start_participant_responding_through(seq_addr, store, components, responder).await` gains
  `, false` after `responder`, and `a_response_still_ordering_does_not_hold_the_apply_loop`'s call
  gains `, false` after `NeverFinal { handed }`.

- [ ] **Write the tests.** Append to `crates/altcanton-participant/tests/apply_loop.rs`. One test per
  arm of the worker that moves the watermark, because each passes the cursor at its own line, and one
  for an error from a stream that is not tonic's.

```rust
/// Drive `apply_stream` over `items` to the end of the stream, and return what it
/// returned. No sequencer: the stream is the whole input.
async fn apply_items<E>(store: ParticipantStore, items: Vec<Result<Delivery, E>>)
    -> Result<(), Box<dyn std::error::Error + Send + Sync>>
where
    E: Into<Box<dyn std::error::Error + Send + Sync>> + Send + 'static,
{
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let responder = client::connect(start_sequencer().await).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(60), run::apply_stream(
        tokio_stream::iter(items), store, "p1".to_string(), vec![PartyId("alice".into())],
        "mediator".to_string(), vec![("counter".to_string(), COUNTER_WASM.into())], responder, outcomes,
    )).await.expect("the loop must return once its stream ends")
}

fn delivered(sequence: u64, envelopes: Vec<Envelope>, cursor: &str) -> Delivery {
    Delivery { message: SequencedMessage { sequence, sender: "p2".into(), envelopes },
        cursor: Some(cursor.to_string()) }
}

/// The Solana ordering design's reader hands the loop its signatures, and the loop
/// writes each beside the watermark. Each arm of the worker that moves the
/// watermark gets a test of its own, because each passes the cursor at a different
/// line. This one is the empty delivery's arm.
#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_with_nothing_addressed_here_writes_its_cursor() {
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    apply_items::<tonic::Status>(store, vec![Ok(delivered(0, vec![], "sig-0")), Ok(delivered(1, vec![], "sig-1"))])
        .await.unwrap();
    assert_eq!(reader.applied_seq().await.unwrap(), 1);
    assert_eq!(reader.last_signature().await.unwrap().as_deref(), Some("sig-1"));
}

/// The arm after the envelopes: a delivery addressed here that decodes as nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_that_decodes_as_nothing_writes_its_cursor() {
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    apply_items::<tonic::Status>(store, vec![Ok(delivered(0, vec![Envelope::to(vec!["p1".into()], vec![0xff])], "sig-0"))])
        .await.unwrap();
    assert_eq!(reader.applied_seq().await.unwrap(), 0);
    assert_eq!(reader.last_signature().await.unwrap().as_deref(), Some("sig-0"));
}

/// The verdict's arm, through `apply_views`. The verdict is the last sequence, so
/// the store's cursor is the verdict's own, and the skip after it writes nothing
/// because the watermark has already passed.
#[tokio::test(flavor = "multi_thread")]
async fn an_applied_verdict_writes_its_cursor() {
    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let responder = client::connect(addr.clone()).await.unwrap();
    let (mut client, _apply) = start_participant_responding_through(&addr, store, components, responder, true).await;
    let resp = client
        .submit_commands(altcanton_proto::participant::SubmitCommandsRequest {
            act_as: vec!["alice".into()],
            seed: vec![11u8; 32],
            commands: vec![create_counter("alice", 0)],
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.outcome, altcanton_proto::participant::Outcome::Applied as i32, "{}", resp.reason);
    assert_eq!(reader.applied_seq().await.unwrap(), resp.verdict_sequence as i64);
    assert_eq!(reader.last_signature().await.unwrap(), Some(format!("sig-{}", resp.verdict_sequence)));
}

/// An error from any stream stops the loop with that error: the reader's own error
/// type is not tonic's.
#[tokio::test(flavor = "multi_thread")]
async fn an_error_from_the_stream_stops_the_loop_with_it() {
    let (_container, store) = start_store().await;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let err = apply_items(store, vec![Ok(delivered(0, vec![], "sig-0")),
        Err(std::io::Error::other("the relay lied")), Ok(delivered(1, vec![], "sig-1"))])
        .await.unwrap_err();
    assert_eq!(err.to_string(), "the relay lied");
    assert!(reader.applied_seq().await.unwrap() <= 0, "nothing after the error may apply");
}
```

- [ ] **Run them, watch them pass.** Docker must be idle.
  `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-participant --test apply_loop -- --test-threads=1`
  Expected: `test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`, in about
  163 s. Then `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-chain --test reader_offline`:
  `test result: ok. 1 passed`.

- [ ] **Fail each by sabotage**, as in Task 1. Rows P1 to P4 run the `apply_loop` command, and F1 the
  `reader_offline` one. F1's reading was measured at the end of Task 4, when the file holds fourteen
  tests; at this commit it holds one.

**P1, the empty delivery's arm drops its cursor.** In `crates/altcanton-participant/src/run.rs`. Red: `apply_loop.rs` — `a_delivery_with_nothing_addressed_here_writes_its_cursor`.

Replace:

```rust
skip(&store, &id, msg.sequence, cursor).await?;
                    continue;
```

with:

```rust
skip(&store, &id, msg.sequence, None).await?;
                    continue;
```

**P2, the loop's last skip drops its cursor.** In `crates/altcanton-participant/src/run.rs`. Red: `apply_loop.rs` — `a_delivery_that_decodes_as_nothing_writes_its_cursor`.

Replace:

```rust
skip(&store, &id, msg.sequence, cursor).await?;
            }
```

with:

```rust
skip(&store, &id, msg.sequence, None).await?;
            }
```

**P3, a verdict's `apply_views` gets no cursor.** In `crates/altcanton-participant/src/run.rs`. Red: `apply_loop.rs` — `an_applied_verdict_writes_its_cursor`.

Replace:

```rust
settled.discarded.len() + settled.dropped_views,
                                            cursor,
```

with:

```rust
settled.discarded.len() + settled.dropped_views,
                                            None,
```

**P4, an error from the stream ends it quietly.** In `crates/altcanton-participant/src/run.rs`. Red: `apply_loop.rs` — `an_error_from_the_stream_stops_the_loop_with_it`.

Replace:

```rust
incoming = stream.next() => match incoming.transpose()
```

with:

```rust
incoming = stream.next() => match incoming.filter(Result::is_ok).transpose()
```


**F1, a `SequencedMessage` converts with a cursor.** In `crates/altcanton-chain/src/lib.rs`. Red: `reader_offline.rs` — `a_sequenced_message_becomes_a_delivery_with_no_cursor`.

Replace:

```rust
Delivery { message, cursor: None }
```

with:

```rust
Delivery { message, cursor: Some(String::new()) }
```


- [ ] **Run the compile gate and the lint gate.**

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/reader_offline.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-participant/Cargo.toml /Users/gyorgybalazsi/alt-canton/crates/altcanton-participant/src/run.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-participant/tests/apply_loop.rs
git -C /Users/gyorgybalazsi/alt-canton commit -m "Let apply_stream drain any stream of deliveries, cursor and all" -m "<attribution lines>"
```

---
### Task 3: the chain reader

**Files:**
- Modify: `crates/altcanton-chain/Cargo.toml` — `tokio-stream` moves to `[dependencies]`
- Modify: `crates/altcanton-chain/src/lib.rs` — one `pub mod`
- Create: `crates/altcanton-chain/src/reader.rs`
- Test: `crates/altcanton-chain/tests/reader_offline.rs` — replaced whole, fifteen tests
- Test: `crates/altcanton-chain/tests/chain_reader.rs` — created, seventeen validator tests
- Modify: `CLAUDE.md` — the sixth group's command, and a measurement bullet
- Modify: `CHANGELOG.md` — one line under `## [Unreleased]` → `### Added`

**Interfaces:**
- Consumes, from Task 2: `altcanton_chain::Delivery`. From branch 3.1: `solana::{counter_address,
  discriminator, program_id, sequence_from_return_data, order_instruction, receipt_instruction}`,
  `relay::{MemberKeys, fetch_message, leaf_from_wire, receipt_message}`, and `RelayService`.
- Produces, for Task 4 and 3.3, in `altcanton_chain::reader`:
  - `pub async fn read(config: ReaderConfig, start: Start) -> Result<ReceiverStream<Result<Delivery, ReadError>>, ReadError>`
  - `pub struct ReaderConfig { pub id: String, pub keypair: Keypair, pub relay_key: Address, pub members: MemberKeys, pub relay_uri: String, pub rpc_url: String, pub poll_interval: Duration, pub fetch_timeout: Duration }`
  - `pub enum Start { Live, After { next: u64, signature: Signature } }`
  - `pub enum ReadError { Config(String), Lied { relay, sequence, root, reason }, Unserved { relay, sequence, root, last }, LedgerGone { signature }, Unreadable { last }, Gap { expected, found } }`
  - `pub fn parse_order(tx: &VersionedTransaction, failed: bool, return_data: Option<&UiTransactionReturnData>, counter: &Address) -> Option<Ordered>`
    and `pub struct Ordered { pub sequence: u64, pub root: Hash, pub submitter: Address }`
  - `pub const DEFAULT_POLL_INTERVAL: Duration` (400 ms) and `pub const DEFAULT_FETCH_TIMEOUT: Duration` (30 s)
  - In `tests/chain_reader.rs`, for Task 4: every helper Task 3 writes, among them `Net`, `net()`,
    `serve`, `orderer`, `config`, `item`, `delivery`, `to`, `all`, `payloads`, `send_raw`,
    `order_with_receipt`, `POLL`, `FETCH_TIMEOUT` and `TIMING`.

**How 3.3 wires it**, which this branch does not do: a participant with a persisted store reads
`applied_seq()` and `last_signature()`, and starts `Start::After { next: applied + 1, signature }`
when both exist; otherwise it starts `Start::Live`, and so does the mediator. `apply_stream` takes the
returned stream as it is. The mediator's `run` takes an `mpsc::Receiver<SequencedMessage>`, so 3.3
forwards each delivery's `message` into one. **An `Err` item is a stop, for the mediator too**: 3.3
logs it at ERROR and exits non-zero, as the design's error table asks, and tests that for the
mediator and for a participant. This branch tests only that `apply_stream` returns the error.

- [ ] **Move `tokio-stream` into the chain crate's dependencies.** In
  `crates/altcanton-chain/Cargo.toml`, replace:

```toml
thiserror = { workspace = true }
tokio = { workspace = true }
tonic = { workspace = true }
tracing = { workspace = true }

[dev-dependencies]
```

  with:

```toml
thiserror = { workspace = true }
tokio = { workspace = true }
# The chain reader hands its deliveries out as a stream.
tokio-stream = { workspace = true }
tonic = { workspace = true }
tracing = { workspace = true }

[dev-dependencies]
```

  and delete the line `tokio-stream = { workspace = true }` under
  `tokio = { workspace = true, features = ["io-util"] }` in `[dev-dependencies]`.

- [ ] **Register the module.** In `crates/altcanton-chain/src/lib.rs`, replace `pub mod relay;` with:

```rust
pub mod reader;
pub mod relay;
```

- [ ] **Write the reader.** Create `crates/altcanton-chain/src/reader.rs`:

```rust
//! The chain reader: every sequence the ordering program assigned, in order, each carrying the
//! envelopes the relay delivers for it, proven against the root the chain ordered.
//!
//! **A node believes the chain about order, and nobody else.** The reader pages the counter's
//! signature history at finalized, parses each transaction itself, and asks the relay only for
//! payloads, which it checks against the ordered root. A relay can delay or withhold a batch, and
//! the reader then stops with an error naming the relay. It cannot reorder one or forge one.
//!
//! **Every fault stops the reader** (the Solana ordering design's decision 3). A delivery the root
//! does not prove, a batch the relay does not serve within the fetch timeout, a chain that cannot
//! be read within it, a gap in the sequences, and a ledger that no longer holds the signature this
//! node stopped at each end the stream with one `Err`.

use crate::relay::{self, MemberKeys};
use crate::solana::{counter_address, discriminator, program_id, sequence_from_return_data};
use crate::Delivery;
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::{FetchRequest, FetchResponse};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_validation::batch::{self, Members, BROADCAST};
use altcanton_validation::Hash;
use solana_address::Address;
use solana_client::client_error::{ClientError, ClientErrorKind};
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_client::rpc_client::GetConfirmedSignaturesForAddress2Config;
use solana_client::rpc_config::RpcTransactionConfig;
use solana_client::rpc_custom_error::{JSON_RPC_SERVER_ERROR_FILTER_TRANSACTION_NOT_FOUND,
    JSON_RPC_SERVER_ERROR_UNSUPPORTED_TRANSACTION_VERSION};
use solana_client::rpc_request::RpcError;
use solana_commitment_config::CommitmentConfig;
use solana_keypair::Keypair;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use solana_transaction_status_client_types::{option_serializer::OptionSerializer, UiTransactionEncoding,
    UiTransactionReturnData};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::{Channel, Endpoint};

/// How often the reader pages the signature history, when `--poll-interval-ms` is not given: one
/// slot at the default tick rate.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(400);
/// How long the reader retries a fetch, a chain read or a gap before it stops, when
/// `--fetch-timeout-ms` is not given.
pub const DEFAULT_FETCH_TIMEOUT: Duration = Duration::from_millis(30_000);

/// The most signatures one `getSignaturesForAddress` call returns.
const PAGE: usize = 1000;

/// How many deliveries wait for the consumer before the reader waits for it.
const QUEUE: usize = 64;

/// Why the reader stopped. Each is final: the stream yields it once and then ends.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The configuration cannot read as this node.
    #[error("{0}")]
    Config(String),
    /// The relay served a delivery that the ordered root does not prove. Applying anything further
    /// would apply what the chain never ordered.
    #[error("the relay at {relay} served sequence {sequence}, root {root}, a delivery the root does not prove: {reason}")]
    Lied { relay: String, sequence: u64, root: Hash, reason: String },
    /// The relay signed a receipt for this root and did not serve it within the fetch timeout.
    #[error("the relay at {relay} did not serve sequence {sequence}, root {root}, within the fetch timeout: {last}")]
    Unserved { relay: String, sequence: u64, root: Hash, last: String },
    /// `getSignaturesForAddress` no longer knows the signature this node stopped at. A validator
    /// whose ledger was reset answers this way.
    #[error("the chain no longer holds transaction {signature}, where this node stopped reading; a validator reset causes this")]
    LedgerGone { signature: String },
    /// The chain could not be read within the fetch timeout.
    #[error("the chain could not be read within the fetch timeout: {last}")]
    Unreadable { last: String },
    /// A later sequence is finalized and `expected` is not, for longer than the fetch timeout. The
    /// counter assigns sequences one at a time, so the chain holds it and the history hides it.
    #[error("the chain history holds sequence {found} and not {expected}, the next this node expects")]
    Gap { expected: u64, found: u64 },
}

/// Where the reader starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// At the counter's current value, which reproduces the synchronizer's live-only delivery. A
    /// fresh store and the mediator start here.
    Live,
    /// After `signature`, the transaction that ordered `next - 1`. A participant with a persisted
    /// store resumes here, from its watermark and the signature stored beside it.
    After { next: u64, signature: Signature },
}

/// One order the chain finalized, as the reader parses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ordered {
    pub sequence: u64,
    pub root: Hash,
    pub submitter: Address,
}

/// Parse one of the counter's transactions. `None` unless it is a successful `order` against
/// `counter`, which is what keeps a stranger's transaction from forging a sequence.
///
/// **Five checks, and each has a test.** The transaction succeeded; a top-level instruction runs
/// the ordering program; its data is `order`'s discriminator and a 32-byte root; its second
/// account is this counter and its first signed the transaction; and the return data is the
/// ordering program's eight bytes. The program's rule 3 bans CPI, so a successful order is always
/// top level, and its rule 4 keeps its return data last.
pub fn parse_order(tx: &VersionedTransaction, failed: bool, return_data: Option<&UiTransactionReturnData>,
    counter: &Address) -> Option<Ordered>
{
    if failed { return None; }
    let keys = tx.message.static_account_keys();
    let program = program_id();
    let order = tx.message.instructions().iter().find(|ix| {
        keys.get(ix.program_id_index as usize) == Some(&program)
            && ix.data.len() == 40
            && ix.data[..8] == discriminator("order")
    })?;
    let submitter_index = *order.accounts.first()? as usize;
    let counter_index = *order.accounts.get(1)? as usize;
    if keys.get(counter_index) != Some(counter) || !tx.message.is_signer(submitter_index) {
        return None;
    }
    let sequence = sequence_from_return_data(return_data?)?;
    Some(Ordered {
        sequence,
        root: Hash(order.data[8..40].try_into().expect("the length was checked")),
        submitter: *keys.get(submitter_index)?,
    })
}

/// What a reader needs, all of it the node's own configuration.
pub struct ReaderConfig {
    /// This node's id in `members`.
    pub id: String,
    /// This node's key, which signs every `Fetch`.
    pub keypair: Keypair,
    /// The relay's key, from which the counter's address derives.
    pub relay_key: Address,
    pub members: MemberKeys,
    /// The relay's gRPC endpoint. The reader names it in every error it blames on the relay.
    pub relay_uri: String,
    pub rpc_url: String,
    pub poll_interval: Duration,
    pub fetch_timeout: Duration,
}

/// Start reading. It returns once the start position is fixed, so an order submitted after it
/// returns is delivered, which is the rule `run::subscribe` states for the synchronizer.
pub async fn read(config: ReaderConfig, start: Start)
    -> Result<ReceiverStream<Result<Delivery, ReadError>>, ReadError>
{
    match config.members.key_of(&config.id) {
        Some(key) if *key == config.keypair.pubkey() => {}
        Some(key) => return Err(ReadError::Config(format!(
            "--member-keys gives {} the key {key}, not this keypair's", config.id))),
        None => return Err(ReadError::Config(format!("--member-keys does not name {}", config.id))),
    }
    let channel = Endpoint::from_shared(config.relay_uri.clone())
        .map_err(|e| ReadError::Config(format!("--relay {}: {e}", config.relay_uri)))?
        .connect_lazy();
    let reader = Reader {
        members: config.members.members(),
        counter: counter_address(&config.relay_key),
        relay: RelayClient::new(channel),
        rpc: RpcClient::new_with_commitment(config.rpc_url.clone(), CommitmentConfig::finalized()),
        config,
    };
    let next = match &start {
        Start::Live => reader.counter_now().await?,
        Start::After { next, .. } => *next,
    };
    let cursor = match start {
        Start::Live => None,
        Start::After { signature, .. } => Some(signature),
    };
    let (tx, rx) = mpsc::channel(QUEUE);
    tokio::spawn(reader.run(next, cursor, tx));
    Ok(ReceiverStream::new(rx))
}

struct Reader {
    config: ReaderConfig,
    members: Members,
    counter: Address,
    relay: RelayClient<Channel>,
    rpc: RpcClient,
}

/// Why one pass over the history ended early.
enum Fault {
    /// Transient: the pass is retried after the poll interval, and the fetch timeout bounds it.
    Retry(String),
    Stop(ReadError),
}

/// What one pass over the history found.
struct Pass {
    /// Orders at or after `next`, sorted by sequence, each with the signature that carries it.
    orders: Vec<(Ordered, Signature)>,
    /// The newest signature the pass listed, which becomes the cursor once every order is delivered.
    newest: Option<Signature>,
}

impl Reader {
    /// The counter's next sequence at finalized, retried within the fetch timeout. An account that
    /// does not exist yet reads as 0, which is what `initialize` will write.
    async fn counter_now(&self) -> Result<u64, ReadError> {
        let deadline = Instant::now() + self.config.fetch_timeout;
        loop {
            let last = match self.rpc.get_account_with_commitment(&self.counter, CommitmentConfig::finalized()).await {
                // The account is Anchor's eight-byte discriminator, the relay's key, then `next`.
                Ok(response) => match response.value {
                    None => return Ok(0),
                    Some(account) => match account.data.get(40..48) {
                        Some(bytes) => return Ok(u64::from_le_bytes(bytes.try_into().expect("eight bytes"))),
                        None => format!("the counter holds {} bytes, too few for its sequence", account.data.len()),
                    },
                },
                Err(e) => e.to_string(),
            };
            if Instant::now() + self.config.poll_interval >= deadline {
                return Err(ReadError::Unreadable { last });
            }
            tracing::warn!(node = %self.config.id, error = %last, "reading the counter failed; retrying");
            tokio::time::sleep(self.config.poll_interval).await;
        }
    }

    async fn run(self, mut next: u64, mut cursor: Option<Signature>, tx: mpsc::Sender<Result<Delivery, ReadError>>) {
        let id = self.config.id.clone();
        let mut unreadable_since: Option<Instant> = None;
        let mut gap_since: Option<Instant> = None;
        loop {
            let outcome = match self.pass(cursor, next).await {
                Ok(pass) => self.deliver(pass, &mut next, &mut cursor, &mut gap_since, &tx).await,
                Err(fault) => Err(fault),
            };
            let stop = match outcome {
                Ok(true) => { unreadable_since = None; None }
                // The consumer is gone, so nobody reads what follows.
                Ok(false) => return,
                Err(Fault::Stop(e)) => Some(e),
                Err(Fault::Retry(last)) => {
                    let since = *unreadable_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= self.config.fetch_timeout {
                        Some(ReadError::Unreadable { last })
                    } else {
                        tracing::warn!(node = %id, error = %last, "reading the chain failed; retrying");
                        None
                    }
                }
            };
            if let Some(e) = stop {
                tracing::error!(node = %id, next, error = %e, "the chain reader stopped");
                let _ = tx.send(Err(e)).await;
                return;
            }
            // **An idle reader never sends, so the send cannot be what notices a consumer that is
            // gone.** Without this arm it would page the history for as long as the process lives.
            tokio::select! {
                _ = tokio::time::sleep(self.config.poll_interval) => {}
                _ = tx.closed() => return,
            }
        }
    }

    /// Every order newer than `cursor`, newest first from the RPC, returned sorted by sequence.
    ///
    /// **Paging stops at the cursor, or at the first slot older than an order below `next`.** A
    /// fresh start has no cursor, and every older slot was ordered before that order. **The stop
    /// waits for an older slot, not for the next entry**, because the RPC does not define the order
    /// within a slot: an order above `next` can be listed below one under it.
    async fn pass(&self, cursor: Option<Signature>, next: u64) -> Result<Pass, Fault> {
        let mut orders = Vec::new();
        let mut newest = None;
        let mut before = None;
        let mut stop_below: Option<u64> = None;
        'pages: loop {
            let page = self.rpc.get_signatures_for_address_with_config(&self.counter,
                GetConfirmedSignaturesForAddress2Config {
                    before,
                    until: cursor,
                    limit: Some(PAGE),
                    commitment: Some(CommitmentConfig::finalized()),
                }).await.map_err(|e| match (cursor, rpc_code(&e) == Some(JSON_RPC_SERVER_ERROR_FILTER_TRANSACTION_NOT_FOUND)) {
                    (Some(signature), true) => Fault::Stop(ReadError::LedgerGone { signature: signature.to_string() }),
                    _ => Fault::Retry(e.to_string()),
                })?;
            let Some(last) = page.last() else { break };
            before = Some(last.signature.parse::<Signature>().map_err(|e| Fault::Retry(e.to_string()))?);
            for entry in &page {
                // The listing is newest slot first, which the RPC does define.
                if stop_below.is_some_and(|slot| entry.slot < slot) { break 'pages; }
                let signature = entry.signature.parse::<Signature>().map_err(|e| Fault::Retry(e.to_string()))?;
                newest.get_or_insert(signature);
                // **A failed transaction is in the history too, and `parse_order` refuses it.** The
                // listing's own `err` would save a read, and a second guard on one condition leaves
                // each unpinned: sabotaging either one alone changes no test.
                if let Some(order) = self.order_at(&signature).await? {
                    if order.sequence < next {
                        stop_below.get_or_insert(entry.slot);
                        continue;
                    }
                    orders.push((order, signature));
                }
            }
            if page.len() < PAGE { break; }
        }
        // The RPC does not define the order within a slot. The counter does.
        orders.sort_by_key(|(o, _)| o.sequence);
        Ok(Pass { orders, newest })
    }

    async fn order_at(&self, signature: &Signature) -> Result<Option<Ordered>, Fault> {
        let config = RpcTransactionConfig {
            encoding: Some(UiTransactionEncoding::Base64),
            commitment: Some(CommitmentConfig::finalized()),
            max_supported_transaction_version: Some(0),
        };
        // **Two answers are final, and both mean "not an order".** A transaction of a version this
        // read does not ask for, and one that does not decode, stay so on every retry. Retrying
        // them would let a stranger's transaction stop every node at the fetch timeout. Our own
        // orders are legacy transactions, so only a faulty RPC skips one here; the next order then
        // reads as a gap and stops the reader, and until one is ordered the reader waits.
        let found = match self.rpc.get_transaction_with_config(signature, config).await {
            Ok(found) => found,
            Err(e) if rpc_code(&e) == Some(JSON_RPC_SERVER_ERROR_UNSUPPORTED_TRANSACTION_VERSION) => {
                tracing::warn!(node = %self.config.id, %signature, error = %e,
                    "a transaction naming the counter has a version this reader does not read; skipping it");
                return Ok(None);
            }
            Err(e) => return Err(Fault::Retry(format!("reading transaction {signature}: {e}"))),
        };
        let Some(decoded) = found.transaction.transaction.decode() else {
            tracing::warn!(node = %self.config.id, %signature,
                "a transaction naming the counter does not decode; skipping it");
            return Ok(None);
        };
        let meta = found.transaction.meta
            .ok_or_else(|| Fault::Retry(format!("transaction {signature} carries no status")))?;
        let return_data = match &meta.return_data {
            OptionSerializer::Some(data) => Some(data),
            _ => None,
        };
        let ordered = parse_order(&decoded, meta.err.is_some(), return_data, &self.counter);
        if ordered.is_none() {
            tracing::debug!(node = %self.config.id, %signature, "a transaction naming the counter is not an order");
        }
        Ok(ordered)
    }

    /// Deliver the pass's orders from `next` on, while they are consecutive. `Ok(false)` when the
    /// consumer has gone.
    async fn deliver(&self, pass: Pass, next: &mut u64, cursor: &mut Option<Signature>,
        gap_since: &mut Option<Instant>, tx: &mpsc::Sender<Result<Delivery, ReadError>>) -> Result<bool, Fault>
    {
        let from = *next;
        let mut orders = pass.orders.into_iter().skip_while(move |(o, _)| o.sequence < from).peekable();
        while let Some((order, signature)) = orders.next_if(|(o, _)| o.sequence == *next) {
            let delivery = self.delivery(&order, &signature).await?;
            if tx.send(Ok(delivery)).await.is_err() { return Ok(false); }
            *next += 1;
        }
        // **A later order with this one missing holds the cursor where it is**, so the next pass
        // lists the missing one again if it appears. It lists the ones delivered above again too,
        // and they fall below `next`.
        match orders.peek() {
            Some((later, _)) => {
                let since = *gap_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= self.config.fetch_timeout {
                    return Err(Fault::Stop(ReadError::Gap { expected: *next, found: later.sequence }));
                }
            }
            None => {
                *gap_since = None;
                if pass.newest.is_some() { *cursor = pass.newest; }
            }
        }
        Ok(true)
    }

    async fn delivery(&self, order: &Ordered, signature: &Signature) -> Result<Delivery, Fault> {
        let (sender, envelopes) = match self.config.members.id_of(&order.submitter) {
            Some(id) => (id.to_string(), self.fetch(order).await?),
            // §5A's ninth rule keeps a sender opaque, and nothing parses this one. The mediator's
            // deadline counts the sequence as it counts every sequence.
            None => {
                tracing::warn!(node = %self.config.id, seq = order.sequence, submitter = %order.submitter,
                    "an order signed by a key no member holds; delivering it empty");
                (order.submitter.to_string(), vec![])
            }
        };
        Ok(Delivery {
            message: SequencedMessage { sequence: order.sequence, sender, envelopes },
            cursor: Some(signature.to_string()),
        })
    }

    /// This node's leaf and the broadcast leaf, proven against the ordered root and merged into
    /// batch order. Retried until the fetch timeout, because the relay signed a receipt for the
    /// root and so must serve it. A delivery the root does not prove stops at once.
    async fn fetch(&self, order: &Ordered) -> Result<Vec<Envelope>, Fault> {
        let request = FetchRequest {
            root: order.root.0.to_vec(),
            member: self.config.id.clone(),
            signature: self.config.keypair.sign_message(&relay::fetch_message(&order.root, &self.config.id))
                .as_ref().to_vec(),
        };
        let deadline = Instant::now() + self.config.fetch_timeout;
        let unserved = |last: String| Fault::Stop(ReadError::Unserved { relay: self.config.relay_uri.clone(),
            sequence: order.sequence, root: order.root, last });
        // **The relay's own last answer, not the deadline's.** A call still in flight when the
        // deadline passes would otherwise replace every refusal before it with a silence.
        let mut last = "the relay did not answer".to_string();
        loop {
            match tokio::time::timeout_at(deadline, self.relay.clone().fetch(request.clone())).await {
                Ok(Ok(response)) => {
                    return self.proven(order, response.into_inner()).map_err(|reason| Fault::Stop(ReadError::Lied {
                        relay: self.config.relay_uri.clone(), sequence: order.sequence, root: order.root, reason }));
                }
                Ok(Err(status)) => last = status.to_string(),
                // The one place the deadline ends a fetch. A deadline that passes during the sleep
                // below ends the next call here, as soon as that call waits.
                Err(_) => return Err(unserved(last)),
            }
            tracing::warn!(node = %self.config.id, seq = order.sequence, root = %order.root, error = %last,
                "fetching an ordered batch failed; retrying");
            tokio::time::sleep(self.config.poll_interval).await;
        }
    }

    fn proven(&self, order: &Ordered, response: FetchResponse) -> Result<Vec<Envelope>, String> {
        let own = response.own.ok_or("the relay served no leaf for this node")?;
        let broadcast = response.broadcast.ok_or("the relay served no broadcast leaf")?;
        let own = relay::leaf_from_wire(own).map_err(|e| e.to_string())?;
        let broadcast = relay::leaf_from_wire(broadcast).map_err(|e| e.to_string())?;
        let own = batch::verify(&order.root, &self.members, &self.config.id, &own)
            .map_err(|e| format!("this node's leaf: {e}"))?;
        let broadcasts = batch::verify(&order.root, &self.members, BROADCAST, &broadcast)
            .map_err(|e| format!("the broadcast leaf: {e}"))?;
        let merged = batch::interleave(&own, &broadcasts).map_err(|e| e.to_string())?;
        Ok(merged.into_iter().map(|d| Envelope { recipients: d.recipients, payload: d.payload }).collect())
    }
}

/// The JSON-RPC error code a server answered with, if the failure was one.
fn rpc_code(e: &ClientError) -> Option<i64> {
    match e.kind() {
        ClientErrorKind::RpcError(RpcError::RpcResponseError { code, .. }) => Some(*code),
        _ => None,
    }
}
```

- [ ] **Write the offline tests.** Replace `crates/altcanton-chain/tests/reader_offline.rs` whole. One
  parse test per check, a positive case in the submitter's own two-instruction shape, the three
  configuration refusals, and one unreachable-chain test per path that reaches the stop: a live start
  fails inside `read`, and a resumed start fails on the stream.

```rust
//! The chain reader's parse and its refusals, with no validator and no relay.
//!
//! **One parse test per check.** A stranger's transaction that names the counter is in the
//! history like any other, and each check is what keeps one shape of it from forging a sequence.

use altcanton_chain::reader::{self, parse_order, Ordered, ReadError, ReaderConfig, Start};
use altcanton_chain::relay::MemberKeys;
use altcanton_chain::solana::{self, counter_address};
use altcanton_chain::Delivery;
use altcanton_validation::Hash;
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use solana_transaction::Transaction;
use solana_transaction_status_client_types::{UiReturnDataEncoding, UiTransactionReturnData};
use std::time::{Duration, Instant};

const ROOT: Hash = Hash([7; 32]);

fn return_data(program_id: &str, sequence: u64) -> UiTransactionReturnData {
    use base64::Engine;
    UiTransactionReturnData { program_id: program_id.into(),
        data: (base64::engine::general_purpose::STANDARD.encode(sequence.to_le_bytes()), UiReturnDataEncoding::Base64) }
}

fn ours(sequence: u64) -> UiTransactionReturnData { return_data(altcanton_chain::ORDERING_PROGRAM_ID, sequence) }

/// The submitter's own shape: the relay's receipt, then `order`, with the submitter paying.
fn transaction(submitter: &Address, relay: &Address, order: Instruction) -> VersionedTransaction {
    let receipt = solana::receipt_instruction(relay, &[3; 64], &Signature::from([5; 64]));
    VersionedTransaction::from(Transaction::new_unsigned(Message::new(&[receipt, order], Some(submitter))))
}

#[test]
fn an_order_parses_to_its_sequence_root_and_submitter() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let tx = transaction(&submitter, &relay, solana::order_instruction(&submitter, &relay, &ROOT));
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)),
        Some(Ordered { sequence: 258, root: ROOT, submitter }));
}

#[test]
fn a_failed_order_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let tx = transaction(&submitter, &relay, solana::order_instruction(&submitter, &relay, &ROOT));
    assert_eq!(parse_order(&tx, true, Some(&ours(258)), &counter_address(&relay)), None);
}

#[test]
fn the_same_bytes_sent_to_another_program_are_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT);
    order.program_id = Address::new_unique();
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// `initialize`'s discriminator followed by 32 bytes has `order`'s length, so only the
/// discriminator check refuses it.
#[test]
fn another_instruction_of_the_ordering_program_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT);
    order.data[..8].copy_from_slice(&solana::discriminator("initialize"));
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

#[test]
fn an_order_whose_data_is_not_forty_bytes_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT);
    order.data.push(0);
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// Another relay's counter mentions this one as a spare account, which is how the transaction
/// reaches this counter's history at all.
#[test]
fn an_order_against_another_counter_is_not_an_order() {
    let (submitter, relay, other) = (Address::new_unique(), Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &other, &ROOT);
    order.accounts.push(AccountMeta::new_readonly(counter_address(&relay), false));
    let tx = transaction(&submitter, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// The payer signs, and the account in the submitter's place does not.
#[test]
fn an_order_whose_submitter_did_not_sign_is_not_an_order() {
    let (submitter, relay, payer) = (Address::new_unique(), Address::new_unique(), Address::new_unique());
    let mut order = solana::order_instruction(&submitter, &relay, &ROOT);
    order.accounts[0].is_signer = false;
    let tx = transaction(&payer, &relay, order);
    assert_eq!(parse_order(&tx, false, Some(&ours(258)), &counter_address(&relay)), None);
}

/// Every other fixture has the submitter pay the fee, so the submitter sits at key 0 there. Here a
/// second signer pays, and the order still names the account in the submitter's place.
#[test]
fn an_order_paid_for_by_another_signer_is_attributed_to_its_submitter() {
    let (submitter, relay, payer) = (Address::new_unique(), Address::new_unique(), Address::new_unique());
    let tx = transaction(&payer, &relay, solana::order_instruction(&submitter, &relay, &ROOT));
    assert_eq!(tx.message.static_account_keys()[0], payer, "the payer is the first key");
    assert_eq!(parse_order(&tx, false, Some(&ours(7)), &counter_address(&relay)),
        Some(Ordered { sequence: 7, root: ROOT, submitter }));
}

#[test]
fn an_order_without_the_ordering_programs_return_data_is_not_an_order() {
    let (submitter, relay) = (Address::new_unique(), Address::new_unique());
    let tx = transaction(&submitter, &relay, solana::order_instruction(&submitter, &relay, &ROOT));
    let counter = counter_address(&relay);
    assert_eq!(parse_order(&tx, false, None, &counter), None);
    let theirs = return_data(&Address::new_unique().to_string(), 258);
    assert_eq!(parse_order(&tx, false, Some(&theirs), &counter), None);
}

/// The synchronizer's subscription carries no signature, so its messages reach the apply loop
/// with no cursor, and the store then holds none.
#[test]
fn a_sequenced_message_becomes_a_delivery_with_no_cursor() {
    let message = altcanton_proto::SequencedMessage { sequence: 3, sender: "p1".into(), envelopes: vec![] };
    assert_eq!(Delivery::from(message.clone()), Delivery { message, cursor: None });
}

/// Nothing listens at this address.
const NOWHERE: &str = "http://127.0.0.1:9";

fn config(id: &str, keypair: Keypair, keys: MemberKeys, relay_uri: &str) -> ReaderConfig {
    ReaderConfig { id: id.into(), keypair, relay_key: Address::new_unique(), members: keys,
        relay_uri: relay_uri.into(), rpc_url: NOWHERE.into(), poll_interval: Duration::from_millis(50),
        fetch_timeout: Duration::from_millis(300) }
}

#[tokio::test]
async fn a_reader_whose_id_the_map_does_not_name_is_refused() {
    let keys = MemberKeys::new([("p2", Keypair::new().pubkey())]).unwrap();
    let err = reader::read(config("p1", Keypair::new(), keys, NOWHERE), Start::Live).await.err().unwrap();
    assert!(matches!(&err, ReadError::Config(m) if m.contains("does not name p1")), "{err}");
}

#[tokio::test]
async fn a_reader_whose_keypair_is_not_its_ids_key_is_refused() {
    let keys = MemberKeys::new([("p1", Keypair::new().pubkey())]).unwrap();
    let err = reader::read(config("p1", Keypair::new(), keys, NOWHERE), Start::Live).await.err().unwrap();
    assert!(matches!(&err, ReadError::Config(m) if m.contains("not this keypair's")), "{err}");
}

#[tokio::test]
async fn a_relay_uri_that_does_not_parse_is_refused() {
    let key = Keypair::new();
    let keys = MemberKeys::new([("p1", key.pubkey())]).unwrap();
    let err = reader::read(config("p1", key, keys, "not a uri"), Start::Live).await.err().unwrap();
    assert!(matches!(&err, ReadError::Config(m) if m.contains("--relay not a uri")), "{err}");
}

/// A live start reads the counter before it returns, and an unreachable chain fails that read
/// once the fetch timeout has passed.
#[tokio::test]
async fn a_live_start_on_an_unreachable_chain_stops_at_the_fetch_timeout() {
    let key = Keypair::new();
    let keys = MemberKeys::new([("p1", key.pubkey())]).unwrap();
    let started = Instant::now();
    // The outer timeout turns a start that retries for ever into a failure instead of a hang.
    let err = tokio::time::timeout(Duration::from_secs(5), reader::read(config("p1", key, keys, NOWHERE), Start::Live))
        .await.expect("the fetch timeout must bound a live start on an unreachable chain").err().unwrap();
    assert!(matches!(err, ReadError::Unreadable { .. }), "{err}");
    assert!(started.elapsed() >= Duration::from_millis(250), "it retried for {:?}", started.elapsed());
}

/// A resumed start reads nothing before it returns, so the same fault arrives on the stream.
#[tokio::test]
async fn a_resumed_start_on_an_unreachable_chain_ends_its_stream_at_the_fetch_timeout() {
    use tokio_stream::StreamExt;
    let key = Keypair::new();
    let keys = MemberKeys::new([("p1", key.pubkey())]).unwrap();
    let start = Start::After { next: 4, signature: Signature::from([9; 64]) };
    let started = Instant::now();
    let mut stream = reader::read(config("p1", key, keys, NOWHERE), start).await.unwrap();
    let first = tokio::time::timeout(Duration::from_secs(5), stream.next()).await
        .expect("the fetch timeout must bound an unreachable chain").unwrap();
    assert!(matches!(first, Err(ReadError::Unreadable { .. })), "{first:?}");
    assert!(started.elapsed() >= Duration::from_millis(250), "it retried for {:?}", started.elapsed());
    assert!(stream.next().await.is_none(), "a stop ends the stream");
}
```

- [ ] **Run them, watch them pass.**
  `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-chain --test reader_offline`
  Expected: `test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`.

- [ ] **Write the validator tests.** Create `crates/altcanton-chain/tests/chain_reader.rs`. Task 4
  replaces its `use` block and appends the adversarial relay.

```rust
//! The chain reader against a real `solana-test-validator` and a real relay.
//!
//! **Every test here is `#[ignore]`d, and the validator group runs them with `--ignored`**, as
//! `solana_orderer.rs`'s are. Each test isolates itself with a fresh relay key, so each reads a
//! counter that starts at 0.

mod common;

use altcanton_chain::reader::{self, ReadError, ReaderConfig, Start};
use altcanton_chain::relay::{self, MemberKeys};
use altcanton_chain::solana::{self, counter_address, SolanaOrderer, Timing};
use altcanton_chain::{Delivery, Orderer};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::{Relay, RelayServer};
use altcanton_proto::Envelope;
use altcanton_sync::RelayService;
use altcanton_validation::Hash;
use common::{fund, rpc, validator};
use solana_client::rpc_client::GetConfirmedSignaturesForAddress2Config;
use solana_client::rpc_config::RpcSendTransactionConfig;
use solana_commitment_config::CommitmentConfig;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_stream::StreamExt;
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
async fn net() -> Net { net_with(true).await }

/// The same network, with the counter created only when `initialized` says so.
async fn net_with(initialized: bool) -> Net {
    let v = validator().await;
    let (relay, p1, p2) = (Arc::new(Keypair::new()), Keypair::new(), Keypair::new());
    let (r, a, b) = (relay.pubkey(), p1.pubkey(), p2.pubkey());
    tokio::join!(fund(v, &r), fund(v, &a), fund(v, &b));
    if initialized {
        solana::initialize(&rpc(v), &relay).await.unwrap();
    }
    let keys = MemberKeys::new([("p1", p1.pubkey()), ("p2", p2.pubkey())]).unwrap();
    let dir = std::env::temp_dir().join(format!("altcanton-relay-{}", relay.pubkey()));
    std::fs::create_dir(&dir).unwrap();
    let relay_url = serve(RelayService::new(relay.clone(), keys.clone(), dir.clone())).await;
    Net { relay, p1, p2, keys, relay_url, dir }
}

const TIMING: Timing = Timing { finality_timeout: Duration::from_secs(60), poll_interval: Duration::from_millis(50) };
/// The design's seventh group, this repository's sixth, passes `--poll-interval-ms 50`.
const POLL: Duration = Duration::from_millis(50);
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);

async fn orderer(net: &Net, id: &str, key: &Keypair) -> SolanaOrderer {
    SolanaOrderer::new(id.to_string(), key.insecure_clone(), net.relay.pubkey(), net.keys.clone(),
        RelayClient::connect(net.relay_url.clone()).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(validator().await.rpc_url.clone()), TIMING).unwrap()
}

fn config(net: &Net, id: &str, key: &Keypair, relay_url: &str) -> ReaderConfig {
    ReaderConfig { id: id.into(), keypair: key.insecure_clone(), relay_key: net.relay.pubkey(),
        members: net.keys.clone(), relay_uri: relay_url.into(), rpc_url: String::new(),
        poll_interval: POLL, fetch_timeout: FETCH_TIMEOUT }
}

type Deliveries = tokio_stream::wrappers::ReceiverStream<Result<Delivery, ReadError>>;

async fn reading(net: &Net, id: &str, key: &Keypair, start: Start) -> Deliveries {
    let mut config = config(net, id, key, &net.relay_url);
    config.rpc_url = validator().await.rpc_url.clone();
    reader::read(config, start).await.unwrap()
}

/// The next item, within a bound that turns a reader that stalls into a failure.
async fn item(stream: &mut Deliveries) -> Result<Delivery, ReadError> {
    tokio::time::timeout(Duration::from_secs(30), stream.next()).await
        .expect("the reader delivered nothing within 30 s").expect("the reader's stream ended")
}

async fn delivery(stream: &mut Deliveries) -> Delivery { item(stream).await.unwrap() }

fn to(recipients: &[&str], payload: &str) -> Envelope {
    Envelope::to(recipients.iter().map(|r| r.to_string()).collect(), payload.as_bytes().to_vec())
}

fn all(payload: &str) -> Envelope { Envelope::broadcast(payload.as_bytes().to_vec()) }

fn payloads(d: &Delivery) -> Vec<String> {
    d.message.envelopes.iter().map(|e| String::from_utf8(e.payload.clone()).unwrap()).collect()
}

/// Three batches from two members. Every member sees every sequence, carrying its own envelopes
/// and the broadcasts in batch order, exactly as the in-memory sequencer delivers them. `p1` is
/// addressed nothing in the second batch, so its delivery is empty.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_live_reader_delivers_every_order_in_counter_order() {
    let net = net().await;
    let mut r1 = reading(&net, "p1", &net.p1, Start::Live).await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let (o1, o2) = (orderer(&net, "p1", &net.p1).await, orderer(&net, "p2", &net.p2).await);
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "a to p2"), all("a to all")]).await.unwrap(), 0);
    assert_eq!(o2.submit("p2".into(), vec![to(&["p2"], "b to p2")]).await.unwrap(), 1);
    assert_eq!(o1.submit("p1".into(), vec![to(&["p1", "p2"], "c to both"), all("c to all"), to(&["p2"], "c to p2")])
        .await.unwrap(), 2);

    let seen: Vec<Delivery> = vec![delivery(&mut r1).await, delivery(&mut r1).await, delivery(&mut r1).await];
    assert_eq!(seen.iter().map(|d| d.message.sequence).collect::<Vec<_>>(), vec![0, 1, 2]);
    assert_eq!(seen.iter().map(|d| d.message.sender.as_str()).collect::<Vec<_>>(), vec!["p1", "p2", "p1"]);
    assert_eq!(payloads(&seen[0]), vec!["a to all"]);
    assert!(seen[1].message.envelopes.is_empty(), "p1 was addressed nothing at sequence 1");
    assert_eq!(payloads(&seen[2]), vec!["c to both", "c to all"]);
    assert_eq!(seen[2].message.envelopes[0].recipients, vec!["p1".to_string(), "p2".to_string()]);

    let theirs: Vec<Delivery> = vec![delivery(&mut r2).await, delivery(&mut r2).await, delivery(&mut r2).await];
    assert_eq!(payloads(&theirs[0]), vec!["a to p2", "a to all"]);
    assert_eq!(payloads(&theirs[1]), vec!["b to p2"]);
    assert_eq!(payloads(&theirs[2]), vec!["c to both", "c to all", "c to p2"]);

    // Each delivery names the transaction that ordered it, and both readers name the same one.
    for (mine, other) in seen.iter().zip(&theirs) {
        let cursor = mine.cursor.as_deref().expect("a chain delivery carries its cursor");
        cursor.parse::<Signature>().expect("the cursor is a signature");
        assert_eq!(mine.cursor, other.cursor);
    }
    assert_ne!(seen[0].cursor, seen[1].cursor);
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_live_reader_starts_at_the_counter_and_skips_what_came_before() {
    let net = net().await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![all("before")]).await.unwrap(), 0);
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    assert_eq!(o1.submit("p1".into(), vec![all("after")]).await.unwrap(), 1);
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, payloads(&first)), (1, vec!["after".to_string()]));
}

/// A counter that does not exist yet reads as 0, which is what `initialize` writes. 3.3 may start
/// a participant before the synchronizer creates the counter, and it must then read from 0.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_live_reader_started_before_initialize_reads_from_zero() {
    let net = net_with(false).await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    solana::initialize(&rpc(validator().await), &net.relay).await.unwrap();
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "first")]).await.unwrap(), 0);
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, payloads(&first)), (0, vec!["first".to_string()]));
}

/// A restarted participant resumes after the signature stored beside its watermark, and gets
/// exactly the sequences after it, each carrying the cursor the first reader saw.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_resumed_reader_replays_from_its_cursor_without_a_gap() {
    let net = net().await;
    let mut first = reading(&net, "p2", &net.p2, Start::Live).await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    for n in 0..3 {
        assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], &format!("n{n}"))]).await.unwrap(), n);
    }
    let seen = [delivery(&mut first).await, delivery(&mut first).await, delivery(&mut first).await];
    let signature = seen[0].cursor.as_deref().unwrap().parse().unwrap();
    let mut resumed = reading(&net, "p2", &net.p2, Start::After { next: 1, signature }).await;
    assert_eq!(delivery(&mut resumed).await, seen[1]);
    assert_eq!(delivery(&mut resumed).await, seen[2]);
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "n3")]).await.unwrap(), 3);
    assert_eq!(delivery(&mut resumed).await.message.sequence, 3);
}

/// The slot each delivery's transaction landed in.
async fn slots(deliveries: &[Delivery]) -> Vec<u64> {
    let client = rpc(validator().await);
    let mut out = Vec::new();
    for d in deliveries {
        let signature: Signature = d.cursor.as_deref().unwrap().parse().unwrap();
        let config = solana_client::rpc_config::RpcTransactionConfig {
            encoding: None, commitment: Some(CommitmentConfig::finalized()), max_supported_transaction_version: Some(0) };
        out.push(client.get_transaction_with_config(&signature, config).await.unwrap().slot);
    }
    out
}

/// The RPC does not define the order within a slot. Orders submitted at once share slots, and the
/// reader delivers them in counter order; a reader resumed after any of them gets exactly the rest.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn orders_that_share_a_slot_arrive_in_counter_order_and_resume_from_any_of_them() {
    let net = net().await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let (o1, o2) = (orderer(&net, "p1", &net.p1).await, orderer(&net, "p2", &net.p2).await);
    let batch = |n: u32| vec![to(&["p2"], &format!("n{n}"))];
    let (a, b, c, d, e, f) = tokio::join!(o1.submit("p1".into(), batch(0)), o2.submit("p2".into(), batch(1)),
        o1.submit("p1".into(), batch(2)), o2.submit("p2".into(), batch(3)), o1.submit("p1".into(), batch(4)),
        o2.submit("p2".into(), batch(5)));
    for r in [a, b, c, d, e, f] { r.unwrap(); }
    let mut seen = Vec::new();
    for _ in 0..6 { seen.push(delivery(&mut r2).await); }
    assert_eq!(seen.iter().map(|d| d.message.sequence).collect::<Vec<_>>(), vec![0, 1, 2, 3, 4, 5]);

    let slots = slots(&seen).await;
    let shared: Vec<usize> = (1..6).filter(|&i| slots[i] == slots[i - 1]).collect();
    eprintln!("MEASURED slots of six concurrent orders: {slots:?}");
    assert!(!shared.is_empty(), "no two orders shared a slot ({slots:?}), so this run measured nothing");
    for i in shared {
        // `seen[i - 1]` shares its slot with `seen[i]`, and a resume after it must still get `seen[i]`.
        let signature = seen[i - 1].cursor.as_deref().unwrap().parse().unwrap();
        let mut resumed = reading(&net, "p2", &net.p2, Start::After { next: i as u64, signature }).await;
        for expected in &seen[i..] {
            assert_eq!(&delivery(&mut resumed).await, expected, "resumed after sequence {}", i - 1);
        }
    }
}

/// Send `instructions` signed by `payer`, preflight skipped, and wait for finalized.
async fn send_raw(payer: &Keypair, instructions: &[Instruction]) -> Signature {
    let client = rpc(validator().await);
    let blockhash = client.get_latest_blockhash_with_commitment(CommitmentConfig::finalized()).await.unwrap().0;
    let tx = Transaction::new(&[payer], Message::new(instructions, Some(&payer.pubkey())), blockhash);
    let config = RpcSendTransactionConfig { skip_preflight: true, ..RpcSendTransactionConfig::default() };
    let signature = client.send_transaction_with_config(&tx, config).await.unwrap();
    let started = std::time::Instant::now();
    loop {
        let status = client.get_signature_statuses(&[signature]).await.unwrap().value[0].clone();
        if status.is_some_and(|s| s.satisfies_commitment(CommitmentConfig::finalized())) { return signature; }
        assert!(started.elapsed() < Duration::from_secs(30), "{signature} did not finalize in 30 s");
        tokio::time::sleep(POLL).await;
    }
}

/// An order with the relay's genuine receipt, sent by hand. `Relay.Store` would refuse a stranger,
/// and an order needs no store to take a sequence.
fn order_with_receipt(relay: &Keypair, submitter: &solana_address::Address, root: &Hash) -> Vec<Instruction> {
    let receipt = relay::receipt_message(root, submitter);
    let signature = relay.sign_message(&receipt);
    vec![solana::receipt_instruction(&relay.pubkey(), &receipt, &signature),
        solana::order_instruction(submitter, &relay.pubkey(), root)]
}

/// §5A's ninth rule keeps a sender opaque: an order signed by a key no member holds is delivered
/// with no envelopes, under that key. The relay is never asked, and a fetch would fail here,
/// because no batch sits under this root.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_by_a_key_no_member_holds_is_delivered_empty_under_that_key() {
    let net = net().await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let stranger = Keypair::new();
    fund(validator().await, &stranger.pubkey()).await;
    send_raw(&stranger, &order_with_receipt(&net.relay, &stranger.pubkey(), &Hash([4; 32]))).await;
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, first.message.sender.as_str()), (0, stranger.pubkey().to_string().as_str()));
    assert!(first.message.envelopes.is_empty());
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "after")]).await.unwrap(), 1);
    assert_eq!(payloads(&delivery(&mut r2).await), vec!["after"]);
}

/// Every signature in the counter's history at finalized.
async fn history(net: &Net) -> Vec<String> {
    rpc(validator().await).get_signatures_for_address_with_config(&counter_address(&net.relay.pubkey()),
        GetConfirmedSignaturesForAddress2Config { commitment: Some(CommitmentConfig::finalized()),
            ..GetConfirmedSignaturesForAddress2Config::default() })
        .await.unwrap().into_iter().map(|s| s.signature).collect()
}

/// A transfer of one lamport from `p1` to `p2` that lists the counter as a spare account, which
/// puts it in the counter's history. It returns once the transfer is there.
async fn transfer_naming_the_counter(net: &Net) -> Signature {
    let mut data = 2u32.to_le_bytes().to_vec();
    data.extend_from_slice(&1u64.to_le_bytes());
    let transfer = Instruction { program_id: solana_sdk_ids::system_program::ID, data, accounts: vec![
        AccountMeta::new(net.p1.pubkey(), true), AccountMeta::new(net.p2.pubkey(), false),
        AccountMeta::new_readonly(counter_address(&net.relay.pubkey()), false)] };
    let signature = send_raw(&net.p1, &[transfer]).await;
    assert!(history(net).await.contains(&signature.to_string()), "the transfer must be in the counter's history");
    signature
}

/// A transfer that lists the counter as a spare account lands in the counter's history, and it is
/// not an order. The reader skips it, and the sequences on either side stay consecutive.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_transaction_that_names_the_counter_and_is_not_an_order_is_skipped() {
    let net = net().await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "before")]).await.unwrap(), 0);
    transfer_naming_the_counter(&net).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "after")]).await.unwrap(), 1);
    assert_eq!(payloads(&delivery(&mut r2).await), vec!["before"]);
    let second = delivery(&mut r2).await;
    assert_eq!((second.message.sequence, payloads(&second)), (1, vec!["after".to_string()]));
}

/// An order with no receipt fails on chain and stays in the history. It assigned nothing.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_failed_order_in_the_history_is_skipped() {
    let net = net().await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let failed = send_raw(&net.p1, &[solana::order_instruction(&net.p1.pubkey(), &net.relay.pubkey(), &Hash([4; 32]))])
        .await;
    assert!(history(&net).await.contains(&failed.to_string()), "the failed order must be in the counter's history");
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "first")]).await.unwrap(), 0);
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, payloads(&first)), (0, vec!["first".to_string()]));
}

/// The counter's `next` at a commitment level.
async fn counter_at(net: &Net, commitment: CommitmentConfig) -> u64 {
    let account = rpc(validator().await).get_account_with_commitment(&counter_address(&net.relay.pubkey()), commitment)
        .await.unwrap().value.unwrap();
    u64::from_le_bytes(account.data[40..48].try_into().unwrap())
}

/// The design's commitment rule: an order the cluster has confirmed and not finalized is not
/// delivered. **The finalized counter pins it, not a timer**: it only grows, so if it already
/// counts the order when the delivery arrives, the delivery waited for finality.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_confirmed_order_is_not_delivered_before_it_is_finalized() {
    let net = net().await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    let submit = tokio::spawn(async move { o1.submit("p1".into(), vec![to(&["p2"], "x")]).await });
    while counter_at(&net, CommitmentConfig::confirmed()).await == 0 { tokio::time::sleep(Duration::from_millis(10)).await; }
    assert_eq!(counter_at(&net, CommitmentConfig::finalized()).await, 0,
        "the order was final by the time it was confirmed, so this run measured nothing");
    let first = delivery(&mut r2).await;
    let finalized = counter_at(&net, CommitmentConfig::finalized()).await;
    assert_eq!(first.message.sequence, 0);
    assert!(finalized >= 1, "sequence 0 arrived while the finalized counter read {finalized}");
    assert_eq!(submit.await.unwrap().unwrap(), 0);
}

/// A validator whose ledger was reset no longer holds the signature a participant stopped at.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_cursor_the_ledger_does_not_hold_stops_the_reader() {
    let net = net().await;
    let gone = Signature::from([7; 64]);
    let mut r2 = reading(&net, "p2", &net.p2, Start::After { next: 3, signature: gone }).await;
    let err = item(&mut r2).await.unwrap_err();
    assert!(matches!(&err, ReadError::LedgerGone { signature } if *signature == gone.to_string()), "{err}");
    assert!(r2.next().await.is_none(), "a stop ends the stream");
}

/// What the RPC proxy changes. Each field is read on every call, so a test can change one while a
/// reader runs.
#[derive(Default)]
struct Tamper {
    /// The `getSignaturesForAddress` calls seen.
    listings: AtomicUsize,
    /// Signatures removed from every listing.
    hidden: Mutex<Vec<String>>,
    /// A signature moved to the top of its slot in every listing, which the RPC's undefined order
    /// within a slot permits.
    lead: Mutex<Option<String>>,
    /// Signatures whose `getTransaction` answers a transaction that does not decode.
    garbled: Mutex<Vec<String>>,
    /// Signatures whose `getTransaction` answers error -32015, a version the read did not ask for.
    unsupported: Mutex<Vec<String>>,
    /// While set, every `getSignaturesForAddress` answers a server error.
    down: AtomicBool,
    /// The listings refused while `down` was set.
    refused: AtomicUsize,
}

/// A plain HTTP/1.1 proxy in front of the validator's RPC port, which applies `tamper` to the calls
/// it names and forwards every other call untouched.
async fn rpc_proxy(target: String, tamper: Arc<Tamper>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let http = reqwest::Client::new();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (target, http, tamper) = (target.clone(), http.clone(), tamper.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                loop {
                    let Some(end) = read_request(&mut socket, &mut buf).await else { return };
                    let request: Vec<u8> = buf.drain(..end).collect();
                    let split = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    let json: serde_json::Value = serde_json::from_slice(&request[split..]).unwrap();
                    let method = json["method"].as_str().unwrap_or("").to_string();
                    let signature = json["params"][0].as_str().unwrap_or("").to_string();
                    let error = |code: i64, message: &str| serde_json::to_vec(&serde_json::json!(
                        {"jsonrpc": "2.0", "id": json["id"], "error": {"code": code, "message": message}})).unwrap();
                    let listing = method == "getSignaturesForAddress";
                    if listing { tamper.listings.fetch_add(1, Ordering::SeqCst); }
                    let answer = if listing && tamper.down.load(Ordering::SeqCst) {
                        tamper.refused.fetch_add(1, Ordering::SeqCst);
                        error(-32000, "the proxy is down")
                    } else if method == "getTransaction" && tamper.unsupported.lock().unwrap().contains(&signature) {
                        error(-32015, "Transaction version (1) is not supported by the requesting client")
                    } else {
                        let answer = http.post(&target).header("content-type", "application/json")
                            .body(request[split..].to_vec()).send().await.unwrap().bytes().await.unwrap().to_vec();
                        let mut value: serde_json::Value = serde_json::from_slice(&answer).unwrap();
                        if listing && let Some(entries) = value["result"].as_array_mut() {
                            let hidden = tamper.hidden.lock().unwrap().clone();
                            entries.retain(|e| !hidden.iter().any(|h| e["signature"] == h.as_str()));
                            let lead = tamper.lead.lock().unwrap().clone();
                            if let Some(i) = lead.and_then(|l| entries.iter().position(|e| e["signature"] == l.as_str())) {
                                let slot = entries[i]["slot"].clone();
                                let top = entries.iter().position(|e| e["slot"] == slot).unwrap();
                                let moved = entries.remove(i);
                                entries.insert(top, moved);
                            }
                        }
                        if method == "getTransaction" && tamper.garbled.lock().unwrap().contains(&signature) {
                            value["result"]["transaction"][0] = serde_json::Value::from("!! not base64 !!");
                        }
                        serde_json::to_vec(&value).unwrap()
                    };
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

/// `--poll-interval-ms` sets how often the reader pages the history. An idle reader at 200 ms pages
/// it about ten times in two seconds; one with no interval would page it hundreds of times.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_idle_reader_pages_the_history_once_per_poll_interval() {
    let net = net().await;
    let tamper = Arc::new(Tamper::default());
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper.clone()).await;
    config.poll_interval = Duration::from_millis(200);
    let _r2 = reader::read(config, Start::Live).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let n = tamper.listings.load(Ordering::SeqCst);
    eprintln!("MEASURED history pages in 2 s at a 200 ms interval: {n}");
    assert!((5..=11).contains(&n), "{n} pages in 2 s at a 200 ms interval");
}

/// The apply loop drops its stream when it stops. An idle reader never sends, so only the closed
/// channel tells it, and it must then stop paging rather than outlive every consumer.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_reader_whose_stream_is_dropped_stops_paging() {
    let net = net().await;
    let tamper = Arc::new(Tamper::default());
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper.clone()).await;
    let r2 = reader::read(config, Start::Live).await.unwrap();
    // The reader pages through the proxy before the drop, or this test would measure nothing.
    while tamper.listings.load(Ordering::SeqCst) == 0 { tokio::time::sleep(POLL).await; }
    drop(r2);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let then = tamper.listings.load(Ordering::SeqCst);
    // Twenty polls' worth at 50 ms.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(tamper.listings.load(Ordering::SeqCst), then, "the reader kept paging after its stream was dropped");
}

/// Two orders from `p1`, each final before the next is sent, and a reader of `p2`'s that resumes
/// after `initialize` through a proxy hiding order 0. It returns the reader and the proxy's tamper.
async fn a_reader_missing_order_zero(net: &Net) -> (Deliveries, Arc<Tamper>) {
    let o1 = orderer(net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "hidden")]).await.unwrap(), 0);
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "seen")]).await.unwrap(), 1);
    // Newest first, and each order finalized before the next was sent, so they sit in this order.
    let listed = history(net).await;
    assert_eq!(listed.len(), 3, "initialize and two orders: {listed:?}");
    let (order0, initialize) = (listed[1].clone(), listed[2].parse().unwrap());
    let tamper = Arc::new(Tamper { hidden: Mutex::new(vec![order0]), ..Tamper::default() });
    let mut config = config(net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper.clone()).await;
    (reader::read(config, Start::After { next: 0, signature: initialize }).await.unwrap(), tamper)
}

/// A history that hides an order is a history that lies, and the counter proves it: a later
/// sequence is there and an earlier one is not. The reader waits the fetch timeout for the order to
/// appear, then stops, rather than skipping it or waiting for ever.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_history_that_hides_an_order_stops_the_reader_with_a_gap() {
    let net = net().await;
    let (mut r2, _) = a_reader_missing_order_zero(&net).await;
    let started = std::time::Instant::now();
    let err = item(&mut r2).await.unwrap_err();
    assert!(matches!(err, ReadError::Gap { expected: 0, found: 1 }), "{err}");
    assert!(started.elapsed() >= FETCH_TIMEOUT - POLL, "the gap stopped the reader after {:?}", started.elapsed());
}

/// A gap the history closes within the fetch timeout is waited out. The cursor stays before the
/// gap, so the next pass lists the missing order, and both orders are delivered in counter order.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_history_that_hides_an_order_briefly_still_delivers_it() {
    let net = net().await;
    let (mut r2, tamper) = a_reader_missing_order_zero(&net).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    tamper.hidden.lock().unwrap().clear();
    let (first, second) = (delivery(&mut r2).await, delivery(&mut r2).await);
    assert_eq!((first.message.sequence, payloads(&first)), (0, vec!["hidden".to_string()]));
    assert_eq!((second.message.sequence, payloads(&second)), (1, vec!["seen".to_string()]));
}

/// The RPC does not define the order within a slot, so a listing may put an order below `next`
/// above one at `next` in the same slot. Six orders submitted at once share a slot, and a seventh
/// lands in a later one. The proxy moves the order just below `next` to the top of its slot.
///
/// **The later order is what makes the paging stop matter.** A stop at the first entry below `next`
/// collects the seventh order, breaks on the moved one, and never reaches the order at `next`. The
/// seventh then reads as a gap, which holds the cursor, so every pass breaks the same way and the
/// reader stops with `Gap`. The slot-bound stop reads the rest of the slot and delivers them all.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_slot_listed_out_of_counter_order_still_delivers_every_order() {
    let net = net().await;
    let mut live = reading(&net, "p2", &net.p2, Start::Live).await;
    let (o1, o2) = (orderer(&net, "p1", &net.p1).await, orderer(&net, "p2", &net.p2).await);
    let batch = |n: u32| vec![to(&["p2"], &format!("n{n}"))];
    let (a, b, c, d, e, f) = tokio::join!(o1.submit("p1".into(), batch(0)), o2.submit("p2".into(), batch(1)),
        o1.submit("p1".into(), batch(2)), o2.submit("p2".into(), batch(3)), o1.submit("p1".into(), batch(4)),
        o2.submit("p2".into(), batch(5)));
    for r in [a, b, c, d, e, f] { r.unwrap(); }
    assert_eq!(o1.submit("p1".into(), batch(6)).await.unwrap(), 6);
    let mut seen = Vec::new();
    for _ in 0..7 { seen.push(delivery(&mut live).await); }
    let slots = slots(&seen).await;
    let i = (1..6).find(|&i| slots[i] == slots[i - 1])
        .unwrap_or_else(|| panic!("no two of six orders shared a slot ({slots:?}), so this run measured nothing"));
    assert!(slots[6] > slots[i], "the seventh order shares the slot ({slots:?}), so this run measured nothing");
    // The reader resumes after the order before the moved one, or after `initialize`.
    let after = match i {
        1 => history(&net).await.last().unwrap().clone(),
        _ => seen[i - 2].cursor.clone().unwrap(),
    };
    let tamper = Arc::new(Tamper { lead: Mutex::new(seen[i - 1].cursor.clone()), ..Tamper::default() });
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper).await;
    let mut resumed = reader::read(config, Start::After { next: i as u64, signature: after.parse().unwrap() })
        .await.unwrap();
    for expected in &seen[i..] {
        assert_eq!(&delivery(&mut resumed).await, expected, "resumed at sequence {i}");
    }
}

/// A transaction naming the counter that the RPC cannot return as one of ours is not an order, on
/// every read. The reader skips it rather than retrying until the fetch timeout stops every node.
/// The proxy makes one stranger's transaction undecodable and answers -32015 for another.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_transaction_the_rpc_cannot_return_as_an_order_is_skipped() {
    let net = net().await;
    let (garbled, unsupported) = (transfer_naming_the_counter(&net).await, transfer_naming_the_counter(&net).await);
    let initialize = history(&net).await.last().unwrap().parse().unwrap();
    let tamper = Arc::new(Tamper { garbled: Mutex::new(vec![garbled.to_string()]),
        unsupported: Mutex::new(vec![unsupported.to_string()]), ..Tamper::default() });
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper).await;
    let mut r2 = reader::read(config, Start::After { next: 0, signature: initialize }).await.unwrap();
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "first")]).await.unwrap(), 0);
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, payloads(&first)), (0, vec!["first".to_string()]));
}

/// An RPC outage shorter than the fetch timeout skips nothing. The order ordered during it is
/// delivered once the chain answers again. The outage spans the submit, about 3.5 s here, so this
/// reader gets a 15 s timeout rather than the file's 5 s, which a loaded machine could reach.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_chain_outage_shorter_than_the_fetch_timeout_skips_nothing() {
    let net = net().await;
    let tamper = Arc::new(Tamper::default());
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper.clone()).await;
    config.fetch_timeout = Duration::from_secs(15);
    let mut r2 = reader::read(config, Start::Live).await.unwrap();
    tamper.down.store(true, Ordering::SeqCst);
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "during")]).await.unwrap(), 0);
    tokio::time::sleep(Duration::from_secs(1)).await;
    tamper.down.store(false, Ordering::SeqCst);
    let refused = tamper.refused.load(Ordering::SeqCst);
    assert!(refused >= 2, "the proxy refused {refused} listings, so the outage was not seen");
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, payloads(&first)), (0, vec!["during".to_string()]));
}
```

- [ ] **Run them, watch them pass.** No Docker group and no other validator may run.
  `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-chain --test chain_reader -- --ignored --nocapture`
  Expected: `test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`. Read two
  `MEASURED` lines. The shared-slot test prints six slots, and at least two must be equal, or the
  test fails and says it measured nothing; the out-of-order-slot test fails the same way if its two
  orders land in different slots. The poll test prints a page count between 5 and 11. Then
  `pgrep -fl solana-test-validator` prints nothing within three seconds.

- [ ] **Fail each by sabotage.** Rows R1 to R13 run the `reader_offline` command, and rows C1 to C33,
  with C1+C2, run the `chain_reader` one. **Each C row's reading was measured at the end of Task 4**, over all
  thirty-one validator tests, so a row naming an adversarial test reddens it only from Task 4 on.
  **At Task 3, skip rows C5, C6, C8, C9, C19, C29, C30, C31 and C32**: every test on their red lines
  arrives in Task 4, which reruns them. Rows C1+C2, C17 and C33 read red at Task 3 on the tests Task 3
  has.

**R1, a failed transaction parses.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `a_failed_order_is_not_an_order`.

Replace:

```rust
    if failed { return None; }
```

with nothing: delete those lines.

**R2, any program's instruction parses.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `the_same_bytes_sent_to_another_program_are_not_an_order`.

Replace:

```rust
keys.get(ix.program_id_index as usize) == Some(&program)
            && ix.data.len() == 40
```

with:

```rust
ix.data.len() == 40
```

**R3, data of any length parses.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `an_order_whose_data_is_not_forty_bytes_is_not_an_order`.

Replace:

```rust
            && ix.data.len() == 40
```

with nothing: delete those lines.

**R4, any discriminator parses.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `another_instruction_of_the_ordering_program_is_not_an_order`.

Replace:

```rust

            && ix.data[..8] == discriminator("order")
```

with nothing: delete those lines.

**R5, any counter parses.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `an_order_against_another_counter_is_not_an_order`.

Replace:

```rust
if keys.get(counter_index) != Some(counter) || !tx
```

with:

```rust
if !tx
```

**R6, an unsigned submitter parses.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `an_order_whose_submitter_did_not_sign_is_not_an_order`.

Replace:

```rust
 || !tx.message.is_signer(submitter_index) {
```

with:

```rust
 {
```

**R7, missing return data reads as sequence 0.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `an_order_without_the_ordering_programs_return_data_is_not_an_order`.

Replace:

```rust
let sequence = sequence_from_return_data(return_data?)?;
```

with:

```rust
let sequence = return_data.and_then(sequence_from_return_data).unwrap_or(0);
```

**R8, another key for this id is accepted.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `a_reader_whose_keypair_is_not_its_ids_key_is_refused`.

Replace:

```rust
        Some(key) => return Err(ReadError::Config(format!(
            "--member-keys gives {} the key {key}, not this keypair's", config.id))),
```

with:

```rust
        Some(_) => {}
```

**R9, an id the map does not name is accepted.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `a_reader_whose_id_the_map_does_not_name_is_refused`.

Replace:

```rust
None => return Err(ReadError::Config(format!("--member-keys does not name {}", config.id))),
```

with:

```rust
None => {}
```

**R10, a live start does not retry the counter.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `a_live_start_on_an_unreachable_chain_stops_at_the_fetch_timeout`.

Replace:

```rust
let deadline = Instant::now() + self.config.fetch_timeout;
        loop {
            let last = match self.rpc.get_account_with_commitment
```

with:

```rust
let deadline = Instant::now();
        loop {
            let last = match self.rpc.get_account_with_commitment
```

**R11, the poll loop never stops on an unreadable chain.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `a_resumed_start_on_an_unreachable_chain_ends_its_stream_at_the_fetch_timeout`.

Replace:

```rust
                    if since.elapsed() >= self.config.fetch_timeout {
                        Some(ReadError::Unreadable { last })
```

with:

```rust
                    if false {
                        Some(ReadError::Unreadable { last })
```

**R12, the payer is taken for the submitter.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `an_order_paid_for_by_another_signer_is_attributed_to_its_submitter`.

Replace:

```rust
submitter: *keys.get(submitter_index)?,
```

with:

```rust
submitter: *keys.first()?,
```

**R13, a relay URI that does not parse reads as an unreachable chain.** In `crates/altcanton-chain/src/reader.rs`. Red: `reader_offline.rs` — `a_relay_uri_that_does_not_parse_is_refused`.

Replace:

```rust
.map_err(|e| ReadError::Config(format!("--relay {}: {e}", config.relay_uri)))?
```

with:

```rust
.map_err(|e| ReadError::Unreadable { last: e.to_string() })?
```


**C1, the history is listed at confirmed.** In `crates/altcanton-chain/src/reader.rs`. **Green, a named accept below.**

Replace:

```rust
                    commitment: Some(CommitmentConfig::finalized()),
                }).await.map_err
```

with:

```rust
                    commitment: Some(CommitmentConfig::confirmed()),
                }).await.map_err
```

**C2, each transaction is read at confirmed.** In `crates/altcanton-chain/src/reader.rs`. **Green, a named accept below.**

Replace:

```rust
            commitment: Some(CommitmentConfig::finalized()),
            max_supported_transaction_version
```

with:

```rust
            commitment: Some(CommitmentConfig::confirmed()),
            max_supported_transaction_version
```

**C1+C2, both the listing and the read at confirmed.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_confirmed_order_is_not_delivered_before_it_is_finalized`, `a_relay_that_answers_not_found_stops_the_reader_at_the_fetch_timeout`, `a_relay_nobody_listens_at_stops_the_reader_at_the_fetch_timeout`, `a_relay_that_never_answers_stops_the_reader_at_the_fetch_timeout`.

Replace:

```rust
                    commitment: Some(CommitmentConfig::finalized()),
                }).await.map_err
```

with:

```rust
                    commitment: Some(CommitmentConfig::confirmed()),
                }).await.map_err
```

Replace:

```rust
            commitment: Some(CommitmentConfig::finalized()),
            max_supported_transaction_version
```

with:

```rust
            commitment: Some(CommitmentConfig::confirmed()),
            max_supported_transaction_version
```

**C3, error -32020 is retried.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_cursor_the_ledger_does_not_hold_stops_the_reader`.

Replace:

```rust
(Some(signature), true) => Fault::Stop
```

with:

```rust
(Some(signature), false) => Fault::Stop
```

**C4, an unknown signer's order is fetched as this node's.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `an_order_by_a_key_no_member_holds_is_delivered_empty_under_that_key`.

Replace:

```rust
match self.config.members.id_of(&order.submitter) {
```

with:

```rust
match self.config.members.id_of(&order.submitter).or(Some(self.config.id.as_str())) {
```

**C5, `interleave`'s error is ignored.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `an_envelope_counting_more_broadcasts_than_the_batch_holds_stops_the_reader`.

Replace:

```rust
let merged = batch::interleave(&own, &broadcasts).map_err(|e| e.to_string())?;
```

with:

```rust
let merged = batch::interleave(&own, &broadcasts).unwrap_or_default();
```

**C6, a missing broadcast leaf reads as an empty one.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_relay_that_withholds_the_broadcast_leaf_stops_the_reader`.

Replace:

```rust
let broadcast = response.broadcast.ok_or("the relay served no broadcast leaf")?;
```

with:

```rust
let broadcast = response.broadcast.unwrap_or_default();
```

**C7, no sleep between passes.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `an_idle_reader_pages_the_history_once_per_poll_interval`.

Replace:

```rust
                _ = tokio::time::sleep(self.config.poll_interval) => {}
```

with:

```rust
                _ = std::future::ready(()) => {}
```

**C8, a fetch never retries.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_relay_nobody_listens_at_stops_the_reader_at_the_fetch_timeout`, `a_relay_that_answers_not_found_stops_the_reader_at_the_fetch_timeout`.

Replace:

```rust
Ok(Err(status)) => last = status.to_string(),
```

with:

```rust
Ok(Err(status)) => return Err(unserved(status.to_string())),
```

**C9, a fetch has no deadline.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_relay_nobody_listens_at_stops_the_reader_at_the_fetch_timeout`, `a_relay_that_answers_not_found_stops_the_reader_at_the_fetch_timeout`, `a_relay_that_never_answers_stops_the_reader_at_the_fetch_timeout`, `a_relay_that_refuses_and_then_goes_silent_is_reported_by_its_refusal`.

Replace:

```rust
match tokio::time::timeout_at(deadline, self.relay.clone().fetch(request.clone())).await {
```

with:

```rust
match Ok::<_, ()>(self.relay.clone().fetch(request.clone()).await) {
```

**C10, a delivery carries no cursor.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_live_reader_delivers_every_order_in_counter_order`, `a_slot_listed_out_of_counter_order_still_delivers_every_order`, `a_resumed_reader_replays_from_its_cursor_without_a_gap`, `orders_that_share_a_slot_arrive_in_counter_order_and_resume_from_any_of_them`.

Replace:

```rust
cursor: Some(signature.to_string()),
```

with:

```rust
cursor: None,
```

**C11, a pass is not sorted.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_history_that_hides_an_order_briefly_still_delivers_it`, `a_slot_listed_out_of_counter_order_still_delivers_every_order`, `a_resumed_reader_replays_from_its_cursor_without_a_gap`, `orders_that_share_a_slot_arrive_in_counter_order_and_resume_from_any_of_them`.

Replace:

```rust
        orders.sort_by_key(|(o, _)| o.sequence);
```

with nothing: delete those lines.

**C12, a live start begins at 0.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_live_reader_starts_at_the_counter_and_skips_what_came_before`.

Replace:

```rust
Start::Live => reader.counter_now().await?,
```

with:

```rust
Start::Live => { let _ = reader.counter_now().await?; 0 }
```

**C13, paging stops at the first order below `next`, not at an older slot.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_slot_listed_out_of_counter_order_still_delivers_every_order`.

Replace:

```rust
                        stop_below.get_or_insert(entry.slot);
                        continue;
```

with:

```rust
                        break 'pages;
```

**C14, the cursor never advances past a pass.** In `crates/altcanton-chain/src/reader.rs`. **Green, a named accept below.**

Replace:

```rust
                if pass.newest.is_some() { *cursor = pass.newest; }
```

with nothing: delete those lines.

**C15, a gap never stops the reader.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_history_that_hides_an_order_stops_the_reader_with_a_gap`.

Replace:

```rust
                if since.elapsed() >= self.config.fetch_timeout {
                    return Err(Fault::Stop(ReadError::Gap
```

with:

```rust
                if false {
                    return Err(Fault::Stop(ReadError::Gap
```

**C16, a closed consumer does not stop the reader.** In `crates/altcanton-chain/src/reader.rs`. **Green, a named accept below.**

Replace:

```rust
if tx.send(Ok(delivery)).await.is_err() { return Ok(false); }
```

with:

```rust
let _ = tx.send(Ok(delivery)).await;
```

**C17, the counter is read at the wrong offset.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_confirmed_order_is_not_delivered_before_it_is_finalized`, `a_relay_that_answers_not_found_stops_the_reader_at_the_fetch_timeout`, `a_relay_nobody_listens_at_stops_the_reader_at_the_fetch_timeout`, `a_chain_outage_shorter_than_the_fetch_timeout_skips_nothing`, `a_live_reader_starts_at_the_counter_and_skips_what_came_before`, `a_failed_order_in_the_history_is_skipped`, `a_live_reader_delivers_every_order_in_counter_order`, `a_relay_that_claims_nothing_was_addressed_here_stops_the_reader`, `a_relay_that_drops_an_envelope_stops_the_reader`, `a_relay_that_empties_the_broadcast_leaf_stops_the_reader`, `a_relay_that_never_answers_stops_the_reader_at_the_fetch_timeout`, `a_relay_that_refuses_and_then_goes_silent_is_reported_by_its_refusal`, `a_relay_that_serves_a_malformed_leaf_stops_the_reader`, `a_relay_that_serves_another_batch_stops_the_reader`, `a_relay_that_tampers_with_a_payload_stops_the_reader`, `a_relay_that_withholds_the_broadcast_leaf_stops_the_reader`, `a_relay_that_withholds_this_nodes_leaf_stops_the_reader`, `a_slot_listed_out_of_counter_order_still_delivers_every_order`, `a_resumed_reader_replays_from_its_cursor_without_a_gap`, `an_envelope_counting_more_broadcasts_than_the_batch_holds_stops_the_reader`, `a_transaction_that_names_the_counter_and_is_not_an_order_is_skipped`, `an_honest_adversary_is_believed`, `an_order_by_a_key_no_member_holds_is_delivered_empty_under_that_key`, `orders_that_share_a_slot_arrive_in_counter_order_and_resume_from_any_of_them`.

Replace:

```rust
Some(account) => match account.data.get(40..48) {
```

with:

```rust
Some(account) => match account.data.get(32..40) {
```

**C18, a success does not reset the unreadable clock.** In `crates/altcanton-chain/src/reader.rs`. **Green, a named accept below.**

Replace:

```rust
Ok(true) => { unreadable_since = None; None }
```

with:

```rust
Ok(true) => None,
```

**C19, a call cut off at the deadline replaces the relay's last answer.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_relay_that_answers_not_found_stops_the_reader_at_the_fetch_timeout`, `a_relay_that_refuses_and_then_goes_silent_is_reported_by_its_refusal`.

Replace:

```rust
Err(_) => return Err(unserved(last)),
```

with:

```rust
Err(_) => return Err(unserved("the relay did not answer".into())),
```

**C20, a dropped stream does not stop an idle reader.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_reader_whose_stream_is_dropped_stops_paging`.

Replace:

```rust
                _ = tx.closed() => return,
```

with nothing: delete those lines.

**C21, paging never stops at an older slot.** In `crates/altcanton-chain/src/reader.rs`. **Green, a named accept below.**

Replace:

```rust
                if stop_below.is_some_and(|slot| entry.slot < slot) { break 'pages; }
```

with nothing: delete those lines.

**C22, a transaction that does not decode is retried.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_transaction_the_rpc_cannot_return_as_an_order_is_skipped`.

Replace:

```rust
"a transaction naming the counter does not decode; skipping it");
            return Ok(None);
```

with:

```rust
"a transaction naming the counter does not decode; skipping it");
            return Err(Fault::Retry("does not decode".into()));
```

**C23, error -32015 is retried.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_transaction_the_rpc_cannot_return_as_an_order_is_skipped`.

Replace:

```rust
"a transaction naming the counter has a version this reader does not read; skipping it");
                return Ok(None);
```

with:

```rust
"a transaction naming the counter has a version this reader does not read; skipping it");
                return Err(Fault::Retry(e.to_string()));
```

**C24, a counter that does not exist is retried.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_live_reader_started_before_initialize_reads_from_zero`.

Replace:

```rust
None => return Ok(0),
```

with:

```rust
None => "the counter does not exist".to_string(),
```

**C25, a gap stops the reader at once.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_history_that_hides_an_order_stops_the_reader_with_a_gap`, `a_history_that_hides_an_order_briefly_still_delivers_it`.

Replace:

```rust
                if since.elapsed() >= self.config.fetch_timeout {
                    return Err(Fault::Stop(ReadError::Gap
```

with:

```rust
                if true {
                    return Err(Fault::Stop(ReadError::Gap
```

**C26, a gap advances the cursor anyway.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_history_that_hides_an_order_stops_the_reader_with_a_gap`, `a_history_that_hides_an_order_briefly_still_delivers_it`.

Replace:

```rust
            None => {
                *gap_since = None;
                if pass.newest.is_some() { *cursor = pass.newest; }
            }
        }
```

with:

```rust
            None => { *gap_since = None; }
        }
        if pass.newest.is_some() { *cursor = pass.newest; }
```

**C27, a healed gap keeps its clock.** In `crates/altcanton-chain/src/reader.rs`. **Green, a named accept below.**

Replace:

```rust
                *gap_since = None;
```

with nothing: delete those lines.

**C28, a chain outage stops the reader at once.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_chain_outage_shorter_than_the_fetch_timeout_skips_nothing`.

Replace:

```rust
                    if since.elapsed() >= self.config.fetch_timeout {
                        Some(ReadError::Unreadable { last })
```

with:

```rust
                    if true {
                        Some(ReadError::Unreadable { last })
```

**C29, the fetch deadline is four timeouts.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_relay_that_answers_not_found_stops_the_reader_at_the_fetch_timeout`, `a_relay_nobody_listens_at_stops_the_reader_at_the_fetch_timeout`, `a_relay_that_never_answers_stops_the_reader_at_the_fetch_timeout`.

Replace:

```rust
let deadline = Instant::now() + self.config.fetch_timeout;
        let unserved
```

with:

```rust
let deadline = Instant::now() + 4 * self.config.fetch_timeout;
        let unserved
```

**C30, no pause between fetch retries.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_relay_that_answers_not_found_stops_the_reader_at_the_fetch_timeout`.

Replace:

```rust
                "fetching an ordered batch failed; retrying");
            tokio::time::sleep(self.config.poll_interval).await;
```

with:

```rust
                "fetching an ordered batch failed; retrying");
```

**C31, a lie names no relay.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_relay_that_claims_nothing_was_addressed_here_stops_the_reader`, `a_relay_that_drops_an_envelope_stops_the_reader`, `a_relay_that_empties_the_broadcast_leaf_stops_the_reader`, `a_relay_that_serves_a_malformed_leaf_stops_the_reader`, `a_relay_that_serves_another_batch_stops_the_reader`, `a_relay_that_tampers_with_a_payload_stops_the_reader`, `a_relay_that_withholds_the_broadcast_leaf_stops_the_reader`, `a_relay_that_withholds_this_nodes_leaf_stops_the_reader`.

Replace:

```rust
relay: self.config.relay_uri.clone(), sequence: order.sequence, root: order.root, reason }
```

with:

```rust
relay: String::new(), sequence: order.sequence, root: order.root, reason }
```

**C32, a missing own leaf reads as an empty one.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_relay_that_withholds_this_nodes_leaf_stops_the_reader`.

Replace:

```rust
let own = response.own.ok_or("the relay served no leaf for this node")?;
```

with:

```rust
let own = response.own.unwrap_or_default();
```

**C33, a malformed salt is replaced before the proof.** In `crates/altcanton-chain/src/reader.rs`. Red: `chain_reader.rs` — `a_confirmed_order_is_not_delivered_before_it_is_finalized`, `a_live_reader_started_before_initialize_reads_from_zero`, `a_chain_outage_shorter_than_the_fetch_timeout_skips_nothing`, `a_failed_order_in_the_history_is_skipped`, `a_live_reader_starts_at_the_counter_and_skips_what_came_before`, `a_history_that_hides_an_order_briefly_still_delivers_it`, `a_live_reader_delivers_every_order_in_counter_order`, `a_relay_that_empties_the_broadcast_leaf_stops_the_reader`, `a_relay_that_serves_a_malformed_leaf_stops_the_reader`, `an_envelope_counting_more_broadcasts_than_the_batch_holds_stops_the_reader`, `a_slot_listed_out_of_counter_order_still_delivers_every_order`, `an_honest_adversary_is_believed`, `a_resumed_reader_replays_from_its_cursor_without_a_gap`, `a_transaction_that_names_the_counter_and_is_not_an_order_is_skipped`, `a_transaction_the_rpc_cannot_return_as_an_order_is_skipped`, `orders_that_share_a_slot_arrive_in_counter_order_and_resume_from_any_of_them`, `an_order_by_a_key_no_member_holds_is_delivered_empty_under_that_key`.

Replace:

```rust
let own = relay::leaf_from_wire(own).map_err(|e| e.to_string())?;
```

with:

```rust
let own = relay::leaf_from_wire(altcanton_proto::relay_proto::Leaf { salt: vec![0; 32], ..own }).map_err(|e| e.to_string())?;
```


- [ ] **Update `CLAUDE.md`.** Replace:

```sh
cargo test -p altcanton-chain --test solana_orderer -- --ignored
```

  with:

```sh
cargo test -p altcanton-chain --test solana_orderer --test chain_reader -- --ignored
```

  Then replace:

```markdown
**The validator group's tests are `#[ignore]`d**, so the workspace group compiles them and runs
```

  with:

```markdown
**The sixth group runs two binaries, each with its own validator, one after the other.**
`solana_orderer.rs` tests the submitter and `chain_reader.rs` the reader.

**The validator group's tests are `#[ignore]`d**, so the workspace group compiles them and runs
```

  And after the bullet that begins `- **At `--ticks-per-slot 8` a slot takes about 73 ms`, add:

```markdown
- **`getSignaturesForAddress` with `until` keeps the counter's order within a slot.** Six orders
  submitted at once landed in one slot. A reader resumed after any one of them received exactly the
  rest. The RPC documentation defines no order within a slot, so this is Agave 4.2.2's behaviour,
  measured 2026-09-19. The reader still sorts each pass by sequence, and a hidden order stops it with
  `ReadError::Gap` rather than letting it skip one. An `until` signature the ledger does not hold
  answers error -32020, which the reader reports as `ReadError::LedgerGone`.
```

- [ ] **Add the CHANGELOG entry.** Under `## [Unreleased]` → `### Added`, after the line that begins
  `- The Solana submitter (`, add:

```markdown
- The chain reader (`altcanton-chain`, `altcanton-participant`, `altcanton-view`). `reader::read` pages the ordering program's counter history at finalized and parses each transaction itself. For each order it fetches the node's own leaf and the broadcast leaf from the relay, and proves both against the ordered root. It yields `Delivery` values, each a `SequencedMessage` beside the signature that ordered it. Any fault ends the stream with one `ReadError`: a relay that lies or does not serve, a chain that cannot be read, a gap, or a reset ledger. `apply_stream` now drains any stream of deliveries, and the participant's store writes each signature beside its watermark.
```

- [ ] **Run the compile gate and the lint gate.**

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/CHANGELOG.md /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/Cargo.toml /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/src/lib.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/src/reader.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/reader_offline.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/chain_reader.rs
git -C /Users/gyorgybalazsi/alt-canton commit -m "Add the chain reader: finalized order, proven delivery, a stop per fault" -m "<attribution lines>"
```

---
### Task 4: the adversarial relay, and the stop on `BeyondBroadcasts`

**Files:**
- Modify: `crates/altcanton-validation/src/batch.rs` — `Batch::new` splits into itself and
  `Batch::from_leaves`, and one unit test
- Modify: `CHANGELOG.md` — one sentence appended to Task 3's line
- Test: `crates/altcanton-chain/tests/chain_reader.rs` — the `use` block replaced, fourteen tests appended

**Interfaces:**
- Consumes, from Task 3: `reader::{read, ReaderConfig, Start, ReadError}` and the test helpers
  Task 3's Interfaces list.
- Produces: `pub fn Batch::from_leaves(members: &Members, leaves: Vec<(Salt, Vec<Delivered>)>) -> Result<Batch, BatchError>`.
  Nothing later in this branch consumes it. The tests do.

**Why a colluding submitter, and why `from_leaves`.** `verify` checks one leaf at a time, so only
`interleave` sees an envelope that counts more broadcasts than the broadcast leaf holds. No honest
`Batch::new` can produce one: it counts the broadcasts it has placed. Only a root built from leaves
chosen by hand reaches that check, and a submitter colluding with the relay can order such a root,
because the relay signs its receipt.

- [ ] **Split `Batch::new`.** In `crates/altcanton-validation/src/batch.rs`, replace:

```rust
                if !recipients[..j].contains(r) {
                    leaves[at].1.push(delivered.clone());
                }
            }
        }
        let mut levels = vec![leaves.iter().zip(&members.leaves)
```

  with:

```rust
                if !recipients[..j].contains(r) {
                    leaves[at].1.push(delivered.clone());
                }
            }
        }
        Batch::from_leaves(members, leaves)
    }

    /// A batch from its leaves, one per leaf in `members`' order, each a salt and the envelopes it
    /// delivers. [`Batch::new`] builds the leaves from a batch's envelopes and calls this.
    ///
    /// **It is public so a test can build what no honest submitter can**: a leaf whose
    /// broadcasts-before count exceeds the broadcast leaf's length, which only a submitter colluding
    /// with the relay can order. It checks nothing about the leaves but their number; `verify` and
    /// `interleave` are what refuse a bad one.
    pub fn from_leaves(members: &Members, leaves: Vec<(Salt, Vec<Delivered>)>) -> Result<Batch, BatchError> {
        if leaves.len() != members.leaf_count() {
            return Err(BatchError::SaltCount { leaves: members.leaf_count(), salts: leaves.len() });
        }
        let mut levels = vec![leaves.iter().zip(&members.leaves)
```

- [ ] **Pin `from_leaves`' own count.** In the same file's `mod tests`, after
  `a_batch_with_the_wrong_number_of_salts_is_refused`, add:

```rust
    /// `from_leaves` counts the leaves itself, because `new` is not its only caller: `new` checks
    /// the salts before it builds a leaf, so its own test cannot reach this check. The whole leaf list
    /// gives `new`'s root.
    #[test]
    fn a_batch_from_leaves_checks_their_number_and_matches_new() {
        let m = members();
        let b = batch_of(&m, &fixture());
        let leaves: Vec<(Salt, Vec<Delivered>)> = [BROADCAST, "p1", "p2", "p3", "p4"].iter()
            .map(|key| { let p = proof(&b, key); (p.salt, p.envelopes) }).collect();
        assert_eq!(Batch::from_leaves(&m, leaves.clone()).unwrap().root(), b.root());
        assert_eq!(Batch::from_leaves(&m, leaves[..4].to_vec()).err(),
            Some(BatchError::SaltCount { leaves: 5, salts: 4 }));
    }
```

- [ ] **Run it.** `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-validation --lib batch`
  Expected: every `batch::tests` test passes, 28 of them: 27 before, and this one.

- [ ] **Replace the test file's `use` block.** In `crates/altcanton-chain/tests/chain_reader.rs`,
  replace every line from `use altcanton_chain::reader::{self, ReadError, ReaderConfig, Start};` to
  `use tonic::transport::Server;` with:

```rust
use altcanton_chain::reader::{self, ReadError, ReaderConfig, Start};
use altcanton_chain::relay::{self, MemberKeys};
use altcanton_chain::solana::{self, counter_address, SolanaOrderer, Timing};
use altcanton_chain::{Delivery, Orderer};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::{Relay, RelayServer};
use altcanton_proto::relay_proto::{FetchRequest, FetchResponse, StoreRequest, StoreResponse};
use altcanton_proto::Envelope;
use altcanton_sync::RelayService;
use altcanton_validation::batch::{Batch, Delivered, Members, BROADCAST};
use altcanton_validation::Hash;
use common::{fund, rpc, validator};
use solana_client::rpc_client::GetConfirmedSignaturesForAddress2Config;
use solana_client::rpc_config::RpcSendTransactionConfig;
use solana_commitment_config::CommitmentConfig;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_stream::StreamExt;
use tonic::transport::Server;
```

- [ ] **Append the adversarial relay and its tests** to `crates/altcanton-chain/tests/chain_reader.rs`:

```rust
/// What an adversarial relay does to a `Fetch`. It stores honestly, so every order holds a
/// receipt, and then serves something the ordered root does not prove, or serves nothing.
#[derive(Clone, Copy, Debug)]
enum Attack {
    /// Honest, from the batches it recorded.
    None,
    TamperPayload,
    DropEnvelope,
    /// Serves this node's leaf with no envelopes, which reads as "nothing addressed here".
    EmptyLeaf,
    /// Serves the leaves of the other batch it holds.
    AnotherBatch,
    /// Serves this node's leaf and withholds the broadcast leaf, which hides every verdict.
    WithholdBroadcast,
    /// Serves both leaves, with the broadcast leaf's envelopes removed.
    EmptyBroadcast,
    NotFound,
    /// Never answers.
    Silent,
    /// Answers `NotFound` once, then never answers.
    RefuseThenSilent,
    /// Serves the broadcast leaf and withholds this node's own.
    WithholdOwn,
    /// Serves this node's leaf with a salt one byte short.
    ShortSalt,
}

/// An adversarial relay, in the way `adversarial-guests/` supplies adversarial guests. `Store`
/// goes to an honest relay service, and the adversary records each stored batch so it can serve
/// proofs, true or false, itself. A test can also plant a batch no honest store could produce.
struct Adversary {
    honest: RelayService,
    members: Members,
    batches: Arc<Mutex<HashMap<[u8; 32], Batch>>>,
    attack: Attack,
    refused: AtomicBool,
    fetches: Arc<AtomicUsize>,
}

#[tonic::async_trait]
impl Relay for Adversary {
    async fn store(&self, request: tonic::Request<StoreRequest>) -> Result<tonic::Response<StoreResponse>, tonic::Status> {
        let stored = request.get_ref().clone();
        let salts: Vec<_> = stored.salts.iter().map(|s| relay::salt_of(s).unwrap()).collect();
        let batch = Batch::new(&self.members, &salts,
            stored.envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice()))).unwrap();
        self.batches.lock().unwrap().insert(batch.root().0, batch);
        self.honest.store(request).await
    }

    async fn fetch(&self, request: tonic::Request<FetchRequest>) -> Result<tonic::Response<FetchResponse>, tonic::Status> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let request = request.into_inner();
        let root = relay::hash_of(&request.root).unwrap();
        match self.attack {
            Attack::NotFound => return Err(tonic::Status::not_found("withheld")),
            Attack::Silent => std::future::pending::<()>().await,
            Attack::RefuseThenSilent if self.refused.swap(true, Ordering::SeqCst) => std::future::pending::<()>().await,
            Attack::RefuseThenSilent => return Err(tonic::Status::not_found("withheld")),
            _ => {}
        }
        let batches = self.batches.lock().unwrap();
        let batch = match self.attack {
            Attack::AnotherBatch => batches.iter().find(|(r, _)| **r != root.0).map(|(_, b)| b),
            _ => batches.get(&root.0),
        }.ok_or_else(|| tonic::Status::not_found("no such batch"))?;
        let mut own = batch.prove(&request.member).unwrap();
        let mut broadcast = batch.prove(BROADCAST).unwrap();
        match self.attack {
            Attack::TamperPayload => own.envelopes[0].payload.push(b'!'),
            Attack::DropEnvelope => { own.envelopes.pop(); }
            Attack::EmptyLeaf => own.envelopes.clear(),
            Attack::EmptyBroadcast => broadcast.envelopes.clear(),
            _ => {}
        }
        let broadcast = match self.attack {
            Attack::WithholdBroadcast => None,
            _ => Some(relay::leaf_to_wire(&broadcast)),
        };
        let mut own = relay::leaf_to_wire(&own);
        if let Attack::ShortSalt = self.attack { own.salt.pop(); }
        let own = match self.attack {
            Attack::WithholdOwn => None,
            _ => Some(own),
        };
        Ok(tonic::Response::new(FetchResponse { own, broadcast }))
    }
}

/// The adversary's address, the batches it serves from, and how many fetches it has answered.
struct Served {
    url: String,
    batches: Arc<Mutex<HashMap<[u8; 32], Batch>>>,
    fetches: Arc<AtomicUsize>,
}

async fn adversary(net: &Net, attack: Attack) -> Served {
    let (batches, fetches) = (Arc::new(Mutex::new(HashMap::new())), Arc::new(AtomicUsize::new(0)));
    let url = serve(Adversary { honest: RelayService::new(net.relay.clone(), net.keys.clone(), net.dir.clone()),
        members: net.keys.members(), batches: batches.clone(), attack, refused: AtomicBool::new(false),
        fetches: fetches.clone() }).await;
    Served { url, batches, fetches }
}

/// What an attack did to `p2`'s reader.
struct Attacked {
    err: ReadError,
    /// From the submit's return to the reader's stop.
    waited: Duration,
    fetches: usize,
}

/// `p1` orders one batch through the adversary: an envelope to `p2` and a broadcast, so both of
/// `p2`'s leaves hold something to tamper with. `p2` then reads through the adversary. Every stop
/// the relay causes names the relay, and the sequence it stopped at.
async fn attacked(attack: Attack) -> Attacked {
    let net = net().await;
    let Served { url, batches, fetches } = adversary(&net, attack).await;
    // A batch that was stored and never ordered, for `AnotherBatch` to serve. Its envelopes have
    // the ordered batch's shape, so only the root tells them apart.
    let members = net.keys.members();
    let other = Batch::new(&members, &[[8; 32]; 3], [(&["p2".to_string()][..], &b"to p2"[..])]).unwrap();
    batches.lock().unwrap().insert(other.root().0, other);
    let mut config = config(&net, "p2", &net.p2, &url);
    config.rpc_url = validator().await.rpc_url.clone();
    let mut r2 = reader::read(config, Start::Live).await.unwrap();
    let o1 = SolanaOrderer::new("p1".into(), net.p1.insecure_clone(), net.relay.pubkey(), net.keys.clone(),
        RelayClient::connect(url.clone()).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(validator().await.rpc_url.clone()), TIMING).unwrap();
    let batch = vec![to(&["p2"], "to p2"), to(&["p1", "p2"], "to both"), all("to all")];
    let sequence = o1.submit("p1".into(), batch).await.unwrap();
    let submitted = std::time::Instant::now();
    let err = item(&mut r2).await.unwrap_err();
    let waited = submitted.elapsed();
    assert!(r2.next().await.is_none(), "a stop ends the stream");
    assert!(matches!(&err, ReadError::Lied { sequence: s, relay, .. } | ReadError::Unserved { sequence: s, relay, .. }
        if *s == sequence && *relay == url), "{err}");
    Attacked { err, waited, fetches: fetches.load(Ordering::SeqCst) }
}

/// The reader starts its fetch timeout when it first asks, which can be a poll before the submit
/// sees its own order final. A second is far more than that, and far less than the timeout.
const FETCH_TIMEOUT_AFTER_SUBMIT: Duration = Duration::from_secs(4);

/// A stop "at the fetch timeout" comes after `FETCH_TIMEOUT_AFTER_SUBMIT` and before three seconds
/// past the timeout, which allows for a loaded machine.
fn at_the_fetch_timeout(waited: Duration) {
    assert!(waited >= FETCH_TIMEOUT_AFTER_SUBMIT && waited < FETCH_TIMEOUT + Duration::from_secs(3),
        "stopped {waited:?} after the order finalized");
}

fn lied(err: &ReadError, expected: &str) {
    assert!(matches!(err, ReadError::Lied { reason, .. } if reason.contains(expected)), "{err}");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_honest_adversary_is_believed() {
    let net = net().await;
    let Served { url, batches, .. } = adversary(&net, Attack::None).await;
    let mut config = config(&net, "p2", &net.p2, &url);
    config.rpc_url = validator().await.rpc_url.clone();
    let mut r2 = reader::read(config, Start::Live).await.unwrap();
    let o1 = SolanaOrderer::new("p1".into(), net.p1.insecure_clone(), net.relay.pubkey(), net.keys.clone(),
        RelayClient::connect(url).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(validator().await.rpc_url.clone()), TIMING).unwrap();
    o1.submit("p1".into(), vec![to(&["p2"], "to p2"), all("to all")]).await.unwrap();
    assert_eq!(payloads(&delivery(&mut r2).await), vec!["to p2", "to all"]);
    // A measurement, not an assertion: the design's decision 4 asks for one fetch timed against a
    // validator, as the input to `--fetch-timeout-ms`, which 3.3 sets. The honest relay shares the
    // adversary's batch directory, so it reads this batch from disk and rebuilds its tree.
    let root = Hash(*batches.lock().unwrap().keys().next().unwrap());
    let request = FetchRequest { root: root.0.to_vec(), member: "p2".into(),
        signature: net.p2.sign_message(&relay::fetch_message(&root, "p2")).as_ref().to_vec() };
    let mut honest = RelayClient::connect(net.relay_url.clone()).await.unwrap();
    let started = std::time::Instant::now();
    honest.fetch(request).await.unwrap();
    eprintln!("MEASURED one Fetch from the honest relay, reading its batch from disk: {:?}", started.elapsed());
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_tampers_with_a_payload_stops_the_reader() {
    lied(&attacked(Attack::TamperPayload).await.err, "this node's leaf: the proof does not hash to the ordered root");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_drops_an_envelope_stops_the_reader() {
    lied(&attacked(Attack::DropEnvelope).await.err, "this node's leaf: the proof does not hash to the ordered root");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_claims_nothing_was_addressed_here_stops_the_reader() {
    lied(&attacked(Attack::EmptyLeaf).await.err, "this node's leaf: the proof does not hash to the ordered root");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_serves_another_batch_stops_the_reader() {
    lied(&attacked(Attack::AnotherBatch).await.err, "this node's leaf: the proof does not hash to the ordered root");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_withholds_the_broadcast_leaf_stops_the_reader() {
    lied(&attacked(Attack::WithholdBroadcast).await.err, "the relay served no broadcast leaf");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_empties_the_broadcast_leaf_stops_the_reader() {
    lied(&attacked(Attack::EmptyBroadcast).await.err, "the broadcast leaf: the proof does not hash to the ordered root");
}

/// The relay signed a receipt for the root, so a batch it will not serve is its fault. The reader
/// retries until the fetch timeout and then stops, naming the relay.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_answers_not_found_stops_the_reader_at_the_fetch_timeout() {
    let Attacked { err, waited, fetches } = attacked(Attack::NotFound).await;
    assert!(matches!(&err, ReadError::Unserved { last, .. } if last.contains("withheld")), "{err}");
    at_the_fetch_timeout(waited);
    // One fetch per poll interval: more means no pause between retries, one means no retry.
    let most = (FETCH_TIMEOUT.as_millis() / POLL.as_millis()) as usize + 2;
    assert!((2..=most).contains(&fetches), "{fetches} fetches in one fetch timeout");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_never_answers_stops_the_reader_at_the_fetch_timeout() {
    let Attacked { err, waited, fetches } = attacked(Attack::Silent).await;
    assert!(matches!(&err, ReadError::Unserved { last, .. } if last == "the relay did not answer"), "{err}");
    at_the_fetch_timeout(waited);
    assert_eq!(fetches, 1, "the one call that never answers is the only one");
}

/// The relay's refusal is what the error names, even when the fetch timeout cuts off a later call
/// in flight. This relay refuses once and then never answers, so the last call always hangs.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_refuses_and_then_goes_silent_is_reported_by_its_refusal() {
    let Attacked { err, .. } = attacked(Attack::RefuseThenSilent).await;
    assert!(matches!(&err, ReadError::Unserved { last, .. } if last.contains("withheld")), "{err}");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_withholds_this_nodes_leaf_stops_the_reader() {
    lied(&attacked(Attack::WithholdOwn).await.err, "the relay served no leaf for this node");
}

/// A leaf that does not decode is the relay's lie too, reported before any proof runs.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_serves_a_malformed_leaf_stops_the_reader() {
    lied(&attacked(Attack::ShortSalt).await.err, "a salt must be 32 bytes, and one was 31");
}

/// A relay nobody listens at does not serve either. The reader retries to the fetch timeout, then
/// stops naming it. The order goes through the honest relay, which then goes quiet for this reader.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_nobody_listens_at_stops_the_reader_at_the_fetch_timeout() {
    let net = net().await;
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let nowhere = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let mut config = config(&net, "p2", &net.p2, &nowhere);
    config.rpc_url = validator().await.rpc_url.clone();
    let mut r2 = reader::read(config, Start::Live).await.unwrap();
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "x")]).await.unwrap(), 0);
    let submitted = std::time::Instant::now();
    let err = item(&mut r2).await.unwrap_err();
    at_the_fetch_timeout(submitted.elapsed());
    assert!(matches!(&err, ReadError::Unserved { relay, sequence: 0, .. } if *relay == nowhere), "{err}");
}

/// `verify` checks one leaf at a time, so only `interleave` can see an envelope counting more
/// broadcasts than the broadcast leaf holds. No honest store produces such a batch: `p1` colludes
/// with the relay, orders the root of a planted batch, and the relay serves its proofs.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_envelope_counting_more_broadcasts_than_the_batch_holds_stops_the_reader() {
    let net = net().await;
    let Served { url, batches, .. } = adversary(&net, Attack::None).await;
    let mut config = config(&net, "p2", &net.p2, &url);
    config.rpc_url = validator().await.rpc_url.clone();
    let mut r2 = reader::read(config, Start::Live).await.unwrap();
    let d = |count: u32, recipients: &[&str], payload: &str| Delivered { broadcasts_before: count,
        recipients: recipients.iter().map(|r| r.to_string()).collect(), payload: payload.as_bytes().to_vec() };
    let members = net.keys.members();
    let planted = Batch::from_leaves(&members, vec![
        ([1; 32], vec![d(0, &[], "the only broadcast")]),
        ([2; 32], vec![]),
        ([3; 32], vec![d(3, &["p2"], "after three broadcasts")]),
    ]).unwrap();
    let root = planted.root();
    batches.lock().unwrap().insert(root.0, planted);
    send_raw(&net.p1, &order_with_receipt(&net.relay, &net.p1.pubkey(), &root)).await;
    let err = item(&mut r2).await.unwrap_err();
    lied(&err, "an envelope counts 3 broadcasts before it, and the broadcast leaf holds 1");
}
```

- [ ] **Run them, watch them pass.** Nothing else heavy may run.
  `cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-chain --test chain_reader -- --ignored --nocapture`
  Expected: `test result: ok. 31 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`, in about
  40 s. Read a third `MEASURED` line: one `Fetch` from the honest relay, reading its batch from disk. Then `pgrep -fl solana-test-validator` prints nothing within three seconds.

- [ ] **Fail each by sabotage.** Row B1 runs the `batch` command above. Then run rows C5, C6, C8, C9,
  C19, C29, C30, C31 and C32 from Task 3, which Task 3 skipped, and rerun C1+C2, C17 and C33: each
  now reads the red line Task 3 gives it.

**B1, `from_leaves` does not count its leaves.** In `crates/altcanton-validation/src/batch.rs`. Red: `batch.rs` — `batch::tests::a_batch_from_leaves_checks_their_number_and_matches_new`.

Replace:

```rust
        if leaves.len() != members.leaf_count() {
            return Err(BatchError::SaltCount { leaves: members.leaf_count(), salts: leaves.len() });
        }
```

with nothing: delete those lines.


- [ ] **Extend the CHANGELOG entry.** Task 3's line begins `- The chain reader (`. Change its crate
  list to `(`altcanton-chain`, `altcanton-participant`, `altcanton-view`, `altcanton-validation`)`, and
  append this sentence to the end of the line:

```markdown
`Batch::from_leaves` builds a batch from leaves chosen by hand, which is what a colluding submitter orders.
```

- [ ] **Run all six groups, one at a time**, as `CLAUDE.md` gives them, with the sixth group's new
  command. Expected counts: 644 (the workspace group, with 48 ignored), 106, 18, 33, 6, and 43 (12 in `solana_orderer`, 31 in
  `chain_reader`), 850 in all. Check each log with
  `grep 'test result' <log> | grep -v '; 0 filtered out;'`, which must print nothing, and read
  `docker ps -q` before and after each Docker group.

- [ ] **Run the compile gate and the lint gate.**

- [ ] **Commit.**

```sh
git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/CHANGELOG.md /Users/gyorgybalazsi/alt-canton/crates/altcanton-validation/src/batch.rs /Users/gyorgybalazsi/alt-canton/crates/altcanton-chain/tests/chain_reader.rs
git -C /Users/gyorgybalazsi/alt-canton commit -m "Attack the reader with a lying relay, and a colluding submitter" -m "<attribution lines>"
```

---
## Accepted gaps

Each is the author's accept, and the pilot has not reviewed any of them. Where a sabotage row stays
green, the accept names it, so a reader can check the claim.

1. **Finality has two guards, and each alone is unpinned (C1, C2).** The reader lists the history at
   finalized and reads each transaction at finalized. Either one alone keeps a confirmed order out:
   a confirmed signature listed at confirmed fails its finalized read, and the pass retries. So
   sabotaging one stays green, and sabotaging both reddens the confirmed-order test (row C1+C2). The
   accept holds because the failure each one masks is the safe one. Plan 3.1's `resolve` has the same
   shape at its Finalized guard, and a cargo-mutants sweep on 2026-09-19 found it there too.
2. **Stopping at an older slot bounds the cost, not the correctness (C21).** Without any stop, a
   live start pages the whole history, and every older order falls below `next` anyway. Stopping at
   the first entry below `next` instead is a correctness fault, and row C13 reddens it (decision 9).
3. **The cursor advances after a clean pass for cost, not for correctness (C14).** Without it, every
   pass lists everything after the start position again, and every order it already delivered falls
   below `next`. The guard `pass.newest.is_some()` is also cost: without it an empty pass sets the
   cursor to `None`, and the next pass pages from the top.
4. **A success resets the unreadable clock, and a healed gap resets the gap clock; no test injects
   two faults (C18, C27).** Without the resets, two short faults far apart would stop the reader as
   one long one.
5. **A send to a consumer that is gone returns at once, and no test reaches that line (C16).** The
   `select!` on `tx.closed()` is what stops a reader whose stream was dropped, and row C20 pins it.
   The send's own check only saves the fetches left in the pass that was running.
6. **A resume relies on Agave 4.2.2 listing a slot in counter order.** `until` cuts the listing at
   the cursor's position within its slot. An order listed below the cursor in that slot would be cut
   off, and once a later order is ordered it stops the reader with `Gap`: the reader never skips one
   and reports nothing. The
   shared-slot test measures the order Agave uses, in each run, and `CLAUDE.md`'s new bullet records
   it. The paging stop does not depend on it (decision 9); `until` does.
7. **No test lists more than one page.** `PAGE` is 1000 and every test's history holds a handful of
   entries, so the `before` cursor and the `page.len() < PAGE` stop are never exercised. A reader
   more than 1000 transactions behind is 3.3's end-to-end run at the earliest.
8. **The counter's too-short arm is unreachable.** The program's `Counter` account always holds 49
   bytes, and the arm reports a counter that holds fewer.
9. **`order_at`'s `failed` flag is pinned only offline** (decision 14). A failed order carries no
   return data from the ordering program, so the validator test with a failed order passes whatever
   flag `order_at` hands `parse_order`.
10. **The unknown signer's one WARN is not captured by a test.** The design asks for one; the delivery
    itself is pinned.
11. **A wrong relay key idles instead of stopping** (decision 8). It reads as a counter not yet
    created. 3.3's configuration is where a wrong key gets caught.
12. **Row P3's first run met the known testcontainers flake.** It reddened
    `a_stopped_apply_loop_aborts_the_request` with `PortNotExposed` on port 7687 inside `start_store`,
    before that test's own code ran; the rerun reddened only the row's own test. The flake is this
    repository's recorded container class, not this branch's. **Accepted by the pilot on 2026-09-19,
    with no issue.**
13. **A skipped order that is the newest leaves the reader waiting, not stopped** (decision 20). The
    cursor moves past it, so no later pass reads it again, and only the next order reveals the gap.
    It needs a faulty RPC: our orders are legacy transactions, which the skip arms never meet.

## Left out of this branch, with a reason

- **Issue #154, the expiry boundary in `resolve`.** A peer session filed it on 2026-09-19: no test
  pins `height > last_valid` against `>=`. It is the submitter's, which branch 3.1 built, and this
  branch touches no submitter code. **The pilot left it out of this branch on 2026-09-19.**
- **Issue #151, a member-list change strands every stored batch.** The reader meets it as `Fetch`
  answering `Internal` for every old root, which it retries and then reports as `Unserved`. The fix
  changes `relay.proto`, which 3.3 owns with `--member-keys`.
- **Issue #152, a lost send costs a full expiry window.** The submitter's, unchanged here.
- **`--fetch-timeout-ms`'s default.** One `Fetch` took 1.1 ms against this machine's honest relay
  (the facts table). 3.3 owns the flag and chooses the value; 30 s stays the reader's constant.
- **Two accepts the design already records** stand unchanged: a restart re-answers a transaction it
  was in the middle of, and a signed `Fetch` can be replayed by whoever can read the network.

## Design sentences this branch changes, for 3.3's amendment

3.3 owns the design amendment. These are the sentences this branch makes false or extends.

- **The error table gains a row**: a later sequence finalized with an earlier one missing stops the
  reader with `Gap` after the fetch timeout (decision 10).
- **"`Relay.Fetch` answers NotFound, or the relay is unreachable"** becomes any refusal and any
  silence (decision 12).
- **"The RPC endpoint is unreachable | The reader retries in the same window"** holds, and the same
  window now bounds a gap too (decision 11).
- **"A transaction mentions the counter but fails the reader's parse | The reader ignores it"** now
  covers a transaction the RPC cannot return at version 0 or that does not decode (decision 20).
- **The parse's "the counter PDA among that instruction's accounts"** is pinned to the account at
  index 1, which is where `Order`'s accounts put it.
- **`batch::interleave`'s `BeyondBroadcasts` is a `ReadError::Lied`**, the stop plan two asked for.
- **"`--poll-interval-ms 50` ... makes a slot 50 ms"**: a slot takes about 73 ms here, and the tests
  keep 50 ms (decision 21).
- **"Every test is watched failing before the code that makes it pass"**: here each is failed by
  sabotage after its code (decision 22).

## What the sabotage run found

**One real defect, in the reader, found by a test that failed for the wrong reason.** The
NotFound test reddened under three rows that could not touch it. Its error named "the relay did not
answer", where every answer had been NotFound. The fetch deadline had cut off a call in flight and
replaced the relay's last answer with the silence. The reader now keeps the relay's last answer, and
`a_relay_that_refuses_and_then_goes_silent_is_reported_by_its_refusal` makes the race deterministic
(row C19).

**One green row became a test, and another green row's missed case became a new row.** The gap stop
(C15) had no test, because an honest validator never hides an order; a proxy now hides order 0, and
C15 reddens. Row C16, the send to a gone consumer, stays green (accept 5). Its missed case, an idle
reader that never sends and so never noticed its consumer had gone, is now a code change, the
`select!` on `tx.closed()`, and a test, row C20.

**One weak test.** The NotFound and silent tests started their clocks before the network was set
up, which took longer than the 5 s timeout, so row C8, "a fetch never retries", stayed green. Both
now measure from the submit's return.

## What the review round changed

**Four fresh-context lenses read the first revision** on 2026-09-19: spec coverage, source accuracy,
test coverage, and a literal executor. None found a blocker. The executor replayed all four tasks
from the text, and every compile gate exited 0 with no warning. Its final tree under `crates/` was
byte-identical to the spike's. The source lens applied every replace step by script and found every
anchor once.

**Three majors changed the reader:**

- **The paging stop depended on the order within a slot.** Three lenses found it. It now waits for
  an older slot, and a proxy that reorders a slot pins the delivery. The first repair then measured
  row C13 green and concluded the fix bought less than the lenses thought. **The second review
  corrected that conclusion**, below: the test lacked the later order that makes the old stop fail.
- **A stranger's transaction could stop every node.** One that `getTransaction` refuses at version 0,
  or that does not decode, was retried until the fetch timeout. Both now read as "not an order", and
  a proxy that garbles one and refuses another pins it (decision 20, rows C22 and C23).
- **The fetch loop checked its deadline twice.** The post-check is gone, and `timeout_at` is the one
  guard (decision 12).

**The rest tightened tests or added them**: a live start before `initialize` (C24), the payer
distinguished from the submitter (R12), the URI refusal (R13), `write_projection` removing a cursor
(V9), the gap's wait and a gap that heals (C25, C26), an RPC outage shorter than the timeout (C28),
the fetch's upper bound and its pause between retries counted (C29, C30), the relay named in every
stop (C31), a withheld own leaf and a malformed one (C32, C33), and a relay nobody listens at. The
confirmed-order test now reads the finalized counter when the delivery arrives, instead of trusting
a 500 ms window. Every other finding changed this text: the branch now starts from `origin/main`,
Task 4 expects 28 batch tests, the CHANGELOG sentence about `from_leaves` moved to Task 4, and the
accepts, decisions and amendment list above gained what the lenses named.

## What the second review changed

**One fresh lens read the repair itself**, as this repository's record says the second pass should.
It found seven things, none a blocker, and this revision repairs all seven.

- **The slot-bound stop was pinnable after all.** The first repair concluded no test could separate
  the two stops, because `until` rescues the first form once the cursor moves. The lens showed the
  case where it does not move: a later order in a later slot makes the first form read a gap, which
  holds the cursor. The reordered-slot test now builds that case, and row C13 reddens it.
- **The reordered-slot test was flaky, and its flakes sat in three red lines.** It submitted two
  orders and needed them in one slot, which failed in 3 of 34 runs. It now submits six at once, as
  the shared-slot test does, and every row was measured again.
- **Task 3's row ranges still named the first revision's rows.** They now name R1 to R13 and C1 to
  C33.
- **Three sentences said a skipped order "is not lost"** without saying a later order must come.
  Accept 13 now names the wait.
- **The outage test's counter counted every listing**, not the refused ones, and its outage came
  within 1.5 s of the 5 s timeout. The proxy now counts refusals, and that reader gets 15 s.
- **Two wordings were loose**: not every validator test polls at 50 ms, and an expired deadline ends
  a call as soon as it waits, not before it can answer.
