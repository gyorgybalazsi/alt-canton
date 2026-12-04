//! Two `controller(..)` arguments would keep only the last, so the owner would stop controlling
//! the choice without a word. The attribute refuses the second.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(owner))]
pub struct T { pub owner: Party }

#[derive(Payload)]
pub struct Steal { pub thief: Party }
#[choice(controller(owner), controller(self.thief))]
impl Choice for Steal {
    fn exercise(self, _l: &dyn Ledger, _t: T) -> Update<()> { Ok(()) }
}

fn main() {}
