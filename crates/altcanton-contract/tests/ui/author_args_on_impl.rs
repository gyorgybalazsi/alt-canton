//! On an impl block, `#[template]` takes no arguments: the impl writes `signatories` itself, so a
//! `signatory(..)` beside it would be a second source of the same fact.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct Old { pub owner: Party }
#[template(signatory(owner))]
impl Template for Old {
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
}

fn main() {}
