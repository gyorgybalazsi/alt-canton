# Watching a running network

A running network reports what it does in two places. Every node writes JSON events to stderr, and every participant keeps its view of the ledger in a database of its own. This page shows how to read both, and how to see a participant's graph drawn.

## The event stream

The synchronizer and every participant write one JSON object per line to **stderr**, at `info` by default, so a run reports what each node did as well as what went wrong. **A node that says nothing did nothing.**

```text
{"level":"INFO","fields":{"message":"delivered","node":"alice-node","seq":12,"envelopes":2, ...}, ...}
{"level":"INFO","fields":{"message":"verdict","node":"alice-node","seq":13,"root_hash":"9f3c…","approve":true}, ...}
{"level":"INFO","fields":{"message":"applied","node":"alice-node","seq":13,"root_hash":"9f3c…","discarded":0}, ...}
```

| Event | Who | Meaning |
|---|---|---|
| `delivered` | participant | A sequenced message arrived |
| `verdict` | mediator, participant | A transaction was approved or rejected |
| `applied` | participant | Its views were committed to the store |
| `refused a request`, `discarded a view` | participant | A check failed; the event names it |
| `outvoted; writing a view this node rejected` | participant | The verdict approved a view this node rejected only on authorization grounds, so it writes it as its co-hosts do ([Multi-host parties](../pieces/multi-host-parties.md)) |
| `folded a topology transaction` | synchronizer, participant | A member, hosting, party key, vetting or domain parameter changed |

Every event carries a **`node` field**, so filter on it rather than on span context. A submission's `submit` span carries `node`, `act_as` and `seq`, which pairs it with its `verdict` and `applied` lines.

```sh
<run the node> 2>&1 >/dev/null | jq -c 'select(.fields.node == "alice-node")'
```

**A node never waits for whoever reads its stderr.** A background thread writes the stream from a queue of 16,384 lines, so a reader that stops draining a pipe costs events, not progress. While the queue is full, new events are dropped, and once it has room again the node writes a `WARN` `events dropped: the stderr reader fell behind`, with `dropped_total`, so a gap is never silent. A process that is killed loses what the queue still holds.

`RUST_LOG` sets the level with the usual `tracing` syntax (`RUST_LOG=info,altcanton_view=debug`). When it is unset, the default also cuts the `surrealdb` client to `warn`. A configuration error, or a participant whose subscription ended, ends a process with a plain `Error: ...` line and a non-zero exit, and a misspelled `RUST_LOG` prints `ignoring ...` and runs at the default.

The demos narrate on **stdout** and log to **stderr**, so `2>/dev/null` reads the story alone and `1>/dev/null` the events alone.

## A participant's ledger

There is no global ledger database. Each participant stores only what its own parties witnessed, so two participants hold different graphs. The demos put every database on one server, `ws://localhost:8000`, namespace `altcanton`:

| Database | Written by | Sign in as |
|---|---|---|
| `ledger` | the ledger and contracts demos (Layers 1 and 2) | `ledger` / `password` |
| `alice` | alice's participant | `alice` / `password` |
| `bob` | bob's participant (network demo) | `bob` / `password` |
| `p1`, `p2`, `p3` | the three hosts of the multi-host demo | `p1` / `password`, and so on |

Open a SurrealQL shell on one with:

```sh
docker exec -it altcanton-surreal /surreal sql --endpoint http://localhost:8000 \
  -u root -p root --ns altcanton --db alice --multi --pretty
```

`--multi` lets a query span lines; without it the shell runs each line as it arrives. Some starting points:

```sql
SELECT contract_id, template_name, array::len(<-consumes) = 0 AS active FROM created ORDER BY offset;
SELECT offset AS seq, record::tb(id) AS kind FROM exercised, fetched WHERE array::len(->target) = 0;
SELECT * FROM topology_transaction ORDER BY offset, position;
SELECT domain, value - 1 AS applied_through FROM counter WHERE name = 'applied_seq';
```

The second query lists divulged events: actions this participant witnessed on contracts it does not hold. [The ledger as a graph](../concepts/graph-store.md) describes every record and edge, and [`docs/demo-surrealql.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/demo-surrealql.md) has the full set of guide queries.

## Seeing the graph

[SurrealDB Explorer](https://github.com/gyorgybalazsi/surrealdb-explorer) is a desktop app that draws a SurrealDB database as a graph. Its **Canton view** reads the records and edges alt-canton writes. It draws one column per transaction with the event tree indented under it, `consumes` and `target` arrows, archived contracts faded, and parties in a column of their own. It can filter by party, template, offset range and text, and follow new transactions as they arrive.

The demos open it for you. `just demo-network-up` opens two windows before the scenario starts, one on alice's database and one on bob's, and each graph fills in as its participant applies transactions. Side by side they show two projections of one ledger: bob's graph has no `Private` contract, and his `Reveal` exercise points at nothing. `just demo-multidomain-up` opens alice's, `just demo-multihost-up` opens one each on `p1`, `p2` and `p3`, and `just demo-tickets-up` one each on `bank`, `organizer` and `buyer`.

`just explorer <database>` opens one by hand (`alice`, `bob`, `p1`, `p2`, `p3`, `bank`, `organizer`, `buyer`, or `ledger` for the ledger and contracts demos), and `just explorer-stop` closes them all. `DEMO_EXPLORER=0` keeps the demos from opening any. The first run installs the explorer's pinned release with `cargo install` into `.demo/`, which takes a few minutes. Each window's settings are written to `.demo/explorer/<database>/config.toml`, signing in as that database's own user, and `EXPLORER_PATH=<clone>` installs from a local clone instead.

[Surrealist](https://surrealdb.com/surrealist), SurrealDB's own browser, connects the same way and gives tables and a query editor.

## Further reading

- [`crates/altcanton-participant/src/main.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/main.rs) and [`crates/altcanton-sync/src/main.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-sync/src/main.rs), each building its own log subscriber
- [SurrealDB Explorer's Canton schema](https://github.com/gyorgybalazsi/surrealdb-explorer/blob/main/src/canton.rs)
