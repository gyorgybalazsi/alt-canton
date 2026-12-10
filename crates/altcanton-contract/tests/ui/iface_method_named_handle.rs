//! #264: `Iface` has methods of its own, `handle` among them, so an interface method of that
//! name would be shadowed at `this.handle()` and is refused.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V)]
pub trait Held {
    fn handle(&self) -> Int;
}

fn main() {}
