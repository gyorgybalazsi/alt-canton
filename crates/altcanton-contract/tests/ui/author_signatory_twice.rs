//! An argument is given once. Two `signatory(..)` arguments would keep only the last, so `issuer`
//! would silently stop signing; the attribute refuses the second instead.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(issuer), signatory(owner))]
pub struct Two { pub issuer: Party, pub owner: Party }

fn main() {}
