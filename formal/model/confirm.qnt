// The confirmation protocol of alt-canton, stage M1 of issue #477.
//
// One domain, an honest submitter, single-host parties (a party is the
// participant that hosts it, at threshold 1), unanimity, the participants'
// in-flight locks (step 7's check 8), the mediator's record-time deadline and
// its wall-clock backstop, the verdict and its apply, and the mediator's
// settled roots (a replayed root draws its first outcome again).
//
// What the model leaves out, and why, is in README.md beside this file. Each
// action names the Rust it stands for; README.md's table maps them all.
//
// The book's "What the protocol guarantees" states the properties checked at
// the end of this file (docs/book/src/theory/protocol-guarantees.md).
module confirm {

  // ---------------------------------------------------------------------
  // Configuration
  // ---------------------------------------------------------------------

  // Participants. M1 hosts each party on one participant, so a confirming
  // party is named by its host.
  const Parts: Set[str]
  // Contracts, and the participants whose stores hold each one (its
  // stakeholders' hosts). Every contract starts active in each such store.
  const Contracts: Set[str]
  const Holders: str -> Set[str]
  // Requests (each one root hash) and their views. A view consumes some
  // contracts, goes to its recipients (the hosts of its informees), and needs
  // the approval of its confirmers (the hosts of its confirming parties).
  const Reqs: Set[str]
  const ViewsOf: str -> Set[str]
  const Consumes: str -> Set[str]
  const Recipients: str -> Set[str]
  const Confirmers: str -> Set[str]
  // How often a root may be ordered: 1 means no replay, 2 one replay (a
  // client retrying the same command, or anybody resending its bytes).
  const MaxSubmits: int
  // The confirmation timeout and the last tick of record time, in ticks.
  const Timeout: int
  const MaxTime: int
  // Whether an honest participant may fail a view it does not confirm for a
  // local reason no other participant shares, such as a package it has not
  // loaded. (A confirmer's failure is a reject, which conflicts already give.)
  const LocalFail: bool
  // Whether the mediator's ordering tasks finish in the order it started
  // them. The code spawns each verdict's ordering as its own task, so they may
  // finish in any order; true excludes expected failure E5 (README.md).
  const OrderInSequence: bool

  // Sabotage switches, all false in a real configuration. Each one breaks
  // one rule on purpose, so that a property is seen to fail (README.md,
  // "A model that cannot fail proves nothing").
  const SabAnyApprove: bool    // the mediator approves once any confirmer approved
  const SabLateCount: bool     // the mediator counts responses past the deadline
  const SabNoCheck8: bool      // a participant takes and checks no locks
  const SabWriteFailed: bool   // a participant writes views its checks failed
  const SabReleaseAny: bool    // a participant drops all its locks on any verdict
  const SabReplayFlip: bool    // a replayed rejected root draws an approve notice
  const SabDeadlineEq: bool    // the deadline fires at, not strictly past, its tick
  const SabIgnoreNotice: bool  // a participant ignores a settlement notice
  const SabNoticeFirst: bool   // a participant reads a batch's notice before its own verdict

  // ---------------------------------------------------------------------
  // Types and state
  // ---------------------------------------------------------------------

  // One ordered item. `kind` is "req" (a request: the views to their
  // recipients and the informee tree to the mediator), "resp" (a
  // confirmation response) or "verdict" (the mediator's batch: an addressed
  // verdict per recipient in `to`, and the settlement notice to everyone).
  // A replay of an approved root orders the notice alone (`noticeOnly`).
  type Item = {
    kind: str, r: str, from: str, t: int,
    votes: Set[(str, bool)],
    approve: bool, noticeOnly: bool, to: Set[str],
  }

  // A participant's in-memory record of one request it read
  // (`apply::Pending`): the views whose checks passed, the views it
  // rejected, and the log position of the request.
  type Pend = { passed: Set[str], failed: Set[str], since: int }

  type PState = {
    pos: int,                     // next log position to read
    archived: Set[str],           // contracts its store shows as archived
    locks: Set[(str, str)],       // (contract, root): `LockRegistry`
    pending: str -> Pend,         // by root
    // History, read only by the properties.
    ok: Set[(str, str)],          // (root, view) its own checks passed
    applied: Set[(str, str)],     // (root, view) it wrote
    warned: Set[(str, str)],      // (root, view) it discarded with a warning
  }

  // One live aggregation (`mediator::Aggregator`).
  type Agg = {
    t: int,                       // the request's record time
    awaited: str -> Set[str],     // view -> confirmers yet to approve
    answered: Set[(str, str)],    // (view, confirmer) already counted
    to: Set[str],                 // the participants it addresses
  }

  // A verdict decided and handed to the orderer, not yet ordered.
  type Out = { r: str, approve: bool, noticeOnly: bool, to: Set[str] }

  type MState = {
    pos: int,
    live: str -> Agg,             // by root
    settled: str -> bool,         // root -> approved (`Settled`)
    outbox: List[Out],            // the ordering tasks in flight, oldest first
  }

  var log: List[Item]
  var now: int
  var submits: str -> int
  var parts: str -> PState
  var med: MState

  // ---------------------------------------------------------------------
  // Helpers
  // ---------------------------------------------------------------------

  pure def without(m: a -> b, k: a): a -> b = m.keys().exclude(Set(k)).mapBy(x => m.get(x))

  pure def reqTo(r: str): Set[str] = ViewsOf.get(r).map(v => Recipients.get(v)).flatten()
  pure def viewsAt(r: str, p: str): Set[str] = ViewsOf.get(r).filter(v => Recipients.get(v).contains(p))
  pure def held(p: str, c: str): bool = Holders.get(c).contains(p)
  pure def heldConsumed(p: str, v: str): Set[str] = Consumes.get(v).filter(c => held(p, c))

  pure val noVotes: Set[(str, bool)] = Set()
  pure def mkItem(kind: str, r: str, from: str, t: int): Item =
    { kind: kind, r: r, from: from, t: t, votes: noVotes, approve: false, noticeOnly: false, to: Set() }

  def isVerdictFor(i: int, r: str): bool = log[i].kind == "verdict" and log[i].r == r

  // ---------------------------------------------------------------------
  // Initial state
  // ---------------------------------------------------------------------

  action init = all {
    log' = List(),
    now' = 0,
    submits' = Reqs.mapBy(r => 0),
    parts' = Parts.mapBy(p => {
      pos: 0, archived: Set(), locks: Set(), pending: Map(),
      ok: Set(), applied: Set(), warned: Set(),
    }),
    med' = { pos: 0, live: Map(), settled: Map(), outbox: List() },
  }

  // ---------------------------------------------------------------------
  // Actions
  // ---------------------------------------------------------------------

  // `Submit`: a participant orders a request (`submission`, through the
  // router). An honest submitter: every view and the tree are sent, and the
  // tree reaches the mediator.
  action Submit(r: str): bool = all {
    submits.get(r) < MaxSubmits,
    log' = log.append(mkItem("req", r, "submitter", now)),
    submits' = submits.setBy(r, n => n + 1),
    now' = now, parts' = parts, med' = med,
  }

  // Record time moves on. The sequencer stamps each item with `now`.
  action Tick = all {
    now < MaxTime,
    now' = now + 1,
    log' = log, submits' = submits, parts' = parts, med' = med,
  }

  // `ReadRequest`: `ApplyState::on_envelope`. A root already pending here is
  // refused before any check (`DuplicateRequest`), and recorded nowhere.
  // Otherwise each view it received is checked: a consumed contract it holds
  // must be active (the consistency check) and locked by no other pending
  // root (check 8), and a local failure may reject it besides. It locks the
  // contracts it holds that the passing views consume, records a `Pending`,
  // and answers for the views it confirms.
  action ReadRequest(p: str, i: int, m: Item): bool = {
    val s = parts.get(p)
    val mine = viewsAt(m.r, p)
    val confirms = mine.filter(v => Confirmers.get(v).contains(p))
    if (s.pending.keys().contains(m.r)) all {
      // The refusal: a reject for every view it confirms.
      log' = if (confirms == Set()) log
             else log.append({ ...mkItem("resp", m.r, p, now), votes: confirms.map(v => (v, false)) }),
      parts' = parts.set(p, { ...s, pos: i + 1 }),
    } else {
      nondet localFails = (if (LocalFail) mine.exclude(confirms).powerset() else Set(Set())).oneOf()
      val passed = mine.filter(v => and {
        heldConsumed(p, v).forall(c => not(s.archived.contains(c))),
        SabNoCheck8 or heldConsumed(p, v).forall(c =>
          not(s.locks.exists(((lc, lr)) => lc == c and lr != m.r))),
        not(localFails.contains(v)),
      })
      val failed = mine.exclude(passed)
      val newLocks = if (SabNoCheck8) Set()
                     else passed.map(v => heldConsumed(p, v).map(c => (c, m.r))).flatten()
      all {
        log' = if (confirms == Set()) log
               else log.append({ ...mkItem("resp", m.r, p, now),
                                 votes: confirms.map(v => (v, passed.contains(v))) }),
        parts' = parts.set(p, { ...s,
          pos: i + 1,
          locks: s.locks.union(newLocks),
          pending: s.pending.put(m.r, { passed: passed, failed: failed, since: i }),
          ok: s.ok.union(passed.map(v => (m.r, v))),
        }),
      }
    }
  }

  // `ReadVerdict` and `ReadSettlementNotice`: `ApplyState::on_verdict` and
  // `on_settlement_notice`. Either one takes the root's pending entry and
  // releases its locks; only an addressed verdict writes, and only on an
  // approve. A verdict for a root with nothing pending here changes nothing.
  action ReadVerdict(p: str, i: int, m: Item): bool = {
    val s = parts.get(p)
    val base = if (SabReleaseAny) { ...s, pos: i + 1, locks: Set() } else { ...s, pos: i + 1 }
    val addressed = m.to.contains(p) and not(m.noticeOnly)
    if (not(s.pending.keys().contains(m.r)) or (SabIgnoreNotice and not(addressed))) all {
      parts' = parts.set(p, base), log' = log,
    } else {
      val pd = s.pending.get(m.r)
      val released = { ...base,
        locks: base.locks.filter(((c, r)) => r != m.r),
        pending: without(s.pending, m.r),
      }
      val writes = m.approve and addressed and not(SabNoticeFirst)
      val written = if (SabWriteFailed) pd.passed.union(pd.failed) else pd.passed
      all {
        log' = log,
        parts' = parts.set(p, if (not(writes)) released else { ...released,
          archived: released.archived.union(written.map(v => heldConsumed(p, v)).flatten()),
          applied: released.applied.union(written.map(v => (m.r, v))),
          warned: released.warned.union(pd.failed.exclude(written).map(v => (m.r, v))),
        }),
      }
    }
  }

  // Whether participant p acts on item i: a request with a view for it, or a
  // verdict batch, whose settlement notice goes to everyone.
  def relevant(p: str, i: int): bool =
    (log[i].kind == "req" and reqTo(log[i].r).contains(p)) or log[i].kind == "verdict"

  // A participant reads its next item that it acts on. The items between,
  // which it would read and ignore, are passed over in the same step: reading
  // them changes nothing the properties see, and one step each would multiply
  // the interleavings the checker must visit.
  action PRead(p: str): bool = {
    val s = parts.get(p)
    val ahead = log.indices().filter(i => i >= s.pos and relevant(p, i))
    all {
      ahead != Set(),
      val i = ahead.fold(log.length(), (acc, j) => if (j < acc) j else acc)
      if (log[i].kind == "req") ReadRequest(p, i, log[i]) else ReadVerdict(p, i, log[i]),
      now' = now, submits' = submits, med' = med,
    }
  }

  // The mediator settles one aggregation: `settle_finished`, then
  // `send_verdict`, which records the root in `Settled` before ordering.
  pure def decide(ms: MState, r: str, approve: bool): MState = {
    ...ms,
    live: without(ms.live, r),
    settled: ms.settled.put(r, approve),
    outbox: ms.outbox.append({ r: r, approve: approve, noticeOnly: false, to: ms.live.get(r).to }),
  }

  // `Aggregator::on_record_time`: every live aggregation strictly past its
  // deadline times out, before the item itself is handled.
  pure def timeouts(ms: MState, t: int): MState =
    if (SabLateCount) ms
    else ms.live.keys().fold(ms, (acc, r) =>
      if (acc.live.keys().contains(r) and
          (if (SabDeadlineEq) t >= acc.live.get(r).t + Timeout else t > acc.live.get(r).t + Timeout))
        decide(acc, r, false)
      else acc)

  // `MediatorOpen` / `Replay`: a tree. A live root is ignored; a settled root
  // draws its outcome again (a reject in full, an approve as its settlement
  // notice alone); a new root opens an aggregation.
  pure def onTree(ms: MState, m: Item): MState =
    if (ms.live.keys().contains(m.r)) ms
    else if (ms.settled.keys().contains(m.r)) {
      val approved = ms.settled.get(m.r) or SabReplayFlip
      { ...ms, outbox: ms.outbox.append(
          { r: m.r, approve: approved, noticeOnly: approved, to: if (approved) Set() else reqTo(m.r) }) }
    } else { ...ms, live: ms.live.put(m.r, {
      t: m.t,
      awaited: ViewsOf.get(m.r).mapBy(v => Confirmers.get(v)),
      answered: Set(),
      to: reqTo(m.r),
    }) }

  // `MediatorCount`: `Aggregator::on_response` and `Vote::count`. A vote
  // already counted for a view is ignored (`Duplicate`); a reject settles the
  // request; the last awaited approve settles it as approved.
  pure def onResponse(ms: MState, m: Item): MState =
    if (not(ms.live.keys().contains(m.r))) ms
    else {
      val a = ms.live.get(m.r)
      val fresh = m.votes.filter(((v, ok)) =>
        a.awaited.keys().contains(v) and Confirmers.get(v).contains(m.from)
        and not(a.answered.contains((v, m.from))))
      if (fresh.exists(((v, ok)) => not(ok))) decide(ms, m.r, false)
      else {
        val approved = fresh.map(((v, ok)) => v)
        val awaited = a.awaited.keys().mapBy(v =>
          if (approved.contains(v)) a.awaited.get(v).exclude(Set(m.from)) else a.awaited.get(v))
        val a2 = { ...a, awaited: awaited, answered: a.answered.union(approved.map(v => (v, m.from))) }
        val ms2 = { ...ms, live: ms.live.set(m.r, a2) }
        val done = if (SabAnyApprove) approved != Set()
                   else awaited.keys().forall(v => awaited.get(v) == Set())
        if (done) decide(ms2, m.r, true) else ms2
      }
    }

  // The mediator reads its next item. It never acts on its own verdicts.
  action MRead = all {
    med.pos < log.length(),
    val m = log[med.pos]
    val ms = timeouts({ ...med, pos: med.pos + 1 }, m.t)
    med' = if (m.kind == "req") onTree(ms, m)
           else if (m.kind == "resp") onResponse(ms, m)
           else ms,
    log' = log, now' = now, submits' = submits, parts' = parts,
  }

  // `MediatorTimeout`'s backstop: `Aggregator::on_clock`. Wall-clock time is
  // not tied to record time, so it may fire at any moment.
  action MBackstop(r: str): bool = all {
    med.live.keys().contains(r),
    med' = decide(med, r, false),
    log' = log, now' = now, submits' = submits, parts' = parts,
  }

  // `MediatorVerdict`: one ordering task finishes (`order`), and the verdict
  // batch is ordered at the current record time. Any task in flight may finish
  // first, unless OrderInSequence holds.
  action MOrder(k: int): bool = all {
    k < med.outbox.length(),
    OrderInSequence implies k == 0,
    val o = med.outbox[k]
    log' = log.append({ ...mkItem("verdict", o.r, "mediator", now),
                        approve: o.approve, noticeOnly: o.noticeOnly, to: o.to }),
    med' = { ...med, outbox: med.outbox.slice(0, k).concat(med.outbox.slice(k + 1, med.outbox.length())) },
    now' = now, submits' = submits, parts' = parts,
  }
  action MOrderAny = all { med.outbox.length() > 0, nondet k = med.outbox.indices().oneOf() MOrder(k) }

  action step = any {
    nondet r = Reqs.oneOf()
    any { Submit(r), MBackstop(r) },
    Tick,
    nondet p = Parts.oneOf()
    PRead(p),
    MRead,
    MOrderAny,
  }

  // ---------------------------------------------------------------------
  // Properties
  // ---------------------------------------------------------------------

  def verdictItems: Set[int] = log.indices().filter(i => log[i].kind == "verdict")
  def approvedAt(i: int): bool = log[i].approve and not(log[i].noticeOnly)
  def firstReqTime(r: str): int =
    log.indices().filter(i => log[i].kind == "req" and log[i].r == r)
       .fold(MaxTime + 1, (acc, i) => if (log[i].t < acc) log[i].t else acc)

  // P1 NoDoubleSpend: no participant writes two requests that consume the
  // same contract it holds.
  val NoDoubleSpend = Parts.forall(p => {
    val ap = parts.get(p).applied
    tuples(ap, ap).forall(((x, y)) =>
      x._1 == y._1 or
      heldConsumed(p, x._2).intersect(heldConsumed(p, y._2)) == Set())
  })

  // P2 Agreement: a participant that has read an approving verdict addressed
  // to it wrote every view of that request it received, or discarded it with
  // a warning. Writing nothing in silence is the violation.
  val Agreement = verdictItems.forall(i =>
    approvedAt(i) implies log[i].to.forall(p =>
      parts.get(p).pos > i implies viewsAt(log[i].r, p).forall(v =>
        parts.get(p).applied.union(parts.get(p).warned).contains((log[i].r, v)))))

  // P3 Validity: an approving verdict exists only if every confirmer of every
  // view approved it in a response ordered no later than the deadline; and a
  // participant writes a view only under an approving verdict.
  val Validity = and {
    verdictItems.forall(i => approvedAt(i) implies {
      val r = log[i].r
      ViewsOf.get(r).forall(v => Confirmers.get(v).forall(c =>
        log.indices().exists(j => j < i and log[j].kind == "resp" and log[j].r == r
          and log[j].from == c and log[j].votes.contains((v, true))
          and log[j].t <= firstReqTime(r) + Timeout)))
    }),
    Parts.forall(p => parts.get(p).applied.forall(((r, v)) =>
      verdictItems.exists(i => log[i].r == r and approvedAt(i)))),
  }

  // P4 OneOutcome: every verdict and notice ordered for one root carries the
  // same outcome. (M1 keeps settled roots for ever: no window, cap or restart.)
  val OneOutcome = tuples(verdictItems, verdictItems).forall(((i, j)) =>
    log[i].r == log[j].r implies log[i].approve == log[j].approve)

  // P5 LocksReleased: a participant holds a lock only for a pending root, and
  // a root stays pending only until the first verdict or notice for it after
  // its request.
  val LocksReleased = Parts.forall(p => {
    val s = parts.get(p)
    and {
      s.locks.forall(((c, r)) => s.pending.keys().contains(r)),
      s.pending.keys().forall(r =>
        log.indices().forall(i => (i > s.pending.get(r).since and i < s.pos) implies not(isVerdictFor(i, r)))),
    }
  })

  // P8 LocalSoundness: a participant writes only views its own checks passed.
  val LocalSoundness = Parts.forall(p => parts.get(p).applied.subseteq(parts.get(p).ok))

  val Safety = and { NoDoubleSpend, Agreement, Validity, OneOutcome, LocksReleased, LocalSoundness }

  // P7 EveryRequestSettles, under weak fairness of everything but submitting
  // and ticking: every request the mediator opened gets a verdict ordered,
  // and every participant eventually holds no lock and no pending request
  // (a pending request is a client still waiting for its outcome).
  def opened(r: str): bool = med.live.keys().contains(r)
  def hasVerdict(r: str): bool = log.indices().exists(i => isVerdictFor(i, r))
  def allVars = (log, now, submits, parts, med)
  temporal Fairness = and {
    weakFair(MRead, allVars),
    Parts.forall(p => weakFair(PRead(p), allVars)),
    Reqs.forall(r => weakFair(MBackstop(r), allVars)),
    weakFair(MOrderAny, allVars),
  }
  temporal Settles = Reqs.forall(r => opened(r).leadsTo(hasVerdict(r)))
  temporal Unlocks = always(eventually(Parts.forall(p =>
    parts.get(p).locks == Set() and parts.get(p).pending.keys() == Set())))
  temporal EveryRequestSettles = Fairness implies (Settles and Unlocks)
}
