# Canton's topology management — a reading for piece 3

**This is the reading piece 3 owes before it designs anything**, in the shape
`2026-09-26-altcanton-canton-reassignment-reading.md` ("the reassignment reading") set. Piece 3 is
the topology ledger: the party-to-participant map comes from sequenced topology transactions
rather than from `--party-map`, and the member keys come from the same place rather than from the
relay's `--member-keys` (`2026-09-12-altcanton-solana-ordering-design.md`, lines 37-51 and 210).
This document designs nothing. `2026-09-27-altcanton-topology-ledger-design.md` does. Each rule
below names the Canton file, the symbol and the date read, as §2 of the 3d design requires, and
says whether Canton states a reason for it.

**Source.** Canton, Apache-2.0, at `c548c9ba15d1f22f820ec2409d972b2b9e04a73b` (committed
2026-09-16), the revision the reassignment reading used, **read 2026-09-27**. Paths are
abbreviated:

- `T/` = `community/base/src/main/scala/com/digitalasset/canton/topology/`
- `P` = `community/base/src/main/protobuf/com/digitalasset/canton/protocol/v30/topology.proto`
- `PP/` = `community/participant/src/main/scala/com/digitalasset/canton/participant/protocol/`
- `RA/` = `PP/reassignment/`
- `TDOC` = `docs-open/src/sphinx/overview/explanations/canton/topology.rst`
- `MDOC` = `docs-open/src/sphinx/overview/explanations/canton/multi-synchronizer.rst`

**Method.** Two readers covered the code and the docs. Eight citations that carry a conclusion
here were re-read against the source by hand, and each held:
`TopologyTransactionProcessor.scala:198-207` (effective time), `TopologyMapping.scala:1878-1897`
(who authorizes a hosting change), `TopologyMappingChecks.scala:619-626` (the dangling-host
admission), `TopologyStore.scala:326-335` (the state at t excludes t),
`TopologyStateProcessor.scala:303-319` (the serial rule and its TODO), `TDOC:601-610` (broadcast
only), `TDOC:654-693` (why ε exists) and `SubmissionTopologyHelper.scala:31-35` together with
`RA/UnassignmentValidation.scala:278-290` (the submitter's timestamps are advisory). The rest are
the readers' citations and were not re-read.

**Canton's word is "synchronizer"; this repository's is "domain".** They name the same thing: one
ordering authority with its own mediator, D1 of the 2a design.

---

## 1. The findings that change piece 3's shape

1. **Topology is per synchronizer, and each synchronizer's own sequencer orders it.** A participant
   keeps one `SynchronizerStore` per synchronizer, "a topology store storing sequenced topology
   transactions" (`T/store/TopologyStore.scala:86-110`). Nothing in Canton orders topology across
   synchronizers, which matches the reassignment reading's finding that nothing orders anything
   across them (`MDOC:448-456`). **A party hosted on two synchronizers has two hosting records**,
   one in each store, each with its own serial chain. `MDOC:223-231` and `:396-419` host Alice with
   different permissions on S1 and S2. **This answers the question the coordinator raised first:
   each domain sequences its own topology.**
2. **Every node judges a request against the topology at the request's own sequencing time, and
   the submitter's view is advisory only.** The participant takes `awaitSnapshot(ts)` at the
   sequencing time (`PP/ProtocolProcessor.scala:999-1000`); the mediator does the same
   (`ConfirmationRequestAndResponseProcessor.scala:97-116`). The submitter's snapshot time travels
   in `RootHashMessage.submissionTopologyTimestamp`, and **it only lowers a rejection's log level**
   from WARN to INFO, as "a race between the request and a topology change"
   (`SubmissionTopologyHelper.getSubmissionTopologySnapshot`,
   `community/common/.../topology/SubmissionTopologyHelper.scala:31-85`, re-read). **This is what
   `Topology::hosts(party, seq)` already assumes**, and it is why the argument was reserved
   (`crates/altcanton-model/src/topology.rs:1-7`).
3. **The reassignment reading overstated the target timestamp, and piece 3 corrects it.** That
   reading says the unassignment's target timestamp "serves two purposes: the target topology to
   validate against, and the baseline of the exclusivity limit". **In code it serves only the
   second.** Each reassigning participant validates the target side against its *own* local
   approximate snapshot, and records the difference from the submitter's timestamp as a metric
   (`recordLocalTargetTsLag`, `RA/UnassignmentValidation.scala:278-290`, re-read; the checks at
   `:204-269`). Two TODOs mark the gap (`i26479`, `ReassignmentCoordination.scala:256`; `i33545`,
   `AutomaticAssignment.scala:184-187`). The docs describe the stronger rule
   (`MDOC:243-257`, "used for all topology related validations"). **2c declined the exclusivity
   window, so in Canton's code the target timestamp would do nothing at all here.** Section 7 says
   what piece 3 proposes instead.
4. **The topology change delay ε exists for parallel processing, and its reason does not hold
   here.** A transaction sequenced at t is effective at t + ε
   (`T/processing/TopologyTransactionProcessor.scala:198-207`, re-read). **Reason stated**
   (`TDOC:654-693`, re-read): messages sequenced between t and t + ε "can be processed normally
   without having to wait for the topology processing layer"; with ε = 0, "the processing of other
   messages needs to wait". A participant here applies every domain through one worker (2a's D6),
   and the mediator reads its stream in order. Nothing runs ahead of topology, so there is nothing
   for ε to unblock.

---

## 2. The shape of a topology transaction

**Three fields.** `TopologyTransaction(operation, serial, mapping)`
(`T/transaction/TopologyTransaction.scala:117-126`). The operation is `Replace` ("adds or replaces
an existing mapping with the same unique key") or `Remove` (`:28-51`).

**One active transaction per unique key.** Each mapping computes a `uniqueKey`, a hash of its key
fields plus the mapping's code (`T/transaction/TopologyMapping.scala:100`, `:139-147`). For a
party's hosting the key is **the party alone** (`:2036-2037`), so a party has "at most one active
PartyToParticipant … per Synchronizer" (`TDOC:205-228`).

**The serial.** A transaction replaces the one with serial − 1 under the same key
(`P:438-441`). **Reason stated**: replay prevention (`TDOC:249-252`). Enforced by
`serialIsMonotonicallyIncreasing` (`T/processing/TopologyStateProcessor.scala:303-319`, re-read):
with a transaction in the store, the serial must be exactly one more. **With none in the store, any
serial is accepted**, under `TODO(#32311): Re-enable validation that newly added proposals start
with serial 1`. The docs say a chain starts at 1 (`TDOC:238-245`). **Reason absent** for the lax
branch; it is a TODO.

**A `Remove` carries the previous content**, follows the same serial rule, and deletes nothing: a
key can be re-activated at serial + 1 (`TDOC:258-268`). **Reason stated**: the remove is "just an
entry in the transaction log".

**Proposals.** A transaction whose signatures do not yet authorize it is a proposal. It is stored,
it does not count toward the state, later signatures merge into it, and it never expires
(`T/transaction/SignedTopologyTransaction.scala:53-58`; `TDOC:482-498`). The first proposal fully
authorized at serial n invalidates every other proposal at n (`TDOC:532-556`).

**Rejected transactions are kept**, with `valid_until` set to their effective time and a
`rejectionReason` (`T/store/TopologyStore.scala:147-152`, `:410-436`). Queries skip them unless
asked; replay detection asks (`TopologyTransactionProcessor.scala:338-341`). **Reason absent**; the
state hash including them suggests it (`TopologyStore.scala:512-516`).

## 3. The mappings a party map needs

| Mapping | Key | Authorized by | Bound to one synchronizer |
|---|---|---|---|
| `PartyToParticipant` (`TopologyMapping.scala:1771-2037`) | party | differential, section 4 | **No** (`:1833`); proto field `synchronizer` is reserved (`P:294`) |
| `SynchronizerTrustCertificate` (`:1156-1253`) | (participant, synchronizer) | the participant | **Yes** (`:1193`), for anti-replay (`TDOC:433-441`) |
| `OwnerToKeyMapping` (`:888-958`) | member | the member's namespace and every newly added key | No |
| `NamespaceDelegation` (`:537-607`) | (namespace, target key) | the namespace | No |
| `MediatorSynchronizerState` (`:2212-2267`) | (synchronizer, group) | the synchronizer's namespace | Yes |
| `SynchronizerParametersState` (`:2072-2113`) | synchronizer | the synchronizer's namespace | Yes (inferred) |

**A hosting entry is `HostingParticipant(participant, permission, onboarding)`** (`:1734-1765`).
Permissions are Observation < Confirmation < Submission, each including the one below
(`:1287-1347`). `canConfirm = permission.canConfirm && !onboarding` (`:1739`); the permission's own
`canConfirm` is package-private so nobody forgets the flag (**reason stated**, `:1295-1297`).

**A party may have several hosts and a threshold.** The threshold is how many matching host
verdicts count as the party's (`decentralization.rst:138-165`;
`ResponseAggregation.mkInitialState`, `ResponseAggregation.scala:627-650`). A party with threshold
> 1 cannot submit (`decentralization.rst:191-199`, reason stated: a submission goes through one
participant). **Canton claims and does not enforce "threshold ≤ confirming hosts"**: the scaladoc
at `TopologyMappingChecks.scala:585-589` says it, and neither `PartyToParticipant.create`
(`TopologyMapping.scala:1973-2011`) nor `checkPartyToParticipant` (`:590-706`) checks it.

**Effective permission is also cut per synchronizer**: the lower of the hosting permission and
the participant's `ParticipantSynchronizerPermission` (`T/client/BaseTopologySnapshot.scala:315-342`).
**Reason absent** beyond the proto comment.

## 4. Authorization

**A hosting change is authorized differentially** (`requiredAuthInternal`,
`TopologyMapping.scala:1849-1953`, lines 1878-1897 re-read):

- adding a host needs **the party and that participant**;
- removing a host needs **the party or that participant**. **Reason stated**: "a participant can
  unilaterally unhost a party";
- a permission upgrade needs both; a downgrade needs either;
- a threshold change needs the party;
- the onboarding flag is set by the party and cleared by the participant (**reason absent**).

**Reason stated in the docs** for the two-sided add (`TDOC:377-379`, `:731-742`): the party
consents to its data being shared, and the participant consents to the storage and the two-phase
commit obligations.

**Every signature needs a chain of namespace delegations back to a root certificate**, checked in
the snapshot at the transaction's effective time (`TDOC:766-789`; the graph is
`T/processing/AuthorizationGraph.scala:41-333`). A root certificate is a self-signed
`NamespaceDelegation` (`TopologyMapping.scala:650-661`). Revoking a delegation does not invalidate
transactions validated earlier (**reason stated**, `TDOC:796-816`: the certificate was valid then).
The validator checks namespace signatures before extra-key signatures (**reason stated**,
`TopologyTransactionAuthorizationValidator.scala:385-389`: an unauthenticated DoS with expensive
signatures).

**Checks run before authorization**, which runs last (**reason stated**,
`TopologyStateProcessor.scala:403-408`: the validator mutates its cache).

## 5. Checks that reject a transaction

All in `T/transaction/checks/TopologyMappingChecks.scala`:

- **A `Remove` needs an active transaction to remove** (`NoCorrespondingActiveTxToRevoke`), and must
  not change the mapping (`:206-246`).
- **A new host must already be a member**: it needs a `SynchronizerTrustCertificate` (`UnknownMembers`)
  and an `OwnerToKeyMapping` (`InsufficientKeys`) on this synchronizer (`:590-706`). **Canton admits
  the check is weak** (`:619-626`, re-read): "only checked at time of creation. a removal of a
  participant may still lead to dangling party to participant mappings". The snapshot then drops
  such a host silently (`BaseTopologySnapshot.scala:315-318`), and a party with no host left drops
  out.
- **A member's keys cannot be removed while it is active**, and cannot be re-registered after a
  remove (`:708-817`).
- **A trust certificate cannot rejoin after a remove** (`:455-583`). **Reason absent.**
- **A transaction restricted to another synchronizer is rejected** (`InvalidSynchronizer`,
  `TopologyTransactionAuthorizationValidator.scala:594-605`).

## 6. How topology reaches a synchronizer, and when it takes effect

**Broadcast only.** A topology transaction goes to the sequencer addressed to
`AllMembersOfSynchronizer`, and nodes reject one that was not (`TDOC:601-610`, re-read). **Reason
stated**: otherwise "a ledger fork due to diverging topology state". The code requires the group to
be *among* the recipients (`TopologyTransactionProcessor.scala:345-360`; reason stated: a bcc
recipient would drop what everyone else processes).

**Every member validates independently** against its own synchronizer store, the submitter
included (`P:489-494`), strictly in sequence order (`TDOC:618-650`; **reason stated**: nothing
tracks dependencies, so parallel processing would fork the state).

**Validity is an interval.** A stored row has `validFrom` and `validUntil`
(`TopologyStore.scala:147-152`). **The state at t excludes t** (`:326-335`, re-read; reason stated:
the processor needs the inclusive query to update, so the snapshot takes the exclusive one). A
snapshot at t waits until the node knows topology up to t
(`T/client/StoreBasedSynchronizerTopologyClient.scala:335-351`).

**ε is static in code and dynamic in the docs.** The code reads it from
`StaticSynchronizerParameters` (`SynchronizerParameters.scala:74-93`); `TDOC:664-668` calls it "a
dynamic Synchronizer parameter". The code is authoritative.

**A participant pushes its topology through an outbox per synchronizer**
(`ParticipantTopologyDispatcher.createHandler`,
`community/participant/.../participant/topology/ParticipantTopologyDispatcher.scala:255-342`), and
onboarding sends only the minimal set (**reason stated**, `:345-350`: "one million parties").

## 7. How reassignment reads topology

**The reassigning participants of a stakeholder are its hosts on the source intersected with its
hosts on the target**, any permission counting
(`RA/ReassigningParticipantsComputation.scala:106-127`). **For every signatory, on both sides, the
confirming reassigning hosts must reach that side's threshold** (`:61-101`). The docs name only the
target's (`MDOC:356-368`). **Reason stated** (`MDOC:264-271`): a participant on one side only cannot
validate or prevent a double spend.

**The source side is judged at the unassignment's sequencing time** on the source
(`RA/UnassignmentValidation.scala:55-57`, `:229-231`). **The target side is judged at each
validator's local approximate target snapshot** (finding 3). The declared set of reassigning
participants must equal each validator's recomputation, or the result is
`ReassigningParticipantsMismatch` (`:223-247`). A target-side failure abstains, because the local
target view may be behind (reassignment reading, section 3).

**The assignment does not recompute the set.** It must equal the stored unassignment data's
(`RA/AssignmentValidation.scala:235-241`), and it evaluates `canConfirm` at the assignment's own
sequencing time on the target (`:64`, `:104-109`).

**A topology change between the two halves can make the assignment impossible**, and the remedy is
another topology change or a repair (`MDOC:383-387`, reason stated: reassignment is non-atomic).

---

## 8. What this repository adopts

Each row is a Canton decision. **A row with no reason is not adopted without the pilot weighing
it**, per §2 of the 3d design. The design document states the rule each "Adopt" becomes.

| Canton decision | Reason | This repository |
|---|---|---|
| Topology per synchronizer, ordered by that synchronizer | stated (state-machine replication, `TDOC:23-38`) | **Adopt.** Each domain orders its own topology, on its own counter. |
| Judge a request at its sequencing time; submitter's time advisory | stated | **Adopt.** `hosts(party, seq)` already has the shape. |
| State at t excludes t | stated | **Adopt,** in sequences: the state at sequence s holds every transaction ordered before s. |
| Effective at t + ε | stated, for parallel processing | **Decline.** One worker applies in order (2a's D6). ε = 0 in sequence terms. |
| Broadcast only; reject a targeted topology transaction | stated (fork) | **Adopt.** |
| Unique key, serial chain, `Replace`/`Remove` | stated (replay) | **Adopt,** with the chain starting at 1, which Canton's docs state and its code leaves as a TODO. |
| Proposals that collect signatures | stated | **Decline for piece 3.** One authorizer signs (the design's section 4), so nothing is ever partly signed. |
| Party and participant both authorize a new host | stated (consent) | **Adapt.** Parties have no keys until piece 5. The design proposes one authorizer per domain now. |
| Namespaces and delegation chains | stated | **Decline for piece 3.** One key per domain is the whole chain. Piece 5 brings party keys. |
| New host must be a member first | stated, and admitted weak | **Adopt, and close the gap Canton leaves**: a member that still hosts a party cannot be removed, the way Canton already refuses to remove an active member's keys. |
| Several hosts per party, threshold, permissions | stated | **Weigh.** The design keeps one host per party, which 3d assumes throughout. |
| Onboarding flag | absent | **Decline.** It serves party replication, which this repository does not have. |
| Rejected transactions stored with a reason | absent | **Adapt.** A rejected transaction is logged at WARN and counts as a sequence; nothing stores it. |
| Target timestamp used only for exclusivity | TODOs admit the gap | **Adapt.** The design gives 2c a target topology sequence that validators actually use. |
| Threshold ≤ confirming hosts, claimed not enforced | stated in a doc comment only | **Moot** while one host per party. |

## 9. What this reading did not cover

- **`IdentityProvidingServiceClient`'s snapshot queries** beyond `canNotSubmit` and `canConfirm`.
- **Decentralized namespaces** and their owner thresholds (`AuthorizationGraph.scala:373-404`).
- **Where `FlagSet(safeToClear)` is computed** for the onboarding flag; it is outside the checkout.
- **Sequencer and mediator group membership**, beyond their mappings' keys and authorizers.
- **Pruning of topology history** (`pruning.rst:155-161` says the sequencer keeps all of it).
