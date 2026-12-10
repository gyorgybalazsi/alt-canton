//! #264: `#[interface]` rebuilds each method from its signature, so a method attribute such as
//! `#[cfg]` would be dropped silently, keeping a method the author meant to remove. It is refused.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V)]
pub trait Gated {
    /// A doc comment is fine.
    #[cfg(any())]
    fn gone(&self) -> Int;
}

fn main() {}
