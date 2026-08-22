//! The component that serves the `token` package.
//!
//! It defines nothing. `token-lib` holds the templates, and this crate exists only to compile them
//! into a WebAssembly component the host can register. That split is what lets `market` name the
//! same Rust types.
//!
//! This is the shape the orphan rule blocked while `guest!` emitted bare `Listed` impls: the trait
//! and `Token` are both foreign here. `ListedIn<AltcantonGuest>` names a local type in the
//! parameter position, so the impl is legal and guard 4 still checks type identity.
#[allow(warnings)]
mod bindings;

// No `altcanton_contract` trait imports: `guest!` resolves everything it needs through `$crate`,
// and this crate defines nothing of its own.
use token_lib::{Token, Transfer};

// Guard 1 reads this. A component crate declares the package it serves even when every template it
// lists is defined elsewhere, so the dispatch table cannot silently belong to another package.
altcanton_contract::module!("token");

altcanton_contract::guest! {
    templates: [Token],
    choices:   [Transfer],
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::Guest as _;
    use altcanton_contract::encode;

    fn code(name: &str) -> crate::bindings::CodeRef {
        crate::bindings::CodeRef { module: "token".into(), name: name.into() }
    }

    /// This component answers for a template it does not define. No other guest in the tree
    /// covers that: the other four define every template they list.
    #[test]
    fn the_guest_answers_for_a_template_another_crate_defines() {
        let args = encode(&Token { issuer: "acme".into(), owner: "alice".into(), amount: 5 });
        assert_eq!(Component::signatories(code("Token"), args.clone()), Ok(vec!["acme".to_string()]));
        assert_eq!(Component::observers(code("Token"), args.clone()), Ok(vec!["alice".to_string()]));
        assert_eq!(Component::consuming(code("Token"), "Transfer".into()), Ok(true));
        assert_eq!(
            Component::controllers(code("Token"), args, "Transfer".into(), encode(&Transfer { to: "bob".into() })),
            Ok(vec!["alice".to_string()])
        );
    }
}
