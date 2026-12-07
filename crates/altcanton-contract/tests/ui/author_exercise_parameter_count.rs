//! `exercise` takes three parameters, or four with the exercised contract's id, Daml's `self`
//! (the #284 design, S3). `#[choice]` adds the fourth when a body leaves it out, so any other
//! count is refused naming both forms. The impl is re-emitted with its derived items, so rustc's
//! E0050 for the count is the one second error.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(owner))]
pub struct T { pub owner: Party }

#[derive(Payload)]
pub struct Poke {}
#[choice(controller(owner))]
impl Choice for Poke {
    fn exercise(self, _l: &dyn Ledger, _t: T, _me: ContractId<T>, _extra: Int) -> Update<()> { Ok(()) }
}

fn main() {}
