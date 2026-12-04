# ACS commitments — design

**Status: proposed, not approved.** Section 6 lists the choices that wait for György.

**Goal.** Two participants that share active contracts on a domain periodically exchange a signed
hash of exactly those contracts, and each flags a mismatch. This is Canton's fork detection
(Canton calls it ACS commitments). It finds a participant whose store has drifted from its peers'
through a bug, a hand edit or a malicious host. No protocol step in this repository would
otherwise find that drift.

**Scope.** Detection and reporting only. Canton uses matching commitments to decide when a
participant may prune its history. This repository has no pruning, so that half does not apply.
Mismatch-inspection tooling (opening a commitment to find the contract that differs) is left out
too. Section 7 lists both as follow-ups.

---

## 1. What Canton does

**Source.** Canton, Apache-2.0, at `4eab7a047040bb61798b66abde794c8cb27f7746` (committed
2026-11-06), **read 2026-11-14**. Paths are abbreviated:

- `PR` = `docs-open/src/sphinx/overview/explanations/canton/pruning.rst`
- `ACP` = `community/participant/src/main/scala/com/digitalasset/canton/participant/pruning/AcsCommitmentProcessor.scala`
- `RC` = `community/participant/src/main/scala/com/digitalasset/canton/participant/pruning/RunningCommitments.scala`
- `LT` = `community/common/src/main/scala/com/digitalasset/canton/crypto/LtHash16.scala`
- `PB` = `community/base/src/main/protobuf/com/digitalasset/canton/protocol/v30/acs_commitments.proto`

Canton is partway through a redesign: a `participant/commitment/` package, a v32 proto, and
`LtHash16Blake3`. The rules below come from the legacy processor and the docs, which the
redesign keeps. Where the two differ, the difference is noted.

1. **Who exchanges.** Two participants share a contract when each hosts some stakeholder of it on
   the domain where it is active. Each participant sends a commitment to every counter-participant
   it shares a contract with, per domain. Pairs that share nothing exchange nothing (`PR:315-325`,
   `PR:303-304`).
   - **Reason stated** (`PR:273-281`): honest participants that agree on their shared state behave
     alike when they approve or reject a transaction.
2. **What goes into the hash.** For each activation, the processor adds
   `contractId ‖ reassignmentCounter` to a running hash, and for each deactivation it removes the
   same bytes (`ACP` `concatenate`, `addContractToCommitmentDigest`, `:2824-2845`). There is one
   running hash per **stakeholder group**, keyed by the sorted stakeholder set (`RC` `update`,
   `:82-115`).
   - **Reason stated** (`PR:400-406`): the contract id authenticates the contents, the counter names
     the exact activation, and grouping by stakeholders processes each change once.
3. **The hash is homomorphic.** `LtHash16` expands the bytes to 2048 bytes with an XOF (Blake2xb;
   Blake3 in the redesign) and adds or subtracts them lane-wise as 1024 `u16`s, modulo 2^16 (`LT`
   `performOp`, `add`, `remove`). An archive therefore cancels its create, and the order of the
   changes does not matter.
   - **Reason stated** (`PR:390-406`): traversing the ACS at every period end would overload the
     participant, so changes are folded in as they happen.
4. **Per counter-participant.** At a period end, the processor sums, with a second `LtHash16`, the
   hashes of every stakeholder group with a stakeholder hosted on the counter-participant
   (`ACP` `stakeholderCommitmentsPerParticipant`, `:3128-3198`, and `commitmentsFromStkhdCmts`,
   `:3216-3223`). It compresses the sum with an ordinary hash before sending it.
   - **Reason stated** (`PR:408-414`): the two levels make updates cheap and let an inspection
     match group by group.
5. **When.** Periods are sequencer time on a grid of the domain's reconciliation interval. A
   commitment carries `(from_exclusive, to_inclusive]` and claims that the shared ACS held that
   value at every grid point in the period (`PB:11-24`, `PR:337-367`). A participant sends only
   when it observes a tick past a period end, so a quiet participant sends less.
6. **Signed, and stored.** Each commitment is signed by the sender. A receiver checks the
   signature and stores the signed message before it compares it (`ACP` `checkSignedMessage`,
   `:1690-1721`).
   - **Reason stated** (`PR:282-299`): non-repudiation. Two participants with matching signed
     commitments cannot later deny that they agreed.
7. **Compare and report.** The receiver compares the remote commitment with every local one for
   the same counter-participant whose period overlaps. Any difference raises
   `ACS_COMMITMENT_MISMATCH`. A commitment from a participant it shares nothing with raises
   `ACS_MISMATCH_NO_SHARED_CONTRACTS`, and the receiver replies with an empty commitment so that the
   sender sees the mismatch too (`ACP` `matches`, `:1808-1861`; `PR:461-470`). Canton takes no
   automatic action. The operators investigate (`PR:431-446`).
8. **Limitations Canton states** (`PR:527-551`). A contract created and archived in one
   transaction never enters a commitment. A fork that opens and closes between two exchanges goes
   unseen.

---

## 2. The shape here

The design keeps Canton's hash and its comparison, and changes the clock.

**A1. A commitment is "as of a sequence", not a time period.** This repository has no sequencer
time. Every subscriber of a domain receives every sequence, with an empty envelope list when
nothing is addressed to it (`altcanton-sync/src/sequencer.rs`, the fan-out comment). The domain's
sequence number is therefore a clock that every participant on the domain reads identically. A
commitment says: "after applying every sequence up to and including `as_of`, my digest for you
was `d`."

**A2. The receiver can always check, with no buffering.** A sender computes its commitment after
it has applied `as_of`, so the domain orders the commitment at some `s > as_of`. The receiver
applies in order, so it has applied `as_of` by the time it reads the commitment. Canton needs a
buffer for a commitment that arrives before the receiver has reached the period end
(`ACP` `checkCommitment`). This design does not.

**A3. The receiver keeps a short history of its own digests.** For each counter-participant, the
receiver keeps the list of `(sequence, digest)` points where its digest for that counter-participant
changed. To check a commitment as of `a`, it takes the last point at or below `a`. The history
before the newest `as_of` received from a counter-participant is dropped, because a participant's
watermark only moves forward, so its next `as_of` cannot be smaller.

**A4. The sender decides when to send, and the rate is local.** Because the receiver can evaluate
any `as_of`, no shared grid exists, and no domain parameter has to agree between participants. A
participant sends on a timer (default 2 s, `--commitment-interval`). On each tick, it sends to
every counter-participant whose digest changed since the last commitment it sent them. The
commitment's `as_of` is the domain watermark at that moment. On a quiet ledger nothing changes,
so nothing is sent. A commitment changes no contract, so commitments do not trigger more
commitments.

**A5. Canton's range is dropped.** A commitment names one sequence, not `(from, to]`. Canton's range
lets one message stand for many grid points when a participant saw no ticks between them. With no
grid, there is nothing to stand for. The cost is Canton's limitation 8 in a different form: a
divergence that opens and closes between two of a sender's commitments is not seen.

---

## 3. What is hashed

**H1. The ACS of a commitment.** It is the set of contracts active on the domain, after applying
`as_of`, with at least one stakeholder (signatory or observer) hosted on this participant. A
contract this participant only witnessed through divulgence is not in it, because the
counter-participant has no reason to hold it.

**H2. Per contract.** The element is `canon(contract_id) ‖ canon(reassignment_counter)`, under a new
domain separator `altcanton-acs-contract-v1`. The counter is the one the store already holds
(`reassignment_counter`, absent means 0). A create activates at 0. An unassignment deactivates
at the contract's counter on the source domain. An assignment activates at its new counter on the
target domain. An archive deactivates.

**H3. The homomorphic hash.** A reimplementation of `LtHash16`: an XOF expands the element to 2048
bytes, and the bytes are added or subtracted as 1024 `u16` lanes, with wrapping arithmetic. The
XOF is BLAKE3's, as in Canton's redesign, which adds the `blake3` crate. The workspace holds only
`sha2` today.

**H4. Two levels, as Canton.** One running hash per stakeholder group, keyed by the sorted
stakeholder set. A counter-participant's digest is the `LtHash16` sum of the group hashes whose
group holds a party that the counter-participant hosts, read from the topology ledger as of
`as_of`. The wire carries `sha256(DS ‖ sum)`, under a second separator `altcanton-acs-digest-v1`.
An empty sum is sent as 32 zero bytes, which marks "nothing shared". Both new separators go into
`hash.rs`, and `no_domain_separator_is_a_prefix_of_another` covers them.

---

## 4. The message

```proto
// The kind tag keeps it from decoding as any other envelope, as 2c's does.
message AcsCommitment { string kind = 1;            // "acs-commitment"
                        string domain = 2;
                        string sender = 3;
                        string counter_participant = 4;
                        uint64 as_of = 5;
                        bytes digest = 6;           // 32 bytes
                        bytes signature = 7; }      // ed25519, the sender's member key
```

- The signature covers `domain ‖ sender ‖ counter_participant ‖ as_of ‖ digest` under a third
  separator, `altcanton-acs-commitment-sig-v1`, in `altcanton_validation::signature`, as piece 5's
  signatures are built. The receiver checks it against the sender's member key as of `as_of`.
- One send round is one `OrderItem` on the domain, with one envelope per counter-participant,
  each addressed to that participant only. It works on both the gRPC and the Solana orderer,
  because both take an `OrderItem`. On Solana a round costs one transaction.

**Receiving.** The apply loop decodes the envelope and checks it in this order:

1. The envelope's sender, the message's `sender` and the signature agree. Otherwise WARN
   `commitment refused` and drop it.
2. `counter_participant` is this node. Otherwise drop it.
3. Look up the local digest as of `as_of` (A3). If `as_of` predates the history, which only
   happens just after a restart, log INFO `commitment too old to check`.
4. Equal: INFO `commitment matched`. Different: WARN `ACS commitment mismatch`, with both digests,
   `as_of` and the peer. If the local digest is empty and the remote one is not, the event says
   `no shared contracts`, as Canton's.
5. On a mismatch, reply once with this node's own commitment as of the same `as_of`, so that the
   peer reports it too. A reply is never sent for a reply, so two nodes cannot loop.

Nothing is applied, rejected or halted. A mismatch is an alarm, as in Canton.

---

## 5. Where the code goes, and what touches the store

| Where | What |
|---|---|
| `altcanton-validation::commitment` (new) | `LtHash16`, the stakeholder-group map, the per-counter-participant digest, the A3 history. Pure, no I/O, and tested with proptest: order independence, and that archive cancels create. |
| `altcanton-validation::signature`, `hash.rs` | The three separators and the signing hash. |
| `altcanton-proto` | `AcsCommitment` and its codec. |
| `altcanton-participant::commitment` (new) | The timer, sending, and receiving. The apply loop hands it an `AcsDelta` (activations and deactivations) for every sequence it applies, built from what it applied, including a partial apply's kept views and reassignments. |
| `altcanton-view::ParticipantStore` | **One new read**: `active_contracts(domain)`, returning each active contract's id, stakeholders and reassignment counter. |

**S1. Nothing is persisted.** At startup, the participant reads `active_contracts` once per domain
and rebuilds its running hashes, and the history starts at the restart watermark. It then keeps,
in memory, a map from contract id to its group and counter, so that a deactivation needs no store
read. That is the whole storage coupling: one read, which the SurrealDB migration has to carry. A
commitment sequenced before a restart and read after it is reported as too old (step 3). It is not
a mismatch.

**S2. A self-check, as Canton's.** In Canton, `checkRunningCommitmentsAgainstACS` recomputes the
hashes from the store and compares them with the running ones. A debug-build assertion does the
same here after every apply in the integration tests, which catches a delta that misses a change.

---

## 6. Choices for György

1. **C1 — clock (A1–A5).** As of one sequence, sent on a local timer, with no shared interval.
   The alternative is Canton's grid: a fixed interval of sequences as a domain parameter, and
   commitments over ranges. **Recommended: as of one sequence.** It needs no parameter to agree on,
   and no buffering.
2. **C2 — persistence (S1).** Keep nothing, and report received commitments only in the event
   stream, versus storing each received signed commitment, as Canton does for non-repudiation.
   **Recommended: keep nothing until the SurrealDB migration lands, then add the store.** Storing
   them now writes a new node type into a schema that is being replaced.
3. **C3 — on a mismatch.** Alarm only, as in Canton, versus stopping the participant.
   **Recommended: alarm only.** A stop lets any counter-participant halt this one by sending a
   wrong digest.

**Known consequence, not a choice: a host added to a party with live contracts.** Alice is hosted
on P1 and shares a live contract with bob on P2. If the topology then adds P3 as a host of alice,
P2's digest for P3 includes the group {alice, bob} from that sequence on. P3 never received the
contract, so its digest leaves it out, and both report a mismatch. The mismatch is true, and it
lasts until the contract is archived, because nothing here delivers the contract to P3.

- **Canton has the same gap in its commitments.** It closes the gap with party replication: the
  new host is authorized with an onboarding flag, the party's ACS is exported from an existing
  host and imported into the new one, and only then is the flag cleared. Canton's docs expect
  mismatches during that window ("During onboarding, you may notice ACS commitment mismatches on
  the target participant. This is expected and resolves over time",
  `docs-open/src/sphinx/participant/howtos/operate/parties/party_replication.rst:296-298`).
- **Piece 6's H6 rules the case out here.** A party's host set is fixed at its first `Hosting`,
  apart from removals (the multi-host design, H6). A live party cannot gain a host. A removal
  drops the removed host's groups on both sides at the same sequence, so the digests still agree.
- Party replication is a follow-up only if H6 is ever lifted.

---

## 7. Plan and tests

Two PRs after this one:

- **ACS-1.** `commitment` in `altcanton-validation`, the separators, the signing hash and the proto
  codec. Unit and proptest only.
- **ACS-2.** The participant runtime, the store read, the demo narration ("alice's and bob's
  participants agree on 2 shared contracts"), and the integration tests.

**Integration tests**, in `altcanton-participant/tests/commitments.rs`, Docker group:

- Two participants share a contract, and each reports `commitment matched` for the other.
- A contract deleted from one store by hand makes both report `ACS commitment mismatch` at the next
  change. This is the test that must fail if detection breaks.
- A participant with no shared contracts receives a commitment and reports `no shared contracts`.
- A reassigned contract leaves the source domain's digest and enters the target's, and both pairs
  still match.

**Sabotage rows**, run and listed in ACS-2's PR body: drop the counter from H2 (the reassignment
test must redden), exclude observers from H1 (a test with an observer-only host must redden),
and flip the `<=` in A3's history lookup to `<`.

**Follow-ups, not in this design.** Persist received commitments (C2). A `commitments inspect`
command that exchanges the group hashes of a mismatching pair, to find the stakeholder group that
differs. Pruning, which would use matching commitments as its gate.
