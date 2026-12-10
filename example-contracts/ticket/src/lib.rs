//! The component that serves the `ticket` package.
//!
//! It defines nothing. `ticket-lib` holds the templates, and this crate exists only to compile them
//! into a WebAssembly component the host can register, as `disclosure` does for `disclosure-lib`.
//! That split lets `demo_tickets.rs` build its commands from the same Rust types.
#![forbid(unsafe_code)]

#![cfg_attr(not(test), no_std)]

use ticket_lib::{Accept, Cash, Purchase, Redeem, TicketAgreement, TicketOffer, TicketRules, TicketVoucher,
    Transfer};

altcanton_contract::guest! {
    module:    "ticket",
    version:   "1.0.0",
    templates: [Cash, TicketOffer, TicketAgreement, TicketRules, TicketVoucher],
    choices:   [Transfer, Accept, Purchase, Redeem],
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_contract::bindings::Guest as _;
    use altcanton_contract::{payload_of, Int, PartyId};
    use ticket_lib::Decimal;

    fn party(s: &str) -> PartyId { PartyId(s.to_string()) }

    fn wit(p: &altcanton_contract::Payload) -> altcanton_contract::bindings::Payload {
        __altcanton_bridge::payload_out(p)
    }

    fn code(name: &str) -> altcanton_contract::bindings::CodeRef {
        altcanton_contract::bindings::CodeRef { module: "ticket".into(), name: name.into() }
    }

    /// The party sets the component answers for, through the same bridge a real call uses. They
    /// decide who stores what in the demo: the buyer observes the cash and the offer, and both
    /// sign the agreement.
    #[test]
    fn the_component_answers_the_models_party_sets() {
        let ten = Decimal::from_int(Int::new(10));
        let cash = || wit(&payload_of(&Cash { issuer: party("bank"), owner: party("alice"), amount: ten }));
        assert_eq!(Component::signatories(code("Cash"), cash()), Ok(vec!["bank".to_string()]));
        assert_eq!(Component::observers(code("Cash"), cash()), Ok(vec!["alice".to_string()]));
        // Nonconsuming, as Daml's: the body archives the cash through its `self_id` (#284).
        assert_eq!(Component::consuming(code("Cash"), "Transfer".into()), Ok(false));

        let offer = || wit(&payload_of(&TicketOffer { organizer: party("wizard"), buyer: party("alice"), price: ten }));
        assert_eq!(Component::signatories(code("TicketOffer"), offer()), Ok(vec!["wizard".to_string()]));
        assert_eq!(Component::observers(code("TicketOffer"), offer()), Ok(vec!["alice".to_string()]));
        assert_eq!(Component::consuming(code("TicketOffer"), "Accept".into()), Ok(true));

        let ticket = wit(&payload_of(&TicketAgreement { organizer: party("wizard"), owner: party("alice") }));
        assert_eq!(Component::signatories(code("TicketAgreement"), ticket),
            Ok(vec!["wizard".to_string(), "alice".to_string()]));
    }
}
