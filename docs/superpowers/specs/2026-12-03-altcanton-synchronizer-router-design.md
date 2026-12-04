# The synchronizer router

**Goal:** a client submits a transaction whose inputs sit on several domains, or on a domain that
cannot serve it, and the submitting participant picks one domain, reassigns the inputs that sit
elsewhere, and orders the transaction there. The client sees one call. This is Canton's router.

**What is atomic, and what is not.** The client submits one command. The router turns it into a
few reassignments followed by **one atomic transaction on one domain**. The reassignments are not
part of that transaction: each is a separate, earlier commit with its own confirmation round. If a
reassignment fails, the router reports an error and never submits the transaction. If the
transaction is rejected after its inputs moved, the moved contracts stay on the target domain.
Nothing is atomic across domains; the router only saves the client the separate moves.

**Status:** design, 2026-12-03. Every choice below has a recommended default, G1 to G10. The ones
that change what György gets are marked **(choice)**.

**Sources.** Canton at `3694e3f` (2026-11-23), read 2026-12-03, under
`community/participant/src/main/scala/com/digitalasset/canton/participant/protocol/submission/routing/`
(`RT/` below), and `SynchronizerRank.scala` in `community/ledger/ledger-api-core`. In this
repository: piece 2a's routing rule (`route_of`, `altcanton-participant/src/submission.rs`), piece
2c's `Reassign` (`run_reassignment`, same file), and the reassignment reading
(`2026-09-26-altcanton-canton-reassignment-reading.md`, §5).

---

## 1. What Canton does

**Routing runs after interpretation, on the interpreted transaction**
(`TransactionRoutingProcessor.selectRoutingSynchronizer`, `RT/TransactionRoutingProcessor.scala`).

1. **Admissible synchronizers.** Every submitter is hosted on this participant there, and every
   informee is hosted on some participant there (`AdmissibleSynchronizersComputation.forParties`).
   Submitters who sign externally are left out of the first test.
2. **Is it multi-synchronizer?** Yes when the inputs sit on two or more synchronizers, when a
   prescribed synchronizer differs from the inputs' one, or when the inputs' one synchronizer does
   not host every informee (`isMultiSynchronizerTx`). A transaction with no inputs never is.
3. **Single-synchronizer target.** The prescribed one, else the inputs' one, else the admissible
   one ranked best by priority (`SynchronizerSelector.forSingleSynchronizer`).
4. **Multi-synchronizer target.** The prescribed one, else the best of the admissible ones by
   `SynchronizerRank` (`SynchronizerSelector.forMultiSynchronizer`). A rank is computed per
   candidate: every input not already there needs a **reader** (an `actAs` or `readAs` party) who
   is a stakeholder of it, may submit a reassignment from this participant, and for whom
   reassigning participants exist on both sides (`SynchronizerRankComputation.findReaderThatCanReassignContract`).
   A candidate where some input has no such reader drops out.
5. **The ordering** is `(−priority, number of batches, number of contracts, synchronizer id)`
   (`SynchronizerRank.synchronizerRanking`). **Priority comes first**, and the fewest reassignments
   only break a tie in it. Priority is a per-connection setting, default 0, higher wins
   (`SynchronizerConnectionConfig.priority`).
6. **Reassign, then submit.** The contracts to move are grouped into batches by
   `(reader, source, stakeholders)`. Batches run in parallel; each is one unassignment of all its
   contracts, awaited, then one assignment, awaited (`ContractsReassigner.reassign`, `perform`).
   Any failure fails the submission with `AutomaticReassignmentForTransactionFailure`. **There is
   no rollback**: what moved stays moved. Only then is the transaction submitted.

**The reassignments are separate commits.** Nothing about the transaction is atomic across
synchronizers; the router only hides the two-step dance from the client.

## 2. What alt-canton does today

- **2a's rule** (`route_of`) refuses a request whose inputs sit on two domains, a request naming a
  domain its inputs are not on, and a request with no inputs that names no domain on a node with
  several. An informee the inputs' domain cannot place is refused later, when the request is
  addressed (`RequestError::Unplaceable`), with no attempt to find a domain that can place it.
- **2c's `Reassign`** moves one contract, unassign then assign with up to `ASSIGN_ATTEMPTS`
  retries, and the client calls it by hand before the transaction.
- **A transaction's root hash names no domain** (2a's D3), and the contract index `decompose`
  reads carries no domain and no counter. **So the transaction interpreted before the move is the
  one ordered after it.** Only the nullifiers (N6) read the domain and the counter, and they are
  computed after the move.

### What this reverses, and what it does not

- **It reverses 2a's routing rule.** Inputs on two domains, or a named domain the inputs are not
  on, become a reassignment instead of a refusal.
- **It does not reverse 2c's R9.** R9 declined Canton's *automatic assignment*
  (`AutomaticAssignment.scala`): a stakeholder's participant that did not start an unassignment
  assigning it itself once the exclusivity timeout passes. The router is a different mechanism:
  the submitting participant runs both halves itself, as 2c's `Reassign` already does. R9 stays
  declined. It is listed here because the two are easy to confuse.
- **`Reassign` stays.** A client may still move a contract by hand.

## 3. Decisions

- **G1. Follow Canton's five steps, in Canton's order.** Admissible domains, the
  multi-domain test, the target, the reassignments, the submission. Routing runs after
  interpretation and before indexing, so `prepare` becomes: interpret, **route, reassign**, index,
  nullifiers, decompose. A new module, `altcanton-participant::router`, holds the pure part (the
  admissible set, the test, the rank) so it is testable without a store or a domain.
- **G2. Priority is a per-domain setting, and it ranks first, as in Canton. (choice)** A
  `--priority <int>` flag in a `--domain` block, default 0, higher wins. Without it every domain
  ties, and the rank reduces to "fewest reassignments, then domain id". The alternative, no
  priority at all, departs from Canton for no reason Canton's code gives.
- **G3. A prescribed domain is honoured, and its inputs move there. (choice)** The request's
  existing `domain` field becomes Canton's prescribed synchronizer. A request naming B whose inputs
  sit on A is no longer refused: its inputs are reassigned to B. If B is not admissible the request
  is refused before anything moves.
- **G4. With no inputs and no named domain, pick the best admissible domain** instead of refusing,
  as Canton does. On a node with one domain nothing changes.
- **G5. One reassignment per contract, run in parallel, and ranked by Canton's tuple. (choice)**
  Canton batches the contracts of one `(reader, source, stakeholders)` group into one
  unassignment. Here a reassignment view moves one contract (2c's R1), so batching would change the
  view, the wire and the mediator's single-view tree. **The default is to keep R1**, run the
  per-contract reassignments concurrently, and still compute the rank over Canton's batches, so
  the target chosen is the one Canton would choose. Multi-contract reassignment becomes a follow-up
  issue, and it matters at scale: a transaction pulling 1,000 inputs from another domain costs
  2,000 ordered requests here and 2 in Canton.
- **G6. The reassigning party is a submitter who is a stakeholder, can reassign from this node, and
  is not external. (choice)** This repository has no `readAs`, so Canton's readers are the `act_as` parties.
  The first one in party-id order that passes is chosen, which makes the choice deterministic.
  "Can reassign" is exactly what `Reassign` already checks before it orders: the submitter rule and
  the reassigning-participants precheck. **An external submitter is never chosen**, because its
  unassignment needs its own signature (K13) and the router cannot ask a wallet mid-call. **This
  departs from Canton**, whose `checkSubmitter` (`ReassignmentValidation.scala:60-99`) asks only
  that the reader be a stakeholder hosted on this participant, with any permission, and whose
  router then submits the reassignment under the participant's own authority. Following Canton
  here would mean dropping K13's rule for router-made unassignments, which piece 5 chose on
  purpose. A transaction whose only eligible reader is external is refused before anything moves,
  naming the contract, and the client moves it with `PrepareReassign` and `ExecuteReassign`.
- **G7. Prepare routes; Execute reassigns.** `Prepare` computes the target and records the planned
  moves with the prepared request; the root hash the wallet signs is the same whatever moves,
  because it names no domain. `Execute` runs the moves, recomputes the nullifiers, and orders.
  Canton runs its reassigner inside the submission too, not at preparation.
- **G8. No rollback, and the client is told what moved.** A failed half fails the call with
  `ABORTED`, naming the contract, the half and its reason, and the transaction is never ordered.
  A transaction rejected after its moves leaves the moved contracts on the target, as in Canton. Contracts already moved stay moved, and
  a contract whose assignment never succeeded stays in transit, which `Reassign` can finish. A
  resend of the same command id re-routes from where things now stand. The command's dedup entry
  is released, as for any rejection.
- **G9. An input in transit is still refused** (R10), as Canton's router fails to find a contract
  that is in no domain's active set. Completing someone else's half-finished move is declined.
- **G10. The router reads the topology at this node's applied head on each domain**, as
  `Reassign` and `hosted_on` do. Canton reads one snapshot per synchronizer at routing time. The
  unassignment carries its own `target_topology_seq` (T12) as today.

## 4. Overlap with open work

- **Piece 6 (#235 to #237)** replaces the sole-host checks with `may_submit` and adds the
  reassigning-participants precheck that G6 calls. **The router should be built on top of #237**,
  not beside it: both edit `unassignment` and `hosted_on`'s callers. If #235 to #237 merge first
  the router branches from `main`; otherwise it stacks on `multi-host-reassignment`.
- **Ledger time (#241, #242)** adds record times. Canton's `UsableSynchronizers` also filters by
  ledger time and package vetting; neither filter exists here yet, so the router leaves a hook
  where they go and the vetting work (#232) fills it.

## 5. Tests the build needs

- The pure router: the admissible set, each arm of the multi-domain test, the rank's order with
  priority first (a sabotage row swapping priority and reassignment count), the reader choice and
  its refusal of an external party.
- End to end, on two gRPC domains: a transaction with one input on A and one on B lands on the
  domain with fewer moves and both inputs end there; a prescribed domain pulls every input to it;
  a failed assignment leaves the contract in transit and the transaction unordered.
- `demo-multidomain-up`'s steps 6 and 7 (a manual `Reassign`, then an exercise) gain a step 8: an
  exercise across both domains that the router moves itself.
- Every existing 2a refusal test that this design turns into a move is rewritten to assert the move.

## 6. Not in scope

- Atomic cross-domain transactions. Canton lists them as roadmap only.
- Multi-contract reassignment views (G5's follow-up issue).
- Delegation to a non-stakeholder submitter. Canton cannot route that either, because only a
  stakeholder may reassign.
