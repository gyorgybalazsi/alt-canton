//! The `token` package's templates, in a plain library crate.
//!
//! A package that other packages import keeps its templates here rather than in its component
//! crate. Two crates then name the same Rust types: `token`, the component that serves this
//! package, and `market`, which creates and exercises across the boundary.
//!
//! **The component crate cannot hold them.** A guest declaring `crate-type = ["cdylib", "rlib"]`
//! does produce an rlib, and a second guest depending on it fails at link with fourteen duplicate
//! WIT export symbols — the rlib carries the first package's `export!` symbols and the second
//! package exports the same names. See the design spec §3.1.
//!
//! `module!` places the constant at *this* crate's root, and `#[template]` reads it here. So
//! `Token::MODULE` is `"token"` whichever crate imports the type, which is exactly what an import
//! needs.
#![forbid(unsafe_code)]

#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;
use asset_lib::{Asset, AssetInstance, AssetView};

altcanton_contract::module!("token", "1.0.0");

/// The issuer signs a token; the owner merely holds it.
///
/// **That split is what makes a transfer authorizable.** If the owner were the signatory, moving a
/// token would create a contract signed by the recipient, and the recipient authorizes nothing at
/// that point in the tree. Layer 1 rejects it: `create signatories: PartyId("bob") not authorized`.
/// Measured, before this shape replaced it.
///
/// With the issuer signing, a transfer changes an observer and leaves the signatory alone. The
/// issuer is in scope because it signs the token being consumed. Daml reaches the same place through
/// propose-and-accept when the holder must sign; this is the simpler half of that story, and it is
/// the one a cross-package example needs.
///
/// Only this package defines the `ensure` rule. A test in `altcanton-execution` mints a zero amount
/// from `market` and expects this message back, which proves the host routed the precondition here
/// rather than to the package that ran the choice body.
#[template(signatory(issuer), observer(owner), ensure(amount > 0, "amount must be positive"))]
pub struct Token {
    pub issuer: Party,
    pub owner: Party,
    pub amount: Int,
}

/// Consuming, so exercising it archives the token and creates its successor. `market`'s `Resell`
/// reaches this choice across the package boundary.
#[derive(Payload)]
pub struct Transfer {
    pub to: Party,
}
#[choice(controller(owner))]
impl Choice for Transfer {
    fn exercise(self, l: &dyn Ledger, t: Token) -> Update<ContractId<Token>> {
        // The issuer carries over. Only the holder changes, and the holder is an observer.
        l.create(&Token { issuer: t.issuer, owner: self.to, amount: t.amount })
    }
}

/// A token is an asset (#264): the interface's view and methods, in this template's terms.
/// `asset`'s `Give` reaches `give_to` here, with its body's authority, which holds the issuer
/// because the issuer signs the token being given.
#[implements(Asset)]
impl AssetInstance for Token {
    fn view(&self) -> AssetView {
        AssetView { owner: self.owner.clone(), amount: self.amount }
    }
    fn describe(&self) -> String {
        format!("{} tokens issued by {}", self.amount, self.issuer.0)
    }
    fn give_to(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Asset>> {
        Ok(l.create(&Token { issuer: self.issuer.clone(), owner: to, amount: self.amount })?.to_interface())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_contract::testing::MockLedger;

    /// The protocol identity this package answers for, written down as a fact. The module comes
    /// from this crate's `module!`, not from whichever crate lists the type.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Token::MODULE, Token::NAME), ("token", "Token"));
        assert_eq!(<Transfer as Choice>::NAME, "Transfer");
    }

    fn p(s: &str) -> Party { s.into() }

    /// The issuer signs, so a create the holder alone submits is refused, and a transfer the
    /// holder submits succeeds: the issuer's authority comes from the token being consumed.
    #[test]
    fn the_holder_transfers_but_cannot_issue() {
        let l = MockLedger::new();
        let held = Token { issuer: p("acme"), owner: p("alice"), amount: Int::new(5) };
        assert!(l.create_as(&[p("alice")], &held).unwrap_err().contains("signatory acme not authorized"));

        let t = l.create_as(&[p("acme")], &held).unwrap();
        assert!(l.exercise_as(&[p("bob")], &t, Transfer { to: p("bob") }).is_err());
        let moved = l.exercise_as(&[p("alice")], &t, Transfer { to: p("bob") }).unwrap();
        assert!(!l.is_active(&t));
        let got = l.get::<Token>(&moved).unwrap();
        assert_eq!((got.issuer, got.owner, got.amount), (p("acme"), p("bob"), Int::new(5)));
    }

    #[test]
    fn a_token_of_zero_is_refused() {
        let l = MockLedger::new();
        let zero = Token { issuer: p("acme"), owner: p("alice"), amount: Int::new(0) };
        assert_eq!(l.create_as(&[p("acme")], &zero).unwrap_err(), "amount must be positive");
    }
}
