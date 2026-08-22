//! A package cannot define a choice on another package's template.
//!
//! The design spec §5 states this and calls it a consequence of the guards rather than a rule it
//! adds. This is that consequence, pinned.
//!
//! `Imported` carries a `MODULE` this package does not declare, which is what "another package's
//! template" means to the macro: it reads constants and type identity, never crate boundaries. The
//! plan expected this case to need a two-crate fixture, because `module!` is declared once per
//! crate. A hand-written `impl Template` sidesteps that — it declares `MODULE` directly.
//!
//! Both ways of trying it fail, and the two guards close it from opposite sides. This case leaves
//! `Imported` out of `templates:`, so guard 4 rejects. Listing it instead reaches guard 1, which
//! `guard1_foreign_module.rs` already pins.

altcanton_contract::module!("market");

#[path = "support/bindings.rs"]
mod bindings;

use altcanton_contract::{Choice, Ledger, Party, Template};

#[derive(altcanton_contract::Payload)]
pub struct Listing {
    pub seller: altcanton_contract::PartyId,
}
#[altcanton_contract::template]
impl Template for Listing {
    fn signatories(&self) -> Vec<Party> {
        vec![self.seller.clone()]
    }
}

/// Stands in for a template another package defines. Hand-written, because only a hand-written
/// impl can declare a `MODULE` this crate's `module!` does not.
#[derive(altcanton_contract::Payload)]
pub struct Imported {
    pub owner: altcanton_contract::PartyId,
}
impl Template for Imported {
    const MODULE: &'static str = "token";
    const NAME: &'static str = "Token";
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

#[derive(altcanton_contract::Payload)]
pub struct Grab;
#[altcanton_contract::choice]
impl Choice for Grab {
    type Tpl = Imported;
    type Result = ();
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Imported) -> Vec<Party> {
        vec![t.owner.clone()]
    }
    fn exercise(self, _l: &dyn Ledger, _t: Imported) -> Result<(), String> {
        Ok(())
    }
}

altcanton_contract::guest! {
    templates: [Listing],
    choices:   [Grab],
}

fn main() {}
