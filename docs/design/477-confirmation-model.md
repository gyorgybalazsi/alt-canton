# A model of the confirmation protocol, checked with TLA+ (issue #477)

Part of #477. Follows the Kani proofs of #474 (PR 478).

**Status:** design, for György's decisions (section 12). Nothing here is built. The only code
written so far is a throwaway sizing spike, described in section 7, which is not committed.

## 1. Problem

**The tests and the Kani proofs check one process at a time. The protocol's promises are about
several processes at once.** A request commits on a participant only after a submitter, a
sequencer, a mediator and every confirming participant have each done their part, in an order
nobody controls. The bugs that matter here are interleavings: a verdict that arrives before a
participant has read the request, a timeout that fires while the last approve is being ordered,
a lock that a takeover frees while its first holder's verdict is still in flight, a participant
that restarts between its answer and the verdict.

**A test exercises the interleavings someone thought of.** `chain_resume.rs`, the mediator's unit
tests and the apply loop's tests each pin one or a few orders of events. Nobody has enumerated
the others, and §18's theorem, which says what the protocol guarantees, is stated and not proved
(§20, first entry).

**A model checker enumerates them.** TLA+ describes the protocol as a state machine: a set of
variables and the actions that may change them, any of which may happen next. TLC, its model
checker, visits every reachable state of a small configuration (two participants, two requests,
a few ticks of record time) and checks each property in each one. When a property fails it
prints the shortest sequence of steps that breaks it. That trace is the value: a concrete
interleaving, in protocol terms, that nobody has to imagine first.

**What it costs.** The model is a second description of the protocol, about 400 to 600 lines of
TLA+, that has to stay in step with the Rust. Section 9 says how. It proves nothing about the
Rust itself: a model that is right while the code is wrong passes. It finds design bugs, and it
pins down what the design promises, precisely enough that a test can be written for each promise.

## 2. What the model is for, in one sentence

**Check, for every interleaving of a small configuration, that §18.1's guarantees and Canton's
four protocol properties hold for 3d's confirmation protocol with piece 4's order-time locks
and piece 6's multi-host thresholds, and find the configurations where they do not.**

## 3. The properties

Canton's protocol specification lists the guarantees a synchronizer gives: integrity,
consistency, finality and liveness, besides privacy, which a model of messages and votes cannot
see (docs.canton.network, *overview/reference/canton-protocol-specification*, "Key Properties",
read 2026-12-13). §18.1 states 3d's own versions. Each property below names both, and says
whether it is a safety property (nothing bad ever happens: TLC checks it in every state) or a
liveness property (something good eventually happens: TLC checks it over infinite behaviours,
under fairness assumptions, and much more slowly).

| # | Property | Kind | Canton / §18 | In words |
|---|---|---|---|---|
| P1 | **NoDoubleSpend** | safety | Consistency; §18.1's consistency paragraph | No honest participant applies two committed requests that consume the same contract. |
| P2 | **Agreement** | safety | Integrity; §18.1 global agreement | If one honest participant applies a request, every honest participant that hosts an informee of one of its views, received the request and the verdict, and did not restart in between, applies the same views; none applies it while another rejects it. |
| P3 | **Validity** | safety | Integrity; §18.2 unanimity | A request is applied only under an approving verdict, and an approving verdict exists only if every confirming party of every view reached its threshold of approvals from distinct confirming hosts, inside the record-time deadline. So one honest rejection, where the party's other hosts cannot outvote it, keeps the request out. |
| P4 | **OneVerdict** | safety | Finality | At most one verdict per root hash takes effect. The mediator never orders an approve and a timeout reject for one request, and a replayed root (§10's settled-roots record, issue #165) gets the outcome it got the first time. |
| P5 | **LocksReleased** | safety | §11's locks, piece 4's N8, N9, N15 | Once a request's verdict, a release-only item (N15) or a takeover (N9) has been read, nobody holds a lock for it: no participant lock (`LockRegistry`) and no order-time nullifier (`OrderLocks`). |
| P6 | **TakeoverIsSafe** | safety | piece 4, N9 and N8 | After an order-time lock is taken over, the first holder's verdict is never applied as an approve: its release is stale and the mediator turns it into a timeout reject. |
| P7 | **EveryRequestSettles** | liveness | Liveness | With an honest mediator and sequencer and record time that keeps advancing, every ordered request eventually gets a verdict, and every lock it took is eventually released. |
| P8 | **LocalSoundness** | safety | §18.1 local soundness | An honest participant applies only views its own checks passed (or that an approve overrules under piece 6's H9: root authorization and grounding only). |

**P2 has a hypothesis, as §18.1 does.** It holds only if every view has at least one confirming
party whose hosts can carry its threshold honestly. The model takes it as a configuration
choice: a run with a Byzantine host that can outvote its party's honest hosts is expected to
break P2, and the design treats that failure as the check that the model can see the
hypothesis at all (section 8).

**Two outcomes are expected to fail, and the model should show them.** §20 records that a
request whose informee tree never reaches the mediator leaves every recipient's participant
locks held for ever. Piece 4's N15 releases the order-time nullifiers in that case, but the
participants' own `LockRegistry` entries have no deadline (§19's seventeenth point refused one).
So P5 should fail for a tree-less request, and P7's lock half with it. The model either confirms
that trace or shows the gap closed by something the documents do not mention. Either answer is
worth having; the model then checks P5 with that one case excluded, named in the configuration.

## 4. What the model includes

**The actors.**

- **Submitter.** Sends a request: a root hash, its views (each a set of confirming parties and
  a set of input contracts it consumes), whether the informee tree goes to the mediator, and the
  nullifiers it declares. An honest submitter declares what the views consume; a dishonest one
  may declare less, omit the tree, or resubmit a settled root.
- **Sequencer.** One total order of items, each stamped with record time, non-decreasing. It
  admits or refuses each item under `OrderLocks::admit`'s rules (release, then take, takeover
  strictly past `D`, only the mediator releases), and delivers every admitted item to every
  member that is up, in order (live-only delivery).
- **Participants.** Each hosts some parties, with a confirming permission or not. On a request
  it runs an abstract check per view (passes, fails overrulably, fails blocking: section 5),
  takes its locks on the contracts it holds that the request consumes (check 8: refuses a view
  whose contract is locked or archived), answers for the confirming parties it hosts, and on the
  verdict audits it, applies the passing views, archives what they consume, and releases its
  locks. A participant may **crash and restart**, losing its pending state and locks (§11:
  in-memory) and missing what was ordered while it was down (live-only delivery, stop on a gap).
- **Mediator.** Opens an aggregation when it reads a tree, counts each confirming party's votes
  against its threshold (`Vote::count`: approve at `threshold` approvals, reject at `threshold`
  rejections or once approval is unreachable), settles on the first reject or the last party
  approving, and times out strictly past the request's record time plus the confirmation timeout.
  It orders the verdict and the release as one item, answers a stale release with a timeout
  reject, orders a release-only item for an orphan (N15), and replays a settled root's outcome.
- **Byzantine participants.** A configured subset may answer anything, for any party they host,
  at any time after the request is ordered, and may skip the verdict.

**The protocol rules it checks**, by §: §8's steps, §9's check 8 (locks) and check 9 (one
contract spent twice across tops), §10's aggregation, deadline and settled roots, §11's apply
path and audit (the three checks on an approve), piece 4's N3 to N15, piece 6's thresholds (H4)
and the overrule rule (H9, H10).

## 5. What the model leaves out, and why

| Left out | Why it is safe to leave out | Who covers it |
|---|---|---|
| Hashing, signatures, view content, the Merkle tree | The model takes binding (§18.2 item 2) as given: one root names one content, and nobody forges a signature. | Kani (#474, #476), tests, Lochbihler's Isabelle work on authenticated trees (FMBC 2020) |
| The interpreter and the §9 checks' logic | Each check is reduced to its outcome per participant and view (pass, overrulable fail, blocking fail), chosen nondeterministically for a dishonest submitter and fixed by the store for an honest one. | Unit tests, Kani |
| Topology changes during a request | Topology is fixed per run. A change mid-request is a model of its own. | Later stage (section 10) |
| Reassignment, the router, multiple domains | One domain only. A reassignment is a second protocol on the same machinery; it is worth its own model once this one works. | Later stage |
| The Solana relay and its batches | The relay implements the same `Orderer` as the gRPC sequencer; the model checks the order's rules, not its transport. | `chain_resume.rs`, the Solana groups |
| Wall-clock time | Only record time decides (§13 since #86). The wall-clock backstop is modelled as "may fire at any time after the record-time deadline could have", which over-approximates it. | Mediator unit tests |
| Ledger time, dedup, pruning, ACS commitments | Not part of the confirmation round's safety. | Their own tests |

**Every left-out part is an assumption of the model's result**, and the model's README (in the
build) lists them again beside the properties, so a reader does not take "TLC found no error"
for more than it is.

## 6. The tool

**Recommended: plain TLA+, checked with TLC, from `tla2tools.jar` 1.7.4 pinned by version and
SHA-256.** The alternatives, and why not:

- **PlusCal** (TLA+'s pseudo-code front end) reads more like code, but the protocol is a set of
  message handlers rather than a few sequential processes, and plain TLA+ actions map one to one
  onto the Rust handlers (section 9). PlusCal also adds a translation step that a reviewer has to
  trust.
- **Apalache** (a symbolic checker for TLA+) checks some properties for larger configurations
  through an SMT solver, but needs type annotations on every variable, supports a subset of
  TLA+, and checks liveness only in limited forms. It is the next step if TLC's sizes prove too
  small, on the same spec.
- **Quint** (Informal Systems' TypeScript-like syntax over TLA+'s logic) is pleasant to write
  and has a random simulator, but it is younger, and TLC remains the reference checker.
- **Isabelle/HOL or Coq** would prove the properties for every configuration, which is the
  strongest result and what Canton's own formal work uses. It costs weeks per property and a
  specialist to maintain. It is the right tool for §18's theorem once the model has shown which
  parts of it hold; it is the wrong first step.
- **Stateright or loom** (Rust model checkers) would check the Rust directly, but only by
  running it, which means a harness around async processes, SurrealDB and gRPC. The state space
  would be the implementation's, far larger than the protocol's.

**Why 1.7.4 rather than the newer rolling build.** 1.7.4 is the last tagged release of
`tla2tools.jar` (TLC 2.19, August 2024). The 1.8.0 builds are published continuously from main;
a pin to one is a pin to a nightly. Both ran the spike here with the same results.

## 7. How big a model TLC can check, measured

**The spike** (`/tmp`, not committed) modelled one contract, a few requests that each consume
it, participants that lock and answer, a mediator with unanimity and a record-time deadline, and
a global ordered log. With 2 participants, 2 requests, a timeout of 2 ticks, 4 ticks of record
time and the log capped at 10 entries, TLC 1.7.4 with 4 workers on this cloud machine found no
error in **45,953,485 distinct states (128,949,583 generated), at depth 33, in 7 min 03 s.**
That is the smallest configuration that says anything, and it is already at the edge of a CI
job. The design has to keep the state space small on purpose:

- **Symmetry.** Participants with the same role, and requests with the same shape, are
  interchangeable. TLC's symmetry sets cut the space by up to the number of permutations
  (2 for two participants, 6 for three). Symmetry is unsound for liveness checking, so the
  liveness configurations run without it, smaller.
- **Messages as a set per receiver, not one global log.** The spike's log grows with every
  answer, and every prefix of it is a distinct state. The build keeps the order where it matters
  (each member reads items in sequence) but drops what nobody reads again.
- **Abstract record time.** Only comparisons with deadlines matter, so a tick is "the next
  deadline that could change something", not a millisecond.
- **One property family per configuration.** NoDoubleSpend needs two requests on one contract;
  Agreement needs two participants and one request; thresholds need three hosts for one party.
  No configuration needs all of them at once.
- **Simulation as a bug hunt.** `tlc -simulate` follows random long behaviours of configurations
  too big to enumerate (three participants, four requests, crashes). It proves nothing, and finds
  deep bugs cheaply.

**The CI budget.** The exhaustive configurations together finish in under 10 minutes on a GitHub
runner (4 cores), checked in the PR that adds each one, and the job fails if a configuration
grows past it. A larger run (deeper bounds, simulation for an hour) is a `just` recipe for a
local or manual run, not CI.

## 8. A model that cannot fail proves nothing

The repository's measurement discipline applies to the model as it does to the tests: **every
property gets a sabotage run that breaks it**, recorded in the model's README with the trace
length TLC printed. The planned rows:

| Sabotage | Expected to break |
|---|---|
| The mediator approves on the first approve, not the last | P3 |
| The mediator settles at the deadline, not strictly past it, while the last approve is ordered at the deadline | P4 |
| A participant skips check 8 (takes no locks) | P1 |
| A participant releases its locks on a reject without reading the verdict's root | P5 or P1 |
| `OrderLocks` admits a takeover at `D`, not strictly past it, with `D` no larger than the timeout | P6 |
| The stale release is not answered with a timeout reject | P6, P7 |
| A Byzantine host outvotes its party's honest hosts (P2's hypothesis broken on purpose) | P2 |
| A participant restarts between its answer and the verdict, without stopping on the gap | P2 |
| The audit skips check 3 (the participant's own answer) | P3 |

A row that stays green is a finding, as `Numeric::checked_add`'s was in #474: either the rule is
redundant, or the model cannot see it.

## 9. Keeping the model in step with the code

**The model's actions are named after the Rust handlers, one to one**, and the model's README
holds this table, which a reviewer of a protocol change reads:

| Model action | Rust |
|---|---|
| `Submit` | `altcanton-participant::submission`, the request the router orders |
| `Order` (admit, release, takeover) | `altcanton-sync::order_locks::OrderLocks::admit`; the Solana program applies the same rules |
| `ReadRequest` (check, lock, answer) | `altcanton-participant::apply::ApplyState::on_envelope`, `confirm::validate_envelope`, `altcanton-validation::locks::LockRegistry::take` and `check_view_conflict` |
| `MediatorOpen` | `altcanton-sync::mediator::check_tree`, `Aggregator::start` |
| `MediatorCount` | `Aggregator::on_response`, `Vote::count` |
| `MediatorTimeout` | `Aggregator::on_record_time`, `on_clock` (backstop), `record_deadline` |
| `MediatorVerdict` | `settle_finished`, `send_verdict` (verdict and release in one item) |
| `StaleRelease` | `send_verdict`'s fallback to a timeout reject |
| `ReleaseOrphan` | the mediator's `Releases::orphan`, `expired`, `send_release` (N15) |
| `Replay` | `Settled::get`, `recall` (issue #165) |
| `ReadVerdict` | `ApplyState::on_verdict`, `audit_verdict`, `confirm::overrulable` |
| `ReadSettlementNotice` | `ApplyState::on_settlement_notice` |
| `Crash`, `Restart` | the participant process's restart; `run::subscribe` (stop on a gap) |

**A rule in CLAUDE.md**, added by the build: a PR that changes one of the files in the right-hand
column changes the model in the same PR, or says in its body why the model does not see the
change. The independent reviewer's checklist gains the same question. This is the same
discipline as the book chapter's "change it in the PR that changes the behaviour".

**What this does not catch** is a code change that nobody recognises as a protocol change. Two
ways to narrow that are possible later and not proposed now: trace validation (log the
handlers' events in a test run and check the log is a behaviour of the model, which TLC
supports), and a CI check that fails when a listed file changes without the model. Section 12,
Q5, asks whether to add the second now.

## 10. Stages

Each stage is one PR, with its configurations in CI and its sabotage rows run.

1. **M1, the core round.** One domain, honest submitter, single-host parties, unanimity,
   participant locks, record-time deadline, verdict and apply. Properties P1, P2, P3, P4, P5 and
   P8; P7 without fairness on crashes. CI job `tla model` (not required), `just model` recipe,
   README with the assumptions and the mapping table, CLAUDE.md rule, book chapter section
   "What the model checks" beside "What the proofs prove".
2. **M2, adversaries and thresholds.** Byzantine hosts, piece 6's thresholds and overrule rule,
   a dishonest submitter (omitted tree, under-declared nullifiers, replayed root), settled roots.
   Confirms or refutes §20's tree-less lock gap.
3. **M3, order-time locks and restarts.** `OrderLocks` with `D`, takeover, stale release, N15's
   orphan release; participant crash and restart with live-only delivery. P6, and P7 with
   fairness.

Later, each its own issue if M1 to M3 pay off: reassignment and the router across two domains,
topology change during a request, an Isabelle proof of §18.1 for the parts the model shows hold.

**Size.** M1 is a day shift's work; M2 and M3 about a shift each. M1 is buildable at night once
this design is merged, because the properties and abstraction are fixed here; M2 and M3 likely
raise questions (what a property should say when a Byzantine host is in play) and suit a day
shift.

## 11. Canton and limits

- **Canton's guarantees are the model's property list**, from its protocol specification's
  "Key Properties" and its transaction lifecycle (aggregation with per-party hosting thresholds;
  reject on any explicit reject or at the deadline). Privacy is not modelled.
- **Canton publishes no model or proof of its confirmation protocol** that this design could
  follow. Digital Asset's published formal work is in Isabelle/HOL: authenticated data
  structures (Lochbihler, FMBC 2020) and the Daml ledger model. This model is therefore not a
  port of anything; it is alt-canton's own reading of §8 to §11, and it checks alt-canton's
  design, which departs from Canton where the 3d spec says so (live-only delivery, in-memory
  locks, no participant-side deadline).
- **The model checks small configurations only.** "No error in 2 participants and 2 requests"
  is evidence for every size, not proof: the small-scope hypothesis (most protocol bugs show up
  in small instances) is an observation, not a theorem.
- **The model checks the design, not the Rust.** Section 9's table and rule are the only link,
  and they rely on review.

## 12. Questions for György

Each has a recommended answer, which the build follows unless he says otherwise.

- **Q1. Tool.** Plain TLA+ checked by TLC, pinned to `tla2tools.jar` 1.7.4 by SHA-256
  (recommended), or PlusCal, Apalache or Quint (section 6)?
- **Q2. Where it lives.** `formal/tla/` at the root, with the model, its configurations and a
  README (recommended), or under `docs/`? The root folder leaves room for a later Isabelle
  `formal/isabelle/`.
- **Q3. CI.** A `tla model` job on every PR that changes `formal/` or a file in section 9's
  table, not required, under 10 minutes (recommended, as Kani's job is), or required, or manual
  only?
- **Q4. Stages.** Build M1 first and decide on M2 and M3 after seeing what it finds
  (recommended), or approve all three now?
- **Q5. Drift.** Only the CLAUDE.md rule and the reviewer's question (recommended for now), or
  also a CI check that fails when a section 9 file changes without a change under `formal/` (it
  would fire on many harmless refactors)?
- **Q6. The tree-less lock gap.** If M2 confirms that a request whose tree never reaches the
  mediator holds participant locks for ever, file it as its own issue (recommended), or treat
  it as already accepted under §19's seventeenth point and only document it?

## 13. Acceptance criteria for the build

- [ ] M1's model in `formal/tla/`, with P1, P2, P3, P4, P5 and P8 as invariants and P7 as a
      temporal property, checked by TLC 1.7.4 in CI under 10 minutes.
- [ ] Every property has a sabotage row that TLC reports as violated, recorded with the trace
      length.
- [ ] The README lists the assumptions (section 5), the configurations with their state counts
      and times, and the mapping table (section 9).
- [ ] CLAUDE.md carries the keep-in-step rule; the book chapter says what the model checks and
      what it does not.
