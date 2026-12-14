# Ordering on Solana

A synchronizer can be ordered by a Solana program instead of an in-process sequencer. The program assigns every sequence, a relay delivers the payloads, and every node reads the order from the chain itself and checks each payload against it. The relay can delay a batch but cannot reorder, forge or alter one. The chain is a local `solana-test-validator` running Agave, the validator software mainnet runs; the system reaches no public cluster.

## Why a chain

A Canton sequencer orders every message and delivers each to its recipients, and every node trusts it for both. The long-term aim here is ordering no single operator controls. A chain can order but cannot deliver privately, so the two jobs part:

```text
   ordering                                delivery
 +---------------------------+        +----------------------------+
 | Solana ordering program   |        | relay, in the synchronizer |
 | one counter per domain    |        | stores batches on disk,    |
 | orders 32-byte roots      |        | serves each member its part|
 +---------------------------+        +----------------------------+
        ^ order     | read                 ^ store       | fetch
 +----------------------------------------------------------------+
 | participants and mediator: each signs its own orders, reads    |
 | the chain itself, and checks every payload against the root    |
 +----------------------------------------------------------------+
```

The rest of the protocol is unchanged: both orderings sit behind the `Orderer` trait, and the same tests run against both.

## The guarantee

**A node believes the chain about order, and nobody else.**

1. **Each node signs its own order.** The chain records the signer, so who ordered each sequence is authenticated by Solana.
2. **The relay must prove it holds a batch before it can be ordered.** Storing a batch returns the relay's signature over `root ‖ submitter ‖ not_after`, and the program refuses an order without that receipt. A node that later cannot fetch an ordered batch knows the relay is at fault.
3. **A receipt expires** ([#128's design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/128-relay-retention.md)). `not_after` is a record time, by default two minutes past the later of the relay's clock and the latest record time its reader has seen (`--receipt-ttl-ms`), and the program refuses an order stamped after it with `ReceiptExpired`, which a participant answers `ABORTED`: submit again. The relay records each root's latest deadline beside the batch, as `<root>.until`, before it signs, and gives a batch stored before deadlines existed one at start. Once the chain's record time passes a root's deadline, no new sequence can name it, so the relay deletes a batch nobody ordered: the synchronizer's own reader tells it each ordered root and the record time, and a sweep every hour (`--pruning-interval-ms`) removes each unordered batch whose deadline that time has passed. Every `--ack-interval-ms` (a minute) each participant tells each chain synchronizer's relay how far it has applied, signed over that synchronizer's counter so it counts on no other synchronizer, and the relay keeps the largest value per member in `<batch-dir>/acks`.
4. **An ordered batch is compacted, never deleted.** The relay's **prune point** is the earliest acknowledgement among the members that count: every current member, at no less than the sequence it was admitted from, and a removed member until it has read past its removal. The mediator, which shares the relay's reader, counts at that reader's position. A member that never acknowledges is overruled after the **retention period**, 30 days of record time (`--retention-ms`), but never within the last `--retention-min-sequences` (100 000) sequences, and never before the reader has caught up after a start. At each sweep the relay replaces every ordered batch that no sequence at or past the prune point names, and whose receipt deadline the chain has passed, with its broadcast leaf and that leaf's proof, as `<root>.compact`. Anyone may still read it, and that is all a node reading from genesis needs: the broadcasts carry the topology. A member that asks for its own leaf of a compacted batch gets `pruned`, and its reader stops with `ReadError::Pruned` and an ERROR saying it fell behind the relay's retention and must rejoin as a new participant. The synchronizer's own mediator accepts `pruned` below the live head it read at start, where it settles nothing. Deleting compacted batches waits for nodes that start from a topology snapshot ([#331](https://github.com/gyorgybalazsi/alt-canton/issues/331)).
5. **Each member's delivery is proven against the ordered root.** The root is a Merkle tree with one salted leaf per member, plus one for broadcasts, so a withheld envelope cannot pass as "nothing for you".

## The program and the batch

The program keeps one counter per relay key. Its `order` instruction takes a 32-byte root and returns the counter's value as the sequence, from 0, with a **record time**: the cluster's clock in microseconds, never below the counter's last stamp. An optional `max_record_time` refuses an order that would be stamped later, with no sequence and no lock. It requires the submitter's signature and the relay's receipt in the same transaction, refuses a call from another program, and refuses any instruction after `order`, since either could erase the returned sequence. The counter's address derives from the relay key, so a new relay key starts a fresh counter. [Order-time conflicts](order-time-conflicts.md) add the lock rules.

Every member has a leaf in every batch, empty if nothing is addressed to it, so the tree's shape follows the member list every node knows and no proof of absence is needed. Each leaf is salted with a value only its member receives, so a sibling hash in a proof reveals nothing. The member list comes from the [topology ledger](topology.md) as of the sequence the batch names. A member checks both its own leaf and the broadcast leaf against the root, because every verdict is a broadcast.

## Submitting and reading

The submitter stores its batch with the relay, gets the receipt, sends `[receipt check, order(root)]` signed by itself, and waits for **finalized** commitment, because nothing in the system can undo a lock or a write after a rollback. A retry is not idempotent: fresh salts give a new root.

Every participant and the mediator then:

1. pages the counter's history at finalized, newer than the last transaction it processed;
2. accepts only a successful `order` call of this program on this counter;
3. sorts by the sequence the program returned, and delivers only the consecutive run from the next expected one;
4. fetches its leaves from the relay, checks them against the root, and hands them to the ordinary apply pipeline, stamped with the record time the program returned.

A participant stores the last transaction it applied beside its watermark, so a restart resumes exactly there. A failed proof, a relay that will not serve an ordered batch, an unreadable chain, a gap, or a ledger reset each **stops the node**, because applying past a gap would apply what the chain never ordered.

## Timing

Measured on the development machine, validator at `--ticks-per-slot 8`: a slot takes about 73 ms; one order takes 2.39 to 2.73 s from call to finalized sequence; and an order of 10 nullifiers uses 60,868 to 69,868 compute units of the 200,000 default.

## Configuration

A participant and a synchronizer take `--ordering solana`, `--rpc-url`, `--relay`, `--relay-key` (which also fixes the counter's address) and `--keypair` (on a participant, its member key there). The synchronizer also takes `--relay-keypair` and `--batch-dir`, and under Solana its `--keypair` is the synchronizer's topology key. The binary, the demos and the tests all start a chain synchronizer through one function, `altcanton_sync::on_chain::start`, so a test runs the binary's own wiring. `just demo-network-up solana` and `just demo-multidomain-up solana` run it.

## Compared with Canton

In Canton the sequencer orders and delivers encrypted batches, and nodes trust it for both. Here the order is on a chain every node reads itself, and the relay is trusted only for availability. This split is the project's own design. ("Validator" here always means a Solana block producer.)

## Limits

- **The chain publishes a graph of activity.** Who ordered each sequence is public, and requests, responses and verdicts on nearby sequences can be grouped. Accepted for a local validator.
- The relay is trusted for availability, one relay serves each synchronizer, and its batch directory keeps every ordered batch, compacted to its broadcast leaf, until nodes can start from a topology snapshot (issue #331).
- A wrong relay key looks like a counter not created yet, so the reader idles.

## Further reading

- [Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md)
- [The program](https://github.com/gyorgybalazsi/alt-canton/blob/main/solana-programs/ordering/programs/altcanton-ordering/src/lib.rs), [`batch.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/batch.rs), [`reader.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-chain/src/reader.rs), [`relay.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-sync/src/relay.rs), [`on_chain.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-sync/src/on_chain.rs)
