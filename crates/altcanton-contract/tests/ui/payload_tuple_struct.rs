//! A tuple struct cannot derive a payload.
//!
//! A leaf needs a field name, and a tuple field has none. The derive rejects this from the
//! struct's own shape — `payload_impl` matches on `syn::Fields` before it emits a single
//! `assert_field` call — so this case does not depend on any field-type trait bound. It would
//! stay green even if every `PayloadField`/`PayloadInner`/`PayloadScalar` assertion were deleted,
//! which is exactly why it needs a case of its own rather than folding into a field-type ban.

use altcanton_contract::Payload;

#[derive(Payload)]
pub struct Bad(altcanton_contract::Int);

fn main() {}
