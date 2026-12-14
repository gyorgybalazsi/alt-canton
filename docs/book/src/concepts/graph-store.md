# The ledger as a graph

This page describes how alt-canton stores the ledger in SurrealDB: the records and edges it writes, how each participant keeps only its own projection in a database of its own, and how synchronizers, offsets and watermarks work.

## Why a graph

A Canton ledger is a graph already. Each transaction is a tree of actions, a contract is created by one action and archived by at most one other, and the order between transactions follows from those links. Canton itself keeps a participant's ledger in a relational database, PostgreSQL, so it has to flatten that graph into tables and rebuild it with joins. alt-canton stores it as it is drawn, so the questions you ask of a ledger become short graph queries: which contracts are active, what a transaction did level by level, which party saw which event.

Two structures share the graph. The **tree inside a transaction** is carried by `action` and `consequence` edges. The **causal order between transactions** follows from `target` and `consumes` edges, which point from an action to a contract an earlier transaction created. No happens-before edge is stored; causality is reachability. [Why we call it an event graph](../theory/event-graph.md) explains the name, and how it relates to the graphs in Canton's own documentation.

## Records

Every record's id is its **natural key**, so a lookup by key reads one record and a second write of the same key fails.

| Table | Record id | Fields |
|---|---|---|
| `created` | the contract id | `contract_id`, `package` (the hex package id of the code that created it), `template_module`, `template_name`, `domain`, `offset`, and the payload twice: as one object, `create_arguments`, and as canonical bytes, `create_arguments_canon` |
| `exercised` | `[domain, offset, index]` | `choice_name`, `domain`, `offset`, and the choice argument as `choice_argument` and `choice_argument_canon`; for a choice exercised through an interface, also `interface_module`, `interface_name` and `interface_package` (the build of the interface's module that ran) |
| `fetched` | `[domain, offset, index]` | `domain`, `offset`; for a fetch through an interface, the same three interface fields |
| `transaction` | `[domain, offset]` | `domain`, `offset`, and either `seed` or, at a participant, `root_hash` with its signatures |
| `party` | the party id | `party_id` |
| `reassignment` | `[domain, offset]` | `kind` (unassign or assign), `source`, `target`, `counter`, ... |
| `topology_transaction` | `[domain, offset, position]` | `op`, `serial`, `mapping` (its kind), the mapping's own fields (a hosting's `threshold`, `hosts` and `permissions`, a vetting's `module`, `package` and `source`, ...), and its signatures |
| `counter` | `[name]` or `[name, domain]` | bookkeeping, not ledger data: Layer 1's offset allocator, a participant's ledger offset (`ledger_offset`), its pruning mark (`pruned_up_to`) and its watermark per synchronizer (`['applied_seq', domain]`) |
| `dedup` | `[user id, command id, sorted act-as parties]` (the user id is empty without `--auth`) | a participant's command deduplication record: `state` (pending, unknown or accepted), and for an accepted one a link to its `transaction`. A plain document, not part of the graph |

A participant's store also holds tables that are not part of the event graph: `active` and `deactivation` (the active contract set the [read API](../pieces/read-api.md) serves), the `acs_*` tables of ACS commitments and [pruning](../pieces/pruning.md), `ledger_user` and `user_right` ([users and rights](../pieces/authentication.md)), and `package` ([uploaded packages](../pieces/package-upload.md)).

Two offsets appear on a participant's records, and they are not the same. `offset` is a position in one synchronizer's order and compares only within that synchronizer. `ledger_offset` is the participant's own position across all its synchronizers, the offset its [read API](../pieces/read-api.md) serves, as a Canton participant's Ledger API offset is.

- **`contract_id` is 64 hex characters**, content-addressed. Query by template, not by id: `WHERE template_module = 'counter' AND template_name = 'Counter'`.
- **The payload object is a projection for queries**, written as [canton-event-graph-syncer](https://github.com/gyorgybalazsi/canton-event-graph-syncer) writes a Daml value, so one query reads both sources. A leaf is a typed field: a bool, an int, a decimal, a string (for text, a party or a contract id), a **datetime** for a timestamp or a date, or an array for a list, and a nested record becomes a nested object. A guest's `Option` that is `None` writes no field; an empty `Vec` writes an empty array. Query `create_arguments.amount`, for example.
- **The `_canon` bytes are the truth.** The projection loses detail, so nothing reads it back: every read decodes the canonical bytes strictly, so a payload returns exactly what was hashed. A value nested past 64 levels projects as a marker string, because SurrealDB does not answer a write nested about 97 levels deep.
- **There is no `consuming` field.** An exercise is consuming exactly when it has a `consumes` edge.

## Edges

Each edge is a record from `in` to `out`, with id `[in, out]` and a unique index on the pair.

| Edge | From, to | Meaning |
|---|---|---|
| `action {index}` | `transaction` to an event | A root action |
| `consequence {index}` | `exercised` to an event | A child action, at position `index` |
| `target` | `exercised` or `fetched` to `created` | The contract acted on |
| `consumes` | `exercised` to `created` | Archival |
| `requested` | `party` to `transaction` or `reassignment` | A submitter |
| `signatory`, `observer` | `created` to `party` | The stakeholders |
| `acted`, `choice_observer` | `exercised` or `fetched` to `party` | The actors, and the choice observers |
| `unassigns`, `assigns` | `reassignment` to `created` | The contract a reassignment moves |
| `hosts`, `keys` | `topology_transaction` to `party` | A hosting or a party key |

```text
party:alice ─requested→ transaction:[local, 4]
                           │ action {index: 0}
                           ↓
 party:alice ←acted─ exercised {choice_name: 'Increment'}
                      │ target, consumes        │ consequence {index: 0}
                      ↓                         ↓
            created {count: 4}         created {count: 5} ─signatory→ party:alice
```

**An active contract is a `created` record with no incoming `consumes` edge**: `array::len(<-consumes) = 0`. The whole lifecycle of a contract is a record that appears and, later, an edge that points at it. `consumes` is **unique on `out`**, so the schema itself refuses a second archival of one contract.

## One script per write

Every write is one SurrealQL script, run as `BEGIN … COMMIT`, with every value bound as a parameter. The server discards the whole script at the first failing statement, so a write lands whole or not at all, with no rollback path to forget.

Layers 1 and 2 write one shared graph, the database `ledger`, which still exists for local use and tests. A commit assigns the next offset from `counter:['offset']`, writes the transaction, its actions and their edges, and re-checks every target inside the same script. Two commits sent at once do not wait for each other: one of them fails on SurrealDB's write conflict, and the offsets that land stay gap-free.

Every store call is bounded by a 30-second timeout, because a call to a frozen server would otherwise wait forever.

## One database per participant

From Layer 3 there is **no single authoritative graph**. Each participant owns its own database and stores only the sub-graph its hosted parties witness: their projection of the ledger. The global ledger is the union of the projections, and no process holds it.

| | Layer 1 store | Participant store |
|---|---|---|
| `transaction` | One per committed transaction, with `seed` | One per **applied** transaction, holding only the witnessed actions, with `root_hash` and signatures. A transaction it witnessed nothing of leaves no record |
| `action` edges | Point at the real roots | Point at the roots of the **pruned** tree: witnessed actions whose parent was not witnessed |
| `target`, `consumes` | Always written | Only when this participant holds the target |
| `counter` | `['offset']`, an allocator | `['applied_seq', domain]`, a watermark per synchronizer |

**An event with no `target` is correct, not corruption.** Through divulgence a participant witnesses actions on contracts it does not hold. It must not invent a contract it was never shown, so it keeps the event and omits the edge.

A participant is the only writer of its database, and it applies one message at a time.

## Synchronizers, offsets and watermarks

A participant can read several ordering authorities, called **synchronizers**. Each numbers its sequences from 0, so an offset means something only within one synchronizer.

- `transaction` and `created` records carry `domain`, and a transaction's id is `[domain, offset]`. Layer 1 writes the synchronizer `local`.
- A participant's `offset` is the sequence at which **it applied** the transaction: on the confirmation path, the verdict's sequence. Join two participants' stores on `root_hash`, not on `offset`.
- The watermark `counter:['applied_seq', domain]` holds the **next expected** sequence, so `value - 1` is the last one applied. A sequence at or below it is skipped, and one that leaves a gap stops the node, because a missed message cannot be recovered.

A **reassignment** moves a contract between synchronizers. The unassignment sets `reassigned_to` and `reassignment_counter` on the `created` record, putting the contract in transit. The assignment sets `domain` to the target and clears `reassigned_to`. So a contract's `domain` names where it **sits now**.

## Example queries

Run these in a participant's database from `just demo-network-up` (see [Watching a running network](../guide/observing.md) for how to connect). Most also run against the ledger demo's database.

```sql
-- Active contracts, with their payload
SELECT domain, template_module, template_name, create_arguments FROM created
WHERE array::len(<-consumes) = 0 AND reassigned_to IS NONE ORDER BY offset;

-- What each consuming exercise archived, and what it created in its place
SELECT out.contract_id AS archived, in.choice_name AS choice,
       in->consequence->created.contract_id AS successor FROM consumes;

-- Each transaction's slice in this store, root by root
SELECT in.offset AS seq, index, record::tb(out) AS root_kind,
       out->consequence->? AS children FROM action ORDER BY seq, index;

-- Every contract a party is a stakeholder of
SELECT in.contract_id AS contract, record::tb(id) AS role FROM signatory, observer
WHERE out.party_id = $party;
```

[`docs/demo-surrealql.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/demo-surrealql.md) has more, each with what to look for.

## Further reading

- [`schema.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-store/src/schema.rs), [`script.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-store/src/script.rs), [`commit.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-store/src/commit.rs)
- [`pipeline.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-view/src/pipeline.rs), a participant's write path, and [`reassign.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-view/src/reassign.rs)
- [Layer 1 design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md), [3b design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-14-altcanton-layer3-3b-per-participant-views-design.md) and the [nested payload values design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-12-01-altcanton-nested-payload-values-design.md)
- Issue [#210](https://github.com/gyorgybalazsi/alt-canton/issues/210): embedding SurrealDB in the participant process
