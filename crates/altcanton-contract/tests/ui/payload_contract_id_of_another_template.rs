//! A contract id names its template (#215's D5, the nested payload values design's N6).
//!
//! On the ledger a contract id is one kind with no template, so before typed ids a `Token`'s id
//! passed where a `Counter`'s was meant, and only the host's runtime check refused the exercise.
//! Now the exercise does not compile: `exercise` takes an id of the choice's own template.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(owner))]
pub struct Counter { pub owner: Party, pub count: Int }

#[template(signatory(owner))]
pub struct Token { pub owner: Party }

#[derive(Payload)]
pub struct Bump;
#[choice(controller(owner))]
impl Choice for Bump {
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Update<ContractId<Counter>> {
        l.create(&t)
    }
}

#[derive(Payload)]
pub struct BumpOther { pub other: ContractId<Token> }
#[choice(nonconsuming, controller(owner))]
impl Choice for BumpOther {
    fn exercise(self, l: &dyn Ledger, _t: Counter) -> Update<ContractId<Counter>> {
        l.exercise(&self.other, Bump)
    }
}

fn main() {}
