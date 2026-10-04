# Party keys and signing (piece 5)

Every message that speaks for someone is now signed: a confirmation request by the participant that submits it, a response by the participant that sends it, and a verdict or settlement notice by the domain's topology key. Recipients check each signature against a key the topology ledger holds, so no process can speak for a participant or a party whose key it does not have. A party may also hold its own key outside every participant; it is then **external**, and nothing can be submitted in its name without its own signature.

## The problem

Before piece 5, three identities were claimed and never proven:

- **Who sent a request.** The gRPC sequencer took the sender's name as the client wrote it.
- **Which parties a request is for.** A participant could name any submitter, and no check asked whether it actually hosts that party.
- **Who sent a response or a verdict.** The mediator credited a response to whichever participant it claimed to come from, and a participant accepted a verdict because the sender's name matched the mediator's.

Any member could therefore submit for someone else's party, answer under another member's name, or forge a verdict. The topology itself was guarded by a single key, so a leak of that key could rewrite who hosts whom.

## Keys in the topology

Every key is ed25519. The topology ledger (piece 3) now holds:

| Key | Who holds it | What it signs |
|---|---|---|
| Member key | Each participant, one per process, registered on every domain it joins | Its requests and its responses |
| Topology key | The synchronizer, one per domain | Topology transactions, verdicts, settlement notices |
| Party key (optional) | An external party's own wallet | Requests submitted in that party's name |

On a gRPC domain a participant's member key is its `--signing-keypair`; on a chain domain its Solana `--keypair` is that key.

**Topology changes need two-sided consent.** A topology transaction carries the topology key's signature plus co-signatures from the owners it affects:

| Change | Must be signed by |
|---|---|
| Admit a member | Topology key and the member's new key (plus its old key on rotation) |
| Host a party | Topology key, the hosting participant, and the party's key if it is external |
| Unhost a party | Topology key and **either** the participant or the external party |
| Register or rotate a party key | Topology key and the new key (plus the current key on rotation or removal) |

A transaction missing a required signature, or carrying one nobody asked for, is refused. A party's key must be registered before its first hosting, so a local party never turns external under a host that did not agree. The upshot: **a leaked topology key alone can no longer move, unhost or re-key anyone who holds a key.**

## Party ids name their creator

A party id is `name::fingerprint`, where the fingerprint is a hash of a key:

- An **external** party's fingerprint is its own key's.
- A **local** party's fingerprint is the member key of the participant that first hosts it.

The topology refuses a party whose id is not in that shape, or whose fingerprint does not match the key that creates it. The id never changes afterwards, through key rotations or anything else. This follows Canton's `name::namespace` shape, with the host's member key standing in for Canton's namespace key.

## Signed protocol messages

Every signature is over a hash that binds the **domain**, so a signature made for one domain never verifies on another.

| Message | Signed by | Covers |
|---|---|---|
| Confirmation request | Submitting participant | Domain and root hash |
| External party's approval | The party's own key | Domain and root hash, under a separate tag |
| Confirmation response | Responding participant | Domain, sender and every field of the response |
| Verdict / settlement notice | Domain's topology key | Domain and every field of the verdict or notice |

The root hash already commits to the submitter list and every view, so one request signature covers the whole transaction.

**Who checks what:**

- **Every recipient** runs a new **check 0** before the per-view checks: the request signature verifies against the sender's member key; the sender hosts every submitter; every external submitter signed, and no one else did. A failure rejects every view under `submitter_authentication`.
- **The mediator** verifies the request signature before it looks at the tree, and each response against its sender's key. A response with a bad signature is ignored, so a forged answer cannot count.
- **Every participant** verifies the verdict and settlement notice against the topology key before applying them.

Keys are read **as of the request's own sequence**. A participant that rotates its key mid-request still answers under the old key and is accepted; nothing already applied is re-judged after a revocation.

## External parties and the wallet

An external party's key never reaches a participant. The participant refuses an ordinary submission for it, and it submits in two steps instead:

```text
 wallet                            participant (host)                 domain
 ------                            ------------------                 ------
 Prepare(commands) ------------->  interpret, decompose, keep request
                   <-------------  root hash, domain, views
 recompute root hash from views
 sign it with the party key
 Execute(signature) ------------>  attach party signature,
                                   sign as participant, order  -----> check 0 at every recipient
```

The wallet does not take the participant's word for the root hash: it recomputes it from the views it was given and refuses to sign if they disagree. Reassigning an external party's contract works the same way (`PrepareReassign` / `ExecuteReassign`); the party signs the unassignment, and the assignment is bound to it.

The `altcanton-wallet` binary is the wallet, and `cargo xtask party` wraps it:

```sh
cargo xtask party keygen carol.json
cargo xtask party id carol carol.json           # prints carol::<fingerprint>
cargo xtask party register http://127.0.0.1:<sync-port> carol carol.json alice-node alice-node.json
cargo xtask party submit http://127.0.0.1:<participant-port> carol.json carol \
    --create <module>:<template> amount=3
cargo xtask party reassign http://127.0.0.1:<participant-port> carol.json carol <contract-id> domain-b
```

`register` orders the party's key and then its hosting, with the party's key consenting to both and the host's key to the hosting. The Layer 3 demo's carol is an external party; see [Running the demos](../solana/demos.md).

## Design decisions in brief

| Id | Decision |
|---|---|
| K3 | Protocol messages are signed end to end by member keys, rather than only authenticating the transport. |
| K4 | Party keys exist and are optional: with a key a party is external, without one its host speaks for it. |
| K5 | An external party's key lives in its wallet; submission is `Prepare` then `Execute`. |
| K6 | A party key is registered with the topology key and the new key; rotation and removal also need the current key. A hosted local party cannot later turn external. |
| K7 | Membership and hosting need two-sided consent; either side may unhost alone. |
| K8 | Co-signatures are gathered off the ledger; there are no stored proposals. |
| K9 | Each signature covers a canonical hash that binds the domain, never protobuf bytes. |
| K10 | Recipients run check 0; the mediator checks requests and responses; participants check verdicts. |
| K11 | The mediator signs with the domain's topology key, not a separate mediator key. |
| K12 | Party keys are per domain, and party ids are `name::fingerprint`. |
| K13 | For reassignment, the external party signs the unassignment and a participant signs both halves. |

## Compared with Canton

Read against Canton's source on 2026-10-02. As in Canton, a participant signs the root hash of a local submission, a confirming participant signs its responses, the mediator signs its result, a local party's authority is its host's, hosting needs consent from both sides and either side may unhost, external parties submit through prepare and execute, and revoking a key does not undo what it already validated.

Differences, each for a stated reason:

- **Canton's external party signs its own transaction hash**, built from the transaction and its metadata; here it signs the root hash, which already covers every view and the submitter list.
- **Canton's mediator is a group with a signing threshold**; here one topology key signs.
- **Canton has namespaces**, and a party's key changes need only its namespace; here, with no namespaces, the topology key and the party's current key are both required, so a leaked topology key alone cannot re-key a party.
- **Canton's external parties hold a threshold key set and may have several confirming hosts**; here a party has one key and one host.

## Limits

- **An external party's host still confirms for it.** With one host per party, a dishonest host can approve or reject a view on the party's behalf. The party's key controls what is submitted in its name, not what its host confirms. Accepted on 2026-10-02 for a later multi-host piece; Canton closes it with several hosts and a threshold.
- **A lost key is unrecoverable.** A party cannot rotate or remove a key it no longer holds.
- **A leaked topology key** can still admit new members and parties, and sign verdicts.
- **The wallet trusts the views it is shown.** It recomputes the root hash but does not re-run the commands, so it cannot tell whether the views are what the commands produce.
- **The transport is not authenticated.** Anyone can still subscribe under a known name and read that member's envelopes; that needs encryption, not signatures.

## Further reading

- [Piece 5 design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-5-party-keys-design.md)
- [Canton's signatures and party keys: a reading](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-10-02-altcanton-canton-party-keys-reading.md)
- [`signature.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/signature.rs)
- [The wallet](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/wallet.rs)
- [PR #191: the design and the Canton reading](https://github.com/gyorgybalazsi/alt-canton/pull/191)
- [PR #192: keys in the topology ledger](https://github.com/gyorgybalazsi/alt-canton/pull/192)
- [PR #193: signed requests, responses and verdicts](https://github.com/gyorgybalazsi/alt-canton/pull/193)
- [PR #195: `name::fingerprint` ids and external parties](https://github.com/gyorgybalazsi/alt-canton/pull/195)
- [PR #196: signed reassignments](https://github.com/gyorgybalazsi/alt-canton/pull/196)
