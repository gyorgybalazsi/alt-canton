//! Guard 7 (#264, I10): a template's instance of an interface is listed beside its instance of
//! every interface that one requires. `T` implements both, and `instances:` lists only
//! `T: Derived`, so the component's schema would claim an instance whose required one it lacks.

use altcanton_contract::prelude::*;


#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V)]
pub trait Base {}

#[interface(view = V, requires(Base))]
pub trait Derived {}

#[template(signatory(owner))]
pub struct T { pub owner: Party }

#[implements(Base)]
impl BaseInstance for T {
    fn view(&self) -> V { V { owner: self.owner.clone() } }
}

#[implements(Derived)]
impl DerivedInstance for T {
    fn view(&self) -> V { V { owner: self.owner.clone() } }
}

altcanton_contract::guest! {
    module:    "t",
    version:   "1.0.0",
    templates: [T],
    choices:   [],
    instances: [T: Derived],
}

fn main() {}
