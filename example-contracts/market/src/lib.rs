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

use altcanton_contract::{self as ac, Choice, ContractId, Ledger, Party, Payload, Template};
use token_lib::{Token, Transfer};

altcanton_contract::module!("market");

#[derive(Payload)]
pub struct Listing {
    pub seller: Party,
}
#[altcanton_contract::template]
impl Template for Listing {
    fn signatories(&self) -> Vec<Party> {
        vec![self.seller.clone()]
    }
}

/// The create direction. `ac::create` passes `Token::MODULE`, which is `"token"` because
/// `token-lib` declared it, so the host routes the precondition and signatory calls to the `token`
/// component rather than to this one.
#[derive(Payload)]
pub struct Mint {
    pub amount: i64,
}
#[altcanton_contract::choice]
impl Choice for Mint {
    type Tpl = Listing;
    type Result = ContractId;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Listing) -> Vec<Party> {
        vec![t.seller.clone()]
    }
    fn exercise(self, l: &dyn Ledger, t: Listing) -> Result<ContractId, String> {
        // The seller issues to itself, so the create needs only the seller's authority.
        Ok(ContractId(ac::create(l,
            &Token { issuer: t.seller.clone(), owner: t.seller, amount: self.amount })))
    }
}

/// The exercise direction. `ac::exercise` passes `Transfer::NAME`, and the host routes by the
/// target contract's own code ref, so `Transfer`'s body runs inside the `token` component.
#[derive(Payload)]
pub struct Resell {
    pub token: ContractId,
    pub to: Party,
}
#[altcanton_contract::choice]
impl Choice for Resell {
    type Tpl = Listing;
    type Result = ContractId;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Listing) -> Vec<Party> {
        vec![t.seller.clone()]
    }
    fn exercise(self, l: &dyn Ledger, _t: Listing) -> Result<ContractId, String> {
        ac::exercise::<Transfer>(l, &self.token.0, &Transfer { to: self.to })
    }
}

altcanton_contract::guest! {
    templates: [Listing],
    choices:   [Mint, Resell],
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for, written down as a fact.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Listing::MODULE, Listing::NAME), ("market", "Listing"));
        assert_eq!(<Mint as Choice>::NAME, "Mint");
        assert_eq!(<Resell as Choice>::NAME, "Resell");

        // The fact the whole pattern rests on: an imported type keeps its defining package's
        // module, so `ac::create` sends the host to `token` and not to `market`.
        assert_eq!((Token::MODULE, Token::NAME), ("token", "Token"));
        assert_eq!(<Transfer as Choice>::NAME, "Transfer");
    }
}
