//! `#[choice]` infers `type Result` only from a return type spelled `Update<R>` or
//! `Result<R, String>`. An alias it cannot see through is refused with the line to write instead,
//! rather than guessed at.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

type Mine = Update<()>;

#[template(signatory(owner))]
pub struct T { pub owner: Party }

#[derive(Payload)]
pub struct Poke {}
#[choice(controller(owner))]
impl Choice for Poke {
    fn exercise(self, _l: &dyn Ledger, _t: T) -> Mine { Ok(()) }
}

fn main() {}
