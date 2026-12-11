//! #264, I10: an interface lists each interface it requires once.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V)]
pub trait Base {}

#[interface(view = V, requires(Base, Base))]
pub trait Twice {}

fn main() {}
