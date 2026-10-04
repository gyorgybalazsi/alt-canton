# Ordering on Solana

A domain can be ordered by a Solana program instead of an in-process sequencer. The program assigns every sequence, a relay delivers the payloads, and every node reads the order from the chain itself and checks each payload against what was ordered, so the relay can delay a batch but cannot reorder, forge or alter one. The chain is a local `solana-test-validator` running Agave, the same validator software as mainnet; this system does not reach devnet or mainnet.

## Why a chain

A Canton synchronizer's sequencer does two jobs: it puts every message in one total order, and it delivers each message to its recipients. Every node trusts it for both. The long-term goal here is a network of several synchronizers whose order no single operator controls, and a public chain is a natural place for that order to live.

A chain can order but cannot deliver privately, so the two jobs part:

```text
            ordering                              delivery
   +---------------------------+         +--------------------------+
   | Solana ordering program   |         | relay (in the            |
   | one counter per domain    |         | synchronizer process)    |
   | orders 32-byte roots      |         | stores batches on disk,  |
   +---------------------------+         | serves each member its   |
          ^           |                  | own part                 |
   order  |           | read history     +--------------------------+
          |           v                       ^ store        | fetch
   +---------------------------------------------------------------+
   |  participants and mediator: each signs its own orders, reads  |
   |  the chain itself, and checks every payload against the root  |
   +---------------------------------------------------------------+
```

The rest of the protocol (views, confirmation, the mediator's verdict, conflicts, signatures) is unchanged: both orderings sit behind the same ordering interface, and the same tests run against both.

## The guarantee

**A node believes the chain about order, and believes nobody else about it.** Three mechanisms carry that:

1. **Each node signs its own order transaction.** The chain records the signer, so who sent each sequence is authenticated by Solana rather than claimed in a field.
2. **The relay must prove it holds a batch before the batch can be ordered.** Storing a batch returns the relay's signature over `root ‖ submitter`, and the program refuses an order that does not carry that receipt. A node that later cannot fetch an ordered batch knows the relay is at fault.
3. **Each member's delivery is proven against the ordered root.** The root is a Merkle tree with one leaf per member, so a withheld envelope cannot pass as "nothing for you".

## The ordering program

The program holds one **counter** per relay key. Its `order` instruction takes a 32-byte batch root and returns the counter's current value as the assigned sequence, then increments it. Sequences start at 0, as on gRPC. It enforces:

| Rule | Why |
|---|---|
| The submitter signs the transaction | Its key identifies the member that ordered |
| A relay receipt for this root and this submitter precedes `order` in the same transaction, signed by the counter's relay | Nothing is ordered that the relay cannot serve; the receipt's signature check is pinned so it cannot be pointed at another instruction's bytes |
| `order` is called directly, never from another program | A calling program could overwrite the returned sequence |
| No instruction follows `order` | A later instruction could erase the returned sequence, and a lost sequence is a gap no reader can fill |

Piece 4 adds the in-flight lock rules (see [Order-time conflicts](../pieces/order-time-conflicts.md)): a release by the domain's mediator, a lock per declared nullifier, and the sequence assigned last so a refused order takes none.

The counter's address derives from the relay's public key, so **a new relay key starts a fresh counter at 0**. That is how every demo and test run starts clean on a validator whose ledger persists. Only the relay's key can create its counter; the synchronizer does it at start-up if the counter is absent, fixing the mediator key and the lock expiry `D` at that moment.

## The batch commitment

Each order commits to a batch through a Merkle root with **one salted leaf for every member** of the domain, plus one leaf for broadcasts:

```text
                        root
                 /                \
            node                  node
          /      \              /      \
   leaf ""     leaf alice   leaf bob    leaf mediator
 (broadcasts)  (salt_a,     (salt_b,    (salt_m, empty)
               envelopes)   envelopes)
```

- **Every member has a leaf in every batch**, empty if nothing is addressed to it. There are no proofs of absence, and the tree's shape is fixed by the member list, which every node knows.
- **Each leaf is salted** with a fresh random value that only that leaf's member receives. A sibling hash in a proof then says nothing about the leaf behind it.
- **An envelope records how many broadcasts precede it**, not its position in the batch, so a member learns nothing about how many envelopes others received.
- **The member list comes from the topology ledger**, as of the topology sequence the batch names, so a batch is built and checked against the same membership.

When a member fetches a batch, the relay returns that member's own leaf and the broadcast leaf, each with its path to the root. The member checks **both** against the ordered root: every verdict is a broadcast, so a relay that could drop the broadcast leaf could silently withhold verdicts. Anyone may read the broadcast leaf, so a newly admitted node can read the topology transaction that admitted it.

## Submitting

```text
member                         relay                          chain
------                         -----                          -----
build envelopes, draw salts,
compute root
Store(envelopes, salts,  ----> recompute root, write batch
      signed root)             to disk, then sign receipt
                         <---- root, receipt(root ‖ member)
check root and receipt
send [receipt check, order(root)] signed by member ----------> program checks, assigns seq
wait for finalized, read the sequence from the result <------
```

The submitter waits for **finalized** commitment; this is not configurable, because nothing in the system can undo a lock, a response or a store write after a rollback. If its wait passes `--finality-timeout-ms` (default 30 s), it reports that the order is unresolved and **may still land**. A retry is not idempotent: fresh salts give a new root and a second sequence.

## Reading

Every participant and the mediator runs the same loop:

1. Page the counter's transaction history at finalized, newer than the last transaction it processed (`getSignaturesForAddress` with `until`).
2. Accept a transaction only if it really is an `order` call of this program on this counter, that succeeded and signed by its submitter. Anything else mentioning the counter is a stranger's transaction and is skipped.
3. **Sort by the sequence the program returned**, never by list position, and deliver only the consecutive run starting at the next expected sequence.
4. For a known member's order, fetch its leaves from the relay, check them against the root, and hand the merged envelopes to the ordinary apply pipeline. An order signed by an unknown key becomes an empty delivery.

A participant stores the signature of the last transaction it applied beside its watermark, so a restart resumes paging exactly there. A fresh store starts from the beginning of the history, because the topology that admitted it is there.

| Fault | What the node does |
|---|---|
| A delivery fails its proof | Stops at once: the relay lied |
| The relay does not serve an ordered batch within `--fetch-timeout-ms` (default 30 s) | Stops, naming the relay |
| The chain cannot be read within the same window | Stops; nothing is skipped |
| A later sequence is finalized and an earlier one is missing past the window | Stops with a gap error |
| The RPC no longer knows the remembered transaction (error -32020) and the counter has moved on | Stops: the ledger it remembers is gone, as after a validator reset |

Every fault stops the node rather than letting it skip a sequence, because applying past a gap would apply what the chain never ordered.

## Timing

Measured on the development machine with the validator at `--ticks-per-slot 8`:

| Quantity | Measured |
|---|---|
| One slot | about 73 ms |
| One order, from call to finalized sequence | 2.39 to 2.73 s (five runs) |
| A send that never reached the cluster, until it expired | 11.1 to 12.4 s (five runs) |
| Compute for an order of 10 nullifiers (LiteSVM, six runs) | 60,868 to 69,868 units, of the 200,000 default |

A loaded machine reads at the top of both ranges. Readers poll every 400 ms by default (`--poll-interval-ms`); the tests poll at 50 ms.

## Configuration

A participant and a synchronizer take the same chain flags:

| Flag | Meaning |
|---|---|
| `--ordering grpc\|solana` | Which ordering; `grpc` is the default |
| `--rpc-url <url>` | The chain's JSON-RPC endpoint |
| `--relay <uri>` | The relay's gRPC endpoint |
| `--relay-key <pubkey>` | The relay's public key, which also fixes the counter's address |
| `--keypair <path>` | This node's Solana keypair (a participant's member key on that domain) |
| `--fetch-timeout-ms`, `--finality-timeout-ms`, `--poll-interval-ms` | The read, finality and polling windows above |

The synchronizer, which runs the relay and the mediator, also takes `--relay-keypair <path>` and `--batch-dir <path>`. Under `--ordering solana` its `--keypair` is also the domain's topology key. The relay writes each batch to disk before it signs a receipt, and nothing prunes that directory yet.

## Compared with Canton

In Canton the sequencer both orders and delivers encrypted batches, and nodes trust it for both. Here the order is on a chain every node reads for itself, and the relay is trusted only for availability. The split here (a public order of commitments, with private delivery proven against it) is this system's own design, required because a chain can order but cannot deliver privately. Note that "validator" here always means a Solana block producer, not Canton Network's use of the word.

## Limits

- **The chain publishes a graph of activity.** Which key ordered each sequence, and which keys answered it, are public; request, responses and verdict run on nearby sequences, so an observer can group them into transactions. Accepted on 2026-09-11, bounded to a local validator.
- **The relay is trusted for availability.** It can refuse a receipt or stop serving, which stops nodes; it cannot falsify order or content.
- **One relay per domain**, and the batch directory grows without pruning.
- **A wrong relay key looks like a counter not yet created**, and the reader idles rather than failing.

## Further reading

- [Solana ordering design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md)
- [The ordering program](https://github.com/gyorgybalazsi/alt-canton/blob/main/solana-programs/ordering/programs/altcanton-ordering/src/lib.rs)
- [The batch commitment](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/batch.rs)
- [The chain reader](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-chain/src/reader.rs)
- [The Solana submitter](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-chain/src/solana.rs)
- [The relay service](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-sync/src/relay.rs)
- [PR #186: reading past a cursor the RPC forgot](https://github.com/gyorgybalazsi/alt-canton/pull/186)
- [PR #190: locks on the chain](https://github.com/gyorgybalazsi/alt-canton/pull/190)
