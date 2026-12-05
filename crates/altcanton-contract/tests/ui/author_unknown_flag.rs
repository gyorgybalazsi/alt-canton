//! `#[choice]` knows four arguments. A misspelt one is refused, never ignored, because an ignored
//! `nonconsumming` would leave the choice consuming, the default.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(owner))]
pub struct T { pub owner: Party }

#[derive(Payload)]
pub struct Poke {}
#[choice(nonconsumming, controller(owner))]
impl Choice for Poke {
    fn exercise(self, _l: &dyn Ledger, _t: T) -> Update<()> { Ok(()) }
}

fn main() {}
