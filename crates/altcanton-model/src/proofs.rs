//! Kani proofs of the canonical encoding (issue #474).
//!
//! Each `#[kani::proof]` holds for every input within its stated bound, not a sample: Kani
//! turns the function into a formula and a SAT solver shows that no input breaks an assertion,
//! or names one that does. `just verify` runs them, and the book's "Formal verification"
//! chapter says what they prove and what they do not. A normal build never sees this module,
//! because only `cargo kani` sets `cfg(kani)`.

use crate::canon::put_bytes;
use crate::value::Numeric;

/// Two fields written by [`put_bytes`] one after the other.
fn two_fields(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    put_bytes(&mut out, a);
    put_bytes(&mut out, b);
    out
}

/// §6.6's length prefix commits to the boundary between fields: two different pairs of fields
/// never write the same bytes, so no hash over them collides by moving bytes from one field to
/// the next (the `("a", "b#c")` and `("a#b", "c")` case of `put_code_ref`). Every field up to
/// four bytes; the prefix's argument does not depend on the length.
#[kani::proof]
#[kani::unwind(17)]
fn length_prefixed_fields_are_injective() {
    let (a, b) = (kani::vec::any_vec::<u8, 4>(), kani::vec::any_vec::<u8, 4>());
    let (c, d) = (kani::vec::any_vec::<u8, 4>(), kani::vec::any_vec::<u8, 4>());
    if two_fields(&a, &b) == two_fields(&c, &d) {
        assert!(a == c && b == d);
    }
}

/// A payload's `Numeric` exists only inside Daml's bounds: a scale of at most 37 and a mantissa
/// below 10^38 in absolute value, for every mantissa and scale. `Numeric::new` compares
/// `unsigned_abs`, because `i128::MIN.abs()` overflows, and this covers `i128::MIN` with the
/// rest. Its fields are private, so every numeric the host holds was built through it.
#[kani::proof]
fn a_numeric_is_built_only_inside_its_bounds() {
    let (m, scale): (i128, u8) = (kani::any(), kani::any());
    let bound = 100_000_000_000_000_000_000_000_000_000_000_000_000i128;
    let inside = scale <= 37 && m > -bound && m < bound;
    match Numeric::new(m, scale) {
        Ok(n) => { assert!(inside && n.mantissa() == m && n.scale() == scale); }
        Err(_) => { assert!(!inside); }
    }
}
