//! Guard 1: every listed template belongs to this package's module.
//!
//! `#[template]` derives `MODULE` from the crate-root `module!`, so a second module can only reach
//! the list through a hand-written impl. That is the realistic program this rejects: a hand-written
//! impl names a module this package does not declare.

altcanton_contract::module!("demo");

#[path = "support/bindings.rs"]
mod bindings;

use altcanton_contract::{Party, Template};

#[derive(altcanton_contract::Payload)]
pub struct Counter {
    pub owner: altcanton_contract::PartyId,
}
#[altcanton_contract::template]
impl Template for Counter {
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

/// Hand-written on purpose. A hand-written impl stays legal, and it is the only way to declare a
/// `MODULE` the crate root does not.
#[derive(altcanton_contract::Payload)]
pub struct Imported {
    pub owner: altcanton_contract::PartyId,
}
impl Template for Imported {
    const MODULE: &'static str = "elsewhere";
    const NAME: &'static str = "Imported";
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

altcanton_contract::guest! {
    templates: [Counter, Imported],
    choices:   [],
}

fn main() {}
