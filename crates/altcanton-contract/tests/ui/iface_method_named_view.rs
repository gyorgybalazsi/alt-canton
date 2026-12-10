//! #264: `view` is every interface's own method, which the instance trait declares, so an
//! interface method of that name is refused.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V)]
pub trait Shown {
    fn view(&self) -> Int;
}

fn main() {}
