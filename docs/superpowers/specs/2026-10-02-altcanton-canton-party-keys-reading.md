# Canton's signatures and party keys — a reading for piece 5

**This is the reading piece 5 owes**, PR 5-0 of
`2026-09-27-altcanton-piece-5-party-keys-design.md` ("the piece 5 design"), in the shape
`2026-09-27-altcanton-canton-topology-reading.md` ("the topology reading") set. The piece 5 design
was written with no Canton checkout, and its section 5 marks every Canton claim it could not read
as **inferred**. This reading confirms or corrects each of them. It designs nothing. Each rule
names the Canton file, the symbol and the date read, as §2 of the 3d design requires, and says
whether Canton states a reason for it.

**Source.** Canton, Apache-2.0, at `c548c9ba15d1f22f820ec2409d972b2b9e04a73b` (committed
2026-09-16), the revision both earlier readings used, **read 2026-10-02**. Paths are abbreviated:

- `T/` = `community/base/src/main/scala/com/digitalasset/canton/topology/`
- `TM` = `T/transaction/TopologyMapping.scala`
- `TP` = `community/base/src/main/protobuf/com/digitalasset/canton/protocol/v30/topology.proto`
- `PV/` = `community/participant/src/main/scala/com/digitalasset/canton/participant/protocol/validation/`
- `MED/` = `community/synchronizer/src/main/scala/com/digitalasset/canton/synchronizer/mediator/`
- `IS` = `community/base/src/main/scala/com/digitalasset/canton/crypto/InteractiveSubmission.scala`
- `EP` = `docs-open/src/sphinx/overview/explanations/canton/external-party.rst`
- `TDOC` = `docs-open/src/sphinx/overview/explanations/canton/topology.rst`

**Method.** One reader covered the code and the docs. Five citations that carry a conclusion were
re-read by hand, and each held: `TransactionConfirmationRequestFactory.scala:179-184` (what the
participant signs), `TM:1867-1895` (who authorizes a key and a host), `T/Identifier.scala:85-97`
and `:144-147` (the delimiter and the parse), `TP:155-157` (`PartyToKeyMapping` is deprecated) and
`IS:254-255` (the threshold). The rest are the reader's citations and were not re-read.

**Canton's "namespace" has no counterpart here.** In Canton every identity lives in a namespace,
the fingerprint of a root key, and the namespace's owner authorizes the identity's topology. This
repository has one topology key per domain (T6) and no namespaces. Where Canton requires a party's
namespace, the piece 5 design requires the domain's topology key, or the party's own key.

---

## 1. Findings against the piece 5 design's section 5

Each line quotes the design's inferred claim, then what the source says.

1. **"Parties do not sign transactions; participants do": confirmed for a local party.**
   - The submitting participant signs the bare root hash with its protocol key
     (`TransactionConfirmationRequestFactory.scala:179-184`, re-read). The signature rides on the
     root views only (`EncryptedViewMessageFactory.scala:139`).
   - Recipients verify it (`PV/AuthenticationValidator.scala:211-232`), and so does the mediator
     (`MED/ConfirmationRequestAndResponseProcessor.scala:394-408`).
   - **A recipient of a non-root view does not check it** (`PV/AuthenticationValidator.scala:121-135`),
     because it cannot see the submitter metadata.
   - Authority for a local submission is the participant's submission permission for every
     `actAs` party (`PV/AuthorizationValidator.scala:76-97`), not a party signature.
   - **Reason stated**, in general terms only: participants "use their signing keys to sign and
     therefore authenticate messages sent as part of the transaction and reassignment protocols"
     (`security.rst:235-237`). No reason is given for signing the root hash in particular.

2. **"A confirming participant signs its responses": confirmed.**
   - `AbstractMessageProcessor.scala:84-94` signs the whole `ConfirmationResponses`, which names the
     request, the root hash, the synchronizer, the sender and every response. One signature covers
     every confirming party the participant hosts.
   - The mediator verifies it against the sender at the request's time
     (`MED/ConfirmationRequestAndResponseProcessor.scala:833-835`).
   - **Reason stated** (`requirements.rst:1420-1422`): signatures let "honest participants ... prove
     that they were honest and who was dishonest by preserving the signed responses".

3. **"The mediator signs its result": confirmed, under a group threshold.**
   - `MED/VerdictSender.scala:283-289` signs a `ConfirmationResultMessage` (synchronizer, view type,
     request, root hash, verdict) with the mediator's own protocol key.
   - Participants verify it against the **mediator group's threshold**
     (`ProtocolProcessor.scala:1643`, `CryptoApi.scala:335-343`). It is not a single key.
   - **No reason found.**

4. **"A local party's authority is its participant's": confirmed, by default.**
   - The Ledger API allocates a party in the participant's namespace
     (`ApiPartyManagementService.scala:325-328`). The admin API makes this the default and lets an
     operator name another namespace (`parties.rst`, step 2).
   - `EP:95-96`: a local party "shares its namespace with one of those SPNs, and consequently
     delegates its topology management to the SPN operator".
   - **The namespace's key is the participant's root key, not its protocol signing key.** The
     protocol keys are registered separately, in `OwnerToKeyMapping`.

5. **"External parties register signing keys": corrected in where the keys live.**
   - **They live in `PartyToParticipant`**, as a key set with a threshold of at most 20 keys
     (`TP:300-303`, `TM:857`). `PartyToKeyMapping` is deprecated "in favor of PartyToParticipant"
     (`TP:155-157`, re-read); lookups still fall back to it
     (`BaseTopologySnapshot.scala:630-648`).
   - An external party's namespace is its own key's fingerprint
     (`ApiPartyManagementService.scala:1021`).

6. **"They submit through prepare and execute": confirmed.**
   - `InteractiveSubmissionService.scala:51-63` defines `prepare`, `execute` and the waiting forms.
     The preparing and executing participants are both untrusted (`EP:133-143`, `:238-241`).
   - **Stated limits** (`EP:~200`): a single root node, and a single authorizing party.
   - **The executing participant still signs the root hash** (`PV/AuthenticationValidator.scala:130-139`)
     and needs no submission permission: "the signatures provided cover the actAs parties"
     (`PV/AuthorizationValidator.scala:106-110`).

7. **"They sign a hash of the prepared transaction": corrected in what the hash covers.**
   - The party does **not** sign the root hash. It signs a separate transaction hash, built by a
     versioned, canonical, non-protobuf encoding: the transaction, plus metadata naming the
     `actAs` parties, the command id, a transaction UUID, the mediator group, the synchronizer,
     the ledger-time bounds, the preparation time, the disclosed contracts and the maximum record
     time (`external_signing_hashing_algorithm.rst`, around lines 708-770;
     `IS:51-100`, `TransactionMetadataForHashing`).
   - Each confirming participant re-interprets the transaction, recomputes that hash and verifies
     the party's signatures (`PV/AuthenticationValidator.scala:280-334`). Every `actAs` party must
     sign (`IS:162-169`), and the valid distinct keys must reach the party's threshold
     (`IS:254-255`, re-read).
   - **Reasons stated.** "This proves the request really comes from the actAs parties"
     (`PV/AuthenticationValidator.scala:338-339`). And for the encoding: "Protobuf serialization is
     unsuitable for signing cryptographic hashes because it is not canonical" (the hashing spec,
     lines 22-24).

8. **"Their hosts still confirm for them": confirmed, under a threshold.**
   - "An external party still requires at least one CPN to confirm transactions on its behalf"
     (`EP:109`), and "at least threshold confirmations amongst the party CPNs" (`EP:47`).
   - **Reason stated** (`EP:108`): it removes "the Participant Node's ability to act on the ledger
     without the party's explicit approval", and (`EP:110`) it "keeps the latency of the network
     reasonable".
   - **The trust it leaves is stated too** (`EP:~228-229`): threshold-many malicious confirmers
     "can incorrectly approve an invalid transaction. This includes transactions with an invalid
     external signature". This is the piece 5 design's first accepted gap, with T4's threshold of
     one.

9. **"Party ids are `name::fingerprint`": confirmed.**
   - `T/Identifier.scala:58-59` joins the name, `::` and the namespace; `:85-86` names `::` the
     delimiter (re-read). The name is at most 185 characters (`:46-51`).
   - **The name may not contain `::`** (`:88-97`, re-read). A single `:` is allowed
     (`parties.rst:47-48`: `[a-zA-Z0-9:\-_ ]`, "must not use two consecutive colons").
   - **The parse splits at the first `::`** (`:144-147`, re-read). Since a name never holds `::`
     and a fingerprint is hex, the first and the last `::` are the same one.
   - The fingerprint is a namespace root key's; a decentralized namespace hashes its owners'
     fingerprints instead (`TM:828-836`).
   - **Re-hosting never renames a party.** `PartyToParticipant` is unique by party (`TP:267`,
     `TM:1965`), and adding a host edits that one mapping. A local party replicated to a second
     participant stays in the first one's namespace (`party_replication.rst:125-137`), so the
     first participant's key still governs its topology. This is inferred from the code read; no
     line states it.

10. **"`OwnerToKeyMapping` is authorized by the owner's namespace and every new key": confirmed
    again, and the party's rule is the same shape.**
    - `TM:888`, `:928-934`, as the topology reading recorded.
    - A party's signing keys (`TM:1867-1877`, re-read): **any change needs the party's namespace,
      and an added key must also sign.** Removing a key or changing the threshold needs the
      namespace alone. **The removed key never signs.**
    - Adding a host needs the party's namespace and the host's (`TM:1882-1887`, re-read: "added
      participants need to be authorized by the party and the respective participants").
      Removing one needs either (`TM:1889-1895`: "a participant can unilaterally unhost a party").
    - **No synchronizer key authorizes a party.** The synchronizer only caps hosting
      (`PartyHostingLimits`, `TP:208-212`).
    - **No reason is stated for requiring an added key's signature.** That it proves possession is
      inferred.

11. **"Revoking a key does not invalidate what it validated earlier": confirmed** (`TDOC:794-799`):
    a revocation "does not invalidate previously validated topology transactions signed with the
    key of the now revoked certificate, because at the time of the validation it was still a valid
    certificate". After it takes effect, nodes "must reject signatures made by the key".

---

## 2. Where the piece 5 design now departs from Canton, and on what reason

The piece 5 design's section 5 says that if this reading finds Canton differs from an inferred
line, "the decision it compares against stands or falls on its own reason, and the design is
amended to say so". Five departures follow. **Each decision already states a reason of its own,
and none rests on the inferred line, so none falls.** The amendment to section 5 records them.

1. **K9: the party signs the root hash, not a separate transaction hash.** The root hash here
   covers every view and the submitter list (`hash.rs`, "The root hash covers the submitters" in
   `CLAUDE.md`), and the wallet recomputes it from the views `Prepare` returns. Canton's metadata
   fields (command id, ledger-time bounds, record time, mediator group) have no counterpart in this
   repository, and K9 already signs the domain. Canton's reason for a canonical encoding holds, and
   K9 meets it through `canon`.
2. **K6: the domain's topology key co-signs, and the current key signs its own rotation and
   removal.** Canton requires neither. Canton's party namespace plays the topology key's role, and
   this repository has no namespaces. K6's own reason is piece 3's accepted gap: a leaked topology
   key alone must not be able to re-key a party. Canton can afford "namespace alone" because the
   namespace is the party's, not the synchronizer's.
3. **K4: a party with a key is still hosted, and its host's request signature is still
   required.** In Canton an external party needs no submission permission anywhere, and the
   executing participant may be any node. Here T4 gives a party one host, and check 0 requires
   that host to be the sender. This is stricter than Canton and costs only the freedom to execute
   through a node that does not host the party.
4. **K11: the mediator signs with one key, not a group threshold.** This repository runs one
   mediator per domain (T6). A threshold arrives with mediator groups, which no piece plans.
5. **K12: a local party's fingerprint is its host's member key.** Canton's is the host's
   namespace root key, which is not its protocol signing key. With no namespaces here, the member
   key is the only key a participant has. After a member rotates its key, a party it created
   keeps the old key's fingerprint, as a Canton party keeps a namespace whose key is later
   delegated.

**Two Canton limits the design does not adopt.** Canton allows an external submission with one
root node and one authorizing party only (`EP:~200`), and states no reason. The piece 5 design
adds neither limit: the root hash covers every root, and check 0 verifies every external
submitter's signature.

## 3. What this reading did not cover

- **The sequencer's own signature checks.** A comment says the sequencer checks a
  `SignedProtocolMessage`'s signature (`ProtocolMessage.scala:112`); the sequencer's code was not
  read.
- **Key usage tags** (`SigningKeyUsage.ProtocolOnly` and the namespace usage). This repository has
  one key per member, and K1 declines tags.
- **Reassignment signatures.** K13's split (the party signs the unassignment, a participant the
  assignment) was not compared against Canton's reassignment code.
