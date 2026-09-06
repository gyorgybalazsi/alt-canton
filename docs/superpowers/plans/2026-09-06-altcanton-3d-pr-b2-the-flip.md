# 3d PR B2 — the flip: view envelopes on the wire, and a two-phase apply path

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Stop broadcasting whole transactions. The submitter addresses one view envelope per recipient participant and one informee tree to the mediator, each recipient answers the mediator per view, and the verdict decides what every participant writes.

**Architecture:** Every algorithm B2 needs already exists and has tests. B1 supplied the recipient's checks (`altcanton_participant::confirm::validate_envelope`) and the mediator's loop (`altcanton_sync::mediator::run`). B2 supplies the two ends neither had: a submitter that builds a confirmation request, and an apply loop that runs in two phases. Two new modules carry them — `crates/altcanton-participant/src/request.rs` builds the request, and `src/apply.rs` holds the state machine, the locks and the verdict audit. `run.rs` keeps only the stream plumbing and the dispatch. The party map reaches both binaries as configuration, and a participant declares its hosted parties when it subscribes so the synchronizer can refuse a disagreement.

**Tech Stack:** Rust 1.97.1 (pinned), tokio, tonic, prost, neo4rs, testcontainers.

**Spec:** `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`. Read §3A first — it says what already landed. Then §7.1, §7.2, §7.3, §8, §11, §13, §14, §16, and §19 points 14 to 19.

**Execution:** **relay** — one subagent per task, dispatched in sequence, reviewed between. **Seven of the ten tasks consume something an earlier task produces**, and the chain runs 2→3, 4→5, 5→7, 6→7, 7→8, 8→9, 9→10. Tasks 1, 4 and 6 consume nothing and could in principle start together; they are kept in sequence anyway, because each *is* consumed later and a reviewer rejecting one changes what its consumer receives. The one honest parallel phase is the review.

---

## Decisions the pilot took, 2026-09-06

Three, each raised while writing this plan, each answered before it runs.

1. **Two new source modules, and the pilot approved both.** `crates/altcanton-participant/src/request.rs` builds the confirmation request. `crates/altcanton-participant/src/apply.rs` holds the two-phase state machine, the lock registry and the verdict audit. **The reason is that the two files that would otherwise take them each already own a different job.** `submission.rs` is the tonic service, at 380 lines. `run.rs` is the subscribe-drain-dispatch loop, at 263. Refused: folding both in, which takes those two files to roughly 620 and 520 lines and gives each of them two responsibilities.

2. **The participant's `Transaction` node drops `seed` and gains `root_hash`.** §19's tenth point puts the root hash on `pipeline.rs`'s node and leaves Layer 1 and 2's node alone. **The submission seed never reaches a recipient**: a `ViewEnvelope` carries one node seed per core action and no transaction seed, so `seed` has no source on this path. Refused: keeping the field and writing thirty-two zero bytes, which is a field that lies. Refused: putting the transaction seed on the wire, which leaks it to every recipient and adds a field §6.6's root hash does not cover.

3. **`apply_sequenced` stays, and Task 10 files an issue against it.** After the flip it has no production caller. Its thirty-eight test references in `crates/altcanton-view/tests/pipeline.rs` pin `write_projection`, `check_watermark` and `check_payloads`, which `apply_views` reuses. Refused: deleting it with its tests inside the PR that flips the protocol, on the same argument §19's third point makes about branch size — a reviewer with no CI cannot read a protocol flip and a seven-hundred-line test deletion in one diff.

4. **`--store-uri` requires at least one `--component`, and `--component` no longer requires `--listen`.** A recipient re-interprets every view it receives, per §9's check 3, and that needs an `Interpreter`. `config.rs:103` refused `--component` without `--listen`, so a recipient-only participant could hold none and would fail check 3 on every view. **The failure was silent**, which is what makes this a startup check rather than a relaxation. Refused: deleting the old rule and adding nothing, which leaves a store-backed node startable in a state where it rejects everything it receives. Refused: making check 3 conditional on an interpreter being present, which contradicts §11's "a participant never writes what it has not itself checked" and takes §18's theorem with it.

5. **On the participant's confirmation path, `[:ACTION {index}]` means the position in *this participant's own applied forest*.** `apply_views` reassembles the passing views into a synthetic transaction, so preorder indices renumber, and the wire carries no transaction-wide index — a `CoreAction` has core-local `parent_index` and `parent_position` only. `docs/demo-cypher.md` says today that the index is the position in the original transaction and that pruning must not renumber it; that sentence stays true of the Layer 1 and 2 path and gains a second half for this one. **Two participants may write different indices for one action**, and the doc says so. Refused: dropping the property, which costs the demo's guide queries their root ordering. Refused: putting a transaction-wide index on the wire, which adds a field §6.6's view hash does not cover and leaks tree position for views the recipient does not hold.

**Decisions 4 and 5 came from the review of 2026-09-06**, not from writing the plan. Four fresh-context agents read this document against the tree and returned about sixty-three findings, nine of them blockers. §"What the review changed" at the foot of this plan records what moved.

---

## Measurements this plan rests on

Each number names the commit and the command. Re-measure before repeating any of them.

**Taken at `ac0f63b`, with `git grep -n -F '<symbol>' -- crates`:**

| Symbol | Matches | Call sites | The difference |
|---|---|---|---|
| `SequencerService::new` | 8 | 8 | none |
| `SubscribeRequest {` | 9 | 8 | one match is `sequencer.proto`'s own declaration |
| `run::subscribe` | 12 | 9 | three matches are prose in doc comments |
| `SubmissionService::new` | 4 | 4 | none |

**`--parties` in `altcanton-sync`, with `git grep -c -- '--parties'`:** three lines in `src/config.rs`, seven in `tests/config.rs`. Neither the justfile nor the demo passes the flag — `grep -rn -- '--parties' justfile crates/altcanton-participant/examples/` returns nothing.

**`apply_sequenced`, with `git grep -c -F 'apply_sequenced' -- crates`:** its only production caller is `crates/altcanton-participant/src/run.rs`. `crates/altcanton-view/tests/pipeline.rs` holds 38 of its references.

**`run::subscribe` is not `SequencerHandle::subscribe`.** §19's fourteenth point undercounted its own blast radius by reading the same shorthand two ways. `SequencerHandle::spawn`'s 22 sites and `SequencerHandle::subscribe`'s 28 stay untouched, and §19's seventeenth point is what keeps them so.

---

## Global Constraints

- **The pin is exact.** `rust-toolchain.toml` names `1.97.1`. Do not bump it.
- **No new third-party dependency.** B2 needs none. It adds no new workspace path dependency either: `altcanton-participant` already depends on `altcanton-model`, `altcanton-validation`, `altcanton-execution`, `altcanton-store`, `altcanton-view` and `altcanton-proto`.
- **`cargo fmt` is not a gate.** Never reformat an existing line. Write a new line in the style of the file it joins.
- **The suite runs in six groups, never one command.** Four need Docker, and two Docker groups at once produce `WaitContainer(StartupTimeout)` failures that read like code faults:

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
just test-contracts
```

- **Docker groups fail back to back, not only concurrently.** Never quote a count from a chained run. Run each Docker group as its own command and read its own log.
- **Put `echo $?` immediately after `cargo`, with nothing after it.** A compound command ending in `grep` reports the grep's status, and cargo's exit 2 then reads as success.
- **Sum the counts with a whole-line pattern:** `grep -oE '^test result: ok\. [0-9]+ passed'`. An `awk` field split undercounts.
- **Check every run for an inflated sum.** `grep 'test result' <log> | grep -v '0 filtered out'` must come back empty.
- **Never count a log still being written.** Wait for the command to exit, then read the file.
- **Lint gate:** `just lint` exits 0 with exactly seven pre-existing warning locations. Add none. `altcanton-sync`'s own gate is `cargo clippy -p altcanton-sync -- -D warnings`, **without** `--all-targets`.
- **`altcanton-participant` runs at one thread.** Its Docker tests start a Neo4j container each.
- **Stage new files by name.** `git status --short | grep -v '^??'` drops untracked files, so a new test file goes missing while every edited file is staged.
- **Prove every new assertion can fail.** Break the line it guards, watch that test and no neighbour go red, restore. A test that cannot fail proves nothing.
- **A fixture value equal to the type's default proves nothing.** Ask what every value in a fixture is, not only which types it names. A zero, an empty vector and a `false` are each invisible to sabotage.
- **The demo rebuilds the fixtures, silently.** After a demo run, `git status` shows six modified `.wasm` files. Restore them with `git checkout -- crates/altcanton-execution/tests/fixtures/`. Never commit them.
- **Run `just neo4j-layer3-stop` before the first demo run of this branch.** `bootstrap()` never clears a database, and B2 changes the `Transaction` node's shape.

---

## New source files this plan creates

CLAUDE.md forbids creating source modules without the pilot's approval. **The pilot approved these two on 2026-09-06**, per decision 1 above:

| File | Responsibility |
|---|---|
| `crates/altcanton-participant/src/request.rs` | Build a confirmation request: the contract index, the decomposition, and one envelope per recipient |
| `crates/altcanton-participant/src/apply.rs` | §11's two-phase state machine: pending state, locks, the response, the verdict audit |

Test files under `tests/` need no approval. This plan creates **six**, and each names the task that creates it:

| Test file | Task |
|---|---|
| `crates/altcanton-sync/tests/subscribe_declaration.rs` | 2 |
| `crates/altcanton-participant/tests/request_index.rs` | 4 |
| `crates/altcanton-participant/tests/request_envelopes.rs` | 5 |
| `crates/altcanton-participant/tests/two_phase.rs` | 7 |
| `crates/altcanton-participant/tests/apply_verdict_events.rs` | 8 |
| `crates/altcanton-participant/tests/privacy.rs` | 10 |

**`apply_verdict_events.rs` gets a file of its own because it captures events.** A test that captures the tracing stream calls `set_global_default`, so CLAUDE.md gives it a file to itself — the reason `sequencer_events.rs`, `apply_events.rs` and `submission_events.rs` each hold one test.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/altcanton-model/src/topology.rs` | Modify: `Topology::parse` and `Topology::parties_of` |
| `crates/altcanton-sync/src/config.rs` | Modify: `--parties` becomes `--party-map`; the parser moves out |
| `crates/altcanton-sync/src/service.rs` | Modify: `SequencerService` holds the map and checks a declaration |
| `crates/altcanton-proto/proto/sequencer.proto` | Modify: `SubscribeRequest` gains `repeated string parties` |
| `crates/altcanton-proto/proto/participant.proto` | Modify: `SubmitCommandsResponse` gains the root hash and the verdict's sequence; `Outcome` gains `PARTIALLY_APPLIED` |
| `crates/altcanton-participant/src/config.rs` | Modify: `--party-map` and `--mediator` |
| `crates/altcanton-participant/src/run.rs` | Modify: `subscribe` declares parties; the loop dispatches three payload kinds |
| `crates/altcanton-participant/src/request.rs` | Create: the contract index, and one envelope per recipient |
| `crates/altcanton-participant/src/apply.rs` | Create: the two-phase state machine and the verdict audit |
| `crates/altcanton-participant/src/confirm.rs` | Modify: `views_in_order` becomes public |
| `crates/altcanton-participant/src/submission.rs` | Modify: the service builds and submits a confirmation request, and waits on the verdict |
| `crates/altcanton-participant/src/main.rs` | Modify: pass the map, the mediator and the components into both paths |
| `crates/altcanton-participant/src/lib.rs` | Modify: declare the two new modules |
| `crates/altcanton-view/src/pipeline.rs` | Modify: `apply_views`, `ApplyOutcome::PartiallyApplied`, the root hash on the `Transaction` node |
| `crates/altcanton-view/src/lib.rs` | Modify: export `apply_views` |
| `crates/altcanton-participant/examples/demo_layer3.rs` | Modify: the party map, the mediator, and a verdict per transaction |
| `docs/demo-cypher.md` | Modify: the participant's `Transaction` node carries `root_hash` |
| `CHANGELOG.md` | Modify: one entry for the flip |
| `HANDOVER.md` | Modify: the sabotage table, regenerated |

---

### Task 1: `Topology` gains a parser and a reverse accessor, and the synchronizer's map flag becomes `--party-map`

§19's fourteenth point. The participant now takes the same map the synchronizer takes, and the synchronizer spells that map `--parties`. The participant's `--parties` already names the parties it hosts, so one name served two concepts.

**The parser moves into `altcanton-model` rather than being written twice.** Task 3 gives the participant its own `--party-map`, and two parsers for one spelling are two implementations that can disagree. This repository's own lesson applies: converging duplicated code is a bug-finding technique.

**`parties_of` is the reverse accessor §19's fourteenth point asks for.** `Topology` exposes `hosts(party, seq)` alone, and Task 2's check reads the whole row assigned to one participant.

**It also replaces `SyncConfig`'s collision check.** That check asks whether the mediator's name appears as a map value, which is the same question as whether the map assigns it any party.

**Files:**
- Modify: `crates/altcanton-model/src/topology.rs` — add `parse` and `parties_of`.
- Modify: `crates/altcanton-sync/src/config.rs:48`, `:62`, `:66`, `:72`, `:88-97` — rename the flag, delete the private `parse_parties`, call `Topology::parse`.
- Test: `crates/altcanton-model/src/topology.rs`'s own `mod tests` — four new tests.
- Test: `crates/altcanton-sync/tests/config.rs` — seven `--parties` strings become `--party-map`, and one assertion's text with them.

**Interfaces:**
- Consumes: nothing from earlier tasks.
- Produces:
  - `Topology::parse(spec: &str) -> Result<Topology, String>` — parses `alice=p1,bob=p2`.
  - `Topology::parties_of(&self, participant: &str, seq: u64) -> BTreeSet<PartyId>`.
  - `SyncConfig`'s flag is `--party-map`; the field stays `parties: Topology`.

- [ ] **Step 1: Write the four failing tests**

Add these to `crates/altcanton-model/src/topology.rs`'s existing `mod tests`, below `a_party_the_map_does_not_name_has_no_host`:

```rust
    #[test]
    fn parties_of_reads_the_row_a_participant_is_assigned() {
        let t = Topology::parse("alice=p1,bob=p2,carol=p1").unwrap();
        assert_eq!(
            t.parties_of("p1", 0),
            BTreeSet::from([PartyId("alice".into()), PartyId("carol".into())])
        );
    }

    /// A participant the map never names is assigned nothing. It is not an
    /// error: `--parties` is optional, and 3a's transport-only node declares
    /// no parties at all.
    #[test]
    fn a_participant_the_map_does_not_name_is_assigned_no_party() {
        let t = Topology::parse("alice=p1").unwrap();
        assert!(t.parties_of("p2", 0).is_empty());
    }

    #[test]
    fn parse_reads_every_pair() {
        let t = Topology::parse("alice=p1,bob=p2").unwrap();
        assert_eq!(t.hosts(&PartyId("alice".into()), 0), Some("p1"));
        assert_eq!(t.hosts(&PartyId("bob".into()), 0), Some("p2"));
    }

    /// The error names the pair and not the flag. Two binaries read this
    /// parser and they spell their flags differently, so each caller prefixes
    /// its own name.
    #[test]
    fn parse_refuses_a_pair_with_no_equals_sign() {
        let err = Topology::parse("alice=p1,bob").unwrap_err();
        assert!(err.contains("bob"), "{err}");
    }
```

Add `use std::collections::BTreeSet;` to the `mod tests` block if it is not already there.

- [ ] **Step 2: Run them, watch them fail**

```sh
cargo test -p altcanton-model topology
```

Expect four failures, each `cannot find function` or `no function or associated item named`. A compile error is the failure here, because neither method exists.

- [ ] **Step 3: Write the two methods**

In `crates/altcanton-model/src/topology.rs`, add `BTreeSet` to the imports and these two methods inside `impl Topology`, below `hosts`:

```rust
    /// Parse `alice=p1,bob=p2`. **The error names the pair and never a flag**:
    /// the synchronizer and the participant both read this map, and they spell
    /// their flags differently, so each caller prefixes its own name.
    pub fn parse(spec: &str) -> Result<Topology, String> {
        let pairs: Result<Vec<(PartyId, String)>, String> = spec
            .split(',')
            .map(|pair| {
                let (party, participant) = pair
                    .split_once('=')
                    .ok_or_else(|| format!("expected party=participant, got: {pair}"))?;
                Ok((PartyId(party.to_string()), participant.to_string()))
            })
            .collect();
        Ok(Topology::from_pairs(pairs?))
    }

    /// The parties this map assigns to `participant`, as of `seq`. The inverse
    /// of `hosts`, and §19's fourteenth point is what needs it: the subscribe
    /// check reads a participant's whole row, and `hosts` answers one party at
    /// a time.
    ///
    /// **A `BTreeSet`, because the comparison that reads it is over sets.**
    /// `--parties` is a comma-split string that neither sorts nor
    /// deduplicates, so a list comparison would refuse a correctly configured
    /// node that wrote its parties in another order.
    pub fn parties_of(&self, participant: &str, _seq: u64) -> BTreeSet<PartyId> {
        self.map
            .iter()
            .filter(|(_, p)| p.as_str() == participant)
            .map(|(party, _)| party.clone())
            .collect()
    }
```

- [ ] **Step 4: Run them, watch them pass**

```sh
cargo test -p altcanton-model topology; echo $?
```

- [ ] **Step 5: Rename the synchronizer's flag and delete its private parser**

In `crates/altcanton-sync/src/config.rs`:

- Line 48 becomes:

```rust
                "--party-map" => party_pairs = Some(it.next().ok_or("--party-map needs a value")?),
```

`party_pairs` now holds the raw `String`, not a parsed `Vec`. Change its declaration at line 40 to `let mut party_pairs: Option<String> = None;`.

- Lines 62 to 72 become:

```rust
        let spec = party_pairs.ok_or("--party-map is required")?;
        let parties = Topology::parse(&spec).map_err(|e| format!("--party-map: {e}"))?;
        // The mediator's name must equal no participant in the map. `hosts`
        // looks a participant up by party and the mediator is neither, so the
        // question is whether the map assigns it anything at all.
        if !parties.parties_of(&mediator, 0).is_empty() {
            return Err(format!("--mediator {mediator} collides with a participant name"));
        }
        if mediator == SYNCHRONIZER {
            return Err(format!("--mediator {mediator} is reserved for the sequencer's own events"));
        }
```

- Delete `fn parse_parties` entirely, at lines 87 to 97, and its `use altcanton_model::PartyId;` if nothing else in the file reads it.
- Update the module doc at the top of the file: it names `--listen` and §13's four settings, and the map's flag now reads `--party-map`.

- [ ] **Step 6: Rename the flag in the synchronizer's own tests**

In `crates/altcanton-sync/tests/config.rs`, replace all seven `"--parties"` strings with `"--party-map"`. Line 74's assertion becomes `assert!(err.contains("--party-map"), "{err}");`. Rename the test at line 72 from `parties_are_required` to `the_party_map_is_required`.

- [ ] **Step 7: Run both crates**

```sh
cargo test -p altcanton-model -p altcanton-sync; echo $?
```

Every `altcanton-sync` test must stay green. Nine tests in `tests/config.rs`, and the mediator's own suites are untouched.

- [ ] **Step 8: Prove the new assertions can fail**

Change `parties_of`'s filter to `p.as_str() != participant`. `parties_of_reads_the_row_a_participant_is_assigned` and `a_participant_the_map_does_not_name_is_assigned_no_party` must both go red, and no test in `altcanton-sync` may go red with them. Restore.

- [ ] **Step 9: Commit**

```sh
git add crates/altcanton-model/src/topology.rs crates/altcanton-sync/src/config.rs \
        crates/altcanton-sync/tests/config.rs
git commit
```

```
Give Topology a parser and a reverse accessor, and rename --parties

The participant takes the same party map the synchronizer takes, so the
map's flag becomes --party-map in the synchronizer too: the participant's
--parties already names the parties it hosts. The parser moves into
altcanton-model rather than being written a second time in Task 3, and
Topology gains parties_of, which reads a participant's whole row for the
subscribe check.

Section 19 point 14 of the 3d design.
```

---

### Task 2: A participant declares its parties when it subscribes, and the synchronizer refuses a disagreement

§19's fourteenth point, second half. The map travels by configuration and never on the wire, so it is written twice and checked once — which beats writing it once and checking nothing.

**The comparison is over sets.** `--parties` is a comma-split string that neither sorts nor deduplicates, while `Topology` holds a `BTreeMap`. A list comparison would refuse a correctly configured node that wrote its parties in another order.

**A node that declares no parties is admitted, and that is deliberate.** `--parties` is optional and defaults to empty, which is what keeps 3a's transport-only mode available.

**Only the declaring participant's own row is checked, and §20 carries the accept.** A participant whose configured map places another participant's party wrongly still subscribes clean and still misroutes that party's views. Step 6 pins the concession with a test, so a reader who later closes the gap turns it red on purpose.

**The check goes in `SequencerService` and not in the actor.** That is what leaves `SequencerHandle::spawn`'s 22 sites and `SequencerHandle::subscribe`'s 28 untouched.

**The rejection names counts, not parties, and the reason is §10's.** A subscribe error answers whoever sent it. A message naming the assigned parties turns the synchronizer into a topology oracle for any identifier a caller cares to try. The synchronizer's own warning event names them, because that stream is local — the same split the mediator's `check_tree` already makes between its verdict detail and its warning.

**The check reads topology at sequence 0, and that is a conceded gap.** A subscription is not a sequenced event, so it has no sequence of its own. `Topology::hosts` and `parties_of` ignore the argument today. The day a topology ledger makes the answer move with the sequence, this call has to read the sequence at which the subscription registers — which the actor knows and the service does not. Step 1 files the issue; the code comment names its number.

**Files:**
- Modify: `crates/altcanton-proto/proto/sequencer.proto:22` — `SubscribeRequest` gains `repeated string parties = 2;`.
- Modify: `crates/altcanton-sync/src/service.rs:15-23`, `:36-48` — the service holds a `Topology` and checks the declaration.
- Modify: `crates/altcanton-sync/src/main.rs:60` — pass the map into the service.
- Modify: `crates/altcanton-participant/src/run.rs:32-40` — `subscribe` takes the parties it declares.
- Modify: `crates/altcanton-participant/src/main.rs:92`, `:146` — both call sites declare `cfg.parties`.
- Modify: the **seven** remaining `SequencerService::new` sites — eight measured, less `altcanton-sync/src/main.rs:60` above — and the **eight** remaining `run::subscribe` sites, nine measured less `altcanton-participant/src/main.rs:92` above. Step 4 lists every one.
- Test: `crates/altcanton-sync/tests/subscribe_declaration.rs` — create; six tests over a real gRPC service.
- Test: `crates/altcanton-participant/tests/apply_loop.rs`, `tests/apply_events.rs`, `tests/submission_events.rs`, `crates/altcanton-view/tests/e2e_multi_participant.rs`, `crates/altcanton-sync/tests/sequencing_grpc.rs`, `tests/wire_smoke.rs` — call-site updates only.

**Interfaces:**
- Consumes: `Topology::parties_of(&self, participant: &str, seq: u64) -> BTreeSet<PartyId>` from Task 1.
- Produces:
  - `SequencerService::new(handle: SequencerHandle, parties: Topology) -> SequencerService`
  - `run::subscribe(client: &mut SequencerClient<Channel>, id: &str, parties: &[String]) -> Result<tonic::Streaming<SequencedMessage>, BoxError>`
  - `SubscribeRequest { subscriber: String, parties: Vec<String> }`

- [ ] **Step 1: File the sequence-argument issue**

```sh
gh issue create \
  --title "The subscribe check reads topology at sequence 0" \
  --body "\`SequencerService::subscribe\` compares a declared party set against \`Topology::parties_of(id, 0)\`. A subscription is not a sequenced event, so it has no sequence of its own, and \`hosts\`/\`parties_of\` ignore the argument today. When the topology ledger makes the answer move with the sequence, this call must read the sequence at which the subscription registers. The actor knows that number; the service does not, and section 19 point 14 of the 3d design puts the check in the service deliberately. The submitter's addressing in \`request.rs\` reads topology the same way, and for the same reason: it addresses envelopes before the sequencer has assigned the request a sequence."
```

Record the number it returns. Both code comments below name it.

- [ ] **Step 2: Write the six failing tests**

Create `crates/altcanton-sync/tests/subscribe_declaration.rs`. §16's "Declared parties" paragraph is the source of all six.

```rust
//! §19 point 14's subscribe check, over a real gRPC service.
//!
//! The comparison is over sets, so two of these six declare the same set in a
//! shape a list comparison would refuse. **No test here asserts anything about
//! the mediator's own subscription.** It subscribes on the actor directly
//! (`altcanton-sync/src/main.rs`), never through `SequencerService`, so an
//! assertion about it would exercise a path it does not take.

use altcanton_model::Topology;
use altcanton_proto::{SequencerClient, SequencerServer, SubscribeRequest};
use altcanton_sync::{SequencerHandle, SequencerService};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

/// A synchronizer whose map places alice and carol on p1, and bob on p2.
async fn start() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle, Topology::parse("alice=p1,carol=p1,bob=p2").unwrap());
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    format!("http://{addr}")
}

async fn subscribe(addr: &str, id: &str, parties: &[&str]) -> Result<(), tonic::Status> {
    let mut c = SequencerClient::connect(addr.to_string()).await.unwrap();
    c.subscribe(SubscribeRequest {
        subscriber: id.to_string(),
        parties: parties.iter().map(|s| s.to_string()).collect(),
    })
    .await
    .map(|_| ())
}

#[tokio::test]
async fn a_node_declaring_another_participants_party_is_refused() {
    let addr = start().await;
    let err = subscribe(&addr, "p1", &["alice", "carol", "bob"]).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);
}

/// A subset is the silent-witness failure §13 names: the node subscribes, and
/// every view for the party it forgot goes to it and is never applied.
#[tokio::test]
async fn a_node_declaring_a_subset_of_its_own_row_is_refused() {
    let addr = start().await;
    let err = subscribe(&addr, "p1", &["alice"]).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);
}

#[tokio::test]
async fn a_node_declaring_exactly_its_row_subscribes() {
    let addr = start().await;
    subscribe(&addr, "p1", &["alice", "carol"]).await.unwrap();
}

/// `--parties` is a comma-split string that does not sort, so the comparison
/// is over sets. A list comparison reddens this test and no other.
#[tokio::test]
async fn a_node_declaring_its_row_in_another_order_subscribes() {
    let addr = start().await;
    subscribe(&addr, "p1", &["carol", "alice"]).await.unwrap();
}

/// `--parties` does not deduplicate either.
#[tokio::test]
async fn a_node_naming_one_party_twice_subscribes() {
    let addr = start().await;
    subscribe(&addr, "p1", &["alice", "carol", "alice"]).await.unwrap();
}

/// 3a's transport-only mode, which §19 point 14 keeps on purpose.
#[tokio::test]
async fn a_node_declaring_no_parties_subscribes() {
    let addr = start().await;
    subscribe(&addr, "observer", &[]).await.unwrap();
}
```

- [ ] **Step 3: Run them, watch them fail**

```sh
cargo test -p altcanton-sync --test subscribe_declaration; echo $?
```

Expect a compile error: `SubscribeRequest` has no field `parties`, and `SequencerService::new` takes one argument. That is the failure. Do not proceed until you have read it.

- [ ] **Step 4: Add the field, thread it through, and write the check**

`crates/altcanton-proto/proto/sequencer.proto`, replacing line 22:

```proto
// `parties` is the declaration of spec section 19 point 14. The synchronizer
// compares it, as a set, against what its own configured map assigns this
// subscriber, and refuses a mismatch. The map itself does NOT travel here:
// each participant reads it from its own configuration.
message SubscribeRequest { string subscriber = 1; repeated string parties = 2; }
```

`crates/altcanton-sync/src/service.rs`:

```rust
pub struct SequencerService {
    handle: SequencerHandle,
    /// §13's party map, the synchronizer's own. The subscribe check below is
    /// the only thing that reads it here.
    parties: Topology,
}

impl SequencerService {
    pub fn new(handle: SequencerHandle, parties: Topology) -> Self {
        Self { handle, parties }
    }
}
```

and inside `impl Sequencer`, replacing the body of `subscribe`:

```rust
    async fn subscribe(
        &self,
        request: Request<SubscribeRequest>,
    ) -> Result<Response<Self::SubscribeStream>, Status> {
        let req = request.into_inner();
        // §19 point 14. **The comparison is over sets.** `--parties` is a
        // comma-split string that neither sorts nor deduplicates, so a list
        // comparison would refuse a correctly configured node that wrote its
        // parties in another order.
        //
        // **Sequence 0, and issue #NNN carries why (the number Task 2 step 1 returned).** A subscription is not a
        // sequenced event, so it has no sequence of its own, and `parties_of`
        // ignores the argument today.
        let declared: BTreeSet<PartyId> =
            req.parties.iter().cloned().map(PartyId).collect();
        let assigned = self.parties.parties_of(&req.subscriber, 0);
        // **A node that declares nothing is admitted.** `--parties` is
        // optional and defaults to empty, which keeps 3a's transport-only mode
        // available. Refusing an identifier the map does not know was designed
        // and dropped on 2026-09-06: §17 ships no authentication, so nothing
        // stops a stranger subscribing under a *known* identifier instead.
        if !declared.is_empty() && declared != assigned {
            // The event names the sets; the status does not. §7.1 lets anyone
            // subscribe, so a status naming the assigned parties answers a
            // topology question one identifier at a time. This stream is
            // local, which is the same split `check_tree` makes.
            tracing::warn!(
                node = SYNCHRONIZER,
                subscriber = %req.subscriber,
                declared = %declared.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(","),
                assigned = %assigned.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(","),
                "refusing a subscription whose declaration disagrees with the map"
            );
            return Err(Status::failed_precondition(format!(
                "subscriber {} declares {} parties and this synchronizer's map assigns it {}",
                req.subscriber,
                declared.len(),
                assigned.len()
            )));
        }
        // Awaits actor registration before returning -> the client's Subscribe
        // call resolves only once it is guaranteed to receive later submits.
        let rx = self.handle.subscribe(req.subscriber).await;
        let stream = ReceiverStream::new(rx).map(Ok::<_, Status>);
        Ok(Response::new(Box::pin(stream)))
    }
```

Add to the file's imports: `use altcanton_model::{PartyId, Topology};`, `use crate::sequencer::SYNCHRONIZER;` and `use std::collections::BTreeSet;`.

`crates/altcanton-participant/src/run.rs`, replacing `subscribe`:

```rust
/// Register as a subscriber, declaring the parties this node hosts. The
/// synchronizer refuses a declaration that disagrees with its own map, per §19
/// point 14. The sequencer registers before it answers, so a message submitted
/// after this returns is delivered. Callers that must not miss a message
/// subscribe with this first, then spawn [`apply_stream`] — waiting a fixed
/// time instead is a race, because delivery is live-only and a message missed
/// is a message gone.
pub async fn subscribe(
    client: &mut SequencerClient<Channel>,
    id: &str,
    parties: &[String],
) -> Result<tonic::Streaming<altcanton_proto::SequencedMessage>, BoxError> {
    Ok(client
        .subscribe(SubscribeRequest { subscriber: id.to_string(), parties: parties.to_vec() })
        .await?
        .into_inner())
}
```

Then update every call site. **The rows below are the whole population** — every `SequencerService::new`, every `run::subscribe` and every bare `SubscribeRequest` literal in Rust. Re-derive it before you start with `git grep -n -F 'SequencerService::new' -- crates`, `git grep -n -F 'run::subscribe' -- crates` and `git grep -n -F 'SubscribeRequest {' -- crates`; the third also matches `sequencer.proto`'s own declaration, which is not a call site.

| File and line | Change |
|---|---|
| `altcanton-sync/src/main.rs:60` | `SequencerService::new(handle, cfg.parties.clone())` — clone, because `cfg.mediator_config()` above already borrowed it |
| `altcanton-sync/tests/sequencing_grpc.rs:14` | `SequencerService::new(handle, Topology::parse("alice=p1").unwrap())` |
| `altcanton-sync/tests/sequencing_grpc.rs:38,43,92` | add `parties: vec![]` to each `SubscribeRequest` |
| `altcanton-sync/tests/wire_smoke.rs:11,31` | the same two changes |
| `altcanton-view/tests/e2e_multi_participant.rs:26` | `SequencerService::new(handle, Topology::parse("alice=alice-node,bob=bob-node").unwrap())` |
| `altcanton-view/tests/e2e_multi_participant.rs:141,144` | `parties: vec!["alice".into()]` and `parties: vec!["bob".into()]` |
| `altcanton-participant/tests/apply_loop.rs:24` | `SequencerService::new(handle, Topology::parse("alice=p1").unwrap())` |
| `altcanton-participant/tests/apply_loop.rs:73,110,159,244` | `run::subscribe(&mut c, "p1", &["alice".to_string()])` |
| `altcanton-participant/tests/apply_events.rs:56,113` | the same two changes |
| `altcanton-participant/tests/submission_events.rs:65,96` | the same two changes |
| `altcanton-participant/src/main.rs:92` | `run::subscribe(&mut c, &cfg.id, &cfg.parties)` |
| `altcanton-participant/src/main.rs:146` | `SubscribeRequest { subscriber: cfg.id.clone(), parties: cfg.parties.clone() }` |
| `altcanton-participant/examples/demo_layer3.rs:440,596,597` | Task 9 rewrites this file; make it compile here with `Topology::parse("alice=alice-node,bob=bob-node").unwrap()` and the two declarations. **`:464` is `SubmissionService::new` and belongs to Task 5**, not here |

**Every test node above declares the row its map gives it.** A test that declares nothing also passes, so declaring the real row is what keeps these fourteen sites honest rather than merely compiling.

- [ ] **Step 5: Run them, watch them pass**

```sh
cargo test -p altcanton-sync; echo $?
cargo test -p altcanton-participant -- --test-threads=1; echo $?
cargo test -p altcanton-view -- --test-threads=3; echo $?
```

Run each as its own command. Docker groups fail back to back, not only concurrently.

- [ ] **Step 6: Pin the accept in §19's fourteenth point**

§16 asks for a test that proves the concession is a concession, not a guarantee: "A participant whose configured map places another participant's party wrongly, **asserted to subscribe clean and to address that party's view to the wrong recipient**."

**That is two assertions in two crates, so it is two tests.** The subscribe half belongs here. The addressing half needs `request::confirmation_request`, which Task 5 creates in `altcanton-participant`, so **Task 5 Step 1 carries it** and this step's comment points there.

**An earlier draft of this plan put the whole thing here as one test whose body was `subscribe(&addr, "p1", &["alice", "carol"]).await.unwrap();`** — character for character Step 2's `a_node_declaring_exactly_its_row_subscribes`. It asserted nothing that test did not already assert, and the misrouting lived only in a doc comment. **A passing assertion pins nothing**, and the plan then cited it as a disposition. Do not reintroduce it.

Add to `crates/altcanton-sync/tests/subscribe_declaration.rs`:

```rust
/// **Half of the accept in §19 point 14.** Only the declaring participant's
/// own row is checked, so a node whose map is wrong about *another*
/// participant still subscribes clean. The map that matters here is p1's own,
/// which the synchronizer never sees — this side can only show the admission.
///
/// **The other half is `a_wrong_row_for_another_participant_misroutes_its_view`**
/// in `crates/altcanton-participant/tests/request_envelopes.rs`, which shows
/// the misrouting the admission permits. Neither test is the accept on its
/// own: this one alone is indistinguishable from
/// `a_node_declaring_exactly_its_row_subscribes` above.
#[tokio::test]
async fn a_node_whose_own_row_is_right_subscribes_whatever_else_its_map_says() {
    let addr = start().await;
    subscribe(&addr, "p1", &["alice", "carol"]).await.unwrap();
}
```

- [ ] **Step 7: Prove the assertions can fail, with the spike's two sabotages**

Both were measured on 2026-09-06 and both must reproduce.

1. Delete the set comparison — make the `if` body unreachable by changing the condition to `false`. **Three of the seven tests go red**: the two refusal tests and nothing else. The other five assert a subscription that succeeds.
2. Compare the declared set against the assigned set as lists, by collecting both into `Vec<PartyId>` in `req.parties`'s own order. **Exactly one test goes red**: `a_node_declaring_its_row_in_another_order_subscribes`.

Restore after each.

- [ ] **Step 8: Commit**

```sh
git add crates/altcanton-proto/proto/sequencer.proto crates/altcanton-sync/src/service.rs \
        crates/altcanton-sync/src/main.rs crates/altcanton-sync/tests/subscribe_declaration.rs \
        crates/altcanton-sync/tests/sequencing_grpc.rs crates/altcanton-sync/tests/wire_smoke.rs \
        crates/altcanton-participant/src/run.rs crates/altcanton-participant/src/main.rs \
        crates/altcanton-participant/tests/apply_loop.rs \
        crates/altcanton-participant/tests/apply_events.rs \
        crates/altcanton-participant/tests/submission_events.rs \
        crates/altcanton-participant/examples/demo_layer3.rs \
        crates/altcanton-view/tests/e2e_multi_participant.rs
git commit
```

```
Have a participant declare its parties when it subscribes

SubscribeRequest gains a repeated string parties, and SequencerService
compares it as a set against what its own configured map assigns that
subscriber. A node declaring nothing is still admitted, which keeps 3a's
transport-only mode. The status names counts and the warning names the
parties: a subscribe error answers anyone, so naming a party there makes
the synchronizer a topology oracle.

Section 19 point 14 of the 3d design.
```

---

### Task 3: The participant takes `--party-map` and `--mediator`

§13 and §19's fourteenth point. The participant reads the same map the synchronizer reads, plus the mediator's identifier, from its own configuration.

**The map does not travel on the wire, and §19's fourteenth point records why a `Topology` RPC was designed and refused.** It hands the whole party map to any caller, which is the topology oracle §10 rations one party at a time. And it makes a participant trust the synchronizer for confidentiality routing: a map naming an attacker as alice's host sends alice's plaintext views there.

**`--party-map` is required with `--listen` and not with `--store-uri`.** A recipient needs no map: it receives what it is sent and answers the mediator. A submitter needs one to address anything, and `--listen` is what makes a node a submitter.

**The mediator identifier gets the participant's own copy of `SyncConfig`'s collision check.** A participant whose identifier collides with the mediator's receives every informee tree.

**It does not get the `synchronizer` check, and the asymmetry is deliberate.** `SYNCHRONIZER` is `altcanton-sync`'s constant, and `altcanton-participant` does not depend on that crate outside its dev-dependencies. A participant whose `--mediator` reads `synchronizer` addresses trees to a name nothing subscribes under, and §16's stall test already covers what happens then. Importing the constant would cost a production dependency on the synchronizer's crate to catch one typo that already fails loudly.

**Files:**
- Modify: `crates/altcanton-model/src/topology.rs` — add `is_empty`, beside the two Task 1 added.
- Modify: `crates/altcanton-participant/src/config.rs` — two fields, two flags, three checks, decision 4's replaced `--component` rule, and the module doc.
- Test: `crates/altcanton-participant/tests/config.rs` — eight new tests, and any existing test asserting the retired `--component requires --listen` rule.

**`src/main.rs` is deliberately not in this list.** The map and the mediator reach `SubmissionService::new` in Task 5 and `apply_stream` in Task 7, and each of those tasks edits `main.rs` for its own signature change. Wiring them here would leave `main.rs` passing arguments to functions that do not take them yet.

**Interfaces:**
- Consumes: `Topology::parse` and `Topology::parties_of` from Task 1.
- Produces: `ParticipantConfig` gains `pub party_map: Topology` and `pub mediator: String`. `mediator` defaults to `"mediator"`, matching `SyncConfig`'s default. `party_map` defaults to an empty `Topology`.

- [ ] **Step 1: Write the six failing tests**

Append to `crates/altcanton-participant/tests/config.rs`:

```rust
/// §13: the participant takes the same map the synchronizer takes.
#[test]
fn the_party_map_parses() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--party-map", "alice=p1,bob=p2"]
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.party_map.hosts(&PartyId("bob".into()), 0), Some("p2"));
}

/// §13: one misspelling between the two processes sends every informee tree
/// nowhere. The default keeps a test fixture and the demo on one spelling.
#[test]
fn the_mediator_identifier_defaults_to_mediator() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1"].map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.mediator, "mediator");
}

#[test]
fn the_mediator_identifier_takes_the_value_its_flag_carries() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--mediator", "m0"]
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.mediator, "m0");
}

/// §19 point 14: the mediator's identifier must appear in no map value. A
/// participant whose identifier collides with it receives every informee tree.
#[test]
fn a_mediator_identifier_that_is_also_a_map_value_is_refused() {
    let err = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--party-map", "alice=m0",
         "--mediator", "m0"]
            .map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("m0"), "{err}");
}

/// The same collision, seen from this node's own identifier. Nothing in the
/// map need name it for the two to clash.
#[test]
fn a_mediator_identifier_equal_to_this_nodes_own_id_is_refused() {
    let err = ParticipantConfig::parse(
        ["--id", "m0", "--synchronizer", "http://127.0.0.1:1", "--mediator", "m0"]
            .map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("m0"), "{err}");
}

/// A submitter addresses one envelope per recipient participant, and it
/// resolves a recipient through this map. Without one it can address nothing,
/// so the node fails at startup rather than at its first submission.
#[test]
fn listen_requires_the_party_map() {
    let err = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--parties", "alice",
         "--store-uri", "neo4j://127.0.0.1:7687", "--listen", "127.0.0.1:9000",
         "--component", "pkg=/tmp/x.wasm"]
            .map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("--party-map"), "{err}");
}
```

Add `use altcanton_model::PartyId;` to the file's imports if it is absent.

- [ ] **Step 2: Run them, watch them fail**

```sh
cargo test -p altcanton-participant --test config; echo $?
```

Expect a compile error on `cfg.party_map` and `cfg.mediator`. Read it before proceeding.

- [ ] **Step 3: Add the two settings**

In `crates/altcanton-participant/src/config.rs`, add to `ParticipantConfig`:

```rust
    /// §13's party-to-participant map, the same one the synchronizer takes.
    /// **The map does not travel on the wire**, and §19 point 14 records why a
    /// `Topology` RPC returning it was designed and refused: it hands the whole
    /// map to any caller, and it makes this node trust the synchronizer for
    /// confidentiality routing.
    ///
    /// This node's `--parties` names the parties it *hosts*; this names who
    /// hosts *every* party. One concept, one name: the synchronizer spells this
    /// map `--party-map` too.
    pub party_map: altcanton_model::Topology,
    /// §13's mediator identifier. A submitter addresses the informee tree to
    /// it. One misspelling between the two processes sends every tree nowhere
    /// and every transaction to a timeout, so the default matches
    /// `SyncConfig`'s.
    pub mediator: String,
```

Inside `parse`, beside the other locals:

```rust
        let mut party_map: Option<String> = None;
        let mut mediator = "mediator".to_string();
```

two more match arms:

```rust
                "--party-map" => party_map = Some(it.next().ok_or("--party-map needs a value")?),
                "--mediator" => mediator = it.next().ok_or("--mediator needs a value")?,
```

**`Topology` needs one more accessor, and this task adds it.** The map check below asks whether the map is empty, and `Topology` exposes no such method. Add it to `crates/altcanton-model/src/topology.rs` beside the two Task 1 added:

```rust
    /// Whether this map assigns no party at all. `--party-map` is optional, and
    /// a node that serves submissions needs a real one.
    pub fn is_empty(&self) -> bool { self.map.is_empty() }
```

Then, in `parse`, after the existing `--listen` checks and before the struct literal:

```rust
        let party_map = match party_map {
            Some(spec) => altcanton_model::Topology::parse(&spec)
                .map_err(|e| format!("--party-map: {e}"))?,
            None => altcanton_model::Topology::from_pairs([]),
        };
        // A submitter addresses one envelope per recipient participant and
        // resolves a recipient through this map, so a node that serves
        // submissions cannot work without one. A recipient needs no map: it
        // receives what it is sent and answers the mediator.
        if listen.is_some() && party_map.is_empty() {
            return Err("--listen requires --party-map: a submitter resolves every recipient through it".into());
        }
        // §19 point 14. The mediator's identifier must appear in no map value:
        // a participant whose identifier collides with it receives every
        // informee tree.
        if !party_map.parties_of(&mediator, 0).is_empty() {
            return Err(format!("--mediator {mediator} collides with a participant in --party-map"));
        }
        // The same collision seen from this node's own identifier. Nothing in
        // the map need name it for the two to clash.
        let id = id.ok_or("--id is required")?;
        if mediator == id {
            return Err(format!("--mediator {mediator} collides with this node's own --id"));
        }
```

`id` is unwrapped inside the returned struct literal today (`config.rs:107`). Bind it above as shown and use the binding in the literal. Add both new fields to that literal, and extend the module doc at the top of the file with the two flags.

- [ ] **Step 4: Replace the `--component` rule, per decision 4**

**This is a behaviour change to the CLI, and the pilot took it on 2026-09-06.** A recipient re-interprets every view it receives, per §9's check 3, and that needs an `Interpreter` built from `--component`. Today `config.rs:103` refuses `--component` without `--listen`, so a recipient-only participant can hold none — and Task 7 gives the apply loop an interpreter it could never build.

**The failure it replaces was silent.** A store-backed node with no components would start clean and fail check 3 on every view it received, rejecting every transaction with `conformance`.

Delete the existing rule at `config.rs:100-105`:

```rust
        // A `--component` with no `--listen` parses and does nothing: only the
        // submission service reads `components`. Say so rather than accepting the
        // flag and ignoring it.
        if listen.is_none() && !components.is_empty() {
            return Err("--component requires --listen: a component registers with the submission service, which is not bound without it".into());
        }
```

and put this in its place:

```rust
        // §9's check 3 has a recipient re-interpret every view it receives, and
        // that needs an interpreter. A store-backed node is a recipient, so a
        // node with a store and no component would start clean and then reject
        // every transaction it received under `conformance`. Fail at startup
        // instead, where the message can say why.
        //
        // **`--component` no longer requires `--listen`.** It did while only the
        // submission service read `components`; from B2 the apply loop reads them
        // too.
        if store_uri.is_some() && components.is_empty() {
            return Err("--store-uri requires at least one --component: a recipient re-interprets every view it receives".into());
        }
```

The existing `--listen requires at least one --component` check at `config.rs:96-98` stays. It is now implied by the new rule, because `--listen` already requires `--store-uri`, and it is kept because it names the flag the operator actually typed.

Add two tests to `crates/altcanton-participant/tests/config.rs`:

```rust
/// Decision 4. A store-backed node is a recipient, and a recipient that cannot
/// re-interpret rejects every view it receives under `conformance`. Failing at
/// startup is what replaces that silence.
#[test]
fn store_uri_requires_a_component() {
    let err = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--parties", "alice",
         "--store-uri", "neo4j://127.0.0.1:7687"]
            .map(String::from),
    )
    .unwrap_err();
    assert!(err.contains("--component"), "{err}");
}

/// The rule this replaces refused exactly this shape. A recipient with no
/// submission service still needs its components.
#[test]
fn a_component_without_listen_is_now_accepted() {
    let cfg = ParticipantConfig::parse(
        ["--id", "p1", "--synchronizer", "http://127.0.0.1:1", "--parties", "alice",
         "--store-uri", "neo4j://127.0.0.1:7687", "--component", "pkg=/tmp/x.wasm"]
            .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.components.len(), 1);
}
```

**Check for existing tests asserting the old rule before you write these.** `grep -n 'component requires\|requires --listen' crates/altcanton-participant/tests/config.rs` — rewrite whatever it finds rather than leaving a test that asserts the retired behaviour.

- [ ] **Step 5: Run them, watch them pass**

```sh
cargo test -p altcanton-participant --test config; echo $?
cargo test -p altcanton-model; echo $?
```

- [ ] **Step 6: Prove they can fail**

Delete the `!party_map.parties_of(&mediator, 0).is_empty()` arm. `a_mediator_identifier_that_is_also_a_map_value_is_refused` goes red and no other test does. Restore. Repeat for the `mediator == id` arm and `listen_requires_the_party_map`, and for decision 4's new rule and `store_uri_requires_a_component`.

- [ ] **Step 7: Commit**

```sh
git add crates/altcanton-model/src/topology.rs crates/altcanton-participant/src/config.rs \
        crates/altcanton-participant/tests/config.rs
git commit
```

```
Give the participant the party map and the mediator's identifier

Section 13 assigns both to the participant's own configuration, and the
submitter cannot address a single envelope without the map. --party-map is
required with --listen, because that flag is what makes a node a submitter.
The mediator's identifier gets this node's own copy of SyncConfig's
collision check, against the map and against --id.

Section 19 point 14 of the 3d design.
```

---

### Task 4: The submitter builds its own `ContractIndex`

§19's nineteenth point. §8's third step has the submitter decompose the transaction. `decompose` takes a `ContractIndex` and **nothing in production builds one to give it** — every `decompose` caller today is a test that fills the index by hand.

**Say it that precisely, because two production sites do build a `ContractIndex`.** `checks.rs:150` and `grounding.rs:135` each build one from a view's own declared input contracts, to front a `LayeredStore`. Those indexes describe a view that already exists; the one this task builds describes contracts a transaction is about to reference, and it comes from the store. §19's nineteenth point says "nothing in production builds one", which reads as the wider claim and is false as written.

**The store already answers the question.** `Neo4jStore::resolve_contract` (`crates/altcanton-store/src/reads.rs`) returns a code ref, the create arguments, the signatories and the observers. Those are every field `InputContract` holds.

**A missing row is a fault, not an absent entry.** `require_inputs` (`decompose.rs:116`) answers `MissingInput` for a target the index cannot place, and **that guard is the only thing that catches it**. `ContractIndex`'s own `LedgerStore` arm (`view.rs:123`) answers `Ok` with an empty signatory list and an empty observer list for an id it does not hold, and nothing downstream errors. A submitter that skipped a missing target would build a view that omits that contract's stakeholders, `action_roles` would record no informee for it, and the view would address nobody on that contract's behalf.

**Only the targets the transaction does not create.** A transaction's own creates reach `decompose` through the tree, and `require_inputs` skips a target the transaction creates locally. Reading those from the store would fail, because the store has never heard of them.

**Files:**
- Create: `crates/altcanton-participant/src/request.rs` — `contract_index` and `IndexError`.
- Modify: `crates/altcanton-participant/src/lib.rs` — declare the module.
- Test: `crates/altcanton-participant/tests/request_index.rs` — create; three tests against a real Neo4j container.

**Interfaces:**
- Consumes: nothing from earlier tasks.
- Produces:
  - `pub async fn contract_index(store: &Neo4jStore, tx: &Transaction) -> Result<ContractIndex, IndexError>`
  - `pub enum IndexError { Store(StoreError), Missing(ContractId) }`, with `Display` naming the contract.

- [ ] **Step 1: Write the three failing tests**

Create `crates/altcanton-participant/tests/request_index.rs`. §16's "The submitter's contract index" paragraph is the source, and it says which of the three matters most.

```rust
//! §19 point 19: the submitter reads each input contract from its own store.
//!
//! Needs Docker, so this crate runs with `-- --test-threads=1`.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use altcanton_participant::request::{contract_index, IndexError};
use altcanton_store::Neo4jStore;
use altcanton_validation::decompose;
use altcanton_view::ParticipantStore;
use testcontainers_modules::neo4j::{Neo4j, Neo4jImage};
use testcontainers_modules::testcontainers::{runners::AsyncRunner, ContainerAsync};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

async fn start_store() -> (ContainerAsync<Neo4jImage>, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect("p1", &uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

/// One create, applied, so the store holds the contract the next transaction
/// exercises. `apply_views` is Task 6's; until then a create goes in through
/// `apply_sequenced`, which is the entry point the pilot kept for exactly this.
async fn commit_a_create(store: &ParticipantStore, cid: &str) {
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![p("alice")],
        roots: vec![Action::Create(Create {
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(p("alice")),
            observers: vec![p("bob")],
            arguments: fm! {"amount" => 7i64},
        })],
    };
    altcanton_view::apply_sequenced(store, 0, &tx, &[p("alice")]).await.unwrap();
}

fn an_exercise_on(target: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![p("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId(target.into()),
            choice: "Archive".into(),
            actors: NonEmpty::one(p("alice")),
            choice_observers: vec![],
            argument: fm! {},
            consuming: true,
            consequences: vec![],
        })],
    }
}

/// The index carries the contract's stakeholders, so `decompose` reads them
/// rather than guessing an empty set.
#[tokio::test]
async fn a_transaction_exercising_a_held_contract_decomposes() {
    let (_c, store) = start_store().await;
    commit_a_create(&store, "c0").await;
    let tx = an_exercise_on("c0");

    let index = contract_index(&store.inner, &tx).await.unwrap();
    assert_eq!(
        index.get(&ContractId("c0".into())).map(|i| i.signatories.clone()),
        Some(vec![p("alice")])
    );
    assert_eq!(
        index.get(&ContractId("c0".into())).map(|i| i.observers.clone()),
        Some(vec![p("bob")])
    );
    let views = decompose(&tx, &index).unwrap();
    assert_eq!(views.len(), 1);
}

/// **This is the one that matters.** An index built by skipping a missing row
/// decomposes against a contract nobody holds: `ContractIndex`'s `LedgerStore`
/// arm answers `Ok` with empty stakeholders, so the view would address nobody
/// on that contract's behalf and no check anywhere would notice.
#[tokio::test]
async fn a_transaction_exercising_a_contract_the_store_does_not_hold_fails_and_names_it() {
    let (_c, store) = start_store().await;
    let tx = an_exercise_on("missing-one");

    let err = contract_index(&store.inner, &tx).await.unwrap_err();
    assert!(matches!(&err, IndexError::Missing(id) if id.0 == "missing-one"), "{err:?}");
    assert!(err.to_string().contains("missing-one"), "{err}");
}

/// A transaction's own creates reach `decompose` through the tree, and
/// `require_inputs` skips a locally created target. Reading one from the store
/// would fail, because the store has never heard of it — which is exactly what
/// this store proves, holding nothing at all.
#[tokio::test]
async fn an_exercise_on_a_locally_created_contract_needs_no_store_row() {
    let (_c, store) = start_store().await;
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![p("alice")],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("local".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(p("alice")),
            observers: vec![],
            arguments: fm! {"amount" => 1i64},
        }),
        Action::Exercise(Exercise {
            target: ContractId("local".into()),
            choice: "Archive".into(),
            actors: NonEmpty::one(p("alice")),
            choice_observers: vec![],
            argument: fm! {},
            consuming: true,
            consequences: vec![],
        })],
    };

    let index = contract_index(&store.inner, &tx).await.unwrap();
    assert!(index.get(&ContractId("local".into())).is_none());
    assert_eq!(decompose(&tx, &index).unwrap().len(), 2);
}
```

- [ ] **Step 2: Run them, watch them fail**

```sh
cargo test -p altcanton-participant --test request_index -- --test-threads=1; echo $?
```

Expect `unresolved import altcanton_participant::request`. That is the failure.

- [ ] **Step 3: Write the module**

Create `crates/altcanton-participant/src/request.rs`:

```rust
//! §8's third and fourth steps: what a submitter builds before it submits.
//!
//! Two halves. `contract_index` reads each input contract from this
//! participant's own store, which is what `decompose` needs and what nothing
//! in production built before (§19 point 19). `confirmation_request` turns the
//! views into one envelope per recipient participant plus the informee tree,
//! addressed to the mediator (§8's fourth step).
//!
//! Neither half talks to the sequencer. `submission.rs` does that, so both
//! halves are testable without tonic.

use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, PartyId};
use altcanton_store::Neo4jStore;
use altcanton_validation::{ContractIndex, InputContract, StoreError};
use std::collections::BTreeSet;

/// Why a submitter cannot build its index.
///
/// **`Missing` is a fault and not an absent entry.** `ContractIndex`'s own
/// `LedgerStore` arm (`view.rs:123`) answers `Ok` with an empty signatory list
/// for an id it does not hold, and nothing downstream errors. So a submitter
/// that inserted nothing for a missing row would build a view that omits that
/// contract's stakeholders, `action_roles` would record no informee for it,
/// and the view would address nobody on that contract's behalf. §9's checks run
/// at the recipient, and a recipient never receives the envelope it was left
/// out of.
#[derive(Debug)]
pub enum IndexError {
    Store(StoreError),
    Missing(ContractId),
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IndexError::Store(e) => write!(f, "{e}"),
            IndexError::Missing(id) => {
                write!(f, "this participant's store holds no contract {}", id.0)
            }
        }
    }
}

impl std::error::Error for IndexError {}

/// §19 point 19. Every target this transaction exercises or fetches, and does
/// not itself create, read from this participant's own store.
///
/// **`require_inputs` (`decompose.rs:116`) is the backstop, not the guard.** It
/// catches a target this function left out, and it can only do that because
/// this function leaves one out rather than inserting an empty entry.
pub async fn contract_index(
    store: &Neo4jStore,
    tx: &Transaction,
) -> Result<ContractIndex, IndexError> {
    let created: BTreeSet<String> = tx
        .preorder()
        .iter()
        .filter_map(|(_, a)| match a {
            Action::Create(c) => Some(c.contract_id.0.clone()),
            _ => None,
        })
        .collect();
    let mut index = ContractIndex::new();
    // One row per target, however many actions name it.
    let mut read: BTreeSet<String> = BTreeSet::new();
    for (_, a) in tx.preorder() {
        let target = match a {
            Action::Exercise(ex) => &ex.target,
            Action::Fetch(f) => &f.target,
            Action::Create(_) => continue,
        };
        // A target this transaction creates reaches `decompose` through the
        // tree. The store has never heard of it, so reading it would fail.
        if created.contains(&target.0) || !read.insert(target.0.clone()) {
            continue;
        }
        let row = store
            .resolve_contract(target)
            .await
            .map_err(IndexError::Store)?
            .ok_or_else(|| IndexError::Missing(target.clone()))?;
        index.insert(InputContract {
            contract_id: target.clone(),
            code_ref: row.code_ref,
            signatories: row.signatories.into_iter().map(PartyId).collect(),
            observers: row.observers.into_iter().map(PartyId).collect(),
            arguments: row.arguments,
        });
    }
    Ok(index)
}
```

Declare it in `crates/altcanton-participant/src/lib.rs`, in the existing alphabetical list:

```rust
pub mod request;
```

- [ ] **Step 4: Run them, watch them pass**

```sh
cargo test -p altcanton-participant --test request_index -- --test-threads=1; echo $?
```

- [ ] **Step 5: Prove the second test can fail**

Change the `.ok_or_else(...)` into a `continue` on `None`, which is exactly the defect §19's nineteenth point describes. `a_transaction_exercising_a_contract_the_store_does_not_hold_fails_and_names_it` must go red, and the other two must stay green. Restore.

Then change `created.contains(&target.0) ||` to `false &&`. `an_exercise_on_a_locally_created_contract_needs_no_store_row` must go red alone. Restore.

- [ ] **Step 6: Commit**

```sh
git add crates/altcanton-participant/src/request.rs crates/altcanton-participant/src/lib.rs \
        crates/altcanton-participant/tests/request_index.rs
git commit
```

```
Build the submitter's contract index from its own store

decompose takes a ContractIndex and nothing in production built one: every
caller was a test filling it by hand. The submitter walks the transaction's
preorder, skips the targets the transaction creates itself, and reads one
row per remaining target through Neo4jStore::resolve_contract. A missing
row is an error rather than an absent entry, because ContractIndex answers
a missing id with empty stakeholders and nothing downstream notices.

Section 19 point 19 of the 3d design.
```

---

### Task 5: The submitter sends a confirmation request

§8's steps 3 to 5. The submission service stops broadcasting a `Transaction` and starts addressing envelopes.

**Every informee must resolve, plain as well as confirming.** §10 checks only the confirming ones, so a plain informee the map cannot place would receive nothing while the transaction commits, and no check anywhere would notice. The submitter rejects the command locally, before submitting, naming the party it cannot place.

**The mediator's envelope carries the informee tree, and it is addressed.** `mediator::handle_payload` acts only on an envelope naming the mediator, so a broadcast tree would be ignored.

**Addressing reads topology at sequence 0**, for the same reason Task 2's check does: the sequencer has not yet assigned this request a sequence. The issue Task 2 filed covers both.

**Files:**
- Modify: `crates/altcanton-participant/src/request.rs` — add `confirmation_request`, `RequestError` and `all_views`.
- Modify: `crates/altcanton-participant/src/submission.rs:148-172`, `:236-274` — the service takes the map and the mediator, and submits a batch.
- Modify: the four `SubmissionService::new` sites.
- Test: `crates/altcanton-participant/tests/request_envelopes.rs` — create; five tests, no store and no tonic. The fifth is the addressing half of §19 point 14's accept, which Task 2 Step 6 defers here.

**Interfaces:**
- Consumes: `contract_index` and `IndexError` from Task 4; `ParticipantConfig::party_map` and `::mediator` from Task 3.
- Produces:
  - `pub fn confirmation_request(views: &[View], submitters: &[PartyId], topo: &Topology, mediator: &str) -> Result<(Hash, Vec<Envelope>), RequestError>` — the root hash and the batch.
  - `pub enum RequestError { Unplaceable(PartyId) }`
  - `SubmissionService::new(id, parties, party_map, mediator, store, components, sequencer, outcomes)`.

- [ ] **Step 1: Write the five failing tests**

Create `crates/altcanton-participant/tests/request_envelopes.rs`:

```rust
//! §8's fourth step: one envelope per recipient participant, plus the informee
//! tree addressed to the mediator.
//!
//! No store and no tonic here. `confirmation_request` reads views, a party map
//! and a name, and every one of those a test can build.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_participant::request::{confirmation_request, RequestError};
use altcanton_proto::confirmation::{decode_informee_tree_bytes, decode_view_envelope_bytes};
use altcanton_validation::{decompose, ContractIndex};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

/// One create signed by alice and observed by bob. Both are informees of the
/// one view, so the request addresses two participants and the mediator.
fn two_party_views() -> (Vec<altcanton_validation::View>, Vec<PartyId>) {
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![p("alice")],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(p("alice")),
            observers: vec![p("bob")],
            arguments: fm! {"amount" => 1i64},
        })],
    };
    let views = decompose(&tx, &ContractIndex::new()).unwrap();
    (views, tx.submitters.clone())
}

fn map() -> Topology { Topology::parse("alice=alice-node,bob=bob-node").unwrap() }

#[tokio::test]
async fn the_tree_goes_to_the_mediator_and_one_envelope_goes_to_each_recipient() {
    let (views, submitters) = two_party_views();
    let (_root, envelopes) = confirmation_request(&views, &submitters, &map(), "mediator").unwrap();

    let recipients: Vec<Vec<String>> =
        envelopes.iter().map(|e| e.recipients.clone()).collect();
    assert_eq!(
        recipients,
        vec![
            vec!["mediator".to_string()],
            vec!["alice-node".to_string()],
            vec!["bob-node".to_string()],
        ]
    );
    // No envelope broadcasts. A broadcast reaches every subscriber, which is
    // the thing this whole branch exists to stop.
    assert!(envelopes.iter().all(|e| !e.recipients.is_empty()));
}

#[tokio::test]
async fn the_mediators_envelope_decodes_as_a_tree_and_a_recipients_as_an_envelope() {
    let (views, submitters) = two_party_views();
    let (root, envelopes) = confirmation_request(&views, &submitters, &map(), "mediator").unwrap();

    let tree = decode_informee_tree_bytes(&envelopes[0].payload).unwrap();
    assert_eq!(tree.root_hash, root);
    assert_eq!(tree.views.len(), 1);

    let env = decode_view_envelope_bytes(&envelopes[1].payload).unwrap();
    assert_eq!(env.root_hash, root);
    assert_eq!(env.tops.len(), 1);
    assert_eq!(env.submitters, submitters);
}

/// §8's fourth step. §10 checks only the confirming parties, so a plain
/// informee the map cannot place would receive nothing while the transaction
/// committed, and no check anywhere would notice.
#[tokio::test]
async fn a_plain_informee_the_map_cannot_place_is_refused_before_submitting() {
    let (views, submitters) = two_party_views();
    // bob is an observer of the create, so he is a plain informee of the view.
    let partial = Topology::parse("alice=alice-node").unwrap();
    let err = confirmation_request(&views, &submitters, &partial, "mediator").unwrap_err();
    assert!(matches!(&err, RequestError::Unplaceable(party) if party.0 == "bob"), "{err:?}");
    assert!(err.to_string().contains("bob"), "{err}");
}

/// Two parties on one participant get one envelope between them, not two.
/// §6.5 addresses an envelope to a participant, over the union of its parties.
#[tokio::test]
async fn two_parties_on_one_participant_share_one_envelope() {
    let (views, submitters) = two_party_views();
    let together = Topology::parse("alice=one-node,bob=one-node").unwrap();
    let (_root, envelopes) = confirmation_request(&views, &submitters, &together, "mediator").unwrap();
    assert_eq!(envelopes.len(), 2, "the mediator's, and one shared recipient's");
    assert_eq!(envelopes[1].recipients, vec!["one-node".to_string()]);
}

/// **The other half of the accept in §19 point 14**, and the half that makes
/// it an accept. `a_node_whose_own_row_is_right_subscribes_whatever_else_its_map_says`
/// in `altcanton-sync/tests/subscribe_declaration.rs` shows the synchronizer
/// admitting a node whose map is wrong about *another* participant. This shows
/// what that admission permits: the node addresses bob's view to itself, and
/// bob never receives it.
///
/// **Nothing anywhere catches this.** The subscribe check reads one row, and
/// for a plain informee §10 checks nothing either. §20 carries the gap and the
/// topology ledger is what closes it. A reader who closes it turns this test
/// red on purpose.
#[tokio::test]
async fn a_wrong_row_for_another_participant_misroutes_its_view() {
    let (views, submitters) = two_party_views();
    // alice=p1 is right, and p1 is the node doing the addressing. bob=p1 is
    // wrong — the synchronizer's own map puts bob on bob-node — and the
    // subscribe check never reads bob's row from p1.
    let wrong = Topology::parse("alice=p1,bob=p1").unwrap();
    let (_root, envelopes) = confirmation_request(&views, &submitters, &wrong, "mediator").unwrap();

    let recipients: Vec<Vec<String>> = envelopes.iter().map(|e| e.recipients.clone()).collect();
    assert_eq!(
        recipients,
        vec![vec!["mediator".to_string()], vec!["p1".to_string()]],
        "bob's view is addressed to p1 and bob-node receives nothing"
    );
    assert!(
        !envelopes.iter().any(|e| e.recipients.contains(&"bob-node".to_string())),
        "the misrouting is the point: no envelope reaches bob's real host"
    );
}
```

- [ ] **Step 2: Run them, watch them fail**

```sh
cargo test -p altcanton-participant --test request_envelopes -- --test-threads=1; echo $?
```

Expect `cannot find function confirmation_request`.

- [ ] **Step 3: Write `confirmation_request`**

Append to `crates/altcanton-participant/src/request.rs`, and extend its imports with `altcanton_model::Topology`, `altcanton_proto::confirmation::{encode_informee_tree_bytes, encode_view_envelope_bytes}`, `altcanton_proto::Envelope`, `altcanton_validation::hash::Hash`, `altcanton_validation::{envelope_for, informee_tree, View}` and `std::collections::BTreeMap`.

```rust
/// Why a submitter cannot address its request.
///
/// One variant, and it is §8's fourth step: **every informee must resolve,
/// plain as well as confirming.** §10 checks the confirming ones alone, so a
/// plain informee the map cannot place would receive nothing while the
/// transaction committed, and no check anywhere would notice.
#[derive(Debug)]
pub enum RequestError {
    Unplaceable(PartyId),
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RequestError::Unplaceable(p) => write!(
                f,
                "this participant's --party-map places no participant for informee {}",
                p.0
            ),
        }
    }
}

impl std::error::Error for RequestError {}

/// §8's fourth step. The informee tree addressed to the mediator, then one
/// view envelope per recipient participant. Returns the transaction's root
/// hash beside the batch, because the caller waits on that hash.
///
/// **The mediator's envelope is addressed and never broadcast.**
/// `mediator::handle_payload` acts only on an envelope naming the mediator, so
/// a broadcast tree would be read by nobody.
///
/// **Topology is read at sequence 0.** The sequencer has not assigned this
/// request a sequence yet, and `hosts` ignores the argument today. Task 2's
/// issue #NNN — the number Task 2 step 1 returned — carries what a topology ledger would cost here.
pub fn confirmation_request(
    views: &[View],
    submitters: &[PartyId],
    topo: &Topology,
    mediator: &str,
) -> Result<(Hash, Vec<Envelope>), RequestError> {
    // The parties each participant hosts, over every view in the transaction.
    // A `BTreeMap` of `BTreeSet`s, so the envelope order is the participants'
    // own order and a test can name it.
    let mut by_participant: BTreeMap<String, BTreeSet<PartyId>> = BTreeMap::new();
    for v in all_views(views) {
        for inf in &v.informees {
            let host = topo
                .hosts(&inf.party, 0)
                .ok_or_else(|| RequestError::Unplaceable(inf.party.clone()))?;
            by_participant.entry(host.to_string()).or_default().insert(inf.party.clone());
        }
    }

    let tree = informee_tree(views, submitters);
    let root_hash = tree.root_hash;
    let mut envelopes = vec![Envelope::to(
        vec![mediator.to_string()],
        encode_informee_tree_bytes(&tree),
    )];
    for (participant, parties) in by_participant {
        // §6.5's addressing: the maximal views whose informees meet this
        // participant's parties, each with its own spine. The subviews travel
        // inside them, so no view is sent twice.
        let env = envelope_for(views, submitters, &parties);
        envelopes.push(Envelope::to(vec![participant], encode_view_envelope_bytes(&env)));
    }
    Ok((root_hash, envelopes))
}

/// Every view of the transaction, parents before their own subviews. The same
/// order `informee_tree` walks, though nothing here depends on the order.
fn all_views(roots: &[View]) -> Vec<&View> {
    fn push<'a>(v: &'a View, out: &mut Vec<&'a View>) {
        out.push(v);
        for s in &v.subviews {
            push(&s.view, out);
        }
    }
    let mut out = Vec::new();
    for v in roots {
        push(v, &mut out);
    }
    out
}
```

- [ ] **Step 4: Run them, watch them pass**

```sh
cargo test -p altcanton-participant --test request_envelopes -- --test-threads=1; echo $?
```

- [ ] **Step 5: Make the submission service build and submit the request**

In `crates/altcanton-participant/src/submission.rs`, add two fields to `SubmissionService` and two arguments to `new`:

```rust
pub struct SubmissionService {
    id: String,
    parties: Vec<String>,
    /// §13's party map. The submitter resolves every recipient through it, and
    /// §19 point 14 records why it is configuration rather than an RPC.
    party_map: altcanton_model::Topology,
    /// §13's mediator identifier, the name the informee tree is addressed to.
    mediator: String,
    store: Neo4jStore,
    components: Vec<(String, PathBuf)>,
    sequencer: SequencerClient<Channel>,
    // **Unchanged in this task.** Task 8 rekeys this channel to
    // `(Hash, u64, ApplyOutcome)`, because a verdict is a later sequence than
    // the request and a wait keyed on the request's sequence would never
    // resolve. It cannot change here: the producer is the apply loop, which
    // Task 7 has not written yet, and the two ends cannot disagree about the
    // channel's type for even one commit.
    outcomes: Receiver<(u64, ApplyOutcome)>,
}
```

Replace the submit block at `submission.rs:255-274` with:

```rust
            // §8's third step: build the index this decomposition needs. It
            // reads the store, so it runs outside `block_in_place` — which
            // holds no borrow across an await by construction.
            let index = crate::request::contract_index(&self.store, &txn)
                .await
                .map_err(|e| Status::failed_precondition(format!("{e}")))?;
            // §8's third step, second half. `require_inputs` is the backstop:
            // `contract_index` has already failed for a target it could not
            // read, with a message naming the contract.
            let views = altcanton_validation::decompose(&txn, &index)
                .map_err(|e| Status::failed_precondition(format!("cannot decompose: {e}")))?;
            // §8's fourth step. A party the map cannot place is a local
            // rejection, before anything is sequenced.
            let (root_hash, envelopes) = crate::request::confirmation_request(
                &views,
                &txn.submitters,
                &self.party_map,
                &self.mediator,
            )
            .map_err(|e| Status::failed_precondition(format!("{e}")))?;

            // Subscribe before submitting, and only after interpreting. The race
            // cannot begin until the sequencer holds the request.
            let mut rx = self.outcomes.resubscribe();
            let mut client = self.sequencer.clone();
            let sequence = crate::client::submit(&mut client, self.id.clone(), envelopes)
                .await
                .map_err(|e| Status::unavailable(format!("the sequencer refused it: {e}")))?;
            tracing::Span::current().record("seq", sequence);
            *sequenced_at.lock().expect("not poisoned: nothing panics holding it") = Some(sequence);
            tracing::info!(node = %self.id, seq = sequence, root_hash = %root_hash, "submitted");

            let outcome = wait_for_outcome(&mut rx, sequence).await?;
            Ok(Response::new(response_of(sequence, outcome)))
```

**`Envelope` leaves `submission.rs`'s imports with the broadcast.** Line 54 imports it, and line 265 is its only use — the very line this step replaces, because `confirmation_request` builds the envelopes now. Drop `Envelope` from that `use`; keep `codec`, which `args_of` still needs.

Update the four `SubmissionService::new` call sites: `src/main.rs:107`, `examples/demo_layer3.rs:464` (through `start_submission`'s own signature), `tests/apply_loop.rs:248` and `tests/submission_events.rs:104`. Each passes a `Topology` and a mediator name. The two test sites pass `Topology::parse("alice=p1").unwrap()` and `"mediator"`.

- [ ] **Step 6: Run the crate**

```sh
cargo test -p altcanton-participant -- --test-threads=1; echo $?
```

**Expect failures, and expect exactly these.** Every test that submits through the service and waits for an outcome now hangs or fails: nothing decodes a `ViewEnvelope` yet, so no apply loop answers. `tests/submission_events.rs` and the submission tests in `tests/apply_loop.rs` are the affected files. **Record which tests fail and paste the list into the commit body.** Tasks 7 and 8 turn them green again, and a task that leaves a red suite must say which tests are red and why.

- [ ] **Step 7: Prove the new assertions can fail**

Make `confirmation_request` broadcast the tree — `Envelope::broadcast(...)` in place of `Envelope::to(vec![mediator...])`. `the_tree_goes_to_the_mediator_and_one_envelope_goes_to_each_recipient` goes red alone. Restore.

Make the informee loop skip a party the map cannot place, with `let Some(host) = ... else { continue };`. `a_plain_informee_the_map_cannot_place_is_refused_before_submitting` goes red alone. Restore.

- [ ] **Step 8: Commit**

```sh
git add crates/altcanton-participant/src/request.rs crates/altcanton-participant/src/submission.rs \
        crates/altcanton-participant/src/main.rs crates/altcanton-participant/tests/request_envelopes.rs \
        crates/altcanton-participant/tests/apply_loop.rs \
        crates/altcanton-participant/tests/submission_events.rs \
        crates/altcanton-participant/examples/demo_layer3.rs
git commit
```

```
Have the submitter address a confirmation request

The submission service stops broadcasting a Transaction. It builds the
contract index, decomposes, and sends the informee tree to the mediator
plus one view envelope per recipient participant. Every informee must
resolve through this node's own party map, plain as well as confirming:
section 10 checks only the confirming ones, so an unplaceable plain
informee would receive nothing while the transaction committed.

The suite is red between here and the task that answers the mediator.
<paste the failing test list from step 6>

Section 8 steps 3 to 5 of the 3d design.
```

---

### Task 6: `altcanton-view` applies views, and the `Transaction` node carries the root hash

§11's write half, and §19's tenth point.

**Everything a recipient receives is witnessed, so `apply_views` runs no projection.** §6.5 delivers a maximal view to a participant hosting one of its informees, and `walk_indexed`'s ancestor rule makes every action below it witnessed by that same party. `apply_sequenced` projects because it receives the whole transaction; this path receives only its own subtrees.

**The `Transaction` node's `seed` becomes `root_hash`, per decision 2.** The submission seed never reaches a recipient. `write_projection` therefore takes `Option<Hash>`: `Some` writes the participant's B2 shape, and `None` writes today's shape for `apply_sequenced`, which the pilot kept as a test-only entry point.

**Files:**
- Modify: `crates/altcanton-view/src/pipeline.rs:30-37` — `ApplyOutcome::PartiallyApplied`.
- Modify: `crates/altcanton-view/src/pipeline.rs:289-320` — `write_projection` takes `Option<Hash>`.
- Modify: `crates/altcanton-view/src/pipeline.rs` — add `apply_views`.
- Modify: `crates/altcanton-view/src/lib.rs` — export it.
- Modify: `crates/altcanton-proto/proto/participant.proto:60-66` — `Outcome` gains `PARTIALLY_APPLIED = 4;`.
- Modify: `crates/altcanton-participant/src/submission.rs:139-146` — `response_of` maps the new case.
- Modify: `crates/altcanton-participant/src/run.rs:133-150` — **the apply loop's `match &outcome` is exhaustive over three variants.** Adding a fourth stops `altcanton-participant` compiling until this arm exists, so it belongs in this task and not in Task 7.
- Modify: `docs/demo-cypher.md` — the `Transaction` node's shape, and decision 5's `[:ACTION {index}]`.
- Test: `crates/altcanton-view/tests/pipeline.rs` — four new tests.

**Interfaces:**
- Consumes: nothing from earlier tasks.
- Produces:
  - `pub async fn apply_views(store: &ParticipantStore, seq: u64, root_hash: Hash, submitters: &[PartyId], subtrees: Vec<Action>, discarded: usize) -> Result<ApplyOutcome, StoreError>`
  - `ApplyOutcome::PartiallyApplied { discarded: usize }`

- [ ] **Step 1: Write the four failing tests**

Append to `crates/altcanton-view/tests/pipeline.rs`. **Read its helpers before you write anything** — an earlier draft of this plan called four that do not exist. Measured at `4f24fc3` with `grep -n '^async fn \|^fn ' crates/altcanton-view/tests/pipeline.rs`, the file has:

| Helper | Signature |
|---|---|
| `start` | `async fn start() -> (impl Sized, ParticipantStore)` — **not** `start_store` |
| `create_tx` | `fn create_tx(cid: &str, sig: &str) -> Transaction` |
| `archive_tx` | `fn archive_tx(cid: &str, sig: &str) -> Transaction` |
| `create_then_consume_tx` | `fn create_then_consume_tx(cid: &str, sig: &str) -> Transaction` |
| `create_with_payload` | `fn create_with_payload(cid: &str, sig: &str, args: FieldMap) -> Transaction` |
| `count_rel` | `async fn count_rel(store: &ParticipantStore, rel: &str) -> i64` |
| `count_label` | `async fn count_label(store: &ParticipantStore, label: &str) -> i64` |

**There is no `p()`, no `a_create()`, no `start_store()`, and `Hash` is not imported.** The file's only `altcanton-validation` import is `ReasonCode`. So this step adds, beside the existing helpers:

```rust
use altcanton_validation::Hash;

fn p(s: &str) -> PartyId { PartyId(s.into()) }

/// One root create, as an `Action` rather than a `Transaction`: `apply_views`
/// takes reassembled subtrees, not a transaction.
fn a_create_action(cid: &str) -> Action {
    Action::Create(Create {
        contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(p("alice")),
        observers: vec![],
        arguments: fm! {"amount" => 1i64},
    })
}
```

The tests below already call `start()` and `count_label(&store, "Created")`, which are the file's real helpers. **`start_store` is `tests/apply_loop.rs`'s name and `tests/request_index.rs`'s, not this file's** — the two are easy to confuse, and an earlier draft of this plan called the wrong one here. **Check each import the two new helpers need is already at the top of the file** — `Action`, `Create`, `ContractId`, `CodeRef`, `NonEmpty`, `PartyId` and `fm!` — and add whatever is missing.

```rust
/// §19 point 10. The participant's node carries the root hash, and it carries
/// no seed: a ViewEnvelope holds one node seed per core action and no
/// transaction seed, so this path could only ever write a lie there.
#[tokio::test]
async fn apply_views_writes_the_root_hash_and_no_seed() {
    let (_c, store) = start().await;
    let root = Hash([7u8; 32]);
    let out = apply_views(&store, 0, root, &[p("alice")], vec![a_create_action("c0")], 0)
        .await
        .unwrap();
    assert_eq!(out, ApplyOutcome::Applied);

    let mut rows = store
        .inner
        .graph
        .execute(neo4rs::query(
            "MATCH (t:Transaction {offset:0}) RETURN t.root_hash AS rh, t.seed AS seed",
        ))
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert_eq!(row.get::<Vec<u8>>("rh").unwrap(), root.0.to_vec());
    assert!(row.get::<Vec<u8>>("seed").is_err(), "the participant's node carries no seed");
}

/// §11: a transaction this participant applied in part is neither applied
/// whole nor skipped, and the outcome names that case.
#[tokio::test]
async fn a_partly_applied_transaction_reports_how_many_views_went() {
    let (_c, store) = start().await;
    let out = apply_views(&store, 0, Hash([1u8; 32]), &[p("alice")],
        vec![a_create_action("kept")], 2).await.unwrap();
    assert_eq!(out, ApplyOutcome::PartiallyApplied { discarded: 2 });

    assert_eq!(count_label(&store, "Created").await, 1, "only the subtree that passed is written");
}

/// A participant whose every view failed writes nothing and still moves its
/// watermark. Left behind, the next sequence reads as a hole and the node
/// stops for a delivery that was never missed.
#[tokio::test]
async fn every_view_discarded_writes_nothing_and_still_advances_the_watermark() {
    let (_c, store) = start().await;
    let out = apply_views(&store, 0, Hash([2u8; 32]), &[p("alice")], vec![], 3).await.unwrap();
    assert_eq!(out, ApplyOutcome::PartiallyApplied { discarded: 3 });
    assert_eq!(count_label(&store, "Created").await, 0);
    assert_eq!(count_label(&store, "Transaction").await, 0);
    assert_eq!(store.applied_seq().await.unwrap(), 0);
}

/// `apply_sequenced` keeps today's node shape. The pilot kept that entry point
/// as a test-only one, and this is the assertion that says the two shapes are
/// deliberate rather than accidental.
#[tokio::test]
async fn apply_sequenced_still_writes_a_seed_and_no_root_hash() {
    let (_c, store) = start().await;
    apply_sequenced(&store, 0, &create_tx("c0", "alice"), &[p("alice")]).await.unwrap();
    let mut rows = store
        .inner
        .graph
        .execute(neo4rs::query(
            "MATCH (t:Transaction {offset:0}) RETURN t.seed AS seed, t.root_hash AS rh",
        ))
        .await
        .unwrap();
    let row = rows.next().await.unwrap().unwrap();
    assert!(row.get::<Vec<u8>>("seed").is_ok());
    assert!(row.get::<Vec<u8>>("rh").is_err());
}
```

- [ ] **Step 2: Run them, watch them fail**

```sh
cargo test -p altcanton-view -- --test-threads=3; echo $?
```

Expect `cannot find function apply_views` and `no variant PartiallyApplied`.

- [ ] **Step 3: Widen `ApplyOutcome` and `write_projection`**

`crates/altcanton-view/src/pipeline.rs`:

```rust
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ApplyOutcome {
    Applied,
    /// §11. Some views passed this participant's own checks and some did not,
    /// so the transaction is neither applied whole nor skipped. `discarded`
    /// counts the views that went, and the apply loop's event reports it. One
    /// warning per transaction would hide how much of it went.
    PartiallyApplied { discarded: usize },
    /// §11 removes this outcome's "did not witness it" cause: a non-informee
    /// receives no envelope. The undecodable-payload cause stays, and
    /// `record_skipped`'s watermark bookkeeping stays with it.
    Skipped,
    /// The reason code and its free text, per §7.2.
    Rejected(ViewRejection),
}
```

Change `write_projection`'s signature and its first write. **The note about `root_hash` goes in the function's own doc comment and not on the parameter** — rustc rejects a `///` on a function parameter outright, with `error: documentation comments cannot be applied to function parameters`, and no file in this repo does it:

```rust
/// Materialize the witnessed sub-DAG.
///
/// **`root_hash` selects the `Transaction` node's shape, per §19 point 10.**
/// `Some` is the participant's B2 node: it carries the transaction's root hash
/// and no seed, because a `ViewEnvelope` carries no transaction seed and this
/// path could only write a lie there. `None` is today's shape, and
/// `apply_sequenced` is its only caller — a test-only entry point the pilot
/// kept on 2026-09-06.
async fn write_projection(
    store: &ParticipantStore,
    seq: u64,
    tx: &Transaction,
    witnessed: &BTreeSet<usize>,
    snapshot: &altcanton_store::SnapshotStore,
    root_hash: Option<altcanton_validation::Hash>,
) -> Result<(), StoreError> {
```

and, in place of the single `CREATE (t:Transaction ...)` at line 318:

```rust
    match root_hash {
        Some(h) => {
            txn.run(query(
                "CREATE (t:Transaction {offset:$s, root_hash:$rh, tmp_offset:$s, tmp_tx:true})",
            )
            .param("s", s)
            .param("rh", h.0.to_vec()))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        }
        None => {
            txn.run(query(
                "CREATE (t:Transaction {offset:$s, seed:$seed, tmp_offset:$s, tmp_tx:true})",
            )
            .param("s", s)
            .param("seed", tx.seed.0.to_vec()))
            .await
            .map_err(|e| StoreError::Backend(e.to_string()))?;
        }
    }
```

`apply_sequenced`'s call at line 199 becomes `write_projection(store, seq, tx, &witnessed, &snapshot, None).await?;`.

- [ ] **Step 4: Write `apply_views`**

Add it below `apply_sequenced`:

```rust
/// §11's write half. The views that passed this participant's own checks,
/// reassembled into subtrees and written as one `Transaction` node carrying
/// the root hash.
///
/// **There is no projection step, and that is not an omission.** §6.5 delivers
/// a maximal view to a participant hosting one of its informees, and
/// `walk_indexed`'s ancestor rule makes every action below it witnessed by
/// that same party. `apply_sequenced` projects because it receives the whole
/// transaction; this receives only its own subtrees.
///
/// **Layer 1's gates still run.** Check 4 ran at confirmation time against the
/// store as it was then, and a verdict arrives later. The payload gates run
/// here for the reason `check_payloads` gives: left to the write path they
/// surface as store errors, and a store error stops the node.
///
/// `discarded` is how many views this participant's checks rejected. An empty
/// `subtrees` with a positive `discarded` writes nothing and still advances
/// the watermark: it was delivered, it just held nothing to apply.
pub async fn apply_views(
    store: &ParticipantStore,
    seq: u64,
    root_hash: altcanton_validation::Hash,
    submitters: &[PartyId],
    subtrees: Vec<Action>,
    discarded: usize,
) -> Result<ApplyOutcome, StoreError> {
    if let Position::AlreadyPassed = check_watermark(store, seq).await? {
        return Ok(ApplyOutcome::Skipped);
    }
    let outcome = if discarded == 0 {
        ApplyOutcome::Applied
    } else {
        ApplyOutcome::PartiallyApplied { discarded }
    };
    if subtrees.is_empty() {
        set_applied(store, seq).await?;
        return Ok(outcome);
    }

    // A transaction whose roots are this participant's own subtrees. The seed
    // is never written: §19 point 10 puts the root hash on the node instead,
    // and `write_projection` takes it as an argument.
    let tx = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: submitters.to_vec(),
        roots: subtrees,
    };
    let witnessed: BTreeSet<usize> = tx.preorder_nodes().iter().map(|n| n.index).collect();
    let snapshot = store.snapshot_for(&referenced_existing(&tx)).await?;

    if let Err(r) = check_payloads(&tx, &witnessed) {
        tracing::debug!(node = %store.node, seq, gate = "payload", reason = %r, "rejecting");
        set_applied(store, seq).await?;
        return Ok(ApplyOutcome::Rejected(ViewRejection::new(ReasonCode::Payload, r)));
    }
    // An id this store already holds would violate the uniqueness constraint
    // at write time, which stops the node. Reject instead. §9's check 2
    // re-derives every id, so an honest request never reaches this arm.
    let creates = witnessed_creates(&tx, &witnessed);
    let held = store.snapshot_for(&creates).await?;
    for cid in &creates {
        if !matches!(held.contract_info(cid)?.status, ContractStatus::Unknown) {
            let reason = format!("contract {} already exists in this store", cid.0);
            tracing::debug!(node = %store.node, seq, gate = "duplicate_contract", reason = %reason, "rejecting");
            set_applied(store, seq).await?;
            return Ok(ApplyOutcome::Rejected(ViewRejection::new(
                ReasonCode::DuplicateContract,
                reason,
            )));
        }
    }

    write_projection(store, seq, &tx, &witnessed, &snapshot, Some(root_hash)).await?;
    Ok(outcome)
}
```

Export it in `crates/altcanton-view/src/lib.rs`, beside `apply_sequenced`.

- [ ] **Step 5: Add the proto outcome and map it**

`crates/altcanton-proto/proto/participant.proto`:

```proto
enum Outcome {
  OUTCOME_UNSPECIFIED = 0;
  APPLIED = 1;
  REJECTED = 2;
  SKIPPED = 3;
  // 3d. This participant wrote the views that passed its own checks and
  // discarded the rest. Neither applied whole nor skipped.
  PARTIALLY_APPLIED = 4;
}
```

`crates/altcanton-participant/src/submission.rs`, in `response_of`:

```rust
        ApplyOutcome::PartiallyApplied { .. } => (Outcome::PartiallyApplied, String::new()),
```

**`run.rs`'s match needs an arm in the same commit, or nothing compiles.** The apply loop matches `&outcome` over three variants at `run.rs:133-150`, and a Rust match on an enum must be exhaustive. Add a fourth arm beside the three:

```rust
                                // §11: a transaction applied in part is neither
                                // applied whole nor skipped, and the event
                                // reports how many views this participant
                                // discarded. WARN rather than INFO: a discard
                                // means this node's own checks rejected part of
                                // a transaction the network committed, which
                                // §18.1's contrapositive makes an alarm rather
                                // than routine.
                                ApplyOutcome::PartiallyApplied { discarded } => tracing::warn!(
                                    node = %id,
                                    seq = msg.sequence,
                                    discarded,
                                    "applied in part"
                                ),
```

**This is the whole of `run.rs`'s change in this task.** Task 7 rewrites the surrounding dispatch; this arm exists so the crate builds between the two.

- [ ] **Step 6: Record the schema change, per decision 5**

This task changes the store's shape twice, and `docs/demo-cypher.md` records that shape. Both edits belong here rather than with the demo, because the writer is `pipeline.rs` and not `demo_layer3.rs`.

`docs/demo-cypher.md:29`, the node:

```markdown
- `(:Transaction {offset, root_hash})` — one applied transaction, as this participant saw it.
  `root_hash` is §6.6's transaction identity, the same value at every participant. **Layer 1 and
  2's own `Transaction` node carries `seed` instead**, and §19's tenth point keeps the two shapes
  apart deliberately: this node's writer never learns the submission seed.
```

And the `ACTION` edge, wherever the file describes its `index`. Measured at `dc1f4f0`: the summary line is `docs/demo-cypher.md:70`, the comparison table row is `:251`, and **the sentence that actually claims pruning never renumbers the index is `:303-306`** — that one is the one that becomes false, and it appears once:

```markdown
- `(:Transaction)-[:ACTION {index}]->(event)` — root actions of a transaction. **`index` means
  two different things on the two write paths, and decision 5 of the B2 plan is why.** On the
  Layer 1 and 2 path it is the action's preorder position in the original transaction, and
  pruning does not renumber it. On the participant's confirmation path it is the position in
  **this participant's own applied forest**: `apply_views` reassembles the views that passed into
  a synthetic transaction, and the wire carries no transaction-wide index for it to recover — a
  `CoreAction` has core-local `parent_index` and `parent_position` only. **So two participants
  may write different indices for one action.**
```

**Read the file before editing it.** The line numbers above were measured at `4f24fc3`; the sentence about pruning appears in more than one place, and every occurrence needs the second half.

- [ ] **Step 7: Run them, watch them pass**

```sh
cargo test -p altcanton-view -- --test-threads=3; echo $?
cargo test -p altcanton-participant --test config -- --test-threads=1; echo $?
```

The existing 38 `apply_sequenced` references must stay green: `write_projection`'s `None` arm writes exactly what it wrote before. The second command is the cheapest proof that `altcanton-participant` still compiles after `ApplyOutcome` gained a variant.

- [ ] **Step 8: Prove the new assertions can fail**

Swap `Some(root_hash)` for `None` in `apply_views`. `apply_views_writes_the_root_hash_and_no_seed` goes red, and `apply_sequenced_still_writes_a_seed_and_no_root_hash` stays green. Restore.

Make `apply_views` return `ApplyOutcome::Applied` unconditionally. `a_partly_applied_transaction_reports_how_many_views_went` and `every_view_discarded_writes_nothing_and_still_advances_the_watermark` both go red. Restore.

- [ ] **Step 9: Commit**

```sh
git add crates/altcanton-view/src/pipeline.rs crates/altcanton-view/src/lib.rs \
        crates/altcanton-view/tests/pipeline.rs crates/altcanton-proto/proto/participant.proto \
        crates/altcanton-participant/src/submission.rs crates/altcanton-participant/src/run.rs \
        docs/demo-cypher.md
git commit
```

```
Write a participant's own views, under the transaction's root hash

apply_views takes the subtrees that passed this participant's checks and
writes them as one Transaction node carrying the root hash. It runs no
projection: everything a recipient receives is witnessed, because section
6.5 delivers a maximal view with every action below it. The node drops
seed, which a ViewEnvelope never carries, and write_projection keeps
today's shape for apply_sequenced.

ApplyOutcome gains PartiallyApplied: a transaction applied in part is
neither applied whole nor skipped.

Section 11 and section 19 point 10 of the 3d design.
```

---

### Task 7: The apply loop's confirmation phase

§11's first phase. On a delivered confirmation request the participant runs §9's checks over every view it received, takes its locks, and answers the mediator.

**It answers only for views where it hosts a confirming party.** §10 ignores a response from a participant hosting none of that view's confirming parties, and warns on it, so answering for such a view would make the mediator warn on every well-behaved participant.

**It locks for the views it would apply, and not for the ones it rejected.** The checks run before the locks, so the participant already knows which views failed. Locking a contract consumed only by a view it will discard would block a second request for nothing.

**A duplicate root is rejected before validation, and it must not touch the first request's state.** §16 asks for both halves. Checking `is_pending` first gives the first half; **returning without recording a `Pending`** gives the second, because `self.pending` is keyed by root hash and an insert would overwrite the live entry.

**A store failure sends nothing at all.** §19's eighteenth point: `validate_envelope` propagates the `StoreError` and discards the verdicts it had already computed. The participant answers for no view, and the mediator times it out.

#### Four things the review of 2026-09-06 found, and this task now carries

1. **`validate_envelope` takes `&dyn LedgerStore`, and nothing implements that for the Neo4j store.** Measured: `grep -rn 'impl LedgerStore for' crates/*/src/*.rs` returns `SnapshotStore`, `ContractIndex`, `LayeredStore`, `InMemoryContracts` and test fakes — **no `Neo4jStore` and no `ParticipantStore`.** B1's checks worked because every caller was a test passing a `FakeStore`. **The production path must prefetch a `SnapshotStore` first**, which is what Step 3 adds.
2. **The confirmation arm must advance the watermark.** `check_watermark` (`pipeline.rs:218`, whose gap guard is `:230`) treats `seq > applied + 1` as an unrecoverable gap and stops the node. A request delivered at sequence R that neither applies nor skips leaves the watermark at R−1, and the next delivery at R+1 then trips the gap check. **Every participant would die at the second sequence of the first transaction**, both demo nodes included.
3. **The dispatch needs a discriminator, and decoding order is not one.** A reject `Verdict` with `approve: false` and `reason: None` omits fields 2 and 3 under proto3, leaving field 1 (`bytes root_hash`, 32 bytes) and field 4 (a repeated message). `ViewEnvelope` has the same wire types at both positions, so such a verdict can decode as an envelope. **`msg.sender` is the discriminator**: the mediator submits every verdict under its own configured identifier, and `mediator::run` already tells its own traffic apart the same way.
4. **`Pending.discarded` is a `Vec<ViewRejection>` and not a count.** §11 requires one warning per discarded view **naming that view's failed gate**, and a count cannot name a gate.

**Files:**
- Create: `crates/altcanton-participant/src/apply.rs` — `ApplyState`, `Pending`, `on_envelope`.
- Modify: `crates/altcanton-participant/src/confirm.rs:214` — `views_in_order` becomes public.
- Modify: `crates/altcanton-view/src/pipeline.rs` — `snapshot_for_subtrees`, and `referenced_existing` gains nothing.
- Modify: `crates/altcanton-view/src/lib.rs` — export it.
- Modify: `crates/altcanton-participant/src/run.rs` — `apply_stream`'s signature and the three-arm dispatch.
- Modify: `crates/altcanton-participant/src/main.rs:95` — the `apply_stream` call.
- Modify: `crates/altcanton-participant/src/lib.rs` — declare `apply`.
- Test: `crates/altcanton-participant/tests/two_phase.rs` — create; seven tests.

**Interfaces:**
- Consumes: `views_in_order` and `validate_envelope` from B1 (already merged); `ParticipantConfig::{party_map, mediator}` from Task 3; `ApplyOutcome::PartiallyApplied` from Task 6, which the dispatch's verdict arm reaches in Task 8. **It does not consume `confirmation_request`** — the submitter builds requests, this task answers them.
- Produces:
  - `pub struct ApplyState` with `pub fn new() -> ApplyState`
  - `pub fn on_envelope(&mut self, node: &str, env: &ViewEnvelope, interp: &Interpreter, hosted: &BTreeSet<PartyId>, store: &dyn LedgerStore) -> Result<Option<ConfirmationResponse>, StoreError>`
  - `pub struct Pending` with `discarded: Vec<ViewRejection>`
  - `pub fn views_in_order(v: &View) -> Vec<&View>` in `confirm`
  - `pub async fn snapshot_for_subtrees(store: &ParticipantStore, subtrees: &[Action]) -> Result<SnapshotStore, StoreError>` in `altcanton-view`
  - `apply_stream`'s new signature, given in Step 5

- [ ] **Step 1: Write the seven failing tests**

Create `crates/altcanton-participant/tests/two_phase.rs`. **Copy the fixture helpers from `crates/altcanton-participant/tests/confirm.rs`** — `interp()`, `two_views()`, `sound_store()`, `a_two_view_envelope()`, `p()`, `hosted()`, `input()` and `the_consumed_contract()`. They build a two-view envelope over the `counter` fixture with a real `Interpreter`, and re-deriving them is how the two files drift apart.

Seven tests. Five come from §16's "The participant" paragraph and two from the review.

```rust
//! §11's first phase, over `ApplyState`. No Neo4j and no tonic: the state
//! machine reads a `&dyn LedgerStore`, and `altcanton-testkit`'s `FakeStore`
//! is one. The production path passes a `SnapshotStore` instead, which
//! `tests/apply_loop.rs` exercises against a real container.

// ... the helpers named above, copied from tests/confirm.rs.

/// §11: a view it witnesses as a plain informee alone gets no response entry,
/// so the mediator writes no warning about it.
///
/// **The fixture carries a view this participant does confirm beside it.** An
/// implementation that answered for nothing at all would pass a test whose
/// every view is witnessed-only, and pin nothing.
#[test]
fn a_plain_informee_sends_no_entry_for_that_view() { /* ... */ }

/// §11: it answers for the views it confirms.
///
/// **The fixture must carry one approved view and one rejected view.** With
/// every entry `approve: true`, a codec or a builder that dropped the field
/// would read as correct — the fixture-value trap CLAUDE.md records.
#[test]
fn a_confirming_participant_answers_approve_and_reject_per_view() { /* ... */ }

/// §16 and §11: a confirming participant holding no valid view rejects.
#[test]
fn a_confirming_participant_holding_no_valid_view_rejects() { /* ... */ }

/// §16, and the sentence beside the one above: **a participant that confirms
/// nothing and holds no valid view warns and does not reject**, because it has
/// no vote to reject with. `on_envelope` answers `None`.
///
/// The hosted set here holds plain informees only, and every view fails.
#[test]
fn a_participant_that_confirms_nothing_and_holds_no_valid_view_sends_nothing() { /* ... */ }

/// §16: a second request touching a locked contract is rejected by check 8,
/// under its own reason code, and not by check 4.
#[test]
fn a_second_request_touching_a_locked_contract_is_rejected_under_conflict() { /* ... */ }

/// §16: **a contract locked only by a view this participant rejected is free
/// for a second request.** §11 has it lock for the views it would apply and
/// not for the ones it rejected, and this is the only test that reads that.
///
/// One envelope with two tops: the first passes, the second fails a check. A
/// second envelope then consumes only the failed top's contract, and passes.
/// An implementation that locked every consumed contract regardless of verdict
/// passes every other test in this plan and fails this one.
#[test]
fn a_contract_locked_only_by_a_rejected_view_is_free_for_a_second_request() { /* ... */ }

/// §16: a second in-flight request carrying a root hash already pending is
/// rejected **and does not disturb the first request's pending state**.
///
/// The second assertion is the one that matters: `pending` is keyed by root
/// hash, so recording a `Pending` on the duplicate path would overwrite the
/// live entry and lose the first request's `passed` subtrees.
#[test]
fn a_duplicate_root_is_rejected_and_leaves_the_first_request_alone() { /* ... */ }
```

**Write every body in full before running anything.** The doc comments say what each asserts and which fixture shape it needs; they are the specification, not a substitute for the code. If a body is not writable from them, stop and ask rather than guessing.

- [ ] **Step 2: Run them, watch them fail**

```sh
cargo test -p altcanton-participant --test two_phase -- --test-threads=1; echo $?
```

Expect `unresolved import altcanton_participant::apply`.

- [ ] **Step 3: Give the production path a `LedgerStore`**

`validate_envelope` reads the store through `&dyn LedgerStore`, and nothing implements that trait for the Neo4j store. The apply loop prefetches instead, exactly as `apply_sequenced` already does through `referenced_existing` and `snapshot_for`.

Add to `crates/altcanton-view/src/pipeline.rs`, beside `apply_views`:

```rust
/// The committed contracts an envelope's views reference, prefetched into a
/// `SnapshotStore` the recipient's checks can read.
///
/// **This is what gives §9's checks a store at all.** They take a
/// `&dyn LedgerStore`; `Neo4jStore` and `ParticipantStore` do not implement it,
/// and `SnapshotStore` does. Every B1 caller was a test passing a fake, so this
/// gap only appears once a production caller exists.
///
/// **It reads the same set `apply_sequenced` prefetches** — every target the
/// subtrees reference and do not themselves create — because the checks that
/// read it are the same checks.
pub async fn snapshot_for_subtrees(
    store: &ParticipantStore,
    subtrees: &[Action],
) -> Result<altcanton_store::SnapshotStore, StoreError> {
    // A shell transaction, so `referenced_existing` serves both paths rather
    // than gaining a second copy that can drift. The seed and the submitters
    // are unread: `referenced_existing` walks the roots alone.
    let shell = Transaction {
        seed: altcanton_model::Seed::ZERO,
        submitters: Vec::new(),
        roots: subtrees.to_vec(),
    };
    store.snapshot_for(&referenced_existing(&shell)).await
}
```

Export it from `crates/altcanton-view/src/lib.rs` beside `apply_views`.

**Write `altcanton_store::SnapshotStore` in full, and do not add an import.** `pipeline.rs` never brings that type into scope unqualified — `write_projection:294` and `link_target_if_held:418` both spell it out — and a bare `SnapshotStore` here would not resolve. Match the file.

- [ ] **Step 4: Write the state machine**

Create `crates/altcanton-participant/src/apply.rs`:

```rust
//! §11's two-phase apply path.
//!
//! Phase one: a delivered confirmation request. Run §9's checks over every
//! view received, take the locks for the views this participant would apply,
//! and answer the mediator for the views it confirms.
//!
//! Phase two: a delivered verdict. Audit it, then write the views that passed
//! and release the locks, or release them and write nothing. Task 8 adds it.
//!
//! **Pending state and locks live in memory, keyed by root hash.** Delivery is
//! live-only, so a restart already loses everything in flight. Persisting this
//! buys nothing until durable catch-up exists, and §17 keeps that out of scope.

use crate::confirm::{validate_envelope, views_in_order};
use altcanton_execution::interp::Interpreter;
use altcanton_model::transaction::Action;
use altcanton_model::{ContractId, PartyId};
use altcanton_validation::{consumed_and_held, ConfirmationResponse, Hash, LedgerStore,
    LockRegistry, ReasonCode, Role, StoreError, View, ViewEnvelope, ViewRejection, ViewResponse};
use std::collections::{BTreeMap, BTreeSet};

/// What this participant needs at verdict time about one request it answered.
pub struct Pending {
    pub root_hash: Hash,
    pub submitters: Vec<PartyId>,
    /// The tops that passed every check, reassembled. Written on an approve.
    pub passed: Vec<Action>,
    /// One entry per view this participant's own checks rejected, carrying the
    /// gate it failed. **Not a count**: §11 has the apply path write one
    /// warning per discarded view naming that view's failed gate, and a count
    /// cannot name a gate.
    pub discarded: Vec<ViewRejection>,
    /// What it told the mediator, so §11's own-answer check can compare.
    pub sent: Vec<ViewResponse>,
    /// Every view this participant holds, with the confirming parties that
    /// view declares. §11's second audit check quantifies over exactly this,
    /// and §19 point 15 is the accept: a view it does not hold reaches it as a
    /// hash, and nothing reads a party out of a hash.
    pub confirming_by_view: BTreeMap<Hash, Vec<PartyId>>,
    /// Contracts a kept view consumes that a discarded view created. §19 point
    /// 5: the apply path names every one of them, in a warning of its own.
    pub tolerated: Vec<ContractId>,
}

#[derive(Default)]
pub struct ApplyState {
    locks: LockRegistry,
    pending: BTreeMap<Hash, Pending>,
}

impl ApplyState {
    pub fn new() -> ApplyState { ApplyState::default() }

    /// Phase one. Returns the response to send, or `None` when this
    /// participant confirms no view of this request — §11's participant with
    /// nothing to reject with.
    ///
    /// `node` is this participant's identifier, and it fills
    /// `ConfirmationResponse.sender`. §7.2 keeps the sender out of the encoded
    /// body, so the codec takes it as an argument; the model type carries it
    /// and nothing else here can supply it.
    ///
    /// **A `StoreError` leaves through `?`**, per §19 point 18: the
    /// participant answers for no view of that request, and stops.
    pub fn on_envelope(
        &mut self,
        node: &str,
        env: &ViewEnvelope,
        interp: &Interpreter,
        hosted: &BTreeSet<PartyId>,
        store: &dyn LedgerStore,
    ) -> Result<Option<ConfirmationResponse>, StoreError> {
        // §11: two in-flight requests can share a root hash, because §6.6
        // makes it content-addressed. **Rejected before validation, and
        // recorded nowhere.** `self.pending` is keyed by root hash, so an
        // insert here would overwrite the live entry and lose the first
        // request's `passed` subtrees — §16 asks for a test of exactly that.
        if self.locks.is_pending(env.root_hash) {
            let r = ViewRejection::new(
                ReasonCode::DuplicateRequest,
                format!("root {} is already in flight on this participant", env.root_hash),
            );
            return Ok(refusal(node, env, hosted, &r));
        }

        let verdicts = validate_envelope(env, interp, hosted, &self.locks, store)?;

        // The tops every one of whose views passed, reassembled, and the
        // contracts those tops consume. `at` walks the verdict list in the
        // order `validate_envelope` built it, which is `views_in_order` per
        // top — the two orders agree by construction, which is why
        // `views_in_order` is public rather than duplicated here.
        let mut passed: Vec<Action> = Vec::new();
        let mut lock_ids: Vec<ContractId> = Vec::new();
        let mut at = 0usize;
        for top in &env.tops {
            let n = views_in_order(&top.view).len();
            let all_ok = verdicts[at..at + n].iter().all(|v| v.outcome.is_ok());
            if all_ok && let Ok(sub) = top.view.subtree() {
                passed.push(sub);
                lock_ids.extend(consumed_and_held(&top.view, store)?);
            }
            at += n;
        }

        // §11: it locks for the views it would apply. `take` also records this
        // root as pending even when it locks nothing, which is what lets
        // `release` run one way at verdict time.
        if let Err(r) = self.locks.take(env.root_hash, lock_ids) {
            // Unreachable while check 8 runs before this and the duplicate
            // guard above has already returned: check 8 rejects a view
            // consuming a contract another root holds. Rejected rather than
            // unwrapped all the same, because this reads attacker-influenced
            // data. **`take` failed, so it recorded nothing** — returning here
            // leaves no half-built pending entry behind.
            return Ok(refusal(node, env, hosted, &r));
        }

        // One response entry per view this participant confirms, and one
        // `Pending` for the verdict phase.
        let mut sent = Vec::new();
        let mut discarded = Vec::new();
        let mut confirming_by_view = BTreeMap::new();
        let mut at = 0usize;
        for top in &env.tops {
            for v in views_in_order(&top.view) {
                let verdict = &verdicts[at];
                at += 1;
                confirming_by_view.insert(verdict.view_hash, confirming(v));
                if let Err(r) = &verdict.outcome { discarded.push(r.clone()); }
                let mine = mine(v, hosted);
                // §11: it answers only for views where it hosts a confirming
                // party. §10 warns on a response from a participant hosting
                // none of that view's confirming parties, so an entry here
                // would make the mediator warn on every honest participant.
                if mine.is_empty() { continue; }
                sent.push(ViewResponse {
                    view_hash: verdict.view_hash,
                    parties: mine,
                    approve: verdict.outcome.is_ok(),
                    reason: verdict.outcome.as_ref().err().cloned(),
                });
            }
        }

        let tolerated = tolerated_inputs(env, &verdicts);
        self.pending.insert(env.root_hash, Pending {
            root_hash: env.root_hash,
            submitters: env.submitters.clone(),
            passed,
            discarded,
            sent: sent.clone(),
            confirming_by_view,
            tolerated,
        });
        Ok(response(node, env.root_hash, sent))
    }
}

/// A response, or `None` when there is nothing to say. §11: a participant that
/// confirms nothing has nothing to reject with — it discards what failed,
/// applies what passed, and warns.
fn response(node: &str, root_hash: Hash, views: Vec<ViewResponse>)
    -> Option<ConfirmationResponse>
{
    if views.is_empty() { return None; }
    Some(ConfirmationResponse { sender: node.to_string(), root_hash, views })
}

/// Every view refused under one rejection, for the two paths that reject an
/// envelope whole. **It records no `Pending`**: both callers are refusing
/// before any state exists for this root, and the duplicate path would
/// otherwise overwrite a live entry.
fn refusal(node: &str, env: &ViewEnvelope, hosted: &BTreeSet<PartyId>, r: &ViewRejection)
    -> Option<ConfirmationResponse>
{
    let mut views = Vec::new();
    for top in &env.tops {
        for v in views_in_order(&top.view) {
            let mine = mine(v, hosted);
            if mine.is_empty() { continue; }
            views.push(ViewResponse {
                view_hash: altcanton_validation::hash::view_hash(v),
                parties: mine,
                approve: false,
                reason: Some(r.clone()),
            });
        }
    }
    response(node, env.root_hash, views)
}

/// The confirming informees this participant hosts.
fn mine(v: &View, hosted: &BTreeSet<PartyId>) -> Vec<PartyId> {
    v.informees.iter()
        .filter(|i| i.role == Role::Confirming && hosted.contains(&i.party))
        .map(|i| i.party.clone())
        .collect()
}

/// Every confirming party a view declares, hosted here or not. §11's second
/// audit check reads this, and it must not be narrowed to the hosted ones.
fn confirming(v: &View) -> Vec<PartyId> {
    v.informees.iter()
        .filter(|i| i.role == Role::Confirming)
        .map(|i| i.party.clone())
        .collect()
}
```

**`tolerated_inputs` is the one helper left to write, and §19's fifth point defines it.** It returns every contract id that a view whose verdict is `Ok` consumes, and that a view whose verdict is `Err` creates. `check_consistency_tolerant` passes such a contract as an input this participant does not hold, and §19's fifth point has the apply path name every one of them in a warning. Walk `env.tops` with `views_in_order` in step with `verdicts`, collect the creates of the rejected views and the consumed targets of the kept ones, and intersect.

- [ ] **Step 5: Rewrite the apply loop's dispatch**

`apply_stream` gains four arguments. **The notes go in the function's doc comment, not on the parameters** — a `///` on a parameter is a hard rustc error.

```rust
/// Drain an already-registered subscription and apply each message in order.
///
/// **`mediator` is §13's configured identifier**, and it does two jobs: a
/// confirmation response is addressed to it, and a message whose sender is it
/// is a verdict. **`components` are the wasm components §9's check 3
/// re-interprets against**; `--store-uri` requires at least one, per decision 4,
/// because a recipient that cannot re-interpret rejects every view it
/// receives. **`sequencer` is a client of this node's own**, because a
/// confirmation response is a submit like any other.
pub async fn apply_stream(
    stream: tonic::Streaming<altcanton_proto::SequencedMessage>,
    store: ParticipantStore,
    id: String,
    parties: Vec<PartyId>,
    mediator: String,
    components: Vec<(String, std::path::PathBuf)>,
    sequencer: SequencerClient<Channel>,
    outcomes: tokio::sync::broadcast::Sender<(u64, ApplyOutcome)>,
) -> Result<(), BoxError>
```

**Fix the imports first, or the crate gains two warnings against a zero-new-warnings gate.** `run.rs:13-15` is the whole import block today:

```rust
use altcanton_model::PartyId;
use altcanton_proto::{codec, SequencerClient, SubscribeRequest};
use altcanton_view::{apply_sequenced, record_skipped, ApplyOutcome, ParticipantStore};
```

`codec` is used only at `:130` and `apply_sequenced` only at `:131`, and this rewrite deletes both lines. Replace the three with:

```rust
use altcanton_execution::interp::Interpreter;
use altcanton_model::PartyId;
use altcanton_proto::confirmation::{decode_verdict_bytes, decode_view_envelope_bytes,
    encode_confirmation_response_bytes};
use altcanton_proto::{Envelope, SequencerClient, SubscribeRequest};
use altcanton_view::{record_skipped, snapshot_for_subtrees, ApplyOutcome, ParticipantStore};
use crate::apply::ApplyState;
use std::collections::BTreeSet;
```

Then, inside the worker, replace the payload match at `run.rs:112-201` with:

```rust
                // §7.1 delivers every sequence to every subscriber, carrying
                // only that subscriber's envelopes. A subscriber addressed
                // nothing receives an empty list, and the watermark still has
                // to move: `check_watermark` reads a hole as loss this node
                // can never recover, which an empty delivery is not.
                if msg.envelopes.is_empty() {
                    tracing::debug!(node = %id, seq = msg.sequence, "nothing addressed here");
                    skip(&store, &id, msg.sequence).await?;
                    continue;
                }
                // **The sender is the discriminator, and decoding order is
                // not.** A reject verdict with no reason omits `approve` and
                // `reason` under proto3, leaving a 32-byte field 1 and a
                // repeated message at field 4 — the same wire shapes
                // `ViewEnvelope` has at those numbers, so it can decode as
                // one. The mediator submits every verdict under its own
                // configured identifier, and `mediator::run` tells its own
                // traffic apart the same way.
                let from_mediator = msg.sender == mediator;
                let mut handled = false;
                for env in &msg.envelopes {
                    if from_mediator {
                        match decode_verdict_bytes(&env.payload) {
                            // Task 8 fills this arm. Until then a verdict is
                            // read, logged and dropped, and the watermark
                            // moves below like any other delivery.
                            Ok(verdict) => {
                                tracing::info!(node = %id, seq = msg.sequence,
                                    root_hash = %verdict.root_hash, approve = verdict.approve,
                                    "verdict");
                                handled = true;
                            }
                            Err(e) => tracing::warn!(node = %id, seq = msg.sequence,
                                error = ?e, "undecodable verdict"),
                        }
                        continue;
                    }
                    let decoded = match decode_view_envelope_bytes(&env.payload) {
                        Ok(v) => v,
                        // The sender's fault, and this node cannot repair it.
                        // §7.1 addresses envelopes, so this node cannot even
                        // assume another subscriber received the same bytes.
                        Err(e) => {
                            tracing::warn!(node = %id, seq = msg.sequence, error = ?e,
                                "undecodable payload");
                            continue;
                        }
                    };
                    handled = true;
                    // The subtrees this envelope references, prefetched. §9's
                    // checks read a `&dyn LedgerStore`, and `SnapshotStore` is
                    // what implements it. A top that does not reassemble
                    // contributes nothing here and `validate_envelope` rejects
                    // it under `reassembly`.
                    let subtrees: Vec<altcanton_model::transaction::Action> =
                        decoded.tops.iter().filter_map(|t| t.view.subtree().ok()).collect();
                    // **`map_err`, not `?`.** The worker's error type is
                    // `String` — `run.rs:171` returns `format!(...)` — and no
                    // `From<StoreError> for String` exists, so a bare `?` on a
                    // `Result<_, StoreError>` does not compile.
                    let snapshot = altcanton_view::snapshot_for_subtrees(&store, &subtrees)
                        .await
                        .map_err(|e| format!("[{id}] store error at seq {}: {e:?}", msg.sequence))?;
                    // `Interpreter` is not `Send`: it holds `Rc`s. Building it
                    // and dropping it with no await in between is what keeps
                    // that legal, and `block_in_place` gives that shape —
                    // `submission.rs:247`'s pattern, and §12's.
                    let components = components.clone();
                    let hosted: BTreeSet<PartyId> = parties.iter().cloned().collect();
                    let answered = tokio::task::block_in_place(|| {
                        let interp = Interpreter::new(components)
                            .map_err(|e| format!("[{id}] no interpreter: {e:#}"))?;
                        state
                            .on_envelope(&id, &decoded, &interp, &hosted, &snapshot)
                            .map_err(|e| format!("[{id}] store error at seq {}: {e:?}",
                                msg.sequence))
                    })?;
                    if let Some(response) = answered {
                        // §8's eighth step: through the sequencer, to the
                        // mediator. **Addressed, never broadcast** — the
                        // mediator acts only on an envelope naming it, for the
                        // reason `handle_payload` records.
                        let mut client = sequencer.clone();
                        if let Err(e) = crate::client::submit(
                            &mut client,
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
                    }
                }
                // **The watermark moves for every delivered sequence, and this
                // is the line that does it.** A confirmation request neither
                // applies nor skips on its own, so without this the next
                // delivery reads as a hole and `check_watermark` stops the
                // node — measured against the guard at `pipeline.rs:230`. Task 8's verdict
                // arm writes through `apply_views`, which moves it instead.
                let _ = handled;
                skip(&store, &id, msg.sequence).await?;
```

**`state` is an `ApplyState` the worker owns**, declared beside `store` before the `while let` loop. It is not shared: the worker is one serial task, which is what makes check-then-lock free of races.

**`block_in_place` panics on a current-thread runtime, and this puts one in the apply loop for the first time.** It lived only in the submission service before, which tonic serves on a multi-thread runtime. Measured at `4f24fc3`: `crates/altcanton-participant/tests/apply_loop.rs:65` is a bare `#[tokio::test]`, which is `current_thread`, while `:103`, `:152` and `:323` already carry `flavor = "multi_thread"`.

**So every test that drives `apply_stream` to the point of decoding a view envelope must be `#[tokio::test(flavor = "multi_thread")]`.** Check each one as you update its call site, and change the flavor where it is missing. A test that gets this wrong fails with a panic reading `can call blocking only when running on the multi-threaded runtime`, which names neither this plan nor the envelope that reached it.

Update every `apply_stream` call site. **These are not the `run::subscribe` lines** — a different symbol with different sites, which is the mistake §19's fourteenth point already made once. Measured at `dc1f4f0` with `git grep -n -F 'apply_stream(' -- crates`:

| File | Line |
|---|---|
| `crates/altcanton-participant/src/main.rs` | 95 |
| `crates/altcanton-participant/tests/apply_loop.rs` | 75, 111, 160, 245 |
| `crates/altcanton-participant/tests/apply_events.rs` | 114 |
| `crates/altcanton-participant/tests/submission_events.rs` | 97 |
| `crates/altcanton-participant/examples/demo_layer3.rs` | 616, 623 |

**Each now needs a mediator name, a components list and a sequencer client.** The test sites pass `"mediator"`, `vec![("counter".into(), COUNTER_WASM.into())]` and a client on the address they already connect to.

- [ ] **Step 6: Run them, watch them pass**

```sh
cargo test -p altcanton-participant --test two_phase -- --test-threads=1; echo $?
cargo test -p altcanton-participant -- --test-threads=1; echo $?
```

The whole-crate run is still red for the submission tests: nothing publishes an outcome until Task 8. **Record the list.**

- [ ] **Step 7: Prove the assertions can fail**

Remove the `if mine.is_empty() { continue; }` guard in the response loop. `a_plain_informee_sends_no_entry_for_that_view` goes red alone. Restore.

Make the duplicate path record a `Pending` — insert one before returning. `a_duplicate_root_is_rejected_and_leaves_the_first_request_alone` goes red on its second assertion and not its first. Restore.

Lock every consumed contract rather than only the passing tops', by moving `lock_ids.extend(...)` out of the `if all_ok` block. `a_contract_locked_only_by_a_rejected_view_is_free_for_a_second_request` goes red alone. Restore.

Delete the trailing `skip(&store, &id, msg.sequence).await?;`. **Run `cargo test -p altcanton-participant --test apply_loop -- --test-threads=1`**: a test that delivers two sequences must go red with a `sequence gap` error. If none does, the suite has no coverage of the watermark on this path and Task 8 Step 1 must add one. Restore.

- [ ] **Step 8: Commit**

```sh
git add crates/altcanton-participant/src/apply.rs crates/altcanton-participant/src/confirm.rs \
        crates/altcanton-participant/src/run.rs crates/altcanton-participant/src/lib.rs \
        crates/altcanton-participant/src/main.rs crates/altcanton-participant/tests/two_phase.rs \
        crates/altcanton-view/src/pipeline.rs crates/altcanton-view/src/lib.rs \
        crates/altcanton-participant/tests/apply_loop.rs \
        crates/altcanton-participant/tests/apply_events.rs \
        crates/altcanton-participant/tests/submission_events.rs \
        crates/altcanton-participant/examples/demo_layer3.rs
git commit
```

```
Answer the mediator for every view this participant confirms

The apply loop decodes a view envelope, prefetches a SnapshotStore for the
contracts it references, runs section 9's checks, takes the locks for the
tops it would apply, and sends one addressed response. It answers only for
views where it hosts a confirming party.

Three things the review found. Nothing implements LedgerStore for the Neo4j
store, so the checks had no production store until snapshot_for_subtrees.
The sender discriminates a verdict from an envelope, because a reject
verdict with no reason can decode as one. And the confirmation arm advances
the watermark, without which the next delivery reads as an unrecoverable
gap and stops the node.

The suite is red between here and the task that settles a verdict.
<paste the failing test list from step 6>

Section 11 of the 3d design.
```
---

### Task 8: The verdict decides, and `SubmitCommands` reports it

§11's second phase, §7.3, and §19's fifteenth point.

**A participant audits the verdict before acting on it, and the audit is partial.** Three checks apply to an approve verdict, and only the first applies to a reject. **Scoping checks 2 and 3 to an approve is not tidiness.** §10 settles on the first rejection and stops reading, so a reject verdict's `counted` is truncated by construction. Checks 2 and 3 would fail on every honest reject, and `verdict_evidence` would become the reason code on ordinary rejections — burying the dropped-response detector §18.4's fourth item depends on.

**It cannot check the fourth thing, and §19's fifteenth point is the accept.** A fabricated approve for a view this participant does not hold is undetectable here. Step 1 pins that concession with a test.

**The outcome broadcast changes key, and the verdict's arrival is why.** A verdict is a later sequenced message than the request it settles, so a submitter waiting on the request's sequence would wait for ever. The channel carries `(root_hash, verdict_sequence, ApplyOutcome)`, and the submitter waits on the root hash it computed itself.

#### Three things the review of 2026-09-06 found

1. **Task 5's red tests cannot go green without a mediator.** `tests/apply_loop.rs` and `tests/submission_events.rs` spawn a sequencer and nothing else. Under B2 a submission's outcome arrives only when a verdict does, and no verdict exists without `mediator::run`. Those harnesses would hang rather than fail. **Step 5 puts a mediator in both.**
2. **The `Transaction` node's `offset` becomes the verdict's sequence.** `apply_views` takes the delivered sequence whose watermark it advances, and that is the verdict's. `SubmitCommandsResponse.sequence` stays the request's, and the response carries both, so a client can pair either. `docs/demo-cypher.md` gains the sentence.
3. **`Settled.discarded` is a `Vec<ViewRejection>`.** Task 7 already defines `Pending.discarded` that way, so `Settled` copies it across unchanged. An earlier draft of this plan defined both as `usize` and then widened one of them in a paragraph, leaving a code block that contradicted the prose two lines below it.

**Files:**
- Modify: `crates/altcanton-participant/src/apply.rs` — `audit_verdict`, `Settled`, `on_verdict`.
- Modify: `crates/altcanton-participant/src/run.rs` — the verdict arm, and the broadcast's type.
- Modify: `crates/altcanton-participant/src/submission.rs` — `wait_for_outcome` keys on the root hash; `response_of` gains two fields; the submit block's tail.
- Modify: `crates/altcanton-participant/src/main.rs` — the `broadcast::channel` type parameter.
- Modify: `crates/altcanton-proto/proto/participant.proto:52-56` — two new response fields.
- Modify: `crates/altcanton-participant/examples/demo_layer3.rs` — the channel type in `start_submission` and `main`.
- Modify: `docs/demo-cypher.md` — `offset` on the participant's `Transaction` node.
- Test: `crates/altcanton-participant/tests/two_phase.rs` — seven more tests.
- Test: `crates/altcanton-participant/tests/apply_verdict_events.rs` — create; two tests that capture events.
- Test: `crates/altcanton-sync/tests/mediator_service.rs` — one more test, §16's stall.
- Test: `crates/altcanton-participant/tests/apply_loop.rs`, `tests/submission_events.rs` — a mediator in each harness.
- Test: `crates/altcanton-participant/src/submission.rs`'s own `mod tests` — three existing tests rekeyed.

**Interfaces:**
- Consumes: `ApplyState`, `Pending` and `Pending.discarded: Vec<ViewRejection>` from Task 7; `apply_views` and `ApplyOutcome::PartiallyApplied` from Task 6.
- Produces:
  - `pub fn audit_verdict(v: &Verdict, p: &Pending) -> Result<(), ViewRejection>`
  - `pub struct Settled` and `pub fn on_verdict(&mut self, v: &Verdict) -> Option<Settled>`
  - `wait_for_outcome(rx: &mut Receiver<(Hash, u64, ApplyOutcome)>, root: Hash) -> Result<(u64, ApplyOutcome), Status>`

- [ ] **Step 1: Write the nine failing tests**

Seven go in `crates/altcanton-participant/tests/two_phase.rs`, beside Task 7's. §16's "The verdict's evidence" paragraph gives four, the two paragraphs after it give two, and the review gives one.

```rust
/// §18.4's fourth item. A response that never reached the mediator, or reached
/// it altered, shows up as a counted set that disagrees with what this
/// participant sent. Build a `Pending` through `on_envelope`, then hand
/// `on_verdict` an approve verdict whose `counted` omits this participant's
/// own entry for one view. Assert the `Settled.rejected` code is
/// `ReasonCode::VerdictEvidence` and that `subtrees` is empty.
#[test]
fn a_verdict_omitting_this_participants_own_answer_is_detected() { /* ... */ }

/// Check 1. An approve verdict carrying one `CountedResponse` with
/// `approve: false`. Assert `VerdictEvidence` and that nothing is written.
#[test]
fn a_verdict_that_approves_while_a_counted_entry_rejects_is_rejected() { /* ... */ }

/// Check 2, over the views this participant holds. An approve verdict whose
/// `counted` names every confirming party but one, for a view in
/// `confirming_by_view`. Assert `VerdictEvidence`.
#[test]
fn a_verdict_omitting_a_confirming_party_of_a_held_view_is_rejected() { /* ... */ }

/// The positive case, and it is the control the other three need. An approve
/// verdict whose `counted` carries every confirming party of every held view,
/// all approving, and this participant's own answers unchanged. Assert
/// `Settled.rejected` is `None` and `subtrees` holds the passing tops.
#[test]
fn a_verdict_that_agrees_with_its_evidence_applies() { /* ... */ }

/// §11 and §16. This participant sends [reject v1, approve v0]; §10 counts v1
/// alone and settles. Hand `on_verdict` a **reject** verdict whose `counted`
/// holds v1 alone, and assert `rejected` carries the verdict's own reason and
/// **not** `VerdictEvidence`. **Without this test the own-answer check rejects
/// every verdict it caused.**
#[test]
fn a_rejected_batchs_later_entries_are_absent_and_that_is_not_tampering() { /* ... */ }

/// **The accept in §19 point 15, pinned.** An approve verdict carrying an
/// extra `CountedResponse` for a `view_hash` absent from `confirming_by_view`.
/// Assert it passes the audit and applies. It pins the concession rather than
/// the guarantee, and a reader who later closes the gap turns it red.
#[test]
fn a_fabricated_approve_for_a_view_this_participant_does_not_hold_is_undetectable() { /* ... */ }

/// A verdict naming a root this participant never had pending. It still saw
/// the verdict — §7.1 broadcasts one — and has nothing to write and nothing to
/// release. Assert `on_verdict` answers `None` and that no pending entry is
/// disturbed.
#[test]
fn a_verdict_for_an_unknown_root_settles_nothing() { /* ... */ }
```

**Every fixture must carry both polarities of `approve` somewhere.** A verdict whose every counted entry is `true` cannot see a dropped or defaulted field — CLAUDE.md's fixture-value trap, which cost this project seven separate defects.

Two more go in `crates/altcanton-participant/tests/apply_verdict_events.rs`, a file of its own because capturing events calls `set_global_default`:

```rust
//! §11's two warnings, captured. **This file holds two tests and no more.** A
//! test that captures events sets the global default subscriber, which is why
//! `sequencer_events.rs`, `apply_events.rs` and `submission_events.rs` each
//! hold one — CLAUDE.md records the rule.

/// §11: "It writes one warning per discarded view, naming that view's failed
/// gate." Two discarded views produce two warnings, and each carries the
/// `gate` field of the check it failed. `Pending.discarded` is a
/// `Vec<ViewRejection>` for exactly this reason: a count cannot name a gate.
#[test]
fn a_discarded_view_warns_once_and_names_its_gate() { /* ... */ }

/// §19 point 5: a kept view consuming a contract a discarded view created is
/// tolerated, "and the apply path names every contract it tolerated that way,
/// in a warning of its own". Assert the warning fires and names the contract.
#[test]
fn a_tolerated_input_is_named_in_a_warning() { /* ... */ }
```

**Read `crates/altcanton-participant/tests/apply_events.rs` before writing these.** It already captures this crate's JSON stream and reads fields back with `serde_json`; copy its subscriber setup rather than inventing one.

- [ ] **Step 2: Run them, watch them fail**

```sh
cargo test -p altcanton-participant --test two_phase -- --test-threads=1; echo $?
cargo test -p altcanton-participant --test apply_verdict_events -- --test-threads=1; echo $?
```

- [ ] **Step 3: Write the audit and the verdict phase**

Add to `crates/altcanton-participant/src/apply.rs`:

```rust
/// §11's verdict audit. **All three checks apply to an approve verdict, and
/// only the first applies to a reject** — where it is vacuous, because the
/// first check is about a verdict that approves.
///
/// **Scoping checks 2 and 3 to an approve is not tidiness.** §10 settles on
/// the first rejection and stops reading, so a reject verdict's `counted` is
/// truncated by construction: views after the rejecting entry have no parties
/// in it, and this participant's own later answers are legitimately absent.
/// Checks 2 and 3 would fail on both counts, and `verdict_evidence` would
/// become the reason code on ordinary rejections.
///
/// **It cannot check the fourth thing.** Recomputing §10's rule in full needs
/// the confirming parties of *every* view. This participant holds informee
/// data only for the views it is an informee of; every other view reaches it
/// as a hash, and nothing reads a party out of a hash. §19 point 15 is the
/// accept, and a fabricated approve for a view it does not hold is
/// undetectable here.
///
/// **No detail here names a party.** This rejection is local, but §10's rule
/// is the one to follow when in doubt, and nothing an operator needs is lost:
/// the view hash identifies the row.
pub fn audit_verdict(v: &Verdict, p: &Pending) -> Result<(), ViewRejection> {
    if !v.approve {
        return Ok(());
    }
    for c in &v.counted {
        if !c.approve {
            return Err(ViewRejection::new(
                ReasonCode::VerdictEvidence,
                format!("the verdict approves while its counted entry for view {} rejects",
                    c.view_hash),
            ));
        }
    }
    for (view_hash, parties) in &p.confirming_by_view {
        for party in parties {
            let found = v.counted.iter()
                .any(|c| c.view_hash == *view_hash && &c.party == party && c.approve);
            if !found {
                return Err(ViewRejection::new(
                    ReasonCode::VerdictEvidence,
                    format!("the verdict counts no approve for a confirming party of view {view_hash}"),
                ));
            }
        }
    }
    for entry in &p.sent {
        for party in &entry.parties {
            match v.counted.iter()
                .find(|c| c.view_hash == entry.view_hash && &c.party == party)
            {
                Some(c) if c.approve == entry.approve => {}
                _ => {
                    return Err(ViewRejection::new(
                        ReasonCode::VerdictEvidence,
                        format!("the verdict does not carry this participant's own answer for view {}",
                            entry.view_hash),
                    ))
                }
            }
        }
    }
    Ok(())
}

/// What a settled verdict leaves the caller to do.
pub struct Settled {
    pub root_hash: Hash,
    pub submitters: Vec<PartyId>,
    pub subtrees: Vec<Action>,
    /// One per view this participant's own checks rejected, carrying its gate.
    /// The caller writes one warning each, per §11.
    pub discarded: Vec<ViewRejection>,
    pub tolerated: Vec<ContractId>,
    /// `Some` when nothing is to be written: a reject verdict, or an audit
    /// this verdict failed.
    pub rejected: Option<ViewRejection>,
}

impl ApplyState {
    /// Phase two. **The locks are released whichever way the verdict went**,
    /// and before the write: a failed write stops the loop, and a lock held by
    /// a stopped node is held by nobody.
    ///
    /// Returns `None` for a verdict naming a root this participant never had
    /// pending. It still saw the verdict — §7.1 broadcasts one — and it has
    /// nothing to write and nothing to release.
    pub fn on_verdict(&mut self, v: &Verdict) -> Option<Settled> {
        let p = self.pending.remove(&v.root_hash)?;
        self.locks.release(v.root_hash);
        let rejected = match audit_verdict(v, &p) {
            Err(r) => Some(r),
            Ok(()) if !v.approve => Some(v.reason.clone().unwrap_or_else(|| {
                ViewRejection::new(ReasonCode::VerdictEvidence,
                    "the verdict rejects and carries no reason")
            })),
            Ok(()) => None,
        };
        Some(Settled {
            root_hash: v.root_hash,
            submitters: p.submitters,
            subtrees: if rejected.is_some() { Vec::new() } else { p.passed },
            discarded: p.discarded,
            tolerated: p.tolerated,
            rejected,
        })
    }
}
```

- [ ] **Step 4: Fill the verdict arm, and rekey the broadcast**

Replace Task 7's placeholder verdict arm in `run.rs`:

```rust
                        match decode_verdict_bytes(&env.payload) {
                            Ok(verdict) => {
                                let Some(settled) = state.on_verdict(&verdict) else {
                                    // A verdict for a root this node never had
                                    // pending. The watermark still moves below.
                                    tracing::debug!(node = %id, seq = msg.sequence,
                                        root_hash = %verdict.root_hash,
                                        "verdict for a request this node did not answer");
                                    continue;
                                };
                                // One warning per discarded view, naming the
                                // gate it failed. One per transaction would
                                // hide how much of it went.
                                for r in &settled.discarded {
                                    tracing::warn!(node = %id, seq = msg.sequence,
                                        root_hash = %settled.root_hash,
                                        gate = r.code.as_str(), reason = %r.detail,
                                        "discarded a view");
                                }
                                if !settled.tolerated.is_empty() {
                                    // §19 point 5. A kept view consuming a
                                    // contract a discarded view created is
                                    // treated as an input this participant
                                    // does not hold, so
                                    // `check_consistency_tolerant` passes it.
                                    // Silence here would hide the one case
                                    // where that tolerance stops being a
                                    // partial-view convenience.
                                    tracing::warn!(node = %id, seq = msg.sequence,
                                        root_hash = %settled.root_hash,
                                        contracts = %settled.tolerated.iter()
                                            .map(|c| c.0.as_str())
                                            .collect::<Vec<_>>().join(","),
                                        "applying a view whose input a discarded view created");
                                }
                                let outcome = match &settled.rejected {
                                    Some(r) => {
                                        tracing::warn!(node = %id, seq = msg.sequence,
                                            root_hash = %settled.root_hash, reason = %r.detail,
                                            "rejected");
                                        ApplyOutcome::Rejected(r.clone())
                                    }
                                    // **A failed write stops the loop.** The
                                    // node is behind a transaction the network
                                    // committed, and live-only delivery gives
                                    // it no way to catch up. §11.
                                    None => altcanton_view::apply_views(
                                        &store,
                                        msg.sequence,
                                        settled.root_hash,
                                        &settled.submitters,
                                        settled.subtrees,
                                        settled.discarded.len(),
                                    )
                                    .await
                                    .map_err(|e| {
                                        tracing::error!(node = %id, seq = msg.sequence,
                                            error = ?e, "store error");
                                        format!("[{}] store error at seq {}: {:?}",
                                            id, msg.sequence, e)
                                    })?,
                                };
                                let _ = outcomes.send((settled.root_hash, msg.sequence, outcome));
                            }
                            Err(e) => tracing::warn!(node = %id, seq = msg.sequence,
                                error = ?e, "undecodable verdict"),
                        }
```

**`apply_views` takes the verdict's sequence, and that is what the `Transaction` node's `offset` becomes.** The watermark must advance for the sequence actually delivered, and that is the verdict's. The request's sequence stays in `SubmitCommandsResponse.sequence`, and the response carries both. Add one sentence to `docs/demo-cypher.md`'s `Transaction` entry:

```markdown
  `offset` is the sequence at which **this participant applied** the transaction, which on the
  confirmation path is the verdict's sequence and not the request's. `root_hash` is the identity
  that is the same at every participant, and the one to join on.
```

In `submission.rs`, the channel and the wait:

```rust
/// Wait for the verdict on one request, by root hash.
///
/// **Not by sequence.** A verdict is a later sequenced message than the
/// request it settles, so a wait keyed on the request's sequence would never
/// resolve. §6.6 makes the root hash the transaction's identity, and the
/// submitter computed it itself.
pub async fn wait_for_outcome(
    rx: &mut Receiver<(Hash, u64, ApplyOutcome)>,
    root: Hash,
) -> Result<(u64, ApplyOutcome), Status> {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match rx.recv().await {
            Ok((h, seq, outcome)) if h == root => return Ok((seq, outcome)),
            Ok(_) => continue,
            Err(RecvError::Closed) => {
                return Err(Status::aborted(
                    "the apply loop stopped before it reported this submission",
                ))
            }
            Err(RecvError::Lagged(n)) => {
                return Err(Status::internal(format!(
                    "the outcome stream lagged past {n} messages; this submission's verdict may be among them"
                )))
            }
        }
    }
}
```

`response_of` gains the two fields §7.3 asks for, and the submit block's tail reads the pair:

```rust
fn response_of(sequence: u64, root_hash: Hash, verdict_sequence: u64, outcome: ApplyOutcome)
    -> SubmitCommandsResponse
{
    let (o, reason) = match outcome {
        ApplyOutcome::Applied => (Outcome::Applied, String::new()),
        ApplyOutcome::PartiallyApplied { .. } => (Outcome::PartiallyApplied, String::new()),
        ApplyOutcome::Skipped => (Outcome::Skipped, String::new()),
        ApplyOutcome::Rejected(r) => (Outcome::Rejected, r.to_string()),
    };
    SubmitCommandsResponse {
        sequence,
        outcome: o as i32,
        reason,
        root_hash: root_hash.0.to_vec(),
        verdict_sequence,
    }
}
```

and, replacing the two lines Task 5 left at the foot of the submit block:

```rust
            let (verdict_sequence, outcome) = wait_for_outcome(&mut rx, root_hash).await?;
            Ok(Response::new(response_of(sequence, root_hash, verdict_sequence, outcome)))
```

`crates/altcanton-proto/proto/participant.proto`, replacing `SubmitCommandsResponse` at lines 52 to 56:

```proto
message SubmitCommandsResponse {
  uint64 sequence = 1;   // the sequence the sequencer assigned the request
  Outcome outcome = 2;
  string reason = 3;     // set only when outcome is REJECTED
  // 3d, spec 7.3. This response reports the verdict, so it names which verdict
  // and where that verdict landed in the order.
  bytes root_hash = 4;
  uint64 verdict_sequence = 5;
}
```

**Three call sites change type with the channel**: `main.rs`'s `broadcast::channel(run::QUEUE)`, `demo_layer3.rs`'s `start_submission` signature and its `main`, and the three unit tests at the foot of `submission.rs`. Rekey those tests to a root hash rather than deleting them: they pin `wait_for_outcome`'s three arms, and the arms have not changed.

- [ ] **Step 5: Give the two harnesses a mediator, or Task 5's tests can never pass**

`tests/apply_loop.rs` and `tests/submission_events.rs` spawn a sequencer and nothing else. Under B2 a submission's outcome arrives only when a verdict does, and no verdict exists without `mediator::run`. **Those tests would hang rather than fail**, which is worse than either.

Extend each file's `start_sequencer` to subscribe and spawn a mediator, following `altcanton-sync/src/main.rs`:

```rust
async fn start_sequencer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let parties = Topology::parse("alice=p1").unwrap();
    // Subscribe, then spawn. Delivery is live-only, so a mediator that
    // subscribed inside its own spawned future could miss a tree submitted
    // meanwhile.
    let cfg = MediatorConfig {
        mediator: "mediator".to_string(),
        parties: parties.clone(),
        deadline_offset: 20,
        deadline_backstop_ms: 30_000,
    };
    let inbox = handle.subscribe("mediator".to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    let svc = SequencerService::new(handle, parties);
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    format!("http://{addr}")
}
```

**Neither file imports what this needs.** Add to both:

```rust
use altcanton_model::Topology;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::mediator;
```

`altcanton-sync` is already a dev-dependency of `altcanton-participant`, so no manifest changes. `SequencerHandle` and `SequencerService` are imported in both files today.

**Not every test in those files needs a mediator, and adding one to all of them is still right.** A mediator with no tree to aggregate does nothing, and two spawn functions in one file is how the two drift apart.

**Both files also gain multi-thread flavours where they lack them**, per Task 7 Step 5: `apply_loop.rs:65` is a bare `#[tokio::test]`, and any test there that now reaches a view envelope hits `block_in_place` on a current-thread runtime.

- [ ] **Step 6: Pin the stall, and pin it without a sleep**

§16 asks for one more assertion: **a submitter that addresses the informee tree to a name the mediator does not subscribe under, asserted to stall rather than to reject.** An earlier revision of the design asserted a timeout reject, and §10 is why that was wrong. A mediator that never receives a tree starts no aggregation, so neither the sequence deadline nor the wall-clock backstop exists to fire, and nobody times out the mediator.

**Assert the absence by ordering, not by sleeping.** A test that waits N milliseconds and asserts nothing arrived goes flaky on a loaded machine, and this repository's rules refuse a sleep added to make a test pass. Total sequencer order gives a deterministic form instead: a verdict for the tree's root could only be a sequence **after** the tree's, so a marker submitted afterwards bounds the search.

Add to `crates/altcanton-sync/tests/mediator_service.rs`, whose `one_party_view` and `test_config` this reuses:

```rust
/// §16, and the gap §20 carries. A tree addressed to a name the mediator does
/// not subscribe under **stalls**. It does not draw a timeout reject: no
/// aggregation starts, so neither §13's sequence deadline nor its wall-clock
/// backstop exists to fire, and nobody times out the mediator.
///
/// **No sleep, and the order is what makes that possible.** A verdict for this
/// root could only be sequenced after the tree, so the marker below is a
/// sequence every verdict that was ever going to exist precedes. Reading up to
/// the marker and finding no verdict is a proof rather than a wait.
#[tokio::test]
async fn a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting() {
    let handle = SequencerHandle::spawn(1024);
    let mut cfg = test_config();
    // Low, so the sequences below carry the request past its deadline. The
    // point is that even then nothing fires, because nothing is aggregating.
    cfg.deadline_offset = 2;
    let inbox = handle.subscribe(cfg.mediator.clone()).await;
    let mut watcher = handle.subscribe("watcher".to_string()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));

    let tree = informee_tree(&[one_party_view()], &[p("alice")]);
    // Addressed to a name nothing subscribes under. `handle_payload` runs only
    // for an envelope naming the mediator, so this tree reaches no aggregation.
    handle
        .submit("p1".to_string(), vec![Envelope::to(vec!["not-the-mediator".to_string()],
            encode_informee_tree_bytes(&tree))])
        .await;
    // Four further sequences, which is past `deadline_offset`. Every live
    // aggregation sees every sequence; there is no live aggregation.
    for _ in 0..4 {
        handle.submit("p1".to_string(), vec![Envelope::broadcast(vec![9u8])]).await;
    }
    // The marker. Every verdict this run could ever emit precedes it.
    handle.submit("p1".to_string(), vec![Envelope::broadcast(b"marker".to_vec())]).await;

    loop {
        let msg = watcher.recv().await.expect("the sequencer is alive");
        for env in &msg.envelopes {
            assert!(
                decode_verdict_bytes(&env.payload).is_err(),
                "a tree the mediator never received drew a verdict at seq {}",
                msg.sequence
            );
        }
        if msg.envelopes.iter().any(|e| e.payload == b"marker") {
            break;
        }
    }
}
```

**`decode_verdict_bytes` on the four filler payloads must fail, and it does.** A `Verdict`'s field 1 is a 32-byte `root_hash`, and `hash_of` answers `CodecError::BadHashLength` for anything else.

- [ ] **Step 7: Run the whole crate, and expect green**

```sh
cargo test -p altcanton-participant -- --test-threads=1; echo $?
cargo test -p altcanton-sync; echo $?
cargo test -p altcanton-view -- --test-threads=3; echo $?
```

Run each as its own command. **Every test Task 5 and Task 7 turned red must be green here.** If any is still red, stop: the flip is incomplete and no later task fixes it.

- [ ] **Step 8: Prove the assertions can fail**

Drop the `if !v.approve { return Ok(()); }` guard. `a_rejected_batchs_later_entries_are_absent_and_that_is_not_tampering` goes red alone. Restore.

Delete check 3's loop. `a_verdict_omitting_this_participants_own_answer_is_detected` goes red alone. Restore.

Delete check 2's loop. `a_verdict_omitting_a_confirming_party_of_a_held_view_is_rejected` goes red alone, and `a_fabricated_approve_for_a_view_this_participant_does_not_hold_is_undetectable` stays green — which is what makes the accept an accept. Restore.

Emit one warning per transaction rather than per discarded view. `a_discarded_view_warns_once_and_names_its_gate` goes red alone. Restore. Then drop the `gate` field from that warning; the same test must go red again, on a different assertion.

**The stall test needs its own proof, and it takes a different shape.** It asserts an absence, so breaking the code under it produces nothing to see. Break the *test* instead: address the tree to `cfg.mediator`. The mediator then aggregates, the sequence deadline fires at the fourth filler, and a timeout verdict reaches the watcher before the marker. `a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting` goes red alone. **That red is the point of the test**: the stall depends on the addressing and on nothing else. Restore.

- [ ] **Step 9: Commit**

```sh
git add crates/altcanton-participant/src/apply.rs crates/altcanton-participant/src/run.rs \
        crates/altcanton-participant/src/submission.rs crates/altcanton-participant/src/main.rs \
        crates/altcanton-proto/proto/participant.proto \
        crates/altcanton-participant/tests/two_phase.rs \
        crates/altcanton-participant/tests/apply_verdict_events.rs \
        crates/altcanton-participant/tests/apply_loop.rs \
        crates/altcanton-participant/tests/submission_events.rs \
        crates/altcanton-participant/examples/demo_layer3.rs \
        crates/altcanton-sync/tests/mediator_service.rs docs/demo-cypher.md
git commit
```

```
Settle a request on the verdict, and report it to the client

A participant audits the verdict before acting: no counted entry rejects
while it approves, every confirming party of every view it holds appears
approving, and its own answers are present and unchanged. All three apply
to an approve and only the first to a reject, because section 10 settles
on the first rejection and truncates counted by construction.

The outcome broadcast is keyed by root hash. A verdict is a later sequence
than the request, so a submitter waiting on the request's sequence would
wait for ever. The Transaction node's offset is the verdict's sequence for
the same reason, and demo-cypher.md says so.

apply_loop.rs and submission_events.rs now spawn a mediator. Without one no
verdict exists, and every submission test would hang rather than fail.

A tree addressed past the mediator stalls, and a test pins that rather than
a timeout reject. It asserts the absence by ordering rather than sleeping.

Section 11, section 7.3 and section 19 point 15 of the 3d design.
```
---

### Task 9: The demo runs the protocol end to end

§14. **The demo must run the mediator, and it does not today.** `examples/demo_layer3.rs` spawns its own sequencer and never calls `mediator::run`; only `altcanton-sync/src/main.rs` does.

**The demo must also gain a party map, and without one every subscription is refused.** A spike measured that refusal on 2026-09-06. Given the map, the demo starts, both nodes subscribe, and all five transactions commit. Given a map that places alice on bob's node, the demo exits 1 at subscribe and names the disagreement.

**The fifth transaction changes its reason, and the narration states the old one.** The demo archives one contract twice. Layer 1 rejects the replay at apply time today, and the line says so. Under B2 the submitter's own check 4 rejects it at confirmation time, and the mediator broadcasts a reject verdict. Rewrite that sentence rather than keeping it.

**The byte-identical comparison the logging branch relied on ends here.** That comparison was a property of an observability-only change, and 3d changes behaviour.

**Files:**
- Modify: `crates/altcanton-participant/examples/demo_layer3.rs:436-473` — `start_sequencer` and `start_submission`.
- Modify: `crates/altcanton-participant/examples/demo_layer3.rs:140-242` — `scenario`, whose five `println!` calls sit at `:155`, `:172`, `:193`, `:216` and `:229`. **The narration is in `scenario`, not in `main`**; `main` at `:534-671` prints the addresses and the closing notes and needs no verdict.
- Modify: `crates/altcanton-participant/examples/demo_layer3.rs:596-597`, `:616-630` — the two subscribe calls and the two `apply_stream` spawns.

**`docs/demo-cypher.md` is not in this list.** Task 6 records the `Transaction` node's shape and the `ACTION` index, and Task 8 records what `offset` means. The writer is `pipeline.rs`, so the doc changes with it.

**Interfaces:**
- Consumes: everything Tasks 1 to 8 produce.
- Produces: nothing later tasks read.

- [ ] **Step 1: Declare the map once and derive both nodes' configuration from it**

§13 asks for one declaration. Above `start_sequencer`:

```rust
/// §13: the map is one source of truth, expressed once. Both nodes' party maps
/// and each participant's own hosted set derive from this line, so a test
/// fixture and the demo cannot drift apart.
const PARTY_MAP: &str = "alice=alice-node,bob=bob-node";
/// §13's mediator identifier. One misspelling between the two processes sends
/// every informee tree nowhere and every transaction to a timeout.
const MEDIATOR: &str = "mediator";
```

`start_sequencer` takes the map, spawns the mediator beside the sequencer, and returns the address:

```rust
async fn start_sequencer() -> Result<String, BoxError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let handle = SequencerHandle::spawn(1024);
    let parties = Topology::parse(PARTY_MAP)?;
    // Subscribe, then spawn. Delivery is live-only, so a mediator that
    // subscribed inside its own spawned future could miss a tree submitted
    // meanwhile. `altcanton-sync/src/main.rs` states the rule and this follows
    // it.
    let cfg = MediatorConfig {
        mediator: MEDIATOR.to_string(),
        parties: parties.clone(),
        deadline_offset: 20,
        deadline_backstop_ms: 30_000,
    };
    let inbox = handle.subscribe(MEDIATOR.to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    let svc = SequencerService::new(handle, parties);
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    Ok(format!("http://{addr}"))
}
```

`MediatorConfig`'s fields are public; import it from `altcanton_sync::config`.

- [ ] **Step 2: Declare each node's parties at subscribe, and pass the map to both services**

Lines 596 and 597 become:

```rust
    // §13: the map is one source of truth. Each node's hosted set is derived
    // from `PARTY_MAP` rather than written a second time, so a change to the
    // map cannot leave a node declaring parties it no longer hosts — which the
    // synchronizer would then refuse at subscribe.
    let map = Topology::parse(PARTY_MAP)?;
    let alice_parties: Vec<String> =
        map.parties_of("alice-node", 0).into_iter().map(|p| p.0).collect();
    let bob_parties: Vec<String> =
        map.parties_of("bob-node", 0).into_iter().map(|p| p.0).collect();
    let alice_stream = run::subscribe(&mut alice_client, "alice-node", &alice_parties).await?;
    let bob_stream = run::subscribe(&mut bob_client, "bob-node", &bob_parties).await?;
```

**The `apply_stream` spawns take the same derived sets**, plus `MEDIATOR`, the component list and a sequencer client each, per Task 7's signature.

`start_submission` takes the map and the mediator, and passes them to `SubmissionService::new`. Both `run::apply_stream` calls at 616 and 623 take the mediator, the components and a sequencer client.

- [ ] **Step 3: Narrate a verdict per transaction**

`SubmitCommandsResponse` now carries `root_hash` and `verdict_sequence`. Each of the five `println!` calls in `scenario` gains the verdict. The first four read like:

```rust
    println!(
        "seq {}: create a Shared contract — alice signs it and bob watches, so both store it. \
         The mediator approved it at seq {}",
        resp.sequence, resp.verdict_sequence
    );
```

The fifth is the one that changes meaning:

```rust
    let resp = submit(client, "alice", 4, vec![archive(shared.clone())]).await?;
    assert_eq!(resp.outcome, Outcome::Rejected as i32, "expected the replay to be rejected");
    println!(
        "seq {}: archive it again — the interpreter does not check activeness, so this reaches \
         the sequencer. Alice's own check 4 rejects it at confirmation time now, and the \
         mediator broadcasts a reject verdict at seq {}: {}",
        resp.sequence, resp.verdict_sequence, resp.reason
    );
```

- [ ] **Step 4: Prove §15's second criterion, which the demo cannot**

§15's second criterion is that **a conflicting pair of transactions produces one commit and one reject, and both participants agree on which.** §14 says why the demo cannot show it: "A conflicting pair needs two concurrent requests, and the demo's five transactions run in sequence, so no lock is ever contended."

**§14 then says §16 already lists it among the participant's tests, and §16 does not.** §16's nearest sentence is "A second request touching a locked contract is rejected", which Task 7 covers — and that is one participant rejecting, not two agreeing. The review of 2026-09-06 found the gap between the two sections.

Add to `crates/altcanton-participant/tests/two_phase.rs`:

```rust
/// **§15's second criterion.** Two requests consuming one contract, over two
/// `ApplyState`s that both hold it. The first takes the lock and answers
/// approve; the second is rejected by check 8 under `conflict`. Then one
/// approve verdict for the first root and one reject verdict for the second
/// reach **both** states, and each writes the same transaction and discards
/// the same one.
///
/// **Two states, not one, and that is the whole criterion.** A single
/// `ApplyState` shows a lock working. Agreement is a claim about two
/// participants reading one verdict stream, and 3b §6 recorded it as the
/// limitation this criterion closes.
#[test]
fn a_conflicting_pair_commits_once_and_both_participants_agree_which() { /* ... */ }
```

Write the body in full. It needs no sequencer: both states read the same two `Verdict` values in the same order, which is what total sequencer order guarantees them.

- [ ] **Step 5: Run the demo**

```sh
just neo4j-layer3-stop
just demo-layer3-up 2>/dev/null
```

`bootstrap()` never clears a database, and B2 changes the node shape, so the stop is not optional. Read the narration alone with `2>/dev/null`; read the events alone with `1>/dev/null`.

**All five transactions must reach a verdict.** Four approve and the fifth rejects.

**Do not re-measure the refusal.** The spike of 2026-09-06 ran a map placing alice on bob's node and watched the demo exit 1 at subscribe, naming the disagreement. That result stands, and §14 records it. Re-running it here would repeat a throwaway measurement whose standing replacement already exists: `a_node_declaring_another_participants_party_is_refused`, in Task 2. A test runs on every suite; a demo run measured once does not.

- [ ] **Step 6: Restore the fixtures**

```sh
git status --short
git checkout -- crates/altcanton-execution/tests/fixtures/
```

The demo runs `just build-contracts` as its second-to-last step, and that rewrites all six `.wasm` files on a machine with `rust-src` installed. Never commit them.

- [ ] **Step 7: Commit**

```sh
git add crates/altcanton-participant/examples/demo_layer3.rs \
        crates/altcanton-participant/tests/two_phase.rs
git commit
```

```
Run the mediator in the demo, and narrate a verdict per transaction

The demo spawned its own sequencer and never called mediator::run, and it
passed no party map, so under B2 every subscription would be refused. It
now declares the map once and derives both nodes' configuration from it,
subscribes the mediator before spawning it, and reports the verdict
sequence for each of its five transactions.

The fifth transaction changes its reason: the submitter's own check 4
rejects the replay at confirmation time, and the mediator broadcasts a
reject verdict. The narration said Layer 1 rejected it at apply time.

Section 14 of the 3d design.
```

---

### Task 10: Privacy on the wire, and measure the branch

§16's last paragraph, and §15's ten criteria. **This is the evidence that closes issue #74**, because the issue is about the wire and not the store.

**The observation seam exists.** `Sequencer::subscribe` hands back the delivery channel, and `a_subscriber_receives_only_the_envelopes_addressed_to_it` already reads it. What was missing until now is content worth measuring.

**Files:**
- Test: `crates/altcanton-participant/tests/privacy.rs` — create.
- Modify: `HANDOVER.md` — the sabotage table, regenerated, and the session's state.
- Modify: `CHANGELOG.md` — one entry.

**Interfaces:**
- Consumes: everything Tasks 1 to 9 produce.
- Produces: nothing.

- [ ] **Step 1: Write the privacy test**

Create `crates/altcanton-participant/tests/privacy.rs`. It captures what the sequencer delivers to each participant and asserts that a party's data appears in no envelope addressed elsewhere.

The fixture is the demo's third transaction, which is the sharpest case: alice exercises `Reveal` on a `Private` contract, and bob is a choice observer. Bob must receive the exercise's view and must not receive the `Private` contract's create arguments from any earlier transaction.

```rust
/// **§15's third criterion, and the evidence that closes issue #74.** The
/// criterion is the *subtree*, not the single view: §6.5 sends a maximal view
/// with its subviews inside it, and §9 has a recipient re-interpret views it
/// holds by divulgence alone.
///
/// The assertion is over bytes on the wire. It decodes each delivered envelope
/// and asserts that no view addressed to bob-node names a party alice alone is
/// an informee of.
#[tokio::test]
async fn no_party_data_travels_in_an_envelope_addressed_elsewhere() { /* ... */ }
```

Write the body in full: subscribe two channels on a `SequencerHandle` directly, submit a real confirmation request built through `request::confirmation_request`, and read both deliveries.

**Assert on the decoded envelope, not on a substring of the payload.** A byte search for `"alice"` would pass on an envelope that carried alice's data under a different encoding, and fail on one that named her legitimately as a submitter.

- [ ] **Step 2: Run it, watch it fail against the old behaviour**

**The sabotage goes in `confirmation_request`, and it is one word.** An earlier draft of this plan said to restore the old broadcast of a whole `Transaction`; that cannot be written, because `request.rs` never holds a `Transaction` — it takes views. Change the recipient envelope's constructor instead:

```rust
        // sabotage: was Envelope::to(vec![participant], ...)
        envelopes.push(Envelope::broadcast(encode_view_envelope_bytes(&env)));
```

Every participant then receives every participant's envelope, which is exactly the leak issue #74 names. The test must go red. Restore.

**This is the step that makes the test evidence.** A privacy test that has never been red against the behaviour it forbids measures nothing.

- [ ] **Step 3: Rename "reap" to "drop", per §19's sixteenth point**

§19's sixteenth point: **the word is "drop", not "reap".** The rule against a metaphor for an abstract thing decides it — removing an entry from a list is not a harvest. The actor's own event already says `dropping subscriber`, so the prose and the log disagree today.

It is a comment pass and nothing else. `git grep -n -i 'reap' -- crates` finds every occurrence; §19's sixteenth point names `sequencer.rs`, `run.rs` and `sequencer_events.rs`. **Change no identifier and no event string** — the log already says the right word, and a test asserting on `dropping subscriber` must stay green.

It sits in this task rather than an earlier one because it touches no behaviour and would otherwise pad a diff a reviewer is reading for the protocol flip.

- [ ] **Step 4: Regenerate the sabotage table**

```sh
just sabotage
```

**Nothing may edit the shared checkout while this runs**, and it edits a crate file in place. Commit first. Never edit a cell by hand: replace the whole block between the header row and the blank line after it.

- [ ] **Step 5: Run all six groups, one command at a time**

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant 2>&1 | tee /tmp/g1.log; echo $?
cargo test -p altcanton-participant -- --test-threads=1 2>&1 | tee /tmp/g2.log; echo $?
cargo test -p altcanton-store -- --test-threads=3 2>&1 | tee /tmp/g3.log; echo $?
cargo test -p altcanton-view  -- --test-threads=3 2>&1 | tee /tmp/g4.log; echo $?
cargo test -p altcanton-ledger 2>&1 | tee /tmp/g5.log; echo $?
just test-contracts 2>&1 | tee /tmp/g6.log; echo $?
```

Then, on the finished logs only:

```sh
for f in /tmp/g?.log; do echo "$f"; grep -oE '^test result: ok\. [0-9]+ passed' "$f"; done
for f in /tmp/g?.log; do grep 'test result' "$f" | grep -v '0 filtered out'; done
```

The second loop must print nothing. A result line with a non-zero filtered count is a child test binary inflating the sum.

**State the total with the commit it was measured at.** The last measured baseline is 591 across six groups, carried from `010765a` and never re-measured against `ac0f63b`.

- [ ] **Step 6: Lint**

```sh
just lint; echo $?
cargo clippy -p altcanton-sync -- -D warnings; echo $?
```

Exactly seven pre-existing warning locations. Add none. `altcanton-sync`'s own gate takes no `--all-targets`.

- [ ] **Step 7: Walk §15's ten criteria and say where each is proved**

Write the table into the PR body. Every row names a test or the demo step that proves it. A row with no evidence is a criterion this branch did not meet, and it says so rather than claiming it.

- [ ] **Step 8: File the issues this branch leaves open**

```sh
gh issue create --title "apply_sequenced has no production caller" --body "..."
gh issue create --title "A verdict for a root this participant never had pending advances the watermark and reports nothing" --body "..."
```

**And check the four §20 gaps this branch inherits rather than closes.** Issue #105 (a verdict broadcasts party names), issue #74 (closed by Step 1's test), the locks a missing informee tree holds for ever, and the mediator identifier configured twice with nothing comparing the two. Each already has a home in §20; none needs a new issue.

- [ ] **Step 9: Update the changelog and the handover**

`CHANGELOG.md` gains one entry. **A documents-only PR skips the changelog; this one is not.** B2 changes behaviour on the wire, in the store's schema and in the demo.

`HANDOVER.md` gets the sabotage table Step 3 produced, the six counts Step 4 measured with their commit, and what the next session should do.

- [ ] **Step 10: Commit and open the PR**

```sh
git add crates/altcanton-participant/tests/privacy.rs CHANGELOG.md HANDOVER.md
git commit
```

```
Prove no party's data travels in an envelope addressed elsewhere

The test captures what the sequencer delivers to each participant and
decodes it, rather than searching the payload for a name. It was measured
red against the broadcast this branch replaced, which is what makes it
evidence. Closes #74.

The sabotage table is regenerated and no cell is edited by hand.
```

Then open the PR with `/pr-summary`, and review it with `/code-review` before merging.

---

## What the review of 2026-09-06 changed

**This plan was self-reviewed, declared ready, and opened as PR #109. Four fresh-context agents then read it against the tree and returned about sixty-three findings, nine of them blockers.** The record is here because the next plan in this repository will be written by somebody who needs to know that a self-review is not a substitute for one.

**The nine blockers, and what each would have cost an executor.**

| # | Found by | What |
|---|---|---|
| 1 | logic | The confirmation arm advanced no watermark, so every participant died at the second sequence of the first transaction |
| 2 | code | Nothing implements `LedgerStore` for the Neo4j store, so §9's checks had no production store at all |
| 3 | logic | `apply_loop.rs` and `submission_events.rs` spawn no mediator, so Task 5's red tests would hang rather than go green |
| 4 | logic | `--component requires --listen`, so a recipient could hold none and would reject every view it received |
| 5 | logic | `reject_everything` recorded a `Pending` under a live root, clobbering the first request — which this plan's own test asserts against |
| 6 | consistency | Task 7's three-arm dispatch, the branch's central production code, was a five-word comment |
| 7 | consistency | `Settled.discarded` was widened in a paragraph, leaving a contradicting code block and an unpropagated cascade |
| 8 | consistency | Task 8 changed `wait_for_outcome`'s type and never showed `response_of` or the submit tail |
| 9 | code | `///` doc comments on function parameters, twice — a hard rustc error |

**Two decisions came out of it**, and the pilot took both on 2026-09-06: decision 4 on `--component`, and decision 5 on `[:ACTION {index}]`.

**One finding was a hole in the mechanism rather than in the prose, and it is the one worth remembering.** `validate_envelope` takes `&dyn LedgerStore`. Every B1 caller was a test passing a `FakeStore`, so nothing revealed that no production type implements the trait. Three prose passes over this plan would not have found it; one `grep -rn 'impl LedgerStore for'` did. **A mechanism converges in code, not in prose** — the lesson this project already recorded, reproduced.

**Five §16 assertions had no home**, against a self-review sentence claiming every one did: the two warnings, the lock freed by a rejected view, the failed write after an approve, and the participant that confirms nothing. **The claim was written in the same pass that added one §16 test**, which is how a self-review talks itself into a false total.

**One test was a control wearing a doc comment.** The §19.14 accept test's body was character-for-character a passing test's, with the concession described only in prose. A passing assertion pins nothing, and the plan then cited it as a disposition. It is now two tests in two crates, and the addressing half is the half that means anything.

---

## Self-review

Re-run after the revision of 2026-09-06.

1. **Design coverage.** §7.1's `SubscribeRequest` field is Task 2. §7.3 is Task 8. §8's twelve steps: 1 and 2 unchanged, 3 in Tasks 4 and 5, 4 and 5 in Task 5, 6 unchanged since PR #73, 7 and 8 in Task 7, 9 unchanged since PR #70, 10 unchanged, 11 in Tasks 6 and 8, 12 in Task 8. §11's two warnings are Task 8. §12's interpreter shape is Task 7. §13 is Tasks 1 and 3. §14 is Task 9. §15 is Task 10 step 7, and criterion 2 gained a test in Task 9 step 4. §16's paragraphs map to Tasks 2, 4, 5, 7, 8, 9 and 10. §19's points 5, 10, 11, 14, 15, 16, 18 and 19 each name a task.

2. **What §16 asks for that this plan does not add, and why.** Two, and both are already built. `empty_deliveries_do_not_read_as_a_gap` is in `crates/altcanton-participant/tests/apply_loop.rs`; the four delivery tests are in `crates/altcanton-sync/tests/sequencer_core.rs`. §16's two fold assertions — a view failing check 7 keeps its subviews, one failing check 4 does not — are B1's, in `tests/confirm.rs`. **Task 2's and Task 7's call-site sweeps touch three of those files and must leave their assertions alone.**

3. **Placeholder scan.** Four steps name test bodies in prose rather than writing them: Task 7 step 1, Task 8 step 1, Task 9 step 4 and Task 10 step 1. Each states what the test asserts, which fixture shape it needs, and which existing file's helpers to copy. **They are specifications, not deferrals**, and each says to stop and ask rather than guess. Every production code block is now written in full — the dispatch that was a comment is Task 7 step 5.

4. **Name and type consistency.** `Hash` is `altcanton_validation::hash::Hash` everywhere. `Pending.discarded` and `Settled.discarded` are both `Vec<ViewRejection>`, defined once in Task 7 and copied across in Task 8. The outcome channel is `(u64, ApplyOutcome)` through Task 7 and `(Hash, u64, ApplyOutcome)` from Task 8, and both tasks say so at the point of change.

5. **Execution shape.** Relay, and the header now states the chain rather than claiming every task consumes an earlier one. Tasks 1, 4 and 6 consume nothing; each is consumed later, which is why they stay in sequence.

6. **Undisposed silences.** Six conceded gaps, each with a disposition. The subscribe check's sequence argument gets the issue Task 2 step 1 files. §19 point 14's one-row accept gets two tests, in Task 2 step 6 and Task 5 step 1. §19 point 15's audit accept gets the test in Task 8 step 1. `apply_sequenced` having no production caller gets an issue in Task 10 step 8, on decision 3. The `Transaction` node's `offset` meaning the verdict's sequence is recorded in `docs/demo-cypher.md` by Task 8. Decision 5's split meaning for `[:ACTION {index}]` is recorded there by Task 6.

7. **What is still not proved.** The code blocks in this plan have not been compiled. They are written against signatures read at `4f24fc3` and verified once by an agent whose whole lens was that; the compiler is still the first thing that checks them. **Treat every block as precise intent rather than as tested code.**
