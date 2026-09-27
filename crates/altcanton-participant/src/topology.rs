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
#[derive(Clone, Debug, Default)]
pub struct Topologies(Arc<RwLock<BTreeMap<DomainId, Topology>>>);

impl Topologies {
    /// Each domain's genesis. The apply loop folds the store's history on top
    /// of it before it reads a delivery, so a restarted node starts where it
    /// stopped. A domain named nowhere here starts from an empty genesis.
    pub fn from_genesis(domains: impl IntoIterator<Item = (DomainId, Topology)>) -> Topologies {
        Topologies(Arc::new(RwLock::new(domains.into_iter().collect())))
    }

    pub fn read(&self) -> RwLockReadGuard<'_, BTreeMap<DomainId, Topology>> {
        self.0.read().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn write(&self) -> RwLockWriteGuard<'_, BTreeMap<DomainId, Topology>> {
        self.0.write().unwrap_or_else(|e| e.into_inner())
    }

    /// The participant hosting `party` on `domain`, as of `seq`.
    pub fn hosts(&self, domain: &DomainId, party: &PartyId, seq: u64) -> Option<String> {
        self.read().get(domain)?.hosts(party, seq).map(str::to_string)
    }

    /// The parties `participant` hosts on `domain`, as of `seq`. T7: this is
    /// what `--parties` used to say.
    pub fn parties_of(&self, domain: &DomainId, participant: &str, seq: u64) -> BTreeSet<PartyId> {
        self.read().get(domain).map(|t| t.parties_of(participant, seq)).unwrap_or_default()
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
