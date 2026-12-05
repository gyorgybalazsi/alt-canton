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

**What a recipient checks.** The signatures; the view and root hashes; that source and target differ and the counter is at least 1; that the delivering domain is the source for an unassignment or the target for an assignment (`wrong_domain`, the replay guard); that the informees are exactly the stakeholders; that the submitter is a stakeholder the sender may submit for; that the reassignment id recomputes; that nothing else has the contract locked; and, where it holds the contract, that the carried copy matches and is active at counter `n − 1`.

**Who votes.** A stakeholder's **reassigning participants** are its hosts on both domains, each side read at the sequence that side names. Every stakeholder needs one, and every signatory needs as many confirming ones on each side as its [threshold](multi-host-parties.md). A participant hosting no stakeholder on both domains abstains with `not_reassigning`, as every participant does when those counts fall short. A reassigning participant approves only for the parties it hosts on both domains, and abstains for the rest, so a host on one side never counts towards a signatory's threshold. At an assignment, a reassigning participant needs its own record of the unassignment; without it, it abstains with `unassignment_unknown`, which the client may retry. **An abstain is a rejection with a reason in the abstain class**: it never counts as a rejection, only towards making a party's threshold unreachable, so the wire needs no abstain field.

**Vetting on the target.** Every host of every stakeholder on the target must have [vetted](topology.md) the package the contract records, under its module, or the contract would arrive where some host will not run its code. A reassigning participant checks it for an unassignment, reading the target at the sequence the unassignment names, and for an assignment, reading it at the assignment's own sequence. A failure is a rejection with `unvetted_package`, not an abstain: waiting changes nothing. A participant that has not yet read the target up to the sequence an unassignment names abstains instead of judging an older topology. The router drops a domain that some input could not move to for this reason, before it moves anything.

**Applying.** An approved unassignment marks the contract in transit; an approved assignment moves it to the target and clears the mark. A participant that never held the contract stores it from the copy carried in the assignment, which is how a new stakeholder's host learns it. The two halves may arrive in either order at a non-judging participant; a half whose counter is behind the store's is recorded and changes nothing, so the contract ends up in the same place either way.

## Using it

`Reassign` takes a submitter this participant may submit for on both domains, a contract id, a target and a 32-byte seed. It orders the unassignment, waits for its verdict, orders the assignment, and retries an assignment rejected under `unassignment_unknown`, up to three in all. It refuses before ordering anything a contract it does not hold, one archived or in transit, one already on the target, one with a signatory short of reassigning participants, or one whose package a stakeholder's host on the target has not vetted. A vetting removed between the two halves gets the assignment rejected, and the contract stays in transit (issue #245).

An [external party](party-keys.md) uses `PrepareReassign` and `ExecuteReassign`, signing the unassignment with its own key:

```sh
just party reassign <participant-url> <keypair-file> <name> <contract-id> <target-domain>
```

Steps 4 and 5 of `just demo-multidomain-up` move a contract by hand and use it on its new domain, and step 7 lets the router move one.

## Compared with Canton

Read against Canton at `c548c9b` on 2026-09-26. **Adopted:** a separate two-step, non-atomic request; the "reassigned away" state; any hosted stakeholder may submit; signatories confirm unanimously and observers are informed; only reassigning participants judge; the assignment carries the whole contract; the contract must be free on the target. **Adopted with piece 6:** Canton's count of reassigning participants, a stakeholder's hosts on both domains with every signatory at its threshold (`ReassigningParticipantsComputation`, read 2026-11-30). **Adopted with issue #256:** Canton's vetting check on the target, by the submitter and by each reassigning participant of either half (Canton runs it at every recipient of an assignment, whose verdict counts only at a reassigning one; `ReassignmentValidation.checkPackagesVetted`, read 2026-12-05 at `3694e3f`). Canton also checks the source's vettings, which this project does not yet. **Adapted:** the reassignment id uses a sequence where Canton uses a timestamp; validators read the target topology at the sequence the unassignment names, which is the rule Canton's documentation states. **Declined:** the submitter's admin party as a confirmer, batches, and the exclusivity window with automatic assignment, for which Canton states no reason.

## Limits

- A participant whose target stream lags reads its newest target topology rather than waiting.
- A participant that stores a contract it never held trusts the carried copy; the signatories' hosts compared it before approving.
- An assignment that overtakes its unassignment draws an abstain; the retry covers the race.
- No list of incomplete reassignments, and no party migration.
- An outvoted reassigning host does not record the half, so co-hosts that disagree keep different states. Accepted, because no reassignment check depends on hosting.

## Further reading

- [Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-2c-reassignment-design.md) and the [Canton reading](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-26-altcanton-canton-reassignment-reading.md)
- PRs [#182](https://github.com/gyorgybalazsi/alt-canton/pull/182), [#196](https://github.com/gyorgybalazsi/alt-canton/pull/196), [#237](https://github.com/gyorgybalazsi/alt-canton/pull/237); target vetting in issue [#256](https://github.com/gyorgybalazsi/alt-canton/issues/256)
