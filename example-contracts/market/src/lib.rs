//! The `market` package. It imports the `token` package's Rust types and crosses to it in both
//! directions: creating one of its templates, and exercising one of its choices.
//!
//! **It lists only what it defines.** `Token` and `Transfer` never appear in `guest!` here. The
//! host asks each component about its own templates alone, and routes every call by the code ref it
//! receives. Guard 1 rejects a listed template from another module, and that rejection is correct.
//!
//! A consequence worth knowing: this crate cannot define a choice on `token`'s template, because it
//! declares a different package. Guard 1 rejects the foreign template, guard 4 requires a choice's
//! template to be listed, and guard 1b rejects a choice whose template has no row in `templates:`
//! even when the marker is hand-written. Three guards, four ui cases.
//!
//! A crate declaring `module!("token")` is another matter — the guards treat it as part of that
//! package. `module!` is self-declared, so package identity is a deployment fact rather than a
//! compile-time one. Issue #38.

#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;

#[allow(warnings)]
mod bindings;

use token_lib::{Token, Transfer};

#[template(signatory(seller))]
pub struct Listing {
    pub seller: Party,
}

/// The create direction. `l.create` passes `Token::MODULE`, which is `"token"` because `token-lib`
/// declared it, so the host routes the precondition and signatory calls to the `token` component
/// rather than to this one.
#[derive(Payload)]
pub struct Mint {
    pub amount: Int,
}
#[choice(nonconsuming, controller(seller))]
impl Choice for Mint {
    fn exercise(self, l: &dyn Ledger, t: Listing) -> Update<ContractId<Token>> {
        // The seller issues to itself, so the create needs only the seller's authority.
        l.create(&Token { issuer: t.seller.clone(), owner: t.seller, amount: self.amount })
    }
}

/// The exercise direction. `l.exercise` passes `Transfer::NAME`, and the host routes by the
/// target contract's own code ref, so `Transfer`'s body runs inside the `token` component.
#[derive(Payload)]
pub struct Resell {
    pub token: ContractId<Token>,
    pub to: Party,
}
#[choice(nonconsuming, controller(seller))]
impl Choice for Resell {
    fn exercise(self, l: &dyn Ledger, _t: Listing) -> Update<ContractId<Token>> {
        l.exercise(&self.token, Transfer { to: self.to })
    }
}

altcanton_contract::guest! {
    module:    "market",
    templates: [Listing],
    choices:   [Mint, Resell],
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_contract::testing::MockLedger;

    /// The protocol identity this package answers for, written down as a fact.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Listing::MODULE, Listing::NAME), ("market", "Listing"));
        assert_eq!(<Mint as Choice>::NAME, "Mint");
        assert_eq!(<Resell as Choice>::NAME, "Resell");

        // The fact the whole pattern rests on: an imported type keeps its defining package's
        // module, so `l.create` sends the host to `token` and not to `market`.
        assert_eq!((Token::MODULE, Token::NAME), ("token", "Token"));
        assert_eq!(<Transfer as Choice>::NAME, "Transfer");
    }

    fn p(s: &str) -> Party { s.into() }

    /// Both directions across the package boundary, natively: `Mint` creates a `token` contract
    /// and `Resell` exercises a `token` choice, which runs `token-lib`'s body. The zero mint
    /// reaches `token`'s precondition and comes back with its message.
    #[test]
    fn mint_and_resell_cross_into_the_token_package() {
        let l = MockLedger::new();
        let seller = p("sam");
        let by_seller = [seller.clone()];
        let listing = l.create_as(&by_seller, &Listing { seller: seller.clone() }).unwrap();
        let t = l.exercise_as(&by_seller, &listing, Mint { amount: Int::new(3) }).unwrap();
        assert_eq!(l.get::<Token>(&t).unwrap().owner, seller);

        let sold = l.exercise_as(&by_seller, &listing, Resell { token: t.clone(), to: p("bob") }).unwrap();
        assert!(!l.is_active(&t));
        assert_eq!(l.get::<Token>(&sold).unwrap().owner, p("bob"));
        assert!(l.is_active(&listing), "both choices are nonconsuming");

        assert_eq!(l.exercise_as(&by_seller, &listing, Mint { amount: Int::new(0) }).unwrap_err(),
            "amount must be positive");
        assert!(l.exercise_as(&[p("bob")], &listing, Mint { amount: Int::new(1) }).is_err());
    }
}
