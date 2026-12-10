//! The ACS commitment check's runtime (the ACS commitments design, ACS-2):
//! the checkpoint at each tick of the record-time grid, the delayed send, and
//! receiving. The pure half is `altcanton_validation::commitment`, and the
//! store half `altcanton_view::commitment`.
//!
//! **The apply worker owns it**, as it owns `ApplyState`, so it needs no lock:
//! every hook runs between two deliveries of the worker's one serial loop.
//!
//! - [`Commitments::before_delivery`] runs first for every delivery, of every
//!   kind, because a tick is any sequenced message (A2). It closes the
//!   checkpoint at the last grid point the delivery's record time passed.
//! - [`Commitments::contract_changes`] folds a sequence's contract changes
//!   once its write has landed, [`Commitments::hosting_changes`] the hosting
//!   changes of a topology delivery once folded (H4).
//! - [`Commitments::receive`] checks and matches a received commitment.
//!
//! **Its state is written after the apply it follows, in a script of its own**
//! (see `altcanton_view::commitment`), and [`Commitments::mark`] writes the
//! sequence before an apply that changes a digest. At every start the digests
//! are rebuilt from the active contracts and compared with the stored ones,
//! S2's consistency check. **The stored digests are authoritative**, and a
//! difference is only reported, with one exception: a mark left by a crash
//! after its apply landed, where the rebuild replaces them.

use crate::run::Route;
use crate::topology::Topologies;
use altcanton_chain::Orderer;
use altcanton_model::transaction::Action;
use altcanton_model::{ContractId, DomainId, PartyId};
use altcanton_proto::commitment::encode_acs_commitment_bytes;
use altcanton_proto::Envelope;
use altcanton_store::SurrealStore;
use altcanton_validation::commitment::{check_received, checkpoint_before, compact_periods, match_commitment,
    HostingMove,
    AcsCommitment, ContractChange, ContractEvent, Digests, Period, PeriodState};
use altcanton_validation::reassignment::ReassignmentEnvelope;
use altcanton_validation::signature::sign_commitment;
use altcanton_validation::ContractStatus;
use altcanton_view::commitment::{self as store_c, CommitmentWrite, PendingSend};
use altcanton_view::ParticipantStore;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use tracing::Instrument;

/// The latest a send may wait after its tick, as a fraction of the interval:
/// Canton's default maximum
/// (`community/participant/src/main/scala/com/digitalasset/canton/participant/config/ParticipantNodeConfig.scala:627-628`,
/// read 2026-12-04 at `3694e3f`). Its minimum is 0.
const MAX_DELAY_FRACTION: f64 = 0.9;

fn store_err(id: &str, domain: &DomainId, e: impl std::fmt::Debug) -> String {
    tracing::error!(node = %id, %domain, error = ?e, "store error");
    format!("[{id}] store error on domain {domain} in the ACS commitment check: {e:?}")
}

/// One domain's commitment state.
#[derive(Default)]
struct Domain {
    digests: Digests,
    e_prev: Option<i64>,
    periods: BTreeMap<String, Vec<Period>>,
    /// `seq(E)` for each checkpoint this run closed (A1a): the sequence a
    /// received commitment's signature is checked at.
    seq_of: BTreeMap<i64, u64>,
    /// The last sequence delivered, which is `seq(E)` when the next one
    /// closes `E`.
    last_seq: Option<u64>,
    /// Whether [`Commitments::mark`] marked the delivery being applied, so the
    /// save after it must clear the mark even when it changed nothing.
    marked: bool,
}

/// Every domain's commitment state, for one participant.
pub struct Commitments {
    id: String,
    domains: BTreeMap<DomainId, Domain>,
    /// The domains whose stored digests S2's check found inconsistent with
    /// the active contracts at load. Logged, and kept for tests.
    pub inconsistent: BTreeSet<DomainId>,
}

/// The counter-participants of `party`: its hosts at `seq`, any permission,
/// this participant excluded (H3).
fn peers_of<'a>(topologies: &'a Topologies, domain: &DomainId, me: &str, seq: u64)
    -> impl Fn(&PartyId) -> BTreeSet<String> + 'a
{
    let (domain, me) = (domain.clone(), me.to_string());
    move |p| topologies.hosts_of(&domain, p, seq).map(|h| h.into_keys().filter(|q| *q != me).collect())
        .unwrap_or_default()
}

/// The keys `change` touches: its stakeholders' party digests and their
/// peers' participant digests. A superset is harmless, since each key is
/// written as it now stands.
fn touched(change_stakeholders: &BTreeSet<PartyId>, peers: &dyn Fn(&PartyId) -> BTreeSet<String>,
    parties: &mut BTreeSet<PartyId>, participants: &mut BTreeSet<String>)
{
    for s in change_stakeholders {
        parties.insert(s.clone());
        participants.extend(peers(s));
    }
}

/// A transaction's contract changes on this domain, from the subtrees this
/// node is about to write, read **before** the write: a consumed contract's
/// counter and stakeholders come from the store as it stands. A contract
/// created and consumed in the same subtrees cancels out and enters no digest,
/// as Canton's `AcsChangeFactory` drops a transient contract.
pub async fn view_changes(store: &ParticipantStore, domain: &DomainId, subtrees: &[Action],
    local: &BTreeSet<PartyId>) -> Result<Vec<ContractChange>, altcanton_validation::StoreError>
{
    fn walk<'a>(a: &'a Action, out: &mut Vec<&'a Action>) {
        out.push(a);
        if let Action::Exercise(e) = a {
            for c in &e.consequences { walk(c, out); }
        }
    }
    let mut nodes = Vec::new();
    for a in subtrees { walk(a, &mut nodes); }
    let mut created: BTreeMap<ContractId, BTreeSet<PartyId>> = BTreeMap::new();
    for n in &nodes {
        if let Action::Create(c) = n {
            created.insert(c.contract_id.clone(),
                c.signatories.iter().chain(&c.observers).cloned().collect());
        }
    }
    let mut out = Vec::new();
    let mut transient = BTreeSet::new();
    for n in &nodes {
        let Action::Exercise(e) = n else { continue };
        if !e.consuming { continue; }
        if created.contains_key(&e.target) {
            transient.insert(e.target.clone());
            continue;
        }
        let st = altcanton_view::reassignment_state(store, &e.target).await?;
        if st.status == ContractStatus::Active && st.domain.as_ref() == Some(domain) {
            let stored = st.stored.as_ref();
            let stakeholders: BTreeSet<PartyId> = stored.map(|c| c.signatories.iter()
                .chain(&c.observers).cloned().collect()).unwrap_or_default();
            out.push(ContractChange { contract: e.target.clone(),
                event: ContractEvent::Archive { counter: st.counter },
                local: stakeholders.intersection(local).cloned().collect(), stakeholders });
        }
    }
    for (cid, stakeholders) in created {
        if transient.contains(&cid) { continue; }
        out.push(ContractChange { contract: cid, event: ContractEvent::Create,
            local: stakeholders.intersection(local).cloned().collect(), stakeholders });
    }
    Ok(out)
}

/// An approved reassignment half's change on the domain that ordered it (H2):
/// an unassignment deactivates at its counter minus one, an assignment
/// activates at its counter. **From the half, not from the store**, because a
/// late half changes no store state and still changes its domain's digests.
pub fn reassignment_change(env: &ReassignmentEnvelope, local: &BTreeSet<PartyId>) -> ContractChange {
    let v = &env.view;
    let stakeholders: BTreeSet<PartyId> = v.contract.signatories.iter()
        .chain(&v.contract.observers).cloned().collect();
    ContractChange {
        contract: v.contract.contract_id.clone(),
        event: if v.is_unassign() { ContractEvent::Unassign { counter: v.counter } }
               else { ContractEvent::Assign { counter: v.counter } },
        local: stakeholders.intersection(local).cloned().collect(),
        stakeholders,
    }
}

impl Commitments {
    /// Load every domain's state, and check it (S2): the digests rebuilt from
    /// the active contracts must equal the stored ones.
    ///
    /// **A difference is reported, and the stored digests kept.** The store's
    /// view of a contract's domain is shared by every domain's stream, while a
    /// digest follows one stream: an assignment applied before its
    /// unassignment leaves the contract on the target in the store and still
    /// in the source's digest until the unassignment arrives, which then takes
    /// it out. A rebuild at that moment would take it out twice. The rebuild
    /// replaces the stored digests only where they are known to be behind: no
    /// state stored at all, or a mark whose apply landed and whose save did
    /// not. That crash window keeps the skew risk above, and it is named
    /// rather than closed.
    pub async fn load(store: &ParticipantStore, id: &str, domains: &BTreeSet<DomainId>,
        topologies: &Topologies) -> Result<Commitments, String>
    {
        let mut out = Commitments { id: id.to_string(), domains: BTreeMap::new(), inconsistent: BTreeSet::new() };
        for domain in domains {
            let stored = store_c::load_commitments(&store.inner, domain).await
                .map_err(|e| store_err(id, domain, e))?;
            let applied = store.applied_seq(domain).await.map_err(|e| store_err(id, domain, e))?;
            // The hosting after the last applied sequence, which every later
            // change is folded against.
            let at = u64::try_from(applied + 1).unwrap_or(0);
            let active = store_c::active_contracts(store, domain, None).await
                .map_err(|e| store_err(id, domain, e))?;
            let hosted = topologies.parties_of(domain, id, at);
            let mut rebuilt = Digests::rebuild(&active, |p| hosted.contains(p),
                peers_of(topologies, domain, id, at));
            let stored_digests = Digests { parties: stored.parties.clone(), participants: stored.participants.clone() };
            // A mark at or below the watermark: the apply landed, its digests did not.
            let behind = match stored.pending_seq {
                Some(p) => i64::try_from(p).is_ok_and(|p| p <= applied),
                None => stored.through_seq.is_none(),
            };
            let same = stored_digests.same_digests(&rebuilt);
            let digests = if same {
                stored_digests
            } else if behind {
                tracing::warn!(node = %id, %domain, applied, through = ?stored.through_seq,
                    pending = ?stored.pending_seq, "ACS digests behind the contracts after a restart; rebuilt from them");
                let since = stored.e_prev.unwrap_or(0);
                for t in rebuilt.parties.values_mut().chain(rebuilt.participants.values_mut()) {
                    t.changed_at = since;
                }
                // Every key as rebuilt, and every stored key the rebuild lacks deleted.
                let w = CommitmentWrite {
                    through_seq: u64::try_from(applied).unwrap_or(0),
                    settles: true,
                    e_prev: stored.e_prev,
                    parties: stored.parties.keys().chain(rebuilt.parties.keys()).collect::<BTreeSet<_>>()
                        .into_iter().map(|p| (p.clone(), rebuilt.parties.get(p))).collect(),
                    participants: stored.participants.keys().chain(rebuilt.participants.keys())
                        .collect::<BTreeSet<_>>().into_iter()
                        .map(|q| (q.clone(), rebuilt.participants.get(q))).collect(),
                    ..Default::default()
                };
                store_c::save_commitments(&store.inner, domain, &w).await.map_err(|e| store_err(id, domain, e))?;
                rebuilt
            } else {
                tracing::warn!(node = %id, %domain, applied, through = ?stored.through_seq,
                    stored_parties = stored_digests.parties.len(), rebuilt_parties = rebuilt.parties.len(),
                    "stored ACS digests inconsistent with the active contracts; keeping the stored ones");
                out.inconsistent.insert(domain.clone());
                stored_digests
            };
            if stored.pending_seq.is_some() && (same || !behind) {
                // A mark whose apply never landed: the delivery comes again.
                let w = CommitmentWrite { through_seq: stored.through_seq.unwrap_or(0), settles: true,
                    e_prev: stored.e_prev, ..Default::default() };
                store_c::save_commitments(&store.inner, domain, &w).await.map_err(|e| store_err(id, domain, e))?;
            }
            out.domains.insert(domain.clone(), Domain { digests, e_prev: stored.e_prev,
                periods: stored.periods, seq_of: BTreeMap::new(),
                last_seq: u64::try_from(applied).ok(), marked: false });
            if !stored.pending.is_empty() {
                tracing::info!(node = %id, %domain, pending = stored.pending.len(),
                    "ACS commitments owed from before the restart");
            }
        }
        Ok(out)
    }

    /// Mark the delivery at `seq` as about to change `domain`'s digests, before
    /// its apply writes. Called only for a change this node folds, so a
    /// delivery that touches no digest costs no write.
    pub async fn mark(&mut self, store: &ParticipantStore, domain: &DomainId, seq: u64) -> Result<(), String> {
        store_c::mark_pending(&store.inner, domain, seq).await.map_err(|e| store_err(&self.id, domain, e))?;
        self.domains.entry(domain.clone()).or_default().marked = true;
        Ok(())
    }

    /// The sends stored as owed and not yet ordered, to be sent again after a
    /// restart, as Canton resends past its send watermark.
    pub async fn resend<O>(&self, store: &ParticipantStore, routes: &BTreeMap<DomainId, Route<O>>)
        -> Result<(), String>
    where O: Orderer + Clone + Send + Sync + 'static
    {
        for domain in self.domains.keys() {
            let stored = store_c::load_commitments(&store.inner, domain).await
                .map_err(|e| store_err(&self.id, domain, e))?;
            if let (false, Some(route)) = (stored.pending.is_empty(), routes.get(domain)) {
                send(route, domain, &self.id, stored.pending, Duration::ZERO, store.inner.clone());
            }
        }
        Ok(())
    }

    /// A2: before a delivery stamped `record_time` at `seq` is applied, close
    /// the checkpoint at the last grid point it passed, if any. Owed
    /// commitments are stored with the periods, then sent after a random delay.
    pub async fn before_delivery<O>(&mut self, store: &ParticipantStore, domain: &DomainId, seq: u64,
        record_time: i64, topologies: &Topologies, route: &Route<O>) -> Result<(), String>
    where O: Orderer + Clone + Send + Sync + 'static
    {
        let id = self.id.clone();
        let d = self.domains.entry(domain.clone()).or_default();
        let last = d.last_seq.replace(seq);
        // The interval in force before this delivery: a `DomainParameters`
        // folded at `seq` applies from `seq + 1`.
        let interval = topologies.read().get(domain)
            .map_or(altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS,
                |t| t.reconciliation_interval(seq));
        let Some(e) = checkpoint_before(d.e_prev, record_time, interval) else { return Ok(()) };
        // Nothing was delivered before this, so no grid point is behind it.
        let Some(seq_e) = last else {
            d.e_prev = Some(e);
            return Ok(());
        };
        let owed = d.digests.checkpoint(d.e_prev, e);
        d.seq_of.insert(e, seq_e);
        // Keep the map to the periods still open, plus a margin.
        while d.seq_of.len() > 64 { d.seq_of.pop_first(); }
        let mut pending = Vec::new();
        for o in &owed {
            let ps = d.periods.entry(o.peer.clone()).or_default();
            ps.push(Period { from_exclusive: o.outstanding_from, to_inclusive: e, digest: o.digest,
                state: PeriodState::Outstanding });
            compact_periods(ps);
            pending.push(PendingSend { peer: o.peer.clone(), from_exclusive: o.from_exclusive,
                to_inclusive: e, digest: o.digest });
        }
        d.e_prev = Some(e);
        let w = CommitmentWrite {
            through_seq: seq_e,
            e_prev: d.e_prev,
            periods: owed.iter().map(|o| (o.peer.clone(), d.periods[&o.peer].as_slice())).collect(),
            add_pending: pending.clone(),
            ..Default::default()
        };
        store_c::save_commitments(&store.inner, domain, &w).await.map_err(|e| store_err(&id, domain, e))?;
        tracing::debug!(node = %id, %domain, seq, checkpoint = e, owed = owed.len(), "closed an ACS checkpoint");
        if !pending.is_empty() {
            let max = (interval as f64 * MAX_DELAY_FRACTION * 1000.0) as u64;
            let mut r = [0u8; 8];
            getrandom::fill(&mut r).map_err(|e| format!("no randomness for a commitment delay: {e}"))?;
            let delay = Duration::from_millis(if max == 0 { 0 } else { u64::from_le_bytes(r) % max });
            send(route, domain, &id, pending, delay, store.inner.clone());
        }
        Ok(())
    }

    /// Fold the contract changes of the sequence `seq`, stamped `record_time`,
    /// whose write has landed, and store what they changed.
    pub async fn contract_changes(&mut self, store: &ParticipantStore, domain: &DomainId, seq: u64,
        record_time: i64, changes: &[ContractChange], topologies: &Topologies) -> Result<(), String>
    {
        let peers = peers_of(topologies, domain, &self.id, seq);
        let d = self.domains.entry(domain.clone()).or_default();
        let (mut parties, mut participants) = (BTreeSet::new(), BTreeSet::new());
        for c in changes {
            if c.local.is_empty() { continue; }
            d.digests.apply_change(c, &peers, record_time);
            touched(&c.stakeholders, &peers, &mut parties, &mut participants);
        }
        self.save(store, domain, seq, parties, participants).await
    }

    /// H4 for a topology delivery at `seq`, stamped `record_time`, once folded:
    /// every party whose hosts it changed. **Every remote case of the
    /// delivery first, then every local case**, as Canton runs them, because a
    /// local case reads the peers after the whole delivery, which a later
    /// party's remote case would otherwise add to a second time.
    pub async fn hosting_changes(&mut self, store: &ParticipantStore, domain: &DomainId, seq: u64,
        record_time: i64, changed: &BTreeSet<PartyId>, topologies: &Topologies) -> Result<(), String>
    {
        let id = self.id.clone();
        let hosts = |p: &PartyId, s: u64| -> BTreeSet<String> {
            topologies.hosts_of(domain, p, s).map(|h| h.into_keys().collect()).unwrap_or_default()
        };
        let peers_after = peers_of(topologies, domain, &id, seq + 1);
        let (mut parties, mut participants) = (BTreeSet::new(), BTreeSet::new());
        let mut moves = Vec::new();
        for party in changed {
            let (before, after) = (hosts(party, seq), hosts(party, seq + 1));
            if before == after { continue; }
            // The store's contracts do not move with hosting, so they are read
            // before any digest changes.
            let contracts = if before.contains(&id) != after.contains(&id) {
                store_c::active_contracts(store, domain, Some(party)).await
                    .map_err(|e| store_err(&id, domain, e))?
            } else {
                Vec::new()
            };
            parties.insert(party.clone());
            participants.extend(before.union(&after).filter(|q| **q != id).cloned());
            for c in &contracts { touched(&c.stakeholders, &peers_after, &mut parties, &mut participants); }
            tracing::info!(node = %id, %domain, seq, party = %party.0, before = ?before, after = ?after,
                local_contracts = contracts.len(), "folding a hosting change into the ACS digests");
            moves.push(HostingMove { party: party.clone(), before, after, contracts });
        }
        self.domains.entry(domain.clone()).or_default().digests
            .hosting_changes(&id, &moves, &peers_after, record_time);
        self.save(store, domain, seq, parties, participants).await
    }

    async fn save(&mut self, store: &ParticipantStore, domain: &DomainId, seq: u64,
        parties: BTreeSet<PartyId>, participants: BTreeSet<String>) -> Result<(), String>
    {
        let Some(d) = self.domains.get_mut(domain) else { return Ok(()) };
        let settles = std::mem::take(&mut d.marked);
        if parties.is_empty() && participants.is_empty() && !settles { return Ok(()); }
        let d = &self.domains[domain];
        let w = CommitmentWrite {
            through_seq: seq,
            settles,
            e_prev: d.e_prev,
            parties: parties.into_iter().map(|p| { let t = d.digests.parties.get(&p); (p, t) }).collect(),
            participants: participants.into_iter().map(|q| { let t = d.digests.participants.get(&q); (q, t) }).collect(),
            ..Default::default()
        };
        store_c::save_commitments(&store.inner, domain, &w).await.map_err(|e| store_err(&self.id, domain, e))
    }

    /// A prune's commitment step (#254, design section 6.3): on each domain, drop the
    /// periods that end at or before its time, whatever their state, and the received
    /// commitments with them. Canton prunes its commitment stores by the same time. The
    /// worker runs it between two deliveries, so no save of its own brings a dropped period
    /// back.
    pub async fn prune(&mut self, store: &ParticipantStore, times: &[(DomainId, i64)]) -> Result<(), String> {
        for (domain, t) in times {
            let Some(d) = self.domains.get_mut(domain) else {
                // A domain this node no longer reads keeps no periods in memory; its stored
                // rows are dropped as stored.
                let stored = store_c::load_commitments(&store.inner, domain).await
                    .map_err(|e| store_err(&self.id, domain, e))?;
                let kept: Vec<(String, Vec<Period>)> = stored.periods.into_iter()
                    .map(|(q, ps)| (q, ps.into_iter().filter(|p| p.to_inclusive > *t).collect())).collect();
                let refs: Vec<(String, &[Period])> = kept.iter().map(|(q, ps)| (q.clone(), ps.as_slice())).collect();
                let n = store_c::prune_commitments(&store.inner, domain, *t, &refs).await
                    .map_err(|e| store_err(&self.id, domain, e))?;
                tracing::info!(node = %self.id, %domain, up_to = t, received = n, "pruned ACS commitments");
                continue;
            };
            let mut changed = Vec::new();
            for (peer, ps) in d.periods.iter_mut() {
                let before = ps.len();
                ps.retain(|p| p.to_inclusive > *t);
                if ps.len() != before { changed.push(peer.clone()); }
            }
            let refs: Vec<(String, &[Period])> = changed.iter().map(|q| (q.clone(), d.periods[q].as_slice())).collect();
            let n = store_c::prune_commitments(&store.inner, domain, *t, &refs).await
                .map_err(|e| store_err(&self.id, domain, e))?;
            tracing::info!(node = %self.id, %domain, up_to = t, peers = changed.len(), received = n,
                "pruned ACS commitments");
        }
        Ok(())
    }

    /// Items 9 and 10: check a commitment received at `seq`, stamped
    /// `record_time`, from `sender`, keep it, and match it. A refusal is a
    /// warning, a mismatch is the alarm, and nothing else follows (C3).
    #[allow(clippy::too_many_arguments)]
    pub async fn receive(&mut self, store: &ParticipantStore, domain: &DomainId, seq: u64,
        record_time: i64, sender: &str, c: &AcsCommitment, topologies: &Topologies) -> Result<(), String>
    {
        let id = self.id.clone();
        let d = self.domains.entry(domain.clone()).or_default();
        // The sender's key at the period's end (A1a); this run's own
        // checkpoint for that grid point names its sequence. A period whose end
        // this run never closed, after a restart, is checked at this delivery's.
        let key_seq = d.seq_of.get(&c.to_inclusive).copied().unwrap_or(seq);
        let key = topologies.read().get(domain).and_then(|t| t.member_key(&c.sender, key_seq));
        let checked = if c.sender != sender {
            Err(format!("sent by {sender} but names {} as its sender", c.sender))
        } else {
            check_received(c, domain, &id, record_time, key.as_ref()).map_err(|e| e.to_string())
        };
        if let Err(reason) = checked {
            tracing::warn!(node = %id, %domain, seq, sender = %sender, reason = %reason, "commitment refused");
            return Ok(());
        }
        store_c::record_received(&store.inner, seq, c).await.map_err(|e| store_err(&id, domain, e))?;
        let periods = d.periods.get(&c.sender).cloned().unwrap_or_default();
        let outcome = match_commitment(&periods, c.from_exclusive, c.to_inclusive, &c.digest);
        for m in &outcome.matched {
            tracing::info!(node = %id, %domain, seq, peer = %c.sender, from = m.from_exclusive,
                to = m.to_inclusive, "commitment matched");
        }
        for m in &outcome.mismatched {
            tracing::warn!(node = %id, %domain, seq, peer = %c.sender, from = m.from_exclusive,
                to = m.to_inclusive, own = %m.digest, theirs = %c.digest,
                remote_from = c.from_exclusive, remote_to = c.to_inclusive, "ACS commitment mismatch");
        }
        if outcome.unexpected {
            tracing::info!(node = %id, %domain, seq, peer = %c.sender, from = c.from_exclusive,
                to = c.to_inclusive, "unexpected commitment");
        }
        let mut after = outcome.periods;
        compact_periods(&mut after);
        if after != periods {
            d.periods.insert(c.sender.clone(), after);
            let w = CommitmentWrite { through_seq: seq, e_prev: d.e_prev,
                periods: vec![(c.sender.clone(), d.periods[&c.sender].as_slice())], ..Default::default() };
            store_c::save_commitments(&store.inner, domain, &w).await.map_err(|e| store_err(&id, domain, e))?;
        }
        Ok(())
    }
}

/// One send round (section 4): one order with an envelope per peer, each
/// addressed to that peer alone, after `delay`. Handed to a task, as a
/// confirmation response is, so the apply worker never waits on an orderer.
/// The owed rows go only once the order lands; a failure leaves them for the
/// next start.
fn send<O>(route: &Route<O>, domain: &DomainId, id: &str, sends: Vec<PendingSend>, delay: Duration,
    store: SurrealStore)
where O: Orderer + Clone + Send + Sync + 'static
{
    let (orderer, signer, domain, id) = (route.orderer.clone(), route.signer.clone(), domain.clone(), id.to_string());
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        let envelopes: Vec<Envelope> = sends.iter().map(|p| {
            let mut c = AcsCommitment { domain: domain.clone(), sender: id.clone(),
                counter_participant: p.peer.clone(), from_exclusive: p.from_exclusive,
                to_inclusive: p.to_inclusive, digest: p.digest, signature: altcanton_model::Signature::unsigned() };
            sign_commitment(&signer, &mut c);
            Envelope::to(vec![p.peer.clone()], encode_acs_commitment_bytes(&c))
        }).collect();
        match orderer.submit(id.clone(), envelopes).await {
            Ok(_) => {
                tracing::info!(node = %id, %domain, count = sends.len(),
                    to = sends.iter().map(|p| p.to_inclusive).max().unwrap_or(0), "sent ACS commitments");
                if let Err(e) = store_c::sent(&store, &domain, &sends).await {
                    tracing::error!(node = %id, %domain, error = ?e,
                        "store error recording sent ACS commitments; they are sent again after a restart");
                }
            }
            Err(e) => tracing::error!(node = %id, %domain, error = %e,
                "the orderer refused this participant's ACS commitments; they are sent again after a restart"),
        }
    }.in_current_span());
}
