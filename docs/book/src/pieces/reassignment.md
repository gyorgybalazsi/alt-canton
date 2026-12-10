# Reassignment between domains

A contract created on one domain can move to another and be used there. The move takes two confirmation requests: an **unassignment** ordered on the source, then an **assignment** ordered on the target. Only a participant that hosts one of the contract's stakeholders on both domains judges either half; every other participant abstains, as in Canton. The [router](several-synchronizers.md) runs the same two halves itself when a transaction's inputs sit on another domain.

## The problem

A transaction can use only contracts on the one domain it is ordered on. Without a move, a contract stayed on its first domain forever. A move is dangerous because the two domains share no clock and no order, so it must guarantee that the contract is never active on both at once, that every stakeholder agrees, and that a participant that never held the contract learns it when it arrives.

## How it works

**A separate request kind.** A reassignment is not an action inside a transaction. Each half is a request with one view and no contract code. To the mediator it looks like a one-view transaction, so verdicts, locks and pending entries follow the transaction paths.

| | Unassignment, on the source | Assignment, on the target |
|---|---|---|
| contract | the whole contract | the same |
| counter | stored counter + 1 | the unassignment's |
| also names | the target topology sequence it read | the unassignment's sequence and the reassignment id |
| informees | the stakeholders; signatories confirm | the same |

The **reassignment counter** starts at 0 and rises with each unassignment, ordering one contract's moves across domains without comparing their clocks. The **reassignment id** hashes the source, target, the unassignment's sequence, the contract id and the counter, so nobody can know it in advance. A client seed makes each retry a fresh request.

```text
client       participant P            domain A (source)         domain B (target)
  │ Reassign(c → B)  │                         │                         │
  │─────────────────►│── unassignment (n) ────►│ judge                   │
  │                  │◄── approve ─────────────│ c: in transit to B at n │
  │                  │── assignment (n, id) ──────────────────────────►│ judge
  │                  │◄── approve ─────────────────────────────────────│ c: active on B
  │◄── both halves ──│                                                  │
```

Between the halves the contract is **in transit**: active nowhere, and refused by any request that touches it.

**What a recipient checks.** The signatures; the view and root hashes; that source and target differ and the counter is at least 1; that the delivering domain is the source for an unassignment or the target for an assignment (`wrong_domain`, the replay guard); that the informees are exactly the stakeholders; that the submitter is a stakeholder the sender may submit for; that the reassignment id recomputes; that nothing else has the contract locked on the delivering domain; and, where it holds the contract, that the carried copy matches and is active at counter `n − 1`.

**Who votes.** A stakeholder's **reassigning participants** are its hosts on both domains, each side read at the sequence that side names. Every stakeholder needs one, and every signatory needs as many confirming ones on each side as its [threshold](multi-host-parties.md). A participant hosting no stakeholder on both domains abstains with `not_reassigning`, as every participant does when those counts fall short. A reassigning participant approves only for the parties it hosts on both domains, and abstains for the rest, so a host on one side never counts towards a signatory's threshold. At an assignment, a reassigning participant needs its own record of the unassignment; without it, it abstains with `unassignment_unknown`, which the client may retry. That covers a participant that has answered the unassignment and not yet applied its verdict: its lock on the source is not a conflict on the target, because a lock belongs to the domain that ordered its request, as Canton's conflict detector is one per synchronizer (issue #419). **An abstain is a rejection with a reason in the abstain class**: it never counts as a rejection, only towards making a party's threshold unreachable, so the wire needs no abstain field.

**Vetting on the target.** Every host of every stakeholder on the target must have [vetted](topology.md) the package the contract records, under its module, or the contract would arrive where some host will not run its code. A reassigning participant checks it for an unassignment, reading the target at the sequence the unassignment names, and for an assignment, reading it at the assignment's own sequence. A failure is a rejection with `unvetted_package`, not an abstain: waiting changes nothing. A participant that has not yet read the target up to the sequence an unassignment names abstains instead of judging an older topology. The submitter also reads the target's newest vettings, before it orders an unassignment and again before each assignment, whether `Reassign`, a router move, `Assign` or the automatic assignment sent it (issue #286). A vetting removed between the two halves leaves the contract in transit with nothing ordered; once the package is vetted again, `Assign`, or the automatic assignment at the next start, finishes it. **Vetting on the source**, too (issue #280). Every recipient of an unassignment, reassigning or not, rejects it with `unvetted_package` when a stakeholder's host on the source has not vetted the package, at the unassignment's own sequence, before the voting rule; the submitter refuses it first. The router drops a domain that some input could not move to, or could not leave its own domain for, for either reason, before it moves anything.

**Applying.** An approved unassignment marks the contract in transit; an approved assignment moves it to the target and clears the mark. A participant that never held the contract stores it from the copy carried in the assignment, which is how a new stakeholder's host learns it. The two halves may arrive in either order at a non-judging participant; a half whose counter is behind the store's is recorded and changes nothing, so the contract ends up in the same place either way.

## Using it

`Reassign` takes a submitter this participant may submit for on both domains, a contract id, a target and a 32-byte seed. It orders the unassignment, waits for its verdict, orders the assignment, and retries an assignment rejected under `unassignment_unknown`, up to three in all. It refuses before ordering anything a contract it does not hold, one archived or in transit, one already on the target, one with a signatory short of reassigning participants, or one whose package a stakeholder's host on the target has not vetted.

**Finishing a contract left in transit** (issue #245). When the assignment never succeeds, the contract stays in transit, and two things finish it:

- **`Assign`** takes a contract id and, optionally, a submitter. It builds the assignment from what the participant's store recorded for the unassignment, draws a fresh seed for every call, and orders it with the same three attempts. Without a submitter, the participant picks the first stakeholder, in party-id order, that it may submit for on the target; an [external party](party-keys.md) may be picked, because an assignment carries no party signature. It refuses an unknown contract (`NOT_FOUND`), one archived or not in transit (`FAILED_PRECONDITION`), and answers OK with no half and nothing ordered for one that has already arrived.
- **Automatic assignment**, as in Canton. Every participant that hosts a stakeholder on the target, the one that started the unassignment included, queues the contract when it applies the unassignment, and again at every start for each contract its store holds in transit. It assigns at the unassignment verdict's record time plus a delay drawn from `[d, 2d)`, where `d` is `--auto-assign-delay` (60 s by default, 0 fires at once); `--no-auto-assign` turns it off. When it fires it re-reads the store and stops if the contract has moved on or arrived, and after any refusal or rejection it re-reads again, so a participant that lost the race to another's assignment logs `already done` and stops. It retries with backoff, from 1 s doubling to 10 s and five retries at most, only on `unassignment_unknown`, `timeout`, an order refused as a conflict, or a lost outcome. Anything else ends with one WARN naming the reason, and `Assign` remains the way to try again once the cause is fixed.

The router's `ABORTED` message for a move whose assignment failed says the same.

An [external party](party-keys.md) uses `PrepareReassign` and `ExecuteReassign`, signing the unassignment with its own key:

```sh
just party reassign <participant-url> <keypair-file> <name> <contract-id> <target-domain>
```

Steps 4 and 5 of `just demo-multidomain-up` move a contract by hand and use it on its new domain, and step 7 lets the router move one.

## Compared with Canton

Read against Canton at `c548c9b` on 2026-09-26. **Adopted:** a separate two-step, non-atomic request; the "reassigned away" state; any hosted stakeholder may submit; signatories confirm unanimously and observers are informed; only reassigning participants judge; the assignment carries the whole contract; the contract must be free on the target. **Adopted with piece 6:** Canton's count of reassigning participants, a stakeholder's hosts on both domains with every signatory at its threshold (`ReassigningParticipantsComputation`, read 2026-11-30). **Adopted with issue #256:** Canton's vetting check on the target, by the submitter and by each reassigning participant of either half (Canton runs it at every recipient of an assignment, whose verdict counts only at a reassigning one; `ReassignmentValidation.checkPackagesVetted`, read 2026-12-05 at `3694e3f`). **Adopted with issue #280:** the same check on the source, by the submitter and by every recipient of an unassignment before the voting split (`UnassignmentValidation.checkSourcePackagesVetted`, read 2026-12-05 at `3694e3f`). **Adapted:** the reassignment id uses a sequence where Canton uses a timestamp; validators read the target topology at the sequence the unassignment names, which is the rule Canton's documentation states. **Adopted with issue #245:** Canton's `AssignCommand`, named here by contract id rather than reassignment id, and its automatic assignment (`AutomaticAssignment`, `ConnectedSynchronizer.completeAssignment`, read 2026-12-05 at `3694e3f`): the `[d, 2d)` delay and its stated reason, leaving the submitter time to assign itself, the start-up pass in pages of 1,000, and the retries. **Departed from:** Canton's initiator does not assign automatically after its own unassignment, for no stated reason; here it does, since in most deployments here it is the only reassigning participant. The delay counts from the verdict's record time rather than the request's. **Declined:** the submitter's admin party as a confirmer, batches, and the exclusivity window, which Canton dropped from protocol version 37.

## Limits

- A participant whose target stream lags reads its newest target topology rather than waiting.
- A participant that stores a contract it never held trusts the carried copy; the signatories' hosts compared it before approving.
- An assignment that overtakes its unassignment draws an abstain; the retry covers the race.
- No party migration, and no call that lists the contracts in transit.
- The assignment's submitter needs submission permission (or the party's key) on the target; Canton takes any permission (issue #287). A stakeholder that loses its last host on the target while its contract is in transit leaves it in transit for good, where Canton refuses that topology change.
- On a gRPC domain delivery is live-only, so a participant that was down while another assigned its contract still holds it in transit. At its next start the automatic assignment fires, is refused or rejected, and gives up with a WARN, at every start.
- An outvoted reassigning host does not record the half, so co-hosts that disagree keep different states. Accepted, because no reassignment check depends on hosting.

## Further reading

- [Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-2c-reassignment-design.md) and the [Canton reading](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-26-altcanton-canton-reassignment-reading.md)
- PRs [#182](https://github.com/gyorgybalazsi/alt-canton/pull/182), [#196](https://github.com/gyorgybalazsi/alt-canton/pull/196), [#237](https://github.com/gyorgybalazsi/alt-canton/pull/237); target vetting in issue [#256](https://github.com/gyorgybalazsi/alt-canton/issues/256)
- Finishing a contract in transit: the [design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/245-assign-only-reassignment.md) and issue [#245](https://github.com/gyorgybalazsi/alt-canton/issues/245)
