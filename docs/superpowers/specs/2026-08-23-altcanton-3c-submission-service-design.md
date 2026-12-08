# Layer 3, sub-project 3c — the participant submission service

**Date:** 2026-08-23
**Branch:** `feature/layer3-3c-service`
**Baseline:** `main` at `023fb6c` (the merge of PR #53). Every code reference below was read
at that commit.
**Status:** ready. The payload encoding that gated the first draft landed in PRs #48, #49
and #53.

**This spec replaces the 2026-08-22 draft** on `feature/layer3-3c-submission-service`. That
draft was written at `69d132c`, before the encoding landed. Its §5 argued that a field map
cannot round-trip the JSON a guest deserializes, and the typed encoding deleted both the JSON
and the argument. §11 of this document records what else the re-derivation changed.

## 1. Purpose

**No client can ask a participant to submit a transaction today.** The participant binary has
no inbound service, so nothing outside the process can reach it.

The participant could not build a transaction if something did. `altcanton-execution` is a
**dev-dependency** of `altcanton-participant` (`Cargo.toml:20-21`), so the participant binary
never links the interpreter. That binary either applies the ordered stream or it sends opaque
bytes, and `crates/altcanton-participant/src/main.rs` refuses to do both.

**Submitting a transaction is not the missing capability.** `client::submit` takes a `Vec<u8>`
(`client.rs:14-17`), and the sequencer accepts any bytes. `examples/demo_layer3.rs:548` submits
a real encoded transaction today. It builds that transaction itself, in its own process,
against an in-memory contract list (`InMemoryContracts`, `demo_layer3.rs:97`) rather than a
participant's store.

3c gives the participant binary a gRPC service that accepts commands. The participant
interprets them against its own store and encodes the resulting transaction. It then submits
that transaction to the sequencer, and reports what its own view did with it.

Three things are absent, and 3c adds exactly those three:

1. The participant binary has no way to receive a command.
2. The participant binary cannot interpret one.
3. `main.rs` rejects a participant that both applies the stream and submits.

## 2. What 3c is, and what it is not

**3c is the re-tasked name, not the original one.** The Layer 3 decomposition assigned
sequenced commit ordering and conflict resolution to 3c. 3b absorbed that work. 3b validates
full Layer-1 consistency per projection and applies in sequence order, so first-sequenced-wins
already emerges per participant. The 3b spec §2 recorded the shift and offered two fates for
the name. This spec takes the second fate: 3c becomes the submission path.

**3c's wire message is temporary, and 3d replaces it.** In Canton a submitter sends a
confirmation request, and the mediator's verdict decides the outcome. 3d builds that. This
service therefore has a known successor, and its response reports a **local** outcome rather
than a global verdict. 3b already states that a participant's decision is local until 3d, and
this service inherits that limit.

**3c does not add the mediator, the confirmation protocol, or a global verdict.** Those stay
in 3d.

## 3. What already exists

Most of the machinery is in the tree. 3c is wiring plus two interface decisions.

| Piece | Where it lives |
|---|---|
| A contract reader over Neo4j | `altcanton-execution`, `src/neo4j.rs`, `Neo4jReader` |
| Contract resolution from the graph | `altcanton-store`, `Neo4jStore::resolve_contract` (`reads.rs:64`) |
| The interpreter | `altcanton-execution`, `Interpreter::run_commands` (`interp.rs:243`) |
| Argument validation | `altcanton-execution`, `wire::check_field_map` (`wire.rs:134`) |
| Transaction encoding for the wire | `altcanton-proto`, `codec` |
| Field-map codec both ways | `altcanton-proto`, `proto_to_args` (`codec.rs:108`), `args_to_proto` (`codec.rs:85`) |
| Submission to the sequencer | `altcanton-participant`, `client::submit` (`client.rs:14`) |
| Subscribe, decode, validate, apply | `altcanton-participant`, `run::subscribe` and `run::apply_stream` |
| The per-participant store | `altcanton-view`, `ParticipantStore` |

`ParticipantStore.inner` is a `Neo4jStore` (`store.rs:27`), so a participant can already build a
reader over its own view.

## 4. Keeping the door open for a non-Rust client

**3c does not build schema discovery, and it does not foreclose it.** The pilot chose this on
2026-08-23. A Rust client links the contract crate and calls `create_args` or `exercise_args`
(`crates/altcanton-contract/src/lib.rs:146,161`), which supply the field names from the
derive. A client in another language reads the contract source and writes the field names by
hand.

Nothing declares a template's payload schema. The WIT world declares `leaves: list<leaf>`, a
list of names and scalars.
*(Note, 2026-12-07: stale since the nested payload values work. A payload's `args` is now one
`value`, carried as an arena of nodes; see
[the nested payload values design](2026-12-01-altcanton-nested-payload-values-design.md).)*
`ComponentRegistry::new` takes package-name-to-path pairs and
cannot enumerate the templates inside a package. A describe RPC therefore needs a new WIT
export, which rebuilds all six committed fixtures. Issue #30 records why a fixture diff is not
a signal today, so 3c does not spend that cost.

Three rules keep the option open. Each costs nothing now.

**Rule 1 — no message field may need Rust code to construct.** `CodeRef` is two strings.
`Seed` is 32 bytes (`ids.rs:42`). `Value` is a typed oneof of `int`, `bool`, `str`, `list` and
`timestamp`. A future shortcut that put an encoded Rust type in `Arguments` would break this
rule, and the rule exists so that shortcut gets refused rather than discussed.

**Rule 2 — the wire must be able to say everything the internal command type says.**
`interp::Command::Exercise` carries `code_ref: Option<CodeRef>` (`interp.rs:218`), and the host
compares that claim against the code ref it resolves independently. §5 gives
`ExerciseCommand` the same field. Without it a hand-built client could never make the claim,
so it would get permanently weaker validation than a Rust client.

**Rule 3 — one test builds a request without the contract crate.** §10 carries it. Once the
demo drives everything through `exercise_args`, that test is the only thing exercising the
path a client in another language takes.

## 5. The wire interface

A new file, `crates/altcanton-proto/proto/participant.proto`, declares package
`altcanton.participant`. `build.rs` gains it in the existing `compile_protos` list, and
`src/lib.rs` gains a `participant` module beside `sequencer` and `transaction`.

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

message Arguments {
  repeated altcanton.transaction.FieldEntry fields = 1;
}

message SubmitCommandsResponse {
  uint64 sequence = 1;   // the sequence the sequencer assigned, set for every outcome
  Outcome outcome = 2;
  string reason = 3;     // set only when outcome is REJECTED
}

enum Outcome {
  OUTCOME_UNSPECIFIED = 0;
  APPLIED = 1;
  REJECTED = 2;
  SKIPPED = 3;
}
```

`Outcome` mirrors `ApplyOutcome` (`crates/altcanton-view/src/pipeline.rs:30-34`).

`OUTCOME_UNSPECIFIED` holds tag 0 deliberately. proto3 reads an unset enum field as its zero
value, so a zero that meant `APPLIED` would report success for a message that set nothing.

`sequence` is set for every outcome, `REJECTED` included. The sequencer assigns it before any
participant validates, so a rejected submission still has one.

**A command that fails to interpret never reaches the sequencer, and it has no sequence.** The
service answers with a gRPC error status rather than an `Outcome`, because the failure is the
client's, not the ledger's. `ExErr` has four variants (`interp.rs:15`) and they do not collapse
into one status:

| `ExErr` | Status | Why |
|---|---|---|
| `Reject(String)` | `InvalidArgument` | A bad field name, a missing payload field, a code-ref disagreement. The client sent it. |
| `NotFound(String)` | `NotFound` | The target contract is not in this participant's view. |
| `MissingModule(String)` | `FailedPrecondition` | The participant has no `--component` for that package. Configuration, not the request. |
| `Trap(anyhow::Error)` | `Internal` | Fuel exhaustion, the depth limit, or a guest fault. Not the client's doing, and not a precondition it can fix. |

`SubmitCommandsResponse` therefore always describes a transaction the sequencer ordered.

The message names avoid `SubmitRequest` and `SubmitResponse`. Those names already belong to
`altcanton.sequencer`, and `altcanton_proto`'s `lib.rs` re-exports them unqualified
(`proto/src/lib.rs:16-19`).

### 5.1 What the client supplies, and what the participant supplies

The client supplies the commands, the parties it acts as, and the seed. The participant supplies
nothing else. It interprets against its own store and submits.

**The participant refuses to act as a party it does not host.** `--parties` names the parties
the participant hosts. A request naming any other party fails with `InvalidArgument`. A
participant that acted for a party it does not host would build a transaction it cannot then
witness.

**A client-supplied seed lets a client choose the contract ids its transaction produces.**
Issue #54 records this, the pilot's accept, and the alternatives. Layer 1 rejects a colliding
second create, so the failure is a rejection rather than corruption.

## 6. Process structure

The participant runs two parts.

1. **The apply loop.** `run::subscribe` registers, and `run::apply_stream` drains, decodes,
   projects, validates and applies.
2. **The submission service.** A tonic server on `--listen`, serving `Submission`.

**Two words, two things, used consistently below.** *The service* is the one tonic server bound
to `--listen`. *A request* is one in-flight `SubmitCommands` exchange inside it. That is tonic's
own noun: a `Request` carries the message, its metadata and its deadline. Several requests run
at once, and the service serves all of them.

**Where one sentence needs both**, the protobuf message is `SubmitCommandsRequest` by name and
the exchange is *the request*.

A request is not a process and not a thread. `tonic` serves it inside a tokio task, and the
runtime may move that task between worker threads at any await. §6.1 turns on exactly that.

**The service needs one new source file**, `crates/altcanton-participant/src/submission.rs`,
holding the `Submission` implementation and the outcome-wait helper. `client.rs`, `run.rs` and
`config.rs` each own one concern already, and this code fits none of them. The pilot approves
the new file before implementation starts.

**The outcome-wait helper is a free function, not inline code.** It takes a
broadcast receiver and a sequence, and it returns an outcome or a status. §11 tests its two
error paths directly, which inlined code would not allow.

### 6.1 The interpreter lives inside one request

**The service builds an `Interpreter` per request, runs the commands, and drops it.**
`Interpreter` is not `Send`: it holds `Rc<ComponentRegistry>` and `Rc<dyn ContractReader>`
(`interp.rs:222`). So the interpreter may not be held across an await. Building it and dropping
it with no await in between satisfies that, and one `block_in_place` region gives it that
shape.

`Neo4jReader` needs no change. Its `resolve` calls `block_in_place(|| handle.block_on(...))`
(`neo4j.rs:18`), which is legal on a multi-thread runtime worker thread, and `tonic` serves a
request on exactly that thread.

**Two things do change, and the store connection is not one of them.** `Neo4jReader::new` takes
`Rc<Neo4jStore>` (`neo4j.rs:12`), and an `Rc` cannot be built from `ParticipantStore.inner`,
which the service only borrows. Connecting to Neo4j per request would fix the types and add a
second per-request cost this spec has not priced, so it does not.

- **`Neo4jStore` derives `Clone`.** Its only field is a `neo4rs::Graph`
  (`store/src/lib.rs:11-13`), which neo4rs documents as cheaply cloneable and reference-counted
  across threads. The service
  connects once at startup, holds one `Neo4jStore`, and clones it into an `Rc` per request. One
  connection pool serves every request.
- **`altcanton-participant` gains `altcanton-store` as a dependency.** It has none today, and
  `altcanton-view` re-exports only `ParticipantStore`, `apply_sequenced` and `ApplyOutcome`
  (`view/src/lib.rs:8-9`), so `Neo4jStore` cannot be named without it.

**The cost is one wasm compile per submission.** `Interpreter::new` compiles every registered
component (`interp.rs:225`). The service drives tests and the demo, which submit a handful of
transactions, so the cost buys nothing back.

**The alternative is a dedicated interpreter thread**, which the 2026-08-22 draft chose. It
avoids the per-request compile and costs three new pieces: an OS thread, a work channel, and a
second reader path for bare `block_on`. The pilot chose the per-request interpreter on
2026-08-23. 3d puts re-interpretation on every participant's apply path for conformance, and
that is when a long-lived interpreter earns its complexity.

**3d should price a third option before it reaches for the thread.** Compilation is the
expensive half, and `Component::from_file` is what 3d would want to stop repeating. Caching the
compiled components across threads is therefore worth costing out.

It is not free, and this spec does not claim it is. Three things need settling first:

- `InterpCtx.registry` is `Rc<ComponentRegistry>` (`interp.rs:29`). Sharing across threads makes
  it an `Arc`, which is a change in `altcanton-execution`, not in the caller.
- `InterpCtx.reader` is `Rc<dyn ContractReader>`, and `Neo4jReader` holds `Rc<Neo4jStore>`
  (`neo4j.rs:6-9`). The reader is `Rc` all the way down.
- `ComponentRegistry` also holds `Linker<HostState>` (`host.rs:117`), and `HostState` is `Send`
  only through `unsafe impl Send for HostState` (`host.rs:37`). That impl's safety argument is
  that `HostState` "lives entirely on the thread that calls it". Sharing the registry means
  re-reading that argument, not assuming it still holds.

3c needs none of this, because 3c compiles a handful of times in a whole run. The note exists so
3d measures the compile cost first, and picks between caching and a thread with a number in
hand.

### 6.2 Ordering at startup

**The participant subscribes to the sequencer before it serves the submission service.**
Delivery is live-only. A submission sequenced before the participant subscribes never reaches
the participant. The participant then waits for an outcome that cannot arrive. `run::subscribe`
already separates registration from draining for this reason, and the doc comment on
`run::subscribe` states the rule (`run.rs:17-22`). The participant calls `subscribe`, spawns
`apply_stream`, and binds the listener only then.

### 6.3 Reporting the outcome to the waiting request

**`apply_stream` gains an outcome sender.** It prints each outcome today (`run.rs:59-63`). It
must also publish each `(sequence, outcome)` pair on a `tokio::sync::broadcast` channel, so a
waiting request can learn what its own submission did. This changes a public signature, and
nothing outside this repo consumes it.

**The service subscribes to that channel before it submits.** Subscribing afterwards is a race.
The apply worker can publish the outcome before the subscription exists, and the request then
waits for a message already gone.

The service filters the stream for the request's own sequence. Four things end the wait:

- The matching outcome arrives, and the service returns it. `SKIPPED` is an outcome the service
  reports rather than swallows. It means the participant witnessed nothing in its own
  transaction, which a client should see.
- The channel closes, which means the apply loop stopped. The request fails with `Aborted`.
- The subscription lags past the channel's capacity. The request fails with `Internal` rather
  than a wrong answer.
- The client's own deadline expires. 3c sets no server-side timeout and does not depend on
  `tonic` enforcing `grpc-timeout`, so this bound is the client's to set.

**The channel holds 1024 outcomes**, matching `QUEUE` in `run.rs:12`. The apply queue already
bounds in-flight work at 1024, so a smaller broadcast could lag while the apply loop is
healthy.

**A stopped apply loop stops the participant.** `apply_stream` returns an error when a store
write fails, and that already ends the process today. It must keep doing so once the service
exists. A participant that kept serving would accept submissions whose outcome it can never
report, answering every one with `Aborted`. So the binary selects over both tasks and exits
with the apply loop's error.

### 6.4 The crate gains a real dependency

**`altcanton-execution` moves from `[dev-dependencies]` to `[dependencies]`.** The participant
binary links the interpreter from 3c onward, and today only the example and the tests do
(`crates/altcanton-participant/Cargo.toml:20-21`). `altcanton-store` joins it, for the reason
§6.1 gives: the service must name `Neo4jStore` to build a reader.

`serde_json` is a dev-dependency that no file in the crate uses. It survived the encoding work.
Removing it is a one-line cleanup, and it belongs in the same commit that moves
`altcanton-execution`, because both edit the same file for the same reason.

## 7. The submission path, step by step

1. The service validates the request. `act_as` is non-empty and every party is hosted, the
   seed is 32 bytes, and `commands` is non-empty. `act_as` becomes `run_commands`' `submitters`,
   and the seed's 32 bytes become `altcanton_model::Seed`.
2. The service decodes each `Command` into `altcanton_execution::interp::Command`. Each
   `Arguments` becomes a `FieldMap` through the codec's `proto_to_args` (`codec.rs:108`).
   Both halves of that codec **become `pub`**, `args_to_proto` (`codec.rs:85`) included,
   because §9's demo encodes its own arguments with it. Both are private today, and they
   are the only interface change 3c makes to `altcanton-proto` beyond the new module.
3. Inside one `block_in_place` region, the service builds an `Interpreter` over a `Neo4jReader`
   on the participant's own store, and runs `run_commands`.
4. `run_commands` validates every argument with `check_field_map` before it interprets
   anything (`interp.rs:250-255`). A client sending a field named `_lock` or `offset` is
   rejected there, rather than at commit.
5. The service subscribes to the outcome channel.

6. The service encodes the transaction with `codec` and hands it to `client::submit`, which
   returns the assigned sequence.
7. The service waits on the outcome channel for that sequence and returns the response.

**A client's arguments are checked twice, by design.** `proto_to_args` already rejects an empty
field name and a repeated one, because a peer's transaction reaches it too. It deliberately
allows a dot, which Neo4j stores without complaint. `check_field_map` then applies all four name
rules and the timestamp rule. The decode check bounds what any peer may send. The interpret
check bounds what this participant will build.

**Step 5 sits after interpretation on purpose.** The race §6.3 describes cannot begin until the
sequencer has the transaction, so subscribing any time before step 6 is safe. Subscribing before
step 3 instead would hold the receiver open across the wasm compile, which widens the window in
which the subscription can lag for a request that is not yet in flight.

**The producer reads the participant's store while the apply loop writes it.** A submission
therefore always races the stream, and a command can interpret against a view that the next
applied message changes. 3b models exactly that situation on purpose, and 3c does not remove
it.

**The interpreter does not check whether a target contract is active.** `resolve` in
`interp.rs:121` reads only the code reference and the arguments, so an exercise on an archived
contract interprets cleanly and produces a transaction. Layer 1 validation rejects it at every
participant that holds the contract. A double spend is therefore submittable through this
service, which is what keeps the demo's story intact (§9).

## 8. Configuration

`ParticipantConfig` gains two flags.

- `--listen <host:port>` — the address the submission service binds. The synchronizer's
  `--listen` already uses a bare `host:port`, and this matches it. Note that `--synchronizer`
  is a URI instead, because it addresses a tonic client endpoint. Without `--listen` the
  participant does not serve the service, which preserves today's behaviour.
- `--component <package>=<path>` — repeatable. Each flag names one package and the wasm file
  that serves it, feeding `Interpreter::new`'s `Vec<(String, PathBuf)>` directly. A repeated
  package name is an error. `ComponentRegistry::new` already rejects one (`host.rs:141-143`);
  rejecting it at parse time names the flag rather than the module, and fails before the
  participant connects to anything.

**The flag requirements chain, and this spec states every link.** `--listen` requires
`--store-uri`, because the producer interprets against the participant's own store. `--listen`
requires at least one `--component`, because a participant with no component can interpret
nothing. `--store-uri` already requires `--parties` (`main.rs:21-23`), so `--listen` inherits
that too. Each of the three failures names the missing flag.

**The rule at `main.rs` that rejects `--store-uri` with `--submit` stays.** `--submit` carries
opaque bytes on the 3a transport path, and the apply path cannot decode them. Issue #15 asks
for a participant that applies and submits, and it names rejecting the combination as the
smaller alternative. The service is the real fix, so **3c closes #15**, and the `--submit`
restriction survives as the correct answer for opaque bytes.

## 9. The demo

`demo_layer3.rs` drives its five transactions through the service instead of calling the
interpreter itself. It keeps its scenario, its two stores and its guide.

The example runs the sequencer, both participants and the guide server as tasks in one process
(`demo_layer3.rs:496-536`). Each participant now also binds a submission service on its own
port, and each carries its own component registry.

Two captions change, because the mechanism behind them changes.

- The demo's `author` helper and its `Authored` list go away (`demo_layer3.rs:71,96`). The
  participant reads its own store, so the submitter no longer keeps a private contract list.
- The fifth transaction's caption today says the submitter holds a stale view. That stops being
  true, because the participant reads its own store, which shows the contract archived. The
  real reason a double spend reaches the sequencer is §7's last paragraph: the interpreter does
  not check activeness. The caption states that instead, and the lesson gets stronger rather
  than weaker.

The demo still names no package, template or choice as a string. `docs/contract-language.md`
asserts that, and moving the demo onto the service must not break it. The demo keeps building
its commands with `create_args` and `exercise_args`, and converts the result to `FieldEntry`s.

## 10. Success criteria

1. A binary started with `--store-uri`, `--parties`, `--listen` and `--component` accepts a
   command, submits it, and reports `APPLIED` with the assigned sequence.
2. A second command that targets a contract the first created succeeds, which proves the
   producer reads the participant's own store.
3. An exercise on an archived contract returns `REJECTED` with Layer 1's reason.
4. A fieldless choice reaches the guest as a payload with zero leaves.
5. A request assembled without the contract crate succeeds. This is §4's rule 3.
6. `demo_layer3` produces the same five transactions and the same two graphs as it does today,
   driven through the service.
7. Issue #15 closes.

## 11. Testing

Every assertion below must be shown to fail before it is trusted. The repo's discipline is
explicit: a test that cannot fail proves nothing.

**Unit, no Docker.**

- `ParticipantConfig` parses `--component pkg=path` repeatedly, and rejects a value with no
  `=`. It also rejects a repeated package name.
- `--listen` without `--store-uri` fails. `--listen` without `--component` fails. `--listen`
  without `--parties` fails. Each error names the missing flag.
- A request naming an unhosted party fails with `InvalidArgument`.
- A request with a seed of the wrong length fails with `InvalidArgument`.
- An `ExerciseCommand` whose `code_ref` disagrees with the target's template is rejected, and
  the message names both. This is the new field's only guard.

**Integration, Docker, one Neo4j container.**

- Create, then exercise the created contract in a second request. Assert `APPLIED` twice and
  assert the store holds both.
- Archive a contract, then archive it again. Assert `REJECTED` and assert the reason names the
  archived target.
- A create whose field is named `_lock` fails with `InvalidArgument`, and the message names
  the field. This path is new in 3c. PR #53 found this exact class of gap once already, when a
  client's field map missed the leaf path's rules entirely.
- Exercise a fieldless choice through the service. Assert the submitted transaction carries
  the choice with zero arguments.
- Submit a command naming a package with no `--component`. Assert an error status that names
  the missing package, rather than a trap.
- **A create assembled from hand-written `FieldEntry`s, with no contract crate imported,
  succeeds.** This is §4's rule 3, and it is the only test that keeps the non-Rust path alive.

**The two outcome-channel error paths.**

- A closed channel fails the request with `Aborted`. Drop the apply loop and assert the status.
- A lagged subscription fails the request with `Internal`. Publish past the capacity first.

Both paths appeared in the 2026-08-22 draft with no test behind them. A conceded gap needs a
disposition, and these two get tests rather than an accept.

**End to end.**

- `just demo-layer3-up` runs and passes, with the same five transactions, the same two graphs,
  and the same rejection at `seq=4`.

## 12. Non-goals

- The mediator, the confirmation protocol and a global commit verdict. Those are 3d.
- Layer 2 conformance on a received transaction. That is 3d.
- Schema discovery for a client in another language. §4 records the pilot's decision and the
  three rules that keep it addable.
- Authentication, TLS or authorization on the submission service. Layer 3's transport is
  deliberately plaintext and local.
- Durable catch-up. Delivery stays live-only.
- A command id, deduplication, or a retry story. Issue #54 records the seed collision that
  follows, and the pilot's accept.
- The `leaf` and `path` rename. Issue #50 covers it, and it waits on #30.

## 13. What the re-derivation changed

This section records what moved between the 2026-08-22 draft and this one, so a reader of both
can see why.

- **The payload-encoding gate is gone.** The draft's §5 argued that the field map lowers JSON
  lossily, and that a unit-struct choice cannot survive the round trip. PRs #48, #49 and #53
  made the payload typed end to end. `#[derive(Payload)] pub struct Increment;` emits zero
  leaves and rebuilds from zero, asserted by `a_unit_struct_emits_no_leaves_and_rebuilds`
  (`crates/altcanton-contract/tests/derive_roundtrip.rs:89`). No JSON remains on the payload
  path.
- **`Arguments` did not change.** The draft drew `repeated FieldEntry fields` and marked it
  unsettled. The encoding decision resolved in favour of that exact shape.
- **`ExerciseCommand` gained `code_ref`.** `interp::Command::Exercise` gained the field in the
  encoding work, and the wire had no way to express it.
- **The interpreter moved from a thread into the request path**, which removed the draft's open
  point 2, the second reader path.
- **The flag chain gained `--parties`.** The draft named two of the three links.
- **The seed collision became issue #54.** The draft accepted it with nobody named.
- **`SKIPPED` joined the list of things that end the outcome wait.** The draft declared the
  enum value and listed three terminating conditions.
- **Issue #36 closed**, and the draft cited it as an open symptom.

## 14. Open points

1. **The demo binds two submission services in one process.** Each participant needs its own
   port and its own component registry. The example is 570 lines already, and this spec does
   not say whether the demo grows or splits into a helper.
2. **`docs/contract-language.md` carries a stale limitation.** Its "Current limitations"
   section still says payloads cross the WIT boundary as JSON bytes, and it still says
   `wire.rs` holds three leaf-name rules. There are four name rules and one value rule
   (`wire.rs:5-11`). The heading claim — the ABI does not declare the payload schema — stays
   true, and §4 depends on it. This is a defect in `main` and belongs in its own commit, not
   in 3c.
