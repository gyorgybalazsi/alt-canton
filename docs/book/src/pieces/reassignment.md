# Reassignment between domains (piece 2c)

A contract created on one domain can move to another and be used there. The move takes two
confirmation requests: an **unassignment** ordered on the source domain, then an **assignment**
ordered on the target. Only a participant that hosts one of the contract's stakeholders on both
domains judges either half. Every other participant abstains, which follows Canton's voting rule.

## What problem it solves

[Piece 2a](several-synchronizers.md) let a participant read several domains, and it ties every
contract to the domain that created it. A transaction can only use contracts on the one domain it
is ordered on. Without a way to move contracts, a contract stayed on its first domain forever, and
two contracts on different domains could never be used in the same transaction.

Moving a contract is dangerous, because the two domains share no clock and no order. A move must
guarantee three things:

- the contract is never active on two domains at once (no double spend);
- every stakeholder agrees to the move and can still see the contract afterwards;
- a participant that never held the contract learns it when it arrives.

## How it works

### Two requests, one view each

A reassignment is not an action inside a transaction. It is a separate kind of request with exactly
one view and no subviews, and no contract code runs. The mediator cannot tell it apart from a
one-view transaction, because the mediator only ever sees hashes and informees. So verdicts,
settlement notices, locks and pending entries all follow the paths a transaction already uses.

Each half carries:

| | Unassignment (ordered on source) | Assignment (ordered on target) |
|---|---|---|
| contract | the whole contract | the same |
| counter | stored counter + 1 | the unassignment's counter |
| source, target | both | both |
| target topology sequence | the submitter's applied head on the target | (none) |
| unassignment sequence, reassignment id | (none) | both |
| informees | stakeholders; signatories confirm | the same |
| seed | 32 bytes from the client | derived from the client's |

The **seed** makes a retry a new request with a new root hash. Without it, the mediator would
answer a resent request with its first rejection.

The **reassignment counter** starts at 0 when the contract is created and goes up by one with
each unassignment. The assignment carries the same value. It orders one contract's moves across
domains without comparing time between them.

The **reassignment id** is a hash of the source, the target, the sequence the unassignment was
ordered at, the contract id and the counter. Nobody can know it before the unassignment is
ordered. Every assignment recipient recomputes it.

The source and target domains are part of a reassignment's hashes, because "move contract c from A
to B" is what the request asks for. Ordinary transaction hashes still contain no domain. The
domain names in the hash do not guard against replay. The guard is the delivery check below.

### The sequence

```text
client        participant P          domain A (source)          domain B (target)
  │ Reassign(c → B) │                         │                          │
  │────────────────►│ unassignment (n = k+1)  │                          │
  │                 │────────── order ───────►│ recipients judge         │
  │                 │◄── verdict: approve ────│ c: in transit to B at n  │
  │                 │ assignment (n, id)                                 │
  │                 │──────────────────── order ────────────────────────►│ recipients judge
  │                 │◄─────────────────── verdict: approve ──────────────│ c: active on B at n
  │◄── both halves' sequences and outcomes                               │
```

Between the two halves the contract is **in transit**. It is no longer active on the source, and it
is not yet on the target, so it cannot be used anywhere. The submitting participant refuses a
request that touches it before ordering, and names the target. A recipient refuses such a request
under `consistency` on the source and `wrong_domain` on the target.

### What every recipient checks

Each recipient runs these checks on either half. A failure rejects the half (reason `reassignment`
unless noted).

0. **Signatures.** The submitting participant's member key signs both halves. An unassignment by
   an external party also carries that party's own signature, checked against its key on the
   source at the unassignment's sequence. A party signature on an assignment, or from a local
   submitter, is refused. A failure here is `submitter_authentication`.
1. The view hash and the root hash recompute.
2. The source and target differ, and the counter is at least 1.
3. The delivering domain is the source for an unassignment, or the target for an assignment
   (`wrong_domain`). This is the replay guard.
4. The informees are exactly the contract's stakeholders, the signatories confirm, and the
   threshold is the number of signatories (`informees`).
5. The submitter is a stakeholder, and on the delivering domain it is hosted by the participant
   that sent the request.
6. An assignment's reassignment id recomputes from its own fields.
7. No other in-flight request has the contract locked (`conflict`).
8. A recipient that holds the contract checks that the copy carried in the request matches its
   own. For an unassignment it also checks that the contract is active on the source at counter
   `n − 1`.

### Who votes: Canton's rule

Then the voting rule applies. A participant is **reassigning** if it hosts some stakeholder on both
the source and the target.

- A participant that is not reassigning **abstains** with `not_reassigning`.
- A reassigning participant checks that **every** stakeholder has a reassigning participant. Since
  each party has exactly one host, this means each stakeholder's host on the source must be its
  host on the target. If any stakeholder has none, the participant abstains with
  `not_reassigning`.
- When the source and target maps are read: for an unassignment, the source map is read at the
  request's own sequence, and the target map at the target topology sequence the request names.
  For an assignment, the source map is read at the unassignment's sequence, and the target map at
  the assignment's own sequence.
- At a reassigning participant, an assignment needs that participant's own record of the
  unassignment. The contract must be in transit to this target at this counter, under the same
  reassignment id. If the participant has not applied the unassignment yet, it abstains with
  `unassignment_unknown`. If the contract was already assigned at this counter, the assignment is
  rejected.

**An abstain is a rejection whose reason code belongs to the abstain class.** Every threshold here
is unanimous, so one confirming party that does not approve makes the threshold unreachable. The
mediator then settles the request at once, exactly as it would on a reject, so the wire needs no
separate abstain field. The difference shows up for the client. An assignment rejected under
`unassignment_unknown` can be retried. One rejected under `reassignment` must not be.

A participant answers only for the confirming parties it hosts. A participant hosting only
observers sends nothing, and still applies the verdict.

### Applying a half

Once a half is approved, each participant records it:

- An approved unassignment marks the contract as in transit to the target at counter `n`.
- An approved assignment moves the contract to the target domain at counter `n` and clears its
  in-transit mark.
- A participant that never held the contract stores it from the copy carried in the assignment.
  This is how a new stakeholder's participant learns the contract.
- **Either half may arrive first** at a participant that does not judge, because nothing orders two
  domains. If a half's counter is already behind what the store holds, the half is recorded and
  changes no state. The contract therefore ends up in the same place whichever order the halves
  arrive in.

In the graph, each half is a `Reassignment` node with `UNASSIGNS` or `ASSIGNS` edges to the
contract, and `REQUESTED` from the submitter.

## Using it

The participant's `Reassign` call takes a submitter (a stakeholder this participant hosts on both
domains), a contract id, a target domain and a 32-byte seed. It orders the unassignment and waits
for its verdict, then orders the assignment and waits again. If the assignment is rejected under
`unassignment_unknown` (a reassigning participant had not applied the unassignment yet), the call
sends a new assignment under a fresh seed, up to three assignments in total. The response reports
each half's sequence, outcome, root hash and domain, and how many assignments were sent.

Before ordering anything, the participant refuses:

- a seed that is not 32 bytes, or a target domain it does not order on;
- a contract it does not hold, one that is archived, or one already in transit;
- a contract already on the target, or one on a source domain it does not order on;
- a submitter who is not a stakeholder, or one it does not host on both domains.

An **external party** (one with its own key, see [the topology ledger](topology.md)) cannot use
`Reassign`. It uses `PrepareReassign` and `ExecuteReassign` instead, signing the unassignment with
its own key. From the command line:

```sh
altcanton-wallet reassign <participant-url> <keypair-file> <name> <contract-id> <target-domain>
cargo xtask party reassign <participant-url> <file> <name> <contract-id> <target-domain>
```

The multi-domain demo moves a contract and uses it on its new domain in steps 6 and 7:

```sh
cargo xtask demo-multidomain-up          # gRPC
cargo xtask demo-multidomain-up solana   # two counters on one validator
```

## How it relates to Canton

The rules come from a reading of Canton's reassignment code and documentation (revision `c548c9b`,
read 2026-09-26). Following the project's rule (reimplement, never port), only decisions whose
reason Canton states were adopted without the pilot weighing them.

**Adopted:**

- A reassignment is its own two-step, non-atomic request kind, not an action in a transaction.
- The "reassigned away (target, counter)" contract state.
- Any hosted stakeholder may submit.
- The signatories confirm, unanimously, and the observers are informed.
- Only reassigning participants judge, and every other participant abstains.
- The assignment carries the whole contract, so that new participants learn it.
- The assignment trusts the participant's locally stored unassignment data, and a participant
  without that data abstains.
- The contract must be free on the target, and it is locked there.

**Adapted:**

- **The reassignment id** uses the same inputs as Canton's, with the unassignment's sequence in
  place of Canton's sequencing timestamp.
- **Reassigning participants.** Canton intersects each stakeholder's hosts on the source and on the
  target, with thresholds. Here each party has exactly one host, so the host must simply be the
  same on both domains.
- **The target topology.** Canton's validators use their own local target snapshot and only log
  how far behind the submitter's timestamp it is. Its documentation, however, states the stronger
  rule: all validators judge against the same target state. Here the unassignment names a target
  topology sequence and validators read the target map at exactly that sequence.

**Declined:**

- **The submitting participant's admin party as a confirmer.** The root hash already binds the
  submitters, and since piece 5 the participant also signs the request.
- **Batches.** One reassignment moves one contract.
- **The exclusivity window and automatic assignment.** Canton states no reason for the window, and
  its own TODO says so. The `Reassign` call assigns explicitly instead.

**Kept, with this project's own reason:**

- **The counter.** Canton states no reason for it. Here it orders one contract's moves across
  domains.

## Limits and accepted gaps

- **No waiting on the target topology sequence.** A reassigning participant reads the target map
  at the named sequence. If its own target stream has not reached that sequence yet, it reads the
  newest state it has, rather than waiting until the request's deadline as the topology design
  describes.
- **A participant that stores an assigned contract it never held trusts the carried copy.** It has
  no way to re-derive the contract id. The signatories' reassigning participants compared the copy
  with their own stores before they approved.
- **An assignment that overtakes its unassignment draws an abstain**, rather than waiting the way
  Canton does. One serial worker cannot wait on another domain's stream without blocking it, so
  the `Reassign` call's retry covers the race.
- **No list of incomplete reassignments.** A contract left in transit stays in transit until an
  assignment succeeds. The remedy is to send the assignment again.
- **No party migration.** A party's host never changes on a domain, so the voting rule needs each
  stakeholder's host to already be the same on both domains.

## Further reading

- [Piece 2c design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-2c-reassignment-design.md)
- [Canton reassignment reading](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-26-altcanton-canton-reassignment-reading.md)
- [Topology ledger design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-09-27-altcanton-topology-ledger-design.md) (T12, the target topology sequence)
- PR [#182](https://github.com/gyorgybalazsi/alt-canton/pull/182): reassignment between domains
- PR [#196](https://github.com/gyorgybalazsi/alt-canton/pull/196): signed reassignment envelopes, and the external party's signature on its unassignment
- PR [#198](https://github.com/gyorgybalazsi/alt-canton/pull/198): reassignment run against a real validator
