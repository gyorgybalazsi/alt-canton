# Piece 5: keys and signatures for parties

**Goal:** a confirmation request, a confirmation response, a verdict and a topology transaction
each carry a signature that a recipient checks against a key the topology ledger holds, so that
no process can speak for a party or a participant it does not hold the key of. A party may own
its key outside every participant, and then no participant can submit for it alone.

**Status:** approved by György on 2026-10-02. He took every recommended answer except K12, where
he chose `name::fingerprint` party ids, and he accepted section 11's first gap. K12 below is
revised to match.

**Sources.**

- `2026-09-12-altcanton-solana-ordering-design.md`, line 51, which names this piece.
- The 3d design (`2026-08-24-altcanton-3d-confirmation-mediator-design.md`): §4 (the four rules
  that keep cryptography addable), §9 (checks 5 and 6 read the submitters off the envelope), §17
  (keys are a non-goal) and §18's accept 2 ("nothing authenticates a confirmation").
- The topology ledger design (`2026-09-27-altcanton-topology-ledger-design.md`), T3 (line 54-57),
  the rejected alternative to T3 (line 114-117) and the accepted gap at line 273-274: "leaking it
  lets anyone rewrite it. Piece 5's keys are the remedy."
- The topology reading (`2026-09-27-altcanton-canton-topology-reading.md`), sections 3, 4 and 8.

**Every code reference was read at `436c3dd`** (branch `wip-3-2`, on top of piece 3's 3-1 at
`8db2e47`).

---

## 1. What changes, in one paragraph

Today three identities are claimed and never proven. A gRPC sequencer takes `SubmitRequest.sender`
as the client wrote it (`crates/altcanton-sync/src/service.rs:36`). A participant names any
submitters it likes: recipients read them off the envelope for checks 5 and 6, and no check on
the transaction path asks whether the sender hosts them (the reassignment path has one,
`crates/altcanton-validation/src/reassignment.rs:276-281`). The mediator counts a response for
every party that topology says the claimed sender hosts (`crates/altcanton-sync/src/mediator.rs:423-425`),
and a participant accepts a verdict because `msg.sender == *mediator`
(`crates/altcanton-participant/src/run.rs:336`). After this piece, every member holds an ed25519
key the topology ledger names, every one of those messages is signed with it, and each check
above reads a verified signer rather than a claimed name. A party may register its own key, and
then its submissions need its signature too.

## 2. What this piece is, and what it is not

**It is:** member keys on every domain, a `PartyKey` mapping, co-signed topology transactions
(two-sided consent), signatures on the four protocol messages, a recipient check that
authenticates the submitters, and a two-step submission for a party whose key lives outside
the participant.

**It is not:**

- **Encryption.** §4's rules 1 to 4 still hold, and this piece relies on rule 3 (the view hash
  covers plaintext) without touching payload bytes. Views stay blinded by addressing.
- **Namespaces and delegation chains.** One topology key per domain stays the root (T6).
- **Several hosts per party, thresholds, or permissions.** T4's one host per party holds.
- **Authentication of the transport.** gRPC stays plaintext and local, as 3a decided. Signatures
  sit inside payloads, so a recipient checks them whoever delivered the bytes.
- **Party migration.** T5 still refuses a change of host.
- **Key recovery.** A lost key is lost (section 11).

---

## 3. Constraints

Each line states an exact value. A plan copies this section verbatim.

- **Every key is ed25519**: a 32-byte public key and a 64-byte signature, through
  `ed25519-dalek` 2.2, the version `altcanton-validation` already depends on
  (`crates/altcanton-validation/Cargo.toml:11`).
- **New signatures verify with `verify_strict`.** Piece 3's topology signature uses `verify`
  (`crates/altcanton-validation/src/topology.rs:66`) and keeps it, so its stored signatures stay
  valid.
- **Every new signature signs a 32-byte hash**, `H(DS ‖ body)` through `hash_with`
  (`crates/altcanton-validation/src/hash.rs`), as the topology key already does. The relay's
  messages are 56 bytes or longer (`crates/altcanton-chain/src/relay.rs:20-40`) and a Solana
  transaction message is longer than 32 bytes, so a member's Solana keypair signing all three
  never produces a signature that verifies as another kind.
- **Four new separators**, which join the thirteen in `hash.rs` and must pass
  `no_domain_separator_is_a_prefix_of_another` (`hash.rs:321`):
  `altcanton-request-sig-v1`, `altcanton-party-sig-v1`, `altcanton-response-sig-v1`,
  `altcanton-verdict-sig-v1`. None extends `altcanton-topology-tx-v1` or `altcanton-root-v1`,
  and none is extended by them. The test's list grows from 13 to 17.
- **A private key file is the Solana CLI's JSON keypair** (a 64-number array), the format
  `ChainOptions.keypair` already reads (`crates/altcanton-chain/src/config.rs:35`).
- **A prepared submission lives at most 120 s**, and a participant holds at most 64 of them.
- **One new reason code**, `SubmitterAuthentication`, spelled `submitter_authentication`, at
  the end of §7.2's closed set (`crates/altcanton-validation/src/reason.rs:14`).

---

## 4. Decisions

- **K1. A key is ed25519, one algorithm everywhere.** *Implementation detail.*
  **Default:** the topology key's algorithm, for members and parties alike. Solana wallets
  already hold ed25519 keys, so an external party can use one.
  - secp256k1: reaches EVM wallets, and adds a second curve and a second dependency.
  - An algorithm tag on every key (Canton's key specs, inferred): a field nobody reads until a
    second algorithm exists, and protobuf lets it arrive then.

- **K2. Every member has a key on every domain.** *Implementation detail, given K3.*
  **Default:** `Topology::genesis(requires_keys)` (`crates/altcanton-model/src/topology.rs:161`)
  loses its argument and every `Member` needs a key, gRPC domains included. A gRPC participant
  gains `--signing-keypair <path>`; a chain participant's existing `--keypair` is that key. One
  keypair per participant process, registered in each domain's `Member`.
  - A key per domain: isolates a leak to one domain, and doubles the configuration for no
    threat this repository models.

- **K3. Protocol messages are signed end to end by member keys.** *Changes what György gets.*
  **Default:** the submitting participant signs its request, each confirming participant signs
  its response, and the mediator signs its verdict and settlement notice. A recipient checks the
  signature against the signer's `Member.key` in topology at the request's sequence, and trusts
  no transport's `sender` field.
  - Authenticate the gRPC `Submit` only (sign `SubmitRequest`, verify in `service.rs`): one
    signature per batch and far less code, and every recipient then trusts the synchronizer's
    attribution. A chain domain already attributes by Solana signer (`reader.rs:424`), so this
    alternative only closes the gRPC half.
  - Status quo: §18's accept 2 stays open.

- **K4. Party keys exist, and are optional per party.** *Changes what György gets.*
  **Default:** a party with an active `PartyKey` on a domain is **external** there, and every
  request naming it as a submitter needs its signature. A party without one is **local**, and
  its host's request signature speaks for it, as its host's vote already does.
  - Every party has a key: the participant would hold most of them (K5), and a key held beside
    the member key adds a signature and no protection.
  - No party keys: member keys alone close accept 2 and the submitter gap, which is Canton's
    default path (section 5), and the piece's name is then only half delivered.

- **K5. An external party's private key never reaches a participant.** *Changes what György gets.*
  **Default:** the Submission service gains `Prepare` and `Execute`. `Prepare` interprets and
  decomposes as `submit_commands` does today (`crates/altcanton-participant/src/submission.rs:528-575`),
  keeps the request, and returns the root hash, the domain and the views. The client's wallet
  recomputes the root hash from those views with `altcanton-validation::hash`, signs, and sends
  `Execute`. `SubmitCommands` refuses a submitter that is external on the routed domain.
  `cargo xtask party` is the wallet: `keygen`, `register`, `submit`.
  - Custodial (the participant holds party keys): one call, and the party signature proves
    nothing the participant's own signature does not, because one process holds both.

- **K6. `PartyKey {party, key}` is a new mapping, signed by the domain and by the key.**
  *Changes what György gets.* **Default:**
  - its unique key is `PartyKey(party)`, one active key per party per domain;
  - serial 1 needs the topology key and the new key (proof of possession);
  - a `Replace` (rotation) needs the topology key, the current key and the new key;
  - a `Remove` needs the topology key and the current key;
  - **a party's key precedes its first `Hosting` on that domain**, so a local party never turns
    external under a host that did not agree to it.

  The current key is required to remove or rotate, so a leaked topology key cannot quietly turn
  an external party local and let its host submit for it.
  - Topology key alone: no proof of possession, and a leaked topology key rewrites every
    party's key, which is exactly piece 3's accepted gap.
  - Party key alone: a party registers without the domain's admission, and the domain cannot
    refuse a party it does not want.
  - Allow a hosted local party to turn external, with its host's co-signature: more useful, and
    one more rule to test.

- **K7. Hosting and membership need two-sided consent.** *Changes what György gets.*
  **Default:** T3's one authorizer becomes "the topology key, plus the owners the mapping names".
  - `Member` (add or rotate): the topology key and the member's key, and the member's old key on
    a rotation. Canton's trust certificate is signed by the participant (reading, section 3).
  - `Hosting` add: the topology key, the participant's key, and the party's key if it is
    external. Canton's stated reason: the party consents to its data being shared, the
    participant to storage and the commit obligations (`TDOC:377-379`, `:731-742`).
  - `Hosting` remove: the topology key and **either** the participant or an external party.
    Canton's stated reason: "a participant can unilaterally unhost a party" (reading, section 4).
  - **T5 is unchanged**, and T6 keeps the topology key as the genesis. What changes is that a
    leaked topology key alone can no longer place, move or unhost anyone.
  - Topology key alone (piece 3 as built): the gap piece 3 recorded stays open.
  - Owners alone, no topology key: the domain admits whoever asks, and the synchronizer's admin
    call becomes a relay of others' signatures.

- **K8. Co-signatures are gathered off the ledger; there are no proposals.** *Implementation
  detail.* **Default:** a signed topology transaction carries the topology key's signature as
  today plus a list of `(key, signature)` co-signatures over the same `signing_hash`
  (`crates/altcanton-validation/src/topology.rs:32`). The admin call takes the co-signatures;
  `cargo xtask topology` collects them from key files. A transaction missing a required
  signature is refused (T11), never stored as a proposal. A co-signature by a key the mapping
  does not require is refused too, so the store holds nothing unchecked.
  - Canton's proposals (reading, section 2): a store of partly signed transactions that never
    expire, for multi-organisation workflows this repository does not have.

- **K9. What each signature covers.** *Implementation detail.* **Default:**
  - request: `H(request-sig ‖ domain ‖ root_hash)`, by the submitting participant;
  - party: `H(party-sig ‖ domain ‖ root_hash)`, by each external submitter;
  - response: `H(response-sig ‖ domain ‖ sender ‖ canonical response)`. The sender joins the
    hash because §7.2 keeps it out of the encoded response (`confirmation.proto`, the comment
    above line 78);
  - verdict and settlement notice: `H(verdict-sig ‖ domain ‖ canonical body)`.

  **The root hash already covers the submitters** (`hash.rs:204-233`), so signing it signs the
  submitter list and every view. **The domain is signed** because a root hash names none, which
  `wait_for_outcome` already guards against (`submission.rs:27-29`). A body is built with
  `canon`, never from protobuf bytes, which are not canonical. A request re-ordered on its own
  domain keeps its root hash and meets `ReasonCode::DuplicateRequest`.
  - Sign the protobuf bytes: cheaper, and two encoders of one message would sign differently.

- **K10. Who verifies what.** *Implementation detail, given K3 and K4.* **Default:**
  - **The mediator** verifies the request signature against the sender's key before
    `check_tree` (`mediator.rs:48`), and every response signature in `on_response`
    (`mediator.rs:402`). It cannot check party signatures, because §4's rule 4 gives it only
    `submitters_hash`, and it does not need to.
  - **Every recipient** runs a new check, **check 0, submitter authentication**, before the
    eight per-view checks: the request signature verifies against the sender's key; the sender
    hosts every submitter at the request's sequence (the transaction-path twin of
    `reassignment.rs:276-281`); every external submitter's signature verifies against its
    `PartyKey`. A failure rejects every view, as check 9's does, under `SubmitterAuthentication`.
  - **Every participant** verifies the verdict and notice signature against the mediator's key
    before `run.rs:336` treats a message as the mediator's.

  Checks 5 and 6 (`grounding.rs:104-194`) are unchanged: they read `env.submitters`, and check 0
  is what makes that list authenticated.

- **K11. The mediator signs with the domain's topology key.** *Changes what György gets.*
  **Default:** T6 already makes the synchronizer's keypair the mediator's identity on a chain
  domain, and the synchronizer process holds the topology key on both paths. A separate mediator
  key held by the same process shares its fate and buys nothing.
  - A separate mediator key, announced at genesis: the topology key could then live offline and
    sign only topology, which matters once the mediator runs in a process of its own.

- **K12. A party's key is per domain, and party ids are `name::fingerprint`.** *Decided by
  György, 2026-10-02, against the earlier default of plain names.* T1 applies: each domain orders
  its own `PartyKey`, and the same key may be registered on several domains. A signature binds its
  domain (K9), so one domain's signature never verifies on another.
  - **The fingerprint is fixed at the party's creation and never changes.** An external party's id
    carries its own key's fingerprint. A local party, which has no key (K4), carries the
    fingerprint of its host's member key at the time it is first hosted. The id then names who
    created the party, and moving the party to another host does not rename it. This is Canton's
    namespace shape, read in PR 5-0 (its finding 9): Canton's fingerprint is the host's namespace
    root key, and with no namespaces here the member key stands in for it.
  - **The fold refuses a mismatch.** A `Hosting` that creates a local party must be co-signed by
    the member whose key the fingerprint names, and a first `PartyKey` must carry the key the
    fingerprint names.
  - **Every party id, fixture and demo line changes.** `PartyId` stays a string, so the type is
    unchanged; a parser splits on the last `::`, and a name containing `::` is refused.
  - *Plain names (the earlier default):* one fewer migration, and "who owns alice" has a separate
    answer on each domain.
  - *One global `PartyKey` read by every domain:* needs a topology authority above domains, which
    the topology design's section 3 rejected.

- **K13. Reassignment: the party signs the unassignment, a participant the assignment.**
  *Implementation detail.* **Default:** 2c's `ReassignmentEnvelope` (`confirmation.proto:114`)
  carries a request signature by its submitting participant on both halves, and an external
  submitter's party signature on the unassignment only. The assignment is bound to the
  unassignment by `reassignment_id`, which recomputes from its fields, so a second party
  signature adds nothing. The party's key is read on the source domain at the unassignment's
  sequence. `Prepare`/`Execute` gains a reassignment form for an external submitter.
  - The party signs both halves: two wallet round trips, and 2c's retry loop
    (`submission.rs:419-440`) would need the wallet each attempt.

- **K14. Signatures are stored as evidence.** *Implementation detail.* **Default:** a
  `TopologyTransaction` node (`crates/altcanton-view/src/topology.rs:55`) gains `co_signatures`,
  one byte property holding 96-byte `key ‖ signature` records, and `party_key` for the new
  mapping. A committed `Transaction` node gains `request_signature` and `party_signatures` in the
  same format, so a participant can later show who authorized what it applied. A store without
  these properties is refused at bootstrap, as a store without per-domain watermarks is.
  - Child `Signature` nodes: queryable, and one more node shape for evidence nobody queries yet.
  - Store nothing: `rebuild_topology` cannot re-verify a co-signed transaction on restart.

---

## 5. How Canton does it

**Read on 2026-10-02** at `c548c9ba`, in PR 5-0's reading
(`2026-10-02-altcanton-canton-party-keys-reading.md`), which cites each line below. This section
first named every claim **inferred**, because no checkout existed; the reading confirmed seven and
corrected two.

- **Participants sign local submissions; parties do not** (read). The submitting participant signs
  the root hash, and recipients and the mediator verify it. This is K3's default.
- **A confirming participant signs its responses, and the mediator signs its result** (read). The
  mediator's signature is checked against a mediator group's threshold; K11 has one key.
- **A local party's authority is its participant's** (read): by default it lives in the
  participant's namespace. This is K4's local party.
- **External parties register a threshold key set inside `PartyToParticipant`** (read, corrected:
  `PartyToKeyMapping` is deprecated). They submit through prepare and execute (read), and their
  hosts still confirm under a threshold (read). This is K4, K5 and section 11's first gap.
- **An external party signs a separate transaction hash, not the root hash** (read, corrected):
  the transaction plus metadata this repository does not have. K9 signs the root hash, which here
  covers every view and the submitters, for its own reason.
- **Adding a key needs the owner's namespace and the new key; removing one needs the namespace
  alone; no synchronizer key authorizes a party** (read). K6 requires the topology key and the
  current key as well, for its own reason: this repository has no namespaces, so without them a
  leaked topology key alone could re-key a party.
- **Two-sided hosting consent, and unilateral unhosting** (read, reasons stated). K7 adopts both.
- **Namespace signatures are checked before extra-key signatures** (read, reason stated). K8 keeps
  that order.
- **Revoking a key does not invalidate what it validated earlier** (read, reason stated). Section 7
  adopts it.
- **Party ids are `name::fingerprint`, the name holds no `::`, and re-hosting never renames a
  party** (read). The fingerprint is the namespace root key's; with no namespaces here, K12 uses
  the host's member key.
- **Proposals** (read: the topology reading, section 2). K8 declines them.

**How this squares with §2 of the 3d design.** No decision rests on a Canton claim alone. Each
states its own reason, and the reading's section 2 lists the five places the design departs from
Canton, with the reason each departure stands on. Nothing is ported: the shapes above are
reimplemented in this repository's types.

## 6. The topology fold after this piece

`check_and_fold` (`crates/altcanton-validation/src/topology.rs:102`) keeps its order and gains
one step:

1. Not a broadcast: `NotBroadcast`.
2. The topology key's signature fails: `BadSignature`.
3. **New.** The required co-signers, computed from the mapping and the latest state, are not
   exactly the co-signatures present, or one fails: `MissingConsent { key }` or
   `UnexpectedSignature { key }`.
4. The fold's own checks (`crates/altcanton-model/src/topology.rs:282`), plus three for
   `PartyKey`: an empty party; a key that is not a curve point; a `PartyKey` for a party already
   hosted on this domain (K6's last rule).

**The required set reads the latest state**, as the fold's checks do (`topology.rs:271-273`), so
a batch that registers a party key and then hosts the party folds both.

`Mapping` gains `PartyKey { party, key: [u8; 32] }`, `MappingKey` gains `PartyKey(PartyId)`, and
`signing_hash` gives it tag `0x03`. `Topology` gains `party_key(party, seq)` beside `hosts`. A
`Member` key stops being optional in the fold; the wire keeps `optional` so an old transaction
still decodes and is refused, rather than failing to decode.

## 7. Rotation and revocation

- **A rotation takes effect from its sequence plus one** (T2). A request is judged at its own
  sequence, so a request ordered before the rotation carries the old key's signature and passes.
- **A response is judged at the request's sequence**, which is the mediator's existing rule for
  topology (`mediator.rs:318`). A participant that rotates its key mid-request still answers
  under the old one, and the mediator accepts it.
- **Nothing already applied is re-judged.** Revocation stops future signatures, and Canton
  states the same rule.
- **A compromised key races its owner.** The serial chain orders the rotations, and whichever
  is ordered first wins. Section 11 accepts this.

## 8. The wire

All additions are new field numbers; nothing is renumbered.

| Message (file) | Addition |
|---|---|
| `TopologyTransaction` (`topology.proto`) | `repeated CoSignature co_signatures = 7`; mapping oneof gains `PartyKey party_key = 8` |
| `CoSignature`, `PartyKey` (new) | `{bytes key = 1; bytes signature = 2}`, `{string party = 1; bytes key = 2}` |
| `OrderTopologyRequest` | oneof gains `PartyKey party_key = 4`; `repeated CoSignature co_signatures = 5` |
| `InformeeTree` (`confirmation.proto:9`) | `bytes request_signature = 5` |
| `ViewEnvelope` (`:21`) | `bytes request_signature = 5`; `repeated PartySignature party_signatures = 6` |
| `PartySignature` (new) | `{string party = 1; bytes signature = 2}` |
| `ConfirmationResponse` (`:78`) | `bytes signature = 3` |
| `Verdict` (`:81`), `SettlementNotice` (`:101`) | `bytes signature = 6`, `bytes signature = 5` |
| `ReassignmentEnvelope` (`:114`) | `bytes request_signature = 4`; `optional PartySignature party_signature = 5` |
| `Participant` service (`participant.proto`) | `rpc Prepare`, `rpc Execute`, and their messages |

**Measurement discipline.** Every singular signature decodes through a helper that demands
exactly 64 bytes, as `hash_of` demands 32, so a dropped signature fails to decode. **The two
repeated fields are not self-defending**: a dropped `co_signatures` or `party_signatures`
decodes empty, so the round-trip fixtures must hold at least two entries each, with distinct
values.

## 9. Configuration

- **Participant:** gains `--signing-keypair <path>` on gRPC domains (K2). A node with a store
  and no key is refused at parse time, beside the `--topology-key` rule
  (`crates/altcanton-participant/src/config.rs:123`).
- **Synchronizer:** unchanged flags; its topology keypair also signs verdicts (K11).
- **Demo:** each participant registers its `Member` with its own co-signature, and one party is
  external, submitting through `cargo xtask party submit`. The narration shows the prepare, the
  wallet's recomputed root hash, and the execute.

## 10. Tests the plan should carry

- **The fold, per new check**, with a sabotage row for `MissingConsent` (drop the participant's
  co-signature from the required set: the hosting test must redden) and one for K6's last rule.
- **Check 0**, three rejections: a bad request signature; a sender not hosting a submitter; an
  external submitter's missing signature. Each must redden under its own sabotage row, because
  the three are independent conditions on one reason code, the shape issue #159 warns about.
- **A response signed by another member's key** is ignored under a new `Ignored::BadSignature`, beside `NotHosted`, and the
  transaction ends at its deadline.
- **A verdict whose signature fails** is not applied, and the node's own client still waits.
- **A rotation mid-request**: the old key's response still counts.
- **Replay across domains** fails for all four signature kinds, because the domain is signed.
- **A wire round trip of every new field**, with non-empty repeated fixtures (section 8).
- **A restarted participant** re-verifies every stored co-signature in `rebuild_topology`.
- **The separator test** lists 17 entries.

## 11. Accepted gaps

- **An external party's host still votes for it.** With one host per party (T4), a dishonest
  host can approve or reject a view on the party's behalf. The party's key gates what is
  submitted in its name, not what its host confirms. Canton closes this with several hosts and a
  threshold, which T4 excludes. **György accepted this gap on 2026-10-02**, for a later
  multi-host piece to close.
- **A lost key is unrecoverable.** A party that loses its key cannot rotate or remove it (K6),
  and so cannot submit on that domain again. A participant that loses its key cannot rotate its
  `Member`, and the T5 rule keeps it from being removed while it hosts a party.
- **A leaked topology key can still admit new members and new parties**, and under K11 sign
  verdicts. It can no longer move, unhost or re-key anyone who holds a key.
- **The wallet trusts the views `Prepare` returns** to the extent that it recomputes the root
  hash from them. It does not re-interpret the commands, so it cannot tell whether those views
  are what the commands produce. Its inputs are the participant's claim.
- **No transport authentication.** A stranger can still subscribe under a known identifier and
  read that member's envelopes. Encryption, not signatures, closes that.

## 12. Proposed PR split

- **5-0, the reading** (docs only). Confirm or correct every line section 5 marks inferred,
  at the topology reading's revision, and record each reason or its absence.
- **5-1, keys in the topology ledger.** K1, K2, K6, K7, K8, the fold's new checks, the topology
  wire, the store's `co_signatures` and `party_key`, `cargo xtask topology` co-signing. The
  demo's genesis moves to co-signed members. Nothing about requests changes yet.
- **5-2, signed protocol messages.** K3, K9, K10, K11: the four separators, check 0, the
  mediator's two verifications, the verdict check, the new reason code, and the Transaction
  node's evidence (K14). Local parties only.
- **5-3, external parties.** K4, K5, K12, K13: `Prepare`/`Execute`, party signatures,
  `cargo xtask party`, the reassignment form, and the demo's external party.

5-1 lands before 5-2 because 5-2 reads keys that only 5-1 puts in the ledger. 5-3 can be dropped
without touching the other two if György answers K4 with "no".

## 13. Open questions for György

Each is answerable in one word. **The recommended answer is in bold.**

1. K3: sign protocol messages end to end, or authenticate only the gRPC submit?
   **end-to-end** / transport. *György, 2026-10-02: end-to-end.*
2. K4: do parties get keys at all? **optional** / always / never. *György, 2026-10-02: optional.*
3. K5: where does an external party's key live? **wallet** / participant. *György, 2026-10-02: wallet.*
4. K6: must the current party key sign its own rotation and removal? **yes** / no. *György, 2026-10-02: yes.*
5. K6: may a hosted local party later turn external? **no** / yes. *György, 2026-10-02: no.*
6. K7: two-sided consent for hosting and membership? **yes** / no. *György, 2026-10-02: yes.*
7. K11: does the topology key sign verdicts, or a separate mediator key? **topology** / separate. *György, 2026-10-02: topology.*
8. K12: party ids stay plain names, or become `name::fingerprint`? **plain** / fingerprint. *György, 2026-10-02: name::fingerprint. K12 needs revising to match.*
