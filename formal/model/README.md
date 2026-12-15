# The Quint model of the confirmation protocol

This folder holds a model of alt-canton's confirmation protocol, written in
[Quint](https://quint-lang.org), and the configurations a model checker runs it in. Issue
[#477](https://github.com/gyorgybalazsi/alt-canton/issues/477) asked for it, and the book's
[What the model checks](../../docs/book/src/theory/protocol-model.md) says, for a reader of the
book, what it checks and what that is worth. This file is for whoever runs or changes the model.

This is stage M1: one domain, an honest submitter, parties hosted on one participant each, the
participants' in-flight locks, the mediator's deadline and backstop, the verdict and its apply,
and settled roots. Multi-host thresholds, dishonest participants and submitters, order-time locks
and restarts come in later stages.

- `confirm.qnt` is the protocol: its state, its actions and its properties.
- `configs.qnt` holds the configurations, one module each, and the sabotage rows.
- `package.json` and `bun.lock` pin Quint 0.35.0. Install it with Bun, never npm.

## Running it

```sh
just model          # the CI set, about eight minutes on four cores
just model full     # adds the rows that take minutes each, about forty minutes in all
```

The recipe runs `bun install --frozen-lockfile` here, then each row of its table, and fails when a
row comes out other than expected. It needs `bun` and Java 17 or newer. On first use Quint
downloads the checkers it drives into `~/.quint`. One check by hand:

```sh
cd formal/model
bun --bun x quint verify configs.qnt --backend=tlc --main=agree --invariant=Safety
bun --bun x quint verify configs.qnt --backend=tlc --main=spend --temporal=EveryRequestSettles
bun --bun x quint run configs.qnt --main=spend3 --invariant=Safety --max-samples=20000 --max-steps=40
```

`quint verify --backend=tlc` visits every reachable state of the configuration and either finds no
violation or prints the shortest trace to one. `quint run` follows random behaviours; it proves
nothing, but it reaches configurations too big to enumerate. Run one `verify` at a time: each
starts a server on port 8822, and a second one fails to bind it.

## The properties

Each property checks one promise of the book's
[What the protocol guarantees](../../docs/book/src/theory/protocol-guarantees.md).

| # | Name in `confirm.qnt` | Kind | What it says |
|---|---|---|---|
| P1 | `NoDoubleSpend` | invariant | No participant writes two requests that consume the same contract it holds. |
| P2 | `Agreement` | invariant | A participant that has read an approving verdict addressed to it wrote every view of that request it received, or discarded it with a warning. Writing nothing in silence is the violation. |
| P3 | `Validity` | invariant | An approving verdict exists only if every confirmer of every view approved in a response ordered no later than the deadline, and a participant writes only under an approving verdict. |
| P4 | `OneOutcome` | invariant | Every verdict and settlement notice ordered for one root carries the same outcome. |
| P5 | `LocksReleased` | invariant | A participant holds a lock only for a pending request, and a request stays pending only until the first verdict or notice for it after its request. It catches a lock held too long, not one released too early; P1 catches that. |
| P7 | `EveryRequestSettles` | liveness | Under weak fairness of every action but submitting and ticking: every request the mediator opened gets a verdict ordered, and every participant eventually holds no lock and no pending request. The first half holds by the backstop alone, which may fire at any time; the second half is the one a sabotage row breaks. |
| P8 | `LocalSoundness` | invariant | A participant writes only views its own checks passed. |

`Safety` is P1 to P5 and P8 together. P6, about order-time locks, comes with stage M3.

## The configurations

Every configuration has two participants, `p1` and `p2`. A party is named by the one participant
that hosts it.

| Module | What it holds | Checked | States | Time |
|---|---|---|---|---|
| `spend` | Two requests spend contract `c`; `p1` hosts its signatory, `p2` an observer; record time runs to tick 1, the timeout is 0 ticks, and `p2` may fail a view it observes for a local reason. | `Safety`, P7 | 136,784 | 18 s, 33 s |
| `spend3` | `spend` with a third request, spending `d`, whose signatory `p2` hosts. | `Safety` (full set), simulation (CI) | 18,131,249 | 7.8 min; 26 s simulated |
| `replay` | One request spending `c`, ordered at most twice. | `Safety`, P7 | 2,273 | 15 s, 14 s |
| `agree` | One request with two views, each confirmed by the other participant, ordered at most twice; record time runs to tick 2, the timeout is 1 tick, local failures allowed. | `Safety`, P7 (full set) | 5,163,068 | 1.6 min, 10 min |
| `agree_e5` | `agree` with the mediator's ordering tasks finishing in any order, as they do in the code. | must violate P2 | | 23 s |

Times are wall-clock on a four-core cloud machine, Quint's own start-up included (about ten
seconds a row).

## Expected failures

`replay` and `agree`, the configurations with a replay, set `OrderInSequence`: the mediator's
verdicts reach the sequencer in the order it decided them. **The code does not promise that**, and
`agree_e5` shows what follows. `spend` and `spend3` have no replay and leave the order free.

- **E5, a replay's notice overtakes its verdict
  ([#496](https://github.com/gyorgybalazsi/alt-canton/issues/496)).** Found by this model. A root
  is settled as approved, and before its verdict is ordered, a replay of its tree is read; the
  mediator orders the replay's settlement notice in a task of its own, and that task can finish
  first. Every participant reads the notice, drops its pending request and writes nothing, and the
  approving verdict that follows finds nothing pending. The approved transaction is written
  nowhere. The model leaves order-time locks out, so in the code the replay must be one the
  sequencer admits while the original holds its locks: one declaring no overlapping nullifiers,
  which any member holding the request's bytes can send, or a retry of a transaction that consumes
  nothing. Shortest trace: 13 steps. When #496 is fixed, `OrderInSequence` goes, and
  `agree_e5` becomes an ordinary passing configuration.

The design's E1 to E4 need dishonest submitters, restarts, order-time locks or several hosts per
party, so they belong to stages M2 and M3: E1 is [#484](https://github.com/gyorgybalazsi/alt-canton/issues/484),
E2 [#494](https://github.com/gyorgybalazsi/alt-canton/issues/494), E3
[#495](https://github.com/gyorgybalazsi/alt-canton/issues/495), E4
[#493](https://github.com/gyorgybalazsi/alt-canton/issues/493).

## A model that cannot fail proves nothing

Each sabotage switch breaks one rule on purpose. A row passes when the property it names fails,
so a switch that stops mattering fails the recipe. Trace lengths are the shortest the checker
found.

| Sabotage (module) | Breaks | Shortest trace |
|---|---|---|
| The mediator approves once any confirmer approved (`agree_sabAnyApprove`) | P3 | 5 steps |
| The mediator counts a response ordered past the deadline (`spend_sabLateCount`, `agree_sabLateCount`) | P3 | 6, 9 steps |
| A participant takes and checks no locks, step 7's check 8 (`spend_sabNoCheck8`) | P1 | 12 steps |
| A participant writes the views its checks failed (`spend_sabWriteFailed`, `agree_sabWriteFailed`) | P8 | 8, 9 steps |
| A participant drops all its locks on any verdict (`spend3_sabReleaseAny`) | P1 | 19 steps |
| A replay of a rejected root draws an approving notice (`agree_sabReplayFlip`) | P4 | 7 steps |
| A participant reads a batch's settlement notice before its own verdict, so the notice takes its pending request (`agree_sabNoticeFirst`) | P2 | 8 steps |
| A participant ignores a settlement notice (`replay_sabIgnoreNotice`; `agree_sabIgnoreNotice` in the full set) | P5 and P7 | 12 and 19 steps; 16 and 23 |
| The deadline fires at its tick, not strictly past it (`spend_sabDeadlineEq`; `agree_sabDeadlineEq` in the full set) | predicted to break nothing, and breaks nothing | |

The last row is predicted green: firing at the deadline only turns a late approve into a
reject, which no property forbids. The rule that a response stamped exactly at the deadline
still counts, Canton's, is therefore not something the model can see. A switch has effect only
where its configuration can reach the rule: `spend3` exists because releasing every lock on any
verdict needs a third request's verdict to arrive while the first still holds its lock.

## What the model leaves out

Each of these is an assumption of every result above.

- **Content.** A request is an id with its views, and a view a set of consumed contracts, its
  recipients and its confirmers. No hashing, signature, Merkle tree, payload or interpreter. The
  model takes for granted that one root names one content and that nobody forges a signature.
- **Step 7's checks**, reduced to their outcome: a consumed contract the participant holds must
  be active and unlocked by another request, and a view the participant receives but does not
  confirm may fail for a local reason (a package it lacks). A confirmer's failure is a reject,
  which conflicts already give.
- **Honest parties.** The submitter sends every view and the tree; participants, the sequencer
  and the mediator follow the protocol. Dishonest participants and submitters come in M2.
- **One host per party**, at threshold 1. Multi-host thresholds and the overrule rule come in M2.
- **No crashes or restarts**, and no lost subscriber. They come in M3, with order-time locks.
- **Settled roots are kept for ever.** The window and the caps that end the code's guarantee come
  in M3.
- **One domain, a fixed topology**, no reassignment, router, Solana relay, ledger time, command
  deduplication, pruning or ACS commitments.
- **Record time in ticks.** Only comparisons with the deadline matter, so a tick is "the next
  moment a deadline could fire". The wall-clock backstop may fire at any moment after the
  mediator opened the request.

## Where the model and the code differ

Besides what it leaves out, three places where the model does something the code does not:

- **A participant's responses are ordered in the order it read the requests.** The code hands
  each response to a task of its own (`run.rs`, `respond`), so two can be ordered the other way
  round. A refusal of a replayed root can then overtake the participant's own approve and reject an
  honest transaction ([#497](https://github.com/gyorgybalazsi/alt-canton/issues/497), found by the
  review of this stage). The model cannot produce that trace yet.
- **No order-time locks**, so a replay is always admitted (see E5). Piece 4's locks refuse an
  honest retry that declares the original's nullifiers; they arrive with stage M3.
- **A tree arriving in the very item that times its root out** draws a second reject in the model,
  where the code still finds the root live and ignores the tree (`settle_finished` runs after
  `handle_payload`). It only adds a reject, which no property forbids.

Two shortcuts keep the state space small without changing what the properties can see. A
participant passes over the items it would read and ignore (responses, and requests with no view
for it) in the same step as the next item it acts on. And the mediator's settled verdicts wait in
an outbox until an `MOrder` step orders them, which is the code's ordering task.

## Keeping the model in step with the code

**A pull request that changes a file in the right-hand column changes the model in the same pull
request, or says in its body why the model does not see the change** (CLAUDE.md). The model's
actions are named after the Rust they stand for:

| Model | Rust |
|---|---|
| `Submit` | `altcanton-participant::submission`, the request the router orders |
| `Tick` | the sequencer's record time (`altcanton-sync::sequencer`, `stamp`) |
| `ReadRequest` | `altcanton-participant::apply::ApplyState::on_envelope`, `confirm::validate_envelope_with_results`, `altcanton-validation::locks::LockRegistry` (`take`, check 8) |
| `ReadVerdict` | `ApplyState::on_verdict`, `on_settlement_notice`, and their callers in `altcanton-participant::run` |
| `MRead`, `onTree` | `altcanton-sync::mediator::run_from`, `handle_payload` (the live and settled checks), `Aggregator::start` |
| `onResponse` | `Aggregator::on_response`, `Vote::count` |
| `timeouts` | `Aggregator::on_record_time`, `record_deadline` |
| `MBackstop` | `Aggregator::on_clock` |
| `decide` | `settle_finished`, `submit_addressed_verdict`, `send_verdict` (which records the root in `Settled` before ordering) |
| `MOrder` | `mediator::order`, one ordering task of the `in_flight` set |

## Checking the code against the model

The checker proves the design; it never runs the Rust. `just model-conformance` (issue #499,
CI's `model conformance` job, not required) closes part of that gap with
[quint-connect](https://github.com/quint-co/quint-connect): Quint generates 300 random traces of
`agree` and of `spend3`, and `altcanton-sync`'s `tests/model_conformance.rs` replays every step
of each. The driver replays the model's network itself (the ordered log, what a participant reads
next, the settled roots and the ordering tasks), and runs the real code for the two cores below it:

- the mediator's `Aggregator` and `Vote`, for every tree, response, record-time deadline and
  backstop;
- each participant's `LockRegistry`, with check 4 (`check_view_consistency`) and check 8
  (`check_view_conflict`) over a store fake.

After every step, each open aggregation's awaited confirmers and addressees (from
`Aggregator::recipients`), the settled roots, and each participant's locks and pending roots must
equal the model's. The settled roots and each pending root's passed and failed views are the
driver's record, built from what the code answered (the verdict's approve bit, each check's
result). A divergence fails and prints the seed; `QUINT_SEED=<seed> QUINT_VERBOSE=1 just
model-conformance` replays it with every step and the diff of the two states (both variables are
read when quint-connect is compiled, so cargo rebuilds it).

**Only those two cores run.** The participant's apply path (`ApplyState::on_envelope`,
`on_verdict`, `on_settlement_notice`: the duplicate refusal, which views lock, when locks are
released) is replayed as the model describes it, as is the mediator's handling of replays and its
ordering tasks, so a bug there does not redden these tests. Only honest, signed responses are sent,
so `on_response`'s refusals (a bad signature, another root, an unknown view, an unhosted party)
are never reached. `agree` covers the record-time deadline and replays; `spend3` has neither
(its record time stays at 0 and each request is ordered once) and covers locks across three
requests, with a confirmation timeout of 0, which the binary would refuse.

The replay is random, so it is evidence, not a proof. It needs `quint` on PATH; `bin/quint` runs
the Bun install's, and the recipe puts it first. The test repeats the two configurations, so a
change to `agree` or `spend3` in `configs.qnt` changes them there too, and a new configuration
needs an alias for its variable names (`<module>::confirm::parts`).

| Sabotage in the code | Reddens |
|---|---|
| `LockRegistry::release` keeps the contracts locked | both |
| `Aggregator::on_record_time` fires at the deadline, not strictly past it | both |
| `Aggregator::on_clock` fires strictly past the backstop | both |
| `LockRegistry::is_pending` always answers no, so a replay locks again | both |
| `on_response` approves once any view's awaited set is empty | `agree` |
| check 8 ignores its own root's locks (`other != root` dropped) | neither: a root already pending is refused by the duplicate guard before check 8 runs |
| `on_response`'s duplicate guard is dropped | neither: at threshold 1 with one host per party, a host's first vote settles its party, and a settled party counts nothing more; the multi-host stage reaches it |

## Writing a configuration

Add a module to `configs.qnt` that imports `confirm` with every constant, as the others do. Size
it with `quint verify` before adding it to the recipe: states grow fast with each request, each
replay and each tick, and a configuration that does not finish in a few minutes belongs in
`full`, or in a `quint run` row.
