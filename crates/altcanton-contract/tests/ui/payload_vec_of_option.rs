//! `Vec<Option<T>>` cannot derive a payload.
//!
//! `Vec<T>`'s impls require `T: PayloadScalar`, and `Option<T>` implements only `PayloadField`
//! and `PayloadInner` — never `PayloadScalar` — so it cannot be a `Vec`'s element type. A Neo4j
//! list property cannot hold a null element, so a `Vec<Option<T>>` field would have nowhere to
//! put its `None` entries once lowered to the one `items` leaf a `Vec` becomes.

use altcanton_contract::DerivePayload;

#[derive(DerivePayload)]
pub struct Bad { pub x: Vec<Option<String>> }

fn main() {}
