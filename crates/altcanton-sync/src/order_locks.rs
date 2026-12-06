//! Piece 4's in-flight lock set, as the gRPC sequencer holds it (N3, N5, N8, N9).
//!
//! A nullifier is taken when its request is ordered and released when that
//! request's verdict is ordered, approve or reject. A lock its holder still holds
//! `ttl` sequences after it was taken may be taken over by a new order (N9), and
//! the old holder's release then fails `StaleRelease`. The Solana program in 4-3
//! applies the same rules, in the same order: release, take, then the sequence.
//!
//! **An order is admitted whole or refused whole.** Every rule is checked before
//! anything moves, so a refusal leaves the set exactly as it was, and the caller
//! assigns no sequence.

use altcanton_chain::{OrderError, OrderItem};
use altcanton_validation::Hash;
use std::collections::{BTreeMap, BTreeSet};

/// N9's default `D`, in sequences. It was set at twice the mediator's old deadline of
/// 20 sequences, which issue #86 replaced with a record-time timeout.
pub const DEFAULT_LOCK_TTL: u64 = 40;

/// What a request took when it was ordered.
struct Holding {
    nullifiers: Vec<Hash>,
    /// False once any of its locks was taken over. A release of it is then stale.
    intact: bool,
}

pub struct OrderLocks {
    mediator: String,
    ttl: u64,
    /// Each held nullifier and the sequence of the request holding it.
    held: BTreeMap<Hash, u64>,
    by_holder: BTreeMap<u64, Holding>,
}

impl OrderLocks {
    pub fn new(mediator: impl Into<String>, ttl: u64) -> OrderLocks {
        OrderLocks { mediator: mediator.into(), ttl, held: BTreeMap::new(), by_holder: BTreeMap::new() }
    }

    /// Admit `item` at sequence `next`, or refuse it with nothing changed.
    pub fn admit(&mut self, next: u64, item: &OrderItem) -> Result<(), OrderError> {
        // Rule 5, release. Only the mediator, and only a request that still holds
        // every lock it took.
        let release = item.release.as_ref().map(|r| r.holder);
        if let Some(release) = release {
            if item.sender != self.mediator {
                return Err(OrderError::NotTheMediator { sender: item.sender.clone() });
            }
            match self.by_holder.get(&release) {
                Some(h) if h.intact => {}
                _ => return Err(OrderError::StaleRelease { release }),
            }
        }
        // Rule 6, take. A duplicate within the list, or a lock another request
        // holds and has held for fewer than `ttl` sequences, refuses the order.
        let mut seen = BTreeSet::new();
        for n in &item.nullifiers {
            if !seen.insert(*n) {
                return Err(OrderError::DuplicateNullifier { nullifier: *n });
            }
            if let Some(&holder) = self.held.get(n)
                && Some(holder) != release
                && holder.saturating_add(self.ttl) > next
            {
                return Err(OrderError::Conflict { nullifier: *n });
            }
        }
        // Every rule passed: move.
        if let Some(release) = release {
            let h = self.by_holder.remove(&release).expect("checked above");
            for n in h.nullifiers { self.held.remove(&n); }
        }
        if !item.nullifiers.is_empty() {
            for n in &item.nullifiers {
                if let Some(old) = self.held.insert(*n, next)
                    && let Some(h) = self.by_holder.get_mut(&old)
                {
                    h.intact = false;
                    h.nullifiers.retain(|m| m != n);
                    if h.nullifiers.is_empty() { self.by_holder.remove(&old); }
                }
            }
            self.by_holder.insert(next, Holding { nullifiers: item.nullifiers.clone(), intact: true });
        }
        Ok(())
    }

    /// The sequence holding `n`, if any. For tests and events.
    pub fn holder(&self, n: &Hash) -> Option<u64> { self.held.get(n).copied() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_chain::Release;

    fn h(b: u8) -> Hash { Hash([b; 32]) }
    fn take(ns: &[u8]) -> OrderItem {
        OrderItem { sender: "p1".into(), envelopes: vec![], nullifiers: ns.iter().map(|b| h(*b)).collect(),
            release: None, max_record_time: None }
    }
    fn release(seq: u64) -> OrderItem {
        OrderItem { sender: "mediator".into(), envelopes: vec![], nullifiers: vec![],
            release: Some(Release { holder: seq, nullifiers: vec![] }), max_record_time: None }
    }
    fn locks() -> OrderLocks { OrderLocks::new("mediator", 40) }

    #[test]
    fn a_second_request_on_a_held_nullifier_is_refused() {
        let mut l = locks();
        l.admit(0, &take(&[1, 2])).unwrap();
        assert!(matches!(l.admit(1, &take(&[3, 2])), Err(OrderError::Conflict { nullifier }) if nullifier == h(2)));
        // Refused whole: nullifier 3 was not taken.
        assert_eq!(l.holder(&h(3)), None);
    }

    #[test]
    fn a_release_frees_every_lock_its_request_took() {
        let mut l = locks();
        l.admit(0, &take(&[1, 2])).unwrap();
        l.admit(1, &release(0)).unwrap();
        assert_eq!((l.holder(&h(1)), l.holder(&h(2))), (None, None));
        l.admit(2, &take(&[1])).unwrap();
        assert_eq!(l.holder(&h(1)), Some(2));
    }

    /// The comparison boundary (issue #154): refused at `holder + ttl - 1`,
    /// taken over at `holder + ttl`.
    #[test]
    fn a_lock_expires_exactly_at_holder_plus_ttl() {
        let mut l = locks();
        l.admit(5, &take(&[1])).unwrap();
        assert!(matches!(l.admit(44, &take(&[1])), Err(OrderError::Conflict { .. })));
        l.admit(45, &take(&[1])).unwrap();
        assert_eq!(l.holder(&h(1)), Some(45));
    }

    #[test]
    fn a_release_after_a_takeover_is_stale_and_leaves_the_new_holder() {
        let mut l = locks();
        l.admit(0, &take(&[1, 2])).unwrap();
        l.admit(40, &take(&[1])).unwrap();
        assert!(matches!(l.admit(41, &release(0)), Err(OrderError::StaleRelease { release: 0 })));
        assert_eq!(l.holder(&h(1)), Some(40));
    }

    #[test]
    fn only_the_mediator_releases() {
        let mut l = locks();
        l.admit(0, &take(&[1])).unwrap();
        let mut r = release(0);
        r.sender = "p1".into();
        assert!(matches!(l.admit(1, &r), Err(OrderError::NotTheMediator { .. })));
        assert_eq!(l.holder(&h(1)), Some(0));
    }

    #[test]
    fn a_second_release_of_one_request_is_stale() {
        let mut l = locks();
        l.admit(0, &take(&[1])).unwrap();
        l.admit(1, &release(0)).unwrap();
        assert!(matches!(l.admit(2, &release(0)), Err(OrderError::StaleRelease { .. })));
    }

    #[test]
    fn a_duplicate_within_one_order_is_refused() {
        let mut l = locks();
        assert!(matches!(l.admit(0, &take(&[1, 1])), Err(OrderError::DuplicateNullifier { .. })));
        assert_eq!(l.holder(&h(1)), None);
    }

    /// A request that takes nothing has nothing to release. The mediator never
    /// sends a release for it; one sent anyway is stale rather than a no-op.
    #[test]
    fn a_release_of_a_request_that_took_nothing_is_stale() {
        let mut l = locks();
        l.admit(0, &take(&[])).unwrap();
        assert!(matches!(l.admit(1, &release(0)), Err(OrderError::StaleRelease { .. })));
    }
}
