//! A non-ASCII field identifier is rejected.
//!
//! `аmount` (Cyrillic а, U+0430) and `amount` (Latin a) are distinct Rust identifiers, and
//! rustc only warns about how easily they are confused, so both fields compile. The derive would
//! then emit two leaf paths that are byte-distinct but render identically — passing every
//! host-side check a leaf path gets: non-empty, no dot, no duplicate, not reserved. It is the
//! same class of bug the raw-identifier stripping already fixed for `r#type`, so this pins the
//! derive rejecting it too, rather than leaving it for a host-side check that cannot see the
//! source text the identifier was written in.

use altcanton_contract::Payload;

#[derive(Payload)]
pub struct Bad {
    pub amount: altcanton_contract::Int,
    pub аmount: altcanton_contract::Int,
}

fn main() {}
