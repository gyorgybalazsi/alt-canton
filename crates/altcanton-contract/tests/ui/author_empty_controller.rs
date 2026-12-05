//! `controller()` with nothing in it is refused, as an empty `signatory()` is: a choice nobody
//! controls can never be exercised, so writing one is always a mistake.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(owner))]
pub struct T { pub owner: Party }

#[derive(Payload)]
pub struct Poke {}
#[choice(controller())]
impl Choice for Poke {
    fn exercise(self, _l: &dyn Ledger, _t: T) -> Update<()> { Ok(()) }
}

fn main() {}
