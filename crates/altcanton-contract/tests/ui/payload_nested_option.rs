//! `Option<Option<T>>` cannot derive a payload.
//!
//! `Option<T>` implements `PayloadField` but deliberately not `PayloadInner`, so it cannot sit
//! inside another `Option`. That asymmetry is the point: a Neo4j property either holds a value or
//! is absent, so `Some(None)` and `None` would write the same thing and become indistinguishable
//! on the next read. Without this ban, a payload could construct a value the store cannot
//! round-trip.

use altcanton_contract::DerivePayload;

#[derive(DerivePayload)]
pub struct Bad { pub x: Option<Option<String>> }

fn main() {}
