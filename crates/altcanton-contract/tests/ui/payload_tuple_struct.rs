//! A tuple struct cannot derive a payload.
//!
//! A record field needs a name, and a tuple field has none. The derive rejects this from the
//! struct's own shape — `struct_impl` matches on `syn::Fields` before it emits any conversion —
//! so this case does not depend on any field-type trait bound. It would stay green even if every
//! `ToValue` bound were gone, which is exactly why it needs a case of its own rather than folding
//! into a field-type ban. A tuple *variant* of an enum is fine: it has a constructor name, and its
//! fields cross as `_1`, `_2`, as a Rust tuple does.

use altcanton_contract::Payload;

#[derive(Payload)]
pub struct Bad(altcanton_contract::Int);

fn main() {}
