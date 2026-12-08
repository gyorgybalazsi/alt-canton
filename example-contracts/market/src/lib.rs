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
//!
//! **It also holds an order book, the example of a nested payload.** An `OrderBook`'s payload is a
//! list of `Order` records, and each `Order` holds a `Side`, a payload enum, and a `Price`, a
//! variant whose `Limit` constructor carries a value. Daml would write the same types as a record,
//! an enum and a variant. Nothing here converts them by hand: `#[derive(Payload)]` gives each one
//! its value, and the host stores, hashes and checks the nested value as it does a flat one.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;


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
    version:   "1.0.0",
    templates: [Listing, OrderBook],
    choices:   [Mint, Resell, Place, Best],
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

    fn order(trader: &str, side: Side, price: Price, quantity: i64) -> Order {
        Order { trader: p(trader), side, price, quantity: Int::new(quantity) }
    }

    /// The order book's nested payload, natively: each `Place` recreates the book with one more
    /// order, `Best` reads into the records and matches on the variant, and the precondition
    /// reaches a field two levels down.
    #[test]
    fn an_order_book_holds_nested_orders() {
        let l = MockLedger::new();
        let op = [p("olga")];
        let mut book = l.create_as(&op, &OrderBook { operator: p("olga"), orders: vec![] }).unwrap();
        for o in [
            order("ann", Side::Buy, Price::Limit(Int::new(99)), 5),
            order("ben", Side::Buy, Price::Limit(Int::new(101)), 2),
            order("cat", Side::Buy, Price::Market, 9),
            order("dan", Side::Sell, Price::Limit(Int::new(104)), 1),
            order("eve", Side::Sell, Price::Limit(Int::new(103)), 4),
            order("fin", Side::Sell, Price::Market, 3),
            order("gus", Side::Buy, Price::Limit(Int::new(101)), 7),
            order("hal", Side::Sell, Price::Limit(Int::new(103)), 6),
        ] {
            let next = l.exercise_as(&op, &book, Place { order: o }).unwrap();
            assert!(!l.is_active(&book), "Place is consuming");
            book = next;
        }
        let stored = l.get::<OrderBook>(&book).unwrap();
        assert_eq!(stored.orders.len(), 8);
        assert_eq!(stored.orders[2], order("cat", Side::Buy, Price::Market, 9));

        // ben and gus both bid 101, and eve and hal both ask 103: the earlier of each pair wins.
        // fin's market sell would be the lowest ask if a market order counted.
        let bid = l.exercise_as(&op, &book, Best { side: Side::Buy }).unwrap();
        assert_eq!(bid, Some(order("ben", Side::Buy, Price::Limit(Int::new(101)), 2)));
        let ask = l.exercise_as(&op, &book, Best { side: Side::Sell }).unwrap();
        assert_eq!(ask.map(|o| o.trader), Some(p("eve")));

        assert_eq!(
            l.exercise_as(&op, &book, Place { order: order("fay", Side::Sell, Price::Market, 0) }).unwrap_err(),
            "every order needs a positive quantity",
        );
        assert!(l.exercise_as(&[p("ann")], &book, Place { order: order("ann", Side::Buy, Price::Market, 1) }).is_err(),
            "only the operator places orders");
    }
}
