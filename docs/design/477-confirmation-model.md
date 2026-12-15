# A Quint model of the confirmation protocol (issue #477)

Part of #477. Follows the Kani proofs of #474 (PR 478).

**Background, in the book.** [What the protocol guarantees](../book/src/theory/protocol-guarantees.md) states the promises this
model checks, the assumptions behind them, and how each compares with Canton's.
[Life of a transaction](../book/src/architecture/transaction-lifecycle.md) walks through the protocol step by step: what a recipient checks
(step 7), the mediator's verdict (steps 9 and 10), and the audit and apply (step 11).
"Piece 4" is [order-time conflicts](../book/src/pieces/order-time-conflicts.md) and "piece 6"
[multi-host parties](../book/src/pieces/multi-host-parties.md); their rule names (N1 to N15,
H1 to H10) are the ones the code comments use.

**Status:** design merged 2026-12-14 with Q1 to Q7 as recommended. Stages M1 and M2 are built in `formal/model/`; its README holds the configurations, results and sabotage rows, and the book's [What the model checks](../book/src/theory/protocol-model.md) says what it covers. E2 is #494, E3 #495; M1 found E5, #496; M2 reproduces E1 (#484) and E4 (#493).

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
the others. [What the protocol guarantees](../book/src/theory/protocol-guarantees.md) states the promises (every honest participant
applies an approved transaction whole, and no contract is spent twice), and records that they are
argued on paper, not proved.

**A model checker enumerates them.** A Quint model describes the protocol as a state machine: a
set of variables and the actions that may change them, any of which may happen next. Quint's
model checker visits every reachable state of a small configuration (two participants, two requests,
a few ticks of record time) and checks each property in each one. When a property fails it
prints the shortest sequence of steps that breaks it. That trace is the value: a concrete
interleaving, in protocol terms, that nobody has to imagine first.

**Writing this design already found two such interleavings**, by reading the code against the
properties below, before any model exists (section 3, "expected failures" E2 and E3). The model's
first job is to confirm or refute them with a trace.

**What it costs.** The model is a second description of the protocol, an estimated 400 to 600
lines of Quint, that has to stay in step with the Rust. Section 9 says how. It proves nothing
about the Rust itself: a model that is right while the code is wrong passes. It finds design
bugs, and it pins down what the design promises, precisely enough that a test can be written for
each promise.

## 2. What the model is for

**The model checks that the confirmation protocol keeps its promises in every possible order of
events, on a small network, and shows a concrete run wherever it does not.**

- **The promises** are the book's [two guarantees](../book/src/theory/protocol-guarantees.md#the-two-guarantees) (an honest participant stores only views it checked
  itself; an approved transaction is applied whole by every honest participant) and Canton's
  protocol properties other than privacy (section 3).
- **The confirmation protocol** is the round [Life of a transaction](../book/src/architecture/transaction-lifecycle.md) describes: a participant submits a
  request, the recipients check their views and vote, the mediator collects the votes and sends a
  verdict, and the participants apply it.
- **Two later additions are in the model too**, because they change who waits for what. Piece 4's
  order-time locks: when a request is ordered, its input contracts are locked at once, so a
  second request spending the same contract is refused before anyone votes. Piece 6's multi-host
  thresholds: a party hosted on several participants counts as approving only when enough of its
  hosts approve (for example 2 of 3).
- **Every possible order of events** means every interleaving the model allows: which message
  arrives first, which participant restarts when, which deadline fires before which vote. A test
  pins one such order; the checker tries them all.
- **A small network** is a configuration such as 2 participants and 2 requests (section 7 gives
  the sizes). It checks those sizes completely and says nothing about larger ones.
- **A concrete run** is the trace the checker prints when a promise breaks: the exact sequence of
  steps that leads there, which then becomes a test against the Rust code.

## 3. The properties

Canton's protocol specification lists five guarantees a synchronizer gives: sub-transaction
privacy, integrity, consistency, finality and liveness ([Canton protocol specification, "Key
Properties"](https://docs.canton.network/overview/reference/canton-protocol-specification#key-properties),
read 2026-12-13).

**Privacy is out of the model's scope.** Privacy means each participant sees only the parts of a
transaction it is entitled to. The model holds no transaction content: a transaction is an id
with its input contracts, and the model tracks only who sent which message, who locked what, who
voted how and what was applied. Nothing in it says what data a participant learns, so it cannot
state a privacy property, let alone check one. The view hashes, the projection and their tests
cover privacy instead.

**The other four are checked as the book states them.** [What the protocol guarantees](../book/src/theory/protocol-guarantees.md)
gives alt-canton's version of each, and its two guarantees: *local soundness* (an honest
participant stores only views it checked itself) and *global agreement* (when the mediator
approves, every honest participant agrees on what the transaction is and writes every view it
checks to be valid). Each property below names its
Canton guarantee and the book's section it checks, and says whether it is a safety property (nothing bad ever happens: the checker checks it in every
state) or a liveness property (something good eventually happens: it checks it over infinite
behaviours, under fairness assumptions, and much more slowly).

**Words used below.** An *item* is one ordered message, named by its sequence. A *request* is an
item that carries views; a replay of a settled root is a new item with the same root. A
participant is *addressed* for a view when the mediator's `recipient_views` gives it that view at
the request's sequence. A host is *outvoted* when its party reached its threshold of approvals
although this host rejected.

| # | Property | Kind | Canton / book | In words |
|---|---|---|---|---|
| P1 | **NoDoubleSpend** | safety | Consistency; [consistency](../book/src/theory/protocol-guarantees.md#consistency) | No honest participant applies two committed requests that consume the same contract. |
| P2 | **Agreement** | safety | Finality ("no forks"); [global agreement](../book/src/theory/protocol-guarantees.md#global-agreement) | For each approved request and each view, every honest participant addressed for that view that read the request either applies the view, or stops, or records why not as one of the named, warned outcomes: it was outvoted on a failure other than authorization (expected failure E4, #493), or the verdict omitted the view (`audit_verdict`'s omitted branch). Silently writing nothing is a violation. |
| P3 | **Validity** | safety | Integrity ("commits only if all required stakeholders confirm"); unanimity, in [global agreement](../book/src/theory/protocol-guarantees.md#global-agreement) | A view is applied only under an approving verdict, and an approving verdict exists only if every confirming party of every view reached its threshold of approvals from distinct confirming hosts, each ordered at a record time no later than the deadline. |
| P4 | **OneOutcome** | safety | Finality; settled roots, in [finality](../book/src/theory/protocol-guarantees.md#finality) (#84, #165) | Every verdict and settlement notice the mediator orders for one root carries the same outcome, while the root is inside its settled-roots window, the caps have not evicted it, and the mediator has not restarted (each of the three ends the guarantee by design, and is a stated assumption). |
| P5 | **LocksReleased** | safety | Participant locks (check 8) and order-time locks (piece 4's N8, N9), in [consistency](../book/src/theory/protocol-guarantees.md#consistency) | Per participant and per request item: after a participant reads the verdict or settlement notice answering item *s*, it holds no lock for *s*. Order-time half: a nullifier is held only by an item whose verdict has not been ordered, or whose take is not yet past `D`. |
| P6 | **TakeoverIsSafe** | safety | piece 4, N8, N9 | Once any of a request's order-time locks has been taken over, no approve for that request is ordered: its release is stale, and the approve becomes a timeout reject. |
| P7 | **EveryRequestSettles** | liveness | Liveness, by analogy: Canton's is about BFT ordering nodes (fewer than a third faulty); here it assumes an honest, live mediator and sequencer | Every ordered request whose tree reaches the mediator eventually gets a verdict, every participant lock it took is eventually released, and every nullifier is eventually released or expires. |
| P8 | **LocalSoundness** | safety | [Local soundness](../book/src/theory/protocol-guarantees.md#local-soundness) | An honest participant applies only views its own checks passed, or that an approve overrules under piece 6's H9 (root authorization and grounding only). |

**P2 and P3 carry global agreement's hypothesis.** They hold only if every view has at least one
confirming party whose hosts can carry its threshold honestly. The model takes it as a
configuration choice: a run where Byzantine hosts can reach a party's threshold on their own is
expected to break P2, and that failure is the check that the model can see the hypothesis.

**Expected failures.** Reading the code against these properties gives four behaviours that
the correct protocol, as built, produces and that break a property. The model should reproduce
each as a trace; the configuration then excludes it by name, so the rest stays checked.

- **E1, the tree-less request (#484).** A request whose informee tree never reaches the
  mediator leaves each recipient's participant locks held until a later tree for that root
  arrives or the participant restarts. N15's release-only item frees the order-time nullifiers
  only: it has no envelopes, so no participant reads it, and `LockRegistry::release` is called
  only from `on_verdict` and `on_settlement_notice`. Breaks P7's lock half.
- **E2, a restart between request and verdict (new, to confirm).** A participant that restarts
  after reading a request loses its `Pending` (in memory). If nothing was ordered while it was
  down there is no gap to stop on (gRPC), and a chain domain resumes from its cursor anyway. When
  the verdict arrives, `on_verdict` finds nothing pending and `run.rs` logs "verdict for a request
  this node did not answer" at debug and moves on. The node silently never writes a committed
  transaction, and its store then holds a contract as active that the others archived, so it can
  later approve a second spend of it. Breaks P2, possibly P1.
- **E3, a replay during a stale release (new, to confirm).** `send_verdict` records the root as
  approved before ordering. If the release is stale, the order falls back to a timeout reject,
  and the root is re-recorded as rejected only when the task is joined. A replayed tree read in
  between draws an approve settlement notice for a root whose outcome was a reject. No store
  diverges (a participant releases its locks on the notice and writes nothing it lacks), but the
  waiting client is told the wrong outcome. Breaks P4.
- **E4, an outvoted host discards a view it rejected on activeness (#493).** A host whose store
  has drifted (an input already archived there, or never created) rejects, is outvoted, and
  discards the view, where Canton's writes it. A temporary gap with Canton, in the book's
  [integrity](../book/src/theory/protocol-guarantees.md#integrity). Allowed by P2 as a warned
  outcome until #493 is built; then P2 drops that exception.

## 4. What the model includes

**The actors.**

- **Submitter.** Sends a request: a root hash, its views (each a set of confirming parties and
  a set of input contracts it consumes), whether the informee tree goes to the mediator, and the
  nullifiers it declares. An honest submitter declares what the views consume; a dishonest one
  may declare less, omit the tree (and send it later), or resubmit a settled root.
- **Sequencer.** One total order of items, each stamped with a non-decreasing record time. It
  admits or refuses each item under `OrderLocks::admit`'s rules (release, then take, takeover
  strictly past `D`, only the mediator releases), and delivers every admitted item to every
  member that is subscribed, in order. It may drop a subscriber whose channel fills, which
  is the model's message loss: the subscriber sees a gap and stops.
- **Participants.** Each hosts some parties, with a confirming permission or not. On a request
  it runs an abstract check per view (passes, fails overrulably, fails blocking: section 5), takes
  locks for the tops it would write, refusing a view whose contract another pending request
  locks (check 8; a contract already archived fails the consistency check instead), answers for
  the confirming parties it hosts, and on the verdict audits it, applies the passing views,
  archives what they consume, and releases its locks. A participant may **crash and restart**,
  losing its pending state and locks (they live in memory), and resumes either live (gRPC, stopping on
  a gap in sequences) or from its cursor (chain), as Q3 decides.
- **Mediator.** Opens an aggregation when it reads a tree, counts each confirming party's votes
  against its threshold (`Vote::count`: approve at `threshold` approvals, reject at `threshold`
  rejections or once approval is unreachable), settles on the party votes, and times out strictly
  past the request's record time plus the confirmation timeout. It sees record time only through
  the items it reads, never a global clock. Its wall-clock backstop may fire at any time after it
  read the tree, because nothing ties the backstop to the record-time deadline. It orders the
  verdict and the release as one item; on a stale release, an approve becomes a timeout reject
  and a reject goes out again without the release. It orders a release-only item for an orphan
  (N15) and replays a settled root's outcome. In M3 it may **crash and restart** (N14, #165's
  read-back), settling no request that was in flight.
- **Byzantine participants.** A configured subset may answer anything, for any party they host,
  at any time after the request is ordered, and may skip the verdict.

The mediator and sequencer are honest. A Byzantine mediator is out of scope (Q4), so the
participants' verdict audit is modelled but its checks against a forged verdict are not
exercised.

**The protocol rules it checks**, by the steps of [Life of a transaction](../book/src/architecture/transaction-lifecycle.md): the twelve
steps, step 7's check 8 (locks) and the check that no contract is spent twice across a
participant's top views, steps 9 and 10's aggregation, deadline and settled roots, step 11's apply
path and audit, piece 4's N3 to N15, piece 6's thresholds (H4) and the overrule rule (H9, H10).

## 5. What the model leaves out, and why

| Left out | Why it is safe to leave out | Who covers it |
|---|---|---|
| Hashing, signatures, view content, the Merkle tree | The model takes binding ([global agreement](../book/src/theory/protocol-guarantees.md#global-agreement)) as given: one root names one content, and nobody forges a signature. | Kani (#474, #476), tests |
| The interpreter and the step 7 checks' logic | Each check is reduced to its outcome per participant and view (pass, overrulable fail, blocking fail), chosen nondeterministically for a dishonest submitter and fixed by the store for an honest one. | Unit tests, Kani |
| Topology changes during a request | Topology is fixed per run. A change mid-request is a model of its own. | Later stage (section 10) |
| Reassignment, the router, multiple domains | One domain only. A reassignment is a second protocol on the same machinery; it is worth its own model once this one works. | Later stage |
| The Solana relay's batches and receipts | The relay implements the same `Orderer` as the gRPC sequencer; the model checks the order's rules, not its transport. Only the chain's resume-from-cursor delivery is modelled, if Q3 says so. | `chain_resume.rs`, the Solana groups |
| A Byzantine mediator or sequencer | [What the protocol guarantees](../book/src/theory/protocol-guarantees.md#who-we-trust) assumes both honest. | The audit's unit tests |
| Ledger time, dedup, pruning, ACS commitments | Not part of the confirmation round's safety. | Their own tests |

**Every left-out part is an assumption of the model's result**, and the model's README (in the
build) lists them again beside the properties, so a reader does not take "no error found"
for more than it is.

## 6. The tool

**Quint.** The model is written in Quint. `quint verify --backend=tlc` checks every reachable
state of a configuration; `quint run` follows random long behaviours of configurations too big
to enumerate, which proves nothing and finds deep bugs in seconds. Its traces print in Quint's
own syntax. The build pins Quint's version and the versions of the tools it downloads on first
use, and CI caches them.

**Quint is installed and run with Bun, never npm**, locally and in CI (György, 2026-12-14): a
`package.json` beside the model pins `@informalsystems/quint`, `bun install` installs it, and the
`just` recipe runs it as `bun --bun x quint ...`. Quint 0.35.0 runs under Bun 1.4.4 on the Bun
runtime, simulator and exhaustive check both.

## 7. How big a model can be checked

**Measured.** A sizing model with one contract, 2 participants, 2 requests, a timeout of 2
ticks, 4 ticks of record time and a message log of at most 10 entries has **45,953,485 distinct
states** at depth 33, and its exhaustive check took **8 min 02 s** on a 4-core cloud machine.
That is about the smallest configuration that says anything, and it is already at the edge of a
CI job. The design keeps the state space small on purpose, by these means:

- **Symmetry.** Participants with the same role, and requests with the same shape, are
  interchangeable. Symmetry reduction cuts the space by up to the number of permutations
  (2 for two participants, 6 for three). Symmetry is unsound for liveness checking, so the
  liveness configurations run without it, smaller.
- **Messages as a set per receiver, not one global log.** A single log grows with every
  answer, and every prefix of it is a distinct state. The build keeps the order where it matters
  (each member reads items in sequence) but drops what nobody reads again.
- **Abstract record time.** Only comparisons with deadlines and `D` matter, so a tick is "the
  next deadline that could change something", not a millisecond.
- **One property family per configuration.** NoDoubleSpend needs two requests on one contract;
  Agreement needs two participants and one request; thresholds need three hosts for one party.
  No configuration needs all of them at once.
- **Simulation as a bug hunt.** `quint run` follows random long behaviours of configurations
  too big to enumerate (three participants, four requests, crashes). It proves nothing, and finds
  deep bugs cheaply.

**The CI budget is a goal, measured in M1.** The aim is that CI's configurations finish in under
10 minutes on a GitHub runner. If the exhaustive ones cannot, CI runs the smaller ones plus
`quint run` with a fixed seed and depth, and the full exhaustive run becomes a `just` recipe run
by hand before a protocol PR merges. M1's PR reports the measured times either way.

## 8. A model that cannot fail proves nothing

The repository's measurement discipline applies to the model as it does to the tests: **every
property gets a sabotage run that breaks it**, recorded in the model's README with the trace
length the checker printed. The planned rows:

| Sabotage | Expected |
|---|---|
| The mediator approves a party on its first host's approve, ignoring the threshold | breaks P3 |
| The mediator counts a response ordered past the deadline | breaks P3 |
| A participant skips check 8 (takes no locks) | breaks P1 |
| A participant writes a top that failed a blocking check under an approve | breaks P8 |
| A participant releases its locks on any verdict, not only the one answering its item | breaks P5 or P1 |
| On a stale release, the mediator orders the approve anyway | breaks P6 |
| On a stale release, the mediator orders nothing | breaks P7 |
| A replay of a rejected root draws an approve settlement notice | breaks P4 |
| Byzantine hosts reach a party's threshold on their own (the hypothesis broken on purpose) | breaks P2 |
| The mediator settles at the deadline rather than strictly past it | predicted green: it only turns a late approve into a reject, which no property forbids |
| `OrderLocks` admits a takeover at `D` rather than strictly past it | predicted green: N8's `intact` flag still turns the approve into a reject |

A predicted-green row claims that a rule is redundant or invisible to the model, as
`Numeric::checked_add`'s did in #474; running it settles the claim. A row predicted red that
stays green is a finding: either the rule is redundant, or the model cannot see it.

## 9. Keeping the model in step with the code

**The model's actions are named after the Rust handlers**, and the model's README holds this
table, which a reviewer of a protocol change reads:

| Model action | Rust |
|---|---|
| `Submit` | `altcanton-participant::submission`, the request the router orders |
| `Order` (stamp, admit, release, takeover) | `altcanton-sync::sequencer` (record time), `altcanton-sync::order_locks::OrderLocks::admit`; the Solana program applies the same rules |
| `ReadRequest` (check, lock, answer) | `altcanton-participant::apply::ApplyState::on_envelope`, `confirm::validate_envelope_with_results`, `altcanton-validation::locks::LockRegistry::take` and `check_view_conflict` |
| `MediatorOpen` | `altcanton-sync::mediator::check_tree`, `Aggregator::start` |
| `MediatorCount` | `Aggregator::on_response`, `Vote::count` |
| `MediatorTimeout` | `Aggregator::on_record_time`, `on_clock` (backstop), `record_deadline` |
| `MediatorVerdict` | `settle_finished`, `send_verdict`, `submit_addressed_verdict`, `addressed_batch` (verdict, release and settlement notice in one item); `submit_verdict` for a tree `check_tree` refuses |
| `StaleRelease` | `mediator::order`'s `OrderError::StaleRelease` arm |
| `ReleaseOrphan` | the mediator's `Releases::orphan`, `expired`, `send_release` (N15) |
| `Replay` | `handle_payload`'s `settled.get` match; after a restart, `recall` (#165) |
| `ReadVerdict` | `ApplyState::on_verdict`, `audit_verdict`, `confirm::overrulable` |
| `ReadSettlementNotice` | `ApplyState::on_settlement_notice` |
| `Crash`, `Restart` | the process restart; `altcanton-view::pipeline::check_watermark` (stop on a gap) |

**A rule in CLAUDE.md**, added by the build: a PR that changes one of the files in the right-hand
column changes the model in the same PR, or says in its body why the model does not see the
change. The independent reviewer's checklist gains the same question. This is the same
discipline as the book's "change it in the PR that changes the behaviour".

**What this does not catch** is a code change that nobody recognises as a protocol change. Two
ways to narrow that are possible later and not proposed now: trace validation (log the
handlers' events in a test run and check the log is a behaviour of the model), and a CI check that fails when a listed file changes without the model (Q5).

## 10. Stages

Each stage is one PR, with its configurations in CI and its sabotage rows run.

1. **M1, the core round.** One domain, honest submitter, single-host parties, unanimity,
   participant locks, record-time deadline and backstop, verdict and apply, settled roots.
   Properties P1, P2, P3, P4, P5 and P8, and P7 under weak fairness; no crashes yet. CI job
   `model check` (not required), `just model` recipe, README with the assumptions and the mapping
   table, CLAUDE.md rule, a book section "What the model checks" beside "What the proofs prove".
2. **M2, adversaries and thresholds.** Byzantine hosts, piece 6's thresholds and overrule rule,
   a dishonest submitter (omitted tree, a late tree, under-declared nullifiers, replayed root).
   Reproduces E1 and E4.
3. **M3, order-time locks and restarts.** `OrderLocks` with `D`, takeover, stale release, N15's
   orphan release; participant crash and restart; mediator crash and restart; a dropped
   subscriber. P6, and P7 with fairness. Reproduces E2 and E3.

Later, each its own issue if M1 to M3 pay off: reassignment and the router across two domains,
and topology change during a request.

**Size.** M1 is probably more than one day shift: the model, its configurations measured against
the CI goal, and one sabotage run per property. Each stage raises judgment calls (what a
property should say once a Byzantine host or a restart is in play), so all three suit day shifts,
not night shifts.

## 11. Canton and limits

- **Canton's guarantees are the model's property list**, from its protocol specification's "Key
  Properties" and its transaction lifecycle section on the same page (aggregation with
  per-party hosting thresholds; reject on any explicit reject or at the deadline), read
  2026-12-13. Privacy is not modelled.
- **Canton publishes no model or proof of its confirmation protocol** that this design could
  follow. This model is therefore not a port of anything; it is
  alt-canton's own reading of its protocol, and it checks alt-canton's design, which departs
  from Canton in a few places (live-only delivery, in-memory locks, no participant-side
  deadline).
- **The model checks small configurations only.** "No error in 2 participants and 2 requests"
  is evidence for every size, not proof: the small-scope hypothesis (most protocol bugs show up
  in small instances) is an observation, not a theorem.
- **The model checks the design, not the Rust.** Section 9's table and rule are the only link,
  and they rely on review.

## 12. Questions for György

Each has a recommended answer, which the build follows unless he says otherwise.

- **Q1. Where it lives.** `formal/model/` at the root, with the model, its configurations and a
  README (recommended), or under `docs/`?
- **Q2. Stages.** Build M1 first and decide on M2 and M3 after seeing what it finds
  (recommended), or approve all three now?
- **Q3. Delivery.** Model both gRPC's live-only delivery and the chain's resume from a cursor,
  since they differ on restart (recommended), or gRPC only?
- **Q4. Byzantine mediator.** Out of scope, as the book's guarantees assume an honest mediator (recommended), or
  in scope, which would exercise the participants' verdict audit?
- **Q5. Drift.** Only the CLAUDE.md rule and the reviewer's question (recommended for now), or
  also a CI check that fails when a section 9 file changes without a change under `formal/` (it
  would fire on many harmless refactors)?
- **Q6. E2 and E3.** File each as its own issue now, from the code reading, so they do not wait
  for M3 (recommended), or wait until the model reproduces them with a trace?
- **Q7. P2's named outcomes.** Treat an outvoted host's discard (E4, until #493 is built) and an
  omitted view as allowed, warned outcomes of P2, as the code does today (recommended), or as
  violations the model reports?

## 13. Acceptance criteria for the build (M1)

- [ ] M1's model in `formal/model/`, with P1, P2, P3, P4, P5 and P8 as invariants and P7 as a
      temporal property, checked by `quint verify --backend=tlc` in CI (versions pinned),
      and by `quint run` on a larger configuration, with the measured times in the PR.
- [ ] Every property has a sabotage row that the checker reports as violated, recorded with the trace
      length, and every predicted-green row is run and its result recorded.
- [ ] The README lists the assumptions (section 5), the configurations with their state counts
      and times, and the mapping table (section 9).
- [ ] CLAUDE.md carries the keep-in-step rule; the book says what the model checks and what it
      does not.
