//! A non-ASCII field identifier is rejected.
//!
//! `аmount` (Cyrillic а, U+0430) and `amount` (Latin a) are distinct Rust identifiers, and
//! rustc only warns about how easily they are confused, so both fields compile. The derive would
//! then emit two field names that are byte-distinct but render identically. The host refuses a
//! name that is not an ASCII identifier, but only at run time, from a guest's output. It is the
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
