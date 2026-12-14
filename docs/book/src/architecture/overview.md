# Architecture overview

alt-canton was built in three layers, each keeping the rules of the one below: a core ledger with a graph store, a WASM boundary for contracts, and a network of separate processes over gRPC. Numbered pieces then added several synchronizers, reassignment, a topology ledger, order-time conflicts, signatures, Solana ordering, and parties hosted by several participants. Later work added a router that moves a transaction's inputs between synchronizers, package vetting through the topology, a ledger time for contracts, interfaces, explicit disclosure, runtime party and package management, authentication, pruning and the first stages of upgrading and crypto agility. No process holds the whole ledger.

## The three layers

| Layer | The question it answers |
|---|---|
| 1. Core ledger and graph store | Is this transaction a legal extension of the committed state? Consistency, authorization and projection, then a commit to SurrealDB |
| 2. WASM execution | What transaction do these commands produce? The host checks everything a guest returns, since a guest is untrusted code |
| 3. Synchronization | How do participants that each see part of a transaction agree on one outcome? |

Layer 3 came in four steps: **3a** the processes and a total-order sequencer; **3b** a store per participant, holding its parties' projection; **3c** a gRPC submission service; and **3d** Canton's confirmation protocol, with a mediator that turns local judgements into one verdict. Layers 1 and 2 assumed one shared graph; from 3a on there is none.

## The processes

Every binary is its own OS process. The transport is gRPC, plaintext by default. With `--tls-cert` and `--tls-key`, a participant's or a synchronizer's listener serves TLS 1.3, and a client dials it with an `https://` URL and the CA that signed its certificate (`--synchronizer-ca`, `--relay-ca`, or the tools' `--ca`). `--tls-client-ca` asks for a client certificate too: on every call to a participant, and only for the `TopologyAdmin` call on a synchronizer, whose sequencer and relay take none. With `--auth`, every call to a participant carries a JWT naming a user, whose rights decide which parties it may act or read as, and a synchronizer's `TopologyAdmin` admits only its `--admin-user`s ([Authentication and authorization](../pieces/authentication.md)).

| Binary | Role |
|---|---|
| `altcanton-participant` | A participant. It owns one SurrealDB database, serves the Ledger API services (submission, reads and pruning, and user management under `--auth`) on `--listen` and party and package management on `--admin-listen`, routes each transaction to one synchronizer, and applies one stream per synchronizer |
| `altcanton-sync` | The node that runs one synchronizer: sequencer and mediator in one process, plus the `TopologyAdmin` service. Under Solana ordering it runs the relay instead of the sequencer |
| `altcanton-topology` | An admin client that orders one topology transaction through a synchronizer, rebuilding a source bundle before it orders a vetting |
| `altcanton-parties`, `altcanton-packages`, `altcanton-prune` | Admin clients for a participant: allocate and list parties, upload and vet packages, prune history (`just parties`, `just packages`, `just prune`) |
| `altcanton-wallet` | An external party's wallet: it checks what `Prepare` returns, signs the root hash with the party's key, and calls `Execute` |
| `altcanton-bundle` | An operator's tool, not a node: it packs a guest's source into a bundle and rebuilds it to a package id |

**The synchronizer is two services in one binary.** The sequencer assigns sequences, stamps each with a record time from its clock, and fans out envelopes. The mediator subscribes to it like any member, under its configured name, and orders its verdicts back through it.

```text
 client (gRPC)                                              external party
     | SubmitCommands / Prepare / Execute / Reassign       (altcanton-wallet)
     v                                                            |
 +-----------------------+                                        |
 | altcanton-participant |<---------------------------------------+
 | alice                 |---- Submit: one batch of envelopes ----------+
 | Submission, apply loop|<--- Subscribe: SequencedMessage stream --+   |
 | interpreter (wasmtime)|                                          |   v
 +-----------+-----------+                              +-----------+-----------------+
             | ws                                       | altcanton-sync              |
             v                                          |  sequencer <---- verdicts --|
  SurrealDB, database alice                             |     | subscribe             |
                                                        |  mediator ------------------|
 +-----------------------+    Subscribe / Submit        |  TopologyAdmin <--- altcanton-topology
 | altcanton-participant |<---------------------------->|                             |
 | bob                   |                              +-----------------------------+
 +-----------+-----------+
             | ws
             v
  SurrealDB, database bob
```

Three things travel through the sequencer, and nothing else connects participants:

1. a **confirmation request**: one batch holding an informee tree for the mediator and a view envelope for each recipient;
2. **confirmation responses**, from each participant hosting a confirming party with permission to confirm; the mediator settles a party once its threshold of hosts agree;
3. **verdicts and settlement notices**, which the mediator orders like any other submit.

**Every subscriber receives every sequence**, with only its own envelopes, possibly none. That keeps each participant's gap check meaningful, at the cost that every subscriber learns how many transactions the network carries.

Under `--ordering solana`, a Solana program assigns the sequences and the synchronizer runs a relay that stores batches. Participants and the mediator read the order from the chain itself. The `Orderer` trait hides the difference from the rest of the code; see [Ordering on Solana](../pieces/solana-ordering.md).

## Storage

**Each participant owns its own database**, holding only the sub-graph its parties witness. The global ledger is the union of these projections, held by nobody.

```text
        global ledger (the union, held by nobody)
   +-----------------------------------------------+
   |   alice's projection        bob's projection  |
   |   +--------------+          +--------------+  |
   |   | T1  T2  T4   |          | T2  T3  T4   |  |
   |   +--------------+          +--------------+  |
   |    database alice            database bob     |
   +-----------------------------------------------+
```

Layer 1 and Layer 3 write the same record and edge shapes, so a participant's projection reads like a small Layer 1 ledger ([The ledger as a graph](../concepts/graph-store.md)). A store is per synchronizer inside: one watermark per synchronizer, and every transaction keyed by its synchronizer and offset. It also keeps every accepted topology transaction, so a restarted participant rebuilds who hosts whom from its own store.

**In-flight state is in memory.** Pending requests and contract locks live in the participant, keyed by root hash, and the mediator's aggregations in the synchronizer. Delivery is live-only, so a restart loses what was in flight; on a gRPC synchronizer the [order-time locks](../pieces/order-time-conflicts.md) live in the sequencer, and on Solana on the chain.

## Further reading

- [Code map](crates.md): which crate implements what
- [Life of a transaction](transaction-lifecycle.md)
- Designs: [3a](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-14-altcanton-layer3-node-transport-skeleton-design.md), [3b](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-07-14-altcanton-layer3-3b-per-participant-views-design.md), [3c](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-23-altcanton-3c-submission-service-design.md), [3d](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md)
