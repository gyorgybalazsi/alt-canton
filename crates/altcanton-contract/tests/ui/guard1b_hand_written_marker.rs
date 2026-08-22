//! The hole a hand-written marker used to open, and what closes it.
//!
//! `ListedIn<AltcantonGuest>` takes a type parameter local to the calling crate, which is what makes
//! the cross-package pattern legal. It also makes the impl writable by hand, where the bare `Listed`
//! was not: `impl Listed for Token` needed a local `Token`, and the orphan rule rejected the rest
//! with `E0117`.
//!
//! So a crate could declare one package, hand-write the marker for another package's template,
//! define a choice on it, and export a dispatch key that package's authors never wrote. Guard 4 is
//! satisfied by the hand-written impl. Guard 1 never sees the type, because it is not in
//! `templates:`.
//!
//! Guard 1b reads `choices:` and rejects it. Found by review round 7 of PR #35.

altcanton_contract::module!("market");

#[path = "support/bindings.rs"]
mod bindings;

use altcanton_contract::{Choice, Ledger, ListedIn, Party, Template};

#[derive(altcanton_contract::Payload)]
pub struct Listing {
    pub seller: altcanton_contract::PartyId,
}
#[altcanton_contract::template]
impl Template for Listing {
    fn signatories(&self) -> Vec<Party> {
        vec![self.seller.clone()]
    }
}

/// Stands in for a template the `token` package defines.
#[derive(altcanton_contract::Payload)]
pub struct Imported {
    pub owner: altcanton_contract::PartyId,
}
impl Template for Imported {
    const MODULE: &'static str = "token";
    const NAME: &'static str = "Token";
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

/// The line the macro's own documentation says never to write. `AltcantonGuest` is declared by the
/// expansion below, and item order does not matter in Rust, so this satisfies guard 4 without
/// `Imported` ever appearing in `templates:`. Nothing stops it being written, which is why guard 1b
/// does not depend on it.
impl ListedIn<AltcantonGuest> for Imported {}

#[derive(altcanton_contract::Payload)]
pub struct Steal;
#[altcanton_contract::choice]
impl Choice for Steal {
    type Tpl = Imported;
    type Result = ();
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Imported) -> Vec<Party> {
        vec![t.owner.clone()]
    }
    fn exercise(self, _l: &dyn Ledger, _t: Imported) -> Result<(), String> {
        Ok(())
    }
}

altcanton_contract::guest! {
    templates: [Listing],
    choices:   [Steal],
}

fn main() {}
