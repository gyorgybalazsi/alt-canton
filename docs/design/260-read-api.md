# #260 — Return typed results from a submission, and give the participant a read API

**Issue:** [#260](https://github.com/gyorgybalazsi/alt-canton/issues/260), a submission returns no
data and the participant has no read API. [#316](https://github.com/gyorgybalazsi/alt-canton/issues/316)
(explicit disclosure) is blocked by it.

**Status:** design, for György's review on 2026-12-07. Nothing is built until he merges it.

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

  **Why the counter needs one writer.** Each domain's apply loop is its own task
  (`run.rs`), and two scripts that both `UPSERT` one counter conflict at commit, as
  `altcanton-store`'s Layer 1 `commit` notes. A store error stops the node. So the participant
  holds one process-wide async mutex around the apply write, and the counter never conflicts. The
  write is one script and already short; the lock serialises writes across domains only, not
  interpretation or confirmation, which run before it. Canton serialises the same way: its indexer
  writes one offset sequence for every synchronizer.

- **R3. Exercise results are kept beside the action, not in it.** The interpreter records each
  exercise's result in the builder, keyed by the exercise's preorder index, and `run_commands`,
  `reinterpret` and `run_core` return them with the transaction or action they return. `Action`,
  the view, its hash and the wire do not change: Canton's `ExerciseActionDescription` carries no
  result either, and a result is a function of what they already carry. The submitter keeps the
  results of its own interpretation; every recipient keeps those of its check 3 run, which covers
  the whole subtree of every view it applies (`check_view_conformance` compares `run_core`'s output
  with `view.subtree()`). So every `exercised` record any participant writes can carry a result,
  stored as `exercise_result_canon` (canonical bytes, strictly decoded on read) with the projection
  `exercise_result` beside it, as `choice_argument` is today.

- **R4. An event record says what it is without its neighbours.** `exercised` gains `contract_id`,
  `package`, `template_module`, `template_name` and `consuming`; the template comes from the target's
  declared input, which checks L4 and #71 have already authenticated, or from the create in the same
  transaction. The `target` and `consumes` edges stay for the graph and the explorer. A `created`
  record gains `first_domain`, the domain it was first activated on here, which nothing rewrites.

- **R5. Each event record names the hosted parties that witness it**, as `witnesses: [party id]`,
  computed at write time: an action's informees, with its ancestors' informees within the stored
  subtree, restricted to parties this participant hosts on that domain. This is Canton's witness
  rule. `LEDGER_EFFECTS` filters on it. `ACS_DELTA` filters on stakeholders, read from the
  `signatory` and `observer` edges of the contract.

- **R6. The ACS at an offset is a query over immutable facts.** A contract is active on domain D at
  offset X when its last activation on D at or before X (its create, or an assignment to D) has no
  later deactivation on D at or before X (an archive, or an unassignment from D). Every one of those
  facts is a record with a `ledger_offset` (§R2), so the answer for a given X never changes, and
  the reads never touch `created.domain` or `reassigned_to`. The server streams the set in pages
  ordered by contract id (`contract_id > $last LIMIT n`, as `reassign.rs` already pages), so a
  Canton-size ACS never sits in memory. `active_at_offset` above the ledger end is refused with
  `OUT_OF_RANGE`. `include_incomplete_reassignments` is **Q4**.

- **R7. The update stream reads by `ledger_offset`, then waits.** `GetUpdates` reads the records
  with `begin_exclusive < ledger_offset <= end` in pages, builds each update, applies the filter,
  and skips an update the filter leaves empty, as Canton does. With no `end_inclusive` it then
  waits on a `tokio::sync::watch` of the ledger end, which the apply path sends after its write
  commits, and continues. A client that falls behind is not buffered: the stream reads from the
  store, so a slow reader costs a cursor, not memory.

- **R8. An update's id is its root hash**, in lowercase hex. A transaction's root hash is the same
  on every participant and is already on the `transaction` record; a reassignment's is on the
  `reassignment` record. Canton's `update_id` is also global, so `GetUpdateById` behaves the same.

- **R9. The `transaction` record gains** `ledger_time` (from the envelope, which the root hash
  covers), `record_time` (the sequence's, which the apply path already holds), `submitters`, and on
  the submitting participant only, `command_id` (the deduplication record holds it, and Canton
  returns it only to the submitter). External submissions also expose the root hash as
  `transaction_hash`, as Canton's does.

- **R10. Typed submission results are Canton's `SubmitAndWaitForTransaction`.** A new RPC on
  `Submission` takes a `SubmitCommandsRequest` and an optional `TransactionFormat`, and answers with
  today's `SubmitCommandsResponse` fields plus the `Transaction`, read back from this participant's
  store at the request's `[domain, sequence]` after it applied. So a submission and the update stream
  return one shape, built by one function. The root events come first in node order, one per
  command, in command order: each root action has at least one submitter among its informees (a
  root create's signatories, a root exercise's or fetch's actors, all drawn from the submitters), so
  under the default format no root is filtered out. A rejected request has no transaction; a
  partially applied one has what applied. `SubmitCommandsResponse` also gains `update_id` and
  `ledger_offset`, which is Canton's `SubmitAndWaitResponse`. The default format is **Q2**, and
  `ExecuteAndWaitForTransaction` for external parties is **Q3**.

- **R11. A Rust client decodes into the contract's own types.** `altcanton-participant::client`
  gains helpers over the response: `created::<T: Template>(&tx) -> Vec<(ContractId<T>, T)>` and
  `exercise_result::<R: FromValue>(&event)`. They map the proto `Value` arena to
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
  is accepted and sees nothing; we have not checked what Canton answers there, and refusing it is
  an easy change if György prefers. #317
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

message GetActiveContractsRequest { int64 active_at_offset; EventFormat event_format; }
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
`interface_views` or `package_name`: we have no such concept, or it waits for its own issue (#264).

## 6. What changes, by crate

| Crate | Change |
|---|---|
| `altcanton-execution` | The builder keeps each exercise's result by preorder index; `run_commands`, `reinterpret`, `run_core` return the results; `check_view_conformance` passes them on. |
| `altcanton-store` | Schema: `counter:['ledger_offset']`; indexes on `ledger_offset` for `transaction`, `reassignment`, `created`, `exercised`. Paging by contract id uses the `created` record id, which is the contract id. The Layer 1 `commit` is untouched. |
| `altcanton-view` | `write_projection` and the reassignment writes take the participant offset, and write `ledger_offset`, `witnesses`, the new `exercised` and `transaction` fields and `exercise_result_canon`. A new `reads` module holds the ACS, update and ledger-end queries; SurrealQL stays in this crate. |
| `altcanton-proto` | `ledger.proto` and its codec; `participant.proto` gains the RPC and the two response fields. |
| `altcanton-participant` | The apply lock and the ledger-end `watch`; the two services; `SubmitAndWaitForTransaction`; `client` helpers; the ticket demo reads through the API. |

## 7. Build plan, sized for one night shift

Three PRs, in order, each its own issue under #260, because each changes files the next one reads:

1. **R-1, the store.** R2, R3, R4, R5, R9: the participant offset, exercise results, witnesses and
   the new fields, written on every apply path. No new RPC. Tests read the records back.
2. **R-2, the reads.** R1, R6, R7, R8, R12, R13, R14: `StateService` and `UpdateService`, with
   tests that run a two-participant, two-domain scenario and compare what each party reads.
3. **R-3, the submission result.** R10, R11, and the ticket demo switched to the API.

R-1 is the largest. If the shift runs short, R-3 waits; R-1 and R-2 do not depend on it.

## 8. Tests the build must include

- A create, a nested exercise and a fetch, read back through `LEDGER_EFFECTS` and through
  `ACS_DELTA`: each event appears for exactly the parties Canton's rule names, and only there.
- An exercise result read on the submitter **and** on a recipient that only re-interpreted the view.
  **Sabotage row:** keep the result on the submitter only; the recipient's assertion reddens.
- Two domains applying at once: offsets are 1..n with no gap and no repeat, and the node does not
  stop. **Sabotage row:** remove the apply lock; the test reddens with a counter conflict.
- The ACS at an earlier offset, after a later archive and a later reassignment: the earlier answer
  is unchanged. **Sabotage row:** read `created.domain` instead of the activation records; it
  reddens after the reassignment.
- `active_at_offset` equal to `ledger_offset - 1` and equal to it (a boundary row: `<=` to `<`).
- `GetUpdates` with no end: an update applied after the call arrives on the stream.
- `SubmitAndWaitForTransaction`: the created ids decode to `ContractId<T>` and the exercise result
  to the choice's result type, through `client`'s helpers.

## 9. Not in this design

Interface filters and views (#264); `created_event_blob` and disclosure (#316, which this unblocks:
the blob is the authenticated id inputs a `created` record already holds); authentication and
`CanReadAs` (#317); pruning and `PARTICIPANT_PRUNED_DATA_ACCESSED` (#254); topology updates; the
completion stream; the paged RPCs (`GetActiveContractsPage`, `GetUpdatesPage`);
`descending_order`; `GetConnectedSynchronizers`; a JSON API; code generation for clients in other
languages.

## 10. Questions for György

**Q1. One participant offset across domains, or one offset per domain?** (recommended: **(a)**)
- **(a) One participant offset, Canton's** (R2). A client follows one stream and resumes from one
  number, whatever domains the participant uses. It costs a process-wide lock around the apply write.
- (b) Per-domain offsets: every read names a domain, and a client merges several streams itself.
  No lock, but a client of a multi-domain participant must order events across domains on its own,
  which it cannot do correctly, and the API stops looking like Canton's.

**Q2. What does `SubmitAndWaitForTransaction` return when the client names no format?**
(recommended: **(a)**)
- **(a) Canton's default:** `ACS_DELTA`, wildcard for every `act_as` party. A client that wants
  exercise results asks for `LEDGER_EFFECTS`, as in Canton.
- (b) `LEDGER_EFFECTS` by default, so results come back without asking. Friendlier for the demo,
  but a Canton client would get a different shape from the same call.

**Q3. Add `ExecuteAndWaitForTransaction` for external parties now?** (recommended: **(a) yes**)
- **(a) Yes.** It is `Execute` followed by the same read-back as R10, so it adds one RPC and no new
  logic, and an external party gets typed results too.
- (b) Later, as its own issue.

**Q4. Return contracts in transit in the ACS (`include_incomplete_reassignments`)?**
(recommended: **(b) later**)
- (a) Now: `IncompleteUnassigned` and `IncompleteAssigned`, as Canton has them.
- **(b) Later, as its own issue.** The flag is accepted and `true` is refused with
  `UNIMPLEMENTED`. Since #245 a transit finishes on its own within a couple of minutes, so a client
  that takes the ACS and then follows the stream sees the assignment arrive.

**Q5. Do stores written before this change get offsets?** (recommended: **(a)**)
- **(a) No migration.** At startup a store holding any `transaction` without `ledger_offset` is
  refused with a message to start from an empty database. Every store in this repository is a demo
  or a test, and each demo starts from a fresh one.
- (b) Backfill at startup, in `(domain, offset)` order. The order across domains would be invented,
  since the store never recorded which domain applied first.

## 11. Acceptance criteria

- A client reads the active contracts of a party, at an offset, filtered by template, through
  `StateService.GetActiveContracts`, and then follows `UpdateService.GetUpdates` from that offset
  without missing or repeating an update, across two domains.
- Both transaction shapes return exactly the events Canton's stakeholder and witness rules give
  the requested parties.
- Every exercise event carries its result, on the submitting participant and on every participant
  that applied it.
- `SubmitAndWaitForTransaction` returns the transaction, and a Rust client decodes its created
  contract ids and an exercise result into the contract's own types through `client`'s helpers.
- The ticket demo reads its contract ids through the API, with no SurrealQL in the client.
- The tests and sabotage rows of §8 are in the PRs, each row with what it reddened.
