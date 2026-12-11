//! #264, I10: a template that implements an interface implements every interface it requires.
//! `T` implements `Derived` and not `Base`, which `Derived` requires, so rustc refuses the instance.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V)]
pub trait Base {}

#[interface(view = V, requires(Base))]
pub trait Derived {}

#[template(signatory(owner))]
pub struct T { pub owner: Party }

#[implements(Derived)]
impl DerivedInstance for T {
    fn view(&self) -> V { V { owner: self.owner.clone() } }
}

fn main() {}
