# The topology ledger

Each domain keeps its topology as a ledger, not as configuration: which participants are members, which participant hosts each party, and which parties hold their own keys. It changes only through signed **topology transactions** the domain orders like any other message. Every node folds them in order into a history, so "who hosts alice?" is always answered as of a particular sequence on a particular domain.

## The problem

Topology used to be fixed at startup by flags such as `--party-map`. Nothing could change while a network ran, two processes started with different maps judged the same request differently without noticing, and on the chain path a batch went stale once membership changed. Now a node's configuration names one public key per domain, and everything else arrives on the domain's own stream.

## How it works

| Mapping | Unique key | Meaning |
|---|---|---|
| `Member {id, key}` | the member id | admits a participant, with its ed25519 key |
| `Hosting {party, participant}` | the party | places the party on that participant |
| `PartyKey {party, key}` | the party | makes the party **external**: it signs its own requests |

A transaction is `{op, serial, mapping}`, with `op` replace or remove. The domain's **topology key** signs it, and the keys it affects co-sign. **Each party has exactly one host on a domain, and that host never changes.** A **party id is `name::fingerprint`**, where the fingerprint names the key that created the party: the host's member key for a local party, the party's own key for an external one.

**The rules.** A transaction ordered at sequence `s` takes effect from `s + 1`, so the state at `s` excludes `s`. Every node checks, in order: that it was a broadcast; the topology key's signature over `{domain, op, serial, mapping}`, so it cannot be replayed onto another domain; that the co-signatures are exactly the required ones; and the fold's own checks. Those include a serial exactly one past the last for that key, starting at 1, which stops a replay; a remove naming the active mapping; a hosting naming an active member and never a second host; no removal of a member that still hosts a party; and a well-formed party id. A transaction that fails is logged and stored nowhere.

**Consent.** The topology key alone cannot change everything:

| Transaction | Must also be signed by |
|---|---|
| admit a member | its new key (and its old one, on rotation) |
| host a party | the participant, and the party's key if it has one |
| unhost a party | the participant **or** the external party |
| set or remove a party key | the new key, and the current one on rotation or removal |

So a leaked topology key cannot admit a member under someone else's key, place a party on a participant that did not agree, or re-key a party.

**Ordering a change.** The synchronizer holds the topology key and serves `TopologyAdmin`. `Prepare` returns the next serial and the domain. The client hashes and co-signs the transaction itself, so a synchronizer cannot trick a member into signing something else. `Order` dry-runs the fold, signs, orders a broadcast, and answers once its own mediator has folded it, so `Ok` means the change takes effect from the next sequence.

**Who reads it.** The mediator judges each request against the topology at that request's own sequence. A participant folds each domain's transactions in its apply worker, and stores each as a `topology_transaction` record, with `hosts` and `keys` edges, in the same write that advances its watermark. On restart it rebuilds every domain's topology from its own store, checking every co-signature again.

**On a Solana domain** the synchronizer's Solana keypair is the topology key, and each batch names the topology sequence its member list came from, so a relay can still serve old batches after membership changes. Nodes read the chain from sequence 0, so a fresh participant folds the whole history.

## Using it

```sh
altcanton-sync --listen 127.0.0.1:50051 --domain domain-a --mediator med-a --topology-keypair topology-a.json
altcanton-participant ... --domain domain-a --synchronizer http://127.0.0.1:50051 \
  --mediator med-a --topology-key <base58 public key>

cargo xtask topology <synchronizer-url> add member p1 <p1-base58-key> --sign p1.json
cargo xtask topology <synchronizer-url> add hosting alice p1 --sign p1.json
```

Each `--sign` is a keypair file for one consenting key. A plain name like `alice` is completed to `name::fingerprint` from the key that creates the party. Both demos start every domain empty and print each topology transaction as they assemble the network.

## Compared with Canton

Read against Canton at `c548c9b` on 2026-09-27. **Adopted:** topology per synchronizer, ordered by it; a request judged at its own sequencing point; the state at t excludes t; broadcast only; unique keys with a serial chain; a new host must be a member; two-sided consent for a hosting. This project also refuses to remove a member that still hosts a party, a gap Canton admits. **Departs:** no topology change delay, since one worker applies every domain in order; one authorizer per domain plus co-signatures, instead of namespaces, delegations and proposals; one host per party, with no thresholds; rejected transactions are logged, not stored.

## Limits

- A gRPC participant cannot join a running network: delivery is live-only, so it never learns what was ordered before it subscribed. The chain path has no such gap.
- The admin call is unauthenticated; consent limits what a caller can do, but the topology key alone can still remove a member that hosts nobody.
- One topology key per domain; losing it freezes the domain's topology.
- No permissions, thresholds, multi-hosting, party migration or pruning.

## Further reading

- [Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-topology-ledger-design.md) and the [Canton reading](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-canton-topology-reading.md)
- PRs [#183](https://github.com/gyorgybalazsi/alt-canton/pull/183), [#184](https://github.com/gyorgybalazsi/alt-canton/pull/184), [#185](https://github.com/gyorgybalazsi/alt-canton/pull/185), [#192](https://github.com/gyorgybalazsi/alt-canton/pull/192)
