//! `token` 1.1.0's templates, in a plain library crate, as `token-lib` holds 1.0.0's (the smart
//! contract upgrading design, U4 and U5, and #366). It upgrades `token-lib` as U3 allows: `Token`
//! gains an optional `memo` at its end, and a new choice, `Annotate`, sets it. Its precondition is
//! stricter, an amount of at most 1,000,000, so a 1.0.0 token above that fails U5's metadata check
//! under this build.
//!
//! A library, not only the `token-1-1` component, so that `market-1-1` can be compiled against
//! these types: a caller whose view of `token` is 1.1.0's, which #366's translation needs.
//!
//! It is a fixture for `altcanton-execution`'s upgrade tests, not an example to copy: a real
//! upgrade would keep `token-lib` as its library and bump its `module!`.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;
use asset_lib::{Asset, AssetInstance, AssetView};

altcanton_contract::module!("token", "1.1.0");

#[template(signatory(issuer), observer(owner),
    ensure(amount > 0 && amount <= 1_000_000, "amount must be positive and at most 1,000,000"))]
pub struct Token {
    pub issuer: Party,
    pub owner: Party,
    pub amount: Int,
    pub memo: Option<String>,
}

/// As 1.0.0's, keeping the memo.
#[derive(Payload)]
pub struct Transfer {
    pub to: Party,
}
#[choice(controller(owner))]
impl Choice for Transfer {
    fn exercise(self, l: &dyn Ledger, t: Token) -> Update<ContractId<Token>> {
        l.create(&Token { owner: self.to, ..t })
    }
}

/// New in 1.1.0: the owner replaces the token with one carrying a memo.
#[derive(Payload)]
pub struct Annotate {
    pub memo: String,
}
#[choice(controller(owner))]
impl Choice for Annotate {
    fn exercise(self, l: &dyn Ledger, t: Token) -> Update<ContractId<Token>> {
        l.create(&Token { memo: Some(self.memo), ..t })
    }
}

/// 1.0.0's instance, kept: a later build may not drop an instance an earlier one declares (#264,
/// Canton's `MissingImplementation`). Its implementation may change, and does: the description
/// carries the memo.
#[implements(Asset)]
impl AssetInstance for Token {
    fn view(&self) -> AssetView {
        AssetView { owner: self.owner.clone(), amount: self.amount }
    }
    fn describe(&self) -> String {
        match &self.memo {
            Some(m) => format!("{} tokens issued by {} ({m})", self.amount, self.issuer.0),
            None => format!("{} tokens issued by {}", self.amount, self.issuer.0),
        }
    }
    fn give_to(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Asset>> {
        Ok(l.create(&Token { issuer: self.issuer.clone(), owner: to, amount: self.amount, memo: self.memo.clone() })?.to_interface())
    }
}
