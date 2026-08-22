//! `u64` cannot be a payload field.
//!
//! `Scalar::Num` holds an `i64`, so a `u64` above `i64::MAX` has no representation. The old JSON
//! scheme caught this at commit time as `LoweringError::OversizedInt`, after a transaction had
//! already been built and sent. No `impl PayloadScalar for u64` exists, so an over-range amount is
//! now a compile error instead of a runtime rejection an author only sees at commit.

use altcanton_contract::DerivePayload;

#[derive(DerivePayload)]
pub struct Bad { pub n: u64 }

fn main() {}
