//! #264: an interface module lists each interface its choices belong to, so its dispatch never
//! answers for an interface the schema does not declare.

use altcanton_contract::prelude::*;


#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V)]
pub trait Listed {}

#[interface(view = V)]
pub trait Forgotten {}

#[derive(Payload)]
pub struct Poke;
#[choice]
impl InterfaceChoice for Poke {
    fn controllers(&self, this: &Iface<dyn Forgotten>) -> Update<Vec<Party>> { Ok(vec![this.view()?.owner]) }
    fn exercise(self, _l: &dyn Ledger, _this: Iface<dyn Forgotten>) -> Update<()> { Ok(()) }
}

altcanton_contract::guest! {
    module:     "t",
    version:    "1.0.0",
    interfaces: [Listed],
    choices:    [Poke],
}

fn main() {}
