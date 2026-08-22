//! Guard 4: every listed choice's template is itself listed, by type identity.
//!
//! `Tick` names `Ping` as its template and `Ping` is absent from `templates:`. Without the guard the
//! per-template exports would carry no row for `Ping`, so `signatories`, `observers` and `precond`
//! would answer "unknown template" for a template this package defines. This is the guard that lets
//! the per-template exports read `templates:` alone, with no union over `Choice::Tpl`.

altcanton_contract::module!("demo");

#[path = "support/bindings.rs"]
mod bindings;

use altcanton_contract::{Choice, Ledger, Party, Template};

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

#[derive(altcanton_contract::Payload)]
pub struct Ping {
    pub owner: altcanton_contract::PartyId,
}
#[altcanton_contract::template]
impl Template for Ping {
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

#[derive(altcanton_contract::Payload)]
pub struct Tick;
#[altcanton_contract::choice]
impl Choice for Tick {
    type Tpl = Ping;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ping) -> Vec<Party> {
        vec![t.owner.clone()]
    }
    fn exercise(self, _l: &dyn Ledger, _t: Ping) -> Result<(), String> {
        Ok(())
    }
}

altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Tick],
}

fn main() {}
