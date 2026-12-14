//! Kani proofs of the ledger time check (issue #474).
//!
//! Each `#[kani::proof]` holds for every input, not a sample: Kani turns the function into a
//! formula and a SAT solver shows that no input breaks an assertion, or names one that does.
//! `just verify` runs them, and the book's "Formal verification" chapter says what they prove
//! and what they do not. A normal build never sees this module, because only `cargo kani` sets
//! `cfg(kani)`.

use crate::checks::ledger_time_within;

/// The ledger time design, L5 (`check_ledger_time`, whose rule is `ledger_time_within`), for every `i64` ledger time, record time and tolerance: the
/// check never panics (its inputs come from a peer, so a panic would stop a recipient), and it
/// accepts exactly when the ledger time is within `tolerance` of the record time on either
/// side, the distance computed in `i128`, where it cannot overflow. A negative tolerance
/// accepts nothing. This is Canton's two-sided `TimeValidator.checkTimestamps`.
#[kani::proof]
fn ledger_time_is_accepted_exactly_within_tolerance() {
    let (lt, rt, tol): (i64, i64, i64) = (kani::any(), kani::any(), kani::any());
    let ok = ledger_time_within(lt, rt, tol);
    let within = tol >= 0 && (lt as i128 - rt as i128).abs() <= tol as i128;
    assert_eq!(ok, within);
}
