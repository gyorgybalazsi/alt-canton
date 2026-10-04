# Cypher queries for the Layer 2 demo

Handy queries for exploring the graph the demo produces. Run `cargo xtask demo-layer2-up` (or `cargo xtask neo4j` +
`cargo xtask build-contracts` + `cargo run -p altcanton-execution --example demo`), then open the Neo4j browser at
**http://localhost:7474** (user `neo4j`, password `password`) and paste these.

> **Keep this current.** These queries target the event-graph schema written by
> `crates/altcanton-store/src/commit.rs` (constraints in `schema.rs`). If the node labels, relationship
> types, or properties below change, update this doc.

## Schema at a glance

**Nodes**
- `(:Created  {contract_id, template_module, template_name, offset, ...payload})` — a contract instance.
  `contract_id` is a **64-char lowercase hex SHA-256** string (content-addressed, authenticated — see
  `derive_contract_id` in `crates/altcanton-model/src/ids.rs`), not the old `"{offset}#{index}"`.
  A code ref is two properties: `template_module` holds the package (`"counter"`, `"iou"`) and
  `template_name` holds the template (`"Counter"`, `"Iou"`). The create payload is stored as
  **native Neo4j properties**, one per leaf (e.g. `amount: 100`, `tags: ["x","y"]`) — there is no
  `create_arguments` JSON blob anymore. Payloads are flat, so a *leaf* name never carries a dot.
  A property name still can, because the `Exercised` node below prefixes each one with `arg.`.
  Query such a name with backticks: `` WHERE x.`arg.to` = "bob" ``.
- `(:Exercised {choice_name, offset, ...arg-payload})` — a choice exercise. The choice argument
  is stored the same way as a Created payload, but every property is prefixed `arg.` (e.g. `` arg.to ``,
  `` arg.qty `` — illustrative names for the `arg.`-prefix scheme; the demo's actual choices use fields
  like `other`, so a real property looks like `` arg.other ``) so it can never collide with the node's
  structural properties.
- `(:Fetched   {offset})` — a fetch action.
- `(:Transaction {offset, root_hash})` — one applied transaction, as this participant saw it.
  `root_hash` is §6.6's transaction identity, the same value at every participant. **Layer 1 and
  2's own `Transaction` node carries `seed` instead**, and §19's tenth point keeps the two shapes
  apart deliberately: this node's writer never learns the submission seed. `seed` is the
  submitter-supplied seed (`Seed::ZERO` in this demo) folded into every contract id minted by the
  transaction.
  `offset` is the sequence at which **this participant applied** the transaction, which on the
  confirmation path is the verdict's sequence and not the request's. `root_hash` is the identity
  that is the same at every participant, and the one to join on.
- `(:Party {party_id})` — a party (`"alice"`, `"bob"`).

**What a payload property holds**

A leaf becomes one property, and its type maps straight onto a Neo4j type.

| Payload type | Neo4j property |
|---|---|
| `bool` | boolean |
| `i64` | integer |
| `String`, `PartyId`, `ContractId` | string |
| `Timestamp` | **datetime**, not an integer |
| `Vec<T>` | list of the above |

`Timestamp` is the one that surprises a reader. It is stored as a Neo4j temporal value, so a query
compares it with `datetime(...)` rather than with a number, and the browser renders it as a date.
The store rejects a timestamp outside the range a temporal value can hold rather than substituting
one, because a substituted value would disagree with the contract id the payload was hashed from.
`altcanton-view` rejects the whole transaction earlier, for the same reason: left to the write path
it is a store error, and a store error stops the node.

**A missing property means one of two things.** Either the field was `Option::None`, which writes no
leaf at all, or the node predates the property. An empty `Vec` is *not* absence: it writes a present
property holding an empty list. That is the distinction the old JSON encoding could not make.

Reading a structural property is different. `template_module` missing from a `Created` node is a
fault rather than a `None`, and `resolve_contract` reports it instead of returning an empty module.

**Reserved names.** Eight names never appear as payload properties, because a writer uses each one
structurally: `contract_id`, `template_module`, `template_name`, `offset`, `tmp_offset`, `tmp_idx`,
`tmp_tx`, and `_lock`. `crates/altcanton-store/src/commit.rs` holds the list.

Four of the eight are transient, and you will not see them on a committed node: `tmp_offset`,
`tmp_idx`, `tmp_tx` and `_lock`. A writer sets each one while the commit runs and removes it
before the commit ends. That is exactly why a payload field of one of those names would be
destroyed rather than merely overwritten.

**Relationships**
- `(:Party)-[:REQUESTED]->(:Transaction)` — submitters.
- `(:Transaction)-[:ACTION {index}]->(event)` — root actions of a transaction. **`index` means
  two different things on the two write paths**; see the note under "Two edge types" below.
- `(event)-[:CONSEQUENCE {index}]->(event)` — the transaction tree (parent → child).
- `(:Exercised|:Fetched)-[:TARGET]->(:Created)` — the contract acted on.
- `(:Exercised)-[:CONSUMES]->(:Created)` — archival (only for a consuming exercise).
- `(:Created)-[:SIGNATORY|:OBSERVER]->(:Party)` — contract party roles.
- `(:Exercised|:Fetched)-[:ACTED]->(:Party)`, `(:Exercised)-[:CHOICE_OBSERVER]->(:Party)` — action parties.

> **Ignore these:** the `(:Counter {name:'offset'})` node is an internal **offset allocator**, *not* the
> demo's Counter contract (contracts are `:Created` nodes with
> `template_module:'counter', template_name:'Counter'`).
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
RETURN c.contract_id AS archived, c.template_module AS module, c.template_name AS template,
       x.choice_name AS by_choice
```

## The Counter lineage (Act 1)

```cypher
// Consuming Increment: old Counter -> exercise -> successor Counter (the create consequence).
MATCH (old:Created {template_module:'counter', template_name:'Counter'})<-[:CONSUMES]-(x:Exercised)-[:CONSEQUENCE]->(new:Created)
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
RETURN x.choice_name AS choice, EXISTS { (x)-[:CONSUMES]->(c) } AS consuming, c.contract_id AS target,
       c.template_module AS module, c.template_name AS template
ORDER BY x.offset
```

```cypher
// Fetch actions (Act 2: FetchAndFlag reads the other Iou) and what was read.
MATCH (f:Fetched)-[:TARGET]->(c:Created)
RETURN c.contract_id AS fetched, c.template_module AS module, c.template_name AS template,
       c.amount AS amount
```

```cypher
// The value-dependent result: the Iou created by FetchAndFlag (amount 999 because 50 > 10).
MATCH (c:Created {template_module:'iou', template_name:'Iou'}) WHERE c.amount = 999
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

---

# Layer 3: participant stores

Everything above describes the single graph Layers 1 and 2 write. From Layer 3 (3b) there is no
single graph. Each participant owns its own database and stores only the sub-DAG its parties
witness. The demo's transactions come from real contracts: `example-contracts/disclosure-lib` defines a
`Shared` template with an observer, a `Private` one without, and a `Reveal` choice that consumes the
private contract and creates a `Revealed` one, and `example-contracts/disclosure` is the component
that serves them. The submitter runs them in WASM through the Layer 2 interpreter, so the party sets
and the content-addressed ids are the contracts' own work — and it builds its commands from those
same Rust types, so no package, template or choice name is written by hand anywhere in the demo.

Run `cargo xtask demo-layer3-up`, then browse **alice** at <http://localhost:7574> and **bob** at
<http://localhost:7575> (both `neo4j`/`password`). Set the connect URL in each browser — alice is
`neo4j://localhost:7787` and bob is `neo4j://localhost:7788`. The browser defaults to 7687, which
this demo leaves free on purpose, so that a Neo4j you already run cannot shadow it.

**You do not have to paste these.** Each browser applies this demo's stylesheet and plays its own
guide as soon as it connects. Nodes get readable captions — a contract shows its id, an exercise its
choice name, a party its name — instead of being grey circles, and every query below arrives as a
clickable block. Click one to run it, and click the star to keep it in
Favourites. The demo serves the guides from <http://localhost:8474>, so leave it running while you
browse; each container points at its own guide through `browser.post_connect_cmd`. If the demo is
not running, the browser reports that it could not fetch the guide, and the queries below still
work by hand.

Favourites themselves live in the browser's localStorage, which no server can write, and
`localhost:7574` and `localhost:7575` are separate origins with separate Favourites. The guide is
how the queries get to you; starring is how they stay.

Reapply the styling by hand with `:style http://localhost:8474/demo.grass`, and drop it with
`:style reset`. GraSS selects on labels and properties only, so an archived contract cannot be
coloured differently from an active one: archival is an incoming `CONSUMES` edge here, not a
property. Neo4j Bloom would style on more, but it needs the Enterprise image and a license, which
`cargo xtask demo-layer3-up` deliberately does not require.

> **Keep this current.** These queries target the projection written by
> `crates/altcanton-view/src/pipeline.rs`. Six of them are also the demo's guide slides, and those
> six live in `crates/altcanton-participant/examples/guide/*.cypher`. **The `.cypher` files are the
> source, and the blocks below quote them.** Edit a file, then update its block. A `//` comment line
> above a query belongs to this document alone. `crates/altcanton-participant/tests/guide_queries.rs`
> fails when a block no longer holds its file's text.

## How a participant store differs

Event nodes, party nodes, and their `TARGET`/`CONSUMES`/`CONSEQUENCE`/role edges look exactly as
documented above, and carry the same `offset` property. Four things differ:

| | Layer 1/2 store | Participant store |
|---|---|---|
| `(:Transaction)`, `[:REQUESTED]`, `[:ACTION]` | one node per committed transaction, its `ACTION` edges pointing at the transaction's real roots | one node per **applied** transaction, holding only what this participant witnessed. Its `ACTION` edges point at the roots of the pruned sub-forest, which are not always the real roots. A transaction the participant witnessed nothing of leaves no node at all |
| `(:Counter)` | `{name:'offset'}`, the offset allocator | `{name:'applied_seq'}`, holding the **next expected** sequence — so `0` means nothing applied yet |
| `[:TARGET]` / `[:CONSUMES]` | always written | written **only when this participant holds the target** |
| `_lock` | written during commit | never — the participant is the sole serial writer of its own store |

**An event node that points at no contract is correct, not corruption.** A participant witnesses an
action on a contract it is not a stakeholder of — divulgence — and it must not store a contract it
was never told about. So it keeps the event and omits the edge. In the demo, bob is a choice
observer on `Reveal`, whose target — the `Private` contract — he does not hold.

## The two views side by side

Run this in **both** browsers. The results differ, and that is the whole point.

```cypher
// Every contract this participant holds, and whether it is still active.
MATCH (c:Created)
RETURN c.contract_id AS contract, c.template_module AS module,
       c.template_name AS template,
       NOT EXISTS { (c)<-[:CONSUMES]-() } AS active,
       c{.*} AS properties
ORDER BY c.offset
```

Alice holds `Shared` archived, `Private` archived, and `Revealed` active. Bob agrees that
`Shared` is archived: he watches it, and a consuming exercise informs the target's stakeholders —
signatories and observers alike — so he sees the whole life of a contract he is a stakeholder of. He
has no `Private` at all, and that is where the two stores differ. Both hold `Revealed`: alice signs
it, and bob gets it by divulgence, because he witnessed the exercise that created it. Bob therefore
holds a contract he is not a stakeholder of, which is what divulgence means.

Contract ids are content-addressed, so they are 64 hex characters rather than names. Query by
template when you want a specific contract:
`` MATCH (c:Created {template_module:'disclosure', template_name:'Shared'}) ``.

```cypher
// Divulged events: witnessed, but pointing at no contract in this store.
MATCH (n:Exercised|Fetched) WHERE NOT EXISTS { (n)-[:TARGET]->() }
RETURN n.offset AS seq, labels(n)[0] AS kind, n{.*} AS properties
```

Empty for alice. One row for bob, the `Reveal` exercise, whose target — the `Private` contract —
he never saw.

## Transaction structure

Each `Transaction` node groups one participant's slice of one transaction and holds nothing else.
Its `offset` is the global sequence the sequencer assigned. A participant that witnessed nothing of
a transaction stores no node for it, so counting these nodes counts what a participant actually saw.

Two edge types carry the tree, and they mean different things:

- `ACTION` points at a **root of the pruned sub-forest** — a witnessed event whose parent this
  participant did not witness. **`index` means two different things on the two write paths, and
  decision 5 of the B2 plan is why.** On the Layer 1 and 2 path it is the action's preorder
  position in the *original* transaction, and pruning does not renumber it — so an `index` of 1 on
  a lone root tells you the participant is holding a nested action whose parent it never saw. On
  the participant's confirmation path it is the position in **this participant's own applied
  forest**: `apply_views` reassembles the views that passed into a synthetic transaction, and the
  wire carries no transaction-wide index for it to recover — a `CoreAction` has core-local
  `parent_index` and `parent_position` only. **So two participants may write different indices for
  one action.**
- `CONSEQUENCE` joins two events **the participant witnessed both of**.

```cypher
// This participant's slice of each transaction: its roots and their consequences.
MATCH (t:Transaction)-[a:ACTION]->(root)
OPTIONAL MATCH (root)-[c:CONSEQUENCE]->(child)
RETURN t.offset AS seq, a.index AS action_index, labels(root)[0] AS root_kind,
       coalesce(root.contract_id, root.choice_name) AS root_is,
       child.contract_id AS consequence
ORDER BY seq, action_index
```

Alice returns four rows and bob three: bob witnessed nothing of the create at seq 1, and the
transaction at seq 4 was rejected by both, so it left no node in either store. Both show `Reveal` at
seq 2 creating the `Revealed` contract. Alice's `Reveal` also has `TARGET` and `CONSUMES` edges
to the `Private` contract; bob's has neither, because he never held it.

```cypher
// Who asked for each transaction. Root authorization is judged against these parties.
MATCH (p:Party)-[:REQUESTED]->(t:Transaction)
RETURN t.offset AS seq, collect(p.party_id) AS submitters
ORDER BY seq
```

```cypher
// How far this participant has applied the ordered stream.
// The counter holds the NEXT expected sequence, so subtract one.
MATCH (c:Counter {name:'applied_seq'}) RETURN c.value - 1 AS applied_through
```

Both report 4. Bob applied every message, but witnessed nothing in three of them.

## The whole picture (visual)

```cypher
MATCH (n) WHERE NOT n:Counter
OPTIONAL MATCH (n)-[r]->(m) WHERE NOT m:Counter
RETURN n, r, m
```

Alice's graph is connected. Bob's `Reveal` reaches the `Revealed` contract through its
`CONSEQUENCE` edge but touches no target, so that pair hangs off the rest of his graph — see
"Divulged events" above.

## Reset between runs

Each participant has its own database, so clear **both**:

```cypher
MATCH (n) DETACH DELETE n
```

Or drop the containers with `cargo xtask neo4j-layer3-stop`.

## Who sees what

```cypher
// Party roles this participant recorded. It only ever stores roles on events it witnessed.
MATCH (n)-[r:SIGNATORY|OBSERVER|ACTED|CHOICE_OBSERVER]->(p:Party)
RETURN labels(n)[0] AS node, coalesce(n.contract_id, n.choice_name) AS what,
       type(r) AS role, p.party_id AS party
ORDER BY what, role
```

Bob's store records that bob is a choice observer on `Reveal` and an observer on the `Shared`
contract. It records alice as its signatory, because a participant must know who signed a contract it
holds. Every one of those party sets came from the contract code, not from the demo.
