//! The struct form derives `Payload` itself, so a second derive would implement every payload trait
//! twice. The attribute names the line to remove rather than leave rustc's conflicting-impl errors.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(owner))]
#[derive(Payload)]
pub struct Twice { pub owner: Party }

fn main() {}
