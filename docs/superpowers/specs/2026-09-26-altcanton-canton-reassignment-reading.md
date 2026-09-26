# Canton's reassignment protocol — a reading for 2c

**This is the reading the multi-domain review owes before 2c designs anything.** Its §8 question 2
asks what Canton's reassignment protocol actually requires, and says 2c owes the answer first. This
document answers it. It designs nothing. Each rule below names the Canton file, the symbol and the
date read, as §2 of the 3d design requires, and says whether Canton states a reason for it.

**Source.** Canton, Apache-2.0, at `c548c9ba15d1f22f820ec2409d972b2b9e04a73b` (committed
2026-09-16), **read 2026-09-26**. Paths are abbreviated:

- `RA/` = `community/participant/src/main/scala/com/digitalasset/canton/participant/protocol/reassignment/`
- `D/` = `community/base/src/main/scala/com/digitalasset/canton/data/`
- `DOC` = `docs-open/src/sphinx/overview/explanations/canton/multi-synchronizer.rst`
- `REQ` = `docs-open/src/sphinx/overview/explanations/canton/requirements.rst`

**Method.** Three readers covered the unassignment code, the assignment code, and the docs with the
routing code. Four citations that carry a conclusion here were re-read against the source by hand:
`DOC:448-456` (no global causality), `ReassigningParticipantsComputation.compute` (`RA/…:40-68`,
thresholds on both sides), `AssignmentValidation` (`RA/…:343-352`, the exclusivity rule) and
`UnassignmentProcessingSteps.localRejectFromActivenessCheck` (`RA/…:762-792`, the counter). Each
held. The rest are the readers' citations and were not re-read.

**Canton's word is "synchronizer"; this repository's is "domain".** They name the same thing here:
one ordering authority with its own mediator, which is D1 of the 2a plan.

---

## 1. The findings that change 2c's shape

1. **A reassignment is not an action in a transaction.** It is its own request kind, with its own
   two-leaf tree and exactly one view, and no Daml choice runs (`D/UnassignmentViewTree.scala:33-35`,
   `D/ReassignmentViewTree.scala:21-22`; `ReassignmentValidation.authenticateContracts`,
   `RA/ReassignmentValidation.scala:175-205`). **The review's silence 4 prices 2c at 59 files**,
   because it assumes a fourth variant of `Action` and `CoreKind`. Canton's shape does not need
   one. A reassignment request beside the confirmation request leaves the transaction tree, the
   decomposition and conformance untouched. **This is the largest cost 2c can avoid**, and the
   review's count does not apply to it.
2. **Current Canton has no causality tracking across synchronizers.** `DOC:448-456`: "Since time
   cannot be compared across Synchronizers, we decided to not offer any guarantees with respect to
   global ordering of events … **there is no global causality on the updates stream**." A
   participant may see `assigned, archived, created, unassigned` for one contract (`DOC:458-476`).
   Only each synchronizer's own projection is causally consistent (`DOC:478-483`). No file in the
   whole tree at `c548c9b` has "causal" or "vector clock" in its path apart from one Daml test, and
   the requirements never say "causality". **Theory §2's first sentence, "Canton uses
   privacy-aware vector clocks", is false for this revision.** Section 6 says what that means for
   2b.
3. **The unassignment is the step that protects against a double spend, and the assignment
   trusts it.** An assignment carries no proof or verdict from the source. It carries an id, and a
   target participant validates it against unassignment data it stored itself
   (`AssignmentValidation`, `RA/AssignmentValidation.scala:72-103`). A participant without that data
   abstains. **So Canton does exactly what the review's section 7 says 2c must not do silently**:
   a participant that did not see the source half cannot judge the target half. Canton's answer is
   to take such a participant out of the vote, not to give it a causal summary.

---

## 2. The model

**Two steps, non-atomic.** An unassignment on the source, then an assignment on the target. Each
is a full confirmation request on its own synchronizer (`DOC:151-166`). "The reassignment of a
contract is thus a **non-atomic** procedure … Once the unassignment is successful, the contract is
marked as **pending assignment** and cannot be used until the assignment is performed"
(`DOC:177-179`).

**A contract's state gains one value.** On unassignment commit, every participant that processed
the request marks the contract `ReassignedAway(target, counter)` in its active contract store
(`ActiveContractStore.scala:715-737`). Its doc says the state does not imply that the assignment
happened. This is the fourth `ContractStatus` the review's claim 8 asks for, and it carries the
target and the counter.

**The reassignment counter.** Zero at creation, plus one per unassignment, and an unassignment and
its assignment carry the same value (`DOC:185-188`). The unassignment's submitter reads
`Active(tc)` and sends `tc + 1`. Each validator requires the prior state to be exactly
`Active(declared − 1)`, and otherwise rejects with `ActivenessCheckFailed`
(`UnassignmentProcessingSteps.localRejectFromActivenessCheck`, `RA/…:767-776`). The assignment
checks equality with the stored value (`InconsistentReassignmentCounters`,
`RA/AssignmentValidation.scala:251-263`). **Reason absent** for the counter rules. The docs define
the counter and never say what it protects. **It is not needed for the id to be unique**, because
the id also hashes the unassignment's sequencing time. My inference is that it is a per-contract
logical clock: it orders one contract's moves without comparing time across synchronizers, which
`DOC:450-451` says cannot be done.

**The reassignment id.** `ReassignmentId.V0` is SHA-256 over the logical source id, the logical
target id, the unassignment's sequencing timestamp on the source, and the `(contract id, counter)`
pairs sorted by contract id (`Tags.scala:290-306`). The submitter cannot know it in advance,
because the timestamp is assigned by sequencing. Every assignment recipient recomputes it from the
tree (`FullAssignmentTree.isReassignmentIdValid`, `D/AssignmentViewTree.scala:459-470`). **Reason
absent** for the formula.

**A batch shares one stakeholder set.** One unassignment moves contracts whose signatories and
stakeholders are identical, and an empty batch is refused (`ContractsReassignmentBatch.create`,
`D/ContractsReassignmentBatch.scala:69-93`). **Reason absent.**

---

## 3. The unassignment

**Who submits.** Any stakeholder, not only a signatory, hosted on the submitting participant with
any permission (`ReassignmentValidation.checkSubmitter`, `RA/ReassignmentValidation.scala:26-68`).
**Reason stated in the docs** (`DOC:397-404`): submission permission is not needed, so that Alice can
reassign a contract back and regain the ability to exercise it, and so that decentralized parties,
which cannot submit transactions, can still reassign. **Reason absent** for "stakeholder rather
than signatory".

**What the tree holds.** Two salted leaves from one seed (`RA/UnassignmentRequest.scala:56-57`).

- **The common data**, which the mediator sees: the source id, the mediator group, the
  stakeholders with the signatories marked, the reassigning participants, a uuid and the submitter
  metadata (`D/UnassignmentViewTree.scala:151-159`). It can never be blinded (`:54-60`, reason
  absent).
- **The view**, which only participants see: the contracts with their counters, the target id and
  the target timestamp (`:312-317`).

**The mediator never sees the target or the contracts.** It checks the submitting participant's
signature over the root hash, that every informee has an active participant, and that the
threshold is reachable (`ConfirmationRequestAndResponseProcessor.validateRequest`, which has no
reassignment-specific branch).

**Confirmers.** The signatories plus the submitting participant's admin party, each with weight 1,
and the threshold is all of them. Observers are informees with weight 0
(`ReassignmentMediatorMessage.informeesAndConfirmationParamsByViewPosition`,
`ReassignmentMediatorMessage.scala:28-38`). **Reason stated for signatories only** (`DOC:295-297`):
"Since signatories could archive the contract on the source Synchronizer and (re)create it on the
target Synchronizer, it does not bring additional safety to demand other parties like observers to
confirm." The admin party is there "to guarantee proper authorization"
(`D/ReassignmentViewTree.scala:40-42`), which names the goal and not the mechanism.

**Reassigning participants.** For each stakeholder, the participants hosting it on the source
intersected with those hosting it on the target. The set is the union over stakeholders. Every
stakeholder must have one, and every signatory must have at least its hosting threshold of
confirming reassigning participants, **on both the source and the target**
(`ReassigningParticipantsComputation.compute`, `RA/…:40-68`). The docs say only the target
(`DOC:362-365`), and the code checks both. **Reason stated** (`DOC:264-270`): a participant not
connected to both "cannot perform all the validations … and cannot protect against double spends".
The threshold rule's own reason: "This removes the risk that there are not enough signatory
assigning participants, which would mean that the reassignment cannot be completed"
(`DOC:364-365`).

**A participant that is not reassigning abstains**, for every party it hosts
(`ReassignmentProcessingSteps.responsesForWellFormedPayloads`, `RA/…:469-483`). It still runs the
common checks, and it still commits `ReassignedAway`.

**Checks every recipient runs** (`CommonUnassignmentValidator.performValidation`,
`RA/UnassignmentValidation.scala:126-160`): the contract is active on the source with the right
counter, and is not locked; the submitting participant's signature; the contract authenticates
against its package; the declared stakeholders equal the contract's; the submitter rule. A
reassigning participant also recomputes the reassigning-participant set and compares it
(`ReassigningParticipantsMismatch`), and checks the target side at its own local view of the
target's topology. **Every target-side failure abstains rather than rejects**, with the reason
stated (`RA/UnassignmentValidationResult.scala:151-153`): the local target view may be behind.

**The target timestamp.** The submitter's approximate view of the target's topology time, not a
sequenced proof (`RA/UnassignmentProcessingSteps.scala:155-157`). **Reason stated**
(`DOC:249-251`): "To ensure that all involved participant perform the same validations and reach
the same conclusion". It serves two purposes: the target topology to validate against, and the
baseline of the exclusivity limit (section 4).

**What is kept.** Only reassigning participants store `UnassignmentData`: the contracts with
counters, the reassigning participants, both ids, the target timestamp and the unassignment
timestamp (`D/UnassignmentData.scala:23-36`; stored at `RA/UnassignmentProcessingSteps.scala:651-656`).
**Reason absent** for storing it on reassigning participants only. It follows from the next section,
since only they vote on the assignment.

---

## 4. The assignment

**What it carries.** The reassignment id, the full contract instance, the counters, the
reassigning participants and the unassignment timestamp (`D/AssignmentViewTree.scala:148-158`,
`:325-329`). **No verdict or proof from the source.** The link is the id plus locally stored data.
**Reason absent.** The full instance travels so that a participant that never saw the contract
learns it (`DOC:422-427`, "enters the visibility").

**Who submits.** In practice only a participant that stored the unassignment data, because
submission looks it up first (`AssignmentProcessingSteps.createSubmission`, `RA/…:283-285`). The
submitter must be a stakeholder hosted there, checked against the target
(`RA/ReassignmentValidation.scala:29-68`).

**Exclusivity.** Before `targetTimestamp + assignmentExclusivityTimeout`, only the party that
submitted the unassignment may assign. From the limit on, any stakeholder may. The comparison is
strict, and it compares parties, not participants (`AssignmentValidation.checkExclusivityTimeout`,
`RA/AssignmentValidation.scala:292-355`). The timeout is a parameter of the target, 60 s by default.
**Reason absent**, and Canton says so itself: "Choosing a high value currently has no practical
benefit, but will have benefits in a future version. TODO(M41): Document those benefits"
(`SynchronizerParameters.scala:520-527`). The same check requires the target timestamp to be
strictly before the assignment's request time (`TargetTimestampAfterAssignmentRequest`,
`:309-319`), also with **reason absent**.

**Automatic assignment.** After the limit, a reassigning participant that did not initiate the
unassignment, and hosts a stakeholder with submission permission, submits the assignment itself
(`AutomaticAssignment`, `RA/AutomaticAssignment.scala:127-160`). **Reason absent**, and a TODO
(i33545) doubts the safety of waiting on the submitter-supplied timestamp.

**How a target participant validates.**

- **Every recipient** runs the common checks: the contract authenticates against the target
  package, which re-derives the contract-id suffix; stakeholders match; the submitter rule; the id
  recomputes; the signature (`RA/AssignmentValidation.scala:126-182`). Authentication skips the
  source package, **reason stated**: vetting may have changed since the unassignment
  (`RA/AssignmentValidationResult.scala:163-165`).
- **A reassigning participant holding the data** also checks exclusivity, and compares the
  reassigning participants, the whole contract batch, the counters and the unassignment timestamp
  with what it stored (`:184-285`). A completed id is rejected (`AssignmentCompleted`).
- **A reassigning participant without the data abstains**, reason stated: "this participant may
  simply not have processed the unassignment yet" (`RA/AssignmentValidationResult.scala:172-174`).
  It waits only for an unassignment it has itself started processing
  (`waitForStartedUnassignmentToCompletePhase7`), and never on source timestamps.
- **A participant that is not reassigning abstains**, and commits the contract on approval. That
  is how a contract enters a participant's visibility.
- **Activeness on the target.** The contract must be free and is locked; a contract already known
  there is `ActivatesExistingContracts` (`AssignmentProcessingSteps.computeActivenessSet`,
  `RA/…:419-446`).

**Assignment before unassignment.** A participant may index the assignment first. Canton tracks a
reassignment as incomplete when exactly one of its two events has been emitted, in either order
(`ReassignmentStore.findIncomplete`, `ReassignmentStore.scala:368-399`). A topology change between
the halves can make an assignment impossible, and the repair service is the fallback
(`DOC:384-387`).

---

## 5. Routing, and what Canton leaves out

**A transaction runs on one synchronizer.** Its inputs are reassigned there first
(`DOC:54-55`, `DOC:68-78`). The router reassigns only inputs not already on the target
(`SynchronizerRankComputation.scala:154`), and it needs, for each such contract, some submitting
or reading party that is a stakeholder of it (`findReaderThatCanReassignContract`, `:202-254`). It
unassigns, awaits success, assigns, awaits success, and only then submits the transaction
(`ContractsReassigner.reassign`, `ContractsReassigner.scala:34-82`). **There is no rollback.** A
failed assignment leaves the contract pending assignment.

**Atomic cross-synchronizer transactions are roadmap only** (`workflow-composability-hlreq`,
`REQ:757-766`). **A transaction that uses delegation to a non-stakeholder cannot be routed by its
submitter alone**, because only stakeholders may reassign (`REQ:1076-1082`).

---

## 6. What this means for 2b

**The pilot chose vector clocks for 2b on 2026-09-20**, over "every node reads every counter". The
review records the choice resting on one reason: it keeps the 2026-07-14 line "no single global
total order". Theory §2 frames vector clocks as what Canton does.

**Canton at `c548c9b` does neither.** It offers no cross-synchronizer order at all, and it closes
the double-spend hole by who votes, not by what they know: only a participant connected to both
synchronizers votes on a reassignment, and every other participant abstains (section 3). **Canton
also removes the review's section 7 case, a participant holding only domain B judging an action
beyond a reassignment it never saw.** Such a participant is not a reassigning participant, so it
abstains on the assignment, and the signatories' reassigning participants carry the vote. A later
transaction on B that uses the contract before its assignment finds it not active on B at those
same participants. That last step is my inference: this reading did not follow a transaction's
activeness check.

**This reading does not reopen P1.** It records a fact P1's framing did not have. **The pilot
should know that 2b as chosen has no Canton origin to derive from**, and §2 of the 3d design says
a decision whose reason is absent from Canton is not adopted silently. The two ways forward are the
pilot's:

- **2b keeps vector clocks as this project's own design**, stated as a departure with its own
  reason, not as a derivation.
- **2c adopts Canton's reassigning-participant rule, and 2b is deferred or dropped.** 2c then needs
  no causal summary, because the only participants that judge a reassignment hold both halves.

**Theory §2 needs a correction either way.** Its first sentence is false for this revision. Its
sources include the Daml 1.18.1 docs (`docs/theory/ledger-model-foundations.md:6`), which predate
this revision by years. **What Canton's vector clocks were, read 2026-09-26 from the release tags.** Tags v2.3.0 to
v2.6.0 carry them, and v2.7.0 does not (`git ls-tree` for `GlobalCausalOrderer` and
`MultiDomainCausalityStore`). The feature sat behind `enableCausalityTracking`, **default `false`**
(`LocalParticipantConfig.scala:710` at v2.3.0). `VectorClock` held, for one party, "the most
recent timestamp on each domain that `partyId` has causally observed" (`CausalityMessage.scala:104-111`).
A `CausalityMessage` carried that clock "along with a transfer-in response" (`:23-30`), and
`GlobalCausalOrderer` held back each event "waiting for their causal dependencies to get
published" (`GlobalCausalOrderer.scala:34`). **So they ordered each party's published event stream
across domains. They were not a validation check**, and nothing in them refused a transaction.
Why Canton dropped them is unread.

---

## 7. What 2c would adopt, adapt or decline

Each row is a Canton decision. "Reason" says whether Canton states one. **A row with no reason is
not adopted without the pilot weighing it**, per §2 of the 3d design.

| Canton decision | Reason | This repository |
|---|---|---|
| Reassignment is its own request, not an action | implicit in the design | **Adopt.** A request kind beside the confirmation request, so the 59 files the review counts stay untouched. |
| `ReassignedAway(target, counter)` status | stated in the store's doc | **Adopt.** The fourth `ContractStatus`, carrying the target domain and the counter. |
| Counter: +1 per unassignment, prior state must be `Active(n − 1)` | absent | **Weigh.** The id is unique without it. It orders one contract's moves across domains, which is the one cross-domain order Canton keeps (my inference). |
| Id = hash of source, target, unassignment sequence, sorted `(cid, counter)` | absent | **Adapt.** The same inputs, with this repository's sequence in place of Canton's timestamp, through `canon.rs` under a new domain separator that must pass `no_domain_separator_is_a_prefix_of_another`. |
| Batch shares one stakeholder set | absent | **Weigh.** A batch of one contract avoids the question. |
| Submitter: any hosted stakeholder | stated in docs | **Adopt.** |
| Confirmers: signatories, unanimous; observers informed | stated in docs | **Adopt.** 3d's threshold is already the count of confirming informees (`decompose.rs:208`). |
| Submitting participant's admin party confirms | stated vaguely | **Decline.** 3d binds the submitters into the root hash instead, which is what makes reading them safe. |
| Reassigning participants: hosting on source ∩ target; signatory thresholds on both | stated in docs | **Adapt.** `Topology` maps a party to one participant, so each stakeholder's participant on the source must equal its participant on the target. That needs 2a-2's per-domain party map. |
| Non-reassigning participants abstain | stated | **Adapt.** 3d's verdict has no abstain; `rg -i abstain crates/` returns nothing. 2c must add one, or keep such participants out of the confirming set. |
| Target timestamp from the target's topology | stated | **Decline for now.** 3d reads a static party map, so no target topology changes over time. Revisit with the topology ledger. |
| Exclusivity window, then anyone may assign | absent, by Canton's own TODO | **Decline** unless the pilot finds a reason. |
| Automatic assignment | absent | **Decline** for 2c. The demo can assign explicitly. |
| Assignment carries the full contract | stated in docs | **Adopt.** A recipient that never held the contract needs it, and `derive_contract_id` lets it re-derive the id. |
| Assignment trusts locally stored unassignment data; no data → abstain | stated | **Adopt,** with the same abstain as above. |
| Target contract must be free, and is locked | absent in the files read | **Adopt.** 3d's lock registry already refuses a contract in flight. |
| No global order on the update stream | stated | **Record.** Section 6. |

---

## 8. The pilot's decisions, 2026-09-26

**2b is dropped.** No vector clocks and no causal summary. 2c follows Canton's voting rule instead:
only a participant hosting a stakeholder on both domains votes on a reassignment, and every other
participant abstains. Section 6 gives the reason: Canton's vector clocks ordered a party's event
stream and never refused a transaction, and current Canton has none.

**Six decisions for 2c**, each the recommendation this reading made:

1. **A reassignment is its own request kind**, beside the confirmation request. No fourth `Action`
   or `CoreKind` variant.
2. **The reassignment counter is kept.** Plus one per unassignment, and the prior state must be
   `Active(n − 1)`. Its reason is this project's own, since Canton states none: it orders one
   contract's moves across domains.
3. **One contract per reassignment.** No batches.
4. **3d's verdict gains an abstain.** A participant that is not reassigning abstains, as in Canton.
5. **No exclusivity window and no automatic assignment.** Canton states no reason for either.
6. **Confirmers are the signatories, unanimous.** No submitting-participant confirmation; the root
   hash already binds the submitters.

**Theory §2 still needs its correction**, now with the decision beside it.

## 9. What this reading did not cover

- **The mediator's own code**, beyond `validateRequest` and `ResponseAggregation`. In particular
  `ViewConfirmationParameters`, which says how an abstain counts toward a party's threshold.
- **The conflict detector**, which defines "free" on the target.
- **The ledger API's consumer of incomplete reassignments.**
- **`SynchronizerRank`'s ordering and `MapsUtil.intersectValues`**, which were outside the checkout.
- **Why Canton dropped causality tracking** between v2.6.0 and v2.7.0 is unread.
- **Reassignment of contract keys**, which this repository does not have.
