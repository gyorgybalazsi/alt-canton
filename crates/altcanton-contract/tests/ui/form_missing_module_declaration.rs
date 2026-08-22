//! `guest!` needs `module!`, and this pins the error an author actually sees.
//!
//! Guard 1 compares every listed template against `crate::__ALTCANTON_MODULE`, so the declaration
//! became a hard requirement of invoking `guest!` — including in a crate that defines no template of
//! its own and lists only a library crate's. `example-contracts/token` is that crate.
//!
//! Three places quote the resulting message. Nothing pinned it, which made it the one rejection
//! `guest!` produces without a case. A refactor that resolved the module name differently, or a
//! rustc wording change, would have invalidated all three with the suite green.
//!
//! `Counter`'s `Template` impl is hand-written on purpose. `#[template]` reads the same constant, so
//! deriving it here would report the same error twice and this case would stop being about `guest!`.
//!
//! Found by review round 11 of PR #35.

#[path = "support/bindings.rs"]
mod bindings;

use altcanton_contract::{Party, Template};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Counter {
    pub owner: String,
}
impl Template for Counter {
    const MODULE: &'static str = "demo";
    const NAME: &'static str = "Counter";
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

altcanton_contract::guest! {
    templates: [Counter],
    choices:   [],
}

fn main() {}
