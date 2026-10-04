# Watching a running network

A running alt-canton network tells you what it is doing in two places: every node writes a stream
of JSON events to stderr as it works, and every participant keeps its view of the ledger in its own
Neo4j database. This page shows how to read both, so you can follow a transaction from submission
to commit and then see what each participant ended up holding.

## The event stream

The synchronizer and every participant write one JSON object per line to **stderr**. With no
configuration they log at `info`, so a run reports what each node did as well as what went wrong.
**A node that says nothing did nothing.**

A participant reports each message it receives from its synchronizer, each verdict, and each
transaction it applies. The lines look like this (fields trimmed, values illustrative):

```text
{"level":"INFO","fields":{"message":"delivered","node":"alice-node","seq":12,"sender":"alice-node","envelopes":2,"bytes":1840}, ...}
{"level":"INFO","fields":{"message":"verdict","node":"alice-node","seq":13,"root_hash":"9f3c…","approve":true}, ...}
{"level":"INFO","fields":{"message":"applied","node":"alice-node","seq":13,"root_hash":"9f3c…","discarded":0}, ...}
```

| Event | Who | Meaning |
|---|---|---|
| `subscribed` | synchronizer | A participant opened its stream |
| `delivered` | participant | A sequenced message arrived |
| `verdict` | mediator, participant | A transaction was approved or rejected |
| `applied` | participant | The transaction's views were committed to the store |
| `refused a request`, `discarded a view` | participant | A check failed; the event says which |
| `folded a topology transaction` | synchronizer, participant | A member, hosting or party key changed |

## Telling nodes apart

Every event that has a node in scope carries a **`node` field** of its own, at every level: the
participant's id (such as `alice-node`), or `synchronizer`. Filter on that field, not on span
context, because a narrow `RUST_LOG` can leave the surrounding span unrecorded.

A submission is wrapped in a `submit` span carrying `node`, `act_as` and, once the synchronizer
answers, `seq`. That `seq` is how you pair a submission with its `verdict` and `applied` lines
when several run at once.

```sh
# Follow one participant, with jq
<run the node> 2>&1 >/dev/null | jq -c 'select(.fields.node == "alice-node")'
```

## Choosing what to see

`RUST_LOG` sets the level, with the usual `tracing` syntax:

```sh
RUST_LOG=debug ...                     # everything at debug
RUST_LOG=warn ...                      # problems only
RUST_LOG=info,altcanton_view=debug ... # one component in more detail
```

When `RUST_LOG` is unset, the default also quiets the Neo4j driver's connection-pool chatter to
`warn`. Keep at least `neo4rs=warn` if you set it yourself: two of its warnings say that a store
URI's embedded credentials or path are being ignored.

Two kinds of line on stderr are not JSON. A configuration error, or a synchronizer whose mediator
stopped, ends the process with a plain `Error: ...` line. A misspelled `RUST_LOG` prints
`ignoring ...` and runs at the default.

## Demos: story and events

The demos narrate on **stdout** and send the events to **stderr**, so in a terminal the two
interleave. Split them when you want one or the other:

```sh
cargo xtask demo-layer3-up 2>/dev/null   # the story alone
cargo xtask demo-layer3-up 1>/dev/null   # the events alone
```

## Looking at a participant's ledger

There is no global ledger database. Each participant stores only what its own parties witnessed,
so two participants in one network hold different graphs. In the Layer 3 demo, open each in its
Neo4j browser (login `neo4j` / `password`):

| Participant | Browser | Connect URL |
|---|---|---|
| alice | http://localhost:7574 | `neo4j://localhost:7787` |
| bob | http://localhost:7575 | `neo4j://localhost:7788` |

Each browser loads the demo's stylesheet and plays a guide with ready-made queries as it connects.
To explore on your own, a few starting points:

```text
MATCH p=(t:Transaction)-[:ACTION|CONSEQUENCE*]->() RETURN p   // transaction trees
MATCH (c:Created) WHERE NOT (c)<-[:CONSUMES]-() RETURN c      // active contracts
MATCH (t:TopologyTransaction) RETURN t ORDER BY t.offset      // topology history
MATCH (c:Counter {name:'applied_seq'}) RETURN c.domain, c     // how far each domain is applied
```

The nodes are `Transaction`, `Created`, `Exercised`, `Fetched`, `Reassignment`,
`TopologyTransaction` and `Party`. Edges such as `ACTION`, `CONSEQUENCE`, `TARGET`, `CONSUMES`,
`SIGNATORY` and `OBSERVER` connect them, and every node carries the `domain` that ordered it.
Offsets compare only within one domain.

For a point-and-click view of the same data, with filters and the ability to exercise choices,
see the [ledger explorer](../tools/explorer.md).

## Further reading

- [crates/altcanton-participant/src/main.rs](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/main.rs)
- [crates/altcanton-sync/src/main.rs](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-sync/src/main.rs)
- [crates/altcanton-participant/src/run.rs](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/run.rs)
- [crates/altcanton-participant/examples/demo_layer3.rs](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/examples/demo_layer3.rs)
- [CLAUDE.md](https://github.com/gyorgybalazsi/alt-canton/blob/main/CLAUDE.md), the logging notes under "Working in this repo"
