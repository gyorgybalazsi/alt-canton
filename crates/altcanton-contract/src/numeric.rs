//! `Numeric<S>`, a fixed-point decimal at scale `S`, as Daml's `Numeric n`.
//!
//! The value is `mantissa × 10^-S`, with `|mantissa| < 10^38` and `S` at most 37, the bounds the
//! host's `altcanton_model::value::Numeric` holds. The scale is part of the type, so a
//! `Numeric<2>` and a `Numeric<10>` cannot be added by mistake, and a payload carrying another
//! scale is refused when it is read.
//!
//! Every operator fails on a result outside the bounds, whatever the build profile says, as `Int`
//! does (the overflow guarantee design, O1). The `checked_*` forms answer `None` instead.
//! Multiplying or dividing two numerics needs a rounding rule and a result scale, which Daml
//! states and this crate does not yet; scaling by an `Int` is exact and is here.

use core::fmt;
use core::ops::{Add, Neg, Sub};
use crate::Int;

/// 10^38, the exclusive bound on a mantissa.
const BOUND: i128 = 100_000_000_000_000_000_000_000_000_000_000_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Numeric<const S: u8>(i128);

impl<const S: u8> Numeric<S> {
    /// Refuses a scale above 37 when the type is used, rather than when a value crosses.
    const SCALE_OK: () = assert!(S <= 37, "a Numeric's scale is at most 37");

    pub const ZERO: Numeric<S> = Numeric(0);

    /// `mantissa × 10^-S`, or `None` when the mantissa has more than 38 digits.
    pub const fn checked_from_mantissa(mantissa: i128) -> Option<Self> {
        let () = Self::SCALE_OK;
        if mantissa <= -BOUND || mantissa >= BOUND { None } else { Some(Numeric(mantissa)) }
    }
    /// `mantissa × 10^-S`. Fails when the mantissa has more than 38 digits.
    pub fn from_mantissa(mantissa: i128) -> Self {
        Self::checked_from_mantissa(mantissa)
            .unwrap_or_else(|| panic!("Numeric out of range: mantissa {mantissa}"))
    }
    /// The whole number `n`, at scale `S`.
    pub fn checked_from_int(n: Int) -> Option<Self> {
        (n.get() as i128).checked_mul(10i128.pow(S as u32)).and_then(Self::checked_from_mantissa)
    }
    pub fn from_int(n: Int) -> Self {
        Self::checked_from_int(n).unwrap_or_else(|| panic!("Numeric overflow: {n} at scale {S}"))
    }
    pub const fn mantissa(self) -> i128 { self.0 }
    pub const fn scale(self) -> u8 { S }

    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        self.0.checked_add(rhs.0).and_then(Self::checked_from_mantissa)
    }
    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        self.0.checked_sub(rhs.0).and_then(Self::checked_from_mantissa)
    }
    pub fn checked_neg(self) -> Option<Self> { Self::checked_from_mantissa(-self.0) }
    /// `self × n`, exact at the same scale.
    pub fn checked_mul_int(self, n: Int) -> Option<Self> {
        self.0.checked_mul(n.get() as i128).and_then(Self::checked_from_mantissa)
    }
    pub fn mul_int(self, n: Int) -> Self {
        self.checked_mul_int(n).unwrap_or_else(|| panic!("Numeric overflow: mul of {self} and {n}"))
    }
}

impl<const S: u8> Add for Numeric<S> {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        self.checked_add(rhs).unwrap_or_else(|| panic!("Numeric overflow: add of {self} and {rhs}"))
    }
}
impl<const S: u8> Sub for Numeric<S> {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        self.checked_sub(rhs).unwrap_or_else(|| panic!("Numeric overflow: sub of {self} and {rhs}"))
    }
}
// A mantissa's bound is symmetric, so a negation never leaves it; checked anyway, for one rule.
impl<const S: u8> Neg for Numeric<S> {
    type Output = Self;
    fn neg(self) -> Self {
        self.checked_neg().unwrap_or_else(|| panic!("Numeric overflow: neg of {self}"))
    }
}

/// The decimal text, `S` digits after the point, as Daml's ledger API writes a Numeric.
impl<const S: u8> fmt::Display for Numeric<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = alloc::format!("{:0>width$}", self.0.unsigned_abs(), width = S as usize + 1);
        let sign = if self.0 < 0 { "-" } else { "" };
        if S == 0 {
            return write!(f, "{sign}{digits}");
        }
        let (int, frac) = digits.split_at(digits.len() - S as usize);
        write!(f, "{sign}{int}.{frac}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panics<T, F: FnOnce() -> T + std::panic::UnwindSafe>(f: F) -> String {
        let e = std::panic::catch_unwind(f).err().expect("expected a panic");
        e.downcast_ref::<String>().cloned().unwrap_or_default()
    }

    #[test]
    fn the_mantissa_bound_holds_at_its_boundary() {
        assert!(Numeric::<0>::checked_from_mantissa(BOUND - 1).is_some());
        assert!(Numeric::<0>::checked_from_mantissa(BOUND).is_none());
        assert!(Numeric::<0>::checked_from_mantissa(-BOUND + 1).is_some());
        assert!(Numeric::<0>::checked_from_mantissa(-BOUND).is_none());
    }

    #[test]
    fn arithmetic_fails_rather_than_leaving_the_bound() {
        let max = Numeric::<2>::from_mantissa(BOUND - 1);
        assert!(panics(|| max + Numeric::from_mantissa(1)).starts_with("Numeric overflow: add"));
        assert!(panics(|| -max - Numeric::from_mantissa(1)).starts_with("Numeric overflow: sub"));
        assert_eq!(Numeric::<2>::from_int(Int::new(3)).mantissa(), 300);
        assert_eq!(Numeric::<2>::from_mantissa(150).mul_int(Int::new(3)).mantissa(), 450);
    }

    #[test]
    fn it_displays_as_a_decimal() {
        assert_eq!(Numeric::<2>::from_mantissa(-12345).to_string(), "-123.45");
        assert_eq!(Numeric::<3>::from_mantissa(5).to_string(), "0.005");
        assert_eq!(Numeric::<0>::from_mantissa(7).to_string(), "7");
    }
}
