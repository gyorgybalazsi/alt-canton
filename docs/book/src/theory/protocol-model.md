# What the model checks

The [proofs](formal-verification.md) check one function at a time. The promises in
[What the protocol guarantees](protocol-guarantees.md) are about several processes at once: a
submitter, a sequencer, a mediator and the participants, each doing its part in an order nobody
controls. The bugs that matter there are orders of events nobody thought of: a verdict that
arrives before a participant has read its request, a timeout that fires while the last approve is
being ordered, a replay that lands between a decision and its verdict.

> **The short answer.** We describe the confirmation protocol as a state machine in
> [Quint](https://quint-lang.org), and a model checker visits every state a small network can
> reach, in every order of events, checking six promises in each one and a seventh over every
> behaviour. All seven hold in the configurations it checks, with one exception it found itself:
> an approved transaction that, after a replay, nobody writes
> ([#496](https://github.com/gyorgybalazsi/alt-canton/issues/496)). `just model` runs it, and CI
> runs it on every pull request that changes code. The model and its README live in
> [`formal/model/`](https://github.com/gyorgybalazsi/alt-canton/tree/main/formal/model).

## A model, not the code

A model describes the protocol as **state** (what each process holds: a participant's store,
locks and pending requests, the mediator's open aggregations and settled roots, the ordered log)
and **actions** that change it (a participant reads its next item, the mediator counts a
response, record time moves on, a verdict is ordered). Any enabled action may happen next. The
checker starts from the initial state, tries every action in every state, and checks every
property in every state it reaches. When a property fails, it prints the shortest sequence of
actions that leads there.

The model is written separately from the Rust, so it checks the **design**: what the code is
meant to do. A model that is right while the code is wrong passes. A table in the model's README
names, for each action, the Rust it stands for, and a pull request that changes that Rust changes
the model too, or says why it need not.

Part of the code is also checked against the model directly. Quint generates random runs of two
configurations, and a test replays each step through the mediator's aggregation (which counts the
responses, and fires the deadline and its backstop) and each participant's lock registry (with
its consistency and lock checks). After every step, what that code holds must equal what the model
holds: which confirmers each open request still waits for, which requests are settled and how,
and which contracts each participant has locked for which request. `just model-conformance` runs
it, and CI runs it too. It covers those two parts only: the rest of each process, such as the
store, the network, the participant's handling of a request and a verdict around its locks, and
the mediator's handling of replays, is replayed by the test as the model describes it, not run.

## The promises it checks

| Promise | In the book | What the model checks |
|---|---|---|
| No double spend | [Consistency](protocol-guarantees.md#consistency) | No participant writes two requests that consume the same contract it holds. |
| Agreement | [Global agreement](protocol-guarantees.md#global-agreement) | A participant that read an approving verdict addressed to it wrote every view of that request it received, or discarded it with a warning; never nothing, in silence. |
| Validity | [Integrity](protocol-guarantees.md#integrity) | An approve exists only if every confirmer of every view approved in time, and a participant writes only under an approve. |
| One outcome | [Finality](protocol-guarantees.md#finality) | Every verdict and settlement notice for one transaction carries the same outcome. |
| Locks released | [Consistency](protocol-guarantees.md#consistency) | A participant holds a lock only for a request still pending, and a request stays pending only until its verdict or notice. (A lock released too early shows up as a double spend instead.) |
| Local soundness | [Local soundness](protocol-guarantees.md#local-soundness) | A participant writes only views its own checks passed. |
| Every request settles | [Liveness](protocol-guarantees.md#liveness) | If every process keeps taking its steps, every request the mediator opened gets a verdict, and every participant ends with no lock and no pending request. |

Privacy is not among them: the model holds no transaction content, so it cannot say what a
participant learns.

## The networks it checks

Each configuration is small on purpose, because the number of states grows very fast with each
request and each tick of record time. All have two participants.

- **Two requests spending one contract**, whose signatory one participant hosts and whose
  observer the other: the double-spend and lock rules. 136,784 states.
- **The same with a third request** on another contract: 18.1 million states, checked in full by
  hand and by random simulation in CI.
- **One request ordered twice**: a replay against the settled roots. 2,273 states.
- **One request with two views, each confirmed by the other participant**, ordered at most twice,
  with a timeout and a local failure allowed: agreement, the deadline and replays. 5.2 million
  states.

"No error in two participants" is strong evidence for every size, but not a proof: it rests on
the observation that protocol bugs show up in small instances. Proofs for every size are a
research item ([#489](https://github.com/gyorgybalazsi/alt-canton/issues/489)).

## What it found

**An approved transaction can end up written by none of its participants**
([#496](https://github.com/gyorgybalazsi/alt-canton/issues/496)). The mediator records a
transaction as approved and starts ordering its verdict. Before that ordering finishes, a replay
of the same request arrives, and the mediator answers it by ordering the transaction's
settlement notice, in a task of its own. The two tasks run side by side, so the notice can be
ordered first. Each participant then reads the notice, drops the request it was holding and
writes nothing, and the approving verdict that follows finds nothing to write. The checker found
it in a 13-step trace; nobody had thought of it. In the code, the replay must also get past the
sequencer's order-time locks, which this stage leaves out: one that declares no overlapping
contracts, which anyone holding the request can send, or a retry of a transaction that spends
nothing.

The review of the model found a second gap the model cannot show yet: a participant sends each
response in a task of its own, so its refusal of a replayed request can be ordered before its own
approve of the original, and the mediator then rejects an honest transaction
([#497](https://github.com/gyorgybalazsi/alt-canton/issues/497)). Until it is fixed, the other configurations
assume the mediator's verdicts are ordered in the order it decided them, and one configuration
without that assumption must keep failing.

## A model that cannot fail proves nothing

Every property is broken on purpose at least once. A **sabotage switch** turns one rule off (the
mediator approves on the first approve, counts a late response, a participant skips its lock
check, writes a view it rejected, drops its locks on any verdict, ignores a settlement notice, or
lets a notice take a request its own verdict was about to write),
and the checker must then report the property that rule protects, with a trace. The recipe fails
if a switch stops breaking it. One switch is predicted to break nothing, and does not: firing the
deadline at its tick rather than strictly past it only turns a late approve into a reject, which
no promise forbids. The README lists every row and its trace length.

## What is not checked yet

This is the first of three stages. Everything here assumes:

- **One participant per party.** Parties hosted on several participants, their thresholds and the
  outvoted host come next, with dishonest participants and submitters.
- **No crashes and no restarts**, which is where two of the suspected gaps live
  ([#494](https://github.com/gyorgybalazsi/alt-canton/issues/494),
  [#495](https://github.com/gyorgybalazsi/alt-canton/issues/495)), and no order-time locks
  ([Order-time conflicts](../pieces/order-time-conflicts.md)). They come in the third stage.
- **An honest submitter, sequencer and mediator**, one synchronizer and a fixed topology.
- **No content**: no hashes, signatures, payloads or interpreter. A check of a view is reduced to
  its outcome, and the [proofs](formal-verification.md) and tests cover the rest.

## Running it

```sh
just model              # about eight minutes
just model full         # about forty
just model-conformance  # the code against the model, under a minute once built
```

It needs [Bun](https://bun.sh) and Java 17 or newer. Quint is installed with Bun from the
model's lockfile, and downloads the checker it drives on first use.
