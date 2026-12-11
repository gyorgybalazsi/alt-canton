# Party keys and signing

Every message that speaks for someone is signed: a request by the participant that submits it, a response by the participant that sends it, and a verdict or settlement notice by the domain's topology key. Recipients check each signature against a key the [topology ledger](topology.md) holds. A party may also keep its own key outside every participant; it is then **external**, and nothing is submitted in its name without its signature.

## The problem

Before this piece three identities were claimed and never proven: who sent a request, which parties it was for, and who sent a response or a verdict. Any member could submit for another's party, answer under another member's name, or forge a verdict.

## Keys

A key is Ed25519 or ML-DSA-65, and every key and signature names its scheme. A key travels and is stored as its scheme's tag beside its bytes, and a signature as its tag, the fingerprint of the key that made it, and its bytes. A verifier refuses a signature whose scheme or fingerprint is not its key's, so adding a scheme is a new tag, not a new message shape. Tag 0 is refused, so a dropped field never reads as ed25519. This is the [crypto agility design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/285-crypto-agility.md); its stages B2 (chain domains) and C (view encryption) are still to come.

**ML-DSA-65** (FIPS 204, stage B) is the post-quantum scheme, Canton's choice too: a 1952-byte public key and a 3309-byte signature, against Ed25519's 32 and 64. A node signs the 32-byte hash with the empty context string in FIPS 204's hedged mode, which draws fresh randomness for every signature; only tests sign deterministically. Verification is the same for both modes. The implementation is RustCrypto's `ml-dsa`, behind `altcanton_validation::signature` alone. A key file is a Solana keypair file for an Ed25519 key, or `ml-dsa-65:<seed hex>` for an ML-DSA-65 key, which `altcanton-wallet keygen --scheme ml-dsa-65` writes; the participant's `--signing-keypair`, the synchronizer's `--topology-keypair` and `--next-topology-keypair`, the wallet and `altcanton-topology --sign` read either. A domain's genesis topology key must be Ed25519, the one scheme a domain accepts before any `DomainParameters`, so a domain moves to ML-DSA-65 in steps: it accepts ML-DSA-65, each member, external party and the topology key rotates, and then it retires Ed25519. A participant whose member key rotates restarts with its new key file. A chain domain's keys stay Ed25519 until stage B2.

| Key | Held by | Signs |
|---|---|---|
| Member key | each participant, registered on each domain it joins | its requests and responses |
| Topology key | the synchronizer, one per domain | topology transactions, verdicts, settlement notices |
| Party keys (optional) | an external party's wallet | requests in that party's name, as many keys as its threshold |

A party id is `name::fingerprint`, naming the key that created the party: its own for an external party, its first host's member key for a local one. This follows Canton's `name::namespace` shape. The fingerprint hashes the key's scheme tag with its bytes, so two keys of different schemes never share one.

## Key sets and hybrids

An external party holds a **set of keys with a threshold**, as Canton's `PartyToKeyMapping` does. A request, or an unassignment, in its name needs signatures by `threshold` distinct keys of the set, each of a scheme the domain accepts. Check 0 counts them, and the participant counts them the same way before it orders anything. The wallet signs with every key it is given (`altcanton-wallet` takes its keypair files comma-separated). A signature by a key whose scheme the domain has retired is refused, even when the other keys meet the threshold, so a wallet drops a key once its scheme is retired.

- **A hybrid is a set whose threshold is its size**, with keys of different schemes. A party holding an Ed25519 key and an ML-DSA-65 key at threshold 2 stays safe while either scheme holds.
- **At threshold 1 the same set is only as strong as its weakest scheme.** A forged signature under that scheme both signs requests and passes the rotation rule, so it can drop the other key. That is the natural state halfway through a migration.
- **A rotation needs every new key and the current set's threshold**, so a leaked topology key alone cannot re-key a party. The party's id stays the same across a rotation: it names the key that created the party, which a later set may drop.
- `altcanton-topology ... add party-key <party> <key>,<key> [--threshold <n>]` sets one; every key must sign when `--threshold` is left out.

## Signed messages

Every signature covers a hash that binds the **domain**, so a signature made for one domain never verifies on another.

| Message | Signed by | Covers |
|---|---|---|
| Confirmation request | the submitting participant | domain and root hash |
| External party's approval | the party's key | domain and root hash, under its own tag |
| Confirmation response | the responding participant | domain, sender and every field |
| Verdict, settlement notice | the topology key | domain and every field |

The root hash commits to every view, the submitter list and the transaction's [ledger time](../theory/ledger-time.md), so one signature covers the whole transaction.

- **Every recipient** runs **check 0** before its view checks: the request signature verifies against the sender's member key, the sender hosts every submitter (a local one with `submit` permission, an external one with any), and every external submitter signed with its threshold of keys. A failure rejects every view under `submitter_authentication`.
- **The mediator** verifies the request, and each response against its sender's key; a bad response is ignored, so a forged answer cannot count.
- **Every participant** verifies a verdict against the topology key before applying it.

Keys are read as of the request's own sequence. Nothing already applied is re-judged after a revocation.

## External parties and the wallet

An external party's key never reaches a participant. It submits in two steps:

```text
 wallet                        participant (host)                  domain
 Prepare(commands) ----------> interpret, decompose, keep request
                   <---------- root hash, domain, views
 recompute the root hash from the views; sign it with the party key
 Execute(signature) ---------> attach it, sign as participant, order ---> check 0 everywhere
```

The wallet recomputes the root hash from the views and the ledger time it was shown, and refuses to sign if it differs. Reassigning an external party's contract works the same way. `altcanton-wallet` is the wallet, and `just party` wraps it:

```sh
just party keygen carol.json
just party allocate <participant-admin-url> carol.json carol
just party submit <participant-url> carol.json carol --create <module>:<template> amount=3
```

`allocate` onboards carol through her host's admin address, as [Allocating parties at runtime](party-allocation.md) describes; `just party register <sync-url> carol carol.json alice-node alice-node.json` is the older path through the synchronizer. The network demo's carol is an external party.

## Compared with Canton

Read against Canton's source on 2026-10-02. As in Canton, a participant signs the root hash of a local submission, a confirming participant signs its responses, the mediator signs its result, hosting needs consent from both sides, external parties submit through prepare and execute, and revoking a key does not undo what it validated. **Differences:** Canton's external party signs a transaction hash with metadata, here the root hash; Canton's mediator is a group with a threshold, here one topology key signs; with no namespaces, re-keying a party needs both the topology key and the party's current keys at their threshold; and a party keeps its id across a rotation, where a Canton party's root namespace key cannot rotate.

## Limits

- **An external party's hosts still confirm for it.** With one host, a dishonest host can approve or reject on the party's behalf. Accepted on 2026-10-02 and closed by [multi-host parties](multi-host-parties.md): hosted on several participants at a threshold, the party needs that many of them to agree.
- A lost party key is unrecoverable.
- A leaked topology key can still admit new members and sign verdicts.
- The wallet recomputes the root hash but does not re-run the commands.
- The transport is not authenticated: reading a member's envelopes needs encryption, not signatures.

## Further reading

- [Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-piece-5-party-keys-design.md), decisions K3 to K13, and the [Canton reading](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-10-02-altcanton-canton-party-keys-reading.md)
- [`signature.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/signature.rs), [`wallet.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/wallet.rs)
- PRs [#191](https://github.com/gyorgybalazsi/alt-canton/pull/191) to [#196](https://github.com/gyorgybalazsi/alt-canton/pull/196)
