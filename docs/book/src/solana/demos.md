# Running the demos

Two demos show the system end to end, each on either ordering: the in-process gRPC sequencer or a local Solana validator. The **Layer 3 demo** runs two participants that build different views of one ledger, and walks through privacy, divulgence, a double spend refused at order time, and an external party signing for itself. The **multi-domain demo** runs one participant on two domains, and shows routing, per-domain sequencing, and a contract reassigned from one domain to the other.

## Prerequisites

| Needed for | What |
|---|---|
| Both demos | Docker (each participant's Neo4j runs in a container), the pinned Rust toolchain, and `cargo-component` with the `wasm32-wasip1` target (the demos compile the example contracts first) |
| The `solana` variants | `solana-test-validator` from Agave 4.2.2 on `PATH` |
| Rebuilding the ordering program (not needed to run a demo) | avm with anchor-cli 1.2.0; see `cargo xtask build-program` |

The ordering program is preloaded into the validator from a committed build, so running a Solana demo deploys nothing and needs no Anchor. Every key a demo uses is generated at start-up and funded from the validator's faucet; no key is committed.

Each demo command does everything: it starts fresh databases, waits for them, starts the validator if asked, and runs the scenario. Run `cargo xtask` with no task to list all tasks.

## Reading the output

The demo narrates on **stdout**. Every node also emits structured events as **JSON on stderr**, at INFO by default (`RUST_LOG` changes the level). In a terminal the two interleave, so split them:

```sh
cargo xtask demo-layer3-up 2>/dev/null     # the story alone
cargo xtask demo-layer3-up 1>/dev/null     # the events alone
```

Every event carries a `node` field naming the participant, sequencer or mediator that wrote it.

## The Layer 3 demo

```sh
cargo xtask demo-layer3-up            # gRPC ordering
cargo xtask demo-layer3-up solana     # Solana ordering
```

Two participants, `alice-node` and `bob-node`, each own a Neo4j database. Both participants' submission services, apply loops, the synchronizer and the mediator run in one process, but they talk to each other over real gRPC on localhost and run the real contract interpreter, so only the process boundary is simulated. On Solana, the demo also runs the relay, creates the domain's counter, and prints the RPC endpoint, the relay and the counter address.

**Setup: the topology.** The domain starts empty. The demo orders each participant's admission and each party's hosting as topology transactions, each signed by the domain's topology key and co-signed by the participant it names, which is its consent. Party ids appear in full as `name::fingerprint`, derived from the hosting participant's key. Then **carol**, an external party, is registered: her own key names her and co-signs both her key registration and her hosting on alice's participant.

Then the scenario runs, every command through alice's submission service and the `disclosure` example contracts:

| Step | What happens | What it shows |
|---|---|---|
| Create `Shared` | alice is signatory, bob a watcher | Both stores hold the contract: each stakeholder's participant stores its own projection |
| Create `Private` | alice alone | bob's store never sees it |
| Exercise `Reveal` on `Private` | Consumes `Private`, creates `Revealed`; bob is a choice observer | bob witnesses the exercise and, by divulgence, the contract it creates, yet holds neither input; his store has an exercise event that points at no contract |
| Archive `Shared`, sent twice at once | One archival is ordered and approved; the other is refused before it is ordered | Order-time conflict detection (piece 4): the first request held the contract's lock, so the second never got a sequence |
| Archive `Shared` again | The interpreter does not check activeness, so this request is ordered; alice's participant rejects it at confirmation and the mediator sends a reject verdict | Participant-side validation of an archived contract |
| carol creates a `Private` | alice's participant refuses to submit for carol alone; carol's wallet calls `Prepare`, recomputes the root hash from the returned views, signs it, and calls `Execute` | External parties (piece 5): nothing is submitted in carol's name without her key |

Each line prints the sequence the request was ordered at and the sequence of the mediator's verdict.

**Afterwards** the demo describes each store: which contracts it holds and whether they are active, how many exercise events point at no contract, and how many of the five transactions it witnessed. bob witnesses fewer than alice, and **neither store holds the whole ledger**: the global ledger is only the union of the participants' projections.

## The multi-domain demo

```sh
cargo xtask demo-multidomain-up            # two gRPC synchronizers
cargo xtask demo-multidomain-up solana     # two counters on one validator
```

One participant, `alice-node`, joins two domains, `domain-a` and `domain-b`, each with its own mediator (`med-a`, `med-b`). On gRPC each domain is an in-process synchronizer; on Solana each is its own counter with its own relay key, relay and mediator on one validator. Either way **each domain numbers its sequences from 0**. The participant reads both streams through one apply worker.

**Setup.** The demo orders `alice-node` as a member of both domains and alice as hosted on it: four topology transactions, each signed by its domain's topology key and co-signed by `alice-node`'s key. alice's id names `alice-node`'s key, which is registered on both domains.

| Step | What happens | What it shows |
|---|---|---|
| 1 | Create a counter on `domain-a` | A create has no inputs, so it must name its domain |
| 2 | Create a counter on `domain-b` | The second domain numbers independently from 0 |
| 3 | Increment `domain-a`'s counter, naming `domain-b` | Refused before anything is ordered: a request must go to the domain its inputs sit on |
| 4 | The same increment, naming no domain | Routed automatically to `domain-a` |
| 5 | A create naming no domain | Refused: nothing to route by, and the node orders on two domains |
| 6 | Reassign `domain-a`'s counter to `domain-b` | An unassignment ordered on `domain-a`, then an assignment ordered on `domain-b` (piece 2c) |
| 7 | Increment the reassigned counter, naming no domain | It now sits on `domain-b`, so it routes there |

The demo ends by printing each domain's own watermark: the participant tracks how far it has applied each domain separately, since sequence numbers compare only within one domain.

## Browsing the result in Neo4j

The demos keep running after the scenario, serving the browser guides, until you stop them.

| Store | Browser | Connect URL |
|---|---|---|
| alice (both demos) | http://localhost:7574 | `neo4j://localhost:7787` |
| bob (Layer 3 only) | http://localhost:7575 | `neo4j://localhost:7788` |

Log in as `neo4j` / `password`, and set the connect URL by hand (the browser defaults to port 7687, which the demos leave to any Neo4j you already run). In the Layer 3 demo each browser applies a stylesheet and plays a guide served from http://localhost:8474, with ready-to-click queries. Two useful ones:

```cypher
// Every contract this participant holds, and whether it is still active
MATCH (c:Created)
RETURN c.contract_id AS contract, c.template_module AS module,
       c.template_name AS template,
       NOT EXISTS { (c)<-[:CONSUMES]-() } AS active
ORDER BY c.offset
```

```cypher
// Exercise or fetch events this participant witnessed without holding the contract
MATCH (n:Exercised|Fetched) WHERE NOT EXISTS { (n)-[:TARGET]->() }
RETURN n.offset AS seq, labels(n)[0] AS kind, n{.*} AS properties
```

In the multi-domain store, every `Transaction` and `Created` node carries the `domain` that ordered it, and `MATCH (c:Counter) RETURN c` shows one watermark per domain. The full set of guide queries is in `docs/demo-cypher.md`.

## Stopping

Ctrl-C stops a demo; the databases outlive it. To clean up completely:

```sh
# Layer 3 demo
pkill -f demo_layer3 && cargo xtask neo4j-layer3-stop
# ... after a solana run, also:
cargo xtask validator-stop

# Multi-domain demo
pkill -f demo_multidomain && cargo xtask neo4j-layer3-stop
# ... after a solana run, also:
cargo xtask validator-stop
```

`validator-stop` stops the demo's validator and deletes its ledger. Each run starts from fresh databases and, on Solana, a fresh relay key and so a fresh counter at sequence 0.

## Further reading

- [The Layer 3 demo source](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/examples/demo_layer3.rs)
- [The multi-domain demo source](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/examples/demo_multidomain.rs)
- [The guide queries](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/demo-cypher.md)
- [`xtask/src/main.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/xtask/src/main.rs)
- [PR #198: the Solana multi-domain demo](https://github.com/gyorgybalazsi/alt-canton/pull/198)
