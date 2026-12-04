# Multi-host parties and confirmation thresholds — design (piece 6)

**Status:** approved by György on 2026-12-03, with every recommended default in section 10 and
the seven gaps in section 9 accepted. Nothing here is built yet.

**What this closes.** The piece 5 design (`2026-09-27-altcanton-piece-5-party-keys-design.md`,
section 11) accepted one gap on 2026-10-02: with one host per party (T4), a dishonest host can
approve or reject a view on the party's behalf, external parties included. Canton closes that gap
with several hosts per party and a per-party confirmation threshold. This piece adopts Canton's
rule.

**What it does not do.** It does not lower the *view* threshold. Today every confirming party of a
view must approve, and that stays true. A party approves when enough of *its own hosts* approve.
Lowering the view threshold without multi-hosting was considered and rejected, because it would let
the other parties act without one party's consent. That weakens the ledger model. Canton does not do
it either (finding 2 below).

---

## 1. Where alt-canton stands today

- **One host per party.** `Mapping::Hosting { party, participant }`
  (`altcanton-model/src/topology.rs`) places a party on exactly one participant. `Topology::hosts`
  returns `Option<&str>`. T5 refuses a hosting that moves a party (`HostChanged`).
- **The view threshold is unanimous.** `InformeeView.threshold` must equal the number of
  confirming informees (mediator `check_tree` check 4, recipient check 7 in `checks.rs`). This is
  Canton's party-level quorum, and it stays.
- **The mediator counts one vote per (view, party)** (`Aggregator::on_response`), from the one
  participant `hosts` names. The first reject settles the verdict. Piece 2c's abstain settles the
  same way.
- **A participant writes only what its own checks passed** (3d §18, accept 1, the pilot's decision
  on 2026-08-29). A view it rejected is discarded even when the verdict approves.
- **The verdict audit's check 3** (`apply.rs`, `audit_verdict`) requires that the verdict carry
  this participant's own answer, unchanged, for every party it answered for.
- **Check 0** (`checks.rs`, `check_submitters`) requires that the sender host every submitter.
- **Check 6's gap rule** (#214, 3d §9 and §19 point 20) rejects a top below the root when one of
  its action's required authorizers is "a party this participant hosts". §18's argument then says
  that an honest participant hosting a required authorizer rejects an unauthorized action, and
  that "unanimity makes its rejection fatal".
- **Reassignment** (`altcanton-validation/src/reassignment.rs`) requires a stakeholder's host to be
  the same participant on the source and on the target domain.

Each of these assumes one host. Section 5 lists what changes.

---

## 2. Canton, read for this piece

**Source.** Canton, Apache-2.0, at `c548c9ba15d1f22f820ec2409d972b2b9e04a73b` (committed
2026-09-16), the revision every earlier reading used, **read 2026-11-30**. Paths are abbreviated:

- `B/` = `community/base/src/main/scala/com/digitalasset/canton/`
- `TM` = `B/topology/transaction/TopologyMapping.scala`
- `TP` = `community/base/src/main/protobuf/com/digitalasset/canton/protocol/v30/topology.proto`
- `RA` = `community/synchronizer/src/main/scala/com/digitalasset/canton/synchronizer/mediator/ResponseAggregation.scala`
- `CRP` = the same directory's `ConfirmationRequestAndResponseProcessor.scala`
- `P/` = `community/participant/src/main/scala/com/digitalasset/canton/participant/protocol/`
- `DEC` = `docs-open/src/sphinx/overview/explanations/canton/decentralization.rst`

Under §2 of the 3d design, every rule below names the file, the symbol and the date, and says
whether Canton states a reason. **The rule is reimplement, never port.**

1. **The hosting mapping carries a host set, a threshold and per-host permissions.**
   `PartyToParticipant { partyId, threshold, participants: Seq[HostingParticipant], partySigningKeys }`
   (`TM:1771`). Each `HostingParticipant` has a `permission` of `Submission`, `Confirmation` or
   `Observation` (`TP:27-38`), and an `onboarding` flag (`TP:268-281`). The proto calls a mapping
   with `threshold > 1` "a consortium party", and says its hosts "must be Confirmation or
   Observation" (`TP:286-291`). The code does not enforce that sentence at the fold. It enforces it
   at submission instead (finding 7). "If all participants have Observation permission, the
   confirmation treshold [sic] is ignored, making the party a purely observing party" (`TP:292-293`).
   **Reason stated** for the threshold: `DEC:138-148` and the trust argument at `DEC:20-46`.

2. **There are no participant weights, and party weights are pinned to "unanimous".** A
   `Quorum` maps each confirming *party* to a positive weight, plus a threshold
   (`B/data/Quorum.scala`, `Quorum`). The decomposition gives every confirming party weight 1 and
   sets the threshold to the number of confirming parties
   (`community/common/.../data/TransactionViewDecompositionFactory.scala:381-416`,
   `informeesParticipantsAndThreshold`). `ViewConfirmationParameters.create` says so in words:
   "Currently, only thresholds equal to the total weight of all confirmers are supported"
   (`B/data/ViewCommonData.scala:197-206`). Each *host* is one vote inside its party. **No reason
   stated** for keeping party weights in the wire format, and Canton calls them unnecessary itself:
   `TODO(#30923): Remove unnecessary confirmer weight and quorum threshold parameters` (`CRP:693`).

3. **The mediator reads each party's threshold and its confirming hosts from topology, not from
   the request.** `ResponseAggregation.mkInitialState` (`RA:624-656`) builds one
   `ConsortiumVotingState(threshold, hostingParticipants)` per confirming party from
   `activeParticipantsOfPartiesWithInfo`. It keeps only hosts with `canConfirm`. That is
   `Submission` or `Confirmation`, and not onboarding (`B/topology/transaction/ParticipantAttributes.scala:14`).

4. **A party's vote settles at `threshold` matching votes, either way.**
   `ConsortiumVotingState` (`RA:454-498`) gives these rules:
   - **Approved** when `approvals >= threshold`.
   - **Rejected** when `rejections >= threshold`, *or* when the threshold can no longer be reached:
     `rejections + abstains + threshold > hosts`.
   - **An abstain** counts towards "unreachable" and never towards `rejections`.
   - **A host's first vote stands.** Every repeat vote is ignored (`update`, `RA:479-487`). A
     contradictory one is also reported as `ParticipantEquivocation` (`RA:205-216`), but only while
     some party it answers for is still pending (`RA:199-216`).
   - **Once a party has settled, later votes for it are ignored** (`RA:186-197`: `newlyResponded`
     is the still-pending parties only).
   - **The docs state the consequence, with no reason** (`DEC:155-160`): with 2-of-4, "it is
     actually possible that both outcomes reach the threshold … the Mediator picks the outcome
     that reached the threshold earlier." The same code gives the 1-of-`n` case, which the docs do
     not discuss: **the first host to approve or reject decides**. A first abstain does not, because
     `0 + 1 + 1 <= 3` leaves the threshold reachable (`RA:492-495`).

5. **A view's party quorum is satisfied when every confirming party approved.** `updateQuorumState`
   subtracts a settled party's weight (`RA:329-352`). The request is approved when every view's
   quorums reach zero. It is rejected as soon as one party rejects and no quorum can still be met
   (`RA:255-327`). The timeout verdict lists the parties that did not reach their threshold
   (`RA:380-430`).

6. **Every host is informed, whether or not its vote counted.** **Reason stated** (`DEC:167-170`):
   "This ensures that they all emit the same transactions over the Ledger API and update the set
   of active contracts accordingly."

7. **A party with threshold > 1 cannot submit through a participant.** `canNotSubmit`
   (`B/topology/client/IdentityProvidingServiceClient.scala:1102-1114`) refuses a party whose
   threshold exceeds 1, and a host without `Submission` permission. **Reason stated**
   (`DEC:190-199`): a submission goes through one participant, and "a single entity … cannot
   unilaterally change the active contracts of a decentralized party." Such a party acts either
   through an external signature, which the docs recommend, or through Daml delegation.

8. **An external submission needs no submitting host.** `AuthorizationValidator`
   (`P/validation/AuthorizationValidator.scala:99-112`) skips the participant check for externally
   signed metadata. **Reason stated in a comment there**: "external parties indeed do not need to
   be hosted with submission rights anywhere."

9. **Who authorizes a hosting change** (`TM:1849-1950`, `requiredAuthInternal`):
   - A threshold change needs the party.
   - An added host needs the party and that host.
   - A removed host needs the party *or* that host. The code comments "a participant can
     unilaterally unhost a party" (`TM:1893`).
   - A permission upgrade needs the party and the host.
   - A permission downgrade needs the party or the host.
   - Setting the onboarding flag needs the party. Clearing it needs the host.

   **Reason stated** for the two-sided rules in the piece 5 reading (finding 4 there).

10. **The "threshold ≤ hosts" check is advisory and counts the wrong thing.**
    `checkConfirmingThresholdIsNotAboveNumberOfHostingNodes` (`B/topology/TopologyManager.scala:418-431`)
    runs at the proposing node only, not in the fold. A force flag overrides it. It is called with
    `nextParticipants.length` (`:1161`), so observers count. Its error text gives the reason, "a
    non functional party" (`TopologyManagerError.scala:885`).

11. **The mediator checks one confirming host per party, not `threshold` of them.**
    `validateAuthorizedConfirmingParties` (`CRP:660-725`) requires each declared confirming party
    to have at least one host with `canConfirm`. A party whose confirming hosts number fewer than
    its threshold can never approve: it reaches the timeout if every host approves or stays silent,
    and settles rejected at the first reject or abstain, because the threshold is already
    unreachable (`RA:492-495`). **No reason stated.**

12. **An approved verdict is committed even by a host that voted against it.**
    `TransactionProcessingSteps` (`P/TransactionProcessingSteps.scala:1461-1530`) commits on
    `Verdict.Approve`. It drops only the views that failed *model conformance*, and rejects outright
    when no view passed. A local activeness or authorization rejection does not stop the commit.
    **The reason is stated in a comment** (`:1518-1519`): rejecting when there is no valid subview
    is safe "as no participant will commit a subtransaction and violate transparency". Finding 6's
    reason covers the commit itself.

13. **Duplicate hosts are merged, not refused.** `PartyToParticipant.create` (`TM:1972-2005`)
    keeps the higher permission when a participant is listed twice. Canton's own TODO there reads
    "this is not a good idea … Reject bad stuff!"

14. **The gap rule counts every host, whatever its permission.** `checkAuthorizersAreNotHosted`
    (`P/validation/AuthorizationValidator.scala:117-127`) calls `hostedOn`
    (declared at `B/topology/client/IdentityProvidingServiceClient.scala:341`, implemented at
    `:1003-1012`), which filters on no permission. So an observing host applies the gap rule too. **Reason stated** in the comment
    there: a participant that hosts an authorizer "should also have received the parent view".
    That holds for every host, because every host receives every view (finding 6).

15. **Reassignment counts hosts on both domains.** `ReassigningParticipantsComputation`
    (`P/reassignment/ReassigningParticipantsComputation.scala:50-125`) has two rules:
    - **The reassigning participants** are, per stakeholder, the hosts it has on both domains.
      Every stakeholder needs at least one.
    - **Every signatory needs enough of them**: `threshold` confirming reassigning participants on
      each domain.

    **No reason stated** in the code. It follows from finding 4, because fewer would make the
    reassignment's confirmation unreachable.

16. **Collusion bounds are stated.** `DEC:171-187`: "any set of threshold-many colluding
    Participant Nodes hosting the party" can spend a contract twice, or create contracts with the
    party as a signatory without its agreement. The docs advise that the confirmation threshold be
    at least the threshold the party's Daml governance encodes.

17. **Onboarding a new host needs party replication.** The `onboarding` flag marks a host that is
    still importing the party's active contracts. It cannot confirm until it clears the flag itself
    (`TM` requiredAuth, finding 9; `ParticipantAttributes.canConfirm`). Replication is a whole
    subsystem (`community/participant/.../admin/party/`).

18. **Canton's documented route to a decentralized party starts centralized.** `DEC:240-249`: "the
    party is initially allocated with a threshold of 1 on a single Participant Node", submits its
    genesis contracts, and "is decentralized by distributing it over multiple Participant Nodes and
    increasing its threshold." **Reason stated** (`DEC:240-243`): a party can be a signatory only
    if it submits, or delegated that right earlier, and a party at threshold > 1 cannot submit
    (finding 7).

---

## 3. The model, in one paragraph

A party has a **host set**. Each host has a permission: `Submission`, `Confirmation` or
`Observation`. The party also has a **threshold** `t`, which is at least 1 and at most the number of
its confirming hosts (`Submission` and `Confirmation`). A party with no confirming host is purely
observing, and its `t` is ignored (H8). Every host receives every view the party is
an informee of. For each view where the party confirms, the mediator settles the party's vote as
finding 4 does: approve at `t` approvals, reject at `t` rejections or as soon as `t` approvals
become unreachable. The view still needs every confirming party, and the transaction still needs
every view. **A party with one host and `t = 1` behaves exactly as today**, so every existing test
keeps its meaning.

---

## 4. Decisions

Each decision gives Canton's rule, the default and the reason. "*Changes what György gets*" marks
the ones that change behaviour he would see. The others follow from those.

- **H1. One `Hosting` per party carries the whole host set.** *Changes what György gets.*
  **Default:** `Hosting { party, threshold, hosts: [(participant, permission)] }` replaces today's
  `Hosting { party, participant }`. It stays under the same unique key, `MappingKey::Hosting(party)`,
  with the same serial rule. A list that names one participant twice is refused rather than merged.
  Canton's own TODO asks for that (finding 13). *Alternative:* one `Hosting` per (party, host) pair,
  which splits the threshold off into a mapping of its own. Canton does not do that, and it makes a
  threshold check race against the host changes.

- **H2. Three permissions, as in Canton.** *Changes what György gets.* **Default:** `Submission`,
  `Confirmation` and `Observation` (finding 1). An observer receives and stores the party's views,
  and never votes. Canton also reduces a host's permission by a domain-wide participant permission.
  This piece does not adopt that, because `Member` has no permission.

- **H3. No weights.** *Changes what György gets.* **Default:** each confirming host is one vote
  inside its party, and every confirming party must approve its view. Canton has no participant
  weights. Its party weights are fixed at 1 with a unanimous threshold (finding 2). So weights
  would be an addition here, not an adoption, and §2's rule excludes an addition Canton gives no
  reason for. `InformeeView.threshold` keeps its meaning and its checks.

- **H4. Canton's voting rule, abstain included.** *Changes what György gets.* **Default:** the mediator keeps one
  voting state per (view, confirming party), exactly as in finding 4. Approve at `t`. Reject at
  `t`, or when `t` becomes unreachable. An abstain counts only towards unreachable. A host's first
  vote stands, and a contradictory second one is ignored with a warning. Later votes for a party
  that has settled are ignored. **Three consequences need saying:**
  - **At `t = 1, n = 1`, the rule is today's**, piece 2c's abstain included, because one abstain
    makes `t` unreachable at once.
  - **At `t = 1, n > 1`, the first host to approve or reject decides.** An abstain does not
    decide, until abstains leave no host that could approve. That is Canton's code (finding 4), and
    it means `1-of-n` buys availability, not fault tolerance.
  - **At `t = 2, n = 3`, one dissenting host neither blocks nor decides.** This is the shape the
    LLM idea in section 8 wants.

- **H5. Who may submit.** *Changes what György gets.* **Default:** a local submitter needs a
  sender that hosts it with `Submission` permission, and the party's threshold must be 1
  (finding 7, reason stated). The fold refuses `Submission` permission on any host of a party with
  `t > 1`. That turns the proto's sentence into a rule (finding 1), so no host holds a permission
  that the submission check would refuse anyway. An external submitter keeps piece 5's rule: the
  sender must host it, with any permission. *Alternative for later:* Canton requires no hosting at
  all for an external submitter (finding 8). Dropping check 0's hosting clause for external parties
  is a separate change to piece 5's K10, and it is not needed here.

- **H6. A party's host set is fixed at its first `Hosting`, apart from removals.** *Changes what
  György gets.* **Default:** a later `Hosting` may change the threshold and the permissions, and
  may remove hosts. It may never add a host. This extends T5's `HostChanged`. **Reason:** a new
  host of a live party lacks the party's active contracts. It would reject or abstain on every
  view that reads them. Canton handles this with the onboarding flag and party replication
  (finding 17), and that is a subsystem of its own. *Alternative:* adopt the onboarding flag now,
  with a manual ACS import as a later piece. A host that cannot confirm until an import that does
  not exist yet adds nothing today.
  - **Canton's route to a decentralized party (finding 18) still works, in a changed order.** Name
    every host in the party's first `Hosting`, at `t = 1`, with one `Submission` host. Submit the
    genesis contracts through that host. Then raise `t` and downgrade `Submission` to
    `Confirmation` in one owner-signed `Hosting`. H6 allows that, because it adds no host.
  - **What H6 forbids is decentralizing a party later**, onto hosts it did not name at creation.
    Under #214's one-level rule, such a party can then gain a signatory position only through
    contracts it was already a signatory of.

- **H7. Consent follows Canton's diff rules.** *Implementation detail, given H1.* **Default:** the
  topology key signs every transaction, as T6 and K7 require. Beyond it, `Topology::consent`
  computes the co-signers from the difference between the active mapping and the new one, as
  finding 9 does:
  - **A party's first `Hosting`:** every host it names, and the owner.
  - **A threshold change:** the owner.
  - **A removed host:** the owner *or* that host.
  - **A permission upgrade:** the owner *and* that host.
  - **A permission downgrade:** the owner *or* that host.

  - **Removing the whole mapping (`Op::Remove`):** the owner, or the party's sole host. *Amended
    2026-12-03 by György, from "the owner alone".* Canton lets a host leave unilaterally even when
    it is the last one, by leaving a mapping with no participants (finding 9). The fold here refuses
    an empty host list, so `Remove` is a sole host's only way out, and "the owner alone" would be
    stricter than Canton and would undo piece 5's K7.

  **The owner** is the party's key for an external party (K4). For a local party, it is the member
  key that the party's fingerprint names (K12). The first `Hosting` of a local party must name that
  member among its hosts, which is the K12 check generalized from one host to a set. `Consent` already
  has `all` and `any` sets. A diff with two "either" clauses needs a list of `any` sets, and that is
  the one structural change.

- **H8. A threshold the hosts cannot reach.** *Changes what György gets.* **Default:** two parts.
  - **The fold refuses a `Hosting` that adds hosts or changes `t` while `t` exceeds its
    confirming hosts**, unless it has no confirming host at all. Canton's advisory check counts
    observers (finding 10). The check counts the hosts that can vote, because those are what the
    mediator waits on (finding 3). A party with only observers is purely observing, as Canton's
    proto allows (finding 1), and `t` is then ignored.
  - **A `Hosting` whose only changes are removals and downgrades always folds**, whoever signs it,
    so a participant keeps its right to leave (finding 9, reason stated). The owner-host can leave
    too. If it must also lower `t`, the change is no longer only a removal, and the owner signs it.
    The owner stays the owner after it leaves, because its key is still the one the fingerprint
    names. If that member is later removed, the party has no owner and is frozen. Piece 5 already
    accepts that a lost key freezes a party. The mediator's check 4 then rejects at once any view naming a
    confirming party with fewer than `t` confirming hosts at the request's sequence. The rejection
    is `UnanswerableView`.

  This check is stronger than Canton's (finding 11). **The reason is alt-canton's own**, written
  beside check 4 today: without it the request runs to the deadline, and the timeout blames
  silence rather than the topology that caused it. *Alternative:* refuse a removal that breaks the
  threshold, so a host cannot leave until the owner lowers `t`.

- **H9. A host that was outvoted writes the approved views.** *Changes what György gets, and
  revisits a pilot decision.* **Default:** the non-blocking set is short and named. On an
  approving verdict, a view that failed **only** check 5 or 6 (authorization, the gap rule
  included) or a future judgment check is written anyway, with a warning naming the check. Every
  other failure blocks, as it does today. That covers checks 1, 2, 3 and 7. It also covers check
  4 and check 8, both per view and envelope-wide, and #71's input-contract check, reassembly,
  piece 2a's wrong-domain check, piece 4's view coverage and check 0
  (`altcanton-participant/src/confirm.rs`).
  - **Why activeness blocks here, when Canton commits through it** (finding 12): Canton's ACS can
    record an archival of a contract it already holds as archived. This store cannot. `consumes`
    is unique on `out`, so the write throws, the whole script is discarded, and the node stops.
    Honest hosts disagree on activeness only after their stores have already diverged, so
    blocking loses nothing that was still in agreement.
  - **Why input contracts block:** written anyway, a host would store a submitter's declared copy
    of a contract over its own record. Canton authenticates contracts inside model conformance,
    which blocks there too.
  - **The reason for the rule is finding 6:** every host of a party must hold the same contracts.
    Without H9, every authorization outvote splits a party's hosts. A future ACS commitment check
    (designed in PR #206, not built) would then flag each split as a fork.
  - **This narrows 3d §18 accept 1** (pilot, 2026-08-29). That accept discards any view this
    participant rejected. Under H9 it keeps doing so, except for authorization and judgment
    failures.
  - **It applies to every participant, not only to a multi-host one.** With one host per party, an
    approving verdict after a local rejection arises only for a plain informee, or for a host whose
    vote was not needed. The rule is simpler stated once.
  - *Alternative:* keep accept 1 as it is, and accept that an outvoted host diverges from its
    co-hosts.

- **H10. The verdict names the host of each counted vote, and the audit learns thresholds.**
  *Implementation detail, given H4 and H9.* **Default:** `CountedResponse` gains `participant`. The
  mediator keeps the votes that settled each party: the `t` matching votes, plus any earlier
  dissent. §11's checks change in four ways:
  - **Check 1.** Today an approving verdict with any non-approving counted entry fails the audit
    (`apply.rs`, `audit_verdict`). Under H10, a counted dissent is legitimate. The check becomes:
    every party a non-approving entry names still reached `t` approves.
  - **Check 2.** For every confirming party of a view this participant holds, the counted entries
    hold at least `t` approves, from distinct hosts that the topology at the request's sequence
    gives a confirming permission. The participant holds that topology.
  - **Check 3, which revisits a pilot decision.** This participant's own answer must appear
    unchanged *when it appears*. It may be absent, because the party can settle before it
    arrives. It may also disagree with the verdict, which is an outvote, not tampering. On
    2026-09-09 the pilot made a missing own answer always fatal (`apply.rs`, the comment above
    check 3). That reason assumed every answer is needed, and with `t < n` one is not. This
    relaxation is question 9 in section 10.
  - **The signature carries the change.** The response signature already binds the sender
    (piece 5-2), so a counted entry that names a host which never sent that vote is still
    detectable by that host, and by nobody else. That is no weaker than check 3 today.

  **Verdict privacy:** a counted entry now names a host. A recipient already holds the domain's
  topology, so knowing which hosts voted reveals nothing new. A counted dissent is different: it
  shows a co-host's reason code, which is a fact about that participant's local state. A recipient
  of the view already holds the view, so the reason reveals no party it could not see. Section 9
  lists it as a gap.

- **H11. Reassignment adopts Canton's counting.** *Implementation detail, given H1.* **Default:**
  a reassignment's participants are, per stakeholder, the hosts it has on both domains. Every
  stakeholder needs at least one, and every signatory needs `t` confirming ones on each domain
  (finding 15). This replaces piece 2c's "the same host on both domains", which is the
  `n = 1, t = 1` case of the same rule.

- **H12. Built in three PRs, after this design merges.** *Implementation detail.* **Default:**
  - **6-1, the topology.** H1, H2, H6, H7 and H8's fold half. Then the wire (`topology.proto`),
    the store's `TopologyTransaction` node, `rebuild_topology`, and `just topology` with a
    `--hosts p1:confirm,p2:confirm,p3:observe --threshold 2` form. `hosts()` becomes
    `hosts_of() -> BTreeMap<String, Permission>` plus `threshold_of()`, and every caller in
    section 5 moves to them.
  - **6-2, the confirmation.** The submitter and mediator addressing reach every host. Then H4's
    aggregation, H8's check 4, H5's check 0, H13's gap rule, H9's write rule and H10's verdict
    and audit. The verdict and the settlement notice (`run.rs`) reach every host, observers
    included. A subscriber's declared hosted set (`service.rs`, read by `apply.rs`) includes the
    parties it observes, because it receives their views.
  - **6-3, reassignment and the demo.** H11. Then a demo step with one party on three
    participants at 2-of-3, where one host is configured to reject and the transaction still
    commits on all three.

  The Solana groups run for 6-1 and 6-3, which touch the chain domain's topology and its
  reassignments.

- **H13. Check 6's gap rule reads "hosted here" as any permission.** *Implementation detail,
  given #214 and H2.* **Default:** a participant applies the gap rule to every party it hosts,
  observers included, as Canton does (finding 14). The internal well-authorization half of check 6
  does not read hosting, and it does not change. Under H9 a gap-rule rejection does not stop an
  outvoted host's write, because check 6 sits on the non-blocking side.

---

## 5. What changes, by crate

| Crate | Change |
|---|---|
| `altcanton-model` | `Mapping::Hosting` gains `threshold` and `hosts`. Add `Permission`. `hosts` becomes `hosts_of`/`threshold_of`. `parties_of` counts every permission. The fold gets H6's add rule, H8's feasibility rule, H5's `Submission`-at-`t > 1` rule and the duplicate-host rule. `consent` gets H7's diff. |
| `altcanton-validation` | `topology.rs` checks a list of `any` sets. `check_submitters` gets H5. Check 6's gap rule asks whether this participant is any host of the authorizer (H13). `reassignment.rs` gets H11. The topology signature hash covers the new fields, under a new domain separator, which `no_domain_separator_is_a_prefix_of_another` must pass. |
| `altcanton-proto` | `Hosting { party, threshold, repeated HostEntry hosts }`. `CountedResponse.participant`. A `repeated` field needs a non-empty fixture with **two hosts of different permissions**, because one host or one permission would hide a dropped field. |
| `altcanton-sync` | The mediator's `check_tree` check 4 (H8) and `recipient_views`, which addresses every host. `Aggregator` keeps a voting state per (view, party), as H4 describes, and `answered` becomes per (view, party, host). |
| `altcanton-participant` | `envelope_for`'s callers address every host: `request.rs`, `submission.rs` and the `hosts` wrapper in `topology.rs`. The subscription's declared hosted set includes observed parties. `confirm` answers for the parties this node hosts with a confirming permission. `audit_verdict` follows H10, the apply path follows H9, and `submission.rs` follows H5. |
| `altcanton-view` | The `TopologyTransaction` record's shape, and `rebuild_topology`. |

**What does not change:** the view tree, the view hash, the informee tree and
`InformeeView.threshold`, check 6's internal well-authorization half, the lock registry, piece 4's
order-time conflicts, and every guest. Each host locks and releases on its own, exactly as a single
host does today.

---

## 6. What the theorem now assumes

3d §18.1's global soundness assumed one host per party, and an honest host for every confirming
party. Under this piece the assumption becomes **per party: fewer than `t` of its confirming hosts
are dishonest**. That is Canton's bound (finding 16).

- **Safety.** If a party approves a view, at least one honest host approved it. The argument for
  that host is unchanged, so §18.1 holds view by view.
- **#214's "unanimity makes its rejection fatal"** becomes a statement about the honest hosts
  together. Under the assumption, a party has at least `n - t + 1` honest confirming hosts. If
  every one of them rejects, as check 6 makes an honest host do, then `t` approvals are
  unreachable, and H4 settles the party as rejected. So the gap-rule argument in 3d §18 survives,
  with "an honest participant" read as "the party's honest hosts". It does **not** survive with
  a single honest host among `t` or more dishonest ones. That is Canton's bound again.
- **Liveness.** A party needs `t` honest hosts that respond before the deadline. Dishonest hosts
  can block a party with `min(t, n - t + 1)` of them: `t` rejections settle it, and `n - t + 1`
  non-approvals make `t` unreachable. At 3-of-4, two hosts block, which is fewer than `t`. Today
  one host can block, so no threshold makes blocking easier than it is now, and a high `t` makes
  it easier than a middle one.
- **Local soundness** (§18.1's first half) narrows under H9. An honest participant's store holds
  only views that passed the checks judging the view itself, and that every confirming party's
  hosts approved at their threshold. The default of H9 trades the old, wider claim for agreement
  between co-hosts.

The plan that builds 6-2 restates §18.1 with these changes, and the sabotage rows in section 7
pin them.

---

## 7. Tests and sabotage rows

Each row reddens a named test, and each is run before its PR merges.

- **Vote counting.** Tables over `(n, t, votes in order)`. They cover 1-of-1, 1-of-3 (the first
  approve or reject decides, both ways, and a first abstain does not), 2-of-3 with one dissenter (approves), 2-of-3 with two abstains
  (rejects as unreachable), 2-of-4 with both outcomes reachable (the earlier wins), and an
  equivocating host (its second vote is ignored).
- **Boundary rows.** Each flips one comparison, the kind of boundary issue #154 found:
  - `approvals >= t` to `>`.
  - `rejections >= t` to `>`.
  - `rej + abs + t > n` to `>=`, which turns 2-of-3 with one abstain into a reject.
  - The fold's `t <= confirming hosts` to `<`.
- **Fold.** A refused added host (H6), a refused duplicate host, a refused `Submission` host at
  `t > 1`, a refused infeasible owner change, and a unilateral removal that folds and then gets
  refused at check 4 (H8). Also each consent clause of H7, with one row per clause: drop a
  co-signer from the required set, and the matching test must redden.
- **Removal boundary (H8).** A removal-only `Hosting` that leaves `t` above the confirming hosts
  folds. The same transaction with a threshold change added is refused. Run as a sabotage row:
  make the removal-only test go through the feasibility check, and it must redden.
- **Audit.** An outvoted host applies the approved view when it failed only check 6 (H9). An
  outvoted host that failed check 4 does not write it, and stays running. An approving verdict
  carrying one counted dissent and `t` approves passes the audit (H10). That is a sabotage row
  against today's "no non-approving entry" rule, which must redden it. A verdict with `t - 1` approves for
  a held view rejects with `verdict_evidence` (H10). A counted entry naming a host without a
  confirming permission rejects too.
- **Round trip.** `Hosting` with two hosts of different permissions and `t = 2`, and a verdict whose
  counted entries name two hosts. A fixture that used one host, or `t = 1`, would hide a dropped
  field, by the measurement discipline in CLAUDE.md.
- **Reassignment.** A 2-of-3 signatory with two hosts on both domains reassigns. With one host on
  both domains it is refused before submission.

---

## 8. A future use, recorded and not built

**An LLM-judged vote, tolerated by the threshold.** The docs book's future use cases section
(PR #203) imagines a host whose confirmation includes a model's judgment of the transaction, beyond
the deterministic checks. With one host per party, that host's dissent rejects the view. Under H4
at `t = 2, n = 3`, one host's dissenting judgment neither blocks nor decides. Under H9, that host
still writes the approved view, so the party's hosts stay in agreement. Nothing in this piece
builds a judgment check. H9's list of "checks that judge the view itself" is where such a check
would be placed, and it belongs on the side that does *not* stop a write.

---

## 9. Accepted gaps, proposed

Each needs György's accept, or a change to the decision it follows from.

- **A local party's owner is one host.** No namespaces exist here (the piece 5 reading,
  "Canton's namespace has no counterpart"). So the host that created a local multi-host party can
  lower its threshold, and remove the other hosts, alone (H7). Canton closes this with
  decentralized namespaces. Here, a party that must not trust any one host should be **external**:
  its owner key is held outside every participant (K5), and it submits by signature (H5).
- **No party replication** (H6). Adding a host to a live party waits for a later piece.
- **No cross-host read check.** Canton advises that an application which distrusts any one host
  read several and compare them (`DEC:250-270`). That is the application's job here too.
- **A party cannot be decentralized onto new hosts later** (H6). The hosts it will ever have are
  named at creation.
- **An outvoted host that disagrees on activeness stops writing that view** (H9), so its store
  diverges from its co-hosts'. That already follows from an earlier divergence.
- **A counted dissent shows a co-host's reason code** to the view's recipients (H10).
- **`1-of-n` is a race** (H4). It is Canton's rule. It is written down so nobody mistakes it for
  fault tolerance.

---

## 10. Questions for György

**Answered 2026-12-03: every bold default below.**

1. H1: one `Hosting` per party, carrying the whole host set? **yes** / per pair
2. H2: three permissions? **yes** / confirm-only
3. H3: no weights? **yes** / add participant weights
4. H4: Canton's voting rule, abstain included? **yes** / no
5. H5: no local submission at `t > 1`, and no `Submission` host there? **yes** / no
6. H6: hosts fixed at creation, removals allowed? **yes** / adopt the onboarding flag now
7. H8: a host may always leave, and check 4 then rejects at once? **yes** / refuse the removal
8. H9: an outvoted host writes a view it rejected only on authorization grounds, narrowing 3d §18
   accept 1? **yes** / keep accept 1
9. H10: an own answer may be absent from, or outvoted in, an approving verdict, relaxing the
   2026-09-09 rule? **yes** / no
10. Section 9's seven gaps: accepted? **yes** / no
