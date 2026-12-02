//! `Int`, the payload integer: a 64-bit signed integer whose arithmetic fails on overflow,
//! whatever the build profile says.
//!
//! Daml's `Int` throws on overflow by the language's definition. Rust's `i64` traps only when the
//! crate is built with `overflow-checks`, and nothing in a compiled component says whether it was,
//! so a participant cannot tell. `Int` puts the check in this crate's own code: every operator calls
//! `checked_*` and panics on `None`. The guest's panic handler turns that panic into a trap, and the
//! host turns the trap into a rejected transaction. The overflow guarantee design (O1) records why.
//!
//! `#[derive(Payload)]` accepts `Int` and refuses `i64`, so a ledger integer cannot fall back to
//! silent wrapping. There is deliberately no `wrapping_*` method and no `Wrapping`-style escape.
//! Converting to `i64` with [`Int::get`] and computing there is possible, and then the build's flags
//! decide again: keep arithmetic on `Int`.

use core::fmt;
use core::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Rem, RemAssign, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Int(i64);

impl Int {
    pub const ZERO: Int = Int(0);
    pub const ONE: Int = Int(1);
    pub const MIN: Int = Int(i64::MIN);
    pub const MAX: Int = Int(i64::MAX);

    pub const fn new(v: i64) -> Int { Int(v) }
    pub const fn get(self) -> i64 { self.0 }

    /// The checked forms, for a contract that wants to handle overflow itself rather than fail.
    pub fn checked_add(self, rhs: Int) -> Option<Int> { self.0.checked_add(rhs.0).map(Int) }
    pub fn checked_sub(self, rhs: Int) -> Option<Int> { self.0.checked_sub(rhs.0).map(Int) }
    pub fn checked_mul(self, rhs: Int) -> Option<Int> { self.0.checked_mul(rhs.0).map(Int) }
    pub fn checked_div(self, rhs: Int) -> Option<Int> { self.0.checked_div(rhs.0).map(Int) }
    pub fn checked_rem(self, rhs: Int) -> Option<Int> { self.0.checked_rem(rhs.0).map(Int) }
    pub fn checked_neg(self) -> Option<Int> { self.0.checked_neg().map(Int) }
    pub fn checked_abs(self) -> Option<Int> { self.0.checked_abs().map(Int) }

    /// Fails on `Int::MIN`, whose absolute value does not fit.
    pub fn abs(self) -> Int { self.checked_abs().unwrap_or_else(|| overflow1("abs", self)) }
    pub fn signum(self) -> Int { Int(self.0.signum()) }

    pub fn checked_pow(self, exp: u32) -> Option<Int> { self.0.checked_pow(exp).map(Int) }
    /// Fails when the power does not fit.
    pub fn pow(self, exp: u32) -> Int {
        self.checked_pow(exp).unwrap_or_else(|| panic!("Int overflow: pow of {} and {}", self.0, exp))
    }
}

// `#[track_caller]` is left off on purpose: the guest's panic handler sends only the message, so a
// location would never leave the guest anyway, and the message names the operation and operands.
#[cold]
fn overflow(op: &str, a: Int, b: Int) -> ! {
    panic!("Int overflow: {op} of {} and {}", a.0, b.0)
}

#[cold]
fn overflow1(op: &str, a: Int) -> ! {
    panic!("Int overflow: {op} of {}", a.0)
}

#[cold]
fn by_zero(op: &str, a: Int) -> ! {
    panic!("Int division by zero: {op} of {}", a.0)
}

macro_rules! checked_op {
    ($Tr:ident, $f:ident, $TrA:ident, $fa:ident, $checked:ident, $name:literal) => {
        impl $Tr for Int {
            type Output = Int;
            fn $f(self, rhs: Int) -> Int {
                self.$checked(rhs).unwrap_or_else(|| overflow($name, self, rhs))
            }
        }
        /// So `count + 1` reads as it does on `i64`. The result is an `Int`, and still checked.
        impl $Tr<i64> for Int {
            type Output = Int;
            fn $f(self, rhs: i64) -> Int { $Tr::$f(self, Int(rhs)) }
        }
        /// So `1 + count` reads as `count + 1` does. Still an `Int`, still checked.
        impl $Tr<Int> for i64 {
            type Output = Int;
            fn $f(self, rhs: Int) -> Int { $Tr::$f(Int(self), rhs) }
        }
        impl $TrA for Int {
            fn $fa(&mut self, rhs: Int) { *self = $Tr::$f(*self, rhs); }
        }
        impl $TrA<i64> for Int {
            fn $fa(&mut self, rhs: i64) { *self = $Tr::$f(*self, Int(rhs)); }
        }
    };
}

checked_op!(Add, add, AddAssign, add_assign, checked_add, "add");
checked_op!(Sub, sub, SubAssign, sub_assign, checked_sub, "sub");
checked_op!(Mul, mul, MulAssign, mul_assign, checked_mul, "mul");

macro_rules! checked_div_op {
    ($Tr:ident, $f:ident, $TrA:ident, $fa:ident, $checked:ident, $name:literal) => {
        impl $Tr for Int {
            type Output = Int;
            fn $f(self, rhs: Int) -> Int {
                if rhs.0 == 0 { by_zero($name, self) }
                // The only other failure is `MIN / -1` (or `MIN % -1`), whose result does not fit.
                self.$checked(rhs).unwrap_or_else(|| overflow($name, self, rhs))
            }
        }
        impl $Tr<i64> for Int {
            type Output = Int;
            fn $f(self, rhs: i64) -> Int { $Tr::$f(self, Int(rhs)) }
        }
        /// So `1 + count` reads as `count + 1` does. Still an `Int`, still checked.
        impl $Tr<Int> for i64 {
            type Output = Int;
            fn $f(self, rhs: Int) -> Int { $Tr::$f(Int(self), rhs) }
        }
        impl $TrA for Int {
            fn $fa(&mut self, rhs: Int) { *self = $Tr::$f(*self, rhs); }
        }
        impl $TrA<i64> for Int {
            fn $fa(&mut self, rhs: i64) { *self = $Tr::$f(*self, Int(rhs)); }
        }
    };
}

checked_div_op!(Div, div, DivAssign, div_assign, checked_div, "div");
checked_div_op!(Rem, rem, RemAssign, rem_assign, checked_rem, "rem");

impl Neg for Int {
    type Output = Int;
    fn neg(self) -> Int { self.checked_neg().unwrap_or_else(|| overflow1("neg", self)) }
}

impl From<i64> for Int { fn from(v: i64) -> Int { Int(v) } }
impl From<i32> for Int { fn from(v: i32) -> Int { Int(v as i64) } }
impl From<Int> for i64 { fn from(v: Int) -> i64 { v.0 } }

/// For indexing and counting loops. Fails, rather than wraps, on a negative value.
impl TryFrom<Int> for usize {
    type Error = core::num::TryFromIntError;
    fn try_from(v: Int) -> Result<usize, Self::Error> { usize::try_from(v.0) }
}

/// So `count < 0` and `amount == 100` read as they do on `i64`.
impl PartialEq<i64> for Int { fn eq(&self, other: &i64) -> bool { self.0 == *other } }
impl PartialOrd<i64> for Int {
    fn partial_cmp(&self, other: &i64) -> Option<core::cmp::Ordering> { self.0.partial_cmp(other) }
}

impl fmt::Display for Int {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
}

impl core::iter::Sum for Int {
    fn sum<I: Iterator<Item = Int>>(iter: I) -> Int { iter.fold(Int::ZERO, |a, b| a + b) }
}

/// So `amounts.iter().sum::<Int>()` compiles, and no one reaches for `.get()` to sum.
impl<'a> core::iter::Sum<&'a Int> for Int {
    fn sum<I: Iterator<Item = &'a Int>>(iter: I) -> Int { iter.fold(Int::ZERO, |a, b| a + *b) }
}

impl core::iter::Product for Int {
    fn product<I: Iterator<Item = Int>>(iter: I) -> Int { iter.fold(Int::ONE, |a, b| a * b) }
}

impl<'a> core::iter::Product<&'a Int> for Int {
    fn product<I: Iterator<Item = &'a Int>>(iter: I) -> Int { iter.fold(Int::ONE, |a, b| a * *b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panics<F: FnOnce() -> Int + std::panic::UnwindSafe>(f: F) -> String {
        let e = std::panic::catch_unwind(f).expect_err("expected a panic");
        e.downcast_ref::<String>().cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    }

    // Under `cargo test` the dev profile has overflow-checks on, so a plain `i64` would panic
    // too. These tests prove the message comes from `Int`; the guest test in
    // `altcanton-execution/tests/overflow.rs` proves `Int` traps in a build with the checks off.
    #[test]
    fn each_operator_fails_at_its_edge_and_names_itself() {
        assert_eq!(panics(|| Int::MAX + 1), "Int overflow: add of 9223372036854775807 and 1");
        assert_eq!(panics(|| Int::MIN - 1), "Int overflow: sub of -9223372036854775808 and 1");
        assert_eq!(panics(|| Int::MAX * 2), "Int overflow: mul of 9223372036854775807 and 2");
        assert_eq!(panics(|| Int::MIN / -1), "Int overflow: div of -9223372036854775808 and -1");
        assert_eq!(panics(|| Int::MIN % Int::new(-1)), "Int overflow: rem of -9223372036854775808 and -1");
        assert_eq!(panics(|| Int::new(5) / 0), "Int division by zero: div of 5");
        assert_eq!(panics(|| Int::new(5) % 0), "Int division by zero: rem of 5");
        assert_eq!(panics(|| -Int::MIN), "Int overflow: neg of -9223372036854775808");
        assert_eq!(panics(|| Int::MIN.abs()), "Int overflow: abs of -9223372036854775808");
        assert_eq!(panics(|| Int::new(2).pow(63)), "Int overflow: pow of 2 and 63");
        assert_eq!(panics(|| 1 + Int::MAX), "Int overflow: add of 1 and 9223372036854775807");
        assert!(panics(|| [Int::MAX, Int::ONE].iter().sum::<Int>()).starts_with("Int overflow: add"));
        assert!(panics(|| [Int::MAX, Int::new(2)].into_iter().product::<Int>()).starts_with("Int overflow: mul"));
        assert!(panics(|| { let mut x = Int::MAX; x += 1; x }).starts_with("Int overflow: add"));
    }

    /// The controls: one step inside each edge computes.
    #[test]
    fn one_step_inside_each_edge_computes() {
        assert_eq!(Int::new(i64::MAX - 1) + 1, Int::MAX);
        assert_eq!(Int::new(i64::MIN + 1) - 1, Int::MIN);
        assert_eq!(Int::new(i64::MAX / 2) * 2, i64::MAX - 1);
        assert_eq!(Int::new(i64::MIN + 1) / -1, i64::MAX);
        assert_eq!(Int::new(7) % 3, 1);
        assert_eq!(-Int::new(i64::MIN + 1), i64::MAX);
        assert!(Int::new(-1) < 0);
        assert_eq!([Int::new(2), Int::new(3)].into_iter().sum::<Int>(), 5);
        assert_eq!([Int::new(2), Int::new(3)].iter().sum::<Int>(), 5);
        assert_eq!([Int::new(2), Int::new(3)].iter().product::<Int>(), 6);
        assert_eq!(Int::new(2).pow(62), 1i64 << 62);
        assert_eq!(10 - Int::new(3), 7);
        assert_eq!(Int::MAX.checked_add(Int::ONE), None);
        let five: Int = 5.into();
        assert_eq!(five, 5);
    }
}
