# Running the demos

Two demos run the system end to end, each on either ordering: the in-process gRPC sequencer or a local Solana validator. The **network demo** (Layer 3) runs two participants that build different views of one ledger. It shows privacy, divulgence, a double spend refused at order time, and an external party signing for itself. The **multi-domain demo** runs one participant on two domains. It shows routing, per-domain sequencing, and a contract moved from one domain to the other.

Each command does everything: it starts a fresh SurrealDB, starts the validator if asked, opens [SurrealDB Explorer](observing.md#seeing-the-graph) on each participant's database, builds the contracts, and runs the scenario. The Solana variants need `solana-test-validator` 4.2.2 on `PATH`. The ordering program is preloaded from a committed build, so they deploy nothing and need no Anchor, and every key is generated at start-up.

## The network demo

```sh
just demo-network-up            # gRPC ordering
just demo-network-up solana     # Solana ordering
```

Two participants, `alice-node` and `bob-node`, each own a database (`alice` and `bob`) on one SurrealDB server. Their submission services, apply loops, the synchronizer and the mediator share one process, but they talk over real gRPC on localhost and run the real contract interpreter, so only the process boundary is simulated.

**Setup.** The domain starts empty. The demo orders each participant's admission and each party's hosting as topology transactions, each signed by the domain's topology key and co-signed by the participant it names. Party ids appear in full, as `name::fingerprint`. Then **carol**, an external party, is registered under her own key.

Every command then runs through alice's submission service and the `disclosure` example contracts:

| Step | What happens | What it shows |
|---|---|---|
| Create `Shared` | alice signs, bob watches | Both stores hold it: each stakeholder's participant stores its own projection |
| Create `Private` | alice alone | bob's store never sees it |
| Exercise `Reveal` on `Private` | Consumes `Private` and creates `Revealed`; bob is a choice observer | bob witnesses the exercise and, by divulgence, the contract it creates, though he holds neither input |
| Archive `Shared`, twice at once | One is ordered and approved; the other is refused before ordering | [Order-time conflicts](../pieces/order-time-conflicts.md): the first held the contract's lock |
| Archive `Shared` again | Ordered, then rejected at confirmation | A participant refuses an archived contract |
| carol creates a `Private` | Her wallet calls `Prepare`, checks the root hash, signs it and calls `Execute` | [External parties](../pieces/party-keys.md): nothing is submitted in carol's name without her key |

Each line prints the sequence the request was ordered at and the sequence of its verdict. At the end the demo describes both stores, and prints the SurrealQL queries that show how they differ. **Neither store holds the whole ledger.**

## The multi-domain demo

```sh
just demo-multidomain-up            # two gRPC synchronizers
just demo-multidomain-up solana     # two counters on one validator
```

One participant, `alice-node`, joins `domain-a` and `domain-b`, each with its own mediator. Each domain numbers its sequences from 0, and the participant reads both through one apply worker.

| Step | What happens | What it shows |
|---|---|---|
| 1, 2 | Create a counter on each domain | A create has no inputs, so it names its domain; each domain numbers from 0 |
| 3 | Increment `domain-a`'s counter, naming `domain-b` | Refused before ordering: a request goes where its inputs sit |
| 4 | The same increment, naming no domain | Routed to `domain-a` |
| 5 | A create naming no domain | Refused: nothing to route by on a two-domain node |
| 6 | Reassign `domain-a`'s counter to `domain-b` | An unassignment on `domain-a`, then an assignment on `domain-b` |
| 7 | Increment it, naming no domain | It now sits on `domain-b`, so it routes there |

It ends by printing one watermark per domain.

## Looking at the result

The demos keep running after the scenario until you stop them, so you can open the databases. [Watching a running network](observing.md) shows how to read each node's events, and how to see each participant's graph drawn.

## Stopping

```sh
just demo-stop
```

It stops the demo, the explorer windows, SurrealDB and, after a Solana run, the validator. Ctrl-C alone stops only the demo, because SurrealDB runs in a detached container and the validator ignores the terminal's interrupt. SurrealDB keeps its data in memory, so stopping it drops every database and the next run starts clean, and the validator's ledger is deleted with it. On Solana each run also uses a fresh relay key, and so a fresh counter at sequence 0.

## Further reading

- [`demo_network.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/examples/demo_network.rs) and [`demo_multidomain.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/examples/demo_multidomain.rs)
- [`scripts/tasks.nu`](https://github.com/gyorgybalazsi/alt-canton/blob/main/scripts/tasks.nu): what each `just` recipe runs
- [`docs/demo-surrealql.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/demo-surrealql.md): every guide query, with what to look for
