# Piece 2c — reassignment between domains

**Goal:** a contract created on domain A moves to domain B, and a transaction on B then uses it.
Two confirmation requests carry the move, an unassignment on A and an assignment on B, and only a
participant that hosts a stakeholder on both domains judges either one.

**Status:** design and plan, 2026-09-27. The rules come from the pilot's six decisions in §8 of
the reassignment reading, and from T12 of the topology design. **One choice was open, R2.** This
document proposed a default for it, and the pilot confirmed it on 2026-09-27.

**Sources.**

- `2026-09-26-altcanton-canton-reassignment-reading.md`, "the reading" below. Its §8 holds the
  decisions, and its §7 table says what 2c adopts, adapts or declines.
- `2026-09-27-altcanton-topology-ledger-design.md`, T12 and its §7: the unassignment names a
  sequence on the target's topology, and validators judge the target side at exactly that one.
- `2026-09-26-altcanton-2a-plural-ordering-authority-design.md`, whose D3 kept the domain out of
  every hash and left the wider question to 2c.

Every code reference below was read at `68d3f3f` (main).

---

## 1. The shape, in one paragraph

**A reassignment request is one view, and the mediator cannot tell it from a transaction.** The
mediator already reads nothing but hashes and informees, so a reassignment reaches it as an
ordinary `InformeeTree` with one view and no subviews. Canton's mediator has no reassignment
branch either (the reading, §3). The recipients get a new envelope, `ReassignmentEnvelope`, in
place of a `ViewEnvelope`, and judge it with a new check set. The verdict, the settlement notice,
the locks and the pending entry all travel the paths a transaction uses, keyed by root hash as
before. **The transaction tree, the decomposition and conformance do not change**, which is the
cost the reading's finding 1 said 2c could avoid.

## 2. Decisions

The pilot's six decisions (the reading, §8) are D1 to D6 there. The rows below say how this
repository builds each, and add what the reading left open.

- **R1. Two request kinds, one view each** (decisions 1 and 3). An unassignment and an
  assignment, each moving one contract. The view carries a 32-byte seed, as Canton's carries a
  uuid, so a rejected request can be sent again under a new root. Without it the mediator's
  settled-roots record would answer a retry with the first reject (issue #84's rule).
- **R2. The domains enter a reassignment's hashes as content, and a transaction's hashes stay
  free of them.** This is the choice 2a's D3 left open. It was proposed as a default, and the
  pilot confirmed it on 2026-09-27. §3 gives the reason.
- **R3. The counter is kept** (decision 2). A `Created` node gains `reassignment_counter`, absent
  meaning 0. An unassignment declares `n`, and every recipient holding the contract requires it
  active on the source at `n − 1`. An assignment declares the same `n`, and a reassigning
  participant requires the contract in transit to the target at `n`.
- **R4. The reassignment id is `H(DS ‖ source ‖ target ‖ unassignment sequence ‖ contract id ‖
  counter)`**, the reading's adapted row: this repository's request sequence in place of
  Canton's timestamp. The assignment carries it and the unassignment's sequence, every recipient
  recomputes it, and a reassigning participant compares it with the one it stored.
- **R5. Confirmers are the signatories, unanimously; observers are plain informees** (decision
  6). The threshold is the signatory count, which is what 3d's mediator already enforces.
- **R6. An abstain is a rejection whose code is in the abstain class** (decision 4). Two codes
  join §7.2's set as abstains: `not_reassigning` and `unassignment_unknown`. §4 says why this
  needs no wire field.
- **R7. Only a reassigning participant judges** (the pilot's voting rule). A participant is
  reassigning when it hosts some stakeholder on the source and on the target. One that is not
  abstains for the confirming parties it hosts. **Every stakeholder must have a reassigning
  participant**, on both sides, which under one host per party means each stakeholder's host on
  the source is its host on the target. A reassigning participant that finds a stakeholder
  without one abstains, because that is a target-side failure and Canton abstains on every one
  (the reading, §3).
- **R8. T12's field is carried and read.** An unassignment names `target_topology_seq`, the
  submitter's applied head on the target. A reassigning participant reads the target's map at
  exactly that sequence. **Under today's static map nothing waits**, since every sequence answers
  alike; T12's wait for a participant whose target stream lags arrives with piece 3, which gives
  the field its meaning without a wire change.
- **R9. No exclusivity window and no automatic assignment** (decision 5). The participant's
  `Reassign` call submits both halves itself, one after the other, as Canton's router does.
- **R10. A contract in transit is not usable anywhere.** On the source it is no longer active,
  and on the target it is not there yet. The router refuses it before ordering, and recipients
  refuse a transaction touching it under `consistency` on the source and `wrong_domain` on the
  target.

## 3. Why the domains enter a reassignment's hashes, and a transaction's do not (R2)

**D3's argument still holds for a transaction.** An envelope carries the preimage of its own root
hash, and nothing signs it, so a replayer recomputes any binding. What protects a transaction is
the recipient's comparison of held contracts against the delivering domain (`check_view_domain`),
and a binding in the hash would add nothing to it.

**A reassignment names its domains as what it asks for.** "Move contract c from A to B" is its
content, and the view hash covers a view's content, so the two domains are in the hash because
they are in the view. That is not a replay guard, and nothing here relies on it as one. **The
guard is the same comparison D3 relies on**: an unassignment's recipient refuses one whose source
is not the delivering domain, and an assignment's recipient refuses one whose target is not.

**The reassignment id hashes both domains too**, as Canton's does (`Tags.scala:290-306`). Its job
is to name one move, and a move names two domains.

**The alternative, a domain in every hash, is declined.** It would change every transaction's
root hash for no guard, and every pinned hash test with it.

## 4. The abstain (R6)

**Under unanimity an abstain ends a view exactly as a reject does.** The threshold is the count of
confirming parties, so one confirming party that does not approve leaves it unreachable, and the
mediator settles at once, as it already does for a reject (`mediator.rs:458-471`). Canton settles
the same way once a threshold becomes unreachable.

**So the difference lives in the code, not in a field.** An abstain is a `ViewResponse` with
`approve: false` and a reason whose code `ReasonCode::is_abstain` answers true for. The mediator
logs it as an abstain, the verdict carries the code, and the submitting participant's client reads
it. A client can retry an assignment rejected under `unassignment_unknown`, and must not retry one
rejected under `reassignment`.

**A wire field was weighed and declined.** It would touch forty struct literals and every codec
round trip to carry a bit the code already carries, and the mediator would read it nowhere.

## 5. The request

**The view** (`altcanton_validation::reassignment`):

| Field | Unassignment | Assignment |
|---|---|---|
| `seed` | 32 bytes, from the client | 32 bytes, derived from the client's |
| `contract` | the whole contract, as an `InputContract` | the same |
| `counter` | stored counter + 1 | the unassignment's |
| `source`, `target` | both | both |
| `target_topology_seq` | the submitter's applied head on the target | — |
| `unassignment_seq`, `reassignment_id` | — | both |
| `informees`, `threshold` | stakeholders, signatories confirming | the same |

**The view hash** is `view_hash_from_parts` over four field hashes: a new core hash over the
kind's fields under `altcanton-reassign-core-v1`, the ordinary inputs hash over the one contract,
the ordinary informee hash, and the ordinary anchors hash of no subviews. **So the mediator's
recomputation (`check_tree`'s check 1) needs no change**, and the root hash is `root_hash` over
that one view hash and the one submitter.

**The id's separator is `altcanton-reassignment-id-v1`.** Both join the separators in `hash.rs`
and must pass `no_domain_separator_is_a_prefix_of_another`.

**The wire** (`confirmation.proto`): `ReassignmentEnvelope { string kind = 1; string submitter =
2; ReassignmentView view = 3; }`, with `kind` always `"reassignment"`. **Field 1 is a string for
the reason `SettlementNotice` gives**: a `ViewEnvelope`'s field 1 is a 32-byte root hash, so each
fails to decode as the other in both directions, and a test measures both.

## 6. What a recipient checks

**Every recipient, in order.** A failure rejects under `reassignment` unless it says otherwise.

1. The view hash and the root hash recompute (`view_hash`).
2. The declared source differs from the target.
3. The delivering domain is the source for an unassignment and the target for an assignment
   (`wrong_domain`).
4. The informees are exactly the contract's stakeholders, the signatories confirming, and the
   threshold is the signatory count (`informees`).
5. The submitter is a stakeholder, and the delivering domain's map places it on the sender.
6. An assignment's id recomputes from its own fields.
7. The contract is not locked by another root (`conflict`).
8. **An unassignment, at a recipient holding the contract:** the store holds it active on the
   source at `counter − 1`, and the carried copy equals the stored one.

**Then the voting rule.** A recipient that is not reassigning abstains with `not_reassigning`.
A reassigning one checks the target side at `target_topology_seq`, and abstains with
`not_reassigning` when a stakeholder has no reassigning participant.

**An assignment at a reassigning participant** then needs its own unassignment: the contract in
transit to this target at this counter, with the stored id equal to the carried one. Absent, it
abstains with `unassignment_unknown`. A contract already assigned at this counter rejects under
`reassignment`, which is Canton's `AssignmentCompleted`.

**A recipient answers only for the confirming parties it hosts**, as today. One hosting only
observers sends nothing and still applies the verdict.

## 7. The store

**Three properties on `Created`, and all three join `RESERVED_CREATED`.** `domain` now names
the domain the contract sits on, and an assignment moves it. `reassignment_counter` holds the
counter. `reassigned_to` is set while the contract is in transit and removed by its assignment.

**`ContractStatus` gains `ReassignedAway { target, counter }`**, the reading's fourth status. A
recipient's store read answers it for a contract with `reassigned_to` set, and Layer 1's
consistency check refuses such a target as not active.

**A `Reassignment` node records each half**, beside the `Transaction` nodes: its domain, the
verdict's sequence as `offset`, the request sequence, the root hash, the kind, the counter, both
domains and the id, with `UNASSIGNS` or `ASSIGNS` to the contract and `REQUESTED` from the
submitter.

**Either half may apply first at a participant that does not judge**, because nothing orders two
domains. So a half whose counter the store has already passed writes its node and changes no
state. An assignment for a contract the store does not hold writes it from the carried copy, which
is how Canton's non-reassigning participants learn a contract (the reading, §4).

## 8. The participant

- **`Route` gains the domain's party map**, which the voting rule reads for both domains.
- **The apply loop decodes a `ReassignmentEnvelope` before a `ViewEnvelope`**, reads the
  contract's reassignment state from the store, and hands both to `ApplyState::on_reassignment`.
  That takes the lock, records a `Pending` carrying the half to write, and answers. The verdict
  path is today's, and an approved half goes to `altcanton_view::apply_reassignment` instead of
  `apply_views`.
- **`Submission.Reassign`**, a new RPC: submitter, contract, target domain, seed. It unassigns,
  waits for its own outcome, assigns, and waits again. **An assignment rejected under
  `unassignment_unknown` is retried up to three times**, each under a fresh seed derived from the
  client's, because a reassigning participant that has not applied the unassignment yet abstains
  rather than waits. The response carries both halves' sequences and outcomes.
- **The router refuses an input in transit** before ordering, naming the target.

## 9. Tasks

1. **Validation.** `ContractStatus::ReassignedAway`, the three reason codes and `is_abstain`, the
   `reassignment` module (view, field hashes, id, informee tree, recipient checks as a pure
   function over a store state), the two separators.
2. **Proto.** The envelope and its codec, with round trips whose every fixture value differs from
   its default, and the two-way decode test against `ViewEnvelope`.
3. **Mediator.** Log an abstain as one, and a test that one abstain settles a unanimous view.
4. **Store.** The three properties, the status read, `resolve_contract`'s `active`, and the
   reserved names.
5. **View.** `apply_reassignment`, both halves and both orders, and the reassignment state read.
6. **Participant.** `Route.party_map`, the apply loop's arm, `ApplyState::on_reassignment`, the
   router's refusal, the `Reassign` RPC.
7. **An end-to-end test**: one participant on two in-process synchronizers creates on A,
   reassigns to B and exercises on B. A second contract, whose observer's participant is on A
   only, makes the signatory's participant abstain, so its unassignment fails with
   `not_reassigning` and it stays on A. The observer's participant hosts no confirming party, so
   the abstain that settles the view is the signatory's (R7).
8. **The demo**, `demo-multidomain-up`, gains the reassignment and the exercise after it.

## 10. Accepted gaps

- **No wait on `target_topology_seq`.** Under a static map it cannot change an answer. Piece 3
  adds the wait T12 describes.
- **A participant that writes an assigned contract it never held trusts the carried copy.** The
  store keeps no node seed, so the contract id cannot be re-derived there. The signatories'
  reassigning participants compared the copy with their own stores before approving.
- **An assignment that overtakes its unassignment at a reassigning participant draws an abstain.**
  Canton waits for an unassignment it has started processing; one serial worker over every domain
  cannot wait on another domain's stream without blocking it. The `Reassign` call's retry covers
  the race.
- **No incomplete-reassignment listing.** A contract left in transit stays in transit until an
  assignment succeeds; sending one again is the remedy, as Canton's repair service is its own.
- **The chain path is not exercised.** A reassignment rides the same `Orderer`, and no validator
  test drives one.
