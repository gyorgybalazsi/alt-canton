# Running the demos

Four demos run the system end to end. The first two run on either ordering: the in-process gRPC sequencer or a local Solana validator. The **network demo** (Layer 3) runs two participants that build different views of one ledger. It shows privacy, divulgence, a double spend refused at order time, and an external party signing for itself. The **multi-synchronizer demo** runs one participant on two synchronizers. It shows routing, per-synchronizer sequencing, a contract moved from one synchronizer to the other, and a command whose inputs the router moves itself. The **multi-host demo** runs one party on three participants, over gRPC only, and shows a transaction committing although one host rejects it. The **ticket demo** runs a bank, an organizer and a buyer, each on its own participant, over gRPC only, and shows that each store holds only its own parties' part of four ticket purchases, the last under explicit disclosure; its `auth` mode runs the same story with TLS and tokens.

Each command does everything: it starts a fresh SurrealDB, starts the validator if asked, opens [SurrealDB Explorer](observing.md#seeing-the-graph) on each participant's database, builds the contracts, and runs the scenario. The Solana variants need `solana-test-validator` 4.2.2 on `PATH`. The ordering program is preloaded from a committed build, so they deploy nothing and need no Anchor, and every key is generated at start-up.

## The network demo

```sh
just demo-network-up            # gRPC ordering
just demo-network-up solana     # Solana ordering
```

Two participants, `alice-node` and `bob-node`, each own a database (`alice` and `bob`) on one SurrealDB server. Their submission services, apply loops, the synchronizer and the mediator share one process, but they talk over real gRPC on localhost and run the real contract interpreter, so only the process boundary is simulated.

**Setup.** The synchronizer starts empty. The demo orders each participant's admission and its vetting of the contract code it runs as topology transactions, co-signed by the participant each names, and an admission signed by the synchronizer's topology key too. Then each participant allocates its own party through its party management, with no synchronizer call ([Allocating parties at runtime](../pieces/party-allocation.md)). It also sets the synchronizer's reconciliation interval to 5 s, so the ACS commitment check runs within seconds rather than once a minute. Party ids appear in full, as `name::fingerprint`. Then **carol**, an external party, is registered under her own key.

Every command then runs through alice's submission service and the `disclosure` example contracts:

| Step | What happens | What it shows |
|---|---|---|
| Create `Shared` | alice signs, bob watches | Both stores hold it: each stakeholder's participant stores its own projection |
| Create `Private` | alice alone | bob's store never sees it |
| Exercise `Reveal` on `Private` | Consumes `Private` and creates `Revealed`; bob is a choice observer | bob witnesses the exercise and, by divulgence, the contract it creates, though he holds neither input |
| Archive `Shared`, twice at once | One is ordered and approved; the other is refused before ordering | [Order-time conflicts](../pieces/order-time-conflicts.md): the first held the contract's lock |
| Archive `Shared` again | Ordered, then rejected at confirmation | A participant refuses an archived contract |
| carol creates a `Private` | Her wallet calls `Prepare`, checks the root hash, signs it and calls `Execute` | [External parties](../pieces/party-keys.md): nothing is submitted in carol's name without her key |

Each line prints the sequence the request was ordered at and the sequence of its verdict. The demo then describes both stores. **Neither store holds the whole ledger.**

Last, the ACS commitment check. alice creates a second `Shared` contract and leaves it active, because the scenario archived the only contract both participants held as stakeholders, and two participants that share nothing send each other nothing. Each participant then sends the other a signed digest of their shared contracts at the next tick of the 5 s grid, and checks the one it receives against its own. A tick is any sequenced message, so while it waits alice's participant orders an empty batch each second, as a Canton participant requests a time proof. The demo prints the period each side matched, and that alice's and bob's participants agree on their shared contracts, then sets the interval back to 60 s while it waits. Finally it prints the SurrealQL queries that show how the two stores differ.

## The multi-synchronizer demo

```sh
just demo-multidomain-up            # two gRPC synchronizers
just demo-multidomain-up solana     # two counters on one validator
```

One participant, `alice-node`, joins `domain-a` and `domain-b`, each with its own mediator. Each synchronizer numbers its sequences from 0, and the participant reads both through one apply worker.

| Step | What happens | What it shows |
|---|---|---|
| 1, 2 | Create a counter on each synchronizer, naming it | Each synchronizer numbers from 0 |
| 3 | Increment `domain-a`'s counter, naming no synchronizer | Routed to `domain-a`, where its input sits |
| 4 | Reassign `domain-a`'s counter to `domain-b` by hand | An unassignment on `domain-a`, then an assignment on `domain-b` |
| 5 | Increment it, naming no synchronizer | It now sits on `domain-b`, so it routes there |
| 6 | A create naming no synchronizer | Both synchronizers host alice at priority 0, so the [router](../pieces/several-synchronizers.md) picks by synchronizer id: `domain-a` |
| 7 | One command using a counter on each synchronizer | The router moves `domain-b`'s counter to `domain-a` as its own reassignment, then orders the command there |

Step 7's move is a separate, earlier commit; only the command itself is atomic. The demo ends by printing one watermark per synchronizer.

## The multi-host demo

```sh
just demo-multihost-up
```

Three participants, `p1`, `p2` and `p3`, each own a database of the same name. dave, an external party, is hosted by all three with permission to confirm, at threshold 2 of 3. All three vet the `disclosure` contract's build, but `p3` is started without its code.

dave's wallet creates a `Private` contract through `p1`. Every host receives the view. `p1` and `p2` approve; `p3` cannot re-interpret the view and rejects. Two approvals reach dave's threshold, so the mediator approves. The contract commits on `p1` and `p2`, and `p3` logs `discarded a view` at gate `conformance` and holds nothing. The demo reads each store and fails if any holds something else. [Multi-host parties](../pieces/multi-host-parties.md) explains the rule.

## The ticket purchase demo

```sh
just demo-tickets-up
```

The `ticket` example contract, a port of canton-event-graph-demo's Daml model, on three participants: ScroogeBank on `bank`, TicketWizard on `organizer` and Alice on `buyer`, each with a database of the same name and an explorer window. The demo plays three purchases, at 10, 15 and 20. Each is three transactions, each submitted through its party's own participant: the bank issues Alice `Cash`, the organizer offers her a `TicketOffer` at the same price, and Alice exercises `Accept` with the cash. In that one transaction `Accept` fetches the cash, checks its amount, exercises `Transfer` to pay the organizer, and creates a `TicketAgreement` both sign. Every id the demo uses comes back through the [read API](../pieces/read-api.md): the cash and the offer from the transactions their creators waited for, and the ticket from `Accept`'s exercise result. Alice's participant must list both as active before she accepts, and at the end each participant's own `UpdateService` must show `bank` no purchase and the other two all three. A fourth ticket is bought under [explicit disclosure](../pieces/explicit-disclosure.md): TicketWizard publishes `TicketRules` at 25, which name no observer, reads their blob from its own active contracts and hands it to Alice, and Alice exercises `Purchase` with the blob attached. Her participant never stores the rules, before or after, and `bank` sees no `Purchase`.

Each database then holds its own projection of one ledger. `buyer` and `organizer` see every purchase whole. `bank` sees its cash issued and transferred, but never `Accept`, because it is no stakeholder of an offer. The explorer's built-in ticket purchase query reads canton-event-graph-syncer's shapes, where a created record names its template as `template.entity_name`. alt-canton's store names it `template_name`, so the built-in query finds every `Accept` but no buyer. `just explorer` saves the query in alt-canton's shapes in each window, as "Ticket purchase demo query (alt-canton)", and the demo runs that query on each store, prints what it returns, and fails if `bank` sees a purchase or the other two do not see all three.

`just demo-tickets-up auth` plays the same story with TLS on every port and a token on every call: each party acts through a user of its own, and the demo first shows the bank's user refused when it acts as Alice. [Authentication and authorization](../pieces/authentication.md) describes it.

`Transfer` is Daml's: nonconsuming, ending in `archive self`, which a body writes as `l.archive(&self_id)`. So the graph shows a nested `Archive` of the buyer's cash under each `Transfer`, beside the organizer's new cash.

## Looking at the result

The demos keep running after the scenario until you stop them, so you can open the databases. [Watching a running network](observing.md) shows how to read each node's events, and how to see each participant's graph drawn.

## Stopping

```sh
just demo-stop
```

It stops the demo, the explorer windows, SurrealDB and, after a Solana run, the validator. Ctrl-C alone stops only the demo, because SurrealDB runs in a detached container and the validator ignores the terminal's interrupt. SurrealDB keeps its data in memory, so stopping it drops every database and the next run starts clean, and the validator's ledger is deleted with it. On Solana each run also uses a fresh relay key, and so a fresh counter at sequence 0.

## Further reading

- [`demo_network.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/examples/demo_network.rs), [`demo_multidomain.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/examples/demo_multidomain.rs), [`demo_multihost.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/examples/demo_multihost.rs) and [`demo_tickets.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/examples/demo_tickets.rs)
- [`scripts/tasks.nu`](https://github.com/gyorgybalazsi/alt-canton/blob/main/scripts/tasks.nu): what each `just` recipe runs
- [`docs/demo-surrealql.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/demo-surrealql.md): every guide query, with what to look for
