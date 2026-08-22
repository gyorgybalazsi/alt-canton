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
use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

altcanton_contract::module!("token");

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
#[derive(Serialize, Deserialize)]
pub struct Token {
    pub issuer: String,
    pub owner: String,
    pub amount: i64,
}
#[altcanton_contract::template]
impl Template for Token {
    fn signatories(&self) -> Vec<String> {
        vec![self.issuer.clone()]
    }
    fn observers(&self) -> Vec<String> {
        vec![self.owner.clone()]
    }
    /// Only this package defines this rule. A test in `altcanton-execution` mints a zero amount from
    /// `market` and expects this message back, which proves the host routed the precondition here
    /// rather than to the package that ran the choice body.
    fn precond(&self) -> Result<(), String> {
        if self.amount <= 0 { Err("amount must be positive".into()) } else { Ok(()) }
    }
}

/// Consuming, so exercising it archives the token and creates its successor. `market`'s `Resell`
/// reaches this choice across the package boundary.
#[derive(Serialize, Deserialize)]
pub struct Transfer {
    pub to: String,
}
#[altcanton_contract::choice]
impl Choice for Transfer {
    type Tpl = Token;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Token) -> Vec<String> {
        vec![t.owner.clone()]
    }
    fn exercise(self, l: &dyn Ledger, t: Token) -> Result<Vec<u8>, String> {
        // The issuer carries over. Only the holder changes, and the holder is an observer.
        Ok(ac::create(l, &Token { issuer: t.issuer, owner: self.to, amount: t.amount }).into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for, written down as a fact. The module comes
    /// from this crate's `module!`, not from whichever crate lists the type.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Token::MODULE, Token::NAME), ("token", "Token"));
        assert_eq!(<Transfer as Choice>::NAME, "Transfer");
    }
}
