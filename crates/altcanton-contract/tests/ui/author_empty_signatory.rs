//! The struct form: `signatory(..)` names at least one field. An empty list is the same contract
//! nobody signs as a missing one.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory())]
pub struct Unsigned { pub owner: Party }

fn main() {}
