# Layer 3, 3c — the participant submission service: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the participant binary a gRPC service that accepts commands, interprets them
against the participant's own Neo4j store, submits the resulting transaction to the sequencer,
and reports what the participant's own view did with it.

**Architecture:** One new tonic service on `--listen`, inside the existing participant process.
The service builds a Wasmtime `Interpreter` per request inside one `block_in_place` region,
because `Interpreter` is not `Send`. The apply loop publishes every `(sequence, outcome)` pair on
a broadcast channel, and each request filters that stream for its own sequence.

**Tech Stack:** Rust, tonic 0.14 / prost 0.14, tokio, Wasmtime 45, neo4rs 0.8.

**Spec:** `docs/superpowers/specs/2026-08-23-altcanton-3c-submission-service-design.md`

## Global Constraints

- **Baseline:** `main` at `023fb6c`. Branch `feature/layer3-3c-service`.
- **No CI exists, and Copilot review is unavailable.** Every quality claim rests on a local run
  whose output you paste.
- **Superseded: the suite runs in SIX groups now, not five.** `altcanton-participant` takes its
  own group at `--test-threads=1`. `CLAUDE.md` carries the current commands; follow those, not
  the block below. Running the participant inside the workspace group starts a Neo4j container
  per test in parallel, which is the startup-timeout failure this very constraint warns about.
- **Run the suite in five groups, never one command.** Three need Docker, and running two Docker
  groups at once produces `WaitContainer(StartupTimeout)` failures that read like code faults:
  ```sh
  cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger
  cargo test -p altcanton-store -- --test-threads=3
  cargo test -p altcanton-view  -- --test-threads=3
  cargo test -p altcanton-ledger
  just test-contracts
  ```
- **Sum test counts with a whole-line pattern:** `grep -oE '^test result: ok\. [0-9]+ passed'`.
  An `awk` field split undercounts, because a crate runs several targets.
- **Lint:** `just lint`, not `cargo clippy --workspace`. The latter does not reach the example
  contracts. Baseline is exit 0 with 7 warnings; do not add an eighth.
- **`cargo fmt --all --check` is not a gate.** Never reformat an existing line. Write a new line
  in the style of the file it joins.
- **Stage new files by name.** `git status --short | grep -v '^??'` drops untracked files, so a
  new test file goes missing while every edited file is staged. This has happened before.
- **Every assertion must be shown to fail before it is trusted.** A test that cannot fail proves
  nothing. Each task's "run it and watch it fail" step is not optional.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It breaks every guest.
- **No new dependency is needed.** Everything this plan uses is already in the workspace.
- **`cargo build --workspace` does NOT compile examples.** Measured at `332b3a6`: touching
  `examples/demo_layer3.rs` and rebuilding recompiled nothing. Use
  `cargo build --workspace --examples` wherever this plan says to prove the workspace builds.
  Tasks 4, 7 and 8 all change code the demo calls, and a plain build passes with the demo broken.

---

## File Structure

| File | Responsibility | Task |
|---|---|---|
| `crates/altcanton-proto/proto/participant.proto` | **Create.** The `Submission` service and its messages. | 1 |
| `crates/altcanton-proto/build.rs` | Modify. Compile the new proto. | 1 |
| `crates/altcanton-proto/src/lib.rs` | Modify. Add the `participant` module. | 1 |
| `crates/altcanton-proto/src/codec.rs` | Modify. `proto_to_args` becomes `pub`. | 1 |
| `crates/altcanton-proto/tests/participant_wire.rs` | **Create.** The new messages round-trip. | 1 |
| `crates/altcanton-participant/src/config.rs` | Modify. `--listen`, `--component`, the flag chain. | 2 |
| `crates/altcanton-participant/tests/config.rs` | Modify. The new flags and every rejection. | 2 |
| `crates/altcanton-store/src/lib.rs` | Modify. `Neo4jStore` derives `Clone`. | 3 |
| `crates/altcanton-store/tests/integration.rs` | Modify. A clone reads what the original wrote. | 3 |
| `crates/altcanton-participant/Cargo.toml` | Modify. `altcanton-execution` and `altcanton-store` become real dependencies; `serde_json` goes. | 3 |
| `crates/altcanton-participant/src/run.rs` | Modify. `apply_stream` publishes outcomes. | 4 |
| `crates/altcanton-participant/tests/apply_loop.rs` | Modify. An outcome reaches a subscriber. | 4 |
| `crates/altcanton-participant/src/submission.rs` | **Create.** The wait helper, then the service. | 5, 6 |
| `crates/altcanton-participant/src/lib.rs` | Modify. Declare the module. | 5 |
| `crates/altcanton-participant/tests/submission.rs` | **Create.** Validation, statuses, the hand-built request. | 6 |
| `crates/altcanton-participant/src/main.rs` | Modify. Startup order and shutdown. | 7 |
| `crates/altcanton-participant/examples/demo_layer3.rs` | Modify. Drive the five transactions through the service. | 8 |
| `CHANGELOG.md`, `HANDOVER.md`, `docs/contract-language.md` | Modify. | 9 |

**Two files carry the new code.** `submission.rs` holds the wait helper and the service;
`participant.proto` holds the wire. `client.rs`, `run.rs` and `config.rs` each own one concern
already, and none of them fits a request handler.

---

### Task 1: The wire interface

**Files:**
- Create: `crates/altcanton-proto/proto/participant.proto`
- Modify: `crates/altcanton-proto/build.rs`
- Modify: `crates/altcanton-proto/src/lib.rs`
- Modify: `crates/altcanton-proto/src/codec.rs:85,108`
- Test: `crates/altcanton-proto/tests/participant_wire.rs` (create)

**Interfaces:**
- Consumes: nothing.
- Produces: `altcanton_proto::participant::{SubmitCommandsRequest, SubmitCommandsResponse,
  Command, CreateCommand, ExerciseCommand, FetchCommand, Arguments, Outcome}`, the generated
  `submission_server::{Submission, SubmissionServer}` and `submission_client::SubmissionClient`,
  and both halves of the field-map codec, which become public together:
  `altcanton_proto::codec::proto_to_args(&[tx::FieldEntry]) -> Result<FieldMap, CodecError>` and
  `altcanton_proto::codec::args_to_proto(&FieldMap) -> Vec<tx::FieldEntry>`.

- [ ] **Step 1: Write the failing test**

Create `crates/altcanton-proto/tests/participant_wire.rs`:

```rust
//! The 3c submission wire. These messages carry a client's commands to one
//! participant, so every field a client sets must survive prost's round trip.

use altcanton_proto::participant::{
    command::Kind, Arguments, Command, CreateCommand, ExerciseCommand, Outcome,
    SubmitCommandsRequest, SubmitCommandsResponse,
};
use altcanton_proto::transaction as tx;
use prost::Message;

fn entry(key: &str, i: i64) -> tx::FieldEntry {
    tx::FieldEntry {
        key: key.to_string(),
        value: Some(tx::Value { v: Some(tx::value::V::Int(i)) }),
    }
}

#[test]
fn a_create_command_round_trips() {
    let req = SubmitCommandsRequest {
        act_as: vec!["alice".into()],
        seed: vec![7u8; 32],
        commands: vec![Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
                arguments: Some(Arguments { fields: vec![entry("count", 1)] }),
            })),
        }],
    };
    let back = SubmitCommandsRequest::decode(req.encode_to_vec().as_slice()).unwrap();
    assert_eq!(back, req);
}

/// The optional code ref is the whole point of the field: a client that names the
/// choice's template gets the host's agreement check, and one that does not is
/// still a valid request. Both cases must survive the wire.
#[test]
fn an_exercise_command_carries_its_template_claim_or_no_claim() {
    let claimed = ExerciseCommand {
        target: "3#0".into(),
        choice: "Increment".into(),
        argument: Some(Arguments { fields: vec![] }),
        code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
    };
    let bare = ExerciseCommand { code_ref: None, ..claimed.clone() };

    let back_claimed = ExerciseCommand::decode(claimed.encode_to_vec().as_slice()).unwrap();
    let back_bare = ExerciseCommand::decode(bare.encode_to_vec().as_slice()).unwrap();

    assert_eq!(back_claimed.code_ref.unwrap().name, "Counter");
    assert!(back_bare.code_ref.is_none(), "an absent claim must stay absent");
}

/// proto3 reads an unset enum field as its zero value. If zero meant APPLIED, a
/// response that set nothing would report success.
#[test]
fn an_unset_outcome_is_unspecified_rather_than_applied() {
    let empty = SubmitCommandsResponse::decode(&[] as &[u8]).unwrap();
    assert_eq!(empty.outcome(), Outcome::Unspecified);
    assert_eq!(Outcome::Unspecified as i32, 0);
}

/// The service decodes a client's arguments with this. It was private before 3c.
#[test]
fn proto_to_args_is_reachable_and_rejects_a_repeated_name() {
    let ok = altcanton_proto::codec::proto_to_args(&[entry("a", 1), entry("b", 2)]).unwrap();
    assert_eq!(ok.0.len(), 2);
    let err = altcanton_proto::codec::proto_to_args(&[entry("a", 1), entry("a", 2)]).unwrap_err();
    assert!(format!("{err:?}").contains('a'), "{err:?}");
}

/// The demo builds its requests from the contract types: `exercise_args` hands it
/// `Vec<Leaf>`, `From` turns that into a `FieldMap`, and this turns that into the
/// wire. Both halves must be reachable, and they must agree.
#[test]
fn args_to_proto_is_reachable_and_round_trips_with_its_twin() {
    let entries = vec![entry("a", 1), entry("b", 2)];
    let fm = altcanton_proto::codec::proto_to_args(&entries).unwrap();
    assert_eq!(altcanton_proto::codec::args_to_proto(&fm), entries);
}
```

- [ ] **Step 2: Run it and watch it fail**

```sh
cargo test -p altcanton-proto --test participant_wire 2>&1 | tail -20
```

Expected: FAIL to compile — `could not find 'participant' in 'altcanton_proto'`, and
`function 'proto_to_args' is private`.

- [ ] **Step 3: Create the proto**

Create `crates/altcanton-proto/proto/participant.proto`:

```proto
syntax = "proto3";
package altcanton.participant;

import "transaction.proto";

// A client submits commands to one participant. The participant interprets them
// against its own view, submits the result for global ordering, and reports what
// its own view then did. The outcome is local: there is no global verdict before 3d.
service Submission {
  rpc SubmitCommands(SubmitCommandsRequest) returns (SubmitCommandsResponse);
}

message SubmitCommandsRequest {
  repeated string act_as = 1;      // the parties the client acts as
  bytes seed = 2;                  // exactly 32 bytes, client-supplied
  repeated Command commands = 3;   // at least one
}

message Command {
  oneof kind {
    CreateCommand create = 1;
    ExerciseCommand exercise = 2;
    FetchCommand fetch = 3;
  }
}

message CreateCommand {
  altcanton.transaction.CodeRef code_ref = 1;
  Arguments arguments = 2;
}

message ExerciseCommand {
  string target = 1;
  string choice = 2;
  Arguments argument = 3;
  // The choice's template. Optional, because the target's own code ref stands when
  // the client does not claim one. The host compares a claim it does receive.
  optional altcanton.transaction.CodeRef code_ref = 4;
}

message FetchCommand {
  string target = 1;
  repeated string actors = 2;
}

// No message field may need Rust code to construct. That rule keeps a client in
// another language possible without a schema-discovery RPC; see the spec, section 4.
message Arguments {
  repeated altcanton.transaction.FieldEntry fields = 1;
}

message SubmitCommandsResponse {
  uint64 sequence = 1;   // the sequence the sequencer assigned, set for every outcome
  Outcome outcome = 2;
  string reason = 3;     // set only when outcome is REJECTED
}

// Mirrors altcanton_view::ApplyOutcome. UNSPECIFIED holds tag 0 deliberately:
// proto3 reads an unset enum field as its zero value.
enum Outcome {
  OUTCOME_UNSPECIFIED = 0;
  APPLIED = 1;
  REJECTED = 2;
  SKIPPED = 3;
}
```

- [ ] **Step 4: Compile it and export the module**

In `crates/altcanton-proto/build.rs`, extend the list:

```rust
    tonic_prost_build::configure()
        .compile_protos(
            &["proto/sequencer.proto", "proto/transaction.proto", "proto/participant.proto"],
            &["proto"],
        )?;
```

In `crates/altcanton-proto/src/lib.rs`, after the `transaction` module:

```rust
pub mod participant {
    tonic::include_proto!("altcanton.participant");
}
```

Do **not** re-export `SubmitCommandsRequest` or `SubmitCommandsResponse` unqualified. The
unqualified `SubmitRequest` and `SubmitResponse` already belong to `altcanton.sequencer`.

In `crates/altcanton-proto/src/codec.rs`, make both halves of the field-map codec reachable.
They are a pair and 3c needs both: the service decodes a client's arguments, and the demo
encodes its own. Change line 85 from `fn args_to_proto` to:

```rust
/// Also used by a client building a `SubmitCommandsRequest`: `create_args` and
/// `exercise_args` hand it `Vec<Leaf>`, which becomes a `FieldMap`, which becomes this.
pub fn args_to_proto(fm: &FieldMap) -> Vec<tx::FieldEntry> {
```

and line 108 from `fn proto_to_args` to:

```rust
/// Also used by the 3c submission service, which decodes a client's arguments with it.
pub fn proto_to_args(entries: &[tx::FieldEntry]) -> Result<FieldMap, CodecError> {
```

Leave the long comment above `proto_to_args` exactly as it is.

- [ ] **Step 5: Run the test and watch it pass**

```sh
cargo test -p altcanton-proto --test participant_wire 2>&1 | tail -12
```

Expected: `test result: ok. 5 passed`.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-proto/proto/participant.proto \
        crates/altcanton-proto/tests/participant_wire.rs \
        crates/altcanton-proto/build.rs \
        crates/altcanton-proto/src/lib.rs \
        crates/altcanton-proto/src/codec.rs
git commit -m "feat: declare the 3c submission wire

ExerciseCommand carries an optional code ref because
interp::Command::Exercise does, and the host compares that claim
against the code ref it resolves itself. Without the field a client
built by hand could never make the claim, so it would get weaker
validation than a Rust client for good.

Both halves of the field-map codec become pub. The service decodes a
client's arguments with one, and the demo encodes its own with the
other. proto_to_args already rejects an empty field name and a
repeated one, because a peer's transaction arrives through it too."
```

---

### Task 2: The two new flags

**Files:**
- Modify: `crates/altcanton-participant/src/config.rs`
- Modify: `crates/altcanton-participant/tests/config.rs`

**Interfaces:**
- Consumes: nothing.
- Produces: `ParticipantConfig { listen: Option<String>, components: Vec<(String, PathBuf)>, .. }`,
  with every requirement checked inside `ParticipantConfig::parse`.

**Note on scope.** `main.rs:21-23` currently rejects `--store-uri` without `--parties` at run
time. This task moves that check into `parse`, so all three flag rules are checked in one place
and every one of them is unit-testable. Task 7 deletes the check from `main.rs`.

- [ ] **Step 1: Write the failing tests**

Append to `crates/altcanton-participant/tests/config.rs`:

```rust
use std::path::PathBuf;

#[test]
fn parses_listen_and_repeated_components() {
    let cfg = ParticipantConfig::parse(
        [
            "--id", "p1", "--parties", "alice", "--synchronizer", "http://127.0.0.1:50051",
            "--store-uri", "bolt://127.0.0.1:7687", "--listen", "127.0.0.1:50061",
            "--component", "counter=/tmp/counter.wasm",
            "--component", "iou=/tmp/iou.wasm",
        ]
        .into_iter()
        .map(String::from),
    )
    .unwrap();
    assert_eq!(cfg.listen.as_deref(), Some("127.0.0.1:50061"));
    assert_eq!(
        cfg.components,
        vec![
            ("counter".to_string(), PathBuf::from("/tmp/counter.wasm")),
            ("iou".to_string(), PathBuf::from("/tmp/iou.wasm")),
        ]
    );
}

fn parse_err(args: &[&str]) -> String {
    ParticipantConfig::parse(args.iter().map(|s| s.to_string())).unwrap_err()
}

#[test]
fn a_component_without_an_equals_sign_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x", "--component", "counter.wasm",
    ]);
    assert!(err.contains("--component"), "{err}");
}

/// ComponentRegistry::new rejects a duplicate module id too, but only once the
/// participant is already connecting. Rejecting here names the flag, not the module.
#[test]
fn one_package_named_twice_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x",
        "--component", "counter=/a.wasm", "--component", "counter=/b.wasm",
    ]);
    assert!(err.contains("counter"), "{err}");
    assert!(err.contains("--component"), "{err}");
}

#[test]
fn listen_without_store_uri_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--parties", "alice", "--synchronizer", "http://x",
        "--listen", "127.0.0.1:1", "--component", "c=/a.wasm",
    ]);
    assert!(err.contains("--store-uri"), "{err}");
}

#[test]
fn listen_without_a_component_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--parties", "alice", "--synchronizer", "http://x",
        "--store-uri", "bolt://x", "--listen", "127.0.0.1:1",
    ]);
    assert!(err.contains("--component"), "{err}");
}

/// A view that projects to no party witnesses nothing, stores nothing, and still
/// looks healthy. --listen inherits the requirement through --store-uri.
#[test]
fn store_uri_without_parties_is_rejected() {
    let err = parse_err(&[
        "--id", "p1", "--synchronizer", "http://x", "--store-uri", "bolt://x",
    ]);
    assert!(err.contains("--parties"), "{err}");
}
```

- [ ] **Step 2: Run them and watch them fail**

```sh
cargo test -p altcanton-participant --test config 2>&1 | tail -20
```

Expected: FAIL to compile — `no field 'listen' on type 'ParticipantConfig'`.

- [ ] **Step 3: Add the fields, the parsing and the rules**

In `crates/altcanton-participant/src/config.rs`, extend the doc comment's flag list, then add to
the struct:

```rust
    pub store_pass: Option<String>,
    /// The address the submission service binds (3c). A bare `host:port`, matching
    /// the synchronizer's `--listen` rather than `--synchronizer`, which is a URI.
    pub listen: Option<String>,
    /// One package and the wasm component that serves it, repeatable (3c). Feeds
    /// `Interpreter::new` directly.
    pub components: Vec<(String, std::path::PathBuf)>,
```

Add the two locals beside the others in `parse`:

```rust
        let mut listen = None;
        let mut components: Vec<(String, std::path::PathBuf)> = Vec::new();
```

Add the two arms beside `--store-pass`:

```rust
                "--listen" => listen = Some(it.next().ok_or("--listen needs a value")?),
                "--component" => {
                    let raw = it.next().ok_or("--component needs a value")?;
                    let (pkg, path) = raw
                        .split_once('=')
                        .ok_or("--component needs <package>=<path>")?;
                    // `ComponentRegistry::new` rejects a duplicate module id as well, but
                    // only once the participant is already starting up. Failing here names
                    // the flag rather than the module.
                    if components.iter().any(|(p, _)| p == pkg) {
                        return Err(format!("--component names package {pkg} twice"));
                    }
                    components.push((pkg.to_string(), std::path::PathBuf::from(path)));
                }
```

Replace the trailing `Ok(ParticipantConfig { .. })` with the checks and then the value:

```rust
        let parties = parties.unwrap_or_default();
        // The view projects to the hosted parties. With none, the participant
        // witnesses nothing, stores nothing, and still looks healthy.
        if store_uri.is_some() && parties.is_empty() {
            return Err("--parties is required with --store-uri: it is the set the view projects to".into());
        }
        // The submission service interprets against the participant's own store, and a
        // participant with no component can interpret nothing.
        if listen.is_some() {
            if store_uri.is_none() {
                return Err("--listen requires --store-uri: the service interprets against this participant's store".into());
            }
            if components.is_empty() {
                return Err("--listen requires at least one --component: a participant with none can interpret nothing".into());
            }
        }
        Ok(ParticipantConfig {
            id: id.ok_or("--id is required")?,
            parties,
            synchronizer: synchronizer.ok_or("--synchronizer is required")?,
            submit,
            store_uri,
            store_user,
            store_pass,
            listen,
            components,
        })
```

- [ ] **Step 5: Run them and watch them pass**

```sh
cargo test -p altcanton-participant --test config 2>&1 | tail -12
```

Expected: `test result: ok.` with six more tests than before.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-participant/src/config.rs crates/altcanton-participant/tests/config.rs
git commit -m "feat: add --listen and --component to the participant

The flag requirements chain. --listen needs --store-uri because the
service interprets against this participant's store, --listen needs a
--component because a participant with none can interpret nothing, and
--store-uri already needed --parties.

That last check moves here from main.rs. All three now fail at parse
time, before the participant connects to anything, and all three have
a test."
```

---

### Task 3: A cloneable store, and the crate's real dependencies

**Files:**
- Modify: `crates/altcanton-store/src/lib.rs:11`
- Modify: `crates/altcanton-store/tests/integration.rs`
- Modify: `crates/altcanton-participant/Cargo.toml`

**Interfaces:**
- Consumes: nothing.
- Produces: `Neo4jStore: Clone`, so the service can hold one store and clone it into an
  `Rc<Neo4jStore>` per request. `altcanton_execution` and `altcanton_store` become nameable from
  `altcanton-participant`.

**Why this task exists.** `Neo4jReader::new` takes `Rc<Neo4jStore>` (`neo4j.rs:12`), and an `Rc`
cannot be built from `ParticipantStore.inner`, which the service only borrows. Connecting to
Neo4j per request would fix the types and add a second per-request cost. `Neo4jStore`'s only
field is a `neo4rs::Graph`, which neo4rs documents as cheaply cloneable and reference-counted, so
one connection pool serves every request.

- [ ] **Step 1: Write the failing test**

Append to `crates/altcanton-store/tests/integration.rs`. It already imports everything below;
`start()` is the file's own container helper and it does **not** bootstrap, so the test does.

```rust
/// The 3c submission service holds one store and clones it into an `Rc` per request,
/// so a clone must share the connection pool rather than open a second one. Reading
/// back what the original committed is what proves they are the same pool.
#[tokio::test]
async fn a_cloned_store_reads_what_the_original_wrote() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    let tx = Transaction { seed: altcanton_model::Seed::ZERO, submitters: vec![PartyId("alice".into())], roots: vec![
        Action::Create(Create { contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())), observers: vec![],
            arguments: fm!{"x" => 1i64} })
    ] };
    // `commit` derives the stored id; the one in the `Create` is not it.
    let committed = store.commit(&tx).await.unwrap();
    let cid = committed.contract_ids[0].clone();

    let twin = store.clone();
    let row = twin.resolve_contract(&cid).await.unwrap().unwrap();
    assert_eq!(row.arguments, fm!{"x" => 1i64});
}
```

- [ ] **Step 2: Run it and watch it fail**

```sh
cargo test -p altcanton-store --test integration a_cloned_store -- --test-threads=3 2>&1 | tail -20
```

Expected: FAIL to compile — `no method named 'clone' found for struct 'Neo4jStore'`.

- [ ] **Step 3: Derive Clone**

In `crates/altcanton-store/src/lib.rs`, above `pub struct Neo4jStore`:

```rust
/// `Clone` shares the connection pool: `neo4rs::Graph` is reference-counted, so a
/// clone is a handle rather than a second connection. The 3c submission service
/// relies on that, because `Neo4jReader` needs an owned `Rc<Neo4jStore>` per request.
#[derive(Clone)]
pub struct Neo4jStore {
    pub graph: Graph,
}
```

- [ ] **Step 4: Run it and watch it pass**

```sh
cargo test -p altcanton-store -- --test-threads=3 2>&1 | tail -12
```

Expected: `test result: ok. 18 passed` (17 before, plus this one).

- [ ] **Step 5: Fix the participant's dependencies**

In `crates/altcanton-participant/Cargo.toml`, move two path dependencies up into
`[dependencies]` and delete one dev-dependency:

```toml
[dependencies]
altcanton-proto = { path = "../altcanton-proto" }
altcanton-model = { path = "../altcanton-model" }
altcanton-view = { path = "../altcanton-view" }
# From 3c the binary links the interpreter and names Neo4jStore: the submission
# service interprets a client's commands against this participant's own store.
altcanton-execution = { path = "../altcanton-execution" }
altcanton-store = { path = "../altcanton-store" }
tokio = { workspace = true }
tonic = { workspace = true }
```

In `[dev-dependencies]`, delete the `altcanton-execution` line together with the comment above
it that begins "The Layer 3 demo authors its transactions", and delete the `serde_json` line. No
file in the crate uses `serde_json`; confirm with `rg serde_json crates/altcanton-participant/`
before deleting.

- [ ] **Step 6: Prove the workspace still builds**

```sh
cargo build --workspace --examples 2>&1 | tail -5
rg -n 'serde_json' crates/altcanton-participant/ || echo "serde_json is gone"
```

Expected: build succeeds, and the grep finds nothing.

- [ ] **Step 7: Commit**

```bash
git add crates/altcanton-store/src/lib.rs crates/altcanton-store/tests/integration.rs \
        crates/altcanton-participant/Cargo.toml
git commit -m "feat: make Neo4jStore cloneable for the submission service

Neo4jReader::new takes an Rc<Neo4jStore>, and an Rc cannot be built
from a borrowed ParticipantStore.inner. Connecting per request would
fix the types and open a connection per submission. Neo4jStore's one
field is a neo4rs Graph, which is reference-counted, so a clone is a
handle onto the same pool.

altcanton-execution and altcanton-store become real dependencies of
altcanton-participant, because the binary links the interpreter from
3c onward. serde_json leaves: no file in the crate uses it."
```

---

### Task 4: The apply loop publishes its outcomes

**Files:**
- Modify: `crates/altcanton-participant/src/run.rs:32-43,55-70`
- Modify: `crates/altcanton-participant/tests/apply_loop.rs`
- Modify: `crates/altcanton-participant/examples/demo_layer3.rs:527,533` (call sites only)

**Interfaces:**
- Consumes: nothing.
- Produces:
  ```rust
  pub async fn apply_stream(
      stream: tonic::Streaming<altcanton_proto::SequencedMessage>,
      store: ParticipantStore,
      id: String,
      parties: Vec<PartyId>,
      outcomes: tokio::sync::broadcast::Sender<(u64, ApplyOutcome)>,
  ) -> Result<(), BoxError>;

  pub async fn subscribe_and_apply(
      client: SequencerClient<Channel>,
      store: ParticipantStore,
      id: String,
      parties: Vec<PartyId>,
      outcomes: tokio::sync::broadcast::Sender<(u64, ApplyOutcome)>,
  ) -> Result<(), BoxError>;

  pub const QUEUE: usize = 1024;
  ```
  **`subscribe_and_apply` above is superseded. See "Corrections after execution" below.**

  `ApplyOutcome` already derives `Clone`, which `broadcast` requires.

- [ ] **Step 1: Write the failing test**

Append to `crates/altcanton-participant/tests/apply_loop.rs`. `start_store()`, `start_sequencer()`
and `a_create()` are the file's own helpers; `start_store` bootstraps and `start_sequencer`
returns an `http://host:port` string.

```rust
/// A submitting request learns its own verdict from this channel and nothing else,
/// so an outcome that is applied but never published leaves that request waiting
/// forever. Assert the publish, not just the apply.
#[tokio::test(flavor = "multi_thread")]
async fn every_applied_sequence_is_published_to_subscribers() {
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

    let seq = client::submit(&mut c, "p1".into(), codec::encode_bytes(&a_create()))
        .await
        .unwrap();

    let (got_seq, outcome) =
        tokio::time::timeout(std::time::Duration::from_secs(60), rx.recv())
            .await
            .expect("the loop should publish this sequence, not leave a request waiting")
            .unwrap();
    assert_eq!(got_seq, seq);
    assert_eq!(outcome, altcanton_view::ApplyOutcome::Applied);
}
```

- [ ] **Step 2: Run it and watch it fail**

```sh
cargo test -p altcanton-participant --test apply_loop every_applied_sequence 2>&1 | tail -20
```

Expected: FAIL to compile — `this function takes 4 arguments but 5 arguments were supplied`.

- [ ] **Step 3: Publish each outcome**

In `crates/altcanton-participant/src/run.rs`, make `QUEUE` public so the service can size its
channel to match, and import the outcome type's channel:

```rust
/// The apply queue's depth. The 3c outcome broadcast matches it: a smaller channel
/// could lag a waiting request while the apply loop itself is healthy.
pub const QUEUE: usize = 1024;
```

Add the parameter to both functions and thread it through:

```rust
pub async fn subscribe_and_apply(
    mut client: SequencerClient<Channel>,
    store: ParticipantStore,
    id: String,
    parties: Vec<PartyId>,
    outcomes: tokio::sync::broadcast::Sender<(u64, ApplyOutcome)>,
) -> Result<(), BoxError> {
    let stream = subscribe(&mut client, &id).await?;
    apply_stream(stream, store, id, parties, outcomes).await
}
```

`subscribe_and_apply` above is superseded. See "Corrections after execution" below.

```rust
pub async fn apply_stream(
    mut stream: tonic::Streaming<altcanton_proto::SequencedMessage>,
    store: ParticipantStore,
    id: String,
    parties: Vec<PartyId>,
    outcomes: tokio::sync::broadcast::Sender<(u64, ApplyOutcome)>,
) -> Result<(), BoxError> {
```

Inside the worker, replace the three-arm `match` on the outcome with one that logs and then
publishes:

```rust
            match codec::decode_bytes(&msg.payload) {
                Ok(txn) => match apply_sequenced(&store, msg.sequence, &txn, &parties).await {
                    Ok(outcome) => {
                        match &outcome {
                            ApplyOutcome::Applied => println!("[{}] applied seq={}", id, msg.sequence),
                            ApplyOutcome::Skipped => {}
                            ApplyOutcome::Rejected(r) => {
                                eprintln!("[{}] rejected seq={}: {}", id, msg.sequence, r)
                            }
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
                    Err(e) => return Err(format!("[{}] store error at seq {}: {:?}", id, msg.sequence, e)),
                },
```

- [ ] **Step 4: Fix the three existing call sites**

`a_store_failure_stops_the_loop` in `crates/altcanton-participant/tests/apply_loop.rs:72-77`
calls `run::apply_stream` with four arguments. That test does not care about outcomes, so give
it a channel and drop the receiver:

```rust
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    let loop_handle = tokio::spawn(run::apply_stream(
        stream,
        store,
        "p1".to_string(),
        vec![PartyId("alice".into())],
        outcomes,
    ));
```

A `send` with no receivers is not an error, so dropping the receiver is safe.

Then the demo's two call sites.

In `crates/altcanton-participant/examples/demo_layer3.rs`, Task 8 rewrites this file properly.
For now give each `run::apply_stream` call a channel so the workspace compiles. Add before the
two spawns:

```rust
    let (alice_outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let (bob_outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
```

and pass `alice_outcomes` and `bob_outcomes` as the fifth argument to the matching call.

- [ ] **Step 5: Run it and watch it pass**

```sh
cargo test -p altcanton-participant --test apply_loop 2>&1 | tail -12
cargo build --workspace --examples 2>&1 | tail -3
```

Expected: the apply_loop tests pass, and the workspace builds.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-participant/src/run.rs \
        crates/altcanton-participant/tests/apply_loop.rs \
        crates/altcanton-participant/examples/demo_layer3.rs
git commit -m "feat: publish each sequence's outcome from the apply loop

A submitting request learns its own verdict here and nowhere else.
The loop printed each outcome and dropped it, so a request would have
had no way to find out what its own transaction did.

The channel is sized to the apply queue. A smaller one could lag a
waiting request while the apply loop itself is healthy, which would
turn a healthy submission into an Internal error."
```

---

### Task 5: The outcome-wait helper

**Files:**
- Create: `crates/altcanton-participant/src/submission.rs`
- Modify: `crates/altcanton-participant/src/lib.rs`

**Interfaces:**
- Consumes: `run::QUEUE`, `ApplyOutcome` from Task 4.
- Produces:
  ```rust
  pub async fn wait_for_outcome(
      rx: &mut tokio::sync::broadcast::Receiver<(u64, ApplyOutcome)>,
      sequence: u64,
  ) -> Result<ApplyOutcome, tonic::Status>;
  ```

**Why a free function.** Its two failure paths need tests, and code inlined into the service's
request method cannot be driven past a channel's capacity from a test.

- [ ] **Step 1: Write the failing tests**

Create `crates/altcanton-participant/src/submission.rs` with only the tests and the imports:

```rust
//! The 3c submission service: one tonic server on `--listen`, serving `Submission`.
//!
//! *The service* is that server. *A request* is one in-flight `SubmitCommands`
//! exchange inside it — tonic's own noun. A request is not a process and not a
//! thread: tonic serves it inside a tokio task, and the runtime may move that task
//! between worker threads at any await. The interpreter's lifetime turns on that.

use altcanton_view::ApplyOutcome;
use tokio::sync::broadcast::Receiver;
use tonic::Status;

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::broadcast;

    #[tokio::test]
    async fn returns_the_outcome_for_its_own_sequence_and_ignores_the_rest() {
        let (tx, mut rx) = broadcast::channel(16);
        tx.send((1, ApplyOutcome::Skipped)).unwrap();
        tx.send((2, ApplyOutcome::Rejected("nope".into()))).unwrap();
        tx.send((3, ApplyOutcome::Applied)).unwrap();
        assert_eq!(wait_for_outcome(&mut rx, 3).await.unwrap(), ApplyOutcome::Applied);
    }

    /// The apply loop stops when a store write fails. Nothing will ever report this
    /// sequence, so waiting forever is the one answer that must not happen.
    #[tokio::test]
    async fn a_closed_channel_aborts_rather_than_hanging() {
        let (tx, mut rx) = broadcast::channel::<(u64, ApplyOutcome)>(16);
        drop(tx);
        let err = wait_for_outcome(&mut rx, 1).await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::Aborted);
    }

    /// The sequence being waited for is still in the buffer here. Reading past the
    /// lag would answer with a later message's outcome, which is worse than failing.
    #[tokio::test]
    async fn lagging_past_capacity_fails_rather_than_answering_wrongly() {
        let (tx, mut rx) = broadcast::channel(2);
        for seq in 0..5u64 {
            tx.send((seq, ApplyOutcome::Applied)).unwrap();
        }
        let err = wait_for_outcome(&mut rx, 4).await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::Internal);
    }
}
```

In `crates/altcanton-participant/src/lib.rs`, add the module beside the others:

```rust
pub mod submission;
```

- [ ] **Step 2: Run them and watch them fail**

```sh
cargo test -p altcanton-participant --lib submission 2>&1 | tail -20
```

Expected: FAIL to compile — `cannot find function 'wait_for_outcome' in this scope`.

- [ ] **Step 3: Write the helper**

In `crates/altcanton-participant/src/submission.rs`, above the `mod tests` block:

```rust
/// Wait for the apply loop's verdict on one sequence.
///
/// A free function rather than code inside the service, so both failure paths have
/// tests: code inlined into a request method cannot be driven past a channel's
/// capacity from a test.
pub async fn wait_for_outcome(
    rx: &mut Receiver<(u64, ApplyOutcome)>,
    sequence: u64,
) -> Result<ApplyOutcome, Status> {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match rx.recv().await {
            Ok((seq, outcome)) if seq == sequence => return Ok(outcome),
            Ok(_) => continue,
            // The apply loop stopped, so nothing will ever report this sequence.
            Err(RecvError::Closed) => {
                return Err(Status::aborted(
                    "the apply loop stopped before it reported this submission",
                ))
            }
            // Outcomes were dropped and this sequence may be among them. Reading on
            // would answer with a later message's verdict.
            Err(RecvError::Lagged(n)) => {
                return Err(Status::internal(format!(
                    "the outcome stream lagged past {n} messages; this submission's verdict may be among them"
                )))
            }
        }
    }
}
```

- [ ] **Step 4: Run them and watch them pass**

```sh
cargo test -p altcanton-participant --lib submission 2>&1 | tail -12
```

Expected: `test result: ok. 3 passed`.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-participant/src/submission.rs crates/altcanton-participant/src/lib.rs
git commit -m "feat: add the outcome-wait helper

A free function rather than code inside the service, because both of
its failure paths need tests and inlined code cannot be driven past a
channel's capacity from one.

A lag returns Internal rather than reading on. The sequence being
waited for may be among the dropped messages, so continuing would
answer with a later transaction's verdict."
```

---

### Task 6: The submission service

**Files:**
- Modify: `crates/altcanton-participant/src/submission.rs`
- Test: `crates/altcanton-participant/tests/submission.rs` (create)

**Interfaces:**
- Consumes: `wait_for_outcome` (Task 5), `run::QUEUE` (Task 4), `Neo4jStore: Clone` (Task 3),
  the generated proto types (Task 1).
- Produces:
  ```rust
  pub struct SubmissionService { /* private */ }
  impl SubmissionService {
      pub fn new(
          id: String,
          parties: Vec<String>,
          store: altcanton_store::Neo4jStore,
          components: Vec<(String, std::path::PathBuf)>,
          sequencer: altcanton_proto::SequencerClient<tonic::transport::Channel>,
          outcomes: tokio::sync::broadcast::Sender<(u64, ApplyOutcome)>,
      ) -> Self;
  }
  ```
  **The `outcomes` field above is superseded. See "Corrections after execution" below.**

  plus `impl Submission for SubmissionService`, so Task 7 can wrap it in
  `SubmissionServer::new`.

- [ ] **Step 1: Write the failing tests**

Create `crates/altcanton-participant/tests/submission.rs`:

```rust
//! The submission service's request validation and its status mapping.
//!
//! These need no Docker and no sequencer: they stop before the interpreter runs.
//! The paths that do reach Neo4j are covered by the integration tests this file's
//! sibling module drives; see the plan's Task 6 integration step.

use altcanton_participant::submission::{status_of, validate_request};
use altcanton_proto::participant::{
    command::Kind, Arguments, Command, CreateCommand, SubmitCommandsRequest,
};
use altcanton_proto::transaction as tx;

fn a_create() -> Command {
    Command {
        kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
            arguments: Some(Arguments {
                fields: vec![tx::FieldEntry {
                    key: "count".into(),
                    value: Some(tx::Value { v: Some(tx::value::V::Int(1)) }),
                }],
            }),
        })),
    }
}

fn req(act_as: &[&str], seed_len: usize, commands: Vec<Command>) -> SubmitCommandsRequest {
    SubmitCommandsRequest {
        act_as: act_as.iter().map(|s| s.to_string()).collect(),
        seed: vec![0u8; seed_len],
        commands,
    }
}

const HOSTED: &[&str] = &["alice", "bob"];

#[test]
fn a_well_formed_request_validates() {
    let (submitters, _seed, commands) =
        validate_request(req(&["alice"], 32, vec![a_create()]), HOSTED).unwrap();
    assert_eq!(submitters.len(), 1);
    assert_eq!(commands.len(), 1);
}

/// A participant that acted for a party it does not host would build a transaction
/// it cannot then witness.
#[test]
fn a_party_this_participant_does_not_host_is_refused() {
    let err = validate_request(req(&["carol"], 32, vec![a_create()]), HOSTED).unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    assert!(err.message().contains("carol"), "{}", err.message());
}

#[test]
fn an_empty_act_as_is_refused() {
    let err = validate_request(req(&[], 32, vec![a_create()]), HOSTED).unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    assert!(err.message().contains("act_as"), "{}", err.message());
}

#[test]
fn a_seed_of_the_wrong_length_is_refused() {
    let err = validate_request(req(&["alice"], 31, vec![a_create()]), HOSTED).unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    assert!(err.message().contains("32"), "{}", err.message());
}

#[test]
fn no_commands_is_refused() {
    let err = validate_request(req(&["alice"], 32, vec![]), HOSTED).unwrap_err();
    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    assert!(err.message().contains("commands"), "{}", err.message());
}

/// A client sending a field named `_lock` builds a transaction that only fails at
/// commit, and a store error stops the participant. `check_field_map` rejects it
/// first, and this asserts the status that rejection becomes.
#[test]
fn a_reserved_field_name_becomes_invalid_argument() {
    use altcanton_execution::interp::ExErr;
    let s = status_of(ExErr::Reject("payload leaf name `_lock` is reserved".into()));
    assert_eq!(s.code(), tonic::Code::InvalidArgument);
    assert!(s.message().contains("_lock"), "{}", s.message());
}

/// Four ExErr variants, four different faults. Collapsing them into one status
/// tells a client "your request was wrong" when the participant is misconfigured
/// or a contract trapped.
#[test]
fn each_interpreter_failure_gets_its_own_status() {
    use altcanton_execution::interp::ExErr;
    assert_eq!(status_of(ExErr::Reject("x".into())).code(), tonic::Code::InvalidArgument);
    assert_eq!(status_of(ExErr::NotFound("x".into())).code(), tonic::Code::NotFound);
    assert_eq!(
        status_of(ExErr::MissingModule("counter".into())).code(),
        tonic::Code::FailedPrecondition
    );
    assert_eq!(
        status_of(ExErr::Trap(anyhow::anyhow!("fuel exhausted"))).code(),
        tonic::Code::Internal
    );
}

/// Section 4's rule 3. Once the demo drives everything through `exercise_args`,
/// this is the only thing exercising the path a client in another language takes,
/// so it imports no contract crate and writes the field names by hand.
#[test]
fn a_request_built_without_the_contract_crate_validates() {
    let hand_built = SubmitCommandsRequest {
        act_as: vec!["alice".to_string()],
        seed: vec![9u8; 32],
        commands: vec![Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef {
                    module: "counter".to_string(),
                    name: "Counter".to_string(),
                }),
                arguments: Some(Arguments {
                    fields: vec![
                        tx::FieldEntry {
                            key: "owner".to_string(),
                            value: Some(tx::Value {
                                v: Some(tx::value::V::Str("alice".to_string())),
                            }),
                        },
                        tx::FieldEntry {
                            key: "count".to_string(),
                            value: Some(tx::Value { v: Some(tx::value::V::Int(0)) }),
                        },
                    ],
                }),
            })),
        }],
    };
    let (_, _, commands) = validate_request(hand_built, HOSTED).unwrap();
    assert_eq!(commands.len(), 1);
}
```

Add `anyhow = { workspace = true }` to `altcanton-participant`'s `[dev-dependencies]` for the
`ExErr::Trap` case.

- [ ] **Step 2: Write the two integration tests**

Append to `crates/altcanton-participant/tests/apply_loop.rs`, reusing `start_sequencer()` and
`start_store()`. **Both need `flavor = "multi_thread"`**: the service calls `block_in_place`,
which panics on a current-thread runtime.

Each test starts a participant's apply loop, binds a `SubmissionService` on an ephemeral port
the way `start_sequencer` binds one, and drives it with a `SubmissionClient`. Write one helper
for that setup and use it in both:

```rust
/// A participant with both halves running: the apply loop, and the submission
/// service in front of it. Mirrors what `main.rs` wires together.
async fn start_participant(
    seq_addr: &str,
    store: ParticipantStore,
    components: Vec<(String, std::path::PathBuf)>,
) -> altcanton_proto::participant::submission_client::SubmissionClient<tonic::transport::Channel> {
    use altcanton_proto::participant::submission_server::SubmissionServer;
    // Task 3's `Clone` is what makes this possible: one pool, two handles.
    let inner = store.inner.clone();
    let (outcomes, _) = tokio::sync::broadcast::channel(altcanton_participant::run::QUEUE);
    let mut c = client::connect(seq_addr.to_string()).await.unwrap();
    let stream = run::subscribe(&mut c, "p1").await.unwrap();
    tokio::spawn(run::apply_stream(
        stream, store, "p1".to_string(), vec![PartyId("alice".into())], outcomes.clone(),
    ));
    let svc = altcanton_participant::submission::SubmissionService::new(
        "p1".to_string(), vec!["alice".to_string()], inner, components, c, outcomes,
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        Server::builder()
            .add_service(SubmissionServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    altcanton_proto::participant::submission_client::SubmissionClient::connect(format!("http://{addr}"))
        .await
        .unwrap()
}
```

A response carries no contract ids, so read the created one out of the participant's own graph.
The schema is `(:Created {contract_id, template_module, template_name})`, and a contract is
active when nothing `CONSUMES` it — `docs/demo-cypher.md` documents both:

```rust
/// The one active contract of a template, read from the participant's own graph.
async fn active_contract_id(store: &ParticipantStore, module: &str, name: &str) -> String {
    let mut rows = store
        .inner
        .graph
        .execute(
            neo4rs::query(
                "MATCH (c:Created {template_module:$m, template_name:$n}) \
                 WHERE NOT (c)<-[:CONSUMES]-() RETURN c.contract_id AS id",
            )
            .param("m", module)
            .param("n", name),
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().expect("exactly one active contract");
    row.get::<String>("id").unwrap()
}
```

Both tests use the `counter` fixture at `../altcanton-execution/tests/fixtures/counter.wasm`,
whose `Counter` template takes `owner: Party` and `count: i64`, and whose `Increment` choice is
consuming.

1. **`a_second_command_targets_what_the_first_created`** — submit a `CreateCommand` for
   `counter#Counter` with `owner: "alice"` and `count: 0`, and assert `APPLIED`. Read the id
   with `active_contract_id(&store, "counter", "Counter")`. Submit an `ExerciseCommand` naming
   `Increment` on it, and assert `APPLIED` again. This is success criterion 2: it passes only if
   the service read the participant's own store, because nothing else knows that contract exists.
2. **`archiving_twice_is_rejected_with_layer_ones_reason`** — create a `Counter`, exercise
   `Increment` on it and assert `APPLIED`, then exercise `Increment` on **the same id** and
   assert `REJECTED` with a non-empty `reason`. `Increment` is consuming, so the second command
   targets an archived contract. The interpreter does not check activeness, so it interprets
   cleanly and Layer 1 rejects it at apply time — which is the behaviour §7's last paragraph
   describes and the demo depends on.

- [ ] **Step 3: Run every new test and watch it fail**

```sh
cargo test -p altcanton-participant --test submission 2>&1 | tail -20
cargo test -p altcanton-participant --test apply_loop 2>&1 | tail -20
```

Expected: both FAIL to compile — `cannot find function 'validate_request'`, and
`SubmissionService` does not exist. Both test sets are written before the implementation, so
neither can pass by accident.

- [ ] **Step 4: Write the decoding, the validation and the status mapping**

The code block below still gives `outcomes` as a `Sender`, in the import, the struct field and
`new`'s parameter. That shape is superseded. See "Corrections after execution" below.

Append to `crates/altcanton-participant/src/submission.rs`, above `mod tests`:

```rust
use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::neo4j::Neo4jReader;
use altcanton_model::{CodeRef, PartyId, Seed};
use altcanton_proto::participant::{
    submission_server::Submission, Arguments, Command as ProtoCommand, Outcome,
    SubmitCommandsRequest, SubmitCommandsResponse,
};
use altcanton_proto::{codec, transaction as tx, SequencerClient};
use altcanton_store::Neo4jStore;
use std::path::PathBuf;
use std::rc::Rc;
use tokio::sync::broadcast::Sender;
use tonic::transport::Channel;
use tonic::{Request, Response};

/// Four faults, four statuses. Collapsing them tells a client its request was wrong
/// when the participant is misconfigured, or when a contract trapped.
pub fn status_of(e: ExErr) -> Status {
    match e {
        ExErr::Reject(m) => Status::invalid_argument(m),
        ExErr::NotFound(m) => Status::not_found(m),
        ExErr::MissingModule(m) => {
            Status::failed_precondition(format!("this participant has no component for package {m}"))
        }
        ExErr::Trap(e) => Status::internal(format!("{e:#}")),
    }
}

fn code_ref_of(c: Option<tx::CodeRef>, field: &str) -> Result<CodeRef, Status> {
    let c = c.ok_or_else(|| Status::invalid_argument(format!("{field} is not set")))?;
    Ok(CodeRef::new(&c.module, &c.name))
}

fn args_of(a: Option<Arguments>) -> Result<altcanton_model::fieldmap::FieldMap, Status> {
    // An absent `Arguments` is a payload with no fields, which is what a fieldless
    // choice sends. `proto_to_args` rejects an empty or repeated field name here,
    // before `check_field_map` applies the remaining rules inside `run_commands`.
    let entries = a.map(|a| a.fields).unwrap_or_default();
    codec::proto_to_args(&entries)
        .map_err(|e| Status::invalid_argument(format!("bad arguments: {e:?}")))
}

fn command_of(c: ProtoCommand) -> Result<Command, Status> {
    use altcanton_proto::participant::command::Kind;
    match c.kind.ok_or_else(|| Status::invalid_argument("a command has no kind set"))? {
        Kind::Create(x) => Ok(Command::Create {
            code_ref: code_ref_of(x.code_ref, "CreateCommand.code_ref")?,
            args: args_of(x.arguments)?,
        }),
        Kind::Exercise(x) => Ok(Command::Exercise {
            target: x.target,
            // A claim of `None` asserts nothing, and the target's own code ref
            // stands. A claim that is set gets compared against it.
            code_ref: x.code_ref.map(|c| CodeRef::new(&c.module, &c.name)),
            choice: x.choice,
            arg: args_of(x.argument)?,
        }),
        Kind::Fetch(x) => Ok(Command::Fetch {
            target: x.target,
            actors: x.actors.into_iter().map(PartyId).collect(),
        }),
    }
}

/// Everything checkable before the interpreter runs. `hosted` is `--parties`.
pub fn validate_request(
    req: SubmitCommandsRequest,
    hosted: &[&str],
) -> Result<(Vec<PartyId>, Seed, Vec<Command>), Status> {
    if req.act_as.is_empty() {
        return Err(Status::invalid_argument("act_as is empty: name at least one party"));
    }
    for p in &req.act_as {
        // A participant that acted for a party it does not host would build a
        // transaction it cannot then witness.
        if !hosted.iter().any(|h| h == p) {
            return Err(Status::invalid_argument(format!(
                "this participant does not host party {p}"
            )));
        }
    }
    let seed: [u8; 32] = req.seed.as_slice().try_into().map_err(|_| {
        Status::invalid_argument(format!("seed must be 32 bytes, got {}", req.seed.len()))
    })?;
    if req.commands.is_empty() {
        return Err(Status::invalid_argument("commands is empty: send at least one"));
    }
    let commands =
        req.commands.into_iter().map(command_of).collect::<Result<Vec<_>, Status>>()?;
    Ok((req.act_as.into_iter().map(PartyId).collect(), Seed(seed), commands))
}

fn response_of(sequence: u64, outcome: ApplyOutcome) -> SubmitCommandsResponse {
    let (o, reason) = match outcome {
        ApplyOutcome::Applied => (Outcome::Applied, String::new()),
        ApplyOutcome::Skipped => (Outcome::Skipped, String::new()),
        ApplyOutcome::Rejected(r) => (Outcome::Rejected, r),
    };
    SubmitCommandsResponse { sequence, outcome: o as i32, reason }
}

pub struct SubmissionService {
    id: String,
    parties: Vec<String>,
    store: Neo4jStore,
    components: Vec<(String, PathBuf)>,
    sequencer: SequencerClient<Channel>,
    outcomes: Sender<(u64, ApplyOutcome)>,
}

impl SubmissionService {
    pub fn new(
        id: String,
        parties: Vec<String>,
        store: Neo4jStore,
        components: Vec<(String, PathBuf)>,
        sequencer: SequencerClient<Channel>,
        outcomes: Sender<(u64, ApplyOutcome)>,
    ) -> Self {
        Self { id, parties, store, components, sequencer, outcomes }
    }
}

#[tonic::async_trait]
impl Submission for SubmissionService {
    async fn submit_commands(
        &self,
        request: Request<SubmitCommandsRequest>,
    ) -> Result<Response<SubmitCommandsResponse>, Status> {
        let hosted: Vec<&str> = self.parties.iter().map(String::as_str).collect();
        let (submitters, seed, commands) = validate_request(request.into_inner(), &hosted)?;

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
        })?;

        // Subscribe before submitting, and only after interpreting. The race cannot
        // begin until the sequencer holds the transaction, and holding the receiver
        // open across the wasm compile would widen the window in which it can lag.
        let mut rx = self.outcomes.subscribe();
        let mut client = self.sequencer.clone();
        let sequence =
            crate::client::submit(&mut client, self.id.clone(), codec::encode_bytes(&txn))
                .await
                .map_err(|e| Status::unavailable(format!("the sequencer refused it: {e}")))?;

        let outcome = wait_for_outcome(&mut rx, sequence).await?;
        Ok(Response::new(response_of(sequence, outcome)))
    }
}
```

- [ ] **Step 5: Run them and watch them pass**

```sh
cargo test -p altcanton-participant --test submission 2>&1 | tail -12
cargo test -p altcanton-participant --test apply_loop 2>&1 | tail -12
cargo build --workspace --examples 2>&1 | tail -3
```

Expected: `test result: ok. 8 passed` for the unit tests, the apply_loop tests green including
the two new ones, and the workspace builds.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-participant/src/submission.rs \
        crates/altcanton-participant/tests/submission.rs \
        crates/altcanton-participant/tests/apply_loop.rs \
        crates/altcanton-participant/Cargo.toml
git commit -m "feat: add the submission service

The interpreter is built per request inside one block_in_place region.
It is not Send, so it must not be held across an await, and a tonic
request already runs on the multi-thread worker thread Neo4jReader
needs.

The subscription opens after interpretation and before submitting.
The race cannot begin until the sequencer holds the transaction, and
subscribing earlier would hold a receiver open across the wasm compile.

Four ExErr variants get four statuses. A missing contract is NotFound,
an unregistered package is a precondition the operator fixes, and a
trap is Internal rather than the client's fault."
```

---

### Task 7: Start it in the binary, and stop it with the apply loop

**Files:**
- Modify: `crates/altcanton-participant/src/main.rs`

**Interfaces:**
- Consumes: everything from Tasks 2 through 6.
- Produces: a binary that serves `Submission` when `--listen` is given.

- [ ] **Step 1: Rewrite the store branch of `main`**

In `crates/altcanton-participant/src/main.rs`, replace the whole `if let Some(uri) =
cfg.store_uri.clone() { ... }` block with this. Delete the `--parties` check, which Task 2
moved into `ParticipantConfig::parse`; keep the `--submit` check exactly as it is.

```rust
    if let Some(uri) = cfg.store_uri.clone() {
        // The view path owns the subscription and never returns, so it cannot
        // also submit. Say so rather than accepting the flag and ignoring it.
        if cfg.submit.is_some() {
            return Err("--submit is not supported with --store-uri: a node applying the stream cannot also submit".into());
        }
        let parties: Vec<altcanton_model::PartyId> =
            cfg.parties.iter().cloned().map(altcanton_model::PartyId).collect();
        let store = altcanton_view::ParticipantStore::connect(
            &uri,
            cfg.store_user.as_deref().unwrap_or("neo4j"),
            cfg.store_pass.as_deref().unwrap_or("neo4j"),
        )
        .await?;
        store.bootstrap().await?;

        let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
        // Taken before `store` moves into the apply loop. `Neo4jStore` clones as a
        // handle onto one pool, so the service opens no second connection.
        let submission_store = store.inner.clone();

        // Delivery is live-only. A submission sequenced before this participant
        // subscribes never reaches it, and the request then waits for an outcome
        // that cannot arrive. So register first, and bind the listener only after.
        let stream = run::subscribe(&mut c, &cfg.id).await?;
        let mut apply = tokio::spawn(run::apply_stream(
            stream,
            store,
            cfg.id.clone(),
            parties,
            outcomes.clone(),
        ));

        let Some(listen) = cfg.listen.clone() else {
            return apply.await?.map_err(|e| -> Box<dyn std::error::Error> { e });
        };

        let svc = SubmissionService::new(
            cfg.id.clone(),
            cfg.parties.clone(),
            submission_store,
            cfg.components.clone(),
            c.clone(),
            outcomes,
        );
        println!("participant {}: submission service listening on {}", cfg.id, listen);
        let addr = listen.parse()?;
        let mut serving = tokio::spawn(
            Server::builder().add_service(SubmissionServer::new(svc)).serve(addr),
        );

        // A participant whose apply loop stopped would accept submissions whose
        // outcome it can never report, answering every one with Aborted. Stop
        // instead, with the apply loop's own error.
        tokio::select! {
            applied = &mut apply => {
                applied?.map_err(|e| -> Box<dyn std::error::Error> { e })?;
                return Ok(());
            }
            served = &mut serving => {
                served??;
                return Ok(());
            }
        }
    }
```

Add the imports at the top of the file:

```rust
use altcanton_participant::submission::SubmissionService;
use altcanton_proto::participant::submission_server::SubmissionServer;
use tonic::transport::Server;
```

- [ ] **Step 2: Prove it builds and the flag rules hold**

```sh
cargo build --workspace --examples 2>&1 | tail -3
cargo run -p altcanton-participant -- --id p1 --synchronizer http://127.0.0.1:1 \
  --store-uri bolt://127.0.0.1:7687 --listen 127.0.0.1:50061 2>&1 | tail -3
```

Expected: the build succeeds, and the run fails with an error naming `--parties` — because
`--store-uri` requires it and `--listen` inherits that.

- [ ] **Step 3: Run the whole non-Docker group**

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger 2>&1 \
  | grep -oE '^test result: ok\. [0-9]+ passed'
```

Expected: every line says `ok`, and the total exceeds the 248 baseline.

- [ ] **Step 4: Commit**

```bash
git add crates/altcanton-participant/src/main.rs
git commit -m "feat: serve the submission service from the participant

Registration comes before the listener binds. Delivery is live-only,
so a submission sequenced before this participant subscribes never
reaches it, and the request would then wait for an outcome that cannot
arrive.

The binary selects over both tasks. A participant whose apply loop
stopped would keep accepting submissions whose outcome it can never
report, answering every one with Aborted."
```

---

### Task 8: The demo drives the service

**Files:**
- Modify: `crates/altcanton-participant/examples/demo_layer3.rs`

**Interfaces:**
- Consumes: everything above.
- Produces: a demo whose five transactions travel over real gRPC on both hops.

- [ ] **Step 1: Bind a submission service per participant**

In `main`, after each `apply_stream` spawn, build and serve a `SubmissionService` for that
participant on an ephemeral port, following `start_sequencer`'s existing `TcpListener::bind
("127.0.0.1:0")` plus `TcpListenerStream` pattern in the same file. Give each participant its
own store, taken as `store.inner.clone()` **before** that `ParticipantStore` moves into its apply
loop, and give both the same one-entry component list the old `author` helper used:

```rust
    let components = vec![(Shared::MODULE.to_string(), std::path::PathBuf::from(wasm_path()))];
```

Add the client and server imports at the top of the file:

```rust
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{
    command::Kind, Arguments, Command, CreateCommand, ExerciseCommand, SubmitCommandsRequest,
    SubmitCommandsResponse,
};
use altcanton_participant::submission::SubmissionService;
```

`start_sequencer` binds its `TcpListener` before it serves, so the port is already listening when
it returns. Follow that exactly, and the demo needs no sleep before its first submission.

- [ ] **Step 2: Replace `author` with a call to the service**

Delete `fn author`, `struct Authored`, `fn record`, the `known` vector, and the
`InMemoryContracts` import. Replace them with one helper that sends a request and asserts the
outcome:

```rust
/// The demo drives the same commands the interpreter used to run in-process. It
/// keeps building them from the contract types, so no package, template or choice
/// appears as a string; `docs/contract-language.md` asserts that.
async fn submit(
    client: &mut SubmissionClient<Channel>,
    act_as: &str,
    seed: u8,
    commands: Vec<Command>,
) -> Result<SubmitCommandsResponse, BoxError> {
    let resp = client
        .submit_commands(SubmitCommandsRequest {
            act_as: vec![act_as.to_string()],
            seed: vec![seed; 32],
            commands,
        })
        .await?
        .into_inner();
    Ok(resp)
}
```

Each of the five transactions becomes one `submit(...).await?`. The commands themselves keep
using `create_args` and `exercise_args` exactly as they do today; only their destination changes.
The proto `Command` is built from what those helpers return, with each `Leaf` becoming a
`FieldEntry`.

- [ ] **Step 3: Fix the two captions**

Find the caption that says the submitter holds a stale view. Replace it with the real reason a
double spend reaches the sequencer: the interpreter reads only a contract's code ref and
arguments, so an exercise on an archived contract interprets cleanly, and Layer 1 rejects it at
every participant that holds the contract. Also drop any caption text describing the submitter's
private contract list, which no longer exists.

- [ ] **Step 4: Run the demo**

```sh
just demo-layer3-up 2>&1 | tail -40
```

Expected: five transactions, the same two graphs, and the same rejection at `seq=4`. Stop it
with `pkill -f demo_layer3 && just neo4j-layer3-stop`.

- [ ] **Step 5: Check the doc's claim still holds**

```sh
rg -n '"counter"|"Counter"|"Shared"|"Archive"|"Reveal"' crates/altcanton-participant/examples/demo_layer3.rs \
  || echo "no package, template or choice appears as a string"
```

Expected: the fallback message. `docs/contract-language.md` asserts this, and moving the demo
onto the service must not break it.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-participant/examples/demo_layer3.rs
git commit -m "feat: drive the Layer 3 demo through the submission service

The author helper and the Authored list go away. The participant reads
its own store, so the submitter no longer keeps a private contract
list, and the demo stops teaching a state model the code does not have.

The fifth transaction's caption changes with it. The submitter does not
hold a stale view any more: it reads a store that shows the contract
archived. A double spend still reaches the sequencer because the
interpreter does not check activeness."
```

---

### Task 9: Documentation, and close #15

**Files:**
- Modify: `CHANGELOG.md`
- Modify: `HANDOVER.md`
- Modify: `docs/contract-language.md`

- [ ] **Step 1: Update the changelog**

Add an entry under the unreleased heading covering: the `Submission` service and its wire, the
two new flags, `Neo4jStore: Clone`, `apply_stream`'s new parameter, `proto_to_args` becoming
public, and the demo now driving through the service.

- [ ] **Step 2: Update `docs/contract-language.md`**

Its "Keeping this current" section names `interp.rs`'s `Command` variants as something a client
assembles from `create_args` and `exercise_args`. A client now assembles them over gRPC too, so
add `crates/altcanton-proto/proto/participant.proto` to that list.

Do **not** fix the stale JSON limitation in the same commit. Issue #55 covers it, and it is a
defect in `main` unrelated to 3c.

- [ ] **Step 3: Rewrite `HANDOVER.md`**

Replace "Where things stand" with 3c's state. Include the measured test counts from Step 4 below,
each with the commit it was measured at. Regenerate the sabotage table with `just sabotage`;
never edit a cell.

- [ ] **Step 4: Run all five groups and paste the output**

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger 2>&1 | grep -oE '^test result: ok\. [0-9]+ passed'
cargo test -p altcanton-store -- --test-threads=3 2>&1 | grep -oE '^test result: ok\. [0-9]+ passed'
cargo test -p altcanton-view  -- --test-threads=3 2>&1 | grep -oE '^test result: ok\. [0-9]+ passed'
cargo test -p altcanton-ledger 2>&1 | grep -oE '^test result: ok\. [0-9]+ passed'
just test-contracts 2>&1 | grep -oE '^test result: ok\. [0-9]+ passed'
just lint 2>&1 | tail -5
```

Run them one at a time. Two Docker groups at once produce `WaitContainer(StartupTimeout)`
failures that read like code faults. Expected: every group green, and `just lint` at exit 0 with
the same 7 warnings as the baseline.

- [ ] **Step 5: Commit and open the pull request**

```bash
git add CHANGELOG.md HANDOVER.md docs/contract-language.md
git commit -m "docs: record 3c's state and its measured runs"
```

Open the pull request with a body that follows the repo's writing rules: what changed, why, how
it was tested with the pasted counts, and the key decisions. State that it closes #15, and that
issue #54 records the accepted seed collision.

---

## Self-Review

**Spec coverage.** Every section maps to a task. §5 → Task 1. §5.1 and §7 step 1 → Task 6's
`validate_request`. §6 and §6.1 → Task 6. §6.2 → Task 7. §6.3 → Tasks 4 and 5. §6.4 → Task 3.
§7 → Task 6. §8 → Task 2. §9 → Task 8. §10 criteria 1–3 and 6 → Task 8's demo run plus Task 9's
five groups; criterion 4 → Task 8; criterion 5 → Task 6's last test; criterion 7 → Task 9. §11 →
the test steps throughout. §4's three rules → Task 1 (rule 1, in the proto's comment), Task 1
(rule 2, the `code_ref` field), Task 6 (rule 3, the hand-built test).

**§11's two Docker integration tests are Task 6 step 5.** They live in `tests/apply_loop.rs`,
which already builds the container-plus-sequencer harness they need, rather than in a new file.
Both must declare `flavor = "multi_thread"`, because the service calls `block_in_place`.

**Type consistency.** `wait_for_outcome` takes `&mut Receiver<(u64, ApplyOutcome)>` in Task 5 and
is called that way in Task 6. `apply_stream`'s fifth parameter is
`Sender<(u64, ApplyOutcome)>` in Task 4 and is built with `broadcast::channel(run::QUEUE)` in
Tasks 7 and 8. `validate_request` returns `(Vec<PartyId>, Seed, Vec<Command>)` in Task 6's tests
and its implementation. `status_of` takes `ExErr` by value in both.

**No placeholders.** Every code step carries the code. Task 8's steps 1 to 3 describe edits to a
570-line example rather than quoting it whole; each names the exact items to delete, the helper to
add in full, and the file's own existing pattern to follow.

## Corrections after execution, 2026-08-23

Two things this plan prescribed turned out to be wrong. They are recorded here rather than edited
away, because the plan is what sub-project 3d reads next. Every wrong spot now carries a pointer
back to this section.

1. **`SubmissionService::new` does not take a `Sender`.** Task 6's interface (the signature near
   line 1048, and the `use tokio::sync::broadcast::Sender;` near line 1320) has the service store
   `outcomes: tokio::sync::broadcast::Sender<(u64, ApplyOutcome)>`. A broadcast channel closes only
   when every sender drops, so a sender held by the service for its whole life kept the channel
   open regardless of the apply loop, and `wait_for_outcome`'s `Aborted` branch could never fire in
   the assembled participant. Commit `4e786e1` changed the field to
   `outcomes: tokio::sync::broadcast::Receiver<(u64, ApplyOutcome)>`, resubscribed per request with
   `self.outcomes.resubscribe()`, and gave the apply loop the sender itself. `resubscribe` starts
   from the channel's current tail, exactly as `Sender::subscribe` does, so per-request behaviour
   is unchanged from what this plan intended.

2. **`subscribe_and_apply` was built and then never called.** Task 4's interface (near line 693)
   and its implementation step (near line 769) both add `run::subscribe_and_apply`, which
   subscribes and then calls `apply_stream`. Commit `da88f85` rewired `main.rs` to call
   `run::subscribe` and `run::apply_stream` directly instead, so it could bind the submission
   service's listener only after the subscription registered. That left `subscribe_and_apply`
   with no caller anywhere in the workspace. Commit `125620e` deleted it from `run.rs`, and
   corrected `main.rs`'s comment and the CHANGELOG and HANDOVER lines that still named it.
