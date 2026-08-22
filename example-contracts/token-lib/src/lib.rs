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

#[derive(Serialize, Deserialize)]
pub struct Token {
    pub owner: String,
    pub amount: i64,
}
#[altcanton_contract::template]
impl Template for Token {
    fn signatories(&self) -> Vec<String> {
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
        Ok(ac::create(l, &Token { owner: self.to, amount: t.amount }).into_bytes())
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
