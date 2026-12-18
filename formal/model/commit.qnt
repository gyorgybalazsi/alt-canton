// The commit rule of alt-canton's confirmation protocol, alone, in the
// message-soup style (issue #504).
//
// `confirm.qnt` models the whole protocol message by message: an ordered
// log, what each participant has read, the mediator's tally. This model keeps
// only the rule that turns votes into a verdict: piece 6's per-party threshold
// (`Vote::count`) and the mediator's settling of a request
// (`Aggregator::on_response`, `on_record_time`, `on_clock`). Every vote ever
// sent lives in one set, the soup, and the mediator's approve and reject are
// single steps guarded by counts over it.
//
// The soup forgets the order votes arrive in, and a Byzantine host may send
// both an approve and a reject for one view, so each count can take either.
// The model therefore allows every order the sequencer could give the votes,
// and more: a property that holds here holds for every arrival order.
//
// Honest hosts agree: each votes approve exactly when the view is valid, and
// none abstains. In the code an honest host abstains on a view it cannot
// judge, and honest hosts can disagree (a lock conflict on one of them), and
// `Vote::count` counts both toward its unreachable reject, as Canton does.
// So `NoVeto` speaks only of requests whose honest hosts all approve.
//
// The configuration is chosen in the initial state: each party's hosts, its
// threshold and which hosts are Byzantine, and which views are valid. One check
// covers every choice up to the size of Hosts.
module commit {

  // ---------------------------------------------------------------------
  // Configuration
  // ---------------------------------------------------------------------

  // The participants a party may be hosted on.
  const Hosts: Set[str]
  // Confirming parties, one request's views, and each view's confirming
  // parties.
  const Parties: Set[str]
  const Views: Set[str]
  const ConfParties: str -> Set[str]

  // Sabotage switches, false in a real configuration (README.md).
  const SabFirstHost: bool    // approve a party on its first approving host
  const SabRejectAny: bool    // reject a party on its first rejecting host

  // ---------------------------------------------------------------------
  // State
  // ---------------------------------------------------------------------

  // One vote: a host approves or rejects a view, for every confirming party
  // of that view it hosts (a response entry names them all).
  type Vote = { view: str, host: str, approve: bool }


  // The configuration, chosen once in the initial state and never changed.
  var hostsOf: str -> Set[str]
  var threshold: str -> int
  var byzantine: Set[str]
  var valid: Set[str]
  // The soup: every vote ever sent.
  var soup: Set[Vote]
  // The request's verdict: "none" until the mediator settles it, then
  // "approve", "reject" (by the votes) or "timeout" (its deadline or backstop).
  var verdict: str

  // ---------------------------------------------------------------------
  // Helpers
  // ---------------------------------------------------------------------

  pure def nonEmpty(s: Set[a]): Set[Set[a]] = s.powerset().exclude(Set(Set()))

  def confirmers(v: str): Set[str] = ConfParties.get(v).map(q => hostsOf.get(q)).flatten()
  def honest(h: str): bool = not(byzantine.contains(h))

  // The distinct hosts of q whose vote on v in the soup says `approve`.
  def count(v: str, q: str, approve: bool): int =
    hostsOf.get(q).filter(h => soup.contains({ view: v, host: h, approve: approve })).size()

  // `Vote::count`: a party settles as approving at its threshold of approving
  // hosts, and as rejecting at its threshold of rejecting hosts or once its
  // threshold is out of reach.
  def need(q: str): int = if (SabFirstHost) 1 else threshold.get(q)
  def approves(v: str, q: str): bool = count(v, q, true) >= need(q)
  def rejects(v: str, q: str): bool = {
    val no = count(v, q, false)
    if (SabRejectAny) no >= 1
    else no >= threshold.get(q) or no + threshold.get(q) > hostsOf.get(q).size()
  }

  // ---------------------------------------------------------------------
  // Initial state: the configuration
  // ---------------------------------------------------------------------

  action init = {
    nondet hosts = Parties.setOfMaps(nonEmpty(Hosts)).oneOf()
    nondet thresholds = Parties.setOfMaps(1.to(Hosts.size())).oneOf()
    nondet byz = Hosts.powerset().oneOf()
    nondet good = Views.powerset().oneOf()
    all {
      Parties.forall(q => thresholds.get(q) <= hosts.get(q).size()),
      hostsOf' = hosts,
      threshold' = thresholds,
      byzantine' = byz,
      valid' = good,
      soup' = Set(),
      verdict' = "none",
    }
  }

  // ---------------------------------------------------------------------
  // Actions
  // ---------------------------------------------------------------------

  // An honest host votes once on each view it confirms: approve exactly when
  // the view is valid. Its guards add nothing a Byzantine vote could not (the
  // soup is a set, and `count` filters by host), so deleting one breaks no
  // row; they keep the action readable as the honest behaviour.
  action HonestVote(h: str, v: str): bool = all {
    honest(h),
    confirmers(v).contains(h),
    not(soup.exists(x => x.view == v and x.host == h)),
    soup' = soup.union(Set({ view: v, host: h, approve: valid.contains(v) })),
    unchanged,
  }

  // A Byzantine host sends any vote on any view it confirms, both included.
  action ByzVote(h: str, v: str, b: bool): bool = all {
    byzantine.contains(h),
    confirmers(v).contains(h),
    soup' = soup.union(Set({ view: v, host: h, approve: b })),
    unchanged,
  }

  // The mediator approves once every confirming party of every view has
  // reached its threshold.
  action Approve = all {
    verdict == "none",
    Views.forall(v => ConfParties.get(v).forall(q => approves(v, q))),
    verdict' = "approve",
    soup' = soup,
    unchangedConfig,
  }

  // The mediator rejects once some confirming party of some view settles as
  // rejecting.
  action RejectByVotes = all {
    verdict == "none",
    Views.exists(v => ConfParties.get(v).exists(q => rejects(v, q))),
    verdict' = "reject",
    soup' = soup,
    unchangedConfig,
  }

  // The deadline or the backstop: a reject at any moment before a verdict.
  action Timeout = all {
    verdict == "none",
    verdict' = "timeout",
    soup' = soup,
    unchangedConfig,
  }

  action unchangedConfig = all {
    hostsOf' = hostsOf, threshold' = threshold, byzantine' = byzantine, valid' = valid,
  }
  action unchanged = all { verdict' = verdict, unchangedConfig }

  action step = any {
    nondet h = Hosts.oneOf()
    nondet v = Views.oneOf()
    any { HonestVote(h, v), nondet b = Bool.oneOf() ByzVote(h, v, b) },
    Approve,
    RejectByVotes,
    Timeout,
  }

  // ---------------------------------------------------------------------
  // Properties
  // ---------------------------------------------------------------------

  def byzOf(q: str): int = hostsOf.get(q).intersect(byzantine).size()
  def approved: bool = verdict == "approve"
  def rejectedByVotes: bool = verdict == "reject"

  // Global agreement's hypothesis, per view: some confirming party has fewer
  // Byzantine hosts than its threshold, so its honest hosts must carry it.
  def carried(v: str): bool = ConfParties.get(v).exists(q => byzOf(q) < threshold.get(q))

  // Safety: an approve never covers an invalid view that the hypothesis
  // covers. The checker tries every configuration, so this is the threshold
  // rule's safety bound: Byzantine hosts below the threshold.
  val Safe = approved implies Views.forall(v => carried(v) implies valid.contains(v))

  // No veto: the votes alone never reject a request whose views are all
  // valid, while every party's Byzantine hosts number below its threshold
  // and at most its hosts less its threshold. (Its deadline still can.)
  // Both halves are needed, because the rule rejects on either of two
  // counts: `threshold` reject votes, or so many that `threshold` approvals
  // can no longer come. `NoMinorityVeto` below shows the second half alone is
  // not enough, and `NoMajorityVeto` the first.
  def vetoProof: bool = Parties.forall(q =>
    byzOf(q) < threshold.get(q) and byzOf(q) <= hostsOf.get(q).size() - threshold.get(q))
  val NoVeto = (vetoProof and valid == Views) implies not(rejectedByVotes)

  // Validity, as in `confirm.qnt`'s P3: an approve only where every
  // confirming party reached its threshold of approving hosts in the soup.
  val Validity = approved implies
    Views.forall(v => ConfParties.get(v).forall(q => count(v, q, true) >= threshold.get(q)))

  val Commit = and { Safe, NoVeto, Validity }

  // Witnesses, each expected to be violated: an invalid view approved once a
  // party's Byzantine hosts reach its threshold, and a valid request vetoed
  // with no bound at all. `NoMinorityVeto` and `NoMajorityVeto` show which.
  val NoUnsafeApprove = approved implies valid == Views
  val NoVetoAtAll = (valid == Views) implies not(rejectedByVotes)

  // Witness, expected violated: with only the unreachable count in mind
  // (Byzantine hosts at most hosts less threshold), a party whose threshold
  // is at most half its hosts is still vetoed by `threshold` Byzantine
  // reject votes, through the rule's first count.
  def minorityProof: bool = Parties.forall(q => byzOf(q) <= hostsOf.get(q).size() - threshold.get(q))
  val NoMinorityVeto = (minorityProof and valid == Views) implies not(rejectedByVotes)

  // Witness, expected violated: with only the threshold count in mind
  // (Byzantine hosts below threshold), a party whose threshold is above half
  // its hosts is still vetoed once its Byzantine rejects put `threshold`
  // approvals out of reach, through the rule's second count.
  def belowThreshold: bool = Parties.forall(q => byzOf(q) < threshold.get(q))
  val NoMajorityVeto = (belowThreshold and valid == Views) implies not(rejectedByVotes)

  // `Validity` restates the `Approve` guard; it is there for the
  // `SabFirstHost` switch, which breaks it, not as a check on the code.
}
