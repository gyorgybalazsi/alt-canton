// The confirmation protocol of alt-canton, stages M1 and M2 of issue #477.
//
// One domain; parties hosted on one participant or several, each with a
// threshold of approving hosts (piece 6), and the overrule rule (H9); the
// participants' in-flight locks (step 7's check 8); the mediator's
// record-time deadline and its wall-clock backstop; the verdict and its
// apply; the mediator's settled roots (a replayed root draws its first
// outcome again); Byzantine participants, which may answer anything; and a
// submitter that may order a request without its informee tree and send the
// tree later, or never.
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

  // Participants, and the Byzantine ones among them. A Byzantine participant
  // reads nothing and writes nothing the properties look at; it may answer
  // anything for any view it confirms, once per request, at any time after
  // the request is ordered (`ByzRespond`).
  const Parts: Set[str]
  const Byzantine: Set[str]
  // Confirming parties, the participants that host each one with a
  // confirming permission, and how many of those must approve (piece 6's
  // threshold, `Vote::count`). A configuration with one host per party names
  // each party after its host, at threshold 1.
  const Parties: Set[str]
  const HostsOf: str -> Set[str]
  const Threshold: str -> int
  // Contracts, and the participants whose stores hold each one (its
  // stakeholders' hosts). Every contract starts active in each such store,
  // except the (participant, contract) pairs in Drifted, whose store already
  // shows it archived: a store that drifted from its co-hosts'.
  const Contracts: Set[str]
  const Holders: str -> Set[str]
  const Drifted: Set[(str, str)]
  // Requests (each one root hash) and their views. A view consumes some
  // contracts, goes to its recipients (the hosts of its informees), and needs
  // each of its confirming parties to reach its threshold.
  const Reqs: Set[str]
  const ViewsOf: str -> Set[str]
  const Consumes: str -> Set[str]
  const Recipients: str -> Set[str]
  const ConfParties: str -> Set[str]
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
  // The (participant, view) pairs whose checks may fail overrulably: root
  // authorization or grounding (checks 5 and 6), which an approve overrules
  // (H9, `confirm::overrulable`). Honest hosts can disagree there, because
  // the gap rule reads which parties each one hosts.
  const Overrule: Set[(str, str)]
  // Whether the submitter may order a request without its informee tree
  // (`SubmitNoTree`), and send the tree later in an item of its own
  // (`SendTree`), or never: expected failure E1 (README.md).
  const TreeLess: bool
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
  const SabFirstHost: bool     // the mediator settles a party on its first host's approve
  const SabNoOverrule: bool    // an outvoted host discards a view that failed only overrulably
  const SabNoOvrLock: bool     // a view that failed only overrulably takes no lock

  // ---------------------------------------------------------------------
  // Types and state
  // ---------------------------------------------------------------------

  // One ordered item. `kind` is "req" (a request: the views to their
  // recipients and, when `tree` holds, the informee tree to the mediator),
  // "tree" (a tree sent after its request, read by the mediator alone),
  // "resp" (a confirmation response: one vote per view, for every confirming
  // party of that view its sender hosts) or "verdict" (the mediator's batch:
  // an addressed verdict per recipient in `to`, and the settlement notice to
  // everyone). A replay of an approved root orders the notice alone
  // (`noticeOnly`).
  type Item = {
    kind: str, r: str, from: str, t: int, tree: bool,
    votes: Set[(str, bool)],
    approve: bool, noticeOnly: bool, to: Set[str],
  }

  // A participant's in-memory record of one request it read
  // (`apply::Pending`): the views whose checks passed, the views that failed
  // only overrulably (written on an approve, H9), the views it rejected, and
  // the log position of the request.
  type Pend = { passed: Set[str], ovr: Set[str], failed: Set[str], since: int }

  type PState = {
    pos: int,                     // next log position to read
    archived: Set[str],           // contracts its store shows as archived
    locks: Set[(str, str)],       // (contract, root): `LockRegistry`
    pending: str -> Pend,         // by root
    // History, read only by the properties.
    ok: Set[(str, str)],          // (root, view) its own checks passed
    ovr: Set[(str, str)],         // (root, view) that failed only overrulably
    local: Set[(str, str)],       // (root, view) that failed for a local reason
    applied: Set[(str, str)],     // (root, view) it wrote
    warned: Set[(str, str)],      // (root, view) it discarded with a warning
  }

  // One live aggregation (`mediator::Aggregator`).
  type Agg = {
    t: int,                       // the tree's record time
    awaited: str -> Set[str],     // view -> confirming parties not yet settled as approving
    answered: Set[(str, str, bool)], // (view, host, approve) already counted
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

  pure val Honest: Set[str] = Parts.exclude(Byzantine)
  // The participants that confirm for some confirming party of view v.
  pure def Confirmers(v: str): Set[str] = ConfParties.get(v).map(q => HostsOf.get(q)).flatten()

  pure def reqTo(r: str): Set[str] = ViewsOf.get(r).map(v => Recipients.get(v)).flatten()
  pure def viewsAt(r: str, p: str): Set[str] = ViewsOf.get(r).filter(v => Recipients.get(v).contains(p))
  pure def held(p: str, c: str): bool = Holders.get(c).contains(p)
  pure def heldConsumed(p: str, v: str): Set[str] = Consumes.get(v).filter(c => held(p, c))

  pure val noVotes: Set[(str, bool)] = Set()
  pure def mkItem(kind: str, r: str, from: str, t: int): Item =
    { kind: kind, r: r, from: from, t: t, tree: true, votes: noVotes, approve: false, noticeOnly: false, to: Set() }

  def isVerdictFor(i: int, r: str): bool = log[i].kind == "verdict" and log[i].r == r

  // ---------------------------------------------------------------------
  // Initial state
  // ---------------------------------------------------------------------

  action init = all {
    log' = List(),
    now' = 0,
    submits' = Reqs.mapBy(r => 0),
    parts' = Parts.mapBy(p => {
      pos: 0, archived: Contracts.filter(c => Drifted.contains((p, c))), locks: Set(), pending: Map(),
      ok: Set(), ovr: Set(), local: Set(), applied: Set(), warned: Set(),
    }),
    med' = { pos: 0, live: Map(), settled: Map(), outbox: List() },
  }

  // ---------------------------------------------------------------------
  // Actions
  // ---------------------------------------------------------------------

  // `Submit`: a participant orders a request (`submission`, through the
  // router). Every view and the tree are sent, and the tree reaches the
  // mediator.
  action Submit(r: str): bool = all {
    submits.get(r) < MaxSubmits,
    log' = log.append(mkItem("req", r, "submitter", now)),
    submits' = submits.setBy(r, n => n + 1),
    now' = now, parts' = parts, med' = med,
  }

  // A dishonest submitter orders the views without the informee tree.
  // Nothing in the code stops it: the sequencer orders what it is given.
  action SubmitNoTree(r: str): bool = all {
    TreeLess,
    submits.get(r) < MaxSubmits,
    log' = log.append({ ...mkItem("req", r, "submitter", now), tree: false }),
    submits' = submits.setBy(r, n => n + 1),
    now' = now, parts' = parts, med' = med,
  }

  // ... and may send the tree later, once, in an item of its own that only
  // the mediator reads.
  action SendTree(r: str): bool = all {
    TreeLess,
    log.indices().exists(i => log[i].kind == "req" and log[i].r == r and not(log[i].tree)),
    not(log.indices().exists(i => log[i].kind == "tree" and log[i].r == r)),
    log' = log.append(mkItem("tree", r, "submitter", now)),
    submits' = submits, now' = now, parts' = parts, med' = med,
  }

  // A Byzantine participant answers for any views it confirms, approving or
  // rejecting each as it likes, once per request, at any time after the
  // request is ordered. (Once is enough in the configurations that have a
  // Byzantine host, where each request has one view with one confirming
  // party: the mediator counts only a host's first vote on a view. With
  // several views, a host could also split its votes over time, one before
  // the deadline and one after; the model leaves that out.)
  action ByzRespond(p: str, r: str): bool = {
    val vs = ViewsOf.get(r).filter(v => Confirmers(v).contains(p))
    all {
      Byzantine.contains(p),
      vs != Set(),
      log.indices().exists(i => log[i].kind == "req" and log[i].r == r),
      not(log.indices().exists(i => log[i].kind == "resp" and log[i].r == r and log[i].from == p)),
      nondet said = vs.powerset().exclude(Set(Set())).oneOf()
      nondet yes = said.powerset().oneOf()
      all {
        log' = log.append({ ...mkItem("resp", r, p, now), votes: said.map(v => (v, yes.contains(v))) }),
        submits' = submits, now' = now, parts' = parts, med' = med,
      },
    }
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
  // root (check 8), and a local failure may reject it besides; these block.
  // A view in Overrule may also fail root authorization or grounding, which
  // an approve overrules (H9). It locks the contracts it holds that the
  // writable views (passed, or failed only overrulably) consume, records a
  // `Pending`, and answers for the views it confirms: approve only for a view
  // that passed.
  action ReadRequest(p: str, i: int, m: Item): bool = {
    val s = parts.get(p)
    val mine = viewsAt(m.r, p)
    val confirms = mine.filter(v => Confirmers(v).contains(p))
    if (s.pending.keys().contains(m.r)) all {
      // The refusal: a reject for every view it confirms.
      log' = if (confirms == Set()) log
             else log.append({ ...mkItem("resp", m.r, p, now), votes: confirms.map(v => (v, false)) }),
      parts' = parts.set(p, { ...s, pos: i + 1 }),
    } else {
      nondet localFails = (if (LocalFail) mine.exclude(confirms).powerset() else Set(Set())).oneOf()
      nondet ovrFails = mine.filter(v => Overrule.contains((p, v))).powerset().oneOf()
      val unblocked = mine.filter(v => and {
        heldConsumed(p, v).forall(c => not(s.archived.contains(c))),
        SabNoCheck8 or heldConsumed(p, v).forall(c =>
          not(s.locks.exists(((lc, lr)) => lc == c and lr != m.r))),
        not(localFails.contains(v)),
      })
      val passed = unblocked.exclude(ovrFails)
      val ovr = unblocked.intersect(ovrFails)
      val failed = mine.exclude(unblocked)
      val locking = if (SabNoOvrLock) passed else unblocked
      val newLocks = if (SabNoCheck8) Set()
                     else locking.map(v => heldConsumed(p, v).map(c => (c, m.r))).flatten()
      all {
        log' = if (confirms == Set()) log
               else log.append({ ...mkItem("resp", m.r, p, now),
                                 votes: confirms.map(v => (v, passed.contains(v))) }),
        parts' = parts.set(p, { ...s,
          pos: i + 1,
          locks: s.locks.union(newLocks),
          pending: s.pending.put(m.r, { passed: passed, ovr: ovr, failed: failed, since: i }),
          ok: s.ok.union(passed.map(v => (m.r, v))),
          ovr: s.ovr.union(ovr.map(v => (m.r, v))),
          local: s.local.union(localFails.map(v => (m.r, v))),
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
      val writable = if (SabNoOverrule) pd.passed else pd.passed.union(pd.ovr)
      val written = if (SabWriteFailed) writable.union(pd.failed) else writable
      all {
        log' = log,
        parts' = parts.set(p, if (not(writes)) released else { ...released,
          archived: released.archived.union(written.map(v => heldConsumed(p, v)).flatten()),
          applied: released.applied.union(written.map(v => (m.r, v))),
          warned: released.warned.union(pd.ovr.union(pd.failed).exclude(written).map(v => (m.r, v))),
        }),
      }
    }
  }

  // Whether participant p acts on item i: a request with a view for it, or a
  // verdict batch, whose settlement notice goes to everyone. A Byzantine
  // participant reads nothing.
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
      Honest.contains(p),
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
  // notice alone); a new root opens an aggregation, whose deadline counts
  // from the record time of the item that carried the tree.
  pure def onTree(ms: MState, m: Item): MState =
    if (ms.live.keys().contains(m.r)) ms
    else if (ms.settled.keys().contains(m.r)) {
      val approved = ms.settled.get(m.r) or SabReplayFlip
      { ...ms, outbox: ms.outbox.append(
          { r: m.r, approve: approved, noticeOnly: approved, to: if (approved) Set() else reqTo(m.r) }) }
    } else { ...ms, live: ms.live.put(m.r, {
      t: m.t,
      awaited: ViewsOf.get(m.r).mapBy(v => ConfParties.get(v)),
      answered: Set(),
      to: reqTo(m.r),
    }) }

  // `MediatorCount`: `Aggregator::on_response` and `Vote::count`. A host's
  // second vote on a view is ignored (`Duplicate`). Each awaited party of a
  // view settles as approving at `Threshold` approving hosts, and as
  // rejecting at `Threshold` rejecting hosts or once its threshold is out of
  // reach; a rejecting party settles the request, and the last awaited party
  // to approve settles it as approved. A party already settled counts
  // nothing more.
  pure def thresholdOf(q: str): int = if (SabFirstHost) 1 else Threshold.get(q)
  pure def votesFor(ans: Set[(str, str, bool)], v: str, q: str, ok: bool): int =
    HostsOf.get(q).filter(h => ans.contains((v, h, ok))).size()
  pure def onResponse(ms: MState, m: Item): MState =
    if (not(ms.live.keys().contains(m.r))) ms
    else {
      val a = ms.live.get(m.r)
      val fresh = m.votes.filter(((v, ok)) =>
        a.awaited.keys().contains(v) and Confirmers(v).contains(m.from)
        and not(a.answered.exists(((v2, h, b)) => v2 == v and h == m.from)))
      val ans = a.answered.union(fresh.map(((v, ok)) => (v, m.from, ok)))
      val rejected = fresh.exists(((v, ok)) => not(ok) and a.awaited.get(v).exists(q =>
        HostsOf.get(q).contains(m.from) and {
          val no = votesFor(ans, v, q, false)
          no >= thresholdOf(q) or no + thresholdOf(q) > HostsOf.get(q).size()
        }))
      if (rejected) decide(ms, m.r, false)
      else {
        val awaited = a.awaited.keys().mapBy(v =>
          a.awaited.get(v).filter(q => votesFor(ans, v, q, true) < thresholdOf(q)))
        val a2 = { ...a, awaited: awaited, answered: ans }
        val ms2 = { ...ms, live: ms.live.set(m.r, a2) }
        val done = if (SabAnyApprove) fresh.exists(((v, ok)) => ok)
                   else awaited.keys().forall(v => awaited.get(v) == Set())
        if (done) decide(ms2, m.r, true) else ms2
      }
    }

  // The mediator reads its next item. It never acts on its own verdicts.
  action MRead = all {
    med.pos < log.length(),
    val m = log[med.pos]
    val ms = timeouts({ ...med, pos: med.pos + 1 }, m.t)
    med' = if ((m.kind == "req" and m.tree) or m.kind == "tree") onTree(ms, m)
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
    any { Submit(r), MBackstop(r), SubmitNoTree(r), SendTree(r) },
    Tick,
    nondet p = Parts.oneOf()
    any { PRead(p), nondet r = Reqs.oneOf() ByzRespond(p, r) },
    MRead,
    MOrderAny,
  }

  // ---------------------------------------------------------------------
  // Properties
  // ---------------------------------------------------------------------

  def verdictItems: Set[int] = log.indices().filter(i => log[i].kind == "verdict")
  def approvedAt(i: int): bool = log[i].approve and not(log[i].noticeOnly)
  // The record time of the first item that carried r's tree to the mediator.
  def firstTreeTime(r: str): int =
    log.indices().filter(i => log[i].r == r and (log[i].kind == "tree" or (log[i].kind == "req" and log[i].tree)))
       .fold(MaxTime + 1, (acc, i) => if (log[i].t < acc) log[i].t else acc)

  // P1 NoDoubleSpend: no honest participant writes two requests that consume
  // the same contract it holds.
  val NoDoubleSpend = Honest.forall(p => {
    val ap = parts.get(p).applied
    tuples(ap, ap).forall(((x, y)) =>
      x._1 == y._1 or
      heldConsumed(p, x._2).intersect(heldConsumed(p, y._2)) == Set())
  })

  // Why an honest participant may discard a view of an approved request, with
  // a warning: the view failed for a local reason (a package it lacks), or it
  // was outvoted on a blocking failure (expected failure E4, #493). A view
  // that failed only overrulably is written instead (H9).
  def namedDiscard(p: str, r: str, v: str): bool = {
    val s = parts.get(p)
    s.warned.contains((r, v)) and
      (s.local.contains((r, v)) or (Confirmers(v).contains(p) and not(s.ovr.contains((r, v)))))
  }

  // P2 Agreement: an honest participant that has read an approving verdict
  // addressed to it wrote every view of that request it received, or
  // discarded it for one of the named reasons above. Writing nothing, in
  // silence or with any other warning, is the violation.
  val Agreement = verdictItems.forall(i =>
    approvedAt(i) implies log[i].to.intersect(Honest).forall(p =>
      parts.get(p).pos > i implies viewsAt(log[i].r, p).forall(v =>
        parts.get(p).applied.contains((log[i].r, v)) or namedDiscard(p, log[i].r, v))))

  // E4's witness: no honest host discards a view of an approved request as an
  // outvoted confirmer. Expected to fail where a host's store drifted (`e4`),
  // until #493 makes an outvoted host write what its co-hosts approved.
  val NoOutvotedDiscard = Honest.forall(p =>
    parts.get(p).warned.forall(((r, v)) => not(Confirmers(v).contains(p))))

  // P3 Validity: an approving verdict exists only if every confirming party
  // of every view reached its threshold of approves from distinct confirming
  // hosts, each in a response ordered no later than the deadline; and an
  // honest participant writes a view only under an approving verdict.
  val Validity = and {
    verdictItems.forall(i => approvedAt(i) implies {
      val r = log[i].r
      ViewsOf.get(r).forall(v => ConfParties.get(v).forall(q =>
        HostsOf.get(q).filter(h =>
          log.indices().exists(j => j < i and log[j].kind == "resp" and log[j].r == r
            and log[j].from == h and log[j].votes.contains((v, true))
            and log[j].t <= firstTreeTime(r) + Timeout)).size() >= Threshold.get(q)))
    }),
    Honest.forall(p => parts.get(p).applied.forall(((r, v)) =>
      verdictItems.exists(i => log[i].r == r and approvedAt(i)))),
  }

  // P4 OneOutcome: every verdict and notice ordered for one root carries the
  // same outcome. (The model keeps settled roots for ever: no window, cap or restart.)
  val OneOutcome = tuples(verdictItems, verdictItems).forall(((i, j)) =>
    log[i].r == log[j].r implies log[i].approve == log[j].approve)

  // P5 LocksReleased: an honest participant holds a lock only for a pending
  // root, and a root stays pending only until the first verdict or notice for
  // it after its request.
  val LocksReleased = Honest.forall(p => {
    val s = parts.get(p)
    and {
      s.locks.forall(((c, r)) => s.pending.keys().contains(r)),
      s.pending.keys().forall(r =>
        log.indices().forall(i => (i > s.pending.get(r).since and i < s.pos) implies not(isVerdictFor(i, r)))),
    }
  })

  // P8 LocalSoundness: an honest participant writes only views its own checks
  // passed, or that failed only overrulably (H9).
  val LocalSoundness = Honest.forall(p =>
    parts.get(p).applied.subseteq(parts.get(p).ok.union(parts.get(p).ovr)))

  val Safety = and { NoDoubleSpend, Agreement, Validity, OneOutcome, LocksReleased, LocalSoundness }

  // Safety without P2, for a configuration that breaks global agreement's
  // hypothesis on purpose (`byz`): the other properties must still hold.
  val SafetyButAgreement = and { NoDoubleSpend, Validity, OneOutcome, LocksReleased, LocalSoundness }

  // P7 EveryRequestSettles, under weak fairness of everything but submitting,
  // ticking, sending a late tree and a Byzantine answer: every request the
  // mediator opened gets a verdict ordered, and every honest participant
  // eventually holds no lock and no pending request (a pending request is a
  // client still waiting for its outcome).
  def opened(r: str): bool = med.live.keys().contains(r)
  def hasVerdict(r: str): bool = log.indices().exists(i => isVerdictFor(i, r))
  def allVars = (log, now, submits, parts, med)
  temporal Fairness = and {
    weakFair(MRead, allVars),
    Honest.forall(p => weakFair(PRead(p), allVars)),
    Reqs.forall(r => weakFair(MBackstop(r), allVars)),
    weakFair(MOrderAny, allVars),
  }
  temporal Settles = Reqs.forall(r => opened(r).leadsTo(hasVerdict(r)))
  temporal Unlocks = always(eventually(Honest.forall(p =>
    parts.get(p).locks == Set() and parts.get(p).pending.keys() == Set())))
  temporal EveryRequestSettles = Fairness implies (Settles and Unlocks)
}
