//! A downstream crate cannot opt a type back into `PayloadField` by hand.
//!
//! `PayloadField: sealed::Field`, and `sealed` is a private module of `altcanton-contract` —
//! nameable from nowhere else — so no `impl PayloadField for T` written outside this crate can
//! ever satisfy that supertrait bound. `Sneaky` supplies both trait methods on purpose, so the
//! only error left is the unsatisfied `sealed::Field` bound: an empty impl would also fail with
//! two missing methods (E0046), which any trait produces and would stay green even if the seal
//! were deleted tomorrow. Without the seal, an author could hand-roll an impl for a banned type —
//! a raw `f64`, say — and reach the WASM boundary with no derive, and none of its checks, in the
//! loop at all.

use altcanton_contract::{PayloadField, Scalar};

pub struct Sneaky(f64);

impl PayloadField for Sneaky {
    fn to_leaf(&self) -> Option<Scalar> { None }
    fn from_leaf(_: Option<&Scalar>) -> Result<Self, String> { Err("sneaky".to_string()) }
}

fn main() {}
