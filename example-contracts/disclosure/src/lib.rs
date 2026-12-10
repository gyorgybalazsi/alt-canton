//! The component that serves the `disclosure` package.
//!
//! It defines nothing. `disclosure-lib` holds the templates, and this crate exists only to compile
//! them into a WebAssembly component the host can register. That split is what lets the Layer 3
//! demo name the same Rust types when it builds its commands, instead of writing `"disclosure"` and
//! `"Reveal"` as strings.
#![forbid(unsafe_code)]

#![cfg_attr(not(test), no_std)]


// No `altcanton_contract` trait imports: `guest!` resolves everything it needs through `$crate`,
// and this crate defines nothing of its own.
use disclosure_lib::{Joint, Nudge, Private, Redeem, Reveal, Revealed, Shared, Voucher};

// Guard 1 reads `module:`. A component crate declares the package it serves even when every
// template it lists is defined elsewhere, so the dispatch table cannot silently belong to another
// package.
altcanton_contract::guest! {
    module:    "disclosure",
    version:   "1.0.0",
    templates: [Shared, Private, Revealed, Joint, Voucher],
    choices:   [Reveal, Nudge, Redeem],
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_contract::bindings::Guest as _;
    use altcanton_contract::{choice_payload, payload_of, PartyId};

    fn party(s: &str) -> PartyId { PartyId(s.to_string()) }

    /// Through the same bridge a real call uses, so the test exercises the conversion
    /// rather than bypassing it.
    fn wit(p: &altcanton_contract::Payload) -> altcanton_contract::bindings::Payload {
        __altcanton_bridge::payload_out(p)
    }

    fn code(name: &str) -> altcanton_contract::bindings::CodeRef {
        altcanton_contract::bindings::CodeRef { module: "disclosure".into(), name: name.into() }
    }

    /// This component answers for templates it does not define, across all three of them and both
    /// choices. `Shared` is the one with an observer distinct from its signatory, which is the fact
    /// the whole Layer 3 demo rests on.
    #[test]
    fn the_guest_answers_for_templates_another_crate_defines() {
        let shared = || wit(&payload_of(
            &Shared { owner: party("alice"), watcher: party("bob"), amount: altcanton_contract::Int::new(100) }));
        assert_eq!(Component::signatories(code("Shared"), shared()), Ok(vec!["alice".to_string()]));
        assert_eq!(Component::observers(code("Shared"), shared()), Ok(vec!["bob".to_string()]));
        assert_eq!(Component::consuming(code("Shared"), "Archive".into()), Ok(true));
        assert_eq!(
            Component::controllers(code("Shared"), shared(), "Archive".into(),
                                   wit(&altcanton_contract::archive_args::<Shared, _>(|module, name, choice, fields|
                                       altcanton_contract::Payload { module: module.into(), name: name.into(),
                                           choice: Some(choice.into()), fields }))),
            Ok(vec!["alice".to_string()])
        );

        let private = || wit(&payload_of(&Private { owner: party("alice"), amount: altcanton_contract::Int::new(7) }));
        assert_eq!(Component::signatories(code("Private"), private()), Ok(vec!["alice".to_string()]));
        assert_eq!(Component::observers(code("Private"), private()), Ok(vec![]));
        assert_eq!(
            Component::choice_observers(code("Private"), private(), "Reveal".into(),
                                        wit(&choice_payload(&Reveal { to: party("bob") }))),
            Ok(vec!["bob".to_string()])
        );

        let revealed = wit(&payload_of(&Revealed { owner: party("alice"), amount: altcanton_contract::Int::new(7) }));
        assert_eq!(Component::signatories(code("Revealed"), revealed), Ok(vec!["alice".to_string()]));

        // `Redeem`'s controller is the argument's party, which no field of the voucher names (#371).
        let voucher = || wit(&payload_of(&Voucher { issuer: party("alice"), amount: altcanton_contract::Int::new(5) }));
        assert_eq!(
            Component::controllers(code("Voucher"), voucher(), "Redeem".into(),
                                   wit(&choice_payload(&Redeem { holder: party("bob") }))),
            Ok(vec!["bob".to_string()])
        );
    }
}
