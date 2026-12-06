# #285 — Cryptographic agility and post-quantum readiness

**Issue:** [#285](https://github.com/gyorgybalazsi/alt-canton/issues/285). If elliptic-curve
cryptography broke tomorrow, alt-canton would have no way out. Every key and signature is
Ed25519, fixed in the types and on the wire. Every view crosses the ordering service in
plaintext.

**Status:** design, 2026-12-06. **György accepted every recommendation on 2026-12-06**: Q1 to Q11
in §7 are decided as recommended, view encryption (Q6) included.

**Sources.** Canton was read at `3694e3f` (2026-11-23), the commit the router and #245 designs
read. Paths are relative to `community/base/src/main/scala/com/digitalasset/canton/`, written
`B/`. We read alt-canton at `3c1f196` (main). On 2026-12-06 we also read the Canton 3.4
documentation at `docs.canton.network`, written `D/`:
- `global-synchronizer/reference/crypto-schemes`;
- `overview/learn/cryptographic-keys`;
- `global-synchronizer/production-operations/key-management`;
- `.../production-operations/pruning`;
- `overview/reference/pruning`.

Where the source and the documentation differ, we say so.

---

## 1. The problem, in one paragraph

The article the issue cites (Elsner, 3 December 2026) says a ledger survives a sudden break of
elliptic curves only if four things hold **before** the break:

1. It supports several signature schemes built on different hardness assumptions.
2. It can add a scheme without protocol surgery, with room for post-quantum signature sizes.
3. It can require two signatures of different schemes at once (a hybrid).
4. It limits "harvest now, decrypt later": need-to-know delivery, encryption, and pruning by
   intermediaries.

alt-canton meets none of them except need-to-know delivery. This design changes that. We follow
Canton's structure wherever Canton has one, and we depart from it in two places, each with its
reason (§4.6 and §4.7).

## 2. Inventory: every Ed25519 assumption

**Signatures.** All of them go through `ed25519-dalek` 2.2 (`altcanton-validation/Cargo.toml`),
except the Solana path in the last row.

| What is signed | Signer | Where in the code |
|---|---|---|
| Topology transaction | domain topology key | `altcanton_validation::topology::{sign, verify}` |
| Topology co-signature (consent, K7/K8) | member key, party key | `topology::{co_sign, check_co_signatures}`; `CoSignature = ([u8; 32], [u8; 64])` |
| Confirmation request (`request_signature`) | submitting participant's member key | `signature::{request_hash, sign}`; carried on every `ViewEnvelope` and on the `InformeeTree` |
| External party's approval (K4) | the party's own key | `signature::party_hash`; `PartySignature`; `ReassignmentEnvelope.party_signature` (one optional field); `altcanton-participant::wallet` |
| Confirmation response | confirming participant's member key | `signature::sign_response` |
| Verdict and settlement notice (K11) | domain topology key | `signature::{sign_verdict, sign_notice}` |
| ACS commitment | participant's member key | `signature::sign_commitment`; `commitment::check_received` |
| Relay `Store` and `Fetch` | member key | `altcanton_chain::relay` (`signature_of`, `MemberKeys`) |
| Relay receipt | relay key | verified on-chain by Agave's ed25519 precompile (`solana-programs/ordering/.../lib.rs`, `altcanton_chain::solana`) |

**Types.** Keys are `[u8; 32]` and signatures `[u8; 64]`, with no scheme tag:
- `altcanton-model::topology`: `Mapping::Member { key: Option<[u8; 32]> }`,
  `Mapping::PartyKey { key: [u8; 32] }`, `Consent { all, any }` as sets of `[u8; 32]`, and
  `party_key`, `member_key` and `members` all return them.
- `altcanton-validation`: `signature::Signature = [u8; 64]`, `topology::SigningKey` re-exported
  from `ed25519_dalek`, and `TopologyCheckError::{UnexpectedSignature, BadCoSignature}` carry a
  `[u8; 32]`.
- `altcanton-participant`: `config.rs`'s `topology_key: Option<[u8; 32]>` and
  `run.rs`'s `default_route(.., topology_key: [u8; 32], signer: Arc<SigningKey>)`.
- `altcanton-sync`: `topology.rs` and `testing.rs` hold `key: [u8; 32]`. `on_chain::genesis`
  takes one. The `altcanton-topology` binary (`src/bin/topology.rs`) parses keys as 32 bytes.
- `altcanton-chain::relay`: `MemberKeys::keyed` maps each member's 32-byte key, read as a Solana
  address, to its id. The reader and the relay use it to attribute a batch to a member.

**Verification.** The topology key's signature goes through `ed25519_dalek`'s plain `verify`
(`altcanton-validation::topology::verify`). Every other signature, co-signatures included, goes
through `verify_strict`.

**Store.** `altcanton-view` keeps the signatures so that `rebuild_topology` and the evidence
reads can check them again:
- topology co-signatures, as 96-byte `key ‖ signature` records (`topology.rs`,
  `co_signatures_bytes`);
- party evidence, as concatenated 64-byte signatures (`pipeline.rs`);
- ACS commitment signatures (`commitment.rs`).

**Wire.** Every length is fixed, and the codecs check it:
- `topology.proto`: `Member.key`, `PartyKey.key`, `CoSignature.key` (32 bytes), and
  `TopologyTransaction.signature`, `CoSignature.signature` (64 bytes).
- `confirmation.proto`: every `request_signature` and `signature` field, and
  `PartySignature.signature`. `altcanton_proto::confirmation::sig_of` demands 64 bytes.
- `commitment.proto` (64 bytes) and `relay.proto` (`altcanton_chain::relay::signature_of`, 64).

**Key files.** `--signing-keypair` (participant) and `--topology-keypair` (synchronizer) are Solana
keypair files, and `--topology-key` is 32 bytes of hex. The wallet binary loads one keypair. On a
chain domain one Solana keypair does several jobs at once:
- A participant's member key **is** its Solana keypair (`altcanton-participant/src/main.rs`), so
  one key pays Solana fees and signs protocol messages.
- The synchronizer's `--keypair` is at once:
  - the domain's topology key (T6);
  - the mediator's genesis member key (`on_chain::genesis`);
  - the counter's `mediator`, the only signer the ordering program lets release locks
    (`altcanton-ordering/src/lib.rs`).

**Identity.** A party id is `name::fingerprint`, with `fingerprint(key: &[u8; 32])` =
`SHA-256(FINGERPRINT_DS ‖ key)` (`altcanton-model::ids`, K12). The hash names no scheme. **An
external party's key rotation keeps its id** (`topology.rs`, "A rotation keeps the id it had").
**A local party is different.** `Topology::owner_latest` finds its owner each time as the active
member whose **current** key has the fingerprint in the party id. A host that rotates its member
key therefore orphans every local party it created. After the rotation, every change that needs
the owner fails `NoOwner`: a threshold change, a permission upgrade, re-hosting after a remove.
That is harmless while nobody rotates. It blocks the migration §4 proposes.

**Single points.** A domain has **one** topology key. Nothing can rotate it, and losing it
freezes the domain's topology (`docs/book/src/pieces/topology.md`, limits). It signs every
topology transaction and every verdict. Once Ed25519 is forgeable, whoever holds a forging
capability holds the domain.

**Encryption.** There is none. `sequencer.proto`'s `Envelope { recipients, payload }` carries a
`ViewEnvelope` as plain bytes. The gRPC synchronizer, the relay's batch directory and anyone on
its plaintext transport see every payload. The mediator gets only the `InformeeTree`: hashes and
informee names, no content (`confirmation.proto`, the opening comment). That already matches
Canton.

**Retention.** The relay keeps every batch forever (#128). Participants keep their whole
history (#254).

**Hashes.** SHA-256 (`canon.rs`, `hash.rs`, `ids.rs`) and BLAKE3 (`LtHash16Blake3`). Grover's
algorithm only halves their security, so 256-bit hashes need no change. Every domain separator
ends in `-v1` or `-v2`, which gives a migration path if one is ever needed.

## 3. What Canton does

**Schemes are named on every key and signature.** `B/crypto/Signing.scala`:
- `SigningKeySpec`: `EcCurve25519`, `EcP256`, `EcP384`, `EcSecp256k1`, and `MlDsa65` (FIPS 204).
  The comment marks ML-DSA-65 "experimental until we have more confidence in the security of the
  scheme and its implementation".
- `SigningAlgorithmSpec`: `Ed25519`, `EcDsaSha256` (P-256 or secp256k1), `EcDsaSha384`, and
  `MlDsa65`. Each declares the key specs it accepts and an `approximateSignatureSize`: 64, 64,
  96 and **3309** bytes.
- `Signature(format, signature, signedBy: Fingerprint, signingAlgorithmSpec, signatureDelegation)`.
  A signature names the key that made it, because an owner can hold several keys.
- **There is no RSA signing.** `Signing.scala` never mentions RSA, and `D/crypto-schemes` lists
  RSA-2048 for encryption only. The article's "RSA" applies to encryption alone.
- **ML-DSA is in the source but not yet in a release.** `D/crypto-schemes` lists Ed25519,
  EC-DSA-SHA256 and EC-DSA-SHA384, and no ML-DSA. So ML-DSA-65 at `3694e3f` is unreleased as well
  as "experimental". The article's "being added" matches this.
- **The defaults** (`D/crypto-schemes`) are Ed25519 for signing and ECIES P-256 for encryption
  under the software provider, and ECDSA P-256 and RSA-2048 under AWS or GCP KMS. AES-128-GCM and
  SHA-256 are "the only supported" symmetric scheme and hash, and are not configurable.

**A fingerprint hashes the key's encoding.** `B/crypto/CryptoKeys.scala`, `Fingerprint.create`:
SHA-256 under `HashPurpose.PublicKeyFingerprint`, over the key's bytes. Canton now stores keys as
DER `SubjectPublicKeyInfo`, which contains the algorithm's OID, so the fingerprint binds the
scheme. Ed25519 keys keep their raw-bytes fingerprint for backwards compatibility
(`dataForFingerprintO`).

**A synchronizer fixes its accepted schemes when it is created.** `B/protocol/SynchronizerParameters.scala`,
`StaticSynchronizerParameters`: `requiredSigningSpecs`, `requiredEncryptionSpecs`,
`requiredSymmetricKeySchemes`, `requiredHashAlgorithms`, `requiredCryptoKeyFormats` and
`requiredSignatureFormats`, "to be supported by all synchronizer members". They are **static**:
to change them, Canton creates a new physical synchronizer and upgrades onto it. Each node
chooses from its configured set with `CryptoSchemes` (`B/crypto/CryptoSchemes.scala`, a
`default` and an `allowed` set per kind). `D/key-management` puts it this way: "Every
Synchronizer imposes a minimum set of cryptographic schemes that its members must support". A
node that does not support that set cannot connect.

**A party cannot leave its root key.** A Canton namespace "is the hash of its root key"
(`D/cryptographic-keys`), and a party id names its namespace. Node keys and intermediate
namespace keys rotate (`rotate_node_keys`, `rotate_node_key`, and a new `NamespaceDelegation`
before the old one is revoked). **"You cannot rotate the root namespace key."** To stop using
one, "create a new namespace, new parties and participants in that new namespace, and transfer
the contracts to the new parties" (`D/key-management`). That is the article's "move by an
ordinary transfer". Canton protects the root key by keeping it offline and doing daily work with
intermediate keys.

**Keys live in topology, several per owner.**
`B/topology/transaction/TopologyMapping.scala`:
- `OwnerToKeyMapping(member, keys)` holds a member's signing **and** encryption keys, a non-empty
  list of up to `maxSigningKeysPerEntity`. Any one of the signing keys signs; there is no
  threshold.
- `PartyToKeyMapping(party, signingKeysWithThreshold)` holds an external party's keys **with a
  threshold**: k of n keys must sign.
- `NamespaceDelegation` and `DecentralizedNamespaceDefinition(threshold, owners)` let a
  namespace delegate to other keys, and let a synchronizer's owners be a group.
- Keys rotate by adding the new key to the mapping and then removing the old one.

**Canton has no hybrid signature scheme.** No composite spec exists in `crypto/`. A party's
threshold over keys of different specs is the closest equivalent: two keys at threshold 2 means
both must sign.

**Session signing keys.** `SignatureDelegation(sessionKey, validityPeriod, signature)` lets a
long-term key, for example one in a KMS, authorize a short-lived key for protocol messages.
`MultiHashSignature` signs one Merkle root over several hashes, so a single signature covers
many messages.

**Views are encrypted.** `B/protocol/messages/EncryptedViewMessage.scala`:
- The views going to one recipient set are compressed (zstd) together and encrypted as **one**
  ciphertext (`EncryptedMultipleViews`). The key is derived from fresh randomness
  (`viewEncryptionScheme: SymmetricKeyScheme`, `Aes128Gcm`). The message carries their
  `viewHashes` beside it.
- The randomness is encrypted once per recipient participant under that participant's
  encryption key (`viewEncryptionKeyRandomness`, the `sessionKeyLookup` on the wire).
- It is cached per recipient tree (`ConfirmationRequestSessionKeyStore`), so later views to the
  same recipients skip the asymmetric step.
- The sequencer sees recipients, view hashes and ciphertext.

**Canton's asymmetric encryption is not post-quantum.** `B/crypto/Encryption.scala` offers
`EciesHkdfHmacSha256Aes128Cbc` (P-256) and `RsaOaepSha256` (RSA-2048), and nothing else. No
ML-KEM exists at `3694e3f`. A quantum adversary who records Canton's sequencer traffic today can
decrypt it later. **The article's credit to Canton holds for signing agility, but not for
harvest-now-decrypt-later.**

**Pruning is the operator's schedule.** `DatabaseSequencerPruningScheduler` and
`MediatorPruningScheduler` prune to `clock.now - pruningSchedule.retention`, from a configured
schedule. The source sets no default. **The article's 30 days is the Global Synchronizer's.**
`D/overview/reference/pruning` says a sequencer prunes ordering-layer data once its retention
window elapses, and that "Super Validator nodes default to 30 days". A sequencer otherwise keeps a
member's data until that member acknowledges it. Participant pruning is the operator's schedule
too; the guide's example retention is 90 days.

**Session encryption keys** (`D/cryptographic-keys`) are reused only for the same recipients, and
only while those recipients' public encryption keys have not been rolled. They live in memory for
a configurable lifetime. Encryption keys exist "so that Sequencer Nodes do not see the contents
of transaction views".

## 4. The design

### 4.1 Scheme-tagged keys and signatures (A1)

`altcanton-model` gains the crypto vocabulary, as plain data with no I/O and no crypto crate:

```rust
pub enum SigningScheme { Ed25519, MlDsa65 }           // closed; a new one is a new variant
pub struct PublicKey { scheme: SigningScheme, bytes: Vec<u8> }   // length checked per scheme
pub struct Signature { scheme: SigningScheme, signed_by: Fingerprint, bytes: Vec<u8> }
```

Every `[u8; 32]` key and `[u8; 64]` signature in §2 becomes one of these: the topology mappings,
`Consent`, the error variants, the configuration and the wire. `altcanton-validation::signature`
keeps one `verify(key, hash, sig)` entry point. It dispatches on the scheme, and it refuses a
signature whose scheme differs from its key's. As in Canton, `signed_by` names the key, so an
owner with several keys is checked against the one that signed (§4.4).

**On the wire**, `message PublicKey { uint32 scheme = 1; bytes key = 2; }` and
`message Signature { uint32 scheme = 1; bytes signed_by = 2; bytes signature = 3; }`. Scheme 0
is refused, so a dropped field fails to decode rather than reading as Ed25519. This follows the
`op` and `permission` rule in `topology.proto`. Each scheme's exact lengths are checked at
decode, which keeps the self-defending property the measurement discipline relies on.

**A co-signature names its key by fingerprint** when topology already holds that key, and carries
the whole key only when the key is new: the new key of an admission or a rotation, which must prove
possession. **Ed25519 verification is `verify_strict` everywhere**, the topology key's included.
The stored encodings in §2 (`key ‖ signature` records, concatenated signatures) become
length-prefixed `canon.rs` records. A topology store or evidence written before the change is
rebuilt, not read (Q7).

### 4.2 Fingerprints bind the scheme (A2)

`fingerprint(key: &PublicKey)` = `SHA-256(FINGERPRINT_DS_V2 ‖ scheme tag ‖ len ‖ key bytes)`,
through `canon.rs`'s writer. This is Canton's outcome (an SPKI OID inside the hashed bytes)
without DER. A new separator joins `no_domain_separator_is_a_prefix_of_another`. Party ids keep
their shape, `name::<64 hex>`.

**A local party's owner is recorded, not searched for.** The fold notes which member created a
local party, the one whose key the fingerprint named at the party's first hosting.
`owner_latest` then answers that member's **current** key. A host can therefore rotate without
orphaning its parties (§2, Identity). An external party already works this way, through its
`PartyKey`.

### 4.3 The domain says which schemes it accepts (A3)

`DomainParameters` gains `signing_schemes` and `encryption_schemes`, both non-empty sets. The
fold refuses:
- a key, a co-signature or a party key whose scheme the domain does not accept at that sequence;
- removing a scheme while an active **member key or topology key** still uses it. The operators
  of those keys can rotate them, and this follows the guard against removing a member that still
  hosts a party;
- **re-adding a scheme once it has been removed.** A removal is a retirement. Without this rule,
  anyone who reaches the unauthenticated admin endpoint could put a broken scheme back, because
  the topology key alone sets the domain parameters.

**An external party's key does not block a retirement.** Its removal needs its own signature
(`consent`), so one abandoned party could otherwise keep Ed25519 alive forever. Once its scheme
is retired, the key verifies nothing. The party can no longer submit, confirm or rotate, so its
contracts freeze, as they would if it lost its key. After a break, that is the outcome we want,
because its key has to be presumed forged.

Every check in §2 reads the sets as of its own sequence, as `ledger_time_tolerance` is read
today.

**The migration has to finish before a break.** Consent, not the topology key, protects a
rotation. Once Ed25519 is forgeable, an attacker who forges a member's or party's Ed25519 key
can rotate it to the attacker's own ML-DSA key. **The emergency path is retirement.** Removing
Ed25519 freezes every key that has not moved and stops the forgeries. Nothing can restore those
keys, because nothing on the ledger can tell the owner from the forger. A topology key that is
still Ed25519 at the break is worse, since it signs verdicts. A domain should therefore rotate
its topology key first.

**This departs from Canton, on purpose (Q3).** Canton's set is static and changes through a new
physical synchronizer. alt-canton has no synchronizer upgrade, so a static set would mean
retiring Ed25519 by building a new domain and reassigning every contract onto it. A dynamic
parameter lets the same domain move: add ML-DSA, let every key rotate, then remove Ed25519.

### 4.4 Rotation and hybrids (A4)

**Rotation keeps a party's id here, where Canton makes a new party.** A Canton party id is
bound to a root key that cannot rotate (§3), so leaving a scheme means new parties and a transfer
of every contract. alt-canton has no namespaces. Piece 5 already lets an external party rotate in
place, under its current key's consent. This design extends that to local parties through the
recorded owner (§4.2). Before a break the two approaches give the same result: only the key's
holder can move. After a break they also agree: neither can tell the owner from a forger, so a
Canton party whose root key is still Ed25519 is lost, as a key that §4.3's retirement freezes is
here. Rotating in place spares every application a transfer, which is the reason for the
difference (Q10).

- **Member keys** rotate today with the old and new keys co-signing (`consent`, K7). That works
  unchanged across schemes. With §4.2's recorded owner, a rotation also keeps every local party
  id, so nobody has to move contracts. That is the "move by a transfer" path, done in place.
- **Party keys become a set with a threshold**, as in Canton's `PartyToKeyMapping`. Every
  external signature becomes a list per party: `PartySignature` on a `ViewEnvelope` and
  `ReassignmentEnvelope.party_signature`. Check 0 counts the distinct keys that verify. A rotation
  needs the threshold of the current set plus every new key, which generalizes today's "the
  current one and the new one". The wallet signs with as many keys as the threshold asks.
- **A hybrid is a set whose threshold equals its size**, with keys of different schemes. A party
  holding one Ed25519 key and one ML-DSA key at threshold 2 is safe as long as either scheme
  holds. **At threshold 1 the same set is only as strong as Ed25519.** A forged Ed25519
  signature then both signs and passes the rotation rule, so it can drop the ML-DSA key. That
  is the natural state halfway through a migration, and the book has to say so.
- **The topology key becomes rotatable**, which it is not today. A `DomainKey` mapping, signed
  by the current topology key and co-signed by the new one, takes effect from the next sequence.
  Verdicts and notices are then checked against the key in force at their sequence.
  `--topology-key` names only the genesis key. Without this step, the one key that signs all
  topology and every verdict could never leave Ed25519 (Q5).
- **Member keys and the topology key stay single keys**, rotated as above. Canton's
  `OwnerToKeyMapping` allows several member keys, but with no threshold, so any one key signs.
  That helps operations but gives no hybrid. A hybrid topology key, a threshold set as in
  Canton's `DecentralizedNamespaceDefinition(threshold, owners)`, is the natural next step for
  the most valuable key. It is Q4's alternative, not part of this build.

### 4.5 ML-DSA-65 (B)

We add `MlDsa65`, Canton's choice and FIPS 204's middle level: a 1952-byte public key and a
3309-byte signature. We sign the 32-byte hash, as for Ed25519, with the empty context string.
**Nodes sign in FIPS 204's hedged (randomized) mode**, its default, because it resists fault
and side-channel attacks better than the deterministic mode. Only tests use the deterministic
mode, so that their signatures are stable, and verification is the same for both. The crate
stays behind
`altcanton-validation::signature`, so switching implementations later changes one file (Q2).
`aws-lc-rs` is already in `Cargo.lock` (1.19 on crates.io), and RustCrypto's `ml-dsa` is at
0.1.2. We will check both for a stable ML-DSA API at build time, and nothing here depends on
which one we pick.

**Level.** ML-DSA-65 is NIST security category 3, which Canton chose too. The NSA's CNSA 2.0 suite
asks national security systems for category 5: ML-DSA-87 (2592-byte key, 4627-byte signature)
and ML-KEM-1024. The scheme tag makes either a later variant, not a redesign.

**Diversity among post-quantum schemes.** ML-DSA and ML-KEM both rest on module lattices, so one
cryptanalytic advance on lattices would break both. For keys that sign rarely and live long,
current guidance favours SLH-DSA (FIPS 205), which rests only on the hash function. The topology
key is one: it signs a topology transaction and one verdict per request. SLH-DSA-128s has a
32-byte public key and a 7856-byte signature, and signs slowly. That cost matters for verdicts.
So SLH-DSA is a candidate for the topology key, part of a hybrid with ML-DSA (Q11).

`altcanton-contract` and the guests do not change: no guest signs or verifies anything.

### 4.6 View encryption (C), György's call (Q6)

The **option we recommend** is Canton's structure with a post-quantum KEM:
- `Mapping::Member` gains an `encryption_key`, as Canton's `OwnerToKeyMapping` holds both kinds.
  The participant sets it and co-signs it, as it does its signing key.
- `DomainParameters.encryption_schemes` (§4.3) names the KEMs the domain accepts.
- For each recipient set, the submitter compresses the views going to it and encrypts them as one
  ciphertext, as Canton's `EncryptedMultipleViews` does. It uses AES-256-GCM under a key derived
  from fresh 32-byte randomness. This covers `ViewEnvelope`s and `ReassignmentEnvelope`s alike: a
  reassignment's view carries the whole `InputContract`.
- **The ciphertext is bound to its place.** Its associated data is the domain, the root hash and
  the view hashes it claims to hold. A recipient recomputes the hash of every view it decrypts
  and rejects a mismatch. A synchronizer that swaps ciphertexts between views or requests is
  therefore caught.
- It encapsulates the randomness once per recipient participant, and caches the result per
  recipient set for the request, as `ConfirmationRequestSessionKeyStore` does.
- The KEM is the **hybrid X25519 + ML-KEM-768**, as **X-Wing**, the CFRG's specified combination of
  the two (draft-connolly-cfrg-xwing-kem). It stays secure if either half holds, and we invent no
  combiner of our own. X25519MLKEM768, the combination TLS deployments use, is the same pair of
  algorithms.
- `Envelope.recipients` and the `InformeeTree` stay in plaintext, so the synchronizer and mediator
  keep working as today.

**This departs from Canton's scheme choice, on purpose.** Canton's only options, ECIES P-256 and
RSA-2048, fall to a quantum adversary. Choosing them would encrypt against today's attacker and
leave the harvest-now threat, the one the issue is about, fully open. The structure is Canton's:
one ciphertext per recipient set, fresh randomness, per-recipient encapsulation, the cache, and
plaintext recipients. We use
AES-256 rather than Canton's AES-128 because Grover's algorithm halves symmetric key strength.

**What changes for the ordering service.** The gRPC synchronizer, the relay's disk and the
transport then see only ciphertext, recipients and sizes. A recipient that cannot decrypt (a
wrong key, a corrupt ciphertext) treats the view as malformed and rejects it with a new reason
code, as Canton does. The cost is one ML-KEM ciphertext (1088 bytes) plus 32 for X25519 per
recipient participant per request, plus 28 bytes of AEAD overhead per ciphertext. Compression
probably more than pays for that on views of any size; #274 measures it.

**What stays visible.** The recipients, each ciphertext's size and the request's timing stay
visible, as they do in Canton. The mediator's `InformeeTree` still names the informee parties.


The **alternatives** are to keep plaintext and document that whoever runs the ordering service
sees every payload, or to encrypt as Canton does, with classical ECIES.

### 4.7 The Solana ordering path stays Ed25519 (Q9)

Solana accounts, its transaction signatures and the relay receipt that the ordering program
checks through Agave's ed25519 precompile are all Ed25519. That is outside this repository's
control. A Solana transaction is limited to 1232 bytes, so it cannot carry a 3309-byte ML-DSA
signature. The chain sees only batch roots, so a break there lets an attacker forge ordering, not
read or sign ledger content. **Stage B2 keeps the damage to that**, by splitting every
protocol key from the Solana key that pays and orders:
- **Each member gets a separate `chain_address`.** On a chain domain, `Mapping::Member` gains a
  `chain_address` beside its signing key. The member co-signs it like its key. `MemberKeys` and
  the reader attribute orders by that address, no longer by the protocol key, so a participant
  can move its protocol key to ML-DSA while Solana still needs Ed25519.
- **The synchronizer's keypair keeps only its Solana jobs.** It stays the counter's fee payer and
  the `mediator` that releases locks. The topology key and the mediator's member key become keys
  of their own, so §4.4's `DomainKey` rotation reaches a chain domain too.
- **The relay's `Store` and `Fetch` signatures become agile**, like every other off-chain one.

A deployment that needs post-quantum ordering uses gRPC ordering. The book's Solana chapter says
so.

### 4.8 What this design leaves to other issues

- **Retention** is #128 (the relay) and #254 (participant pruning, gated by ACS commitments, as
  in Canton). Encryption (§4.6) shrinks what an unpruned relay exposes, but does not replace
  pruning.
- **Transport TLS** stays out, by the project's rule. With §4.6 the transport carries only
  ciphertext.
- **Session signing keys and multi-hash signatures** (Canton's `SignatureDelegation` and
  `MultiHashSignature`) wait for #274's numbers (Q8).
- **Hash agility.** Canton's `requiredHashAlgorithms` holds SHA-256 in practice, so we do not
  add an algorithm tag to hashes.

## 5. Sizes

These are per copy of a signature. A request's signature travels on every `ViewEnvelope` and on
the `InformeeTree`. That is at least one copy per recipient participant, plus one, and more when
a participant receives several envelopes.

| | Ed25519 | ML-DSA-65 | Hybrid party (both) |
|---|---|---|---|
| Public key | 32 B | 1952 B | 1984 B |
| Signature | 64 B | 3309 B | 3373 B |

For a two-participant transaction with two confirmers, nine signature copies travel: three of
the request, two responses, and a verdict and a notice to each of the two participants. They grow
from about 0.6 KB (9 × 64 B) to about 30 KB (9 × 3309 B). The topology ledger is folded by
every participant from sequence 0. Once everything is ML-DSA, each member key rotation adds
about 12 KB to it:
- the new key, 1952 B;
- the topology signature, 3309 B;
- the two co-signatures, 3309 B each, named by fingerprint as §4.1 says.

It would be about 16 KB if each co-signature carried its full key. We expect this to matter at Canton scale. **#274's harness measures
it before ML-DSA becomes any default**, and Canton's tools for it (one signature over a Merkle
root of many messages, short-lived session keys) are ready to bring in if the numbers call for
them.

## 6. Build plan

Each stage is one PR. The schedule stays György's.

| Stage | Content | Depends on |
|---|---|---|
| A1–A2 | `PublicKey`/`Signature`/`SigningScheme` in the model, on the wire and in every caller; fingerprint v2; Ed25519 only | — |
| A3 | `signing_schemes` domain parameter and its fold checks | A1 |
| A4a | Rotatable topology key (`DomainKey`) | A1 |
| A4b | Party key sets with a threshold, recorded local-party owner | A1 |
| B | ML-DSA-65 behind the verify dispatch; sizes measured with #274 | A1, A3 |
| B2 | Chain domains: `chain_address` per member; topology and mediator keys split from the synchronizer's Solana keypair | A1, A4a |
| C | View encryption, with `Member.encryption_key` and `encryption_schemes` (only if Q6 says so) | A1, A3 |

**Acceptance criteria for the build:**
1. No `[u8; 32]` key or `[u8; 64]` signature is left outside the Solana-only path. That covers
   the types in the model, validation, proto, config, the store encodings, the `altcanton-topology`
   CLI and the wallet.
2. A test rotates the following from Ed25519 to ML-DSA-65:
   - a member that created a local party, which can then still change that party's hosting;
   - an external party;
   - the topology key.

   It then removes Ed25519 from the domain's schemes and runs a transaction.
3. A test shows the fold refusing each of these:
   - a key of a scheme the domain does not accept;
   - removing a scheme that a member key or the topology key still uses;
   - re-adding a retired scheme.

   The same test shows that an external party left on a retired scheme can no longer submit.
4. A test shows check 0 refusing a hybrid party's request signed by only one of its two keys. A
   second test refuses the same for a reassignment that party submits.
5. A sabotage row: a verifier that ignores the scheme tag makes a test fail.
6. If Q6 is yes, tests show the following:
   - a recipient decrypts the synchronizer's stored bytes back to the views. A payload with an
     incompressible random marker does not appear in those bytes;
   - a recipient left out of the encapsulations rejects the view;
   - a ciphertext swapped from another request or view is rejected.
7. On a chain domain (B2), a test rotates a participant's protocol key to ML-DSA-65 and its
   orders are still attributed to it.
8. #274 reports the envelope and topology sizes with ML-DSA-65.

## 7. Questions for György

| # | Question | Recommendation |
|---|---|---|
| Q1 | Which signature schemes? | **Ed25519 and ML-DSA-65**, Canton's post-quantum pick. ECDSA adds hardware-module compatibility but no new hardness assumption, so it can come later. |
| Q2 | Which ML-DSA implementation? | Whichever of `aws-lc-rs` and RustCrypto `ml-dsa` has a stable API at build time, preferring `aws-lc-rs`, which is already a dependency. Its choice stays local to one file. |
| Q3 | Static or dynamic scheme set per domain? | **Dynamic, and a removal is final** (§4.3). External party keys do not block a removal; they freeze. This departs from Canton because we have no synchronizer upgrade. |
| Q4 | Hybrids where? | **Party key sets with a threshold**, as Canton's `PartyToKeyMapping`. No composite scheme. Member and topology keys stay single and rotatable. The alternative is a threshold set for the topology key, as Canton's `DecentralizedNamespaceDefinition`. |
| Q5 | Make the topology key rotatable? | **Yes**, through a `DomainKey` mapping signed by the old key and co-signed by the new one. |
| Q6 | **Encrypt views?** This changes what the ordering service sees. | **Yes, with Canton's structure and a hybrid X25519 + ML-KEM-768 KEM** (§4.6). The alternatives are plaintext (as today) or Canton's classical ECIES. |
| Q7 | Wire and store compatibility? | **A clean break.** Nothing outside this repo consumes the wire, so demo databases are rebuilt, not migrated. |
| Q8 | Session signing keys and multi-hash signatures? | **Not now.** Revisit if #274's numbers show signing cost or size dominating. |
| Q9 | Solana ordering? | **Accept that it stays Ed25519**. Split every protocol key from the Solana keypairs (B2), and document it. |
| Q10 | Keep a party's id across a key rotation, rather than Canton's new party plus transfer? | **Yes** (§4.4). Piece 5 already does this for external parties. It gives the same security, before and after a break, without a transfer. |
| Q11 | A hybrid for the topology key, beyond party keys? | **Yes, once A4a lands:** the topology key becomes a 2-of-2 set of ML-DSA-65 and SLH-DSA, so a lattice break alone does not reach it. Germany's BSI and France's ANSSI recommend hybrid signatures during the transition. Member keys stay single ML-DSA for now, because they sign every request and response. |
