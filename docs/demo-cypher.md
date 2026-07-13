# Cypher queries for the Layer 2 demo

Handy queries for exploring the graph the demo produces. Run `just demo-layer2-up` (or `just neo4j` +
`just build-contracts` + `cargo run -p altcanton-execution --example demo`), then open the Neo4j browser at
**http://localhost:7474** (user `neo4j`, password `password`) and paste these.

> **Keep this current.** These queries target the event-graph schema written by
> `crates/altcanton-store/src/commit.rs` (constraints in `schema.rs`). If the node labels, relationship
> types, or properties below change, update this doc.

## Schema at a glance

**Nodes**
- `(:Created  {contract_id, template_name, offset, ...payload})` — a contract instance.
  `contract_id` is a **64-char lowercase hex SHA-256** string (content-addressed, authenticated — see
  `derive_contract_id` in `crates/altcanton-model/src/ids.rs`), not the old `"{offset}#{index}"`.
  `template_name` holds the code ref (`"counter#Counter"`, `"iou#Iou"`). The create payload is stored as
  **native Neo4j properties**, one per field-map leaf, using dotted paths for nested records (e.g.
  `amount: 100`, `meta.ref: "x"`, `tags: ["x","y"]`) — there is no `create_arguments` JSON blob anymore.
  Query dotted names with backticks: `` WHERE c.`meta.ref` = "x" ``.
- `(:Exercised {choice_name, consuming, offset, ...arg-payload})` — a choice exercise. The choice argument
  is stored the same way as a Created payload, but every property is prefixed `arg.` (e.g. `` arg.to ``,
  `` arg.qty `` — illustrative names for the `arg.`-prefix scheme; the demo's actual choices use fields
  like `other`, so a real property looks like `` arg.other ``) so it can never collide with the node's
  structural properties.
- `(:Fetched   {offset})` — a fetch action.
- `(:Transaction {offset, seed})` — one committed transaction. `seed` is the submitter-supplied seed
  (`Seed::ZERO` in this demo) folded into every contract id minted by the transaction.
- `(:Party {party_id})` — a party (`"alice"`, `"bob"`).

**Relationships**
- `(:Party)-[:REQUESTED]->(:Transaction)` — submitters.
- `(:Transaction)-[:ACTION {index}]->(event)` — root actions of a transaction.
- `(event)-[:CONSEQUENCE {index}]->(event)` — the transaction tree (parent → child).
- `(:Exercised|:Fetched)-[:TARGET]->(:Created)` — the contract acted on.
- `(:Exercised)-[:CONSUMES]->(:Created)` — archival (only for a consuming exercise).
- `(:Created)-[:SIGNATORY|:OBSERVER]->(:Party)` — contract party roles.
- `(:Exercised|:Fetched)-[:ACTED]->(:Party)`, `(:Exercised)-[:CHOICE_OBSERVER]->(:Party)` — action parties.

> **Ignore these:** the `(:Counter {name:'offset'})` node is an internal **offset allocator**, *not* the
> demo's Counter contract (contracts are `:Created` nodes with `template_name:'counter#Counter'`).
> `:Created`/`:Exercised`/`:Fetched` also carry internal `tmp_offset`, `tmp_idx`, and `_lock` properties —
> implementation scratch; ignore them.

## The whole picture (visual)

```cypher
// Everything except the internal offset allocator — best viewed in the graph tab.
MATCH (n) WHERE NOT n:Counter
OPTIONAL MATCH (n)-[r]->(m) WHERE NOT m:Counter
RETURN n, r, m
```

## Contracts

```cypher
// All contracts, newest last. `c{.*}` spreads every native property (id/template/offset + payload).
MATCH (c:Created)
RETURN c{.*}
ORDER BY c.offset
```

```cypher
// ACTIVE contracts (never consumed) — the current ledger state.
MATCH (c:Created) WHERE NOT (c)<-[:CONSUMES]-()
RETURN c{.*}
ORDER BY c.offset
```

```cypher
// ARCHIVED contracts and the exercise that consumed each.
MATCH (x:Exercised)-[:CONSUMES]->(c:Created)
RETURN c.contract_id AS archived, c.template_name AS template, x.choice_name AS by_choice
```

## The Counter lineage (Act 1)

```cypher
// Consuming Increment: old Counter -> exercise -> successor Counter (the create consequence).
MATCH (old:Created {template_name:'counter#Counter'})<-[:CONSUMES]-(x:Exercised)-[:CONSEQUENCE]->(new:Created)
RETURN old.count AS before, x.choice_name AS choice, new.count AS after
```

## Transactions and their trees

```cypher
// Submitters of each transaction.
MATCH (p:Party)-[:REQUESTED]->(t:Transaction)
RETURN t.offset AS tx, collect(p.party_id) AS submitters
ORDER BY t.offset
```

```cypher
// Full tree of every transaction (roots + nested consequences), ordered — view in the graph tab.
MATCH p=(t:Transaction)-[:ACTION]->()-[:CONSEQUENCE*0..]->()
RETURN p
```

```cypher
// Flat action list per transaction with tree position.
MATCH (t:Transaction)-[a:ACTION]->(root)
OPTIONAL MATCH (root)-[c:CONSEQUENCE*]->(child)
RETURN t.offset AS tx, labels(root) AS root_kind, a.index AS root_idx, child
ORDER BY t.offset, a.index
```

## Exercises and fetches

```cypher
// Every exercise: what it targeted and whether it archived it.
MATCH (x:Exercised)-[:TARGET]->(c:Created)
RETURN x.choice_name AS choice, x.consuming AS consuming, c.contract_id AS target, c.template_name AS template
ORDER BY x.offset
```

```cypher
// Fetch actions (Act 2: FetchAndFlag reads the other Iou) and what was read.
MATCH (f:Fetched)-[:TARGET]->(c:Created)
RETURN c.contract_id AS fetched, c.template_name AS template, c.amount AS amount
```

```cypher
// The value-dependent result: the Iou created by FetchAndFlag (amount 999 because 50 > 10).
MATCH (c:Created {template_name:'iou#Iou'}) WHERE c.amount = 999
RETURN c.contract_id AS id, c.amount AS amount
```

## Authorization / disclosure (party roles)

```cypher
// Signatories and observers of every contract.
MATCH (c:Created)-[r:SIGNATORY|OBSERVER]->(p:Party)
RETURN c.contract_id AS contract, type(r) AS role, p.party_id AS party
ORDER BY c.offset
```

```cypher
// Controllers (ACTED) and choice-observers of every exercise.
MATCH (x:Exercised)-[r:ACTED|CHOICE_OBSERVER]->(p:Party)
RETURN x.choice_name AS choice, type(r) AS role, p.party_id AS party
```

## Sanity / counts

```cypher
MATCH (n) WHERE NOT n:Counter
RETURN labels(n)[0] AS node, count(*) AS n
ORDER BY node
```

## Reset between experiments

The ledger is append-only, so re-running the demo mints fresh contracts each time. To start clean
(wipes everything, including the offset allocator — `bootstrap` re-creates what it needs on next run):

```cypher
MATCH (n) DETACH DELETE n
```
