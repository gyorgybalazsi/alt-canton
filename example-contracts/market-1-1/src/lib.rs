//! `market` 1.1.0, a test build of the `market` module (#366). Its source is `market`'s, line for
//! line, but for one thing: it is compiled against `token` 1.1.0's types (`token-1-1-lib`, named
//! `token_lib` in its `Cargo.toml`), so its schema records `token` at 1.1.0, and `Mint` writes the
//! new `memo`. It is the caller whose view of `token` is the later one, for the tests in which a
//! `token` 1.0.0 build runs what it calls, the reverse of `market` 1.0.0 calling `token` 1.1.0.
//!
//! Its own types are 1.0.0's, so it is an upgrade of `market` 1.0.0 under U3, and a test that loads
//! both runs that check. Keep the two sources in step.
//!
//! It is a fixture for `altcanton-execution`'s tests, not an example to copy.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;


use asset_lib::{Asset, Give};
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
        l.create(&Token { issuer: t.seller.clone(), owner: t.seller, amount: self.amount, memo: None })
    }
}

/// The exercise direction. `l.exercise` passes `Transfer::NAME`, and the host routes by the
/// target contract's own code ref, so `Transfer`'s body runs inside the `token` component.
///
/// It carries `token`'s own `Transfer`, which it passes on. That is also what puts `Transfer` in
/// this package's schema: the schema records the types its templates and choices reach, and a
/// type used only from a body is not recorded (#350). Without it the host would have no view of
/// `Transfer` to translate from when `token` runs another build (#366), and would refuse the call.
#[derive(Payload)]
pub struct Resell {
    pub token: ContractId<Token>,
    pub transfer: Transfer,
}
#[choice(nonconsuming, controller(seller))]
impl Choice for Resell {
    fn exercise(self, l: &dyn Ledger, _t: Listing) -> Update<ContractId<Token>> {
        l.exercise(&self.token, self.transfer)
    }
}

/// The fetch direction: the token, as this package reads it. The host translates the payload
/// from the build the token runs under to this package's view of `Token` (#366), so a token
/// running under a later `token` build still reads here, and the result shows what arrived.
#[derive(Payload)]
pub struct Inspect {
    pub token: ContractId<Token>,
}
#[choice(nonconsuming, controller(seller))]
impl Choice for Inspect {
    fn exercise(self, l: &dyn Ledger, _t: Listing) -> Update<Token> {
        l.fetch(&self.token)
    }
}

/// Answers the token it is given. With `Relay`, the example of a nested exercise whose argument
/// and result hold a type that differs between builds: a `market` body that relays to a listing
/// running another `market` build hands it its own view of `Token`, and gets the answer back in
/// that view, each translated by the host (#366).
#[derive(Payload)]
pub struct Echo {
    pub token: Token,
}
#[choice(nonconsuming, controller(seller))]
impl Choice for Echo {
    fn exercise(self, _l: &dyn Ledger, _t: Listing) -> Update<Token> {
        Ok(self.token)
    }
}

/// Exercises `Echo` on `listing` with `token`, and answers what it answered.
#[derive(Payload)]
pub struct Relay {
    pub listing: ContractId<Listing>,
    pub token: Token,
}
#[choice(nonconsuming, controller(seller))]
impl Choice for Relay {
    fn exercise(self, l: &dyn Ledger, _t: Listing) -> Update<Token> {
        l.exercise(&self.listing, Echo { token: self.token })
    }
}

/// Settles any asset with `buyer` (#264): a token, an IOU, or a template written after this
/// package, so long as it implements `asset`'s interface. `market` never names the asset's
/// template: it exercises `asset`'s `Give` through the interface, and the seller and the buyer,
/// this choice's controllers, are the two parties `Give` needs.
#[derive(Payload)]
pub struct Settle {
    pub asset: ContractId<dyn Asset>,
    pub buyer: Party,
}
#[choice(nonconsuming, controller(seller, self.buyer))]
impl Choice for Settle {
    fn exercise(self, l: &dyn Ledger, _t: Listing) -> Update<ContractId<dyn Asset>> {
        l.exercise_interface(&self.asset, Give { to: self.buyer })
    }
}

/// Reads an asset through the interface (#264): its view's amount, fetched by interface, and
/// whether it is a `Token`, which `fetch_from_interface` answers without failing on another
/// template.
#[derive(Payload)]
pub struct Appraise {
    pub asset: ContractId<dyn Asset>,
}
#[choice(nonconsuming, controller(seller))]
impl Choice for Appraise {
    fn exercise(self, l: &dyn Ledger, _t: Listing) -> Update<(Int, bool)> {
        let view = l.fetch_view(&self.asset)?;
        let token = l.fetch_from_interface::<Token, dyn Asset>(&self.asset)?;
        Ok((view.amount, token.is_some()))
    }
}

/// Which way an order trades. Every constructor is bare, so it crosses as an enum.
#[derive(Payload, Clone, Copy, Debug, PartialEq)]
pub enum Side { Buy, Sell }

/// How an order is priced. `Limit` carries a value, so the type crosses as a variant, and
/// `Market` crosses as a constructor carrying unit.
#[derive(Payload, Clone, Debug, PartialEq)]
pub enum Price { Market, Limit(Int) }

/// One resting order: a record nested in the book's payload.
#[derive(Payload, Clone, Debug, PartialEq)]
pub struct Order {
    pub trader: Party,
    pub side: Side,
    pub price: Price,
    pub quantity: Int,
}

/// An operator's book of resting orders. The precondition reads into the nested records, so a
/// book holding an order of no quantity cannot be created, whoever builds it.
#[template(signatory(operator), ensure(orders.iter().all(|o| o.quantity > 0), "every order needs a positive quantity"))]
pub struct OrderBook {
    pub operator: Party,
    pub orders: Vec<Order>,
}

/// Rests an order on the book. Consuming: the book is archived and created again with the
/// order at the end, as a Daml choice updates a contract.
#[derive(Payload)]
pub struct Place {
    pub order: Order,
}
#[choice(controller(operator))]
impl Choice for Place {
    fn exercise(self, l: &dyn Ledger, b: OrderBook) -> Update<ContractId<OrderBook>> {
        let mut orders = b.orders;
        orders.push(self.order);
        l.create(&OrderBook { operator: b.operator, orders })
    }
}

/// The best limit order on one side: the highest bid or the lowest ask, and of several at one
/// price the earliest placed, as price-time priority ranks them. A market order has no price, so
/// it never counts. The result is a nested value too, an optional record.
#[derive(Payload)]
pub struct Best {
    pub side: Side,
}
#[choice(nonconsuming, controller(operator))]
impl Choice for Best {
    fn exercise(self, _l: &dyn Ledger, b: OrderBook) -> Update<Option<Order>> {
        let limit = |o: &Order| match o.price { Price::Limit(p) => Some(p), Price::Market => None };
        let priced = b.orders.into_iter().filter(|o| o.side == self.side && limit(o).is_some());
        // `max_by_key` keeps the last of equal maxima and `min_by_key` the first of equal
        // minima, so the bids are walked backwards to keep the earliest on both sides.
        Ok(match self.side {
            Side::Buy => priced.rev().max_by_key(|o| limit(o)),
            Side::Sell => priced.min_by_key(|o| limit(o)),
        })
    }
}

altcanton_contract::guest! {
    module:    "market",
    version:   "1.1.0",
    templates: [Listing, OrderBook],
    choices:   [Mint, Resell, Inspect, Echo, Relay, Place, Best, Settle, Appraise],
}
