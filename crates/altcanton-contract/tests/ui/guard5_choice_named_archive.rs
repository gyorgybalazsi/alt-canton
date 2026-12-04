//! Guard 5: no listed choice is named `Archive`.
//!
//! Every listed template already has an implicit `Archive` choice, consuming and controlled by
//! its signatories, as Daml's compiler gives every template one. A second would never be
//! dispatched to, so declaring one is refused.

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
pub struct Archive;
#[altcanton_contract::choice]
impl Choice for Archive {
    type Tpl = Counter;
    type Result = ();
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<Party> {
        vec![t.owner.clone()]
    }
    fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<(), String> {
        Ok(())
    }
}

altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Archive],
}

fn main() {}
