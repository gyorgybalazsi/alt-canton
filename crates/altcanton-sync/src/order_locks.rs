//! Piece 4's in-flight lock set, as the gRPC sequencer holds it (N3, N5, N8, N9).
//!
//! A nullifier is taken when its request is ordered and released when that
//! request's verdict is ordered, approve or reject. A lock its holder still holds
//! may be taken over by a new order whose record time is strictly past the lock's
//! own plus `ttl` (N9, in record time since issue #310), and the old holder's
//! release then fails `StaleRelease`.
//!
//! **Record time, not sequences, since issue #310.** The mediator's deadline is in
//! record time (#86), and a TTL counted in sequences let any sender expire a live
//! request's locks by ordering cheap items. No count of orders moves record time. The Solana program in 4-3
//! applies the same rules, in the same order: release, take, then the sequence.
//!
//! **An order is admitted whole or refused whole.** Every rule is checked before
//! anything moves, so a refusal leaves the set exactly as it was, and the caller
//! assigns no sequence.

use altcanton_chain::{OrderError, OrderItem};
use altcanton_validation::Hash;
use std::collections::{BTreeMap, BTreeSet};

/// N9's default `D`, in milliseconds of record time: twice the mediator's default
/// confirmation timeout of 30 s, as the old 40 sequences were twice its old deadline of
/// 20. The margin past the timeout covers the verdict's own trip to the orderer.
pub const DEFAULT_LOCK_TTL_MS: u64 = 60_000;

/// What a request took when it was ordered.
struct Holding {
    nullifiers: Vec<Hash>,
    /// False once any of its locks was taken over. A release of it is then stale.
    intact: bool,
}

pub struct OrderLocks {
    mediator: String,
    /// `D`, in microseconds of record time.
    ttl: i64,
    /// Each held nullifier, the sequence of the request holding it, and the record
    /// time it was taken at.
    held: BTreeMap<Hash, (u64, i64)>,
    by_holder: BTreeMap<u64, Holding>,
}

impl OrderLocks {
    /// `ttl_ms` is `D` in milliseconds of record time.
    pub fn new(mediator: impl Into<String>, ttl_ms: u64) -> OrderLocks {
        let ttl = i64::try_from(ttl_ms.saturating_mul(1_000)).unwrap_or(i64::MAX);
        OrderLocks { mediator: mediator.into(), ttl, held: BTreeMap::new(), by_holder: BTreeMap::new() }
    }

    /// Admit `item` at sequence `next`, stamped `record_time` (microseconds), or refuse
    /// it with nothing changed.
    pub fn admit(&mut self, next: u64, record_time: i64, item: &OrderItem) -> Result<(), OrderError> {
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
        // took at a record time this order's is not strictly past by `ttl`, refuses
        // the order. Strictly past, as the mediator's deadline is.
        let mut seen = BTreeSet::new();
        for n in &item.nullifiers {
            if !seen.insert(*n) {
                return Err(OrderError::DuplicateNullifier { nullifier: *n });
            }
            if let Some(&(holder, taken_at)) = self.held.get(n)
                && Some(holder) != release
                && record_time <= taken_at.saturating_add(self.ttl)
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
                if let Some((old, _)) = self.held.insert(*n, (next, record_time))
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
    pub fn holder(&self, n: &Hash) -> Option<u64> { self.held.get(n).map(|(h, _)| *h) }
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
    /// `D` of 40 ms, so 40 000 µs of record time.
    fn locks() -> OrderLocks { OrderLocks::new("mediator", 40) }
    /// Sequence `seq`, stamped one millisecond per sequence, the shape most tests use.
    fn at(seq: u64) -> i64 { seq as i64 * 1_000 }

    #[test]
    fn a_second_request_on_a_held_nullifier_is_refused() {
        let mut l = locks();
        l.admit(0, at(0), &take(&[1, 2])).unwrap();
        assert!(matches!(l.admit(1, at(1), &take(&[3, 2])), Err(OrderError::Conflict { nullifier }) if nullifier == h(2)));
        // Refused whole: nullifier 3 was not taken.
        assert_eq!(l.holder(&h(3)), None);
    }

    #[test]
    fn a_release_frees_every_lock_its_request_took() {
        let mut l = locks();
        l.admit(0, at(0), &take(&[1, 2])).unwrap();
        l.admit(1, at(1), &release(0)).unwrap();
        assert_eq!((l.holder(&h(1)), l.holder(&h(2))), (None, None));
        l.admit(2, at(2), &take(&[1])).unwrap();
        assert_eq!(l.holder(&h(1)), Some(2));
    }

    /// The comparison boundary (issues #154 and #310): refused at exactly
    /// `taken_at + ttl`, taken over one microsecond later.
    #[test]
    fn a_lock_expires_one_microsecond_past_taken_at_plus_ttl() {
        let mut l = locks();
        l.admit(5, 7_000, &take(&[1])).unwrap();
        assert!(matches!(l.admit(6, 47_000, &take(&[1])), Err(OrderError::Conflict { .. })));
        l.admit(7, 47_001, &take(&[1])).unwrap();
        assert_eq!(l.holder(&h(1)), Some(7));
    }

    /// Issue #310: no count of orders expires a lock. A million junk orders stamped
    /// inside the TTL leave the holder's lock, its release still frees it, and only
    /// record time past `taken_at + ttl` lets another request take it.
    #[test]
    fn many_orders_inside_the_ttl_do_not_expire_a_lock() {
        let mut l = locks();
        l.admit(0, 0, &take(&[1])).unwrap();
        for seq in 1..1_000_000u64 {
            l.admit(seq, 39_999, &take(&[])).unwrap();
        }
        assert!(matches!(l.admit(1_000_000, 40_000, &take(&[1])), Err(OrderError::Conflict { .. })));
        assert_eq!(l.holder(&h(1)), Some(0));
        l.admit(1_000_001, 40_000, &release(0)).unwrap();
        assert_eq!(l.holder(&h(1)), None);
    }

    /// A takeover restarts the clock: the new holder's lock is judged from its own
    /// record time, not the one it replaced.
    #[test]
    fn a_takeover_holds_for_its_own_ttl() {
        let mut l = locks();
        l.admit(0, 0, &take(&[1])).unwrap();
        l.admit(1, 40_001, &take(&[1])).unwrap();
        assert!(matches!(l.admit(2, 80_001, &take(&[1])), Err(OrderError::Conflict { .. })));
        l.admit(3, 80_002, &take(&[1])).unwrap();
        assert_eq!(l.holder(&h(1)), Some(3));
    }

    #[test]
    fn a_release_after_a_takeover_is_stale_and_leaves_the_new_holder() {
        let mut l = locks();
        l.admit(0, at(0), &take(&[1, 2])).unwrap();
        l.admit(41, at(41), &take(&[1])).unwrap();
        assert!(matches!(l.admit(42, at(42), &release(0)), Err(OrderError::StaleRelease { release: 0 })));
        assert_eq!(l.holder(&h(1)), Some(41));
    }

    #[test]
    fn only_the_mediator_releases() {
        let mut l = locks();
        l.admit(0, at(0), &take(&[1])).unwrap();
        let mut r = release(0);
        r.sender = "p1".into();
        assert!(matches!(l.admit(1, at(1), &r), Err(OrderError::NotTheMediator { .. })));
        assert_eq!(l.holder(&h(1)), Some(0));
    }

    #[test]
    fn a_second_release_of_one_request_is_stale() {
        let mut l = locks();
        l.admit(0, at(0), &take(&[1])).unwrap();
        l.admit(1, at(1), &release(0)).unwrap();
        assert!(matches!(l.admit(2, at(2), &release(0)), Err(OrderError::StaleRelease { .. })));
    }

    #[test]
    fn a_duplicate_within_one_order_is_refused() {
        let mut l = locks();
        assert!(matches!(l.admit(0, at(0), &take(&[1, 1])), Err(OrderError::DuplicateNullifier { .. })));
        assert_eq!(l.holder(&h(1)), None);
    }

    /// A request that takes nothing has nothing to release. The mediator never
    /// sends a release for it; one sent anyway is stale rather than a no-op.
    #[test]
    fn a_release_of_a_request_that_took_nothing_is_stale() {
        let mut l = locks();
        l.admit(0, at(0), &take(&[])).unwrap();
        assert!(matches!(l.admit(1, at(1), &release(0)), Err(OrderError::StaleRelease { .. })));
    }
}
