//! `Vec<Vec<T>>` cannot derive a payload.
//!
//! `Vec<T>`'s impls require `T: PayloadScalar`, and `Vec<Int>` implements only `PayloadField` and
//! `PayloadInner` — never `PayloadScalar` — so it cannot be nested inside another `Vec`. A payload
//! leaf is one flat `items` list; there is no second dimension for a nested list to lower into.

use altcanton_contract::Payload;

#[derive(Payload)]
pub struct Bad { pub x: Vec<Vec<altcanton_contract::Int>> }

fn main() {}
