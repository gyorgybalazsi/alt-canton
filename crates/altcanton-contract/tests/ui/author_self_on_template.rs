//! A template's party list reads its own fields by name. `self.owner` is the choice form's way of
//! naming the choice argument, and a template has none, so it is refused rather than pasted.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(self.owner))]
pub struct Selfish { pub owner: Party }

fn main() {}
