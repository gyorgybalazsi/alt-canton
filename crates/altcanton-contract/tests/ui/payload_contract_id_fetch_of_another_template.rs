//! A typed `fetch` takes an id of its own template (N6): a `Token`'s id where a `Counter`'s is
//! meant does not compile. The exercise case beside this one pins `exercise`.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(owner))]
pub struct Counter { pub owner: Party, pub count: Int }

#[template(signatory(owner))]
pub struct Token { pub owner: Party }

#[derive(Payload)]
pub struct Touch { pub other: ContractId<Token> }
#[choice(nonconsuming, controller(owner))]
impl Choice for Touch {
    fn exercise(self, l: &dyn Ledger, _t: Counter) -> Update<()> {
        l.fetch::<Counter>(&self.other).map(|_| ())
    }
}

fn main() {}
