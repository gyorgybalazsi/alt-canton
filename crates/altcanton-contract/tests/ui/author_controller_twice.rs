//! A choice names its controllers in one place: `controller(..)` or `fn controllers`, not both.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(owner))]
pub struct T { pub owner: Party }

#[derive(Payload)]
pub struct Poke {}
#[choice(controller(owner))]
impl Choice for Poke {
    fn controllers(&self, t: &T) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: T) -> Update<()> { Ok(()) }
}

fn main() {}
