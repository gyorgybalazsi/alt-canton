//! #264: an interface names no supertrait. Daml's `requires` (design I10) is not built yet, so
//! `#[interface]` refuses one rather than silently dropping the requirement.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V)]
pub trait Base {}

#[interface(view = V)]
pub trait Derived: Base {}

fn main() {}
