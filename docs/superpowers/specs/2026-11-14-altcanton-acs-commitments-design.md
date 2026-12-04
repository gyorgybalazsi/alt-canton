# ACS commitments — design

**Status: proposed, not approved. Rewritten 2026-12-04 against Canton's redesigned commitment
pipeline, and against `main` at `a64b463`, after an independent review.** Section 6 lists the
choices that wait for György. Section 8 lists the review's findings and what changed.

**Goal.** Two participants that share active contracts on a domain periodically exchange a signed
hash of exactly those contracts, and each flags a mismatch. This is Canton's fork detection
(Canton calls it ACS commitments). It finds participants whose processing of the shared ledger
diverged: a missed or extra sequence, a bug in the apply path, a view one host discarded, or a
malicious host. Digests are kept incrementally, so an edit to a store that bypasses processing is
invisible to the exchange. S2's consistency check, run at startup, catches that kind instead.

**Scope.** Detection and reporting only. Canton uses matching commitments to decide when a
participant may prune its history. This repository has no pruning; issue #254 asks for it, and
it would build on this design. Mismatch-inspection tooling (opening a digest to find the
contract that differs) is left out too. Section 7 lists both as follow-ups.

---

## 1. What Canton does

**Source.** Canton, Apache-2.0, at `3694e3fb1cbb003008975ad4084381003e6e1af9` (committed
2026-11-23), **read 2026-12-04**. Paths are abbreviated:

- `C/` = `community/participant/src/main/scala/com/digitalasset/canton/participant/commitment/`
- `DO` = `community/participant/src/main/scala/com/digitalasset/canton/participant/digest/DigestOps.scala`
- `LEG` = `community/participant/src/main/scala/com/digitalasset/canton/participant/pruning/AcsCommitmentProcessor.scala`
- `PB` = `community/base/src/main/protobuf/com/digitalasset/canton/protocol/v32/acs_commitments.proto`
- `PR` = `docs-open/src/sphinx/overview/explanations/canton/pruning.rst`

**Canton runs two pipelines.** The legacy one is `LEG`, with one running hash per stakeholder
group. The redesign is the `C/` package: per-party digests, persisted journals, and interval
matching. A participant config flag, `AcsCommitmentConfig.DisableOldAcsCommitmentProcessor`,
turns the legacy one off. **This design follows the redesign.** An earlier draft followed the
legacy pipeline and is replaced.

The docs (`PR`) still describe the legacy pipeline. Its reasons still hold for the redesign,
because the redesign keeps its purpose and its hash.

1. **Purpose.** Two participants that host stakeholders of the same contract on a domain
   exchange signed commitments to their shared active contracts (`PR:315-325`). In the redesign a
   pair that shares nothing exchanges nothing, because only non-empty digests are sent
   (`C/InMemoryDigestAccumulator.scala` `snapshotForUpdate`, `:868`, reports an empty digest as none, and `C/AcsCommitmentSender.scala` `makeInternalDigests` sends nothing for it).
   - **Reason stated** (`PR:273-299`): honest participants that agree on their shared state behave
     alike, and signed commitments let neither later deny that agreement (non-repudiation).
2. **The element is per pair of parties.** For a contract activation or deactivation, and for
   each of its stakeholders `s`, the participant hashes one element per locally hosted
   stakeholder `l`: `cid ‖ reassignmentCounter ‖ p1 ‖ p2`, where `(p1, p2)` is `(l, s)` ordered
   (`DO` `partyDeltasForSingleContractChange`, `:60-101`, `singleDigestByteArray`, `:121-130`,
   `orderedPartyPair`, `:139`). The sum of those elements is added to, or removed from, **the
   digest of party `s`**.
   - **No reason stated.** The effect, which this design relies on, is symmetry. If P hosts `a`
     and Q hosts `b` on a contract with stakeholders `{a, b}`, P adds `(a, b)` to `b`'s digest, and
     Q adds `(a, b)` to `a`'s digest. Each side's digest for the other then holds the same element,
     even when one side hosts more of the stakeholders.
3. **A participant's digest is the sum of its parties' digests.** For each counter-participant,
   the participant keeps a digest: the sum of the digests of every stakeholder party that
   counter-participant hosts (`DO` `computeDeltas`, `:19-58`). Only hosts whose onboarding flag is
   clear count (`C/BaseDigestProcessor.scala` `getOnboardedParticipantsOfParties`, `:282-298`).
4. **Hosting changes, in two cases.**
   - **A peer gains or loses a party.** The party's digest is added to, or subtracted from, that
     peer's participant digest (`C/SequentialDigestAccumulator.scala` `handleTopologyChange`,
     `:190-222`). **Reason stated** in its comment: "Adding a party to a participant means the
     party's digest needs to be added to the participant's digest."
   - **This participant gains or loses a party.** The party's active contracts are read, and each
     is re-emitted as a contract change with that party as the only locally hosted stakeholder, an
     activation for an addition and a deactivation for a removal
     (`C/RunningDigestProcessor.scala` `determineClassificationForLocalTopologyChange`,
     `:571-697`). Every element in which the party is the local side moves with it.
   - An onboarding host changes nothing until its flag clears.
5. **The hash is `LtHash16Blake3`.** A BLAKE3 XOF expands an element to 2048 bytes, added or
   subtracted lane-wise as 1024 `u16`s, modulo 2^16, so an archive cancels its create and order does
   not matter (`community/common/src/main/scala/com/digitalasset/canton/crypto/LtHash16Blake3.scala`).
   The wire carries a hash of it (`C/AcsCommitmentSender.scala` `makeInternalDigests`).
   - **Reason stated** (`PR:390-406`): changes are folded in as they happen, so no period end
     traverses the ACS.
6. **Digests are persisted as journals.** The party and participant digests are stored per
   change, with a checkpoint at each reconciliation tick (`C/DigestAccumulator.scala`, the class
   comment: every change up to a checkpoint "MUST" be persisted).
7. **Periods.** At each reconciliation tick, the participant sends each active
   counter-participant with a non-empty digest a commitment for the period from just before that
   digest last changed to the tick (`C/AcsCommitmentSender.scala` `commitmentFromDigest`,
   `:603-618`). The interval is the domain's `reconciliationInterval`, 60 s by default
   (`community/base/src/main/scala/com/digitalasset/canton/protocol/SynchronizerParameters.scala:1002`).
   The send waits a random delay between a configured minimum and maximum fraction of the interval
   (`randomDelay`, `:705`), 0 and 0.9 by default
   (`community/participant/src/main/scala/com/digitalasset/canton/participant/config/ParticipantNodeConfig.scala:627-628`;
   the docs still say 2/3). The send watermark advances only after a send succeeds, and a failed
   send is retried (`processCommitmentsUpTo`, `:239-300`).
   - **Reason stated** for the delay (`PR:482-484`): the sequencer is not flooded at each tick.
8. **A summary to itself.** Each send round also carries an `AcsCommitmentSummary` addressed to
   the sender alone. It lists which counter-participants were sent a commitment, and the digests
   of inactive ones that were held back (`PB:37-57`, `C/AcsCommitmentSender.scala:427`).
   - **No reason stated** in the code.
9. **Receiving.** A commitment is refused with an alarm unless it names this participant, its
   period ends at or before the time it was received, and its signature verifies against the
   sender at the period end (`C/ReceivedAcsCommitmentValidator.scala` `validateEnvelope`,
   `:102-136`).
10. **Matching is interval arithmetic.** At each tick, the participant stores, for each
    counter-participant, an *outstanding* period with its own hashed digest
    (`C/AcsCommitmentPeriodWriter.scala` `writeOutstandingAtTick`). A received commitment splits
    the outstanding periods it overlaps. The parts inside its period become *matched* if the
    digests are equal, and *mismatched* otherwise, with an `ACS_COMMITMENT_MISMATCH` alarm. A
    later commitment can turn a mismatched period matched (`C/ReceivedAcsCommitmentMatcher.scala`
    `matchPeriod`, `:160-262`). No automatic action follows (`PR:431-446`).
    - **Not in the redesign:** the legacy reply of an empty commitment to a peer that shares
      nothing (`LEG` `matches`, `:1808-1861`). The redesign leaves an unexpected commitment as a
      TODO (`C/ReceivedAcsCommitmentMatcher.scala:253`).
11. **Limitations** (`PR:527-551`). A contract created and archived within one transaction never
    enters a digest. A fork that opens and closes between two ticks goes unseen.

---

## 2. The clock

**A1. Periods are record time, on a grid.** Ledger time T1 (#242) stamps a `record_time` on every
`SequencedMessage`. The gRPC sequencer stamps it strictly increasing, and the Solana program never
below the counter's last stamp. The grid is spaced by `reconciliation_interval`, a new field of
`DomainParameters` in whole seconds, starting at the Unix epoch
(`community/base/src/main/protobuf/com/digitalasset/canton/protocol/v30/acs_commitments.proto:11-15`).
Without a `DomainParameters` it is 60 s, as in Canton. A changed interval applies from the
sequence that folds it, and each grid point uses the interval in force at it.
- `DomainParameters { ledger_time_tolerance_micros }` gains a field, which changes that
  variant's wire and its topology hash. Nothing outside this repository reads either, so every
  in-repo fixture that builds one changes with it (CLAUDE.md, "A public interface is not gated
  here").

**A1a. A grid point names a sequence.** The topology ledger is read by sequence, not by time. For
a grid point `E`, `seq(E)` is the last sequence stamped `≤ E`. The counter-participant sets (H3)
and the key a commitment's signature is checked against are read at `seq(E)`. The stakeholders
this participant hosts, `L` in H1, are read at the sequence the change is applied at.

**A2. A tick is a sequenced message.** A participant applies a domain's messages in order. When
the next message's `record_time` passes one or more grid points, the participant closes a
checkpoint at the last grid point passed, `E`, before it applies that message. The checkpoint
covers every message stamped `≤ E`. For each counter-participant with a non-empty digest, it
stores an outstanding period `(max(changed⁻, E_prev), E]`, where `changed` is when that digest last
changed and `E_prev` is the previous checkpoint. It then sends that counter-participant a
commitment for `(changed⁻, E]`, after a random delay of 0 to 0.9 of the interval, Canton's
default.
- **The checkpoint, its outstanding periods and a send watermark are written in the script that
  applies the triggering message**, so a crash loses none of them. After a restart, the
  participant sends every checkpoint past its send watermark, and moves the watermark only after
  a send is ordered, as Canton does.
- **Commitment messages are ticks too.** A round for `E` is ordered within `0.9 I` plus the
  ordering latency after the tick. Only when that passes `E + I` does it trigger another round.
  With `I` at least ten times the ordering latency, a round ends before the next grid point. On
  Solana a submit takes about 2.5 s, so `I` there must be at least 30 s; the default 60 s
  qualifies.

**A3. Every participant on a domain sees the same ticks.** Every subscriber receives every
sequence, with an empty envelope list when nothing is addressed to it
(`altcanton-sync/src/sequencer.rs`, the fan-out comment), and the same `record_time`. Two
participants on a domain therefore close checkpoints at exactly the same grid points. Canton
cannot assume that, and its interval matching does not need it.

**A4. The receiver never buffers.** A sender closes the checkpoint at `E` only after seeing a
message stamped past `E`, so the domain orders its commitment after every message stamped `≤ E`.
The receiver applies in order, so its outstanding periods up to `E` are already stored when it
reads the commitment. Item 9's "period ends at or before the time received" check holds by
construction, and is checked all the same.

**A5. Left out, with reasons.**
- **The self-addressed summary (item 8).** It exists for Canton's batched sends and for inactive
  counter-participants. Here one send round is one `OrderItem`, and every member of a domain is
  active. Canton states no reason, so nothing here is lost by leaving it out.
- **Catch-up mode** (`PR:512-518`), an optimization for load this repository does not carry.
- **The multi-host threshold rule** (`PR:520-525`), which gates pruning only.

---

## 3. What is hashed

**H1. The element.** For a contract change with stakeholders `S` (signatories and observers), and
the stakeholders this participant hosts, `L ⊆ S`: for each `s ∈ S` and each `l ∈ L`, the element
is `canon(cid) ‖ canon(reassignment_counter) ‖ canon(p1) ‖ canon(p2)`, with `(p1, p2)` the pair
`(l, s)` in order, under a new separator `altcanton-acs-element-v1`. Their sum goes into party
`s`'s digest (item 2). A contract this participant only witnessed through divulgence has `L = ∅`,
so it adds nothing.

**H2. Activation and deactivation, as Canton counts them.** A create activates at counter 0. An
archive deactivates at the counter the contract is active at. An unassignment carries the
contract's next counter `c` and deactivates on the source domain at `c − 1`. An assignment
carrying `c` activates on the target at `c`. Canton: "An unassignment with reassignment counter c
cancels out an assignment / create with reassignment counter c-1"
(`community/participant/src/main/scala/com/digitalasset/canton/participant/event/AcsChangeListener.scala:65-94`).
alt-canton's halves carry the same counter: `apply_reassignment` raises the store's counter to the
half's `n` (`crates/altcanton-view/src/reassign.rs`).
- **The delta comes from the half being applied, not from the store's state before and after.**
  Either half may arrive first, and a late unassignment changes no store state
  (`reassign.rs`, module comment). Each half still changes its own domain's digests once.

**H3. Participant digests (item 3).** For each counter-participant Q, the digest is the sum of the
digests of the parties Q hosts, with any permission, read from the topology ledger at `seq(E)`.
Since piece 6 (#235, merged) a `Hosting` names every host, with a permission each, and each is a
counter-participant. This participant's own id is
not a key.

**H4. Hosting changes (item 4), both cases.** At the sequence a topology transaction folds:
- **A peer Q gains or loses party `p`:** `p`'s digest is added to, or subtracted from, Q's
  digest.
- **This participant gains or loses party `p`:** it reads `p`'s active contracts on the domain,
  and adds or removes, for each, the H1 elements with `p` as the only local stakeholder. That
  updates the party digests of every stakeholder, and through them the participant digests. It
  needs one more store read, `active_contracts_of(party, domain)`.

Piece 6's H6 (merged in #235) fixes a party's hosts at its first `Hosting`, apart from removals,
so in practice only removals occur, and both cases above run for every removal. Without the
local case, a participant that loses one of several parties keeps that party's elements, and its
peers mismatch it at every tick. This repository has no onboarding flag, so a host counts from
its `Hosting`.

**H5. The hash.** A reimplementation of `LtHash16Blake3` (item 5), which adds the `blake3` crate.
The workspace holds only `sha2` today. The wire carries `sha256(DS ‖ digest)`, under a second
separator `altcanton-acs-digest-v1`. Both new separators go into `hash.rs`, and
`no_domain_separator_is_a_prefix_of_another` covers them.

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
  are built. The receiver checks it against the sender's member key at the period end.
- One send round is one `OrderItem` on the domain, with one envelope per counter-participant,
  each addressed to that participant only. It works on both the gRPC and the Solana orderer. On
  Solana a round costs one transaction.

**Receiving.** The apply loop decodes the envelope and, as item 9 does, checks that it names this
node, that its period ends at or before the message's `record_time`, and its signature, against
the sender's key at `seq(to_inclusive)`. A failure
logs WARN `commitment refused`. Otherwise it stores the signed commitment and matches it (item 10):
INFO `commitment matched` per matched period, WARN `ACS commitment mismatch` with both digests,
the periods and the peer. A commitment that overlaps no outstanding or mismatched period is logged at INFO
as `unexpected commitment`, because the redesign has not settled that case. Nothing is applied,
rejected or halted. A mismatch is an alarm, as in Canton.

---

## 5. Where the code goes, and what the store holds

| Where | What |
|---|---|
| `altcanton-validation::commitment` (new) | `LtHash16Blake3`, the H1 elements, the party-to-participant sums, the grid and the interval matching. Pure, no I/O, and tested with proptest: order independence, archive cancels create, and the two sides of a shared contract agree whatever each hosts. |
| `altcanton-validation::signature`, `hash.rs` | The three separators and the signing hash. |
| `altcanton-proto` | `AcsCommitment` and its codec. |
| `altcanton-model::topology` | `reconciliation_interval` in `DomainParameters`. |
| `altcanton-participant::commitment` (new) | The checkpoint at each tick, the delayed send, and receiving. The apply loop hands it the contract changes of every sequence it applies, including a partial apply's kept views and reassignments, and the hosting changes of every topology transaction it folds. |
| `altcanton-view::ParticipantStore` | The tables in S1, written in the script that applies the sequence. Two reads: `active_contracts(domain)` for S2, and `active_contracts_of(party, domain)` for H4's local case. |

**S1. What is stored, as Canton (items 6 and 10).** Per domain:
- `party_digest` (party → digest, changed-at) and `participant_digest` (participant → digest,
  changed-at), written in the same script that applies the sequence, so they and the watermark
  move together. Canton keeps a journal of every change. This design keeps the current value
  only, because nothing here reads an old one before pruning exists.
- `commitment_period` (peer, from, to, own digest, state: outstanding, matched or mismatched),
  and the per-domain send watermark, written with the checkpoint (A2).
- `received_commitment`: every signed commitment, as the non-repudiation evidence. Without
  pruning this grows without bound, by one row per peer per tick. Pruning (#254) bounds it.

**S2. A consistency check, as Canton's.** Canton's `C/DigestConsistencyCheckProcessorImpl.scala`
recomputes digests from the active contracts. Here the participant does the same at startup: it
rebuilds `party_digest` from `active_contracts(domain)` and compares. A difference logs WARN
`digest inconsistent with the stored contracts` and keeps the stored digests, so the exchange
still reports what processing produced. That is what catches a store edited by hand. The
integration tests also run the check after every apply.

---

## 6. Choices for György

1. **C1 — clock (section 2).** Canton's record-time grid, `reconciliation_interval` in
   `DomainParameters` (default 60 s), with commitments over periods. **Recommended**, and unchanged
   since the last revision.
2. **C2 — storage (S1).** Store the current party and participant digests, the periods and every
   received commitment, versus Canton's full digest journals. **Recommended: current values
   only.** A journal's history is read only by pruning, which is #254. When pruning comes, the
   journal can come with it.
3. **C3 — on a mismatch.** Alarm only, as in Canton, versus stopping the participant.
   **Recommended: alarm only.** A stop lets any counter-participant halt this one by sending a
   wrong digest.

**Expected mismatches, not choices.**
- **A host that discards a view.** Piece 6 lets a party's host reject a view that its threshold
  approves. Piece 6's demo has `p3`, which lacks the guest, discard dave's view while `p1` and `p2`
  commit it. `p3` then lacks a contract that its peers hold, and commitments report a mismatch for
  as long as the contract lives. The mismatch is true, and reporting it is the point.
- **A subscriber the gRPC sequencer dropped.** The sequencer drops a subscriber whose channel is
  full and replays nothing (`altcanton-sync/src/sequencer.rs`). That participant then diverges,
  and commitments report it, correctly.

**The added-host case.** The redesign handles a host added to a party with live contracts by
moving the party's digest (H4). The new host's own digest still lacks the contracts, because it
never received them. Canton closes that gap with party replication, and its docs expect mismatches
until the replication finishes (`docs-open/src/sphinx/participant/howtos/operate/parties/party_replication.rst:296-298`).
Piece 6's H6 rules the case out here.

---

## 7. Plan and tests

Two PRs after this one:

- **ACS-1.** `commitment` in `altcanton-validation`, the separators, the signing hash, the proto
  codec and the `DomainParameters` field. Unit and proptest only.
- **ACS-2.** The participant runtime, the store tables, the demo narration ("alice's and bob's
  participants agree on their shared contracts"), and the integration tests.

**Integration tests**, in `altcanton-participant/tests/commitments.rs`, in the participant group,
which starts `surreal` servers. Each test's genesis sets `reconciliation_interval` to 1 s, and a
driver submits a no-op command each second, so ticks arrive on a quiet domain. The demo sets 5 s
for the same reason.

- Two participants share a contract, and each reports `commitment matched` for the other.
- Diverged processing makes both report `ACS commitment mismatch` at the next tick: one
  participant's apply loop is fed a transaction its peer never receives. This is the test that
  must fail if detection breaks.
- A contract deleted from one store by hand makes S2 warn at the next start.
- A participant hosting two of a contract's three stakeholders still matches the one hosting the
  third. This pins item 2's symmetry.
- A reassigned contract leaves the source domain's digests and enters the target's, and both pairs
  still match.
- A host removed from a party: P hosts `a` and `c`, Q hosts `b`, contracts `{a,b}` and `{c,b}`
  exist, and `a` is removed from P. P and Q still match. This pins H4's local case, which the
  review found missing.

**Sabotage rows**, run and listed in ACS-2's PR body. The review showed that a row symmetric for
both honest sides reddens nothing in a test of two honest nodes, so each row targets a one-sided
test:
- Drop the party pair from H1. A unit test whose two sides disagree on a stakeholder must stop
  reporting a difference. The stakeholder that differs must be one the counter-participant hosts:
  with Q hosting `b` and `c`, P seeing `{a,b}` against Q seeing `{a,c}`. A stakeholder neither
  side hosts, as in `{a,b,d}` against `{a,b,c}`, enters neither side's digest for the other, with
  or without the pair.
- Drop the counter from H1. A unit test that an assigned contract hashes differently from a
  created one must redden.
- Deactivate an unassignment at `c` rather than `c − 1`. A unit test that a create followed by an
  unassignment leaves the source domain's digest empty must redden.
- Run H4's local case before its remote one. A unit test of a party moving between two
  participants must redden.
- Flip the `≤ E` in A2's checkpoint cut to `< E`. A unit test of the cut with a stamp exactly on a
  grid point, which Solana's whole-second stamps produce, must redden.
- Remove H4's local case. The removed-host integration test must redden.

**Follow-ups, not in this design.** Pruning (#254), with Canton's digest journals. A `commitments
inspect` command that opens a mismatching pair's party digests to find the contract that differs.
Catch-up mode.

---

## 8. Independent review, 2026-12-04

A reviewer read this design against Canton at `3694e3f` and `main` at `a64b463`, with none of the
author's reasoning. Each finding below was checked against the source before it was taken.

| # | Finding | Disposition |
|---|---|---|
| 1 | H4 missed the local hosting change, so removing one of a participant's parties caused a permanent mismatch. | Fixed: item 4, H4, a new test and a sabotage row. Confirmed at `C/RunningDigestProcessor.scala:571-697`. |
| 2 | The hand-deletion test could not pass, because digests are incremental. | Fixed: the Goal is restated, the mismatch test diverges processing, and S2 runs at startup. |
| 3 | Two of the three sabotage rows could not redden a two-honest-node test. | Fixed: the rows now target one-sided unit tests. |
| 4 | The unassignment counter was ambiguous. Canton deactivates at `c − 1`. | Fixed: H2. Confirmed at `AcsChangeListener.scala:65-94`. |
| 5 | A restart mid-period lost the delayed send and the outstanding periods. | Fixed: A2 writes the checkpoint, the periods and a send watermark with the apply. |
| 6 | Period-end lookups needed a sequence. | Fixed: A1a. |
| 7 | The design was stale against `main`: #235–#238 and #248 had merged. | Fixed: references updated, and H3 re-read against the merged `Hosting`. |
| 8 | Tests and the demo had no way to force a tick, and commitment-only rounds were not analysed. | Fixed: a short interval and a traffic driver in the tests; A2 bounds the interval against ordering latency. |
| 9 | Citations: the 60 s default is at `:1002`, the no-send rule is the redesign's, and the delay default is 0.9, not 2/3. | Fixed. Confirmed at `ParticipantNodeConfig.scala:627-628`. |
| 10 | `DomainParameters` changes its wire and hash, interval changes were unspecified, and received commitments grow without bound. | Fixed: A1 and S1. |
| — | Suspicions: an honestly discarded view, and a dropped gRPC subscriber, would show as mismatches. | Accepted as true mismatches, in section 6. |

The review also confirmed, by reading the code:
- H1's symmetry for multi-host parties, for observers, and for a participant hosting several
  stakeholders.
- That transient contracts cancel, and that divulged ones add nothing.
- A3 on both the gRPC and the Solana path.
- A4, C3 and the signature binding.
- The section 1 line ranges, apart from those in finding 9.
