//! Guard 1, on the case that used to slip through: the foreign template is the *only* one listed.
//!
//! Guard 1 used to compare each listed template against the **first** listed template, which left
//! the first itself unchecked. While the marker was the bare `Listed`, the orphan rule covered that
//! by accident — `impl Listed for X` needed a local `X`, so a foreign template could not be listed
//! at all. `ListedIn<AltcantonGuest>` removes that accident on purpose, which is what lets a
//! component serve a package whose templates live in a library crate.
//!
//! So the guard now states the rule itself, against `crate::__ALTCANTON_MODULE`. Without that, this
//! program compiled clean: a crate declaring one package while exporting another package's entire
//! dispatch table. Registered under its own name every call answers "unknown template"; registered
//! under the other name it shadows the real component.
//!
//! Found by review of PR #35.

altcanton_contract::module!("market");

#[path = "support/bindings.rs"]
mod bindings;

use altcanton_contract::{Party, Template};
use serde::{Deserialize, Serialize};

/// Stands in for a template another package defines. Hand-written, because only a hand-written
/// impl can declare a `MODULE` this crate's `module!` does not.
#[derive(Serialize, Deserialize)]
pub struct Imported {
    pub owner: String,
}
impl Template for Imported {
    const MODULE: &'static str = "token";
    const NAME: &'static str = "Token";
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

altcanton_contract::guest! {
    templates: [Imported],
    choices:   [],
}

fn main() {}
