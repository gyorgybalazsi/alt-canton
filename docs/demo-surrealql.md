# SurrealQL queries for the demos

Handy queries for exploring the records the demos produce. Run `just demo-contracts-up` (or
`just surreal` + `just build-contracts` + `cargo run -p altcanton-execution --example demo`),
then open a SurrealQL shell on the Layer 1/2 store, the database `ledger`:

```sh
docker exec -it altcanton-surreal /surreal sql --endpoint http://localhost:8000 \
  -u root -p root --ns altcanton --db ledger --multi --pretty
```

**`--multi` lets a query span lines, and a `;` ends it.** Without it the shell runs each line as it
arrives, and a query pasted over several lines fails to parse. SurrealDB Explorer's query panel runs them too, and its Canton view draws the event graph rather than querying it: `just explorer alice` (or `bob`, or `ledger`) opens it, and the network demos open it themselves.

> **Keep this current.** These queries target the records written by
> `crates/altcanton-store/src/commit.rs` (tables and indexes in `schema.rs`). If a table, an edge or a
> field below changes, update this doc.

## Schema at a glance

**Records.** Every record's id is its natural key, so a lookup by key reads one record.

- `created:⟨contract_id⟩ {contract_id, package, template_module, template_name, domain, offset, create_arguments, create_arguments_canon}` —
  a contract instance. `contract_id` is a **64-char lowercase hex SHA-256** string (content-addressed,
  authenticated — see `derive_contract_id` in `crates/altcanton-model/src/ids.rs`). A code ref is two
  fields: `template_module` holds the package (`"counter"`, `"iou"`) and `template_name` holds the
  template (`"Counter"`, `"Iou"`). `package` is the 64-character hex SHA-256 of the component that
  created the contract, so it names the exact build. **The payload is one object**, `create_arguments`, one field per leaf
  (e.g. `create_arguments.amount = 100`, `create_arguments.tags = ["x","y"]`), kept apart from the record's own
  fields. `create_arguments` is a projection for queries; `create_arguments_canon` holds the
  payload's canonical bytes, which are the truth and what every read decodes.
- `exercised:[domain, offset, idx] {choice_name, domain, offset, choice_argument, choice_argument_canon}` — a choice exercise. The
  choice argument is one object, `choice_argument`, stored the same way as a contract's payload. Whether
  the exercise was consuming is the presence of its `consumes` edge.
- `fetched:[domain, offset, idx] {domain, offset}` — a fetch action.
- `transaction:[domain, offset] {domain, offset, seed}` — one committed transaction. `seed` is the
  submitter-supplied seed (`Seed::ZERO` in this demo) folded into every contract id the transaction
  mints. **A participant's own `transaction` carries `root_hash` instead**, and §19's tenth point
  keeps the two shapes apart deliberately: that writer never learns the submission seed.
- `party:⟨party_id⟩ {party_id}` — a party.
- `counter:['offset'] {name, value}` — the offset allocator, *not* the demo's Counter contract.

**What a payload field holds**

A leaf becomes one field of the payload object, and its type maps straight onto a SurrealDB type.

| Payload type | SurrealDB value |
|---|---|
| `bool` | bool |
| `i64` | int |
| `String`, `PartyId`, `ContractId` | string |
| `Timestamp` | **datetime**, not an integer |
| `Vec<T>` | array of the above |

`Timestamp` is the one that surprises a reader. It is stored as a SurrealDB datetime, so a query
compares it with `d"2026-01-01T00:00:00Z"` rather than with a number. The store rejects a timestamp
outside the range a datetime can hold rather than substituting one, because a substituted value would
disagree with the contract id the payload was hashed from. `altcanton-view` rejects the whole
transaction earlier, for the same reason: left to the write path it is a store error, and a store
error stops the node.

**A missing field means the leaf was `Option::None`**, which writes no leaf at all. An empty `Vec` is
*not* absence: it writes a present field holding an empty array.

Reading a structural field is different. `template_module` missing from a `created` record is a fault
rather than a `None`, and `resolve_contract` reports it instead of returning an empty module.

**Reserved names.** Sixteen names never appear as payload fields: `contract_id`, `template_module`,
`template_name`, `offset`, `domain`, `tmp_offset`, `tmp_idx`, `tmp_tx`, `_lock`,
`reassignment_counter`, `reassigned_to`, `package`, `ledger_offset`, `first_domain`, `witnesses`
and `node_id`. The payload is an object of its own here, so none of them
can collide with a structural field any more; the list stays as the protocol's reserved set.
`RESERVED_CREATED` in `crates/altcanton-store/src/commit.rs` holds it and says why.

`_lock` is the one transient field you may meet: the commit sets it on every contract it exercises or
fetches, so two commits that touch one contract conflict, and removes it before the commit ends.

**Edges.** Each edge is a `RELATE`d record, `in` to `out`.

- `party->requested->transaction` (or `->reassignment`) — submitters.
- `transaction->action->event {index}` — root actions of a transaction. **`index` means two different
  things on the two write paths**; see the note under "Transaction structure" below.
- `event->consequence->event {index}` — the transaction tree (parent → child).
- `exercised|fetched->target->created` — the contract acted on.
- `exercised->consumes->created` — archival (only for a consuming exercise). **A contract has at most
  one**: the index `consumes_out` is unique on `out`, so a second archival fails at the store.
- `created->signatory|observer->party` — contract party roles.
- `exercised|fetched->acted->party`, `exercised->choice_observer->party` — action parties.

In SurrealQL an active contract is `array::len(<-consumes) = 0`.

## The whole picture

```sql
-- Every event, and every record each one points at.
SELECT id, ->(action, consequence, target, consumes, signatory, observer, acted, choice_observer)->? AS points_to
FROM transaction, created, exercised, fetched
```

## Contracts

```sql
-- All contracts, newest last, payload included.
SELECT * FROM created ORDER BY offset
```

```sql
-- ACTIVE contracts (never consumed) — the current ledger state.
SELECT * FROM created WHERE array::len(<-consumes) = 0 ORDER BY offset
```

```sql
-- ARCHIVED contracts and the exercise that consumed each.
SELECT out.contract_id AS archived, out.template_module AS module, out.template_name AS template,
       in.choice_name AS by_choice
FROM consumes
```

## The Counter lineage (Act 1)

```sql
-- Consuming Increment: old Counter -> exercise -> successor Counter (the create consequence).
SELECT out.create_arguments.count AS before, in.choice_name AS choice,
       in->consequence->created.create_arguments.count AS after
FROM consumes WHERE out.template_module = 'counter' AND out.template_name = 'Counter'
```

## Transactions and their trees

```sql
-- Submitters of each transaction.
SELECT offset AS tx, <-requested<-party.party_id AS submitters FROM transaction ORDER BY tx
```

```sql
-- Each transaction's roots, in order, and each root's direct consequences.
SELECT in.offset AS tx, index AS root_idx, record::tb(out) AS root_kind,
       out->consequence->? AS children
FROM action ORDER BY tx, root_idx
```

## Exercises and fetches

```sql
-- Every exercise: what it targeted and whether it archived it.
SELECT choice_name AS choice, array::len(->consumes) > 0 AS consuming,
       ->target->created.contract_id AS target, offset
FROM exercised ORDER BY offset
```

```sql
-- Fetch actions (Act 2: FetchAndFlag reads the other Iou) and what was read.
SELECT ->target->created.contract_id AS fetched, ->target->created.create_arguments.amount AS amount
FROM fetched
```

```sql
-- The value-dependent result: the Iou created by FetchAndFlag (amount 999 because 50 > 10).
SELECT contract_id, create_arguments.amount AS amount FROM created
WHERE template_module = 'iou' AND template_name = 'Iou' AND create_arguments.amount = 999
```

## Authorization / disclosure (party roles)

```sql
-- Signatories and observers of every contract.
SELECT in.contract_id AS contract, record::tb(id) AS role, out.party_id AS party
FROM signatory, observer ORDER BY contract
```

```sql
-- Controllers (acted) and choice observers of every exercise.
SELECT in.choice_name AS choice, record::tb(id) AS role, out.party_id AS party
FROM acted, choice_observer WHERE record::tb(in) = 'exercised'
```

## Sanity / counts

```sql
SELECT count() AS n, record::tb(id) AS kind
FROM transaction, created, exercised, fetched, party GROUP BY kind
```

## Reset between experiments

The ledger is append-only, so re-running the demo mints fresh contracts each time. The server keeps
its data in memory, so restarting it starts clean: `just surreal` replaces the container.

---

# Layer 3: participant stores

Everything above describes the single store Layers 1 and 2 write. From Layer 3 (3b) there is no
single store. Each participant owns its own database and stores only the sub-DAG its parties
witness. The demo's transactions come from real contracts: `example-contracts/disclosure-lib` defines a
`Shared` template with an observer, a `Private` one without, and a `Reveal` choice that consumes the
private contract and creates a `Revealed` one, and `example-contracts/disclosure` is the component
that serves them. The submitter runs them in WASM through the Layer 2 interpreter, so the party sets
and the content-addressed ids are the contracts' own work — and it builds its commands from those
same Rust types, so no package, template or choice name is written by hand anywhere in the demo.

Run `just demo-network-up`. Both participants share one SurrealDB server, each with a database
of its own: **alice** is the database `alice` and **bob** the database `bob`, in the namespace
`altcanton`. Open a shell on each:

```sh
docker exec -it altcanton-surreal /surreal sql --endpoint http://localhost:8000 \
  -u root -p root --ns altcanton --db alice --multi --pretty
```

and the same with `--db bob`. **The demo prints the queries below when it finishes**, each with a line
on what to look for, so you can paste them from its output.

> **Keep this current.** These queries target the projection written by
> `crates/altcanton-view/src/pipeline.rs`. Six of them are also the demo's printed guide, and those
> six live in `crates/altcanton-participant/examples/guide/*.surql`. **The `.surql` files are the
> source, and the blocks below quote them.** Edit a file, then update its block. A `--` comment line
> above a query belongs to this document alone. `crates/altcanton-participant/tests/guide_queries.rs`
> fails when a block no longer holds its file's text.

## Each participant's ledger

```sql
-- Every event this participant stores, and every record each one points at.
SELECT id, ->(action, consequence, target, consumes, signatory, observer, acted, choice_observer)->? AS points_to
FROM transaction, created, exercised, fetched
```

Run it in both databases. Neither holds the whole ledger; the ledger is the two of them added
together.

## How a participant store differs

Event records, party records, and their `target`/`consumes`/`consequence`/role edges look exactly as
documented above, and carry the same `offset` field. Four things differ:

| | Layer 1/2 store | Participant store |
|---|---|---|
| `transaction`, `requested`, `action` | one record per committed transaction, its `action` edges pointing at the transaction's real roots | one record per **applied** transaction, holding only what this participant witnessed. Its `action` edges point at the roots of the pruned sub-forest, which are not always the real roots. A transaction the participant witnessed nothing of leaves no record at all |
| `counter` | `counter:['offset']`, the offset allocator | `counter:['applied_seq', domain]`, holding the **next expected** sequence on that domain — so `0` means nothing applied yet |
| `target` / `consumes` | always written | written **only when this participant holds the target** |
| `_lock` | written during commit | never — the participant is the sole serial writer of its own store |

**An event that points at no contract is correct, not corruption.** A participant witnesses an action
on a contract it is not a stakeholder of — divulgence — and it must not store a contract it was never
told about. So it keeps the event and omits the edge. In the demo, bob is a choice observer on
`Reveal`, whose target — the `Private` contract — he does not hold.

## The two views side by side

Run this in **both** databases. The results differ, and that is the whole point.

```sql
-- Every contract this participant holds, and whether it is still active.
SELECT contract_id AS contract, template_module AS module,
       template_name AS template,
       array::len(<-consumes) = 0 AS active,
       create_arguments
FROM created
ORDER BY offset
```

Alice holds the first `Shared` archived, `Private` archived, and `Revealed` and the second
`Shared` active. Bob agrees that the first `Shared` is archived, and holds the second, which the
demo creates last so the ACS commitment check has a contract to compare: he watches it, and a consuming exercise informs the target's stakeholders —
signatories and observers alike — so he sees the whole life of a contract he is a stakeholder of. He
has no `Private` at all, and that is where the two stores differ. Both hold `Revealed`: alice signs
it, and bob gets it by divulgence, because he witnessed the exercise that created it. Bob therefore
holds a contract he is not a stakeholder of, which is what divulgence means.

Contract ids are content-addressed, so they are 64 hex characters rather than names. Query by
template when you want a specific contract (two rows for `Shared`):
`` SELECT * FROM created WHERE template_module = 'disclosure' AND template_name = 'Shared' ``.

```sql
-- Divulged events: witnessed, but pointing at no contract in this store.
SELECT offset AS seq, record::tb(id) AS kind, *
FROM exercised, fetched WHERE array::len(->target) = 0
```

Empty for alice. One row for bob, the `Reveal` exercise, whose target — the `Private` contract —
he never saw.

## Transaction structure

Each `transaction` record groups one participant's slice of one transaction and holds nothing else.
Its `offset` is the sequence at which **this participant applied** the transaction, which on the
confirmation path is the verdict's sequence and not the request's. `root_hash` is §6.6's transaction
identity, the same value at every participant, and the one to join on. A participant that witnessed
nothing of a transaction stores no record for it, so counting these records counts what a participant
actually saw.

Two edge tables carry the tree, and they mean different things:

- `action` points at a **root of the pruned sub-forest** — a witnessed event whose parent this
  participant did not witness. **`index` means two different things on the two write paths, and
  decision 5 of the B2 plan is why.** On the Layer 1 and 2 path it is the action's position among
  the transaction's roots, and pruning does not renumber it. On the participant's confirmation path
  it is the position in **this participant's own applied forest**: `apply_views` reassembles the
  views that passed into a synthetic transaction, and the wire carries no transaction-wide index for
  it to recover — a `CoreAction` has core-local `parent_index` and `parent_position` only. **So two
  participants may write different indices for one action.**
- `consequence` joins two events **the participant witnessed both of**.

```sql
-- This participant's slice of each transaction: its roots and their consequences.
SELECT in.offset AS seq, index AS action_index, record::tb(out) AS root_kind,
       out.contract_id ?? out.choice_name AS root_is,
       out->consequence->created.contract_id AS consequence
FROM action
ORDER BY seq, action_index
```

Alice returns more rows than bob: bob witnessed nothing of the create of `Private`, and the
transaction the demo makes fail was rejected by both, so it left no record in either store. Both show
`Reveal` creating the `Revealed` contract. Alice's `Reveal` also has `target` and `consumes` edges to
the `Private` contract; bob's has neither, because he never held it.

```sql
-- Who asked for each transaction. Root authorization is judged against these parties.
SELECT offset AS seq, <-requested<-party.party_id AS submitters FROM transaction ORDER BY seq
```

```sql
-- How far this participant has applied each domain's ordered stream.
-- The counter holds the NEXT expected sequence, so subtract one.
SELECT domain, value - 1 AS applied_through FROM counter WHERE name = 'applied_seq'
```

Both reach the same sequence. Bob applied every message, but witnessed nothing in several of them.

## Who sees what

```sql
-- Party roles this participant recorded. It only ever stores roles on events it witnessed.
SELECT record::tb(in) AS node, in.contract_id ?? in.choice_name AS what,
       record::tb(id) AS role, out.party_id AS party
FROM signatory, observer, acted, choice_observer
ORDER BY what, role
```

Bob's store records that bob is a choice observer on `Reveal` and an observer on the `Shared`
contract. It records alice as its signatory, because a participant must know who signed a contract it
holds. Every one of those party sets came from the contract code, not from the demo.

## Reset between runs

Each participant has its own database. The server keeps everything in memory, so
`just surreal-stop` drops both, and the next `just demo-network-up` starts clean.
