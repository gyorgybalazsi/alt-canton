//! Piece 3's participant half: every domain's topology as this node knows it.
//!
//! **The apply worker is the only writer**, and it folds a topology
//! transaction in the same step that stores it, so the state here never runs
//! ahead of the store a restart rebuilds it from (T10). The submission service
//! reads it to address a request and to learn which parties this node hosts.
//!
//! **A submitter reads the latest state, which is its applied head**: the fold
//! has taken in every sequence this node applied, and nothing later. That is
//! Canton's "recent snapshot". A request is judged at its own sequence, so a
//! stale read is a race the mediator settles, never a fault (the topology
//! ledger design, section 5).

use altcanton_model::topology::TopologyTransaction;
use altcanton_model::{DomainId, PartyId, Topology};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

/// The sequence that reads the latest state: every entry folded so far has
/// taken effect by then.
pub const LATEST: u64 = u64::MAX;

/// A `std` lock, never held across an `.await`.
///
/// **`seen` is each domain's last sequence the worker has read**, folded or not. A chain reader
/// waits on it before it attributes an order (piece 3, T8), because the state at `s` is final
/// once every sequence before `s` has been read.
///
/// **`outcomes` is what the worker did with each topology transaction it read** (#315 R3), kept
/// so that a caller that ordered one learns whether it folded. A broadcast channel would not do:
/// on the gRPC path the worker can fold a sequence before the caller's `Orderer::submit` returns,
/// and a channel drops what nobody was listening for. It keeps the outcomes of the last
/// [`OUTCOMES_KEPT`] topology transactions, per domain, in whole sequences.
#[derive(Clone, Debug, Default)]
pub struct Topologies {
    states: Arc<RwLock<BTreeMap<DomainId, Topology>>>,
    seen: Arc<RwLock<BTreeMap<DomainId, u64>>>,
    outcomes: Arc<Mutex<BTreeMap<DomainId, Kept>>>,
    recorded: Arc<tokio::sync::Notify>,
    /// The bound on kept outcomes; 0 means [`OUTCOMES_KEPT`]. Only a test changes it.
    outcomes_cap: usize,
}

/// One domain's kept outcomes.
#[derive(Debug, Default)]
struct Kept {
    by_sequence: BTreeMap<u64, Outcomes>,
    /// How many transactions `by_sequence` holds.
    transactions: usize,
    /// The highest sequence whose outcomes were dropped.
    evicted_through: Option<u64>,
}

/// One sequence's topology transactions and what the worker did with each, in envelope order.
type Outcomes = Vec<(TopologyTransaction, TopologyOutcome)>;

/// How many topology transactions' outcomes each domain keeps (#315 R3), counted in
/// transactions, not sequences, so a run of full batches cannot hold more than this many: about
/// 16,384 transactions of a few hundred bytes each, a few MiB. A caller reads its own outcome
/// right after its order returns, so only a backlog of this many topology transactions between
/// the two could push it out, and the caller then reads the state instead ([`Awaited::Gone`]).
/// The newest sequence is always kept, whatever its size.
pub const OUTCOMES_KEPT: usize = 16_384;

/// What this node's apply loop did with one topology transaction it read (#315 R3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopologyOutcome {
    /// Folded and stored: it takes effect from the next sequence (T2).
    Folded,
    /// Refused, with the fold's reason (T11): stored nowhere.
    Refused(String),
}

/// The answer [`Topologies::await_outcome`] gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Awaited {
    Outcome(TopologyOutcome),
    /// The sequence was read and its outcomes recorded, but the transaction is not among them.
    NotDelivered,
    /// The sequence's outcomes were recorded and have since been dropped ([`OUTCOMES_KEPT`]).
    Gone,
    /// Nothing recorded for the sequence within the wait. **A sequence that carried no topology
    /// for this node ends here too, after the whole wait**: outcomes are recorded only for
    /// sequences that carried topology, and `seen` moves before they are recorded, so it
    /// cannot tell "none" from "not yet". An order that returned a sequence put the
    /// transaction in it, so only a lost or refused delivery waits this out.
    TimedOut,
}

impl Topologies {
    /// Each domain's genesis. The apply loop folds the store's history on top
    /// of it before it reads a delivery, so a restarted node starts where it
    /// stopped. A domain named nowhere here starts from an empty genesis.
    pub fn from_genesis(domains: impl IntoIterator<Item = (DomainId, Topology)>) -> Topologies {
        Topologies { states: Arc::new(RwLock::new(domains.into_iter().collect())), ..Topologies::default() }
    }

    pub fn read(&self) -> RwLockReadGuard<'_, BTreeMap<DomainId, Topology>> {
        self.states.read().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn write(&self) -> RwLockWriteGuard<'_, BTreeMap<DomainId, Topology>> {
        self.states.write().unwrap_or_else(|e| e.into_inner())
    }

    /// Record that the worker has read `seq` on `domain`. Called once per delivery, after its
    /// topology is folded, and once after a rebuild with the store's watermark.
    pub(crate) fn mark_seen(&self, domain: &DomainId, seq: u64) {
        self.seen.write().unwrap_or_else(|e| e.into_inner()).insert(domain.clone(), seq);
    }

    /// Record what the worker did with the topology transactions of `domain`'s sequence `seq`,
    /// and wake every caller waiting on one (#315 R3). Called once per such sequence, after
    /// the accepted ones are stored.
    pub(crate) fn record_outcomes(&self, domain: &DomainId, seq: u64,
        outcomes: Vec<(TopologyTransaction, TopologyOutcome)>)
    {
        {
            let cap = if self.outcomes_cap == 0 { OUTCOMES_KEPT } else { self.outcomes_cap };
            let mut all = self.outcomes.lock().unwrap_or_else(|e| e.into_inner());
            let kept = all.entry(domain.clone()).or_default();
            kept.transactions += outcomes.len();
            if let Some(replaced) = kept.by_sequence.insert(seq, outcomes) {
                kept.transactions -= replaced.len();
            }
            while kept.transactions > cap && kept.by_sequence.len() > 1 {
                let Some((dropped, outcomes)) = kept.by_sequence.pop_first() else { break };
                kept.transactions -= outcomes.len();
                kept.evicted_through = Some(kept.evicted_through.map_or(dropped, |e| e.max(dropped)));
            }
        }
        self.recorded.notify_waiters();
    }

    /// What the worker did with `tx`, ordered on `domain` at `seq`, waiting up to `within` for
    /// it to read that sequence (#315 R3).
    pub async fn await_outcome(&self, domain: &DomainId, seq: u64, tx: &TopologyTransaction,
        within: Duration) -> Awaited
    {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            // Registered before the map is read, so a record between the read and the wait
            // still wakes this caller.
            let notified = self.recorded.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let all = self.outcomes.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(kept) = all.get(domain) {
                    if let Some(outcomes) = kept.by_sequence.get(&seq) {
                        return outcomes.iter().find(|(t, _)| t == tx)
                            .map_or(Awaited::NotDelivered, |(_, o)| Awaited::Outcome(o.clone()));
                    }
                    if kept.evicted_through.is_some_and(|e| e >= seq) {
                        return Awaited::Gone;
                    }
                }
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return Awaited::TimedOut;
            }
        }
    }

    /// [`Topologies::mark_seen`], for a test that stands in for the apply worker.
    #[cfg(feature = "testing")]
    pub fn mark_seen_for_test(&self, domain: &DomainId, seq: u64) {
        self.mark_seen(domain, seq);
    }

    /// The last sequence the worker has read on `domain`.
    pub fn seen(&self, domain: &DomainId) -> Option<u64> {
        self.seen.read().unwrap_or_else(|e| e.into_inner()).get(domain).copied()
    }

    /// `domain`'s member lists, for its chain reader and submitter.
    pub fn members(&self, domain: &DomainId) -> altcanton_chain::relay::MemberView {
        altcanton_chain::relay::MemberView::new(DomainMembers { all: self.clone(), domain: domain.clone() })
    }

    /// The participant hosting `party` on `domain`, as of `seq`, when it is
    /// the party's sole host ([`Topology::hosts`]). Every production path reads
    /// [`Topologies::hosts_of`] since piece 6.
    pub fn hosts(&self, domain: &DomainId, party: &PartyId, seq: u64) -> Option<String> {
        self.read().get(domain)?.hosts(party, seq).map(str::to_string)
    }

    /// Every host of `party` on `domain` and its permission, as of `seq`
    /// (piece 6).
    pub fn hosts_of(&self, domain: &DomainId, party: &PartyId, seq: u64)
        -> Option<BTreeMap<String, altcanton_model::topology::Permission>>
    {
        self.read().get(domain)?.hosts_of(party, seq).cloned()
    }

    /// The parties `participant` hosts on `domain`, as of `seq`. T7: this is
    /// what `--parties` used to say.
    pub fn parties_of(&self, domain: &DomainId, participant: &str, seq: u64) -> BTreeSet<PartyId> {
        self.read().get(domain).map(|t| t.parties_of(participant, seq)).unwrap_or_default()
    }

    /// The parties `participant` hosts on `domain` with a confirming
    /// permission, as of `seq`: the ones it answers for (piece 6).
    pub fn confirming_parties_of(&self, domain: &DomainId, participant: &str, seq: u64)
        -> BTreeSet<PartyId>
    {
        self.read().get(domain).map(|t| t.confirming_parties_of(participant, seq)).unwrap_or_default()
    }

    /// Whether `participant` may submit for `party` on `domain`, as of `seq`
    /// (piece 6, H5).
    pub fn may_submit(&self, domain: &DomainId, party: &PartyId, participant: &str, seq: u64) -> bool {
        self.read().get(domain).is_some_and(|t| t.may_submit(party, participant, seq))
    }

    /// The parties `participant` hosts on any domain, now.
    pub fn hosted_anywhere(&self, participant: &str) -> BTreeSet<PartyId> {
        self.read().values().flat_map(|t| t.parties_of(participant, LATEST)).collect()
    }

    /// A copy of `domain`'s state, for a caller that reads it across an await.
    pub fn snapshot(&self, domain: &DomainId) -> Topology {
        self.read().get(domain).cloned().unwrap_or_default()
    }
}

/// One domain's member history, read off [`Topologies`].
struct DomainMembers {
    all: Topologies,
    domain: DomainId,
}

impl altcanton_chain::relay::MemberHistory for DomainMembers {
    fn members_at(&self, seq: u64) -> altcanton_chain::relay::MemberKeys {
        altcanton_chain::relay::MemberKeys::keyed(
            self.all.read().get(&self.domain).map(|t| t.members(seq)).unwrap_or_default()
                .into_iter().map(|(id, k)| (id, k.and_then(|k| k.as_ed25519()))))
    }
    fn folded(&self) -> Option<u64> { self.all.seen(&self.domain) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::topology::{Mapping, Op};

    fn tx(name: &str) -> TopologyTransaction {
        TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::single_host(PartyId(format!("{name}::f")), "p1") }
    }

    fn short() -> Duration { Duration::from_millis(50) }

    #[tokio::test]
    async fn an_outcome_is_read_whether_recorded_before_or_during_the_wait() {
        let t = Topologies::default();
        let d = DomainId::new("d").unwrap();
        t.record_outcomes(&d, 3, vec![(tx("a"), TopologyOutcome::Folded),
            (tx("b"), TopologyOutcome::Refused("no".into()))]);
        assert_eq!(t.await_outcome(&d, 3, &tx("a"), short()).await, Awaited::Outcome(TopologyOutcome::Folded));
        assert_eq!(t.await_outcome(&d, 3, &tx("b"), short()).await,
            Awaited::Outcome(TopologyOutcome::Refused("no".into())));
        assert_eq!(t.await_outcome(&d, 3, &tx("c"), short()).await, Awaited::NotDelivered);
        assert_eq!(t.await_outcome(&d, 4, &tx("c"), short()).await, Awaited::TimedOut);
        let (t2, d2) = (t.clone(), d.clone());
        let later = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            t2.record_outcomes(&d2, 5, vec![(tx("e"), TopologyOutcome::Folded)]);
        });
        assert_eq!(t.await_outcome(&d, 5, &tx("e"), Duration::from_secs(5)).await,
            Awaited::Outcome(TopologyOutcome::Folded));
        later.await.unwrap();
    }

    #[tokio::test]
    async fn outcomes_are_bounded_by_transactions_and_a_dropped_one_is_gone() {
        let t = Topologies { outcomes_cap: 3, ..Topologies::default() };
        let d = DomainId::new("d").unwrap();
        t.record_outcomes(&d, 1, vec![(tx("a"), TopologyOutcome::Folded)]);
        t.record_outcomes(&d, 2, vec![(tx("b"), TopologyOutcome::Folded), (tx("c"), TopologyOutcome::Folded)]);
        // Four transactions over a cap of three: sequence 1 goes, sequence 2 stays.
        t.record_outcomes(&d, 4, vec![(tx("d"), TopologyOutcome::Folded)]);
        assert_eq!(t.await_outcome(&d, 1, &tx("a"), short()).await, Awaited::Gone);
        assert_eq!(t.await_outcome(&d, 2, &tx("c"), short()).await, Awaited::Outcome(TopologyOutcome::Folded));
        // A sequence below the eviction point that carried no topology reads as gone too,
        // and the caller then reads the state; one above it is still awaited.
        assert_eq!(t.await_outcome(&d, 0, &tx("z"), short()).await, Awaited::Gone);
        assert_eq!(t.await_outcome(&d, 3, &tx("z"), short()).await, Awaited::TimedOut);
        // One sequence larger than the cap is kept whole.
        t.record_outcomes(&d, 5, (0..5).map(|i| (tx(&format!("x{i}")), TopologyOutcome::Folded)).collect());
        assert_eq!(t.await_outcome(&d, 5, &tx("x4"), short()).await, Awaited::Outcome(TopologyOutcome::Folded));
        assert_eq!(t.await_outcome(&d, 4, &tx("d"), short()).await, Awaited::Gone);
    }
}
