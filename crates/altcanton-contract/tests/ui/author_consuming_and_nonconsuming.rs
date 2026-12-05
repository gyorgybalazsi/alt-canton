//! `consuming` and `nonconsuming` together are two answers to one question, and the attribute
//! refuses to pick the last.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(owner))]
pub struct T { pub owner: Party }

#[derive(Payload)]
pub struct Poke {}
#[choice(consuming, nonconsuming, controller(owner))]
impl Choice for Poke {
    fn exercise(self, _l: &dyn Ledger, _t: T) -> Update<()> { Ok(()) }
}

fn main() {}
