# ACS commitments — design

**Status: proposed, not approved. Revised 2026-12-04 against `main` at `b0a28c7`.** Section 6 lists the choices that wait for György.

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

**Revised 2026-12-04 against `main` at `b0a28c7`.** The first draft used the sequence number as
its clock, because the repository had no sequencer time. Ledger time T1 (#242) stamps a
`record_time` on every `SequencedMessage`. The gRPC sequencer stamps it strictly increasing, and
the Solana program never stamps it below the counter's last stamp. `DomainParameters` (#249)
gives a domain topology-ledger parameters. Together they make Canton's own clock possible, so
this design now follows Canton's clock.

**A1. Periods are record time, on a grid.** The grid is spaced by `reconciliation_interval`, a
new field of `DomainParameters` in whole seconds, and starts at the Unix epoch, as Canton's
(`PB:11-15`). Without a `DomainParameters` it is 60 s, Canton's
`defaultReconciliationInterval` (`community/base/src/main/scala/com/digitalasset/canton/protocol/SynchronizerParameters.scala:976`).
A change takes effect at its sequence, as Canton's does (`PR:333-335`).

**A2. A tick is a sequenced message.** A participant applies a domain's messages in order. When
the next message's `record_time` passes one or more grid points, the participant computes its
commitments at the last grid point passed, `E`, before it applies that message. They cover the
state after every message with `record_time ≤ E`. It sends one to every counter-participant
(H4), for the period `(E_prev, E]`, where `E_prev` is the last grid point it sent one at. The send
is delayed by a uniform random fraction of up to 2/3 of the interval, as Canton's (`PR:482-484`).
It is not skipped when nothing changed, which is also Canton's behaviour (`PR:474-478`).

**A3. Every participant on a domain sees the same ticks.** Every subscriber receives every
sequence, with an empty envelope list when nothing is addressed to it
(`altcanton-sync/src/sequencer.rs`, the fan-out comment), and with the same `record_time`. Two
participants on a domain therefore compute at exactly the same grid points. Canton cannot assume
this, because a participant there sees only the messages addressed to it (`PR:374-387`).

**A4. The receiver never buffers.** A sender computes at `E` only after it has seen a message
stamped past `E`, so the domain orders its commitment after every message stamped `≤ E`. The
receiver applies in order, so it has computed its own commitments at `E` by the time it reads the
remote one. Canton buffers a commitment that arrives before its processor reaches the period end
(`ACP` `checkCommitment`, `:1736-1765`), because its commitment processor runs behind its event
processing. Here the check runs inline in the apply loop.

**A5. Comparison is Canton's.** The receiver compares the remote digest with each of its own
computed commitments for the sender whose period overlaps the remote period. Every one must be
equal (`ACP` `checkMatchAndMarkSafe`, `:1863-1890`, and `matches`).

**A6. Two Canton features are left out.** Catch-up mode skips periods for a participant that lags
behind its peers (`PR:512-518`). The threshold rule lets a multi-hosted party's contracts be
pruned once threshold-many hosts match (`PR:520-525`). Catch-up is an optimization for load this
repository does not carry. The threshold rule gates pruning, which this repository does not have.

---

## 3. What is hashed

**H1. The ACS of a commitment.** It is the set of contracts active on the domain at the period end
`E`, with at least one stakeholder (signatory or observer) hosted on this participant. A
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
group holds a party that the counter-participant hosts, with any permission, read from the
topology ledger at the last sequence stamped `≤ E`. Canton counts every active host of a
stakeholder, whatever its permission (`ACP` `stakeholderCommitmentsPerParticipant`). Piece 6
(#235, open) gives a party several hosts, and each of them is a counter-participant. The wire carries `sha256(DS ‖ sum)`, under a second separator `altcanton-acs-digest-v1`.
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
                        int64 from_exclusive = 5;   // record time, microseconds
                        int64 to_inclusive = 6;
                        bytes digest = 7;           // 32 bytes
                        bytes signature = 8; }      // ed25519, the sender's member key
```

- The signature covers every other field under a third separator,
  `altcanton-acs-commitment-sig-v1`, in `altcanton_validation::signature`, as piece 5's signatures
  are built. The receiver checks it against the sender's member key at the period end, as Canton
  does (`ACP` `checkCommitmentSignature`).
- One send round is one `OrderItem` on the domain, with one envelope per counter-participant,
  each addressed to that participant only. It works on both the gRPC and the Solana orderer,
  because both take an `OrderItem`. On Solana a round costs one transaction.

**Receiving.** The apply loop decodes the envelope and checks it in this order:

1. The envelope's sender, the message's `sender` and the signature agree. Otherwise WARN
   `commitment refused` and drop it.
2. `counter_participant` is this node. Otherwise drop it.
3. Store the signed commitment (S1), then compare it with the local commitments whose periods
   overlap (A5). If none is stored, because the period predates this node's store, log INFO
   `commitment too old to check`.
4. Equal: INFO `commitment matched`. Different: WARN `ACS commitment mismatch`, with both digests,
   the period and the peer. If the local digest is empty and the remote one is not, the event says
   `no shared contracts`, as Canton's.
5. When the local state is empty and the remote one is not, reply with an empty commitment for
   the same period, so that the sender reports the mismatch too, as Canton does. An empty
   commitment is never answered, so two nodes cannot loop.

Nothing is applied, rejected or halted. A mismatch is an alarm, as in Canton.

---

## 5. Where the code goes, and what touches the store

| Where | What |
|---|---|
| `altcanton-validation::commitment` (new) | `LtHash16`, the stakeholder-group map, the per-counter-participant digest, the grid and the period overlap. Pure, no I/O, and tested with proptest: order independence, and that archive cancels create. |
| `altcanton-validation::signature`, `hash.rs` | The three separators and the signing hash. |
| `altcanton-proto` | `AcsCommitment` and its codec. |
| `altcanton-participant::commitment` (new) | The tick, the jittered send, and receiving. The apply loop hands it an `AcsDelta` (activations and deactivations) for every sequence it applies, built from what it applied, including a partial apply's kept views and reassignments. |
| `altcanton-model::topology` | `reconciliation_interval` in `DomainParameters`. |
| `altcanton-view::ParticipantStore` | **One read**: `active_contracts(domain)`, returning each active contract's id, stakeholders and reassignment counter. **Two writes**: a commitment this node computed, and a signed commitment it received, each keyed by domain, peer and period. |

**S1. What is stored, as Canton.** The running hashes are not stored. At startup, the participant
reads `active_contracts` once per domain and rebuilds them, as Canton's
`computeRunningCommitmentsFromAcs` can. It then keeps, in memory, a map from contract id to its
group and counter, so that a deactivation needs no store read. The commitments it computes, and
every signed commitment it receives, are stored, as Canton's `AcsCommitmentStore` stores them
(`ACP` `checkSignedMessage` stores before it compares). The received ones are the
non-repudiation evidence, and the computed ones let a commitment that arrives after a restart
still be checked. The store has been SurrealDB since #208. The write goes in the same script
that applies the sequence, so a computed commitment and the watermark move together.

**S2. A self-check, as Canton's.** In Canton, `checkRunningCommitmentsAgainstACS` recomputes the
hashes from the store and compares them with the running ones. A debug-build assertion does the
same here after every apply in the integration tests, which catches a delta that misses a change.

---

## 6. Choices for György

1. **C1 — clock (A1–A4). Revised.** Canton's record-time grid, with `reconciliation_interval`
   in `DomainParameters` (default 60 s), and commitments over periods. The alternative is the first
   draft's "as of one sequence", sent on a local timer. **Recommended: Canton's grid.** #242 makes
   it possible, it follows Canton, and A3 keeps the first draft's advantage: no buffering.
2. **C2 — persistence (S1). Revised.** Store every received signed commitment and every computed
   one, as Canton does, versus reporting them only in the event stream. **Recommended: store
   them.** The first draft deferred this until the SurrealDB migration landed, and #208 has landed.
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

**Integration tests**, in `altcanton-participant/tests/commitments.rs`, in the participant group, which starts `surreal` servers:

- Two participants share a contract, and each reports `commitment matched` for the other.
- A contract deleted from one store by hand makes both report `ACS commitment mismatch` at the next
  change. This is the test that must fail if detection breaks.
- A participant with no shared contracts receives a commitment and reports `no shared contracts`.
- A reassigned contract leaves the source domain's digest and enters the target's, and both pairs
  still match.

**Sabotage rows**, run and listed in ACS-2's PR body: drop the counter from H2 (the reassignment
test must redden), exclude observers from H1 (a test with an observer-only host must redden),
and flip the `≤ E` in A2's period cut to `< E` (a message stamped exactly at a grid point must
redden a test).

**Follow-ups, not in this design.** Catch-up mode (A6). A `commitments inspect`
command that exchanges the group hashes of a mismatching pair, to find the stakeholder group that
differs. Pruning, which would use matching commitments as its gate.
