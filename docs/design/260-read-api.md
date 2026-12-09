# #260 — Return typed results from a submission, and give the participant a read API

**Issue:** [#260](https://github.com/gyorgybalazsi/alt-canton/issues/260), a submission returns no
data and the participant has no read API. [#316](https://github.com/gyorgybalazsi/alt-canton/issues/316)
(explicit disclosure) is blocked by it.

**Status:** design. György decided all seven questions on 2026-12-07, each as recommended (§10):
Canton's default shape for `SubmitAndWaitForTransaction`, so a result comes back under
`LEDGER_EFFECTS` only. Nothing is built until he merges it.

**Sources.** The repository was read at `f82628e` (main). Canton was read on 2026-12-07 at
`digital-asset/canton` `3694e3f`: the Ledger API v2 protos under
`community/ledger-api-proto/src/main/protobuf/com/daml/ledger/api/v2/` (`command_service.proto`,
`state_service.proto`, `update_service.proto`, `transaction.proto`, `transaction_filter.proto`,
`event.proto`, `offset_checkpoint.proto`), and
`community/participant/.../protocol/validation/ModelConformanceChecker.scala` (`Result`) with
`community/base/.../data/ActionDescription.scala` (`ExerciseActionDescription`). The protos are
also rendered at https://docs.canton.network/reference/protobuf/packages/com-daml-ledger-api-v2.
Every Canton name below is from those files on that date. **The rule is reimplement, never port**:
the messages below are ours, shaped after Canton's, and every departure is named.

---

## 1. The problem, in one paragraph

**A client can write to the ledger but cannot read it back through the participant.**
`SubmitCommandsResponse` (`altcanton-proto/proto/participant.proto`) carries the sequence, the
outcome, a reason, the root hash, the verdict's sequence and the domain: no created contract id,
no exercise result. The `Submission` service has no read call at all. So the ticket demo finds the
contract ids it needs with a SurrealQL query against the participant's own database
(`examples/demo_tickets.rs`, `SELECT VALUE contract_id FROM created WHERE template_name = $t`), and
any real client would have to do the same. This is the first gap a Canton user hits: in Canton the
Ledger API is the only way in, and a client never sees the participant's database.

A second gap sits under the first: **an exercise's result is computed and then thrown away.**
`run_exercise` (`altcanton-execution/src/interp.rs`) returns the body's `Value` to its caller, but
`record_exercise` keeps no copy, `Action::Exercise` has no field for it, and `run_commands` drops
each root command's value. No store and no response can return what nothing kept.

## 2. What Canton does

**Three services matter here.** Field names are Canton's.

- **`CommandService.SubmitAndWaitForTransaction`** takes the `Commands` and an optional
  `TransactionFormat`, waits, and returns the `Transaction` as the participant indexed it. Without
  a format it defaults to the `TRANSACTION_SHAPE_ACS_DELTA` shape, filtered to wildcard for every
  `act_as` and `read_as` party, verbose. `SubmitAndWait` returns only `update_id` and
  `completion_offset`.
- **`StateService.GetActiveContracts(active_at_offset, event_format)`** streams the active contract
  set at an offset: one `ActiveContract { created_event, synchronizer_id, reassignment_counter }`
  per contract and per synchronizer it is active on, optionally with `IncompleteUnassigned` and
  `IncompleteAssigned` entries for contracts in transit. Its comment states the protocol a client
  follows: "Once the stream of GetActiveContractsResponses completes, the client SHOULD begin
  streaming updates from the update service, starting at the
  GetActiveContractsRequest.active_at_offset". `GetLedgerEnd` returns the offset to use.
- **`UpdateService.GetUpdates(begin_exclusive, end_inclusive?, update_format)`** streams
  `Transaction`, `Reassignment`, `OffsetCheckpoint` and `TopologyTransaction` updates after an
  offset, and keeps streaming when `end_inclusive` is unset. `GetUpdateByOffset` and
  `GetUpdateById` read one.

**An offset is the participant's, not the synchronizer's.** `Transaction.offset` is "the absolute
offset", one `int64` across every synchronizer the participant is connected to; `ExercisedEvent.offset`
says "Offsets are managed by the participant nodes. Transactions can thus NOT be assumed to have the
same offsets on different participant nodes". Each `Transaction` and `ActiveContract` names its
`synchronizer_id` beside the offset. `OffsetCheckpoint` carries a record time per synchronizer.

**Two shapes, two filters** (`TransactionShape`). `ACS_DELTA` returns `CreatedEvent` and
`ArchivedEvent`, and a party sees an event when it is a **stakeholder**. `LEDGER_EFFECTS` returns
`CreatedEvent` and `ExercisedEvent` (consuming and non-consuming), and a party sees an event when it
is a **witness**: "the union of the stakeholders [signatories if non-consuming], the actors and all
informees of all the ancestors of this event this participant knows about". `EventFormat` holds
`filters_by_party` (a map from party to `Filters`) and `filters_for_any_party`; a `Filters` is a list
of `CumulativeFilter`s, each a wildcard, a template or an interface. `witness_parties` on each event
is limited to the requested parties.

**An event's fields.** `CreatedEvent` has `offset`, `node_id`, `contract_id`, `template_id`,
`create_arguments`, `created_event_blob`, `witness_parties`, `signatories`, `observers`,
`created_at`. `ExercisedEvent` has `offset`, `node_id`, `contract_id`, `template_id`, `choice`,
`choice_argument`, `acting_parties`, `consuming`, `witness_parties`, `last_descendant_node_id` and
`exercise_result`. `node_id` is the event's position in the transaction, and "Node IDs are not
necessarily equal across participants, as these may see different projections". `Transaction` has
`update_id`, `command_id` ("Missing for everyone except the submitting party"), `effective_at`
(ledger time), `events`, `offset`, `synchronizer_id`, `record_time` and, for an externally signed
transaction, `transaction_hash`.

**Where an exercise result comes from at a recipient.** Canton's view does not carry it:
`ExerciseActionDescription` holds the contract, template, choice, chosen value, actors and seed,
and no result. A recipient re-interprets the view, and `ModelConformanceChecker.Result.suffixedTransaction`
is "the merged transaction with suffixed contract ids to use for indexing". So what a recipient
indexes, results included, is its own re-interpretation. This repository already re-interprets
every view it applies (`confirm.rs`, check 3), so the same source is available here.

## 3. What this repository has today

- **Each participant's store keys everything by `[domain, offset]`**, where the offset is the
  domain's sequence (`altcanton-view/src/pipeline.rs`, `write_projection`). Two domains both number
  from 0, so no order exists across domains.
- **The `transaction` record holds** the domain, the sequence, the root hash and the signatures.
  It does not hold the ledger time, the record time (only the watermark does), the command id or
  the submitters (a `requested` edge from each submitting party does).
- **An `exercised` record holds** the choice and its argument. Its target is a `target` edge, and
  that edge exists only if this store holds the contract, so an actor that is not a stakeholder
  stores an exercise with no target and no template.
- **A `created` record's `domain` and `reassigned_to` are rewritten by reassignment**
  (`altcanton-view/src/reassign.rs`), so the record says where a contract is now, not where it was
  at an earlier point.
- **No record says which of this participant's parties witnessed it.** The apply path receives only
  views this participant's parties are informees of and writes them whole.
- **The submitter already waits for its own apply** (`submission.rs`, the outcome channel from the
  apply loop), so after `APPLIED` it can read the transaction back from its own store.

## 4. Decisions

- **R1. Canton's three services, in our own `ledger.proto`.** A new proto file in
  `altcanton-proto` holds `StateService` (`GetActiveContracts`, `GetLedgerEnd`) and
  `UpdateService` (`GetUpdates`, `GetUpdateByOffset`, `GetUpdateById`), with messages named and
  numbered as §5 lists. The participant serves them on the same `--listen` address as `Submission`.
  The names are Canton's, so a Canton user finds what they expect; the messages carry our values
  and ids, so no field claims a meaning it does not have here.

- **R2. A participant offset, one counter across every domain** (Canton's). Each write that applies
  a transaction or a reassignment takes the next value of `counter:['ledger_offset']` and stamps it
  as `ledger_offset` on the `transaction` or `reassignment` record and on every event record it
  writes. A sequence that applies nothing (skipped, rejected, nothing witnessed) takes no offset, so
  the offsets have no holes. The first offset is 1, and 0 means "before the ledger", as in Canton.
  `[domain, offset]` stays the record id: the participant offset is an added field with an index,
  not a new key. **Q1** decides this against per-domain offsets.

  **The counter already has one writer.** Two scripts that both `UPSERT` one counter would conflict
  at commit, as `altcanton-store`'s Layer 1 `commit` notes, and a store error stops the node. But
  a participant merges every domain's stream into one channel and applies it in one serial worker
  (`run.rs`, `apply_stream_feeding`, "Serial worker: apply in arrival (sequence) order"), so every
  apply write already comes from one task, and offsets commit in order. The counter is incremented
  inside the same script as the write it numbers, so it commits or rolls back with it. No lock is
  added. Canton's indexer is likewise one writer of one offset sequence for every synchronizer.

  **Every `reassignment` record takes an offset**, including an unassignment of a contract this
  store does not hold (`reassign.rs` writes the record either way). Whether a party sees it is the
  update filter's decision (R7), by the contract's stakeholders.

- **R3. Exercise results are kept beside the action, not in it, and come from check 3.** `Action`,
  the view, its hash and the wire do not change: Canton's `ExerciseActionDescription` carries no
  result either, and a result is a function of what they already carry. Every participant writes
  exercises only through `apply_views`, and every top it writes passed check 3, which re-runs the
  top's whole subtree (`check_view_conformance` compares `run_core`'s output with
  `view.subtree()`), H9's overrulable tops included, since check 3 runs before checks 5 and 6. The
  submitting participant is no exception: it hosts an informee of every root, so it receives its own
  views and writes them through the same path. So check 3's results are the only source, on every
  node. The path:
  - The builder records each exercise's result as it finishes. `record_exercise` runs after the
    body, in post-order, so `finish` assigns the preorder indices in one pass over the result.
  - `run_core` returns `(Action, Vec<Option<Value>>)`, one slot per node of the subtree in local
    preorder, and `check_view_conformance` returns that vector instead of `()`.
  - `PassedTop` (`apply.rs`) gains `results`. `on_verdict` builds `subtrees` from passed and
    overrulable tops, minus tops holding an omitted view; it builds the result list in the same loop,
    so the two stay aligned.
  - `apply_views` takes the results beside `subtrees` and shifts each top's indices by the node
    counts of the tops before it, which is how it numbers `exercised:[domain, seq, i]` today.

  The result is stored as `exercise_result_canon`, its canonical bytes, with the projection
  `exercise_result` beside it, as `choice_argument` is today. A result is any `Value`, not a record,
  so the build adds a canonical encoding, a strict decoder and a projection for a single value;
  today's helpers (`fieldmap_canon`, `decode_fields`, `fieldmap_to_value`) take a record's fields.
  `apply_sequenced`, the test-only Layer 1 path, writes no results and no witnesses.

- **R4. An event record says what it is without its neighbours.** `exercised` gains `contract_id`,
  `package`, `template_module`, `template_name` and `consuming`; the template comes from the target's
  declared input, which checks L4 and #71 have already authenticated, or from the create in the same
  transaction. `apply_views` receives only the subtrees today, so `PassedTop` also carries each top's
  `inputs_deep`. The `target` and `consumes` edges stay for the graph and the explorer. A `created`
  record gains `first_domain`, the domain it was first activated on here, which nothing rewrites.
  The new top-level fields of `created` (`ledger_offset`, `first_domain`, `witnesses`) join
  `RESERVED_CREATED` (`altcanton-store/src/commit.rs`), like every other field of that record, so a
  template can no longer use those three names for a top-level field.

- **R5. Each event record names the hosted parties that witness it**, as `witnesses: [party id]`,
  computed at write time: an action's informees, with its ancestors' informees within the stored
  subtree, restricted to parties this participant hosts on that domain **at the request's
  sequence**, the set confirmation used. This is Canton's witness rule. An exercise's informees
  include its target's signatories (and observers when consuming); for a target this store does not
  hold, they come from the top's `inputs_deep` (R4), not the snapshot. `LEDGER_EFFECTS` filters on
  `witnesses`. `ACS_DELTA` filters on `witnesses ∩ stakeholders`, so it too sees only hosted parties,
  as Canton includes an ACS entry only for a stakeholder "hosted on the synchronizer at the time of
  the event" (`state_service.proto`, `GetActiveContractsResponse.contract_entry`).
  **Transients.** A contract created and archived in one transaction is left out of `ACS_DELTA`
  (both events), as Canton's `acs_delta` flag on an event marks; `LEDGER_EFFECTS` shows both.

- **R6. The ACS at an offset is a query over immutable facts.** A contract is active on domain D at
  offset X when its last activation on D at or before X (its create, or an assignment to D) has no
  later deactivation on D at or before X (an archive, or an unassignment from D). Every one of those
  facts is a record with a `ledger_offset` (§R2), so the answer for a given X never changes, and
  the reads never touch `created.domain` or `reassigned_to`. The server streams the set in pages
  ordered by `(contract_id, domain)`, since one contract can be active on two domains
  (`> $last LIMIT n`, as `reassign.rs` already pages by contract id), so a Canton-size ACS never sits
  in memory. An `ActiveContract`'s `CreatedEvent` reports the offset and node id of the contract's
  latest activation on that domain, its create or its last assignment, as Canton's
  `ActiveContract.created_event` comment says. `active_at_offset` above the ledger end is refused with
  `OUT_OF_RANGE`. `include_incomplete_reassignments` is **Q4**.
  *Amended in the build of #338 (PR 369):* the facts are kept as activation records, one per
  activation of a contract on a domain: open ones in `active`, moved to `deactivation` when they
  close, in the same write (`crates/altcanton-view/src/acs_facts.rs`), as Canton's Active Contracts
  Head Snapshot. The rule above is unchanged. The stream reads the records open at the ledger end
  when it began, in `(contract_id, domain, activation offset)` order, then those closed between
  `active_at_offset` and that end, in the order they closed, so it is no longer ordered by
  `(contract_id, domain)` overall, and its cost is the ACS at that end plus the updates after
  `active_at_offset`.

- **R7. The update stream reads by `ledger_offset`, then waits.** `GetUpdates` reads the records
  with `begin_exclusive < ledger_offset <= end` in pages, builds each update, applies the filter,
  and skips an update the filter leaves empty, as Canton does. With no `end_inclusive` it then
  waits on a `tokio::sync::watch` of the ledger end, which the apply path sends after its write
  commits, and continues. A client that falls behind is not buffered: the stream reads from the
  store, so a slow reader costs a cursor, not memory. **The race rule:** the stream takes its
  `watch` receiver before its first read; it reads while its cursor is below the end it last
  observed, bounding each read by that end; only then does it await `changed()`. The watch is seeded
  from the store at startup. Because one worker commits offsets in order (R2), a read bounded by an
  observed end never sees a hole.

  *Amended in the build (#260, PR 340):* the stream waits on the apply loop's existing outcome
  broadcast instead of a new `watch`. The loop already sends one outcome per applied sequence on
  every participant, after its write commits, so a second signal would say the same thing. The race
  rule holds unchanged: the stream takes its receiver (`resubscribe`) before its first read, and a
  lagged receiver only means several writes landed, which the next read covers. A test holds the
  stream right after its first read of the ledger end while an update applies, and fails if the
  receiver is taken anywhere after that point (a receiver taken in the instant between the read
  and the hook is beyond what a test can schedule).

- **R8. An update's id is where it was ordered: `<domain>:<sequence>`**, the sequence being the
  one that delivered the verdict, which the `transaction` and `reassignment` records are keyed by.
  It is the same on every participant of that domain and unique in every store by construction. The root hash would have been the
  natural choice, but **nothing makes a root hash unique in a store today**: the lock registry
  refuses a root only while it is in flight, and a replayed request holding only fetches and
  non-consuming exercises passes every gate within the ledger-time tolerance. The root hash is still
  returned, as `transaction_hash`, for every transaction. **Q6** decides between the two.

- **R9. The `transaction` record gains** `ledger_time` (from the envelope, which the root hash
  covers; `Pending` in `apply.rs` must carry it to the verdict), `record_time` (the sequence's,
  which the apply path already holds), `submitters`, and on the submitting participant only,
  `command_id` (the deduplication record holds it). A read returns `command_id` only when the
  requested parties include a submitter: Canton withholds it from "everyone except the submitting
  party", per party, not per node. Every transaction also returns its root hash as
  `transaction_hash` (R8); Canton fills that field for external submissions only, and the root
  hash is what an external party's wallet signed.

- **R10. Typed submission results are Canton's `SubmitAndWaitForTransaction`.** A new RPC on
  `Submission` takes a `SubmitCommandsRequest` and an optional `TransactionFormat`, and answers with
  today's `SubmitCommandsResponse` fields plus the `Transaction`, read back from this participant's
  store **by the `ledger_offset` the apply write took**, which the outcome channel carries back to
  the waiting submission beside the outcome. (The record id would be `[domain, verdict_sequence]`:
  `apply_views` keys the transaction on the sequence that delivered the verdict, not the request's.)
  So a submission and the update stream return one shape, built by one function.

  **What the transaction holds depends on its shape**, as in Canton, whose response "might contain
  no events". Under `LEDGER_EFFECTS` every create and exercise root appears, in preorder, each
  followed by its consequences: each root action has at least one submitter among its informees (a
  root create's signatories, a root exercise's actors, all drawn from the submitters by the root
  authorization check). A fetch never produces an event, in either shape. Under `ACS_DELTA` only
  creates and archives appear, so a non-consuming exercise leaves nothing and an exercise result is
  never returned. R11's helpers therefore match events by kind, never by position. A rejected
  request has no transaction; a partially applied one has what applied. `SubmitCommandsResponse`
  also gains `update_id` and `ledger_offset`, which is Canton's `SubmitAndWaitResponse`. The default
  format is **Q2**, and `ExecuteAndWaitForTransaction` for external parties is **Q3**.

- **R11. A Rust client decodes into the contract's own types.** A new module,
  `altcanton-participant::ledger_client` (`client` is the sequencer client), gains helpers over a
  `Transaction`: `created::<T: Template>(&tx) -> Vec<(ContractId<T>, T)>` and
  `exercise_results::<R: FromValue>(&tx, choice) -> Vec<R>`. They map the proto `Value` arena to
  `altcanton_contract::Value` and call the derived `FromValue` that #259 added, so contract and
  client share one type definition. The ticket demo then uses them instead of its SurrealQL query.

- **R12. Values on the read path are the client's `Value` arena, never SurrealDB's projection.**
  `create_arguments`, `choice_argument` and `exercise_result` are decoded strictly from their
  canonical bytes and sent as `altcanton.transaction.Value`, the same arena commands use. Every
  record value is labelled, so Canton's `verbose` flag has nothing to switch and is accepted and
  ignored.

- **R13. Templates are filtered by code ref, across packages.** A `TemplateFilter` names a module
  and a template name and matches every package that defines it, as Canton's package-name reference
  matches every version. An event still carries its exact package. Interface filters wait for #264.

- **R14. No authentication yet; every read names its parties.** The transport has none (#317 adds
  TLS and Canton's user rights). A filter must name at least one party or use
  `filters_for_any_party`; any client may read any party. A party this participant does not host
  is accepted and sees nothing, because `witnesses` holds only hosted parties (R5). Canton leaves
  that case undefined ("The behavior of reading create events visible to parties not hosted on the
  participant node serving the Ledger API is undefined", `event.proto`), so returning nothing is a
  consistent choice of ours, not a copy. #317
  will put Canton's `CanReadAs` check in front of exactly these calls.

## 5. The wire

Messages, abridged. Field numbers are fixed when the build writes the file; names are final.

```proto
service StateService {
  rpc GetActiveContracts(GetActiveContractsRequest) returns (stream GetActiveContractsResponse);
  rpc GetLedgerEnd(GetLedgerEndRequest) returns (GetLedgerEndResponse);
}
service UpdateService {
  rpc GetUpdates(GetUpdatesRequest) returns (stream GetUpdatesResponse);
  rpc GetUpdateByOffset(GetUpdateByOffsetRequest) returns (GetUpdateResponse);
  rpc GetUpdateById(GetUpdateByIdRequest) returns (GetUpdateResponse);
}

message EventFormat { map<string, Filters> filters_by_party; Filters filters_for_any_party; bool verbose; }
message Filters { repeated CumulativeFilter cumulative; }
message CumulativeFilter { oneof kind { WildcardFilter wildcard; TemplateFilter template; } }
message TemplateFilter { CodeRef template; }   // matches every package; created_event_blob: #316
enum TransactionShape { UNSPECIFIED = 0; ACS_DELTA = 1; LEDGER_EFFECTS = 2; }
message TransactionFormat { EventFormat event_format; TransactionShape shape; }
message UpdateFormat { TransactionFormat include_transactions; EventFormat include_reassignments; }

message GetActiveContractsRequest { int64 active_at_offset; EventFormat event_format;
  bool include_incomplete_reassignments; }   // true refused until Q4 is built
message ActiveContract { CreatedEvent created_event; string domain; uint64 reassignment_counter; }
message GetLedgerEndResponse { int64 offset; repeated DomainTime domain_times; }

message GetUpdatesRequest { int64 begin_exclusive; optional int64 end_inclusive; UpdateFormat update_format; }
message GetUpdatesResponse { oneof update { Transaction transaction; Reassignment reassignment; } }

message Transaction {
  string update_id; string command_id; int64 effective_at; repeated Event events;
  int64 offset; string domain; int64 record_time; bytes transaction_hash; }
message Event { oneof event { CreatedEvent created; ArchivedEvent archived; ExercisedEvent exercised; } }
message CreatedEvent {
  int64 offset; int32 node_id; string contract_id; bytes package; CodeRef template;
  Value create_arguments; repeated string witness_parties, signatories, observers; int64 created_at; }
message ArchivedEvent { int64 offset; int32 node_id; string contract_id; bytes package; CodeRef template;
  repeated string witness_parties; }
message ExercisedEvent {
  int64 offset; int32 node_id; string contract_id; bytes package; CodeRef template; string choice;
  Value choice_argument; repeated string acting_parties; bool consuming;
  repeated string witness_parties; int32 last_descendant_node_id; Value exercise_result; }
message Reassignment { string update_id; int64 offset; string domain; int64 record_time;
  oneof event { UnassignedEvent unassigned; AssignedEvent assigned; } }

// Submission gains:
rpc SubmitAndWaitForTransaction(SubmitAndWaitForTransactionRequest) returns (SubmitAndWaitForTransactionResponse);
message SubmitAndWaitForTransactionRequest { SubmitCommandsRequest commands; TransactionFormat transaction_format; }
message SubmitAndWaitForTransactionResponse { SubmitCommandsResponse result; Transaction transaction; }
// SubmitCommandsResponse gains: string update_id; int64 ledger_offset;
```

**Named departures from Canton's messages.** Times are `int64` microseconds since the epoch, as
every time on this wire already is, not `google.protobuf.Timestamp`. `synchronizer_id` is `domain`,
this repository's word. A template is our `CodeRef` plus a 32-byte package id, not Canton's
`Identifier`. `node_id` is the event's preorder index in this participant's stored subtree, which
Canton's comment allows. No `workflow_id`, `trace_context`, `paid_traffic_cost`, `contract_key`,
`interface_views`, `package_name`, `representative_package_id`, `contract_key_hash`,
`implemented_interfaces` or `acs_delta`: we have no such concept, or it waits for its own issue
(#264). `external_transaction_hash` is Canton's deprecated copy of `transaction_hash`, so only the
latter is kept. `GetUpdatesResponse` has no `OffsetCheckpoint` and no `TopologyTransaction`, and
`UpdateFormat` has no `include_transactions_and_reassignments` or `include_topology_events`.

## 6. What changes, by crate

| Crate | Change |
|---|---|
| `altcanton-execution` | The builder keeps each exercise's result; `finish` indexes them in preorder; `run_core` and `check_view_conformance` return them. |
| `altcanton-model` | A canonical encoding, a strict decoder and a projection for a single `Value` (a result), beside today's record-only ones. |
| `altcanton-store` | Schema: `counter:['ledger_offset']`; indexes on `ledger_offset` for `transaction`, `reassignment`, `created`, `exercised`. Paging by contract id uses the `created` record id, which is the contract id. The Layer 1 `commit` is untouched. |
| `altcanton-view` | `write_projection` and the reassignment writes take the participant offset, and write `ledger_offset`, `witnesses`, the new `exercised` and `transaction` fields and `exercise_result_canon`. A new `reads` module holds the ACS, update and ledger-end queries; SurrealQL stays in this crate. |
| `altcanton-proto` | `ledger.proto` and its codec; `participant.proto` gains the RPC and the two response fields. |
| `altcanton-participant` | `PassedTop` carries results and `inputs_deep`; `Pending` carries the ledger time; the outcome channel carries the ledger offset; the live stream's wake-up on the outcome broadcast (R7, amended); the two services; `SubmitAndWaitForTransaction`; `ledger_client` helpers; the ticket demo reads through the API. |

## 7. Build plan

Three parts, in this order, each building on the last:

1. **R-1, the store.** R2, R3, R4, R5, R9: the participant offset, exercise results, witnesses and
   the new fields, written by `apply_views` and the reassignment writes, and one function that
   builds a `Transaction` from stored records. No new RPC. Tests read the records back.
2. **R-2, the reads.** R1, R6, R7, R8, R12, R13, R14: `StateService` and `UpdateService`, with
   tests that run a two-participant, two-domain scenario and compare what each party reads.
3. **R-3, the submission result.** R10, R11, and the ticket demo switched to the API.

**Sizing, honestly.** R-1 alone threads results and inputs through the interpreter, conformance,
`PassedTop`, the verdict and the write, and adds a single-value encoding. The whole is at the edge
of one night shift, with three parts to review and CI to pass. Tomorrow's demo needs R-3 (typed
results) and R-2 (reading the ledger). Since R-3 reads back through R-1's builder and not through
R-2, the fallback order if the night runs short is R-1, R-3, R-2, and the demo then reads through
`GetUpdateByOffset` only. How the parts become PRs is **Q7**.

## 8. Tests the build must include

- A create, a nested exercise and a fetch, read back through `LEDGER_EFFECTS` and through
  `ACS_DELTA`: each event appears for exactly the parties Canton's rule names, and only there.
- An exercise result read on the submitter **and** on a recipient that only re-interpreted the view.
  **Sabotage row:** keep the result on the submitter only; the recipient's assertion reddens.
- Two domains applying interleaved: offsets are 1..n with no gap and no repeat, a reassignment
  takes one too, and a skipped or rejected sequence takes none. **Sabotage row:** increment the
  counter for a rejected sequence too; the no-gap assertion reddens.
- Results land at the right node when a top is dropped: three tops, the middle one holding an
  omitted view. **Sabotage row:** skip the per-top index shift in `apply_views`; the third top's
  result lands on the wrong `exercised` record.
- A transient contract (created and archived in one transaction) is absent from `ACS_DELTA` and
  present in `LEDGER_EFFECTS`.
- The ACS at an earlier offset, after a later archive and a later reassignment: the earlier answer
  is unchanged, and the contract's `CreatedEvent` reports its latest activation's offset.
  **Sabotage row:** read `created.domain` instead of the activation records; it reddens after the
  reassignment.
- `active_at_offset` equal to `ledger_offset - 1` and equal to it (a boundary row: `<=` to `<`).
- `GetUpdates` with no end: an update applied after the call arrives on the stream, and one applied
  between the first read and the wait is not lost.
- A party this participant does not host sees nothing, in both shapes.
- `SubmitAndWaitForTransaction`: the created ids decode to `ContractId<T>` and the exercise result
  to the choice's result type, through `ledger_client`'s helpers; under `ACS_DELTA` the result is
  absent and a non-consuming root leaves no event.

## 9. Not in this design

Interface filters and views (#264); `created_event_blob` and disclosure (#316, which this unblocks:
the blob is the authenticated id inputs a `created` record already holds); authentication and
`CanReadAs` (#317); pruning and `PARTICIPANT_PRUNED_DATA_ACCESSED` (#254); topology updates; the
completion stream; `GetUpdateByHash`; `OffsetCheckpoint`; the paged RPCs (`GetActiveContractsPage`, `GetUpdatesPage`);
`descending_order`; `GetConnectedSynchronizers`; a JSON API; code generation for clients in other
languages.

## 10. Questions for György, decided 2026-12-07

György chose the recommended option for each question below.

**Q1. One participant offset across domains, or one offset per domain?** (recommended: **(a)**)
- **(a) One participant offset, Canton's** (R2). A client follows one stream and resumes from one
  number, whatever domains the participant uses. It costs one counter update in each apply script
  and an index; one worker already applies every domain in order (R2), so it adds no lock.
- (b) Per-domain offsets: every read names a domain, and a client merges several streams itself.
  A client of a multi-domain participant must order events across domains on its own,
  which it cannot do correctly, and the API stops looking like Canton's.

**Decided: (a).**

**Q2. What does `SubmitAndWaitForTransaction` return when the client names no format?**
(recommended: **(a)**)
- **(a) Canton's default:** `ACS_DELTA`, wildcard for every `act_as` party. A client that wants
  exercise results asks for `LEDGER_EFFECTS`, as in Canton.
- (b) `LEDGER_EFFECTS` by default, so results come back without asking. Friendlier for the demo,
  but a Canton client would get a different shape from the same call.

**Decided: (a).**

**Q3. Add `ExecuteAndWaitForTransaction` for external parties now?** (recommended: **(a) yes**)
- **(a) Yes.** It is `Execute` followed by the same read-back as R10, so it adds one RPC and no new
  logic, and an external party gets typed results too.
- (b) Later, as its own issue.

**Decided: (a).**

**Q4. Return contracts in transit in the ACS (`include_incomplete_reassignments`)?**
(recommended: **(b) later**)
- (a) Now: `IncompleteUnassigned` and `IncompleteAssigned`, as Canton has them.
- **(b) Later, as its own issue.** The flag is accepted and `true` is refused with
  `UNIMPLEMENTED`. Since #245 a transit finishes on its own within a couple of minutes, so a client
  that takes the ACS and then follows the stream sees the assignment arrive.

**Decided: (b).**

**Q5. Do stores written before this change get offsets?** (recommended: **(a)**)
- **(a) No migration.** At startup a store holding any `transaction` without `ledger_offset` is
  refused with a message to start from an empty database. Every store in this repository is a demo
  or a test, and each demo starts from a fresh one.
- (b) Backfill at startup, in `(domain, offset)` order. The order across domains would be invented,
  since the store never recorded which domain applied first.

**Decided: (a).**

**Q6. What is an update's id?** (recommended: **(a)**)
- **(a) `<domain>:<sequence>`** (R8). Unique in every store by construction, the same on every
  participant of the domain, no protocol change. The root hash is returned beside it as
  `transaction_hash`. A replayed request, if one ever commits, is then two updates, which is what
  the store holds. Replay protection itself would be its own issue.
- (b) The root hash. It is global without naming a domain, but it needs a new check that
  refuses a request whose root this store already holds, at confirmation so that every participant
  answers alike: a protocol change, and a new reason code.

**Decided: (a).**

**Q7. How do the three parts become PRs, given you merge each one?** (recommended: **(a)**)
- **(a) One build issue and one PR, with R-1, R-2 and R-3 as separate commits** reviewed in order.
  Nothing stacks on unmerged work, and tomorrow's demo needs only one merge. The cost is one large
  review.
- (b) Three issues and three PRs, each based on the previous one's branch, rebased onto `main` after
  each squash merge. Smaller reviews, but the demo waits on three merges in order.

**Decided: (a).**

## 11. Acceptance criteria

- A client reads the active contracts of a party, at an offset, filtered by template, through
  `StateService.GetActiveContracts`, and then follows `UpdateService.GetUpdates` from that offset
  without missing or repeating an update, across two domains.
- Both transaction shapes return exactly the events Canton's stakeholder and witness rules give
  the requested parties.
- Every exercise event carries its result, on the submitting participant and on every participant
  that applied it.
- `SubmitAndWaitForTransaction` returns the transaction, and a Rust client decodes its created
  contract ids and (under `LEDGER_EFFECTS`) an exercise result into the contract's own types through `client`'s helpers.
- The ticket demo reads its contract ids through the API, with no SurrealQL in the client.
- The tests and sabotage rows of §8 are in the PRs, each row with what it reddened.
