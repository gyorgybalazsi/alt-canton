//! #264, I10: a `requires` list is transitively closed, as Daml's. `Top` requires `Middle`, which
//! requires `Base`, so `Top` lists `Base` too; it does not, and `#[interface]` refuses it.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V)]
pub trait Base {}

#[interface(view = V, requires(Base))]
pub trait Middle {}

#[interface(view = V, requires(Middle))]
pub trait Top {}

fn main() {}
