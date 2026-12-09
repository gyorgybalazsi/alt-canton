//! The synchronizer router: which domain a transaction orders on, and which of
//! its inputs move there first. The design is
//! `docs/superpowers/specs/2026-12-03-altcanton-synchronizer-router-design.md`
//! (G1 to G10).
//!
//! **Reimplemented from Canton**, read 2026-12-03 at `3694e3f`, under
//! `community/participant/src/main/scala/com/digitalasset/canton/participant/protocol/submission/routing/`:
//! `TransactionRoutingProcessor.selectRoutingSynchronizer` and
//! `isMultiSynchronizerTx`, `AdmissibleSynchronizersComputation.forParties`,
//! `SynchronizerSelector.forSingleSynchronizer` and `forMultiSynchronizer`,
//! `SynchronizerRankComputation.compute` and
//! `findReaderThatCanReassignContract`, and the ordering in
//! `ledger-api-core/.../SynchronizerRank.scala`.
//!
//! **This module decides and moves nothing.** It reads one topology snapshot
//! per domain, at this node's applied head (G10), and answers a [`Rank`]: the
//! target and the moves. `submission.rs` runs the moves and orders the
//! transaction. The moves are separate, earlier commits; nothing is atomic
//! across domains.

use altcanton_model::{ContractId, DomainId, PartyId, Topology};
use altcanton_validation::{Informee, Role, View};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use tonic::Status;

/// What the router reads of one input contract: where this node's store holds
/// it, and its stakeholders.
#[derive(Clone, Debug)]
pub struct Input {
    pub contract_id: ContractId,
    pub domain: DomainId,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
}

impl Input {
    fn stakeholders(&self) -> BTreeSet<PartyId> {
        self.signatories.iter().chain(&self.observers).cloned().collect()
    }
}

/// One contract to reassign before the transaction: from `source` to the
/// rank's target, submitted by `reader`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    pub contract_id: ContractId,
    pub reader: PartyId,
    pub source: DomainId,
}

/// A candidate target and what choosing it costs. Canton's `SynchronizerRank`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rank {
    pub target: DomainId,
    pub priority: i32,
    /// In contract-id order.
    pub moves: Vec<Move>,
    /// Canton's batch count: distinct `(reader, source, stakeholders)` groups.
    /// Here each contract moves in its own reassignment (G5), and the rank is
    /// still computed over Canton's batches, so the target chosen is Canton's.
    pub batches: usize,
}

impl Rank {
    /// `SynchronizerRank.synchronizerRanking`: **priority first**, higher wins;
    /// then fewer batches, then fewer contracts, then the domain id. The least
    /// key is the best rank.
    pub fn key(&self) -> (Reverse<i32>, usize, usize, &DomainId) {
        (Reverse(self.priority), self.batches, self.moves.len(), &self.target)
    }
}

/// One submission, as the router sees it.
pub struct Request<'a> {
    /// This node's id.
    pub node: &'a str,
    pub submitters: &'a [PartyId],
    /// Every informee of the transaction ([`informees_of`]).
    pub informees: &'a BTreeSet<PartyId>,
    /// Every input contract, with the domain this node's store holds it on.
    pub inputs: &'a [Input],
    /// The client's named domain, Canton's prescribed synchronizer (G3).
    pub prescribed: Option<&'a DomainId>,
    /// Every domain this node orders on, with its priority (G2).
    pub priorities: &'a BTreeMap<DomainId, i32>,
    /// Domains where the transaction cannot run, and why: today, code some
    /// recipient there has not vetted (code identity C5). Canton's
    /// `UsableSynchronizers` filter, which drops such a domain from the
    /// candidates and refuses it when it is the only one.
    pub unusable: &'a BTreeMap<DomainId, String>,
}

/// Every party a view of the transaction informs, subviews included.
pub fn informees_of(views: &[View]) -> BTreeSet<PartyId> {
    fn walk(v: &View, out: &mut BTreeSet<PartyId>) {
        out.extend(v.informees.iter().map(|i| i.party.clone()));
        for s in &v.subviews {
            walk(&s.view, out);
        }
    }
    let mut out = BTreeSet::new();
    for v in views {
        walk(v, &mut out);
    }
    out
}

/// The latest sequence, as `crate::topology::LATEST` reads it.
const LATEST: u64 = crate::topology::LATEST;

/// Why `domain` cannot take `req`, or `None` when it can.
/// `AdmissibleSynchronizersComputation.forParties`: **every submitter is hosted
/// on this node, and every informee somewhere.** Hosted here means this node may
/// submit for it (piece 6, H5), the rule `hosted_on` applied before the router.
/// A submitter this node cannot submit for keeps `hosted_on`'s
/// `INVALID_ARGUMENT`, as before the router. An informee no participant hosts
/// is the ledger's state, `FAILED_PRECONDITION`, as Canton's
/// `InvalidGivenCurrentSystemState` errors make it (`UnknownInformees`,
/// `NotAllInformeeAreOnSynchronizer`) and as `confirmation_request_signed` did
/// before the router. So is Canton's `UsableSynchronizers` filter.
fn inadmissible(req: &Request, domain: &DomainId, map: &Topology) -> Option<Status> {
    if let Some(s) = req.submitters.iter().find(|s| !map.may_submit(s, req.node, LATEST)) {
        return Some(Status::invalid_argument(format!("this participant does not host party {} on domain \
            {domain} with permission to submit", s.0)));
    }
    if let Some(i) = req.informees.iter().find(|i| !places(map, i)) {
        return Some(Status::failed_precondition(format!(
            "domain {domain}'s topology places no participant for informee {}", i.0)));
    }
    req.unusable.get(domain).map(|why| Status::failed_precondition(format!("domain {domain}: {why}")))
}

fn places(map: &Topology, party: &PartyId) -> bool {
    map.hosts_of(party, LATEST).is_some_and(|h| !h.is_empty())
}

/// Route one transaction. `maps` holds a snapshot of every domain in
/// `req.priorities`. The answer's target is a domain this node orders on, and
/// its moves are the inputs not already there.
pub fn route(req: &Request, maps: &BTreeMap<DomainId, Topology>) -> Result<Rank, Status> {
    let empty = Topology::default();
    let map = |d: &DomainId| maps.get(d).unwrap_or(&empty);
    let priority = |d: &DomainId| req.priorities.get(d).copied().unwrap_or(0);

    // `checkValidityOfMultiSynchronizer`, and before 2a's rule: an input on a
    // domain this node does not read can be neither used nor moved from here.
    let held: BTreeSet<&DomainId> = req.inputs.iter().map(|i| &i.domain).collect();
    if let Some(i) = req.inputs.iter().find(|i| !req.priorities.contains_key(&i.domain)) {
        return Err(Status::failed_precondition(format!(
            "contract {} sits on domain {}, which this participant does not order on",
            i.contract_id.0, i.domain)));
    }
    if let Some(p) = req.prescribed && !req.priorities.contains_key(p) {
        return Err(Status::invalid_argument(format!("this participant does not order on domain {p}")));
    }
    let reasons: BTreeMap<&DomainId, Option<Status>> = req.priorities.keys()
        .map(|d| (d, inadmissible(req, d, map(d)))).collect();
    let admissible: Vec<&DomainId> = reasons.iter()
        .filter_map(|(d, why)| why.is_none().then_some(*d)).collect();
    let refuse = |d: &DomainId| reasons[d].clone().expect("refused only when inadmissible");

    // `isMultiSynchronizerTx`: inputs on two domains, a prescribed domain the
    // inputs are not on, or one input domain that cannot place every informee.
    // A transaction with no inputs never is.
    let multi = held.len() >= 2
        || req.prescribed.is_some_and(|p| held.iter().any(|d| *d != p))
        || held.iter().any(|d| req.informees.iter().any(|i| !places(map(d), i)));

    if !multi {
        // `forSingleSynchronizer`: the prescribed domain, else the inputs'
        // domain, else the best admissible one by priority, then id.
        let target = match (req.prescribed, held.iter().next()) {
            (Some(p), _) => p.clone(),
            (None, Some(d)) => (*d).clone(),
            (None, None) => admissible.iter().min_by_key(|d| (Reverse(priority(d)), **d))
                .map(|d| (*d).clone())
                .ok_or_else(|| none_admissible(&reasons))?,
        };
        if reasons[&target].is_some() {
            return Err(refuse(&target));
        }
        return Ok(Rank { priority: priority(&target), target, moves: vec![], batches: 0 });
    }

    // `forMultiSynchronizer`.
    if let Some(p) = req.prescribed {
        if reasons[p].is_some() {
            return Err(refuse(p));
        }
        return rank(req, p, priority(p), maps).map_err(Status::failed_precondition);
    }
    if admissible.is_empty() {
        return Err(none_admissible(&reasons));
    }
    let mut failed = Vec::new();
    let mut best: Option<Rank> = None;
    for d in admissible {
        match rank(req, d, priority(d), maps) {
            Ok(r) => if best.as_ref().is_none_or(|b| r.key() < b.key()) { best = Some(r) },
            Err(why) => failed.push(format!("{d}: {why}")),
        }
    }
    best.ok_or_else(|| Status::failed_precondition(format!(
        "no domain can take every input of this transaction: {}", failed.join("; "))))
}

/// No domain can take the transaction. With one domain the refusal is that
/// domain's own, code and all, as it was before the router.
fn none_admissible(reasons: &BTreeMap<&DomainId, Option<Status>>) -> Status {
    let why: Vec<&Status> = reasons.values().flatten().collect();
    if let [one] = why.as_slice() {
        return (*one).clone();
    }
    let code = if why.iter().all(|s| s.code() == tonic::Code::InvalidArgument) {
        tonic::Code::InvalidArgument
    } else {
        tonic::Code::FailedPrecondition
    };
    Status::new(code, format!("no domain this participant orders on can take this transaction: {}",
        why.iter().map(|s| s.message()).collect::<Vec<_>>().join("; ")))
}

/// `SynchronizerRankComputation.compute`: the moves `target` needs, each with
/// a reader that can make it, or why some input has none.
fn rank(req: &Request, target: &DomainId, priority: i32, maps: &BTreeMap<DomainId, Topology>)
    -> Result<Rank, String>
{
    let empty = Topology::default();
    let tgt = maps.get(target).unwrap_or(&empty);
    let mut moves = Vec::new();
    let mut batches = BTreeSet::new();
    for input in req.inputs.iter().filter(|i| &i.domain != target) {
        let src = maps.get(&input.domain).unwrap_or(&empty);
        let reader = reader_for(req, input, (src, &input.domain), (tgt, target))?;
        batches.insert((reader.clone(), input.domain.clone(), input.stakeholders()));
        moves.push(Move { contract_id: input.contract_id.clone(), reader, source: input.domain.clone() });
    }
    moves.sort_by(|a, b| a.contract_id.cmp(&b.contract_id));
    moves.dedup_by(|a, b| a.contract_id == b.contract_id);
    Ok(Rank { target: target.clone(), priority, moves, batches: batches.len() })
}

/// `findReaderThatCanReassignContract`: the first submitter, in party-id order,
/// that is a stakeholder of `input` and can reassign it from this node.
///
/// **Can reassign** is what `Reassign` checks before it orders: this node may
/// submit for the reader on both domains, and every signatory has enough hosts
/// on both (piece 6, H11). **An external reader is never chosen (G6)**: its
/// unassignment needs its own signature (piece 5-3, K13), which the router
/// cannot ask a wallet for. Canton's `checkSubmitter` would accept it.
fn reader_for(req: &Request, input: &Input, (src, source): (&Topology, &DomainId),
    (tgt, target): (&Topology, &DomainId)) -> Result<PartyId, String>
{
    let stakeholders = input.stakeholders();
    let readers: BTreeSet<&PartyId> = req.submitters.iter().filter(|s| stakeholders.contains(*s)).collect();
    let signatories: Vec<Informee> = input.signatories.iter().collect::<BTreeSet<_>>().into_iter()
        .map(|p| Informee { party: p.clone(), role: Role::Confirming }).collect();
    let mut why = Vec::new();
    for r in readers {
        if src.party_keys(r, LATEST).is_some() {
            why.push(format!("{} is external on {source}, and moves only through its own wallet", r.0));
        } else if !src.may_submit(r, req.node, LATEST) || !tgt.may_submit(r, req.node, LATEST) {
            why.push(format!("this participant may not submit for {} on both {source} and {target}", r.0));
        } else if let Err(e) = altcanton_validation::reassignment::check_reassigning_participants(
            &signatories, (src, LATEST), (tgt, LATEST))
        {
            why.push(e.to_string());
        } else {
            return Ok(r.clone());
        }
    }
    if why.is_empty() {
        why.push("no submitter is a stakeholder of it".to_string());
    }
    Err(format!("contract {} cannot move from {source} to {target}: {}", input.contract_id.0, why.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::topology::{Mapping, Op, Permission, TopologyTransaction};

    fn p(s: &str) -> PartyId { PartyId(s.into()) }
    fn d(s: &str) -> DomainId { DomainId::new(s).unwrap() }
    fn cid(s: &str) -> ContractId { ContractId(s.into()) }
    fn map(s: &str) -> Topology { Topology::parse(s).unwrap() }
    fn input(id: &str, domain: &str, sigs: &[&str], obs: &[&str]) -> Input {
        Input { contract_id: cid(id), domain: d(domain), signatories: sigs.iter().map(|s| p(s)).collect(),
            observers: obs.iter().map(|s| p(s)).collect() }
    }
    fn maps(pairs: &[(&str, &str)]) -> BTreeMap<DomainId, Topology> {
        pairs.iter().map(|(n, m)| (d(n), map(m))).collect()
    }
    fn prios(pairs: &[(&str, i32)]) -> BTreeMap<DomainId, i32> {
        pairs.iter().map(|(n, v)| (d(n), *v)).collect()
    }

    struct Case {
        submitters: Vec<PartyId>,
        informees: BTreeSet<PartyId>,
        inputs: Vec<Input>,
        prescribed: Option<DomainId>,
        priorities: BTreeMap<DomainId, i32>,
        unusable: BTreeMap<DomainId, String>,
    }

    impl Case {
        fn new(submitters: &[&str], informees: &[&str], inputs: Vec<Input>) -> Case {
            Case { submitters: submitters.iter().map(|s| p(s)).collect(),
                informees: informees.iter().map(|s| p(s)).collect(), inputs, prescribed: None,
                priorities: prios(&[("a", 0), ("b", 0)]), unusable: BTreeMap::new() }
        }
        fn named(mut self, n: &str) -> Case { self.prescribed = Some(d(n)); self }
        fn priorities(mut self, ps: &[(&str, i32)]) -> Case { self.priorities = prios(ps); self }
        fn route(&self, m: &BTreeMap<DomainId, Topology>) -> Result<Rank, Status> {
            route(&Request { node: "n1", submitters: &self.submitters, informees: &self.informees,
                inputs: &self.inputs, prescribed: self.prescribed.as_ref(), priorities: &self.priorities,
                unusable: &self.unusable }, m)
        }
    }

    const BOTH: [(&str, &str); 2] = [("a", "alice=n1,bob=n2"), ("b", "alice=n1,bob=n2")];

    /// **Inputs on one domain that places every informee stay there**, with no
    /// moves, whatever the priorities say.
    #[test]
    fn inputs_on_one_domain_route_there_without_moves() {
        let c = Case::new(&["alice"], &["alice"], vec![input("c1", "a", &["alice"], &[])])
            .priorities(&[("a", 0), ("b", 9)]);
        let r = c.route(&maps(&BOTH)).unwrap();
        assert_eq!((r.target, r.moves.len()), (d("a"), 0));
    }

    /// **Inputs on two domains move to one**: with priorities tied, the fewer
    /// moves win, and here each side needs one, so the domain id breaks the tie.
    #[test]
    fn inputs_on_two_domains_move_to_one() {
        let c = Case::new(&["alice"], &["alice"],
            vec![input("c1", "a", &["alice"], &[]), input("c2", "b", &["alice"], &[])]);
        let r = c.route(&maps(&BOTH)).unwrap();
        assert_eq!(r.target, d("a"));
        assert_eq!(r.moves, vec![Move { contract_id: cid("c2"), reader: p("alice"), source: d("b") }]);
    }

    /// **The fewer batches win when priorities tie.** Two inputs on `b` with
    /// different stakeholders, two batches to move; one on `a`, one batch.
    #[test]
    fn the_fewest_batches_win_when_priorities_tie() {
        let c = Case::new(&["alice"], &["alice"], vec![input("c1", "a", &["alice"], &[]),
            input("c2", "b", &["alice"], &[]), input("c3", "b", &["alice"], &["bob"])]);
        let r = c.route(&maps(&BOTH)).unwrap();
        assert_eq!((r.target, r.moves.len()), (d("b"), 1));
    }

    /// **With priorities and batches tied, the fewer contracts win.** c2 and c3
    /// on `b` share their stakeholders, so moving them to `a` is one batch, as
    /// moving c1 to `b` is; `b` needs one contract moved, `a` two. Found by
    /// independent review: the test above is decided by batches.
    #[test]
    fn with_batches_tied_the_fewest_contracts_win() {
        let c = Case::new(&["alice"], &["alice"], vec![input("c1", "a", &["alice"], &[]),
            input("c2", "b", &["alice"], &[]), input("c3", "b", &["alice"], &[])]);
        let r = c.route(&maps(&BOTH)).unwrap();
        assert_eq!((&r.target, r.batches, r.moves.len()), (&d("b"), 1, 1), "{r:?}");
    }

    /// An informee no domain's topology places is the ledger's state, so
    /// `FAILED_PRECONDITION`, as Canton's `UnknownInformees` makes it.
    #[test]
    fn an_informee_no_domain_places_is_a_failed_precondition() {
        let e = Case::new(&["alice"], &["alice", "carol"], vec![]).route(&maps(&BOTH)).unwrap_err();
        assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{}", e.message());
        assert!(e.message().contains("informee carol"), "{}", e.message());
    }

    /// **Priority ranks first** (`SynchronizerRank.synchronizerRanking`): `a`
    /// needs two moves and `b` one, and `a`'s higher priority wins all the same.
    #[test]
    fn priority_ranks_before_the_number_of_moves() {
        let c = Case::new(&["alice"], &["alice"], vec![input("c1", "a", &["alice"], &[]),
            input("c2", "b", &["alice"], &[]), input("c3", "b", &["alice"], &["bob"])])
            .priorities(&[("a", 1), ("b", 0)]);
        let r = c.route(&maps(&BOTH)).unwrap();
        assert_eq!((r.target, r.moves.len(), r.batches), (d("a"), 2, 2));
    }

    /// **Canton counts batches before contracts.** Choosing `a` moves three
    /// contracts of one `(reader, source, stakeholders)` group, one batch;
    /// choosing `b` moves two contracts with different stakeholders, two
    /// batches. `a` wins on batches, where counting contracts would pick `b`.
    #[test]
    fn batches_rank_before_contracts() {
        let c = Case::new(&["alice"], &["alice", "bob"], vec![
            input("c1", "a", &["alice"], &[]), input("c2", "a", &["alice"], &["bob"]),
            input("c3", "b", &["alice"], &[]), input("c4", "b", &["alice"], &[]),
            input("c5", "b", &["alice"], &[])]);
        let r = c.route(&maps(&BOTH)).unwrap();
        assert_eq!((&r.target, r.batches, r.moves.len()), (&d("a"), 1, 3), "{r:?}");
    }

    /// **A prescribed domain pulls every input to it (G3)**, even one where no
    /// move would otherwise be needed.
    #[test]
    fn a_prescribed_domain_pulls_its_inputs_to_it() {
        let c = Case::new(&["alice"], &["alice"], vec![input("c1", "a", &["alice"], &[])]).named("b");
        let r = c.route(&maps(&BOTH)).unwrap();
        assert_eq!(r.target, d("b"));
        assert_eq!(r.moves, vec![Move { contract_id: cid("c1"), reader: p("alice"), source: d("a") }]);
    }

    /// **An input domain that cannot place an informee makes the transaction
    /// multi-domain**, and the inputs move to one that can.
    #[test]
    fn an_informee_the_inputs_domain_cannot_place_moves_the_inputs() {
        let m = maps(&[("a", "alice=n1"), ("b", "alice=n1,carol=n3")]);
        let c = Case::new(&["alice"], &["alice", "carol"], vec![input("c1", "a", &["alice"], &[])]);
        let r = c.route(&m).unwrap();
        assert_eq!((r.target, r.moves.len()), (d("b"), 1));
    }

    /// **No inputs and no name (G4)**: the best admissible domain, by priority
    /// and then id, where 2a refused.
    #[test]
    fn with_no_inputs_the_highest_priority_admissible_domain_wins() {
        let c = Case::new(&["alice"], &["alice"], vec![]);
        assert_eq!(c.route(&maps(&BOTH)).unwrap().target, d("a"));
        let c = c.priorities(&[("a", 0), ("b", 3)]);
        assert_eq!(c.route(&maps(&BOTH)).unwrap().target, d("b"));
        let only_b = maps(&[("a", "bob=n2"), ("b", "alice=n1")]);
        let c = Case::new(&["alice"], &["alice"], vec![]);
        assert_eq!(c.route(&only_b).unwrap().target, d("b"), "a cannot host alice here");
    }

    /// A named domain this node cannot submit on for a submitter is the
    /// client's error, as `hosted_on` made it before the router.
    #[test]
    fn a_named_domain_that_does_not_host_a_submitter_is_refused() {
        let m = maps(&[("a", "bob=n1"), ("b", "alice=n1,bob=n1")]);
        let e = Case::new(&["alice"], &["alice"], vec![]).named("a").route(&m).unwrap_err();
        assert_eq!(e.code(), tonic::Code::InvalidArgument);
        assert!(e.message().contains("party alice on domain a"), "{}", e.message());
    }

    /// **A move needs a submitter who is a stakeholder.** bob submits, and c2 on
    /// `b` is alice's alone, so `a` is not a candidate; c1 is bob's and can move,
    /// so `b` wins.
    #[test]
    fn a_contract_with_no_submitting_stakeholder_cannot_move() {
        let m = maps(&[("a", "alice=n1,bob=n1"), ("b", "alice=n1,bob=n1")]);
        let c = Case::new(&["bob"], &["alice", "bob"],
            vec![input("c1", "a", &["bob"], &[]), input("c2", "b", &["alice"], &[])]);
        let r = c.route(&m).unwrap();
        assert_eq!(r.target, d("b"));
        let e = c.named("a").route(&m).unwrap_err();
        assert_eq!(e.code(), tonic::Code::FailedPrecondition);
        assert!(e.message().contains("contract c2 cannot move from b to a"), "{}", e.message());
    }

    /// **A signatory short of reassigning hosts blocks a move** (piece 6, H11),
    /// as `Reassign`'s own precheck would.
    #[test]
    fn a_signatory_without_hosts_on_both_domains_blocks_the_move() {
        let m = maps(&[("a", "alice=n1,carol=n3"), ("b", "alice=n1,carol=n4")]);
        let c = Case::new(&["alice"], &["alice", "carol"],
            vec![input("c1", "a", &["alice", "carol"], &[]), input("c2", "b", &["alice"], &[])]);
        let r = c.route(&m).unwrap();
        assert_eq!(r.target, d("a"), "c1 cannot leave a, so a is the only candidate");
        let e = Case { prescribed: Some(d("b")), ..c }.route(&m).unwrap_err();
        assert!(e.message().contains("hosting it on both domains"), "{}", e.message());
    }

    /// **G6: an external submitter is never the reader**, and the move is
    /// refused naming the wallet, before anything is ordered.
    #[test]
    fn an_external_submitter_never_moves_a_contract() {
        let key = altcanton_validation::signature::public_key(&altcanton_validation::testing::member_key("alice's wallet"));
        let alice = PartyId::with_fingerprint("alice", &key);
        let hosted = || Topology::from_hostings([Mapping::single_host(alice.clone(), "n1")]);
        // The key first: a party hosted without one is local for good (K4).
        let mut a = altcanton_validation::testing::keyed(map("bob=n1"));
        for mapping in [Mapping::PartyKey { party: alice.clone(), keys: altcanton_model::topology::PartyKeys::single(key) }, Mapping::single_host(alice.clone(), "n1")] {
            a.fold(0, TopologyTransaction { op: Op::Replace, serial: 1, mapping }).unwrap();
        }
        let m = BTreeMap::from([(d("a"), a), (d("b"), hosted())]);
        let c = Case { submitters: vec![alice.clone()], informees: [alice.clone()].into(),
            inputs: vec![Input { contract_id: cid("c1"), domain: d("a"), signatories: vec![alice.clone()],
                observers: vec![] }], prescribed: Some(d("b")), priorities: prios(&[("a", 0), ("b", 0)]),
            unusable: BTreeMap::new() };
        let e = c.route(&m).unwrap_err();
        assert!(e.message().contains("external on a"), "{}", e.message());
    }

    /// An input on a domain this node does not order on is refused before
    /// anything else, as 2a refused it.
    #[test]
    fn an_input_on_an_unknown_domain_is_refused() {
        let c = Case::new(&["alice"], &["alice"], vec![input("c1", "c", &["alice"], &[])]);
        let e = c.route(&maps(&BOTH)).unwrap_err();
        assert_eq!(e.code(), tonic::Code::FailedPrecondition);
        assert!(e.message().contains("domain c"), "{}", e.message());
    }

    /// **A domain where some recipient has not vetted the code drops out of a
    /// multi-domain choice** (Canton's `UsableSynchronizers`): with inputs on
    /// both, the one on `a` moves to `b`. A single-domain transaction on it is
    /// refused as the ledger's state, not moved: Canton's `forSingleSynchronizer`
    /// refuses too (its TODO #10088 would retry as multi-synchronizer).
    #[test]
    fn a_domain_that_has_not_vetted_the_code_drops_out() {
        let mut c = Case::new(&["alice"], &["alice"],
            vec![input("c1", "a", &["alice"], &[]), input("c2", "b", &["alice"], &[])]);
        c.unusable = BTreeMap::from([(d("a"), "not every recipient will run this code".to_string())]);
        let r = c.route(&maps(&BOTH)).unwrap();
        assert_eq!((&r.target, r.moves.len()), (&d("b"), 1), "a cannot run it, so a's input moves");
        let e = Case { inputs: vec![input("c1", "a", &["alice"], &[])], ..c }.route(&maps(&BOTH)).unwrap_err();
        assert_eq!(e.code(), tonic::Code::FailedPrecondition);
        assert!(e.message().contains("not every recipient will run this code"), "{}", e.message());
    }

    /// A contract read twice by the transaction moves once.
    #[test]
    fn a_contract_moves_once() {
        let c = Case::new(&["alice"], &["alice"],
            vec![input("c1", "a", &["alice"], &[]), input("c1", "a", &["alice"], &[])]).named("b");
        assert_eq!(c.route(&maps(&BOTH)).unwrap().moves.len(), 1);
    }

    /// Hosting with a permission below `Submission` does not let this node
    /// submit for a local party, so the domain is not admissible.
    #[test]
    fn a_confirming_host_cannot_submit() {
        let a = Topology::from_hostings([Mapping::Hosting { party: p("alice"), threshold: 1,
            hosts: [("n1".to_string(), Permission::Confirmation)].into() }]);
        let m = BTreeMap::from([(d("a"), a), (d("b"), map("alice=n1"))]);
        let c = Case::new(&["alice"], &["alice"], vec![]);
        assert_eq!(c.route(&m).unwrap().target, d("b"));
    }
}
