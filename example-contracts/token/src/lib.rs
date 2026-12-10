//! The component that serves the `token` package.
//!
//! It defines nothing. `token-lib` holds the templates, and this crate exists only to compile them
//! into a WebAssembly component the host can register. That split is what lets `market` name the
//! same Rust types.
//!
//! This is the shape the orphan rule blocked while `guest!` emitted bare `Listed` impls: the trait
//! and `Token` are both foreign here. `ListedIn<AltcantonGuest>` names a local type in the
//! parameter position, so the impl is legal and guard 4 still checks type identity.
#![forbid(unsafe_code)]

#![cfg_attr(not(test), no_std)]


// No `altcanton_contract` trait imports: `guest!` resolves everything it needs through `$crate`,
// and this crate defines nothing of its own.
use asset_lib::Asset;
use token_lib::{Token, Transfer};

// Guard 1 reads `module:`. A component crate declares the package it serves even when every
// template it lists is defined elsewhere, so the dispatch table cannot silently belong to another
// package.
altcanton_contract::guest! {
    module:    "token",
    version:   "1.0.0",
    templates: [Token],
    choices:   [Transfer],
    // #264: `Token`'s instance of `asset`'s interface, which `token-lib` writes.
    instances: [Token: Asset],
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_contract::bindings::Guest as _;
    use altcanton_contract::{choice_payload, payload_of, party_strings, PartyId};

    fn party(s: &str) -> PartyId { PartyId(s.to_string()) }

    /// Through the same bridge a real call uses, so the test exercises the conversion
    /// rather than bypassing it.
    fn wit(p: &altcanton_contract::Payload) -> altcanton_contract::bindings::Payload {
        __altcanton_bridge::payload_out(p)
    }

    fn code(name: &str) -> altcanton_contract::bindings::CodeRef {
        altcanton_contract::bindings::CodeRef { module: "token".into(), name: name.into() }
    }

    /// This component answers for a template it does not define. No other guest in the tree
    /// covers that: the other four define every template they list.
    #[test]
    fn the_guest_answers_for_a_template_another_crate_defines() {
        let token = || wit(&payload_of(
            &Token { issuer: party("acme"), owner: party("alice"), amount: altcanton_contract::Int::new(5) }));
        assert_eq!(Component::signatories(code("Token"), token()), Ok(vec!["acme".to_string()]));
        assert_eq!(Component::observers(code("Token"), token()), Ok(vec!["alice".to_string()]));
        assert_eq!(Component::consuming(code("Token"), "Transfer".into()), Ok(true));
        let transfer = wit(&choice_payload(&Transfer { to: party("bob") }));
        assert_eq!(
            Component::controllers(code("Token"), token(), "Transfer".into(), transfer),
            Ok(vec!["alice".to_string()])
        );
        // The one conversion the exports all share, pinned once.
        assert_eq!(party_strings(vec![party("acme")]), vec!["acme".to_string()]);
    }
}
