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

use altcanton_model::{DomainId, PartyId, Topology};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// The sequence that reads the latest state: every entry folded so far has
/// taken effect by then.
pub const LATEST: u64 = u64::MAX;

/// A `std` lock, never held across an `.await`.
///
/// **`seen` is each domain's last sequence the worker has read**, folded or not. A chain reader
/// waits on it before it attributes an order (piece 3, T8), because the state at `s` is final
/// once every sequence before `s` has been read.
#[derive(Clone, Debug, Default)]
pub struct Topologies {
    states: Arc<RwLock<BTreeMap<DomainId, Topology>>>,
    seen: Arc<RwLock<BTreeMap<DomainId, u64>>>,
}

impl Topologies {
    /// Each domain's genesis. The apply loop folds the store's history on top
    /// of it before it reads a delivery, so a restarted node starts where it
    /// stopped. A domain named nowhere here starts from an empty genesis.
    pub fn from_genesis(domains: impl IntoIterator<Item = (DomainId, Topology)>) -> Topologies {
        Topologies { states: Arc::new(RwLock::new(domains.into_iter().collect())), seen: Arc::default() }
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
