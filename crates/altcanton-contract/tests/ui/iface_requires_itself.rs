//! #264, I10: an interface does not require itself.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V, requires(Base))]
pub trait Base {}

fn main() {}
