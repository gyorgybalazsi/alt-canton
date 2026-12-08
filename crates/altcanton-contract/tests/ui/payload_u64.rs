//! `u64` cannot be a payload field.
//!
//! `Value::Int64` holds an `i64`, so a `u64` above `i64::MAX` has no representation. The old JSON
//! scheme caught this at commit time as `LoweringError::OversizedInt`, after a transaction had
//! already been built and sent. No `impl ToValue for u64` exists, so an over-range amount is
//! now a compile error instead of a runtime rejection an author only sees at commit.

use altcanton_contract::Payload;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct Bad { pub n: u64 }

fn main() {}
