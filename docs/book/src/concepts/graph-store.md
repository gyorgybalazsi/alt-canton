# The ledger as a graph

This page describes how alt-canton stores the ledger in Neo4j: the node labels, relationship types and properties that the store writes, how each participant keeps only its own projection in a database of its own, and how per-domain watermarks and offsets work. It closes with Cypher queries you can paste into the Neo4j browser.

## Why a graph

A Canton ledger is a graph already. Contracts are created by one transaction and used or archived by later ones, each transaction is a tree of actions, and the happens-before order between transactions is induced by those links. alt-canton writes that structure directly as nodes and relationships rather than encoding it into tables.

Two structures live in the same graph (Layer 1 spec, section 4):

- the **within-transaction tree**, carried by `ACTION` and `CONSEQUENCE` edges;
- the **cross-transaction causal DAG**, induced by `TARGET` and `CONSUMES` edges that point from an action to a contract some earlier transaction created.

No happens-before edge is stored. Causality is computed by reachability: an exercise points at a `Created` node, which hangs under the transaction that created it. `docs/theory/ledger-model-foundations.md` (section 0) explains why this normalized event graph presents the same order as the causality graph in Digital Asset's ledger-model theory.

## Nodes

The single-graph store of Layers 1 and 2 and the per-participant stores of Layer 3 write the same event shapes.

| Label | Key properties | Meaning |
|---|---|---|
| `Created` | `contract_id`, `template_module`, `template_name`, `domain`, `offset`, then one property per payload leaf | A contract. The node **is** the contract; it never changes after the write, apart from the reassignment fields below. |
| `Exercised` | `choice_name`, `offset`, then `arg.<field>` per choice-argument leaf | An exercise action. |
| `Fetched` | `offset` | A fetch action. |
| `Transaction` | `domain`, `offset`, and either `seed` or `root_hash` plus signature evidence | One transaction, or one participant's slice of it. |
| `Party` | `party_id` | A party, shared by every edge that names it. |
| `Counter` | `name`, `value`, and for a participant `domain`, `last_signature` | Bookkeeping, not ledger data. |
| `Reassignment` | `domain`, `offset`, `kind` (`unassign` or `assign`), `source`, `target`, `counter`, ... | A contract moving between domains (piece 2c). |
| `TopologyTransaction` | `domain`, `offset`, `position`, `op`, `mapping`, ... | An accepted topology transaction (piece 3). |

A few property details are worth knowing before you query:

- **`contract_id` is a 64-character lowercase hex SHA-256**, content-addressed (see [The Canton ledger model](ledger-model.md)). Query contracts by template rather than by id: `MATCH (c:Created {template_module:'counter', template_name:'Counter'})`.
- **Payloads are native properties.** A leaf `amount: 100` becomes the integer property `amount`. A `Timestamp` becomes a Neo4j `datetime`, so compare it with `datetime(...)`. An `Option` that is `None` writes no property; an empty `Vec` writes an empty list.
- **An exercise's argument keys carry an `arg.` prefix**, so they need backticks in Cypher: ``WHERE x.`arg.to` = 'bob'``.
- **There is no `consuming` property.** An exercise is consuming exactly when it has a `CONSUMES` edge. Edges, not properties, carry links (Layer 1 spec, section 5).
- **Reserved names.** Because payload fields share the node with structural properties, a payload field may never use one of these names: `contract_id`, `template_module`, `template_name`, `offset`, `domain`, `tmp_offset`, `tmp_idx`, `tmp_tx`, `_lock`, `reassignment_counter` and `reassigned_to`. A contract using one is rejected before anything is written. The `tmp_*` and `_lock` properties exist only while a write runs and are removed before it commits, so you never see them.

## Relationships

| Type | From, to | Meaning |
|---|---|---|
| `ACTION {index}` | `Transaction` to event | A root action of the transaction (or of a participant's pruned slice). |
| `CONSEQUENCE {index}` | `Exercised` to event | A child action produced by an exercise. `index` is the child's position. |
| `TARGET` | `Exercised` or `Fetched` to `Created` | The contract acted on. |
| `CONSUMES` | `Exercised` to `Created` | Archival by a consuming exercise. |
| `REQUESTED` | `Party` to `Transaction` or `Reassignment` | A submitter. |
| `SIGNATORY`, `OBSERVER` | `Created` to `Party` | The contract's stakeholders. |
| `ACTED` | `Exercised` or `Fetched` to `Party` | The actors. |
| `CHOICE_OBSERVER` | `Exercised` to `Party` | A choice observer. |
| `UNASSIGNS`, `ASSIGNS` | `Reassignment` to `Created` | The contract a reassignment moves. |
| `HOSTS`, `KEYS` | `TopologyTransaction` to `Party` | A hosting or party-key mapping. |

Party sets are stored as edges, not as string lists, so "every contract where P is a stakeholder" is a traversal.

```text
(:Party {alice})-[:REQUESTED]->(:Transaction)
                                    |
                                 [:ACTION {index:0}]
                                    v
     (:Party {alice})<-[:ACTED]-(:Exercised {choice_name:'Increment'})
                                    |        |
                     [:TARGET] and [:CONSUMES]   [:CONSEQUENCE {index:0}]
                                    v        v
          (:Created {count:4})          (:Created {count:5})-[:SIGNATORY]->(:Party {alice})
```

**An active contract is a `Created` node with no incoming `CONSUMES` edge.** That single rule is the whole contract lifecycle: the node appears when the contract is created, and an edge appears when it is archived.

## Layer 1: one graph, one commit

Layers 1 and 2 write one shared graph, and that mode still exists for local use and tests. A transaction is validated against a snapshot of the contracts it references, then written as one atomic Neo4j transaction:

1. Increment the `Counter {name:'offset'}` allocator to assign the transaction's `offset`.
2. Create the `Transaction {domain:'local', offset, seed}` node and its `REQUESTED` edges.
3. Create each action node in preorder, with its payload properties and party edges.
4. Wire `ACTION` and `CONSEQUENCE` edges from the preorder walk.
5. Remove the transient `tmp_offset`, `tmp_idx` and `_lock` markers.

When it links a `TARGET` or `CONSUMES` edge, the commit sets `_lock` on the target `Created` node, which takes a write lock, and creates the edge only if the contract has no incoming `CONSUMES`. Two concurrent commits that consume the same contract therefore serialize, and the loser rolls back. This works on Neo4j Community Edition, which has no relationship-uniqueness constraints (Layer 1 spec, section 9).

The store installs node uniqueness constraints only:

```cypher
CREATE CONSTRAINT contract_id_unique IF NOT EXISTS
  FOR (c:Created) REQUIRE c.contract_id IS UNIQUE;
CREATE CONSTRAINT tx_domain_offset_unique IF NOT EXISTS
  FOR (t:Transaction) REQUIRE (t.domain, t.offset) IS UNIQUE;
CREATE CONSTRAINT party_id_unique IF NOT EXISTS
  FOR (p:Party) REQUIRE p.party_id IS UNIQUE;
CREATE CONSTRAINT topology_domain_offset_position_unique IF NOT EXISTS
  FOR (t:TopologyTransaction) REQUIRE (t.domain, t.offset, t.position) IS UNIQUE;
```

## Layer 3: one database per participant

From Layer 3 there is **no single authoritative graph**. Each participant process owns its own Neo4j database, and it stores only the sub-DAG its hosted parties witness, which is their projection of the ledger. The global ledger is the union of those projections, and no process holds it. The projection theorem in [The Canton ledger model](ledger-model.md) is what makes the union consistent.

The participant writes the same event shapes, with these differences:

| | Layer 1 store | Participant store |
|---|---|---|
| `Transaction` node | One per committed transaction, carrying `seed` | One per **applied** transaction, holding only the witnessed actions. On the confirmation path it carries `root_hash`, `request_signature`, `party_signers` and `party_signatures` instead of a seed. A transaction the participant witnessed nothing of leaves no node. |
| `ACTION` edges | Point at the real roots; `index` is the root's position | Point at the roots of the **pruned** sub-forest: a witnessed action whose parent was not witnessed. |
| `TARGET`, `CONSUMES` | Always written | Written only when this participant holds the target. |
| `Counter` | `{name:'offset'}`, an allocator | `{name:'applied_seq', domain}`, a watermark per domain |
| `_lock` | Used during commit | Never: one process is the sole serial writer of its store |

**An event node with no `TARGET` is correct, not corruption.** A participant can witness an exercise on a contract it does not hold (divulgence through an ancestor, or being a choice observer). It must not invent a contract it was never shown, so it keeps the event and omits the edge.

Do not compare `ACTION.index` across stores. A participant reassembles the views it accepted into a transaction of its own, and the index is a position in that reassembled forest, so two participants may write different indices for one action.

## Domains, offsets and watermarks

A participant can read several ordering authorities, called **domains**, each configured by a `--domain` block (a command line with none reads the one domain `default`). Every domain numbers its sequences from 0, so offsets are only meaningful within one domain:

- `Transaction` and `Created` nodes carry `domain`, and the uniqueness constraint is on the pair `(domain, offset)`. Layer 1 writes the domain `local`.
- A transaction's `offset` in a participant store is the sequence at which **this participant applied** it. On the confirmation path that is the verdict's sequence, not the request's. Join stores on `root_hash`, which is the same everywhere, rather than on `offset`.
- The watermark is `Counter {name:'applied_seq', domain:$d}`. Its `value` holds the **next expected** sequence, so `0` means nothing is applied yet and the last applied sequence is `value - 1`. `last_signature` beside it records the Solana transaction that ordered the last sequence, for a chain-backed domain's reader to resume from.
- A sequence at or below the watermark is skipped. A sequence that leaves a gap stops the node, because delivery is live-only and the missing messages cannot be recovered.

A store written before per-domain watermarks existed holds a counter with no `domain`. A participant refuses to start on such a store rather than guess which domain it counted; point it at a fresh database.

**Reassignment** moves a contract between domains. The unassignment writes `reassigned_to` and `reassignment_counter` on the `Created` node, which puts the contract in transit (not active anywhere). The assignment sets `domain` to the target, bumps the counter and removes `reassigned_to`. A `Created` node's `domain` therefore names where the contract **sits now**, not where it was created.

## Example queries

All of these run against a participant store from `cargo xtask demo-layer3-up` (browse alice at http://localhost:7574 and bob at http://localhost:7575, user `neo4j`, password `password`). Most also run against a Layer 1 store.

Active contracts, with their payload:

```cypher
MATCH (c:Created)
WHERE NOT EXISTS { (c)<-[:CONSUMES]-() } AND c.reassigned_to IS NULL
RETURN c.domain AS domain, c.template_module AS module, c.template_name AS template,
       c{.*} AS properties
ORDER BY domain, c.offset
```

A contract lineage: what a consuming exercise archived and what it created in its place.

```cypher
MATCH (old:Created)<-[:CONSUMES]-(x:Exercised)-[:CONSEQUENCE]->(new:Created)
RETURN old.contract_id AS archived, x.choice_name AS choice, new.contract_id AS successor
```

Each transaction's slice in this store, root by root:

```cypher
MATCH (t:Transaction)-[a:ACTION]->(root)
OPTIONAL MATCH (root)-[:CONSEQUENCE]->(child)
RETURN t.domain AS domain, t.offset AS seq, a.index AS action_index,
       labels(root)[0] AS root_kind, child.contract_id AS consequence
ORDER BY domain, seq, action_index
```

Divulged events, witnessed but pointing at no contract held here:

```cypher
MATCH (n:Exercised|Fetched) WHERE NOT EXISTS { (n)-[:TARGET]->() }
RETURN n.offset AS seq, labels(n)[0] AS kind, n{.*} AS properties
```

Causality by reachability: the transactions whose contracts a given transaction used.

```cypher
MATCH (t:Transaction {domain:'default', offset:$seq})-[:ACTION]->()-[:CONSEQUENCE*0..]->(e)
MATCH (e)-[:TARGET]->(c:Created)<-[:CONSEQUENCE*0..]-()<-[:ACTION]-(earlier:Transaction)
RETURN DISTINCT earlier.domain AS domain, earlier.offset AS seq
```

Every contract where a party is a stakeholder:

```cypher
MATCH (c:Created)-[r:SIGNATORY|OBSERVER]->(:Party {party_id:$party})
RETURN c.contract_id AS contract, type(r) AS role, c.template_name AS template
```

How far this participant has applied each domain's stream:

```cypher
MATCH (c:Counter {name:'applied_seq'})
RETURN c.domain AS domain, c.value - 1 AS applied_through, c.last_signature AS cursor
```

To start over, clear the database (`MATCH (n) DETACH DELETE n`) or stop the demo's containers with `cargo xtask neo4j-layer3-stop`. Each participant has its own database, so clear each one.

## Further reading

- [Layer 1 design spec, sections 4, 5 and 9](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md)
- [Layer 3 per-participant views design (3b)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-14-altcanton-layer3-3b-per-participant-views-design.md)
- [Plural ordering authority design (2a)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-26-altcanton-2a-plural-ordering-authority-design.md)
- [Reassignment design (2c)](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-2c-reassignment-design.md)
- [Ledger-model foundations, section 0](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/theory/ledger-model-foundations.md)
- [Demo Cypher queries](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/demo-cypher.md)
- [`crates/altcanton-store/src/commit.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-store/src/commit.rs)
- [`crates/altcanton-store/src/schema.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-store/src/schema.rs)
- [`crates/altcanton-store/src/reads.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-store/src/reads.rs)
- [`crates/altcanton-view/src/store.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-view/src/store.rs)
- [`crates/altcanton-view/src/pipeline.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-view/src/pipeline.rs)
- [`crates/altcanton-view/src/reassign.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-view/src/reassign.rs)
