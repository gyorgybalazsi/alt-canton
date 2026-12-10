//! #264, I10: `requires()` names at least one interface; leave it out instead.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V, requires())]
pub trait Empty {}

fn main() {}
