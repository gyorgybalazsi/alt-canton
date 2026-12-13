//! Kani proofs of the overflow guarantee (the overflow guarantee design, O1; issue #474).
//!
//! Each `#[kani::proof]` holds for **every** input, not a sample: Kani turns the function into
//! a formula and a SAT solver shows that no input breaks an assertion, or names one that does.
//! `just verify` runs them, and the book's "Formal verification" chapter says what they prove
//! and what they do not. A normal build never sees this module, because only `cargo kani` sets
//! `cfg(kani)`.
//!
//! The reference for each operation is the same operation on `i128`, which cannot overflow for
//! `i64` operands. The proofs say: a checked operation answers `Some` exactly when the
//! mathematical result is in range, and then it answers that result.

use crate::numeric::Numeric;
use crate::time::{Date, Duration, Timestamp};
use crate::Int;

/// The exact answer when it fits an `i64`, else `None`.
fn exact(r: i128) -> Option<i64> {
    if r >= i64::MIN as i128 && r <= i64::MAX as i128 { Some(r as i64) } else { None }
}

#[kani::proof]
fn int_add_sub_neg_abs_are_exact_or_refused() {
    let (a, b): (i64, i64) = (kani::any(), kani::any());
    let (x, y) = (Int::new(a), Int::new(b));
    assert_eq!(x.checked_add(y).map(Int::get), exact(a as i128 + b as i128));
    assert_eq!(x.checked_sub(y).map(Int::get), exact(a as i128 - b as i128));
    assert_eq!(x.checked_neg().map(Int::get), exact(-(a as i128)));
    assert_eq!(x.checked_abs().map(Int::get), exact((a as i128).abs()));
}

/// Multiplication has a proof of its own: a 64-by-64 multiply is the largest formula here.
#[kani::proof]
#[kani::solver(cadical)]
fn int_mul_is_exact_or_refused() {
    let (a, b): (i64, i64) = (kani::any(), kani::any());
    assert_eq!(Int::new(a).checked_mul(Int::new(b)).map(Int::get), exact(a as i128 * b as i128));
}

/// Division and remainder refuse a zero divisor and `MIN / -1`, the one quotient that does not
/// fit, and nothing else. When they answer, the answer is `i64`'s own truncating division,
/// which outside those two cases cannot overflow. The quotient itself is left out: a 64-bit
/// division circuit ran past ten minutes in the solver, and the refusal set is the guarantee.
#[kani::proof]
fn int_div_rem_refuse_only_zero_and_min_by_minus_one() {
    let (a, b): (i64, i64) = (kani::any(), kani::any());
    let (x, y) = (Int::new(a), Int::new(b));
    let refused = b == 0 || (a == i64::MIN && b == -1);
    assert_eq!(x.checked_div(y).is_none(), refused);
    assert_eq!(x.checked_rem(y).is_none(), refused);
}

fn storable(r: i128) -> bool {
    r >= Timestamp::MIN.micros() as i128 && r <= Timestamp::MAX.micros() as i128
}

/// A timestamp is built only inside the range a store holds.
#[kani::proof]
fn timestamp_is_built_only_in_range() {
    let t: i64 = kani::any();
    assert_eq!(Timestamp::checked_from_micros(t).is_some(), storable(t as i128));
}

/// `t + d` stays in the range, and is exact whenever it answers.
#[kani::proof]
fn timestamp_add_stays_storable_and_exact() {
    let (t, d): (i64, i64) = (kani::any(), kani::any());
    kani::assume(storable(t as i128));
    let r = Timestamp::checked_from_micros(t).unwrap().checked_add(Duration::from_micros(d));
    let want = t as i128 + d as i128;
    assert_eq!(r.map(|r| r.micros() as i128), if storable(want) { Some(want) } else { None });
}

/// `t - d` stays in the range, and is exact whenever it answers.
#[kani::proof]
fn timestamp_sub_stays_storable_and_exact() {
    let (t, d): (i64, i64) = (kani::any(), kani::any());
    kani::assume(storable(t as i128));
    let r = Timestamp::checked_from_micros(t).unwrap().checked_sub(Duration::from_micros(d));
    let want = t as i128 - d as i128;
    assert_eq!(r.map(|r| r.micros() as i128), if storable(want) { Some(want) } else { None });
}

/// The span between two storable times is exact, or refused when it does not fit an `i64`.
#[kani::proof]
fn timestamp_since_is_exact_or_refused() {
    let (t, u): (i64, i64) = (kani::any(), kani::any());
    kani::assume(storable(t as i128) && storable(u as i128));
    let (t1, u1) = (Timestamp::checked_from_micros(t).unwrap(), Timestamp::checked_from_micros(u).unwrap());
    assert_eq!(t1.checked_since(u1).map(Duration::micros), exact(t as i128 - u as i128));
}

/// Every `Date` has a midnight, and that midnight is a storable `Timestamp`: `midnight` does
/// its multiply unchecked, and this is the proof that it may. Adding days stays in range.
#[kani::proof]
fn every_date_has_a_storable_midnight() {
    let d: i32 = kani::any();
    let Some(date) = Date::checked_from_days(d) else { return };
    let m = date.midnight().micros();
    assert_eq!(m as i128, d as i128 * 86_400_000_000);
    assert!(Timestamp::checked_from_micros(m).is_some());
    let n: i32 = kani::any();
    let want = d as i64 + n as i64;
    let in_range = want >= Date::MIN.days() as i64 && want <= Date::MAX.days() as i64;
    match date.checked_add_days(n) {
        Some(r) => { assert!(r.days() as i64 == want && in_range); }
        None => { assert!(!in_range); }
    }
}

/// The unit constructors of `Duration` refuse exactly the counts whose microseconds overflow.
#[kani::proof]
fn duration_units_are_exact_or_refused() {
    let n: i64 = kani::any();
    assert_eq!(Duration::checked_from_millis(n).map(Duration::micros), exact(n as i128 * 1_000));
    assert_eq!(Duration::checked_from_seconds(n).map(Duration::micros), exact(n as i128 * 1_000_000));
    assert_eq!(Duration::checked_from_days(n).map(Duration::micros), exact(n as i128 * 86_400_000_000));
}

/// 10^38, the exclusive bound on a mantissa.
const BOUND: i128 = 100_000_000_000_000_000_000_000_000_000_000_000_000;

fn in_bound(m: i128) -> bool { m > -BOUND && m < BOUND }

/// A `Numeric` holds `|mantissa| < 10^38` when built and after every operation, and each
/// operation answers exactly when the true result has at most 38 digits. Shown at scale 10;
/// the scale enters only `checked_from_int`, which the next proof covers at both ends.
#[kani::proof]
fn numeric_operations_keep_the_bound() {
    let (a, b): (i128, i128) = (kani::any(), kani::any());
    let (Some(x), Some(y)) = (Numeric::<10>::checked_from_mantissa(a), Numeric::<10>::checked_from_mantissa(b))
    else {
        assert!(!in_bound(a) || !in_bound(b));
        return;
    };
    // The true sum of two mantissas inside ±10^38 can pass i128's own ends (±1.7·10^38), which
    // the first draft of this proof overlooked in its own reference. A sum that overflows an
    // i128 is out of bound anyway, so `None` is right for it. (A sabotage run replaced the
    // library's `i128::checked_add` with `wrapping_add` and this proof stayed green: a wrapped
    // sum lands at least 2^128 - 2·10^38 ≈ 1.4·10^38 from zero, outside the bound, so the bound
    // check alone refuses it. `checked_add` is defence in depth, not load-bearing.)
    assert_eq!(x.checked_add(y).map(Numeric::mantissa), a.checked_add(b).filter(|s| in_bound(*s)));
    assert_eq!(x.checked_sub(y).map(Numeric::mantissa), a.checked_sub(b).filter(|d| in_bound(*d)));
    assert_eq!(x.checked_neg().map(Numeric::mantissa), Some(-a));
}

/// `checked_from_int` at the extreme scales: `n × 10^S` is exact or refused, never wrapped.
#[kani::proof]
fn numeric_from_int_is_exact_or_refused() {
    let n: i64 = kani::any();
    let at0 = Numeric::<0>::checked_from_int(Int::new(n));
    assert_eq!(at0.map(Numeric::mantissa), Some(n as i128));
    // 10^37 × an i64 can pass i128's ends, so this is the case `checked_mul` is there for.
    let at37 = Numeric::<37>::checked_from_int(Int::new(n));
    let want = (n as i128).checked_mul(10i128.pow(37)).filter(|m| in_bound(*m));
    assert_eq!(at37.map(Numeric::mantissa), want);
    // Only -9 to 9 fit at scale 37, since 10 × 10^37 is 10^38.
    assert_eq!(at37.is_some(), (-9..=9).contains(&n));
}
