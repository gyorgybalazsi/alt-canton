# Piece 3 — the topology ledger

**Goal:** each domain's party-to-participant map and member keys come from topology transactions
that domain orders, so a party or a participant can join a running network, and the flags
`--party-map`, `--member-keys` and `--parties` disappear.

**Status:** design, 2026-09-27. **The decisions in section 2 are proposed defaults, not decisions
yet.** The pilot confirms or changes each one before a plan is written. **Code waits until 2c
lands**, because this piece edits the same participant and synchronizer files as #179 and 2c.

**Sources.**

- `2026-09-27-altcanton-canton-topology-reading.md`, "the reading" below. Its section 8 says which
  Canton rules this piece adopts, and why.
- `2026-09-12-altcanton-solana-ordering-design.md`, lines 37-51 and 210, which name this piece.
- `2026-09-26-altcanton-2a-plural-ordering-authority-design.md` and #179, whose per-domain
  `DomainConfig.party_map` and `SubmitRoute.party_map` this piece replaces.
- `2026-09-26-altcanton-canton-reassignment-reading.md` section 8, which lists 2c's decisions.
- The multi-domain review's claim 9 and issue #110.

**Every code reference below was read at `5b4f3dc` (main), or at `e0a67c6` (#179's head) where it
names #179.**

---

## 1. What changes, in one paragraph

Today a map is configuration: `Topology::parse("alice=p1,...")`
(`crates/altcanton-model/src/topology.rs:41`) builds it from `--party-map`, and the chain path's
`MemberKeys` (`crates/altcanton-chain/src/relay.rs:58`) comes from `--member-keys`. Both are fixed
for the process's life, and `hosts(party, _seq)` ignores its sequence (`topology.rs:27`). After
this piece, a node's configuration names **one public key per domain**, the domain's topology key.
Everything else reaches the node as **topology transactions** on that domain's own stream,
authorized by that key. Each node folds them, in sequence order, into a **versioned state**, and
`hosts(party, seq)` answers from the state as of `seq`.

---

## 2. Proposed defaults for the pilot to confirm

**T1 is the one to read first**, because every other default assumes it.

- **T1. Each domain orders its own topology.** A topology transaction is an ordinary broadcast on
  the domain's stream, sequenced by that domain's sequencer or counter. A party hosted on two
  domains has two hosting records, one per domain. This is Canton's rule (the reading's finding 1),
  and it is what #179's per-domain map already models. Section 3 gives the two alternatives and why
  both lose.
- **T2. A topology transaction ordered at sequence s takes effect from s + 1.** The state at s
  holds every transaction ordered before s, which is Canton's "the state at t excludes t". There
  is no topology change delay ε. Canton's reason for ε, running other messages ahead of topology,
  does not hold where one worker applies every domain in order (2a's D6). The reading's finding 4
  gives the detail.
- **T3. One authorizer per domain: the domain's topology key.** It signs every topology
  transaction on that domain. Parties have no keys until piece 5, so Canton's two-sided consent
  (party and participant) cannot be expressed yet. The rejected alternative in section 3 gives
  participant consent now.
- **T4. Two mappings: `Member` and `Hosting`.** `Member {id, key}` admits a participant to the
  domain. It replaces `--member-keys` and Canton's trust certificate plus key mapping.
  `Hosting {party, participant}` replaces a `--party-map` pair and Canton's `PartyToParticipant`.
  **One host per party, with no permissions and no threshold**, because 3d assumes one host per
  party throughout. The mediator stays configured, since 2a's D1 gives each domain exactly one.
- **T5. A party's host never changes on a domain.** A `Hosting` may be removed, and re-added only
  for the same participant. **A member that still hosts a party cannot be removed.** Moving a
  party needs its contracts to move with it, which is Canton's party replication and out of scope.
  The second rule closes the dangling-host gap Canton admits (`TopologyMappingChecks.scala:619-626`).
- **T6. The genesis is the topology key alone.** Each domain block in a participant's
  configuration takes `--topology-key <pubkey>`, and the synchronizer takes the matching keypair.
  On a chain domain the synchronizer's own Solana keypair is the topology key, so the mediator's
  member entry is implied by genesis and the reader can attribute the first topology transaction.
  The synchronizer gains an admin call that signs and orders a topology transaction, and
  `cargo xtask topology` drives it.
- **T7. `--parties` and the subscribe declaration go.** A node's hosted parties are
  `parties_of(self, seq)`, read from the ledger, so there is no second source for the subscribe
  check to compare. This disposes of issue #110 and review claim 9: nothing reads topology at
  sequence 0 any more. `SubscribeRequest.parties` becomes a reserved field.
- **T8. A chain batch names the topology sequence its member list came from.** The batch root
  binds `topology_seq`, and every reader rebuilds the member list as of that sequence. Section 6
  says why the batch cannot use the state at its own sequence.
- **T9. The synchronizer reads its chain from sequence 0 at start**, rather than from `Live`
  (`crates/altcanton-sync/src/main.rs`, the `Start::Live` read in `on_chain`). It must fold the
  topology history before it can attribute an order, verify a relay signature or aggregate a
  response. It folds topology only for sequences before the live head, and settles no old request.
- **T10. A participant stores each topology transaction in its own graph**, per domain, in the
  same write that advances that domain's `applied_seq`. A restarted participant rebuilds its state
  from its store, never from configuration.
- **T11. A rejected topology transaction is logged at WARN and stored nowhere.** It still takes
  its sequence, like any message. Canton stores rejected transactions with a reason and states no
  reason for doing so (the reading's section 2).
- **T12. For 2c, an unassignment names the target domain's topology sequence, and validators use
  that sequence.** Section 7 gives the rule and how it differs from Canton's code.

---

## 3. Which authority orders topology once there are several domains

**Three shapes were weighed.**

1. **Each domain orders its own (T1, recommended).** The per-domain map #179 introduced becomes
   per-domain state with a history. Every question "who hosts alice?" names a domain and a
   sequence on that domain, and both come from the request being judged. This is what Canton does.
2. **One topology domain that every other domain reads.** Rejected. A request on domain A at
   sequence 7 would need to know which sequence of the topology domain applies to it, and nothing
   compares sequences across domains. The reassignment reading records that Canton gave up exactly
   that comparison (`multi-synchronizer.rst:448-456`). The two streams would also race: a
   participant that applied the topology domain further than another would judge the same request
   differently.
3. **Topology as state held by the Solana ordering program.** Rejected, for two reasons. A gRPC
   domain cannot read it, and #179's demo mixes gRPC and chain domains. It also publishes the party
   graph on a public chain. The ordering design's accepted leak is who ordered which sequence, and
   it states that parties never appear. Under T1 a topology transaction on a chain domain travels
   as a relay payload like any other, so the chain still sees only a commitment.

**The rejected alternative to T3: participant consent now.** Each participant would co-sign its
own `Member` and every `Hosting` that names it, which is half of Canton's consent rule. It needs a
key on every gRPC participant, which §17 gives none, and it still lacks the party's half. It is
better done with piece 5, when parties get keys and both halves arrive at once.

---

## 4. The transaction

**A topology transaction is `{op, serial, mapping, signature}`**, with `op` `Replace` or `Remove`.

- **The unique key** is `Member(id)` or `Hosting(party)`. At most one transaction per key is
  active.
- **The serial starts at 1 and grows by exactly 1 per key.** Canton's docs state that rule and
  its code leaves the first serial unchecked under a TODO (the reading's section 2). This
  repository checks both. The serial is what stops a replay of an old signed transaction.
- **A `Remove` carries the mapping it removes**, and must equal the active one.
- **The signature is ed25519 by the domain's topology key**, over the canonical bytes of
  `{domain, op, serial, mapping}` under a new domain separator. **The domain is signed**, so a
  transaction cannot be replayed onto another domain. That is Canton's reason for binding a trust
  certificate to its synchronizer (`topology.rst:433-441`). The separator joins the ten in
  `altcanton-validation`'s `hash.rs` and must pass `no_domain_separator_is_a_prefix_of_another`.
- **It must be a broadcast.** A topology transaction addressed to named recipients is rejected.
  Canton's stated reason is that a targeted one forks the state (`topology.rst:601-610`).

**Checks, in order.** A node rejects the transaction (T11) when any of these fail:

1. It is not a broadcast.
2. The signature does not verify against the domain's topology key.
3. The serial is not the active serial plus one, or not 1 for a new key.
4. For `Hosting`: the participant is not an active member (Canton's `UnknownMembers`); or the
   party is already hosted by a different participant, now or in its removed history (T5).
5. For `Remove` of a `Member`: the member still hosts a party (T5).
6. For `Member` on a chain domain: the key is missing, or another active member holds it. The
   second is `MemberKeys`' own `DuplicateKey` rule (`relay.rs:74`).

**Canton checks authorization last because its validator mutates a cache**
(`TopologyStateProcessor.scala:403-408`). This design has no such cache, so the cheap
signature check runs second.

## 5. The state

**`Topology` becomes a history.** Each key holds its transactions with the sequence each took
effect from and the sequence it ended at, which is Canton's `validFrom`/`validUntil`. `hosts(party,
seq)` and `parties_of(participant, seq)` keep their signatures and read the entry active at `seq`.
**`from_pairs` stays**, as the genesis-at-zero constructor that tests and the Layer 1 path use.
`parse` goes with `--party-map`.

**Where the code lives.**

- The mapping types, the history and the fold: `altcanton-model::topology`, which owns the map
  today and does no I/O.
- The transaction's hash, its separator and its signature check: `altcanton-validation`, beside
  the other hashes.
- The wire message: `altcanton-proto`, as a new envelope payload kind.

**One state per domain, per node.** A participant keeps a `BTreeMap<DomainId, Topology>` fed by
its one apply worker. The synchronizer process keeps one `Topology`, shared by its mediator and its
relay, and fed by the mediator's read of its own stream.

**What reads it, and at which sequence.**

| Reader | Today | After |
|---|---|---|
| Mediator `check_tree`, `recipient_views`, `on_response` | `hosts(p, seq)`, seq ignored | the request's sequence on its domain |
| Participant validation (`request.rs:146`, the apply loop) | sequence 0 | the request's sequence |
| Submitter's addressing (`confirmation_request`) | sequence 0 (issue #110) | the domain's applied head, Canton's "recent snapshot" |
| `route_of`, `hosted_on` (#179) | the configured map | the routed domain's applied head |
| Subscribe check (`service.rs`) | sequence 0 | **removed** (T7) |
| Chain reader's `id_of` (`reader.rs:420`) | `--member-keys` | members as of the order's sequence |
| Relay `Store`, `Fetch` | `--member-keys` | the relay's applied head, then T8 |

**A submitter's view can be stale, and that is a race, not a fault.** A request addressed under
an older state is judged at its own sequence. A confirming party nobody hosts there fails
`check_tree`'s check 4 (`crates/altcanton-sync/src/mediator.rs:153-158`). A confirming party
hosted by a participant the submitter did not address never answers, and the request ends at the
mediator's deadline. Both outcomes exist today for a submitter whose map disagrees with the
mediator's. Canton also judges at sequencing time and only lowers the log level
(`SubmissionTopologyHelper.scala:31-35`). This design keeps the level as it is.

## 6. The chain batch and its members

**A batch root cannot use the state at its own sequence**, because the submitter computes the root,
and the relay signs a receipt for it, before the chain assigns that sequence. The batch commitment
has one salted leaf per configured member (`crates/altcanton-validation/src/batch.rs`), so the
member list must be one the submitter, the relay and every reader agree on without knowing the
sequence.

**T8's rule.** The submitter builds the batch over the members of its applied head, `h`, and the
root binds `h`. The relay recomputes the root over the members at `h`, and refuses a store whose
`h` it has not applied yet (the submitter retries). A reader proves its delivery against the
members at `h`.

- **A member admitted after `h` has no leaf.** It hosted no informee under the submitter's view,
  so nothing is withheld from it. If the request's own sequence gives it an informee, the request
  meets the stale-view outcomes of section 5.
- **A member removed after `h` keeps a leaf**, which is harmless.
- **`h` must be below the batch's own sequence**, which a reader checks. An `h` far in the past
  only costs the submitter rejections, since the request is judged at its own sequence.

## 7. What 2c reads

**2c's voting rule reads two maps**: the reassigning participants of a stakeholder are its host on
the source equal to its host on the target (the reassignment reading's section 8, decision 4 and
the adapted row). Under T4 and T5 each map has one host per party, and hosts do not move, so the
comparison is a pair of lookups.

**T12's rule.** The unassignment names `target_topology_seq`, the submitter's applied head on the
target. Each reassigning participant judges the target side at exactly that sequence. A participant
whose target stream has not reached it waits until the request's deadline, and then abstains.

- **This is stronger than Canton's code.** Canton's validators use their own local target snapshot
  and only record the lag from the submitter's timestamp (`UnassignmentValidation.scala:278-290`),
  under two TODOs that admit the gap. Canton's docs state the stronger rule and its reason: "to
  ensure that all involved participants perform the same validations and reach the same
  conclusion" (`multi-synchronizer.rst:243-257`). This design adopts that stated rule.
- **Canton's worry about awaiting a submitter-provided timestamp** (TODO `i33545`) is bounded here
  by the request's deadline. A far-future sequence produces abstains, which a malicious submitter
  can cause anyway by naming a target it does not share.
- **The assignment is judged at its own sequence on the target**, and must still find each
  reassigning participant hosting its stakeholder there. That is Canton's `canConfirm` at the
  assignment's time (`AssignmentValidation.scala:104-109`).
- **2c can build before piece 3.** Under a static map `target_topology_seq` is always satisfied, so
  2c can carry the field from the start, and piece 3 then gives it meaning without a wire change.

## 8. What each binary loses and gains

- **Participant.** Loses `--party-map` and `--parties` in every `--domain` block. Gains
  `--topology-key`. #179's parse-time checks move: "a named block's map hosting a party that
  `--parties` omits" has nothing left to compare. "Two domains sharing a mediator name" stays.
- **Synchronizer.** Loses `--party-map` and `--member-keys`. Gains the topology keypair, which on
  the chain path is its existing Solana keypair (T6), and the admin call.
- **Demo.** Starts every domain with only its topology key, then orders the members and hostings
  through `cargo xtask topology` before the first command. The narration shows one topology
  transaction per line, which is also the first time the demo shows a network being assembled.

## 9. Branches

- **3-1, the library.** The mappings, the history and the fold, the hash and signature, the
  checks, the participant store's topology nodes. Every existing caller moves to
  `Topology::from_pairs` at genesis, so nothing observable changes.
- **3-2, the binaries.** The flags, the admin call, the chain reader's and the relay's member
  lists, T8's batch field, T9's read from 0, the demo.

## 10. Tests the plan should carry

- **The fold, per check in section 4**, with a sabotage row each for the serial boundary (accept
  `serial == active + 2`) and the broadcast rule.
- **A round trip of every mapping and op through the wire**, with a fixture whose every value
  differs from its default, per this repository's measurement discipline.
- **A hosting added mid-stream**: a request before it is rejected, one after it commits.
- **A member removed while hosting** is refused, and the refusal names the party.
- **A chain batch over a stale `h`** is accepted, and one whose `h` is not below its sequence is
  refused.
- **A restarted participant** rebuilds the same state from its store.
- **A replayed transaction from another domain** fails the signature, because the domain is signed.

## 11. Accepted gaps

- **The topology key is one key.** Losing it freezes a domain's topology, and leaking it lets
  anyone rewrite it. Piece 5's keys are the remedy.
- **No permissions, thresholds or multi-hosting.** 3d's one-host assumption holds.
- **No party migration.** T5 refuses what would need it.
- **Topology history is never pruned**, which Canton's sequencer does not do either
  (`pruning.rst:155-161`).
- **The synchronizer's read from 0 grows with the chain's history.** At this repository's scale it
  is seconds. A persisted snapshot is the fix if it ever matters.
