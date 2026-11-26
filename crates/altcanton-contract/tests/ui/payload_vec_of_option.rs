//! `Vec<Option<T>>` cannot derive a payload.
//!
//! `Vec<T>`'s impls require `T: PayloadScalar`, and `Option<T>` implements only `PayloadField`
//! — never `PayloadInner`, never `PayloadScalar` — so it cannot be a `Vec`'s element type. A
//! payload list leaf cannot hold an absent element, so a `Vec<Option<T>>` field would have
//! nowhere to put its `None` entries once lowered to the one `items` leaf a `Vec` becomes.

use altcanton_contract::Payload;

#[derive(Payload)]
pub struct Bad { pub x: Vec<Option<String>> }

fn main() {}
