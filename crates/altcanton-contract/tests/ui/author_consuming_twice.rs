//! A choice says whether it consumes in one place. A flag beside a written `const CONSUMING` is two
//! answers, and the attribute refuses to pick one.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(owner))]
pub struct T { pub owner: Party }

#[derive(Payload)]
pub struct Poke {}
#[choice(nonconsuming, controller(owner))]
impl Choice for Poke {
    const CONSUMING: bool = true;
    fn exercise(self, _l: &dyn Ledger, _t: T) -> Update<()> { Ok(()) }
}

fn main() {}
