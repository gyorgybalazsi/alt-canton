//! `Vec<Vec<T>>` cannot derive a payload.
//!
//! `Vec<T>`'s impls require `T: PayloadScalar`, and `Vec<i64>` implements only `PayloadField` and
//! `PayloadInner` — never `PayloadScalar` — so it cannot be nested inside another `Vec`. A payload
//! leaf is one flat `items` list; there is no second dimension for a nested list to lower into.

use altcanton_contract::DerivePayload;

#[derive(DerivePayload)]
pub struct Bad { pub x: Vec<Vec<i64>> }

fn main() {}
