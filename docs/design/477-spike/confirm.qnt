// Throwaway sizing spike for #477, ported line for line from Confirm.tla. Not the design's model.
module confirm {
  // ---- configuration (Confirm.cfg) ----
  pure val Parts: Set[str] = Set("p1", "p2")   // participants hosting the one signatory
  pure val Byz: Set[str] = Set()               // subset of Parts that may answer anything
  pure val Reqs: Set[str] = Set("r1", "r2")    // requests; each consumes the contract
  pure val Timeout: int = 2                    // confirmation timeout, record-time ticks
  pure val MaxTime: int = 4
  pure val OrderLocks: bool = false            // ordering refuses a second nullifier holder
  pure val MaxLog: int = 10                    // TLC's CONSTRAINT Len(log) <= 10
  pure val Honest: Set[str] = Parts.exclude(Byz)

  type Msg = { k: str, r: str, p: str, ok: bool, t: int }

  var log: List[Msg]
  var now: int
  var pos: str -> int
  var mpos: int
  var active: str -> bool          // the one contract, per participant store
  var locked: str -> Set[str]      // requests holding the participant lock
  var pending: str -> Set[str]
  var agg: str -> str              // none | open | done
  var verdict: str -> str          // none | approve | reject
  var held: Set[str]               // order-time nullifier holders
  var applied: str -> Set[str]     // requests p committed

  action init = all {
    log' = List(), now' = 0,
    pos' = Parts.mapBy(p => 0), mpos' = 0,
    active' = Parts.mapBy(p => true),
    locked' = Parts.mapBy(p => Set()),
    pending' = Parts.mapBy(p => Set()),
    agg' = Reqs.mapBy(r => "none"),
    verdict' = Reqs.mapBy(r => "none"),
    held' = Set(),
    applied' = Parts.mapBy(p => Set()),
  }

  def msg(k: str, r: str, p: str, ok: bool): Msg = { k: k, r: r, p: p, ok: ok, t: now }
  def isReq(m: Msg, r: str): bool = m.k == "req" and m.r == r
  def reqTime(r: str): int = log.select(m => isReq(m, r))[0].t

  action Submit(r: str): bool = all {
    not(log.indices().exists(i => isReq(log[i], r))),
    if (OrderLocks) held == Set() else true,
    log.length() < MaxLog,
    log' = log.append(msg("req", r, "", false)),
    held' = if (OrderLocks) held.union(Set(r)) else held,
    now' = now, pos' = pos, mpos' = mpos, active' = active, locked' = locked,
    pending' = pending, agg' = agg, verdict' = verdict, applied' = applied,
  }

  action Tick = all {
    now < MaxTime, now' = now + 1,
    log' = log, pos' = pos, mpos' = mpos, active' = active, locked' = locked,
    pending' = pending, agg' = agg, verdict' = verdict, held' = held, applied' = applied,
  }

  // An honest participant reads its next delivery.
  action Read(p: str): bool = all {
    Honest.contains(p), pos.get(p) < log.length(),
    val m = log[pos.get(p)]
    all {
      pos' = pos.set(p, pos.get(p) + 1),
      if (m.k == "req") {
        val ok = active.get(p) and locked.get(p) == Set()
        all {
          log.length() < MaxLog,
          locked' = if (ok) locked.set(p, Set(m.r)) else locked,
          pending' = pending.setBy(p, s => s.union(Set(m.r))),
          log' = log.append(msg("resp", m.r, p, ok)),
          active' = active, applied' = applied,
        }
      } else if (m.k == "verdict") all {
        if (pending.get(p).contains(m.r) and m.ok) all {
          active' = active.set(p, false),
          applied' = applied.setBy(p, s => s.union(Set(m.r))),
        } else all { active' = active, applied' = applied },
        locked' = locked.setBy(p, s => s.exclude(Set(m.r))),
        pending' = pending.setBy(p, s => s.exclude(Set(m.r))),
        log' = log,
      } else all {
        log' = log, active' = active, locked' = locked, pending' = pending, applied' = applied,
      },
    },
    now' = now, mpos' = mpos, agg' = agg, verdict' = verdict, held' = held,
  }

  // A Byzantine participant answers anything for any request it has seen ordered.
  action ByzAnswer(p: str, r: str, ok: bool): bool = all {
    Byz.contains(p),
    log.indices().exists(i => isReq(log[i], r)),
    log.length() < MaxLog,
    log' = log.append(msg("resp", r, p, ok)),
    now' = now, pos' = pos, mpos' = mpos, active' = active, locked' = locked,
    pending' = pending, agg' = agg, verdict' = verdict, held' = held, applied' = applied,
  }

  action Decide(r: str, ok: bool): bool = all {
    log.length() < MaxLog,
    verdict' = verdict.set(r, if (ok) "approve" else "reject"),
    agg' = agg.set(r, "done"),
    log' = log.append(msg("verdict", r, "", ok)),
    held' = held.exclude(Set(r)),
  }

  action MKeep = all { log' = log, verdict' = verdict, held' = held, agg' = agg }

  // The mediator reads its next delivery and may decide.
  action MRead = all {
    mpos < log.length(),
    val m = log[mpos]
    all {
      mpos' = mpos + 1,
      if (m.k == "req" and agg.get(m.r) == "none")
        all { agg' = agg.set(m.r, "open"), log' = log, verdict' = verdict, held' = held }
      else if (m.k == "resp" and agg.get(m.r) == "open" and m.t <= reqTime(m.r) + Timeout)
        if (not(m.ok)) Decide(m.r, false)
        else if (Parts.forall(p => log.slice(0, mpos + 1).indices()
                   .exists(i => log[i].k == "resp" and log[i].r == m.r and log[i].p == p and log[i].ok)))
          Decide(m.r, true)
        else MKeep
      else MKeep,
    },
    now' = now, pos' = pos, active' = active, locked' = locked, pending' = pending, applied' = applied,
  }

  action MTimeout(r: str): bool = all {
    agg.get(r) == "open", now > reqTime(r) + Timeout,
    Decide(r, false),
    now' = now, pos' = pos, mpos' = mpos, active' = active, locked' = locked,
    pending' = pending, applied' = applied,
  }

  action step = any {
    nondet r = Reqs.oneOf()
    any { Submit(r), MTimeout(r) },
    Tick,
    MRead,
    nondet p = Parts.oneOf()
    Read(p),
    all {
      Byz != Set(),
      nondet p = Byz.oneOf()
      nondet r = Reqs.oneOf()
      nondet ok = Set(true, false).oneOf()
      ByzAnswer(p, r, ok),
    },
  }

  // ---- properties ----
  val NoDoubleSpend = Honest.forall(p => applied.get(p).size() <= 1)
  val Agreement = tuples(Honest, Honest, Reqs).forall(((p, q, r)) =>
    (applied.get(p).contains(r) and pos.get(q) == log.length() and pending.get(q) == Set())
      implies (applied.get(q).contains(r)
               or not(log.slice(0, pos.get(q)).indices().exists(i => isReq(log[i], r)))))
  val Safety = NoDoubleSpend and Agreement
}
