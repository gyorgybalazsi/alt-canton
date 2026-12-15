//! Issue #499: the Rust against the Quint model of the confirmation protocol.
//!
//! `formal/model/confirm.qnt` checks the protocol's design; nothing there runs the Rust.
//! These tests close part of that gap with quint-connect: Quint generates random traces
//! of a configuration in `formal/model/configs.qnt`, and each trace is replayed here
//! step by step. The model's network (the ordered log, what a participant reads next,
//! the mediator's settled roots and its ordering tasks) is replayed by the driver, and
//! the two cores the model stands for run as the real code:
//!
//! - the mediator's `Aggregator` (`start`, `on_response`, `on_record_time`, `on_clock`,
//!   `verdict`) and its `Vote`;
//! - each participant's `LockRegistry` (`take`, `release`, `holder`, `is_pending`),
//!   with §9's check 4 (`check_view_consistency`) and check 8 (`check_view_conflict`)
//!   over a store fake.
//!
//! After every step the model's `med.live` (each open aggregation's awaited
//! confirming parties and addressees), `med.settled`, and each participant's `locks` and `pending` must
//! equal what those cores hold. A divergence fails the test and prints the seed;
//! `QUINT_SEED=<seed> QUINT_VERBOSE=1`, both read when quint-connect is compiled, replays
//! it with every step and the diff of the two states.
//!
//! Only those cores run. The participant's apply path (`ApplyState::on_envelope`,
//! `on_verdict`, `on_settlement_notice`: the duplicate refusal, which views lock, when locks
//! are released) is replayed here as the model describes it, and only honest, signed
//! responses are sent, so `on_response`'s refusals of a bad signature, another root, an
//! unknown view or an unhosted party are never reached.
//!
//! The tests are `#[ignore]`d: they need `quint`, which `just model-conformance` puts on `PATH`
//! (`formal/model/bin/quint`, Quint from the Bun install there). The configurations
//! below repeat `configs.qnt`'s `agree`, `spend3`, `multi` and `multi3`; a change there changes them here.

use altcanton_model::topology::{Mapping, Permission};
use altcanton_model::{fm, ContractId, DomainId, NonEmpty, PartyId, Seed, Topology};
use altcanton_sync::mediator::{check_tree, Aggregator, ConfirmationResponse, ViewResponse};
use altcanton_validation::checks::check_view_consistency;
use altcanton_validation::hash::Hash;
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::locks::{check_view_conflict, consumed_and_held, LockRegistry};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use altcanton_validation::testing::{keyed, signed_response};
use altcanton_validation::view::{CoreAction, CoreExercise, CoreKind, Informee, Role, View};
use anyhow::{anyhow, bail, ensure};
use quint_connect::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

// -------------------------------------------------------------------------
// Configurations: each repeats one module of `formal/model/configs.qnt`.
// -------------------------------------------------------------------------

struct ViewCfg {
    name: &'static str,
    consumes: &'static [&'static str],
    recipients: &'static [&'static str],
    /// The view's confirming parties (`ConfParties`).
    confirming: &'static [&'static str],
}

struct Cfg {
    parts: &'static [&'static str],
    /// The participants that read nothing and answer as `ByzRespond` says.
    byzantine: &'static [&'static str],
    /// Each confirming party, the hosts that confirm for it, and its threshold.
    parties: &'static [(&'static str, &'static [&'static str], u32)],
    /// Each contract and the participants whose stores hold it.
    holders: &'static [(&'static str, &'static [&'static str])],
    /// Each request and its views.
    reqs: &'static [(&'static str, &'static [&'static str])],
    views: &'static [ViewCfg],
    /// The confirmation timeout, in ticks of record time.
    timeout: u64,
}

/// `configs.qnt`'s `agree`: one request with two views, each confirmed by the other
/// participant, ordered at most twice, with a one-tick timeout and local failures.
const AGREE: Cfg = Cfg {
    parts: &["p1", "p2"],
    byzantine: &[],
    parties: &[("p1", &["p1"], 1), ("p2", &["p2"], 1)],
    holders: &[("c1", &["p1", "p2"]), ("c2", &["p1", "p2"])],
    reqs: &[("r1", &["v1", "v2"])],
    views: &[
        ViewCfg { name: "v1", consumes: &["c1"], recipients: &["p1", "p2"], confirming: &["p1"] },
        ViewCfg { name: "v2", consumes: &["c2"], recipients: &["p1", "p2"], confirming: &["p2"] },
    ],
    timeout: 1,
};

/// `configs.qnt`'s `spend3`: two requests spending `c`, which `p1` confirms, and a
/// third spending `d`, which `p2` confirms.
const SPEND3: Cfg = Cfg {
    parts: &["p1", "p2"],
    byzantine: &[],
    parties: &[("p1", &["p1"], 1), ("p2", &["p2"], 1)],
    holders: &[("c", &["p1", "p2"]), ("d", &["p1", "p2"])],
    reqs: &[("r1", &["v1"]), ("r2", &["v2"]), ("r3", &["v3"])],
    views: &[
        ViewCfg { name: "v1", consumes: &["c"], recipients: &["p1", "p2"], confirming: &["p1"] },
        ViewCfg { name: "v2", consumes: &["c"], recipients: &["p1", "p2"], confirming: &["p1"] },
        ViewCfg { name: "v3", consumes: &["d"], recipients: &["p1", "p2"], confirming: &["p2"] },
    ],
    timeout: 0,
};

/// `configs.qnt`'s `multi`: party `a` hosted on `p1`, `p2` and `p3` at threshold 2, with
/// `p3` Byzantine; one request spending `c`, ordered at most twice.
const MULTI: Cfg = Cfg {
    parts: &["p1", "p2", "p3"],
    byzantine: &["p3"],
    parties: &[("a", &["p1", "p2", "p3"], 2)],
    holders: &[("c", &["p1", "p2", "p3"])],
    reqs: &[("r1", &["v1"])],
    views: &[
        ViewCfg { name: "v1", consumes: &["c"], recipients: &["p1", "p2", "p3"], confirming: &["a"] },
    ],
    timeout: 0,
};

/// `configs.qnt`'s `multi3`: `multi` at threshold 3 of 3, where one reject puts approval
/// out of reach (`Vote::count`'s unreachable rule).
const MULTI3: Cfg = Cfg { parties: &[("a", &["p1", "p2", "p3"], 3)], ..MULTI };

/// One tick of the model's record time, in microseconds. The timeout is configured in
/// milliseconds, so a timeout of `n` ticks is `n * TICK_US / 1000` of them.
const TICK_US: i64 = 1_000_000;
const LT: i64 = 1_764_000_000_000_000;

fn party(p: &str) -> PartyId { PartyId(format!("party-{p}")) }
fn name_of(party: &PartyId) -> String { party.0.trim_start_matches("party-").to_string() }
fn cid(c: &str) -> ContractId { ContractId(c.to_string()) }

// -------------------------------------------------------------------------
// The model's state, as far as these tests compare it.
// -------------------------------------------------------------------------

/// The part of `confirm.qnt`'s state the two cores determine. Every other field of
/// the model's state is ignored when the trace is read.
/// A trace names each variable under its module path, so each configuration a test
/// runs adds an alias here.
#[derive(Deserialize, PartialEq, Debug)]
struct Spec {
    #[serde(alias = "agree::confirm::parts", alias = "spend3::confirm::parts",
        alias = "multi::confirm::parts", alias = "multi3::confirm::parts")]
    parts: BTreeMap<String, PSpec>,
    #[serde(alias = "agree::confirm::med", alias = "spend3::confirm::med",
        alias = "multi::confirm::med", alias = "multi3::confirm::med")]
    med: MSpec,
}

#[derive(Deserialize, PartialEq, Debug)]
struct PSpec {
    /// (contract, root): which root holds each lock.
    locks: BTreeSet<(String, String)>,
    /// The roots in flight, with the views whose checks passed, failed only
    /// overrulably, and failed.
    pending: BTreeMap<String, PendSpec>,
}

#[derive(Deserialize, PartialEq, Debug, Clone, Default)]
struct PendSpec {
    passed: BTreeSet<String>,
    ovr: BTreeSet<String>,
    failed: BTreeSet<String>,
}

#[derive(Deserialize, PartialEq, Debug)]
struct MSpec {
    live: BTreeMap<String, AggSpec>,
    settled: BTreeMap<String, bool>,
}

#[derive(Deserialize, PartialEq, Debug)]
struct AggSpec {
    /// Per view, the confirming parties not yet settled as approving.
    awaited: BTreeMap<String, BTreeSet<String>>,
    /// The participants its verdict will be addressed to.
    to: BTreeSet<String>,
}

impl State<Replay> for Spec {
    fn from_driver(d: &Replay) -> Result<Self> {
        let mut parts = BTreeMap::new();
        for (p, s) in &d.parts {
            let mut locks = BTreeSet::new();
            for (c, _) in d.cfg.holders {
                if let Some(root) = s.locks.holder(&cid(c)) {
                    locks.insert((c.to_string(), d.root_name(root)?));
                }
            }
            let mut pending = BTreeMap::new();
            for r in d.reqs.keys() {
                if s.locks.is_pending(d.reqs[r].tree.root_hash) {
                    // The checks' results are the driver's record; whether the root is
                    // pending at all is the registry's.
                    pending.insert(r.clone(), s.outcomes.get(r).cloned().unwrap_or_default());
                }
            }
            parts.insert(p.clone(), PSpec { locks, pending });
        }
        let mut live = BTreeMap::new();
        for (r, agg) in &d.med.live {
            let mut awaited = BTreeMap::new();
            for (vh, parties) in agg.awaited() {
                awaited.insert(d.view_name(*vh)?, parties.iter().map(name_of).collect());
            }
            live.insert(r.clone(), AggSpec { awaited, to: agg.recipients().keys().cloned().collect() });
        }
        Ok(Spec { parts, med: MSpec { live, settled: d.med.settled.clone() } })
    }
}

// -------------------------------------------------------------------------
// The driver.
// -------------------------------------------------------------------------

#[derive(Clone, PartialEq, Debug)]
enum Kind { Req, Resp, Verdict }

/// One ordered item, as the model's `Item`.
#[derive(Clone, Debug)]
struct Item {
    kind: Kind,
    r: String,
    from: String,
    t: i64,
    votes: Vec<(String, bool)>,
    approve: bool,
    notice_only: bool,
    to: BTreeSet<String>,
}

impl Item {
    fn new(kind: Kind, r: &str, from: &str, t: i64) -> Item {
        Item { kind, r: r.to_string(), from: from.to_string(), t, votes: vec![], approve: false,
            notice_only: false, to: BTreeSet::new() }
    }
}

/// One request's tree, built once: replaying a root sends the same bytes.
struct Req {
    tree: InformeeTree,
    views: BTreeMap<String, View>,
}

/// A participant's store fake: the contracts it holds, each active or archived.
#[derive(Default)]
struct Store(BTreeMap<String, ContractStatus>);

impl LedgerStore for Store {
    fn contract_info(&self, id: &ContractId) -> std::result::Result<ContractInfo, StoreError> {
        let status = self.0.get(&id.0).cloned().unwrap_or(ContractStatus::Unknown);
        Ok(ContractInfo { status, signatories: vec![], observers: vec![],
            domain: Some(DomainId::default_domain()), counter: 0 })
    }
}

struct Part {
    pos: usize,
    store: Store,
    locks: LockRegistry,
    /// Per root in flight, the views whose checks passed, failed only overrulably,
    /// and failed.
    outcomes: BTreeMap<String, PendSpec>,
}

struct Out { r: String, approve: bool, notice_only: bool, to: BTreeSet<String> }

#[derive(Default)]
struct Med {
    pos: usize,
    live: BTreeMap<String, Aggregator>,
    settled: BTreeMap<String, bool>,
    outbox: Vec<Out>,
}

struct Replay {
    cfg: &'static Cfg,
    topo: Topology,
    reqs: BTreeMap<String, Req>,
    now: i64,
    log: Vec<Item>,
    parts: BTreeMap<String, Part>,
    med: Med,
}

impl Replay {
    fn new(cfg: &'static Cfg) -> Replay {
        let topo = keyed(Topology::from_hostings(cfg.hostings()));
        let mut reqs = BTreeMap::new();
        let mut n = 0u8;
        for (r, vs) in cfg.reqs {
            let mut views = BTreeMap::new();
            for v in *vs {
                n += 1;
                views.insert(v.to_string(), build_view(cfg, cfg.view(v), n));
            }
            let ordered: Vec<View> = views.values().cloned().collect();
            let tree = informee_tree(&ordered, &[party(cfg.parties[0].0)], LT);
            reqs.insert(r.to_string(), Req { tree, views });
        }
        let mut d = Replay { cfg, topo, reqs, now: 0, log: vec![], parts: BTreeMap::new(),
            med: Med::default() };
        d.init();
        d
    }

    fn init(&mut self) {
        self.now = 0;
        self.log.clear();
        self.med = Med::default();
        self.parts = self.cfg.parts.iter().map(|p| {
            let held = self.cfg.holders.iter().filter(|(_, hs)| hs.contains(p))
                .map(|(c, _)| (c.to_string(), ContractStatus::Active)).collect();
            (p.to_string(), Part { pos: 0, store: Store(held), locks: LockRegistry::new(),
                outcomes: BTreeMap::new() })
        }).collect();
    }

    fn root_name(&self, root: Hash) -> Result<String> {
        self.reqs.iter().find(|(_, q)| q.tree.root_hash == root).map(|(r, _)| r.clone())
            .ok_or_else(|| anyhow!("no request has root {root}"))
    }

    fn view_name(&self, vh: Hash) -> Result<String> {
        for q in self.reqs.values() {
            for (i, v) in q.views.keys().enumerate() {
                if q.tree.views[i].view_hash == vh { return Ok(v.clone()); }
            }
        }
        bail!("no view has hash {vh}")
    }

    fn view_hash(&self, r: &str, v: &str) -> Hash {
        let q = &self.reqs[r];
        let i = q.views.keys().position(|k| k == v).expect("a view of the request");
        q.tree.views[i].view_hash
    }

    /// Every participant a request's views go to (`reqTo`).
    fn req_to(&self, r: &str) -> BTreeSet<String> {
        self.reqs[r].views.keys()
            .flat_map(|v| self.cfg.view(v).recipients.iter().map(|p| p.to_string())).collect()
    }

    fn rt(t: i64) -> i64 { LT + t * TICK_US }

    // --- Actions -----------------------------------------------------------

    fn submit(&mut self, r: String) {
        self.log.push(Item::new(Kind::Req, &r, "submitter", self.now));
    }

    fn tick(&mut self) { self.now += 1; }

    fn relevant(&self, p: &str, i: usize) -> bool {
        let m = &self.log[i];
        m.kind == Kind::Verdict || (m.kind == Kind::Req && self.req_to(&m.r).contains(p))
    }

    fn p_read(&mut self, p: String, local_fails: Option<BTreeSet<String>>,
        ovr_fails: Option<BTreeSet<String>>) -> Result
    {
        ensure!(!self.cfg.byzantine.contains(&p.as_str()), "Byzantine {p} read");
        let pos = self.parts[&p].pos;
        let i = (pos..self.log.len()).find(|&i| self.relevant(&p, i))
            .ok_or_else(|| anyhow!("{p} has nothing to read"))?;
        let m = self.log[i].clone();
        if m.kind == Kind::Req {
            self.read_request(&p, i, &m, local_fails.unwrap_or_default(), ovr_fails.unwrap_or_default())
        } else { self.read_verdict(&p, i, &m) }
    }

    /// `ApplyState::on_envelope`: the duplicate guard, checks 4 and 8 per view, then
    /// `take` for the writable views: those that passed, and those that failed only
    /// overrulably (H9), which the model picks, as it picks local failures.
    fn read_request(&mut self, p: &str, i: usize, m: &Item, local_fails: BTreeSet<String>,
        ovr_fails: BTreeSet<String>) -> Result
    {
        let root = self.reqs[&m.r].tree.root_hash;
        let mine: Vec<String> = self.reqs[&m.r].views.keys()
            .filter(|v| self.cfg.view(v).recipients.contains(&p)).cloned().collect();
        let confirms: Vec<String> = mine.iter()
            .filter(|v| self.cfg.confirmers(v).contains(p)).cloned().collect();
        let now = self.now;
        let duplicate = self.parts[p].locks.is_pending(root);
        let mut votes = Vec::new();
        if duplicate {
            votes = confirms.iter().map(|v| (v.clone(), false)).collect();
        } else {
            let s = &self.parts[p];
            let mut out = PendSpec::default();
            let mut lock_ids = Vec::new();
            for v in &mine {
                let view = &self.reqs[&m.r].views[v];
                let consistent = check_view_consistency(
                    &view.subtree().map_err(|e| anyhow!("{v} does not reassemble: {e:?}"))?, &s.store)?.is_ok();
                let unlocked = check_view_conflict(view, &s.locks, root, &s.store)?.is_ok();
                if consistent && unlocked && !local_fails.contains(v) {
                    lock_ids.extend(consumed_and_held(view, &s.store)?);
                    if ovr_fails.contains(v) { out.ovr.insert(v.clone()); }
                    else { out.passed.insert(v.clone()); }
                } else {
                    out.failed.insert(v.clone());
                }
            }
            for v in &confirms { votes.push((v.clone(), out.passed.contains(v))); }
            let s = self.parts.get_mut(p).expect("a participant");
            s.locks.take(root, lock_ids)
                .map_err(|e| anyhow!("{p} could not take the locks of {}: {e:?}", m.r))?;
            s.outcomes.insert(m.r.clone(), out);
        }
        if !votes.is_empty() {
            let mut resp = Item::new(Kind::Resp, &m.r, p, now);
            resp.votes = votes;
            self.log.push(resp);
        }
        self.parts.get_mut(p).expect("a participant").pos = i + 1;
        Ok(())
    }

    /// `ApplyState::on_verdict` and `on_settlement_notice`: release the root's locks,
    /// and write the writable views on an addressed approve.
    fn read_verdict(&mut self, p: &str, i: usize, m: &Item) -> Result {
        let root = self.reqs[&m.r].tree.root_hash;
        let addressed = m.to.contains(p) && !m.notice_only;
        let mut written = Vec::new();
        let s = self.parts.get_mut(p).expect("a participant");
        s.pos = i + 1;
        if !s.locks.is_pending(root) { return Ok(()); }
        let out = s.outcomes.remove(&m.r).unwrap_or_default();
        s.locks.release(root);
        if m.approve && addressed {
            for v in out.passed.union(&out.ovr) {
                written.extend(consumed_and_held(&self.reqs[&m.r].views[v], &s.store)?);
            }
            for c in written { s.store.0.insert(c.0, ContractStatus::Archived); }
        }
        Ok(())
    }

    /// The mediator settles one aggregation: it records the root before ordering. The
    /// verdict goes to the participants `Aggregator::recipients` names, as
    /// `settle_finished` addresses it.
    fn decide(&mut self, r: &str, approve: bool) {
        let to = self.med.live.remove(r)
            .map(|a| a.recipients().keys().cloned().collect()).unwrap_or_default();
        self.med.settled.insert(r.to_string(), approve);
        self.med.outbox.push(Out { r: r.to_string(), approve, notice_only: false, to });
    }

    fn m_read(&mut self) -> Result {
        let m = self.log.get(self.med.pos).cloned().ok_or_else(|| anyhow!("nothing to read"))?;
        self.med.pos += 1;
        // `Aggregator::on_record_time`, for every aggregation, before the item.
        let mut timed_out = Vec::new();
        for (r, agg) in self.med.live.iter_mut() {
            agg.on_record_time(Self::rt(m.t));
            if let Some(v) = agg.verdict() {
                ensure!(!v.approve, "a record-time deadline approved {r}");
                timed_out.push(r.clone());
            }
        }
        // The model times aggregations out in the order its set fold visits them, which
        // the trace does not record. `agree` has one request, and `spend3`'s record time
        // never leaves 0 (`MaxTime = 0`), so at most one times out here.
        ensure!(timed_out.len() <= 1, "two aggregations timed out at once: {timed_out:?}");
        for r in timed_out { self.decide(&r, false); }
        match m.kind {
            Kind::Req => self.on_tree(&m),
            Kind::Resp => self.on_response(&m),
            Kind::Verdict => Ok(()),
        }
    }

    fn on_tree(&mut self, m: &Item) -> Result {
        if self.med.live.contains_key(&m.r) { return Ok(()); }
        if let Some(&approved) = self.med.settled.get(&m.r) {
            let to = if approved { BTreeSet::new() } else { self.req_to(&m.r) };
            self.med.outbox.push(Out { r: m.r.clone(), approve: approved, notice_only: approved, to });
            return Ok(());
        }
        let tree = &self.reqs[&m.r].tree;
        let seq = (self.med.pos - 1) as u64;
        check_tree(tree, &self.topo, seq).map_err(|e| anyhow!("check_tree refused {}: {e:?}", m.r))?;
        // `spend3`'s timeout is 0, which the binary's `--confirmation-timeout-ms` refuses;
        // `Aggregator` takes it, and its record time never passes the deadline there.
        let timeout_ms = self.cfg.timeout * (TICK_US as u64) / 1000;
        let agg = Aggregator::start("mediator", &DomainId::default_domain(), tree, &self.topo, seq,
            Self::rt(m.t), timeout_ms, 0, 1);
        self.med.live.insert(m.r.clone(), agg);
        Ok(())
    }

    fn on_response(&mut self, m: &Item) -> Result {
        if !self.med.live.contains_key(&m.r) { return Ok(()); }
        // One entry per view, for every confirming party of it the sender hosts, as
        // `on_envelope`'s `mine` answers.
        let views = m.votes.iter().map(|(v, ok)| ViewResponse {
            view_hash: self.view_hash(&m.r, v), parties: self.cfg.hosted(v, &m.from), approve: *ok,
            reason: (!ok).then(|| ViewRejection::new(ReasonCode::Conflict, "the model's reject")),
        }).collect();
        let r = ConfirmationResponse { sender: m.from.clone(), root_hash: self.reqs[&m.r].tree.root_hash,
            views, signature: altcanton_model::Signature::unsigned() };
        let r = signed_response(r, &DomainId::default_domain());
        let agg = self.med.live.get_mut(&m.r).expect("live");
        agg.on_response(&r, &self.topo);
        if let Some(approve) = agg.verdict().map(|v| v.approve) { self.decide(&m.r, approve); }
        Ok(())
    }

    /// A Byzantine participant's answer: the views it names, approving those in `yes`.
    fn byz_respond(&mut self, p: String, r: String, said: BTreeSet<String>, yes: BTreeSet<String>) {
        let mut resp = Item::new(Kind::Resp, &r, &p, self.now);
        resp.votes = said.iter().map(|v| (v.clone(), yes.contains(v))).collect();
        self.log.push(resp);
    }

    /// `Aggregator::on_clock`: the wall-clock backstop.
    fn m_backstop(&mut self, r: String) -> Result {
        let agg = self.med.live.get_mut(&r).ok_or_else(|| anyhow!("{r} is not live"))?;
        agg.on_clock(1);
        let v = agg.verdict().ok_or_else(|| anyhow!("the backstop left {r} open"))?;
        ensure!(!v.approve, "the backstop approved {r}");
        self.decide(&r, false);
        Ok(())
    }

    fn m_order(&mut self, k: usize) -> Result {
        ensure!(k < self.med.outbox.len(), "no ordering task {k}");
        let o = self.med.outbox.remove(k);
        let mut m = Item::new(Kind::Verdict, &o.r, "mediator", self.now);
        m.approve = o.approve;
        m.notice_only = o.notice_only;
        m.to = o.to;
        self.log.push(m);
        Ok(())
    }
}

impl Cfg {
    fn view(&self, v: &str) -> &ViewCfg {
        self.views.iter().find(|x| x.name == v).expect("a configured view")
    }

    fn hosts_of(&self, q: &str) -> &'static [&'static str] {
        self.parties.iter().find(|(name, ..)| *name == q).expect("a configured party").1
    }

    /// The participants that confirm for some confirming party of `v` (`Confirmers`).
    fn confirmers(&self, v: &str) -> BTreeSet<&'static str> {
        self.view(v).confirming.iter().flat_map(|q| self.hosts_of(q).iter().copied()).collect()
    }

    /// The confirming parties of `v` that `p` hosts.
    fn hosted(&self, v: &str, p: &str) -> Vec<PartyId> {
        self.view(v).confirming.iter().filter(|q| self.hosts_of(q).contains(&p)).map(|q| party(q)).collect()
    }

    /// Each confirming party's hosting, every host confirming, at its threshold; and
    /// for a participant that confirms for no party, a party of its own named after
    /// it, so a view can name it as a plain informee.
    fn hostings(&self) -> Vec<Mapping> {
        let mut out: Vec<Mapping> = self.parties.iter().map(|(q, hosts, threshold)| Mapping::Hosting {
            party: party(q), threshold: *threshold,
            hosts: hosts.iter().map(|h| (h.to_string(), Permission::Confirmation)).collect(),
        }).collect();
        for p in self.parts {
            if !self.parties.iter().any(|(_, hosts, _)| hosts.contains(p)) {
                out.push(Mapping::single_host(party(p), p.to_string()));
            }
        }
        out
    }
}

/// A model view as a real one: one consuming exercise per contract it consumes, its
/// confirmers' parties confirming and its other recipients' parties plain informees.
fn build_view(cfg: &Cfg, v: &ViewCfg, n: u8) -> View {
    let actor = party(v.confirming[0]);
    let core = v.consumes.iter().enumerate().map(|(i, c)| CoreAction {
        node_seed: Seed([n.wrapping_mul(16).wrapping_add(i as u8); 32]),
        parent: None,
        kind: CoreKind::Exercise(CoreExercise {
            target: cid(c), choice: "Spend".into(), actors: NonEmpty::one(actor.clone()),
            choice_observers: vec![], argument: fm!{}, consuming: true, interface: None,
        }),
    }).collect();
    let mut informees: Vec<Informee> = v.confirming.iter()
        .map(|q| Informee { party: party(q), role: Role::Confirming }).collect();
    for p in v.recipients {
        if !cfg.confirmers(v.name).contains(p) {
            informees.push(Informee { party: party(p), role: Role::Plain });
        }
    }
    View { core, inputs: vec![], informees, threshold: 1, subviews: vec![] }
}

impl Driver for Replay {
    type State = Spec;

    // `localFails` and `ovrFails` are the model's names for the nondet picks, which
    // `switch!` binds as they are.
    #[allow(non_snake_case)]
    fn step(&mut self, step: &Step) -> Result {
        // `switch!` discards a handler's value, so a failing action returns through `?`.
        switch!(step {
            init => self.init(),
            Submit(r: String) => self.submit(r),
            Tick => self.tick(),
            PRead(p: String, localFails: BTreeSet<String>?, ovrFails: BTreeSet<String>?) =>
                self.p_read(p, localFails, ovrFails)?,
            ByzRespond(p: String, r: String, said: BTreeSet<String>, yes: BTreeSet<String>) =>
                self.byz_respond(p, r, said, yes),
            MRead => self.m_read()?,
            MBackstop(r: String) => self.m_backstop(r)?,
            MOrderAny(k: usize) => self.m_order(k)?,
        })
    }
}

#[quint_run(spec = "../../formal/model/configs.qnt", main = "agree", max_samples = 300, max_steps = 40)]
#[ignore = "needs quint on PATH; `just model-conformance` runs it"]
fn agree_matches_the_model() -> impl Driver {
    Replay::new(&AGREE)
}

#[quint_run(spec = "../../formal/model/configs.qnt", main = "spend3", max_samples = 300, max_steps = 40)]
#[ignore = "needs quint on PATH; `just model-conformance` runs it"]
fn spend3_matches_the_model() -> impl Driver {
    Replay::new(&SPEND3)
}

#[quint_run(spec = "../../formal/model/configs.qnt", main = "multi", max_samples = 300, max_steps = 40)]
#[ignore = "needs quint on PATH; `just model-conformance` runs it"]
fn multi_matches_the_model() -> impl Driver {
    Replay::new(&MULTI)
}

#[quint_run(spec = "../../formal/model/configs.qnt", main = "multi3", max_samples = 300, max_steps = 40)]
#[ignore = "needs quint on PATH; `just model-conformance` runs it"]
fn multi3_matches_the_model() -> impl Driver {
    Replay::new(&MULTI3)
}
