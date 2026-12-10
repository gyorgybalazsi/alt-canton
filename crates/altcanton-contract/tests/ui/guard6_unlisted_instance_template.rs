//! Guard 6 (#264): an instance's template is listed in `templates:`, by type, as guard 4 asks of
//! a choice's. Otherwise the instance exports would answer for a template whose per-template
//! exports have no row.

use altcanton_contract::prelude::*;


#[derive(Payload)]
pub struct V { pub owner: Party }

#[interface(view = V)]
pub trait Owned {}

#[template(signatory(owner))]
pub struct Listed { pub owner: Party }

#[template(signatory(owner))]
pub struct Unlisted { pub owner: Party }

#[implements(Owned)]
impl OwnedInstance for Unlisted {
    fn view(&self) -> V { V { owner: self.owner.clone() } }
}

altcanton_contract::guest! {
    module:    "t",
    version:   "1.0.0",
    templates: [Listed],
    choices:   [],
    instances: [Unlisted: Owned],
}

fn main() {}
