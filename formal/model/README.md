# The Quint model of the confirmation protocol

This folder holds a model of alt-canton's confirmation protocol, written in
[Quint](https://quint-lang.org), and the configurations a model checker runs it in. Issue
[#477](https://github.com/gyorgybalazsi/alt-canton/issues/477) asked for it, and the book's
[What the model checks](../../docs/book/src/theory/protocol-model.md) says, for a reader of the
book, what it checks and what that is worth. This file is for whoever runs or changes the model.

This is stages M1 and M2. M1: one domain, an honest submitter, parties hosted on one participant
each, the participants' in-flight locks, the mediator's deadline and backstop, the verdict and its
apply, and settled roots. M2 adds parties hosted on several participants with a threshold
(piece 6), the overrule rule (H9), Byzantine participants, and a submitter that orders a request
without its informee tree. Order-time locks and restarts come in stage M3.

- `confirm.qnt` is the protocol: its state, its actions and its properties.
- `commit.qnt` is the commit rule alone (issue
  [#504](https://github.com/gyorgybalazsi/alt-canton/issues/504)): the per-party threshold and the
  mediator's verdict, in the message-soup style, for every split of honest and Byzantine hosts at
  once. [The commit rule alone](#the-commit-rule-alone) describes it.
- `configs.qnt` holds the configurations, one module each, and the sabotage rows.
- `package.json` and `bun.lock` pin Quint 0.35.0. Install it with Bun, never npm.

## Running it

```sh
just model          # the CI set, about twenty-five minutes on four cores
just model full     # adds the rows that take minutes each, about an hour in all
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
| P1 | `NoDoubleSpend` | invariant | No honest participant writes two requests that consume the same contract it holds. |
| P2 | `Agreement` | invariant | An honest participant that has read an approving verdict addressed to it wrote every view of that request it received, or discarded it for a named reason: a local failure (a package it lacks), or it was outvoted on a blocking failure (E4, below). Writing nothing, in silence or for any other reason, is the violation; so is discarding a view that failed only overrulably, which H9 says to write. |
| P3 | `Validity` | invariant | An approving verdict exists only if every confirming party of every view reached its threshold of approves from distinct confirming hosts, each in a response ordered no later than the deadline; and an honest participant writes only under an approving verdict. |
| P4 | `OneOutcome` | invariant | Every verdict and settlement notice ordered for one root carries the same outcome. |
| P5 | `LocksReleased` | invariant | An honest participant holds a lock only for a pending request, and a request stays pending only until the first verdict or notice for it after its request. It catches a lock held too long, not one released too early; P1 catches that. |
| P7 | `EveryRequestSettles` | liveness | Under weak fairness of every honest action but submitting, ticking and sending a late tree (a Byzantine answer is never forced): every request the mediator opened gets a verdict ordered, and every honest participant eventually holds no lock and no pending request. The first half holds by the backstop alone, which may fire at any time; the second half is the one a sabotage row breaks. |
| P8 | `LocalSoundness` | invariant | An honest participant writes only views its own checks passed, or that failed only overrulably (root authorization or grounding, H9). |

`Safety` is P1 to P5 and P8 together, and `SafetyButAgreement` is `Safety` without P2, for
`byz`. P6, about order-time locks, comes with stage M3. `NoOutvotedDiscard`, no honest host
discarding a view of an approved request as an outvoted confirmer, is E4's witness: it is expected
to fail (below), and becomes part of P2 when #493 is built.

**P2 names one more warned outcome than the design's P2**: a local failure, such as a package the
participant lacks, on a view it does not confirm. M1 allowed it too. The design names only the
outvoted host and a view the verdict omits (which the model cannot produce: its mediator is honest
and the party maps agree).

**Every property quantifies over honest participants.** Global agreement's hypothesis is that every
view has a confirming party whose hosts can carry its threshold honestly; the configurations hold
it, except `byz`, which breaks it on purpose and must break P2.

## The configurations

The M1 configurations have two participants, `p1` and `p2`, and name each party after the one
participant that hosts it, at threshold 1. The M2 ones have three, and party `a` is hosted on
several of them with a threshold.

| Module | What it holds | Checked | States | Time |
|---|---|---|---|---|
| `spend` | Two requests spend contract `c`; `p1` hosts its signatory, `p2` an observer; record time runs to tick 1, the timeout is 0 ticks, and `p2` may fail a view it observes for a local reason. | `Safety`, P7 | 163,808 | 36 s, 89 s |
| `spend3` | `spend` with a third request, spending `d`, whose signatory `p2` hosts. | `Safety` (full set), simulation (CI) | 22,245,277 | 13.7 min; 54 s simulated |
| `replay` | One request spending `c`, ordered at most twice. | `Safety`, P7 | 2,273 | 31 s, 30 s |
| `agree` | One request with two views, each confirmed by the other participant, ordered at most twice; record time runs to tick 2, the timeout is 1 tick, local failures allowed. | `Safety`, P7 (full set) | 6,210,818 | 3.4 min, 17.3 min |
| `agree_e5` | `agree` with the mediator's ordering tasks finishing in any order, as they do in the code. | must violate P2 | | 44 s |
| `multi` | Party `a` on `p1`, `p2` and `p3` at threshold 2, with `p3` Byzantine; one request spending `c`, which all three hold, ordered at most twice; `p1` and `p2` may each fail its view overrulably. | `Safety`, P7 (full set) | 2,298,261 | 1.8 min, 6.9 min |
| `multi3` | `multi` at threshold 3 of 3, where one reject puts approval out of reach (`Vote::count`'s unreachable rule); for the conformance test. | `Safety` (full set) | 2,186,764 | 1.3 min |
| `multi2` | `multi` with two requests spending `c`, each ordered once; `p1` may fail the first overrulably, `p2` the second. | simulation | over 28 million (not finished) | 35 s simulated |
| `byz` | Party `a` on `p2` and `p3` at threshold 2, both Byzantine; `p1` holds `c` as an observer; two requests spend `c`. Global agreement's hypothesis broken on purpose. | must violate P2; `SafetyButAgreement` (full set) | 2,691,625 | 33 s; 1.8 min |
| `e4` | Party `a` on `p1`, `p2` and `p3` at threshold 2, all honest; `p3`'s store already shows `c` archived. One request spends `c`. | `Safety`; must violate `NoOutvotedDiscard` | 1,577 | 24 s, 23 s |
| `e1` | One request spending `c`, which the submitter may order without its tree and send the tree later, or never. | `Safety`; must violate P7 | 864 | 23 s each |

Stage M2 changed the state of every configuration (a participant records which views failed for a
local reason, and an aggregation how each host voted), so the M1 counts grew: `spend` from
136,784, `spend3` from 18,131,249, `agree` from 5,163,068. Times are wall-clock on a four-core cloud
machine, from the M2 run, Quint's start-up (about twenty seconds a row) included.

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
  nothing. Trace: 14 steps. When #496 is fixed, `OrderInSequence` goes, and
  `agree_e5` becomes an ordinary passing configuration.

- **E1, the tree-less request ([#484](https://github.com/gyorgybalazsi/alt-canton/issues/484)).**
  `e1`. A submitter orders a request's views without its informee tree. Each recipient checks its
  view, locks `c` and waits; the mediator never opens the request, so no verdict or notice ever
  comes, and the locks are held for ever: P7's lock half fails, in a 7-step trace. A tree sent
  later opens the request and times it out, which releases them. Safety still holds. In the code
  the order-time locks expire (N15), but `LockRegistry::release` runs only on a verdict or a
  notice, so the participants' locks stay until a restart.
- **E4, an outvoted host discards a view it rejected on activeness
  ([#493](https://github.com/gyorgybalazsi/alt-canton/issues/493)).** `e4`. `p3`'s store has
  drifted: it already shows `c` archived. It rejects, `p1` and `p2` approve, party `a` reaches its
  threshold, and `p3` discards the view where Canton's would write it: `NoOutvotedDiscard` fails
  in 9 steps. A temporary gap with Canton. P2 allows it as a named, warned outcome until #493 is
  built, then drops that exception.

E2 ([#494](https://github.com/gyorgybalazsi/alt-canton/issues/494)) and E3
([#495](https://github.com/gyorgybalazsi/alt-canton/issues/495)) need restarts and order-time
locks, so they belong to stage M3.

## A model that cannot fail proves nothing

Each sabotage switch breaks one rule on purpose. A row passes when the property it names fails,
so a switch that stops mattering fails the recipe. Trace lengths are the checker's, counted by `just model`.

| Sabotage (module) | Breaks | Shortest trace |
|---|---|---|
| The mediator approves once any confirmer approved (`agree_sabAnyApprove`) | P3 | 6 steps |
| The mediator counts a response ordered past the deadline (`spend_sabLateCount`, `agree_sabLateCount`) | P3 | 6, 9 steps |
| A participant takes and checks no locks, step 7's check 8 (`spend_sabNoCheck8`) | P1 | 12 steps |
| A participant writes the views its checks failed (`spend_sabWriteFailed`, `agree_sabWriteFailed`) | P8 | 7, 9 steps |
| A participant drops all its locks on any verdict (`spend3_sabReleaseAny`) | P1 | 19 steps |
| A replay of a rejected root draws an approving notice (`agree_sabReplayFlip`) | P4 | 7 steps |
| A participant reads a batch's settlement notice before its own verdict, so the notice takes its pending request (`agree_sabNoticeFirst`) | P2 | 8 steps |
| A participant ignores a settlement notice (`replay_sabIgnoreNotice`; `agree_sabIgnoreNotice` in the full set) | P5 and P7 | 13 and 19 steps; 15 and 21 |
| The deadline fires at its tick, not strictly past it (`spend_sabDeadlineEq`; `agree_sabDeadlineEq` in the full set) | predicted to break nothing, and breaks nothing | |
| The mediator settles a party on its first host's approve, ignoring the threshold (`multi_sabFirstHost`) | P3 | 5 steps |
| An outvoted host discards a view that failed only overrulably, against H9 (`multi_sabNoOverrule`) | P2 | 9 steps |
| A view that failed only overrulably takes no lock (`multi2_sabNoOvrLock`, simulated) | P1 | 19 steps (simulation's, not the shortest) |
| Byzantine hosts reach a party's threshold on their own (`byz`: global agreement's hypothesis broken) | P2 | 12 steps |

`multi2_sabNoOvrLock` is simulated, with the recipe's fixed seed, because `multi2` is too big to
enumerate; another seed found it too, but a seed that misses it would fail the row. Two rules of
`Vote::count` have no model row, and none could fail one: the mediator's duplicate-vote guard,
because the model counts a party's votes as a set of distinct hosts, so a vote counted twice adds
nothing (the code's counter would count it twice, which the conformance test catches); and the
rule that rejects once approval is out of reach, because in every configuration with a threshold
above 1 it changes only when a reject comes, never whether one does. The conformance test's
`multi3` pins it in the code.

The deadline row is predicted green: firing at the deadline only turns a late approve into a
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
  confirm may fail for a local reason (a package it lacks); these block. A configured
  (participant, view) pair may also fail root authorization or grounding, which an approve
  overrules (H9). A confirmer's failure is a reject, which conflicts already give.
- **An honest sequencer and mediator.** Byzantine participants answer anything but read nothing,
  so the verdict audit (`audit_verdict`) is not exercised: an honest mediator never forges a
  verdict. A submitter may withhold the tree, but never sends views that disagree with it, because
  the model takes binding as given; under-declared nullifiers come with order-time locks in M3.
- **Abstains** (a reassignment's) are left out: the model has no reassignment.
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
- **A Byzantine participant answers once per request**, naming any views it confirms. In the
  configurations with a Byzantine host each request has one view with one confirming party, and the
  mediator counts only a host's first vote on a view, so a second response would change nothing.
  With several views it could split its votes over time, one before the deadline and one after. Each vote covers every confirming party
  of the view its sender hosts, as an honest response does.
- **A tree sent after its request** is an item of its own that only the mediator reads. The code
  has no such item: a dishonest submitter would order a second request with the same root. That
  item also carries the views, which the participants would refuse as a duplicate while the
  first is pending; the model leaves that refusal out.
- **A tree arriving in the very item that times its root out** draws a second reject in the model,
  where the code still finds the root live and ignores the tree (`settle_finished` runs after
  `handle_payload`). It only adds a reject, which no property forbids.

Two shortcuts keep the state space small without changing what the properties can see. A
participant passes over the items it would read and ignore (responses, and requests with no view
for it) in the same step as the next item it acts on. And the mediator's settled verdicts wait in
an outbox until an `MOrder` step orders them, which is the code's ordering task.

## The commit rule alone

`commit.qnt` sits beside `confirm.qnt` as a second, more abstract layer; it replaces nothing.
It keeps only the rule that turns votes into a verdict, `Vote::count` and the mediator's
settling of a request, and drops the log, the participants' reading, the locks and record time.
Every vote ever sent lives in one set, the soup, and the mediator's approve and reject are single
steps guarded by counts over it. The soup forgets arrival order, and a Byzantine host may put
both an approve and a reject for one view into it, so each count may take either: what holds
here holds for every order the sequencer could give the votes. The configuration is a nondet
choice of the initial state, so one check covers every party hosting (any non-empty set of
hosts), every threshold from 1 to the hosts' number, every set of Byzantine hosts and every set
of valid views.

| Property | Says |
|---|---|
| `Safe` | An approve never covers an invalid view that has a confirming party with fewer Byzantine hosts than its threshold: the threshold rule's safety bound. |
| `NoVeto` | While each party's Byzantine hosts are below its threshold and at most its hosts less its threshold, the votes never reject a request whose views are all valid (the deadline still may). |
| `Validity` | An approve only where every confirming party has its threshold of approving hosts in the soup, `confirm.qnt`'s P3. |
| `Commit` | All three. |

`NoVeto` needs both bounds because `Vote::count` rejects on either of two counts: `threshold`
reject votes, or so many that `threshold` approvals can no longer come. With the second bound
alone, a party at threshold 1 of 2 with one Byzantine host is vetoed by that host's one reject
(`NoMinorityVeto` shows it in 2 steps); with the first alone, a party at 2 of 2 is vetoed by
one Byzantine reject, because approval is then out of reach (`NoMajorityVeto`, 2 steps). In words: at threshold `t` of `n` hosts, `b` Byzantine
hosts can neither force an approve nor veto a valid request exactly when `b < t` and
`b <= n - t`, so a party withstands `b` Byzantine hosts only with `n >= 2b + 1` and
`b < t <= n - b`.

| Module | What it holds | Checked | States | Time |
|---|---|---|---|---|
| `commit1` | One view, one party, up to four hosts. | `Commit`; must violate `NoUnsafeApprove`, `NoVetoAtAll`, `NoMinorityVeto`, `NoMajorityVeto` | 75,924 | 28 s, about 25 s each |
| `commit2` | Two views over two parties (`v1` confirmed by `a`, `v2` by `a` and `b`), up to three hosts. | `Commit` | 5,394,639 | 99 s |

The four witnesses show each bound is needed, each in 2 steps: an invalid view approved once
Byzantine hosts reach the threshold (`NoUnsafeApprove`), a valid request vetoed with no bound at
all (`NoVetoAtAll`), and vetoed with only one of `NoVeto`'s two bounds (`NoMinorityVeto` drops
the first, `NoMajorityVeto` the second; each guards one of `Vote::count`'s reject counts).
Times include Quint's start-up, as above.

| Sabotage (module) | Breaks | Shortest trace |
|---|---|---|
| A party settles on its first approving host (`commit1_sabFirstHost`) | `Safe`, `Validity` | 2 steps |
| A party rejects on any one reject vote (`commit1_sabRejectAny`) | `NoVeto` | 2 steps |

Honest hosts agree: each approves a valid view and rejects an invalid one, and none abstains. In
the code an honest host abstains on a view it cannot judge, and two honest hosts can disagree (a
lock conflict on one of them); `Vote::count`, like Canton's, counts both toward its unreachable
reject. So `NoVeto` says nothing about a request whose honest hosts do not all approve: there,
honest abstains or rejects plus Byzantine rejects can reject a valid request, as in Canton.
`confirm.qnt` models honest local failures. `Validity` restates the `Approve` guard; it is
there for the `commit1_sabFirstHost` switch.

What it leaves out: the ordered log, so nothing about which vote the mediator saw first, its
duplicate guard (the soup is a set) or its deadline, beyond a `Timeout` step that may come at
any time; the participants' checks, so a view's validity is given and an honest host votes it;
and the overrule rule, which decides what a host writes, not the verdict. `confirm.qnt` checks
those.

## Keeping the model in step with the code

**A pull request that changes a file in the right-hand column changes the model in the same pull
request, or says in its body why the model does not see the change** (CLAUDE.md). The model's
actions are named after the Rust they stand for:

| Model | Rust |
|---|---|
| `Submit` | `altcanton-participant::submission`, the request the router orders |
| `SubmitNoTree`, `SendTree` | none: a dishonest submitter's request, which the sequencer orders as given |
| `ByzRespond` | none: a Byzantine participant's response, which `Aggregator::on_response` counts |
| `Tick` | the sequencer's record time (`altcanton-sync::sequencer`, `stamp`) |
| `ReadRequest` | `altcanton-participant::apply::ApplyState::on_envelope`, `confirm::validate_envelope_with_results`, `altcanton-validation::locks::LockRegistry` (`take`, check 8) |
| `ReadVerdict` | `ApplyState::on_verdict`, `on_settlement_notice`, `confirm::overrulable`, and their callers in `altcanton-participant::run` |
| `MRead`, `onTree` | `altcanton-sync::mediator::run_from`, `handle_payload` (the live and settled checks), `Aggregator::start` |
| `onResponse`, `thresholdOf` | `Aggregator::on_response`, `Vote::count`, `Topology::threshold_of` |
| `timeouts` | `Aggregator::on_record_time`, `record_deadline` |
| `MBackstop` | `Aggregator::on_clock` |
| `decide` | `settle_finished`, `submit_addressed_verdict`, `send_verdict` (which records the root in `Settled` before ordering) |
| `MOrder` | `mediator::order`, one ordering task of the `in_flight` set |
| `commit.qnt`: `count`, `approves`, `rejects` | `Vote::count` (both reject counts), `Topology::threshold_of` |
| `commit.qnt`: `Approve`, `RejectByVotes`, `Timeout` | `Aggregator::on_response` (one rejected party rejects the request), `on_record_time`, `on_clock` |

## Checking the code against the model

The checker proves the design; it never runs the Rust. `just model-conformance` (issue #499,
CI's `model conformance` job, not required) closes part of that gap with
[quint-connect](https://github.com/quint-co/quint-connect): Quint generates 300 random traces of
`agree`, `spend3`, `multi` and `multi3` each, and `altcanton-sync`'s `tests/model_conformance.rs` replays every step
of each. The driver replays the model's network itself (the ordered log, what a participant reads
next, the settled roots and the ordering tasks), and runs the real code for the two cores below it:

- the mediator's `Aggregator` and `Vote`, for every tree, response (a Byzantine participant's
  included), record-time deadline and backstop, over a topology with each party's hosts and
  threshold (`Topology::from_hostings`);
- each participant's `LockRegistry`, with check 4 (`check_view_consistency`) and check 8
  (`check_view_conflict`) over a store fake.

After every step, each open aggregation's awaited confirmers and addressees (from
`Aggregator::recipients`), the settled roots, and each participant's locks and pending roots must
equal the model's. The settled roots and each pending root's passed, overrulable and failed views
are the driver's record, built from what the code answered (the verdict's approve bit, each check's
result). A divergence fails and prints the seed; `QUINT_SEED=<seed> QUINT_VERBOSE=1 just
model-conformance` replays it with every step and the diff of the two states (both variables are
read when quint-connect is compiled, so cargo rebuilds it).

**Only those two cores run.** The participant's apply path (`ApplyState::on_envelope`,
`on_verdict`, `on_settlement_notice`: the duplicate refusal, which views lock, when locks are
released) is replayed as the model describes it, as is the mediator's handling of replays and its
ordering tasks, so a bug there does not redden these tests. Every response is signed and names only parties its
sender hosts, a Byzantine one's too, so `on_response`'s refusals (a bad signature, another root, an
unknown view, an unhosted party) are never reached. Which views fail overrulably is the model's
pick, as local failures are: the driver runs no authorization or grounding check. `agree` covers
the record-time deadline and replays; `spend3` has neither (its record time stays at 0 and each
request is ordered once) and covers locks across three requests, with a confirmation timeout of 0,
which the binary would refuse; `multi` and `multi3` cover thresholds, a Byzantine host, the
overrule rule's locks and a replay.

The replay is random, so it is evidence, not a proof. It needs `quint` on PATH; `bin/quint` runs
the Bun install's, and the recipe puts it first. The test repeats the four configurations, so a
change to `agree`, `spend3`, `multi` or `multi3` in `configs.qnt` changes them there too, and a new configuration
needs an alias for its variable names (`<module>::confirm::parts`).

| Sabotage in the code | Reddens |
|---|---|
| `LockRegistry::release` keeps the contracts locked | both |
| `Aggregator::on_record_time` fires at the deadline, not strictly past it | both |
| `Aggregator::on_clock` fires strictly past the backstop | both |
| `LockRegistry::is_pending` always answers no, so a replay locks again | both |
| `on_response` approves once any view's awaited set is empty | `agree` |
| check 8 ignores its own root's locks (`other != root` dropped) | neither: a root already pending is refused by the duplicate guard before check 8 runs |
| `on_response`'s duplicate guard is dropped | `multi` (not `agree` or `spend3`: at threshold 1 with one host per party, a host's first vote settles its party, and a settled party counts nothing more) |
| `Vote::count` settles an approve at one approval, not `threshold` | `multi` |
| `Vote::count` drops the unreachable rule (`rejections + abstains + threshold > n`) | `multi3` (not `multi`: at 2 of 3 it rejects at the same count as `rejections >= threshold`) |

## Writing a configuration

Add a module to `configs.qnt` that imports `confirm` with every constant, as the others do. Size
it with `quint verify` before adding it to the recipe: states grow fast with each request, each
replay and each tick, and a configuration that does not finish in a few minutes belongs in
`full`, or in a `quint run` row.
