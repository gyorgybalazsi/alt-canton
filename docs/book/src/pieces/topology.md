# The topology ledger (piece 3)

Each domain keeps its own topology as a ledger, not as configuration. The topology says which
participants are members of the domain, which participant hosts each party, and which parties hold
their own keys. It changes only through signed **topology transactions** that the domain orders
like any other message. Every node folds them, in order, into a history. So a question such as
"who hosts alice?" is always answered as of a particular sequence on a particular domain.

## What problem it solves

Before this piece, a domain's topology was fixed at startup. A synchronizer took `--party-map`, a
participant took `--parties` and `--party-map`, and a chain node took a `--member-keys` map. The
consequences:

- **Nothing could change while a network ran.** Adding a participant or a party meant restarting
  every process with new flags.
- **Nodes could disagree silently.** Two processes started with different maps judged the same
  request differently, and nothing detected the mismatch.
- **The sequence argument meant nothing.** The protocol already asked "who hosts this party at
  this request's sequence?", but the answer could not move.
- **On the chain path, batches went stale.** A relay could no longer serve a batch once the member
  map changed.

The topology ledger fixes all four. A node's configuration names just one public key per domain,
and everything else arrives on the domain's own stream.

## How it works

### The mappings

| Mapping | Unique key | Meaning |
|---|---|---|
| `Member {id, key}` | the member id | admits a participant to the domain, with its ed25519 key |
| `Hosting {party, participant}` | the party | places the party on that participant |
| `PartyKey {party, key}` | the party | makes the party **external** on this domain: it signs its own requests |

Each transaction is `{op, serial, mapping}`, where `op` is replace or remove. It is signed by the
domain's **topology key** and co-signed by whichever keys the mapping needs to consent (see below).
At most one transaction per unique key is active at a time.

**Each party has exactly one host on a domain, and that host never changes.** A hosting can be
removed and added again, but only for the same participant. A member that still hosts a party
cannot be removed. Moving a party to another participant would require moving its contracts too,
and that is out of scope.

**A party id is `name::fingerprint`.** The fingerprint is a hash of the key that creates the party:
the hosting member's key for a local party, or the party's own key for an external one. The id
never changes after that, even when either key is rotated.

### The rules a node applies

A transaction ordered at sequence `s` takes effect from `s + 1`. The state at `s` therefore holds
everything ordered before `s`, which is Canton's "the state at t excludes t". Every node checks a
topology transaction in this order, and a transaction that fails is logged at WARN and stored
nowhere (it still uses up its sequence):

1. **It must be a broadcast.** A topology transaction sent only to named recipients would split the
   state between those who received it and those who did not.
2. **The topology key's signature must verify** over `{domain, op, serial, mapping}`. Because the
   domain is part of what is signed, a transaction cannot be replayed onto another domain.
3. **The consent must match exactly.** The co-signatures must be precisely the ones the current
   state requires, each one must verify, and no extra co-signer is accepted.
4. **The fold's checks**:
   - no empty name;
   - the serial is exactly the last serial for that key plus one, starting at 1, which is what
     stops an old signed transaction being replayed;
   - a remove names the mapping that is currently active;
   - a hosting names an active member, and never a second host for the party;
   - a member that still hosts a party is not removed;
   - every member has a key, and no two active members share one;
   - every party id is well formed and its fingerprint names the key that created the party;
   - a party key comes before the party's first hosting.

### Consent

The topology key alone cannot change everything. Each mapping also needs the keys it affects to
co-sign:

| Transaction | Must co-sign |
|---|---|
| admit a member | the member's new key (and its old key too, for a rotation) |
| remove a member | nobody beyond the topology key |
| host a party | the hosting participant, and the party's key if the party is external |
| unhost a party | the participant **or** the external party: either side may unhost alone |
| set a party key | the new key (and the current one too, for a rotation) |
| remove a party key | that key |

A leaked topology key can therefore no longer admit a member under someone else's key, place a
party on a participant that did not agree, or re-key a party.

### Ordering a transaction

```text
operator / altcanton-topology     synchronizer (holds topology key)          participants
  │ Prepare(mapping)                  │                                        │
  │──────────────────────────────────►│ next serial for this key, and domain    │
  │◄── serial, domain ────────────────│                                        │
  │ co-sign hash(domain,op,serial,mapping) with each --sign key                │
  │ Order(op, mapping, serial, co-signatures)                                  │
  │──────────────────────────────────►│ dry run: would the fold refuse it?      │
  │                                   │ sign with topology key, order broadcast │
  │                                   │────────── sequence s ─────────────────►│ check, fold, store
  │                                   │ own mediator folds s                    │
  │◄── sequence s, serial ────────────│                                        │
```

The synchronizer holds its domain's topology key and serves the `TopologyAdmin` service beside its
sequencer (or beside its relay on the chain path). `Prepare` returns the serial that the next
transaction on that key will take, and the domain it will be signed for. The client computes the
hash itself and signs it with each consenting key, so a synchronizer cannot trick a member into
signing a different transaction. `Order` refuses before ordering anything that the fold would
refuse. Otherwise it signs, orders the transaction as a broadcast, and answers only once its own
mediator has folded that sequence. An `Ok` therefore means the change takes effect from the next
sequence.

### Who reads it

- **The mediator** folds every topology transaction on its stream before it judges the next
  request. It judges each request against the topology as of that request's own sequence: who
  hosts each confirming party, and which member key a response must verify against.
- **A participant** folds each domain's transactions in its one apply worker. It reads which
  parties it hosts as of each message's sequence, and verifies request and response signatures
  against members' keys at that sequence. A submitting participant addresses its views using its
  newest folded state. If that state is stale, the request is still judged at its own sequence,
  and the cost is at worst a rejection or a timeout, never a wrong commit.
- **Storage.** A participant writes every accepted transaction as a `TopologyTransaction` node,
  with its co-signatures, in the same database write that advances the domain's watermark. A
  hosting links to its party with `HOSTS` and a party key with `KEYS`. On restart the participant
  rebuilds each domain's topology from its own store, checking every co-signature again, before it
  reads the first delivery. It never rebuilds topology from its configuration.

### The chain variant

On a Solana domain the same ledger travels as relay payloads, so the chain only ever sees a
commitment, never parties. Three things differ:

- **The synchronizer's Solana keypair is the topology key**, and the domain's genesis admits its
  mediator as the first member. This lets the reader attribute the very first topology transaction.
- **A batch names the topology sequence `h` that its member list came from.** The submitter cannot
  know a batch's own sequence before the chain assigns it, so it builds the batch over the members
  of its applied head `h`, and the batch root binds `h`. The relay rebuilds each batch at its own
  `h`, so batches stay servable after membership changes. A relay that has not folded `h` yet asks
  the submitter to retry. A reader refuses a batch that names an `h` after the batch's own
  sequence.
- **Nodes read the chain from sequence 0.** A fresh participant store, and the synchronizer at
  start, read from genesis so that they fold the whole topology history. The synchronizer folds
  topology for everything before its live head, and settles only requests ordered from the head on.

## Using it

The synchronizer:

```sh
altcanton-sync --listen 127.0.0.1:50051 --domain domain-a --mediator med-a \
  --topology-keypair topology-a.json          # gRPC; on --ordering solana, --keypair is the key
```

Each `--domain` block of a participant names that domain's public topology key. A node with a
store must have one:

```sh
altcanton-participant ... --domain domain-a --synchronizer http://127.0.0.1:50051 \
  --mediator med-a --topology-key <base58 public key of topology-a.json>
```

`--parties`, `--party-map` and `--member-keys` no longer exist. To assemble a network, order its
members and hostings through the admin client, which is either the `altcanton-topology` binary or
`cargo xtask topology` with the same arguments:

```sh
cargo xtask topology <synchronizer-url> add member p1 <p1-base58-key> --sign p1.json
cargo xtask topology <synchronizer-url> add hosting alice p1 --sign p1.json
cargo xtask topology <synchronizer-url> add party-key <party> <base58-key> --sign party.json
cargo xtask topology <synchronizer-url> remove hosting alice::<fingerprint> p1 --sign p1.json
```

Each `--sign` is a keypair file for one consenting key. A plain party name such as `alice` is
completed to `name::fingerprint` from the key that creates the party: the first `--sign` key for a
hosting, or the party's own key for `party-key`. A name that already contains `::` is used as
given. For an external party, `cargo xtask party` (or the `altcanton-wallet` binary) generates the
key, computes the id and registers the party.

Both demos (`cargo xtask demo-layer3-up` and `cargo xtask demo-multidomain-up`, each optionally
with `solana`) start every domain empty and print one topology transaction per line as they
assemble the network.

## How it relates to Canton

The design follows a reading of Canton's topology management (revision `c548c9b`, read
2026-09-27).

**Adopted:**

- **Topology per synchronizer, ordered by that synchronizer.** A party on two domains has two
  hosting records. Having one topology domain that all others read was rejected, because nothing
  compares sequences across domains. Keeping topology as state in the Solana program was also
  rejected, because a gRPC domain could not read it and it would publish the party graph.
- **A request is judged at its own sequencing point**, and the submitter's view is only advisory.
- **The state at t excludes t.**
- **Broadcast only.**
- **Unique keys, a serial chain, and replace/remove.** The serial chain here also checks that the
  first serial is 1. Canton's documentation states this rule, but its code leaves it under a TODO.
- **A new host must already be a member.** This project also closes the gap Canton admits: a member
  that still hosts a party cannot be removed.
- **Two-sided consent for a hosting** (the participant, plus the party if it has a key), and either
  side may unhost alone.

**Departs:**

- **No topology change delay (ε).** Canton delays effect so that other messages can be processed
  in parallel. Here one worker applies every domain in order, so ε is zero.
- **One authorizer per domain plus co-signatures**, instead of Canton's namespaces, delegation
  chains and proposals that collect signatures over time. A transaction arrives fully signed or
  not at all.
- **One host per party**, with no permissions, thresholds or onboarding flag.
- **Rejected transactions are logged, not stored.** Canton stores them with a reason, and states
  no reason for doing so.
- **Signature first.** The cheap signature check runs before the state checks, because the fold
  changes nothing until every check passes. Canton checks authorization last, because its
  validator updates a cache first.

## Limits and accepted gaps

- **A gRPC participant cannot join a running network.** gRPC delivery is live-only, so a
  participant that subscribes after a topology transaction was ordered never learns it. Joining
  would need a replay that the sequencer does not offer. The chain path does not have this gap,
  because a fresh participant reads the chain from sequence 0.
- **The admin call has no authentication.** Anyone who can reach a synchronizer's listen address
  can ask it to order topology. Consent limits what such a caller can achieve: only members and
  parties who co-sign can be admitted, hosted or re-keyed. But the topology key alone can still
  remove a member that hosts nobody.
- **The topology key is a single key.** Losing it freezes the domain's topology.
- **No permissions, thresholds, multi-hosting or party migration.**
- **Topology history is never pruned**, and the synchronizer's read from sequence 0 on the chain
  path grows with the chain's history. At this project's scale that read takes seconds.
- **A reassignment's target topology sequence is read, not awaited.** A participant whose target
  stream lags reads its newest state there (see [Reassignment](reassignment.md)).
- **A rare race in `Order`.** Answering `Ok` without checking which serial actually folded is a
  named accept: only two admin calls racing on the same key can reach that answer.

## Further reading

- [Topology ledger design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-topology-ledger-design.md)
- [Canton topology reading](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-canton-topology-reading.md)
- PR [#181](https://github.com/gyorgybalazsi/alt-canton/pull/181): the Canton reading and the design
- PR [#183](https://github.com/gyorgybalazsi/alt-canton/pull/183): the fold, the signature and the store
- PR [#184](https://github.com/gyorgybalazsi/alt-canton/pull/184): the binaries read topology from the ledger (gRPC)
- PR [#185](https://github.com/gyorgybalazsi/alt-canton/pull/185): chain members from the topology ledger
- PR [#186](https://github.com/gyorgybalazsi/alt-canton/pull/186): reading past a chain cursor the RPC forgot
- PR [#192](https://github.com/gyorgybalazsi/alt-canton/pull/192): member and party keys, with consent (piece 5-1)
