# Architecture overview

alt-canton re-implements the Canton ledger model in Rust, in three layers built one on top of the
other: a core ledger with a Neo4j graph store, a WASM execution boundary for contracts, and a
multi-participant network of independent processes talking gRPC. Later pieces add a confirmation
protocol with a mediator, several ordering domains, a topology ledger, order-time conflict
detection, keys and signatures, and an optional Solana chain as the ordering authority. No process
holds the whole ledger: each participant stores only its own parties' projection of it.

## The three layers

The project was built bottom up, and each layer kept the rules of the one below it rather than
redefining them.

| Layer | What it answers |
|---|---|
| 1. Core ledger and graph store | Is transaction T a legal extension of the committed state? Consistency, authorization and projection, then a commit into Neo4j. |
| 2. WASM execution | What transaction do these commands produce? Contracts are Rust compiled to WASM components and run under Wasmtime. The host checks everything a guest hands back, because a guest is untrusted code. |
| 3. Multi-participant synchronization | How do independent participants, each seeing only part of a transaction, agree on one outcome? |

The [code map](crates.md) says which crate implements each layer.

Layer 3 itself came in four sub-projects:

- **3a** stood up the processes and the transport: a synchronizer with a total-ordered broadcast
  sequencer, and participants that subscribe to it.
- **3b** gave each participant a persistent partial view: its own Neo4j store holding its parties'
  projection, validated under Layer 1 rules and applied in sequence order.
- **3c** gave a participant a gRPC submission service, so a client can send it commands that it
  interprets against its own store.
- **3d** added the confirmation protocol and the mediator, which turn local accept-or-reject
  decisions into one global verdict.

Layers 1 and 2 assumed one shared graph. Read their documents with that in mind: from 3a on, no
single authoritative graph exists.

## The later pieces

After 3d the work continued as numbered pieces, each with its own design document.

| Piece | What it adds |
|---|---|
| Verdict privacy | The mediator addresses each verdict to the participants that took part, and narrows each copy to the views that participant holds. |
| Solana ordering | A Solana program can assign every sequence, with a relay that stores batches and a reader that follows the chain. |
| 2a | A participant reads several ordering authorities (domains), each numbering its own sequences from 0. |
| 2c | Reassignment: a contract moves from one domain to another through an unassignment and an assignment. |
| 3 (topology ledger) | Each domain's party-to-participant map and member keys come from topology transactions that the domain orders. |
| 4 | Order-time conflicts: a request declares one nullifier per contract it consumes, and the ordering authority refuses a second request on a contract already in flight. |
| 5 | Keys and signatures: requests, responses, verdicts and topology transactions are signed, and an external party can keep its key in a wallet outside every participant. |

## The processes

Every binary is an independent OS process. The transport is gRPC over plaintext localhost, with no
TLS, authentication or service discovery: the focus is the ledger model, not a production network.

| Binary | Crate | Role |
|---|---|---|
| `altcanton-participant` | `altcanton-participant` | A participant node. It owns one Neo4j database, serves the `Submission` gRPC service to clients when given `--listen`, and runs the apply loop over one stream per domain. |
| `altcanton-sync` | `altcanton-sync` | The synchronizer for one domain. It runs the sequencer and the mediator in one process, and also serves the `TopologyAdmin` service. Under Solana ordering it runs the relay instead of the in-memory sequencer. |
| `altcanton-topology` | `altcanton-sync` | An admin client. It orders one topology transaction (a member, a hosting, or a party key) through a running synchronizer. |
| `altcanton-wallet` | `altcanton-participant` | An external party's wallet. It reviews what `Prepare` returns, recomputes the root hash, signs it with the party's own key, and sends it to `Execute`. |

**The synchronizer is two services in one binary.** The sequencer assigns sequences and fans out
envelopes. The mediator subscribes to the sequencer like any other member, under a reserved
recipient name (configured with `--mediator`), and orders its verdicts back through it. 3d chose
one process because separate processes would buy isolation that nothing could use without keys
([3d §10][3d]).

**A domain is one synchronizer.** A participant configured with several `--domain` blocks reads
one stream per domain. A command line with no `--domain` runs the single domain `default`. Every
`SequencedMessage` carries the domain that ordered it, and a stream delivering another domain's
stamp stops the node.

## How the processes connect

The diagram shows one domain under gRPC ordering, with two participants.

```text
   client (gRPC)                                           external party
       |                                                   altcanton-wallet
       | SubmitCommands / Prepare / Execute / Reassign           |
       v                                                         | Prepare, Execute
 +--------------------------+                                    |
 |  altcanton-participant   |<-----------------------------------+
 |  "alice's node"          |
 |  Submission service      |       Submit (one batch of addressed envelopes)
 |  apply loop              |-------------------------------------------+
 |  interpreter (wasmtime)  |<----------------------------------+       |
 +------------+-------------+   Subscribe (stream of            |       |
              |                 SequencedMessage)               |       v
              | Bolt                                   +--------+-------------------+
              v                                        |  altcanton-sync            |
     +-----------------+                               |  +-----------+  verdicts   |
     |  Neo4j (alice)  |                               |  | sequencer |<--------+   |
     +-----------------+                               |  +-----+-----+         |   |
                                                       |        | subscribe     |   |
 +--------------------------+     Subscribe            |  +-----v-----+         |   |
 |  altcanton-participant   |<-------------------------|  | mediator  |---------+   |
 |  "bob's node"            |------------------------->|  +-----------+             |
 +------------+-------------+     Submit (responses)   |  TopologyAdmin service     |
              | Bolt                                   +-------------^--------------+
              v                                                      |
     +-----------------+                                  altcanton-topology (admin)
     |  Neo4j (bob)    |
     +-----------------+
```

Three things travel through the sequencer, and nothing else connects participants to each other:

1. A **confirmation request**: one batch holding an informee tree addressed to the mediator and one
   view envelope per recipient participant.
2. **Confirmation responses**: each participant that hosts a confirming party sends one batch to
   the mediator, through the sequencer.
3. **Verdicts and settlement notices**: the mediator orders them like any other submit.

**Every subscriber receives every sequence, carrying only its own envelopes.** A participant
addressed nothing in a sequence receives the message with an empty envelope list. That keeps the
apply loop's watermark gap check meaningful, at the cost that every subscriber learns how many
transactions the network carries ([3d §7.1][3d]).

### Under Solana ordering

With `--ordering solana`, a Solana program assigns the sequences instead of the in-memory
sequencer. The synchronizer process then runs the relay service, which writes each batch to disk
before it signs a receipt and later serves each member its own leaf of the batch. Participants and
the mediator read the order from the chain itself, so a node verifies the order rather than
believing the process that delivers payloads. The `Orderer` trait in `altcanton-chain` hides the
difference from the rest of the code: both the gRPC client and `SolanaOrderer` implement it. See
the [Solana ordering design][solana].

## Storage topology

**Each participant process owns its own Neo4j database.** It stores only the sub-DAG its hosted
parties witness, which is its parties' projection of the ledger. The global ledger is the union of
those projections, and no process holds it. The 3a design calls this the central consequence of
running real Canton topology: the graph bet ("materialize the DAG, answer causality by
reachability") now applies per participant ([3a §1][3a]).

```text
          global ledger (virtual: the union, held by nobody)
     +----------------------------------------------------------+
     |                                                          |
     |   alice's projection           bob's projection          |
     |   +---------------+            +---------------+         |
     |   | T1  T2  T4    |            | T2  T3  T4    |         |
     |   +---------------+            +---------------+         |
     |    Neo4j (alice)                Neo4j (bob)              |
     +----------------------------------------------------------+
```

**The graph is the ledger's causal structure made explicit.** A transaction is a `Transaction`
node, a contract is a `Created` node, and edges record what each action did: an exercise `TARGET`s
a contract and a consuming one `CONSUMES` it, which is how an archived contract is recognised (it
has an incoming `CONSUMES` edge). Layer 1 and Layer 3 write the same shapes, so a participant's
projection reads like a small Layer 1 ledger.

**A store is per domain inside.** Each ordering authority numbers its sequences from 0, so a
participant keeps one applied-sequence watermark per domain, and a transaction is identified by
its domain and offset together. Offsets compare only within one domain. The store also keeps every
accepted topology transaction, so a restarted participant can rebuild who hosts which party.

**In-flight state is in memory.** Pending requests and contract locks live in the participant
process, keyed by root hash, and the mediator's aggregations live in the synchronizer process.
Delivery is live-only, so a restart loses what was in flight, and 3d argues that persisting it
would buy nothing until durable catch-up exists ([3d §11][3d]).

## Further reading

- [Code map](crates.md): which crate implements each part of the system.
- [Life of a transaction](transaction-lifecycle.md): one command from submission to commit.
- [Hashes, views and the wire](hashing.md): the view tree, its hashes and the protobuf codec.
- [3a design: node and transport skeleton][3a]
- [3b design: per-participant views][3b]
- [3c design: the submission service][3c]
- [3d design: confirmation and the mediator][3d]
- [Solana ordering design][solana]
- [`CLAUDE.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/CLAUDE.md), the repository's own orientation notes.

[3a]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-14-altcanton-layer3-node-transport-skeleton-design.md
[3b]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-14-altcanton-layer3-3b-per-participant-views-design.md
[3c]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-23-altcanton-3c-submission-service-design.md
[3d]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md
[solana]: https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md
