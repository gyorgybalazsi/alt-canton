//! The same-package half of the hand-written-marker hole.
//!
//! `guard1b_hand_written_marker.rs` covers a template from *another* package. This one carries this
//! crate's own module, so a guard that only compared modules waved it through — which is what the
//! first version of guard 1b did.
//!
//! `Hidden` is never listed. The hand-written marker satisfies guard 4, and every other guard looks
//! at lists `Hidden` does not appear in. The component would then export the triple
//! `("demo", "Hidden", "Poke")` from `exercise_choice`, `controllers`, `choice_observers` and
//! `consuming`, while `signatories`, `observers` and `precond` have no row for `("demo", "Hidden")`.
//!
//! That is the exact incoherence guard 4 exists to prevent, and the reason the per-template exports
//! were allowed to drop their union with `Choice::Tpl`. Guard 1b now asks for membership in
//! `templates:` rather than a matching module.
//!
//! Found by review round 8 of PR #35.

altcanton_contract::module!("demo");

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

/// This package's own template, deliberately left out of `templates:`.
#[derive(altcanton_contract::Payload)]
pub struct Hidden {
    pub owner: altcanton_contract::PartyId,
}
#[altcanton_contract::template]
impl Template for Hidden {
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

/// The line the macro's own documentation says never to write.
impl ListedIn<AltcantonGuest> for Hidden {}

#[derive(altcanton_contract::Payload)]
pub struct Poke;
#[altcanton_contract::choice]
impl Choice for Poke {
    type Tpl = Hidden;
    type Result = ();
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Hidden) -> Vec<Party> {
        vec![t.owner.clone()]
    }
    fn exercise(self, _l: &dyn Ledger, _t: Hidden) -> Result<(), String> {
        Ok(())
    }
}

altcanton_contract::guest! {
    templates: [Listing],
    choices:   [Poke],
}

fn main() {}
