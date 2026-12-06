# #285 — Cryptographic agility and post-quantum readiness

**Issue:** [#285](https://github.com/gyorgybalazsi/alt-canton/issues/285). If elliptic-curve
cryptography broke tomorrow, alt-canton would have no way out. Every key and signature is
Ed25519, fixed in the types and on the wire. Every view crosses the ordering service in
plaintext.

**Status:** design, 2026-12-06. Questions Q1 to Q9 in §7 wait for György. No code starts until
he merges this document.

**Sources.** Canton was read at `3694e3f` (2026-11-23), the commit the router and #245 designs
read. Paths are relative to `community/base/src/main/scala/com/digitalasset/canton/`, written
`B/`. We read alt-canton at `3c1f196` (main). We could not reach Canton's online documentation
during this shift, so every Canton claim below comes from the source.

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
| External party's approval (K4) | the party's own key | `signature::party_hash`; `PartySignature`; `altcanton-participant::wallet` |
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
  takes one.

**Wire.** Every length is fixed, and the codecs check it:
- `topology.proto`: `Member.key`, `PartyKey.key`, `CoSignature.key` (32 bytes), and
  `TopologyTransaction.signature`, `CoSignature.signature` (64 bytes).
- `confirmation.proto`: every `request_signature` and `signature` field, and
  `PartySignature.signature`. `altcanton_proto::confirmation::sig_of` demands 64 bytes.
- `commitment.proto` (64 bytes) and `relay.proto` (`altcanton_chain::relay::signature_of`, 64).

**Key files.** `--signing-keypair` (participant) and `--topology-keypair` (synchronizer) are Solana
keypair files, and `--topology-key` is 32 bytes of hex. On a chain domain, the member key
**is** the node's Solana keypair (`altcanton-participant/src/main.rs`), so one key both pays Solana
fees and signs protocol messages.

**Identity.** A party id is `name::fingerprint`, with `fingerprint(key: &[u8; 32])` =
`SHA-256(FINGERPRINT_DS ‖ key)` (`altcanton-model::ids`, K12). The hash names no scheme. **A
rotation keeps the id** (`topology.rs`, "A rotation keeps the id it had"), so a party can change
its key without changing its name. That matters below.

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
- **There is no RSA signing.** `Signing.scala` never mentions RSA. RSA appears only as an
  encryption scheme, so the article's "RSA" applies to encryption alone.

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
`default` and an `allowed` set per kind).

**Keys live in topology, several per owner.**
`B/topology/transaction/TopologyMapping.scala`:
- `OwnerToKeyMapping(member, keys)` holds a member's signing **and** encryption keys, up to
  `maxSigningKeysPerEntity`.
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
- Each view is compressed (zstd) and encrypted under a symmetric key derived from fresh
  randomness (`viewEncryptionScheme: SymmetricKeyScheme`, `Aes128Gcm`).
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
schedule. We found no 30-day default in the source. The article's "30 days by default" may come
from documentation or a deployment, which we could not reach.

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

### 4.2 Fingerprints bind the scheme (A2)

`fingerprint(key: &PublicKey)` = `SHA-256(FINGERPRINT_DS_V2 ‖ scheme tag ‖ len ‖ key bytes)`,
through `canon.rs`'s writer. This is Canton's outcome (an SPKI OID inside the hashed bytes)
without DER. A new separator joins `no_domain_separator_is_a_prefix_of_another`. Party ids keep
their shape, `name::<64 hex>`.

### 4.3 The domain says which schemes it accepts (A3)

`DomainParameters` gains `signing_schemes`, a non-empty set. The fold refuses:
- a key, a co-signature or a party key whose scheme the domain does not accept at that sequence;
- removing a scheme while an active member key, party key or topology key still uses it. This
  follows the guard against removing a member that still hosts a party.

Every check in §2 reads the set as of its own sequence, as `ledger_time_tolerance` is read today.

**This departs from Canton, on purpose (Q3).** Canton's set is static and changes through a new
physical synchronizer. alt-canton has no synchronizer upgrade, so a static set would mean
retiring Ed25519 by building a new domain and reassigning every contract onto it. A dynamic
parameter lets the same domain move: add ML-DSA, let every key rotate, then remove Ed25519.

### 4.4 Rotation and hybrids (A4)

- **Member keys** rotate today with the old and new keys co-signing (`consent`, K7). That works
  unchanged across schemes. Rotating from Ed25519 to ML-DSA is the "move by a transfer" path, and
  since a rotation keeps the party id, nobody has to move contracts.
- **Party keys become a set with a threshold**, as in Canton's `PartyToKeyMapping`. A party with
  one Ed25519 key and one ML-DSA key at threshold 2 has a hybrid: a forger must break both
  schemes. `PartySignature` becomes repeated per party, and check 0 counts distinct keys that
  verify. A rotation needs the threshold of the current set plus every new key, which generalizes
  today's "the current one and the new one".
- **The topology key becomes rotatable**, which it is not today. A `DomainKey` mapping, signed
  by the current topology key and co-signed by the new one, takes effect from the next sequence.
  Verdicts and notices are then checked against the key in force at their sequence.
  `--topology-key` names only the genesis key. Without this step, the one key that signs all
  topology and every verdict could never leave Ed25519 (Q5).
- **Member keys and the topology key stay single keys**, as in Canton's `OwnerToKeyMapping`,
  where one of a member's keys signs. A hybrid for them is not proposed (Q4).

### 4.5 ML-DSA-65 (B)

We add `MlDsa65`, Canton's choice and FIPS 204's middle level: a 1952-byte public key and a
3309-byte signature. We sign the 32-byte hash, as for Ed25519, with the empty context string, in
the deterministic variant, so that a test's signature is stable. The crate stays behind
`altcanton-validation::signature`, so switching implementations later changes one file (Q2).
`aws-lc-rs` is already in `Cargo.lock` (1.19 on crates.io), and RustCrypto's `ml-dsa` is at
0.1.2. We will check both for a stable ML-DSA API at build time, and nothing here depends on
which one we pick.

`altcanton-contract` and the guests do not change: no guest signs or verifies anything.

### 4.6 View encryption (C), György's call (Q6)

The **option we recommend** is Canton's structure with a post-quantum KEM:
- `Mapping::Member` gains an `encryption_key`, as Canton's `OwnerToKeyMapping` holds both kinds.
  The participant sets it and co-signs it, as it does its signing key.
- The submitter compresses each `ViewEnvelope` and encrypts it under a key derived from fresh
  32-byte randomness, with AES-256-GCM.
- It encapsulates the randomness once per recipient participant, and caches the result per
  recipient set for the request, as `ConfirmationRequestSessionKeyStore` does.
- The KEM is the **hybrid X25519 + ML-KEM-768**, under a combiner that stays secure if either half
  holds.
- `Envelope.recipients` and the `InformeeTree` stay in plaintext, so the synchronizer and mediator
  keep working as today.

**This departs from Canton's scheme choice, on purpose.** Canton's only options, ECIES P-256 and
RSA-2048, fall to a quantum adversary. Choosing them would encrypt against today's attacker and
leave the harvest-now threat, the one the issue is about, fully open. The structure (per-view
randomness, per-recipient encapsulation, the cache, plaintext recipients) is Canton's. We use
AES-256 rather than Canton's AES-128 because Grover's algorithm halves symmetric key strength.

**What changes for the ordering service.** The gRPC synchronizer, the relay's disk and the
transport then see only ciphertext, recipients and sizes. A recipient that cannot decrypt (a
wrong key, a corrupt ciphertext) treats the view as malformed and rejects it with a new reason
code, as Canton does. The cost is one ML-KEM ciphertext (1088 bytes) plus 32 for X25519 per
recipient participant per request, plus 28 bytes of AEAD overhead per view. Compression
probably more than pays for that on views of any size; #274 measures it.

The **alternatives** are to keep plaintext and document that whoever runs the ordering service
sees every payload, or to encrypt as Canton does, with classical ECIES.

### 4.7 The Solana ordering path stays Ed25519 (Q9)

Solana accounts, its transaction signatures and the relay receipt that the ordering program
checks through Agave's ed25519 precompile are all Ed25519. That is outside this repository's
control. A Solana transaction is limited to 1232 bytes, so it cannot carry a 3309-byte ML-DSA
signature. The chain sees only batch roots, so a break there lets an attacker forge ordering, not
read or sign ledger content. Two changes keep the damage to that:
- On a chain domain, the member key is split from the Solana fee-payer key, so a participant
  can move its protocol key to ML-DSA while Solana still needs Ed25519.
- The relay's `Store` and `Fetch` signatures become agile like every other off-chain one.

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
the `InformeeTree`, so it is copied once per recipient participant, plus one.

| | Ed25519 | ML-DSA-65 | Hybrid party (both) |
|---|---|---|---|
| Public key | 32 B | 1952 B | 1984 B |
| Signature | 64 B | 3309 B | 3373 B |

For a two-participant transaction with two confirmers, nine signature copies travel: three of
the request, two responses, and a verdict and a notice to each of the two participants. They grow
from about 0.6 KB (9 × 64 B) to about 30 KB (9 × 3309 B). The topology ledger, which every participant folds from sequence 0, grows by about
5 KB per ML-DSA key change. We expect this to matter at Canton scale. **#274's harness measures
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
| A4b | Party key sets with a threshold | A1 |
| B | ML-DSA-65 behind the verify dispatch; sizes measured with #274 | A1, A3 |
| B2 | Chain domains: member key split from the Solana keypair | A1 |
| C | View encryption (only if Q6 says so) | A1 (encryption key on `Member`) |

**Acceptance criteria for the build:**
1. No `[u8; 32]` key or `[u8; 64]` signature is left in the model, validation, proto or config
   types, outside the Solana-only path.
2. A test rotates a member, an external party and the topology key from Ed25519 to ML-DSA-65.
   Afterwards it removes Ed25519 from the domain's schemes and runs a transaction.
3. A test shows the fold refusing a key of an unaccepted scheme, and refusing to remove a scheme
   that is still in use.
4. A test shows check 0 refusing a hybrid party's request signed by only one of its two keys.
5. A sabotage row: a verifier that ignores the scheme tag makes a test fail.
6. If Q6 is yes: a test shows the synchronizer's stored envelope bytes contain no payload
   plaintext, and that a recipient left out of the encapsulations rejects the view.
7. #274 reports the envelope and topology sizes with ML-DSA-65.

## 7. Questions for György

| # | Question | Recommendation |
|---|---|---|
| Q1 | Which signature schemes? | **Ed25519 and ML-DSA-65**, Canton's post-quantum pick. ECDSA adds hardware-module compatibility but no new hardness assumption, so it can come later. |
| Q2 | Which ML-DSA implementation? | Whichever of `aws-lc-rs` and RustCrypto `ml-dsa` has a stable API at build time, preferring `aws-lc-rs`, which is already a dependency. Its choice stays local to one file. |
| Q3 | Static or dynamic scheme set per domain? | **Dynamic** (§4.3). This departs from Canton because we have no synchronizer upgrade. |
| Q4 | Hybrids where? | **Party key sets with a threshold**, as Canton's `PartyToKeyMapping`. No composite scheme, and no hybrid for member or topology keys. |
| Q5 | Make the topology key rotatable? | **Yes**, through a `DomainKey` mapping signed by the old key and co-signed by the new one. |
| Q6 | **Encrypt views?** This changes what the ordering service sees. | **Yes, with Canton's structure and a hybrid X25519 + ML-KEM-768 KEM** (§4.6). The alternatives are plaintext (as today) or Canton's classical ECIES. |
| Q7 | Wire and store compatibility? | **A clean break.** Nothing outside this repo consumes the wire, so demo databases are rebuilt, not migrated. |
| Q8 | Session signing keys and multi-hash signatures? | **Not now.** Revisit if #274's numbers show signing cost or size dominating. |
| Q9 | Solana ordering? | **Accept that it stays Ed25519**, split the member key from the Solana keypair (B2), and document it. |
