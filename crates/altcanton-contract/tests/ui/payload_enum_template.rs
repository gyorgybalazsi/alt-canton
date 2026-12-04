//! A template must be a record: an enum cannot be one.
//!
//! A template's payload is the fields of one record, and its contract id, its store record and
//! every view hash read it as one. `#[derive(Payload)]` on an enum implements `ToValue` and
//! `FromValue`, so an enum can be a field anywhere, but only a struct implements
//! `PayloadRecord`, which `Template` requires. This pins that bound and its diagnostic.

use altcanton_contract::{Party, Payload, Template};

altcanton_contract::module!("demo");

#[derive(Payload)]
pub enum Bad { A, B }

#[altcanton_contract::template]
impl Template for Bad {
    fn signatories(&self) -> Vec<Party> { Vec::new() }
}

fn main() {}
