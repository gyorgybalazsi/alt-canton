# Multi-host parties

A party can be hosted by several participants on one domain, each with a **permission**, and confirm at a **threshold**: it approves a view when that many of its confirming hosts approve. At 2 of 3, one dishonest host can then neither approve nor block on the party's behalf. This is Canton's rule, and alt-canton adopts it.

## The problem

Until this piece a party had exactly one host. That host answered for the party alone, so a dishonest host could approve or reject any view in the party's name, an [external party](party-keys.md)'s included. Piece 5 accepted that gap on 2026-10-02, for this piece to close.

## How it works

**The hosting.** A party's `Hosting` names every host at once, each with a permission, and a threshold `t`:

| Permission | The host |
|---|---|
| `observe` | receives and stores the party's views, and never votes |
| `confirm` | votes for the party |
| `submit` | votes, and submits for the party while `t` is 1 |

The [topology](topology.md) fold refuses an empty host list, `t` of 0, a submitting host above `t = 1`, and a `t` its confirming hosts cannot reach, unless the change only removes or downgrades hosts. A host named twice is refused before the fold, by the wire codec and the `just topology` parser. **The hosts are fixed by the party's first hosting**: a later one may change `t` and the permissions, or remove hosts, but never add one. A party with no confirming host only observes. **A party with one submitting host at `t = 1` behaves exactly as before.**

**Every host is informed.** Every host of an informee, observers included, receives the informee's views and the verdict, so all of them hold the same contracts.

**Voting.** The mediator keeps one vote per view and confirming party, with the threshold and the confirming hosts read at the request's sequence:

- **approve** once `t` hosts approve;
- **reject** once `t` hosts reject, or as soon as `t` approvals are unreachable;
- an **abstain** counts only towards unreachable;
- a host's first vote stands, and votes after the party settles are ignored.

A view still needs every confirming party, and a transaction every view. The mediator's check 4 rejects at once a view naming a confirming party with fewer confirming hosts than `t`, which a host leaving on its own can cause.

**Who answers and who submits.** A participant answers only for the parties it hosts with `confirm` or `submit`. It accepts a local submitter only from a host with `submit`, so a party at `t > 1` submits through its own wallet as an external party; an external submitter may use any host. Check 6's gap rule counts every party a participant hosts, observers included. Package vetting asks every host of an informee.

**An outvoted host.** On an approving verdict, a participant writes a view it rejected only at check 5 or 6, authorization or the gap rule, and logs `outvoted; writing a view this node rejected`. Any other failure, conformance included, still blocks the write and logs `discarded a view`. That keeps co-hosts in agreement wherever honest hosts can disagree.

**The verdict.** Each counted response names its host. A participant's audit of an approving verdict accepts a counted dissent when the party still reached `t` approves from distinct confirming hosts, and accepts its own answer missing once its party settled without it.

**Reassignment** counts a party's hosts on both domains; [Reassignment between domains](reassignment.md) gives the rule.

The safety assumption becomes per party: **fewer than `t` of its confirming hosts are dishonest**. That is Canton's bound.

## Using it

```sh
just topology <synchronizer-url> add hosting dave p1:confirm,p2:confirm,p3:confirm --threshold 2 \
  --sign dave.json --sign p1.json --sign p2.json --sign p3.json
```

A first hosting needs every host's consent and the party's own key when it has one; dave's key is registered first with `add party-key`. A host without `:permission` submits at `t = 1` and confirms above it.

`just demo-multihost-up` runs it, over gRPC only. dave, an external party, sits on `p1`, `p2` and `p3` at 2 of 3. All three vet the contract's build, but `p3` loads no component for it: `p1` and `p2` take the guest by [upload](package-upload.md), which vets it, and `p3`'s vetting is ordered directly. dave's wallet creates a contract through `p1`. `p1` and `p2` approve, `p3` cannot re-interpret the view and rejects, and the mediator approves at two of three. The contract commits on `p1` and `p2`, and `p3` logs `discarded a view` at gate `conformance`, because a failure to re-interpret blocks. The demo opens an explorer on each of the three databases.

## Compared with Canton

- **A host may vet a package it does not hold.** The demo's `p3` vets the build and loads no component for it, which stages the dissent. Canton's topology manager refuses a vetting of a package the participant lacks, unless forced (not checked against its source here). Ours checks it only on the upload path, which stores before it vets; an ordered `VettedPackage` is not checked against the node's registry.

Read against Canton at `c548c9b` on 2026-11-30. **Adopted:** the host set with three permissions and a threshold (`PartyToParticipant`); no participant weights; the voting rule, abstain included (`ConsortiumVotingState`); every host informed; no local submission at `t > 1`; consent read off the difference between the old hosting and the new; the gap rule counting every host; reassigning participants counted on both domains. **Departs:** a host named twice is refused, where Canton merges it; the fold checks that the confirming hosts can reach `t`, where Canton's check is advisory and counts observers; check 4 rejects an unreachable party at once, where Canton waits for the deadline; no onboarding flag or party replication, so no host joins a live party; an outvoted host writes only views it rejected on authorization grounds, where Canton commits through an activeness rejection too, because a second archival cannot be stored here.

## Limits

- A local party's owner is one host, which can lower the threshold and remove the others alone. A party that must trust no single host should be external.
- No party replication, so a party cannot spread onto hosts it did not name at creation.
- At `1-of-n` the first host to approve or reject decides. That is availability, not fault tolerance.
- A counted dissent shows a co-host's reason code to the view's recipients.
- An outvoted host that disagrees on activeness does not write the view, so its store diverges, as it already had.
- No cross-host read check: an application that distrusts one host reads several itself.

## Further reading

- [Design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-11-30-altcanton-multi-host-parties-design.md), decisions H1 to H13
- [`topology.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-model/src/topology.rs), [`mediator.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-sync/src/mediator.rs), [`demo_multihost.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/examples/demo_multihost.rs)
- PRs [#235](https://github.com/gyorgybalazsi/alt-canton/pull/235), [#236](https://github.com/gyorgybalazsi/alt-canton/pull/236), [#237](https://github.com/gyorgybalazsi/alt-canton/pull/237), [#238](https://github.com/gyorgybalazsi/alt-canton/pull/238)
