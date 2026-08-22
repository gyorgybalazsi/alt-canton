//! A generic payload struct is rejected.
//!
//! `payload_impl` checks `input.generics.params` before it looks at the fields, because a
//! payload's identity is its field names and types — a wire identity — and a type parameter has
//! no wire meaning. Only a macro-crate unit test
//! (`a_generic_payload_is_rejected_because_its_fields_are_a_wire_identity`) covered this before;
//! this `trybuild` case is what the design's success criterion requires: every ban gets one.

use altcanton_contract::Payload;

#[derive(Payload)]
pub struct Bad<T> {
    pub value: T,
}

fn main() {}
