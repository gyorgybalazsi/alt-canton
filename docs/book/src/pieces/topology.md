# The topology ledger

Each synchronizer keeps its topology as a ledger, not as configuration: which participants are members, which participants host each party, which parties hold their own keys, which build of each contract module each participant runs, and the synchronizer's own parameters. It changes only through signed **topology transactions** the synchronizer orders like any other message. Every node folds them in order into a history, so "who hosts alice?" is always answered as of a particular sequence on a particular synchronizer.

## The problem

Topology used to be fixed at startup by flags such as `--party-map`. Nothing could change while a network ran, two processes started with different maps judged the same request differently without noticing, and on the chain path a batch went stale once membership changed. Now a node's configuration names one public key per synchronizer, and everything else arrives on the synchronizer's own stream.

## How it works

| Mapping | Unique key | Meaning |
|---|---|---|
| `Member {id, key}` | the member id | admits a participant, with its key, which names its scheme |
| `Hosting {party, threshold, hosts}` | the party | places the party on its hosts, each with a permission (observe, confirm or submit), and sets how many confirming hosts must agree: see [Multi-host parties](multi-host-parties.md) |
| `PartyKey {party, keys: PartyKeys {threshold, keys}}` | the party | makes the party **external**: it signs its own requests |
| `VettedPackage {participant, module, package, version, source}` | the participant and package | says the participant runs that build of the module, at that version, rebuilt from that source bundle |
| `DomainParameters {ledger_time_tolerance_micros, reconciliation_interval_secs, signing_schemes}` | the synchronizer | how far a transaction's ledger time may stray from its record time, 60 s by default; the spacing of the record-time grid at which participants will exchange ACS commitments, 60 s by default; and the signing schemes a key here may use, Ed25519 alone by default |

A transaction is `{op, serial, mapping}`, with `op` replace or remove. The keys it affects co-sign it. **The synchronizer's topology key signs only the synchronizer's own mappings**, a member, the synchronizer parameters and a rotation of the topology key itself, as Canton's synchronizer owners sign only theirs (#315, stage P1 of the [runtime party allocation design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/315-runtime-party-allocation.md)). A hosting, a party key and a vetting belong to their owners, and need no topology key: a participant can order its own party's hosting. One signed before P1 still carries the topology key's signature, and it must still verify. **A party's hosts are fixed by its first hosting**: a later one may change the threshold and permissions, or remove hosts, but never add one. A **party id is `name::fingerprint`**, where the fingerprint names the key that created the party: the creating host's member key for a local party, the party's own key for an external one.

**The rules.** A transaction ordered at sequence `s` takes effect from `s + 1`, so the state at `s` excludes `s`. Every node checks, in order: that it was a broadcast, and that the message broadcasts nothing else, since any member may now order topology and a participant reads nothing else of a delivery that carries it; the topology key's signature over `{domain, op, serial, mapping}`, required on the synchronizer's own mappings and verified wherever present, so it cannot be replayed onto another synchronizer; that the co-signatures are exactly the required ones; and the fold's own checks. Those include a serial exactly one past the last for that key, starting at 1, which stops a replay; a remove naming the active mapping; a hosting naming only active members (the wire refuses a host named twice), and no host added after the first; a threshold its confirming hosts can reach, unless the change only removes or downgrades hosts; no submitting host above threshold 1; no removal of a member that still hosts a party or vets a package; no two active vettings of one participant's module at one version, and no package re-vetted by the same participant under another module or version (each participant's claim binds only itself, so one member cannot block another's vetting by vetting a package wrongly first); and a well-formed party id. A transaction that fails is logged and stored nowhere.

**Consent.** Each transaction needs these signatures, and the topology key's beside them only where the table says so:

| Transaction | Signed by |
|---|---|
| admit a member | the topology key, and its new key (and its old one, on rotation) |
| host a party for the first time | every host, and the party's key if it has one |
| change a hosting | the party's owner for a new threshold or an upgraded permission, with the upgraded host; the owner **or** the host to remove or downgrade it |
| unhost a party | the owner, **or** its host when it has only one |
| set or remove a party's keys | every new key, and the current set's threshold on rotation or removal |
| vet or unvet a package | the participant |
| remove a member | the topology key |
| set the synchronizer parameters | the topology key |
| rotate the topology key | the key in force, and the new topology key |

A party's **owner** is its own key set for an external party, at that set's threshold. For a local one it is the **current** key of the member that created it, which the fold records at the party's first hosting: the member whose key the fingerprint names then. A host can therefore rotate its member key and still change its parties' hostings; before the [crypto agility design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/285-crypto-agility.md)'s A4b, the owner was searched for by fingerprint, and a rotation orphaned every party the host had created. So a leaked topology key cannot admit a member under someone else's key, change a party's hosting, re-key a party, or change what a participant runs. It can still admit a rogue member, which then creates parties of its own.

**Ordering a change.** The synchronizer holds the topology key and serves `TopologyAdmin`. `Prepare` returns the next serial and the synchronizer. The client hashes and co-signs the transaction itself, so a synchronizer cannot trick a member into signing something else. `Order` dry-runs the fold against its live state, signs a synchronizer-owned mapping (an owner's mapping goes out with its co-signatures alone), orders a broadcast, and answers once its own mediator has folded it, so `Ok` means the change takes effect from the next sequence.

**Who reads it.** The mediator judges each request against the topology at that request's own sequence. A new create runs the build its submitting participant vetted most recently for the module, and every recipient resolves it through the sender's vettings, so both run the same package. A build runs only at the version its vetting names: every component reports its own through a `version()` export, and its types through `schema()`, which a later upgrade checks against the build before it. [Upgrading](upgrading.md) describes the rules. The interpreter can already run an existing contract under a later or earlier build of its module, translating its argument and rejecting it as `upgrade_validation` when its stakeholders or precondition would change, but until the request names the build each module runs, every node runs a contract under the build that created it. A view whose code some informee's host never vetted is rejected under `unvetted_package`. So is a [reassignment](reassignment.md) to a synchronizer where some stakeholder's host never vetted the contract's package. A participant folds each synchronizer's transactions in its apply worker, and stores each as a `topology_transaction` record, with `hosts` and `keys` edges, in the same write that advances its watermark. On restart it rebuilds every synchronizer's topology from its own store, checking every co-signature again.

**On a Solana synchronizer** the synchronizer's Solana keypair is the topology key, and each batch names the topology sequence its member list came from, so a relay can still serve old batches after membership changes. Nodes read the chain from sequence 0, so a fresh participant folds the whole history.

## Using it

```sh
altcanton-sync --listen 127.0.0.1:50051 --domain domain-a --mediator med-a --topology-keypair topology-a.json
altcanton-participant ... --domain domain-a --synchronizer http://127.0.0.1:50051 \
  --mediator med-a --topology-key <key>

just topology <synchronizer-url> add member p1 <p1-key> --sign p1.json
just topology <synchronizer-url> add hosting alice p1 --sign p1.json
just topology <synchronizer-url> add vet p1 counter <bundle-dir> --sign p1.json
```

A participant can also allocate a local party itself, through its own party management, with no
synchronizer call: see [Allocating parties at runtime](party-allocation.md).

A key on the command line is `<scheme>:<hex>`, such as `ed25519:<hex>` or `ml-dsa-65:<hex>`, or a base58 Solana address, which reads as an ed25519 key. Each `--sign` is a key file for one consenting key: a Solana keypair file, or an `ml-dsa-65:` seed file. A co-signature names its key by fingerprint and carries no key of its own: the key a transaction introduces is in its mapping. A plain name like `alice` is completed to `name::fingerprint` from the key that creates the party. A hosting may list several hosts, `p1:confirm,p2:confirm,p3:observe --threshold 2`. `vet` rebuilds a source bundle (`altcanton-bundle pack` writes one) and orders the vetting only if the rebuild succeeds; it also takes a package's hex id or `.wasm` file, a source id and the build's version, which the bundle form reads from the rebuilt component. An `add vet` from a bundle also asks the synchronizer which builds of the module the participant already vets, loads each from the directory `--lineage <dir>` names, and orders nothing unless the new build upgrades them, as Canton's participant checks a package's lineage at vetting: no template, choice, field or constructor goes away or changes type, a choice keeps its consuming flag, and a record grows only by optional fields at its end. The participant checks the same over the builds it loads, and refuses to start on builds of one module that are no lineage. The bypass form checks nothing, and the participant's own check still applies. `add domain-parameters <tolerance-seconds> <interval-seconds>` sets the synchronizer parameters, both at once, since a replace sets every one of them; an interval of 0 is refused. A third argument names the signing schemes, such as `ed25519,ml-dsa-65`, and leaving it out means Ed25519 alone. Every demo starts each synchronizer with no participants and prints each topology transaction as it assembles the network; the network, ticket and multi-synchronizer demos then have each participant allocate its own parties.

## Compared with Canton

Read against Canton at `c548c9b` on 2026-09-27. **Adopted:** topology per synchronizer, ordered by it; a request judged at its own sequencing point; the state at t excludes t; broadcast only; unique keys with a serial chain; a new host must be a member; two-sided consent for a hosting. This project also refuses to remove a member that still hosts a party, a gap Canton admits. Piece 6 adopted Canton's host sets, permissions, thresholds and consent diff (`PartyToParticipant`, read 2026-11-30), and code identity Canton's `VettedPackages`. Since #315's P1, Canton's split of authority: the synchronizer's key signs only the synchronizer's mappings, and `PartyToParticipant` and `VettedPackages` need only their owners (read at `3694e3f` on 2026-12-08). **Departs:** no topology change delay, since one worker applies every synchronizer in order; one authorizer per synchronizer plus co-signatures, instead of namespaces, delegations and proposals; no host added to a live party, since there is no party replication; rejected transactions are logged, not stored.

## Limits

- A gRPC participant cannot join a running network: delivery is live-only, so it never learns what was ordered before it subscribed. The chain path has no such gap.
- With `--auth`, only the synchronizer's `--admin-user`s may call the admin service ([Authentication](authentication.md)). Without it, the call is unauthenticated; consent limits what a caller can do, but the topology key alone can still remove a member that hosts and vets nothing, or change the synchronizer parameters.
- Since the owners sign their own mappings, a member that hosts one party or vets one package can no longer be removed without its cooperation, because removal still refuses a member that hosts or vets. Canton removes it and drops the dangling host at read time; that eviction is a follow-up decision (#315's Q8).
- Nothing rate-limits a member's topology broadcasts; Canton's answer is sequencer traffic control.
- A message that mixes broadcast topology with envelopes addressed to some nodes only is not refused, because only broadcast envelopes reach every node alike; a participant then reads only its topology, and the sender's own addressed envelopes are lost. A topology transaction in an addressed envelope is discarded with a warning, and the rest of its message read as if it were absent, as Canton's `TopologyTransactionProcessor` discards a topology broadcast not addressed to all members (`extractTopologyUpdatesWithValidRecipients`, read at `3694e3f` on 2026-12-11; #430).
- One topology key per synchronizer at a time; losing it freezes the synchronizer's topology, because only it signs its own rotation.
- No party replication, so no host joins a party after its first hosting; no party migration, and topology transactions are never pruned.

## Further reading

- [Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-topology-ledger-design.md) and the [Canton reading](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-canton-topology-reading.md)
- PRs [#183](https://github.com/gyorgybalazsi/alt-canton/pull/183), [#184](https://github.com/gyorgybalazsi/alt-canton/pull/184), [#185](https://github.com/gyorgybalazsi/alt-canton/pull/185), [#192](https://github.com/gyorgybalazsi/alt-canton/pull/192); vetting in [#232](https://github.com/gyorgybalazsi/alt-canton/pull/232) and [#244](https://github.com/gyorgybalazsi/alt-canton/pull/244), multi-host in [#235](https://github.com/gyorgybalazsi/alt-canton/pull/235)

## Signing schemes

A synchronizer names the signing schemes its keys may use in `DomainParameters.signing_schemes` (#306, stage A3 of the [crypto agility design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/285-crypto-agility.md)). The set is never empty, and every check reads it as of its own sequence. The fold refuses a member key or a party key of a scheme the synchronizer does not accept. It refuses taking a scheme out while an active member's key uses it, and the topology check refuses it while the topology key does. A scheme taken out is retired for good: no later `DomainParameters`, and no removal of them that would bring back the Ed25519 default, puts it back. An external party's key does not hold a retirement back. Once its scheme is retired, its key co-signs nothing, and check 0 refuses its requests and unassignments: it can no longer submit, unassign or change its key. Its hosts still confirm for it, as they always do, so other parties' choices on its contracts still go through. Since stage B, an ML-DSA-65 signature verifies, so a gRPC synchronizer can move every key to ML-DSA-65 and then retire Ed25519; `ml_dsa_migration.rs` runs that whole path and commits transactions after it.

## Rotating the topology key

The topology key rotates with a `DomainKey` transaction (#306, stage A4a of the [crypto agility design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/285-crypto-agility.md)). The key in force signs it and the new key co-signs it, so the new key's holder agreed. It takes effect from the next sequence, like every topology transaction. A node's `--topology-key` names only the genesis key: every topology transaction is checked against the key in force at its own sequence, and every verdict and settlement notice against the key in force at its **request's** sequence. The mediator signs with that same key, so a verdict for a request ordered before a rotation stays the old key's even when it is ordered after it, and no verdict races a rotation. The fold refuses removing a `DomainKey`, which would hand the synchronizer back to the genesis key, a new key an active member holds, and a key of a scheme the synchronizer does not accept.

The synchronizer must hold the new key before it rotates, and keeps the old one for requests still in flight:

```sh
altcanton-sync ... --topology-keypair topology-a.json --next-topology-keypair topology-a2.json
just topology <synchronizer-url> add domain-key <topology-a2-key>
```

The admin call refuses a rotation to a key the synchronizer does not hold, and co-signs with the new key itself; a `--sign` with the new key's file co-signs from the client instead. A chain synchronizer's topology key is its Solana keypair, so it does not rotate until stage B2 separates the two, and `--next-topology-keypair` is refused there. A root replayed after a rotation is a new request at a new sequence, so the mediator signs its remembered outcome again under the key in force there.
