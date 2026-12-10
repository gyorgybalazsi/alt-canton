//! The `ticket` package's templates, in a plain library crate: the ticket purchase model of
//! [canton-event-graph-demo](https://github.com/gyorgybalazsi/canton-event-graph-demo), whose Daml
//! source is `daml/daml/Main.daml`.
//!
//! A bank issues cash to a buyer, an organizer offers the buyer a ticket, and the buyer accepts
//! the offer by paying with the cash. Accepting pays the organizer and creates the ticket
//! agreement in one transaction, so the event graph shows the whole purchase as one tree:
//!
//! ```text
//! Accept (on TicketOffer, by the buyer)
//! ├── fetch Cash
//! ├── Transfer (on Cash, by the buyer, nonconsuming)
//! │   ├── create Cash, owned by the organizer
//! │   └── Archive (on Cash)
//! └── create TicketAgreement
//! ```
//!
//! **The templates live here so a submitter can name them**, as `disclosure-lib`'s do:
//! `demo_tickets.rs` builds its commands from these types, and the `ticket` component crate
//! compiles them.
//!
//! **Two translations from the Daml.** Daml's `Decimal` is `Numeric 10`, so an amount is a
//! [`Numeric<10>`](Numeric). And `Transfer` answers the new cash's id where Daml's answers `()`,
//! which costs nothing and lets a caller name the payment. `Transfer` is otherwise the Daml's:
//! nonconsuming, ending in `archive self`, which a body writes as `l.archive(&self_id)`.
#![forbid(unsafe_code)]

#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;
pub use altcanton_contract::Numeric;

altcanton_contract::module!("ticket", "1.0.0");

/// Daml's `Decimal`: a fixed-point number with ten digits after the point.
pub type Decimal = Numeric<10>;

/// Cash a bank issued. The issuer signs it and the owner observes it, as in the Daml.
#[template(signatory(issuer), observer(owner))]
#[derive(Debug, PartialEq)]
pub struct Cash {
    pub issuer: Party,
    pub owner: Party,
    pub amount: Decimal,
}

/// Passes the cash to `new_owner`: a copy owned by `new_owner` is created and the old contract
/// archived, by a nested `Archive` on `self_id`, as Daml's `archive self`. The body runs with the
/// issuer's authority, the signatory, and the owner's, the controller, so the issuer's signature
/// carries over to the copy and the archive is authorized.
#[derive(Payload)]
pub struct Transfer {
    pub new_owner: Party,
}
#[choice(nonconsuming, controller(owner))]
impl Choice for Transfer {
    fn exercise(self, l: &dyn Ledger, c: Cash, self_id: ContractId<Cash>) -> Update<ContractId<Cash>> {
        let paid = l.create(&Cash { owner: self.new_owner, ..c })?;
        l.archive(&self_id)?;
        Ok(paid)
    }
}

/// An organizer's offer of a ticket to one buyer, at a price. The organizer signs it and the
/// buyer observes it, so the buyer can accept it.
#[template(signatory(organizer), observer(buyer))]
pub struct TicketOffer {
    pub organizer: Party,
    pub buyer: Party,
    pub price: Decimal,
}

/// The buyer accepts the offer, paying with `cash_id`: the cash must hold exactly the price, it
/// passes to the organizer, and a ticket agreement both of them sign is created.
///
/// The body runs with the organizer's authority, the offer's signatory, and the buyer's, its
/// controller. The fetch passes because the buyer observes the cash, `Transfer` because the buyer
/// owns it, and the agreement's create because both of its signatories are among them.
#[derive(Payload)]
pub struct Accept {
    pub cash_id: ContractId<Cash>,
}
#[choice(controller(buyer))]
impl Choice for Accept {
    fn exercise(self, l: &dyn Ledger, o: TicketOffer) -> Update<ContractId<TicketAgreement>> {
        let cash = l.fetch(&self.cash_id)?;
        ensure!(cash.amount == o.price, "the cash holds {}, but the ticket costs {}", cash.amount, o.price);
        l.exercise(&self.cash_id, Transfer { new_owner: o.organizer.clone() })?;
        l.create(&TicketAgreement { organizer: o.organizer, owner: o.buyer })
    }
}

/// A ticket: the organizer and the ticket's owner both sign it.
#[template(signatory(organizer, owner))]
#[derive(Debug, PartialEq)]
pub struct TicketAgreement {
    pub organizer: Party,
    pub owner: Party,
}

/// An organizer's standing terms for an event: anyone may buy a ticket at `price`, paid in cash
/// `bank` issued (#316, the
/// explicit disclosure design's Q3). The organizer signs it and **nobody observes it**, so no
/// buyer's participant stores it. A buyer uses it through explicit disclosure: the organizer reads
/// its blob from its own active contracts and hands it over off-ledger, and the buyer attaches it
/// to the command. It is Canton's "rules contract" pattern, such as a token's transfer rules.
#[template(signatory(organizer))]
#[derive(Debug, PartialEq)]
pub struct TicketRules {
    pub organizer: Party,
    pub bank: Party,
    pub price: Decimal,
}

/// A buyer buys a ticket under the rules, paying with `cash_id`, as `Accept` pays for an offer.
/// Nonconsuming, so the rules serve every buyer. **The controller comes from the argument**, so a
/// party that is no stakeholder of the rules can exercise it: Canton's guide's pattern for a
/// disclosed contract, with the business checks in the body. The body runs with the organizer's
/// authority, the rules' signatory, and the buyer's, the controller, exactly as `Accept`'s does.
#[derive(Payload)]
pub struct Purchase {
    pub buyer: Party,
    pub cash_id: ContractId<Cash>,
}
#[choice(nonconsuming, controller(self.buyer))]
impl Choice for Purchase {
    fn exercise(self, l: &dyn Ledger, r: TicketRules) -> Update<ContractId<TicketAgreement>> {
        let cash = l.fetch(&self.cash_id)?;
        ensure!(cash.owner == self.buyer, "the cash belongs to {}, not to the buyer", cash.owner.0);
        ensure!(cash.issuer == r.bank, "the cash was issued by {}, and the rules take {}'s", cash.issuer.0, r.bank.0);
        ensure!(cash.amount == r.price, "the cash holds {}, but the ticket costs {}", cash.amount, r.price);
        l.exercise(&self.cash_id, Transfer { new_owner: r.organizer.clone() })?;
        l.create(&TicketAgreement { organizer: r.organizer, owner: self.buyer })
    }
}

/// A free ticket for whoever holds it: a bearer voucher the organizer signs and nobody observes.
/// The organizer discloses it to one party, which redeems it once (#316: the consuming case, whose
/// nullifier the redeemer's participant declares from the disclosed reassignment counter).
#[template(signatory(organizer))]
#[derive(Debug, PartialEq)]
pub struct TicketVoucher {
    pub organizer: Party,
}

/// Redeems the voucher for a ticket. Consuming, so a voucher redeems once.
#[derive(Payload)]
pub struct Redeem {
    pub holder: Party,
}
#[choice(controller(self.holder))]
impl Choice for Redeem {
    fn exercise(self, l: &dyn Ledger, v: TicketVoucher) -> Update<ContractId<TicketAgreement>> {
        l.create(&TicketAgreement { organizer: v.organizer, owner: self.holder })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_contract::testing::MockLedger;
    use altcanton_contract::Int;

    fn p(s: &str) -> Party { s.into() }
    fn dec(n: i64) -> Decimal { Decimal::from_int(Int::new(n)) }

    /// The protocol identity this package answers for, written down as a fact. The explorer's
    /// ticket query names `TicketAgreement` and `Accept`, so a rename breaks it.
    #[test]
    fn code_refs_are_the_ones_the_explorer_query_names() {
        assert_eq!((Cash::MODULE, Cash::NAME), ("ticket", "Cash"));
        assert_eq!((TicketOffer::MODULE, TicketOffer::NAME), ("ticket", "TicketOffer"));
        assert_eq!((TicketAgreement::MODULE, TicketAgreement::NAME), ("ticket", "TicketAgreement"));
        assert_eq!(<Transfer as Choice>::NAME, "Transfer");
        assert_eq!(<Accept as Choice>::NAME, "Accept");
        assert_eq!((TicketRules::MODULE, TicketRules::NAME), ("ticket", "TicketRules"));
        assert_eq!(<Purchase as Choice>::NAME, "Purchase");
    }

    /// #316: a buyer that is no stakeholder of the rules buys under them, and the rules stay to
    /// serve the next buyer. Cash of another amount, or cash another bank issued, is refused.
    #[test]
    fn a_buyer_purchases_under_rules_it_does_not_observe() {
        const { assert!(!<Purchase as Choice>::CONSUMING) };
        let l = MockLedger::new();
        let (bank, wizard, alice) = (p("ScroogeBank"), p("TicketWizard"), p("Alice"));
        let rules = l.create_as(std::slice::from_ref(&wizard),
            &TicketRules { organizer: wizard.clone(), bank: bank.clone(), price: dec(10) }).unwrap();
        let wrong = l.create_as(std::slice::from_ref(&bank),
            &Cash { issuer: bank.clone(), owner: alice.clone(), amount: dec(9) }).unwrap();
        let err = l.exercise_as(std::slice::from_ref(&alice), &rules,
            Purchase { buyer: alice.clone(), cash_id: wrong.clone() }).unwrap_err();
        assert_eq!(err, "the cash holds 9.0000000000, but the ticket costs 10.0000000000");
        let own = l.create_as(std::slice::from_ref(&alice),
            &Cash { issuer: alice.clone(), owner: alice.clone(), amount: dec(10) }).unwrap();
        let err = l.exercise_as(std::slice::from_ref(&alice), &rules,
            Purchase { buyer: alice.clone(), cash_id: own }).unwrap_err();
        assert_eq!(err, "the cash was issued by Alice, and the rules take ScroogeBank's");
        let cash = l.create_as(std::slice::from_ref(&bank),
            &Cash { issuer: bank.clone(), owner: alice.clone(), amount: dec(10) }).unwrap();
        let ticket = l.exercise_as(std::slice::from_ref(&alice), &rules,
            Purchase { buyer: alice.clone(), cash_id: cash.clone() }).unwrap();
        assert!(l.is_active(&rules), "Purchase is nonconsuming");
        assert!(!l.is_active(&cash));
        assert_eq!(l.get::<TicketAgreement>(&ticket).unwrap(),
            TicketAgreement { organizer: wizard, owner: alice });
    }

    /// #316: a voucher redeems once, for its holder.
    #[test]
    fn a_voucher_redeems_once() {
        const { assert!(<Redeem as Choice>::CONSUMING) };
        let l = MockLedger::new();
        let (wizard, alice) = (p("TicketWizard"), p("Alice"));
        let voucher = l.create_as(std::slice::from_ref(&wizard), &TicketVoucher { organizer: wizard.clone() }).unwrap();
        let ticket = l.exercise_as(std::slice::from_ref(&alice), &voucher, Redeem { holder: alice.clone() }).unwrap();
        assert_eq!(l.get::<TicketAgreement>(&ticket).unwrap(), TicketAgreement { organizer: wizard, owner: alice.clone() });
        assert!(l.exercise_as(std::slice::from_ref(&alice), &voucher, Redeem { holder: alice.clone() }).is_err());
    }

    /// `Transfer` is Daml's: nonconsuming, and its body archives the cash it runs on. Exercised
    /// alone, the old cash is gone and the new owner's copy is the only one left.
    #[test]
    fn transfer_is_nonconsuming_and_archives_its_own_cash() {
        const { assert!(!<Transfer as Choice>::CONSUMING) };
        let l = MockLedger::new();
        let (bank, alice, bob) = (p("ScroogeBank"), p("Alice"), p("Bob"));
        let cash = l.create_as(std::slice::from_ref(&bank),
            &Cash { issuer: bank.clone(), owner: alice.clone(), amount: dec(3) }).unwrap();
        let paid = l.exercise_as(&[alice], &cash, Transfer { new_owner: bob.clone() }).unwrap();
        assert!(!l.is_active(&cash), "the body's archive of self_id");
        assert_eq!(l.active::<Cash>(), vec![(paid, Cash { issuer: bank, owner: bob, amount: dec(3) })]);
    }

    /// One purchase, the model's three transactions: the bank issues, the organizer offers, the
    /// buyer accepts. The cash ends with the organizer, still signed by the bank, and the buyer
    /// holds a ticket both signed.
    #[test]
    fn a_purchase_pays_the_organizer_and_creates_the_ticket() {
        let l = MockLedger::new();
        let (bank, wizard, alice) = (p("ScroogeBank"), p("TicketWizard"), p("Alice"));
        let (by_bank, by_wizard, by_alice) = ([bank.clone()], [wizard.clone()], [alice.clone()]);
        let cash = l.create_as(&by_bank,
            &Cash { issuer: bank.clone(), owner: alice.clone(), amount: dec(10) }).unwrap();
        let offer = l.create_as(&by_wizard,
            &TicketOffer { organizer: wizard.clone(), buyer: alice.clone(), price: dec(10) }).unwrap();
        let ticket = l.exercise_as(&by_alice, &offer, Accept { cash_id: cash.clone() }).unwrap();

        assert!(!l.is_active(&offer), "Accept consumes the offer");
        assert!(!l.is_active(&cash), "Transfer archives the buyer's cash");
        let paid = l.active::<Cash>();
        assert_eq!(paid.len(), 1);
        assert_eq!(paid[0].1, Cash { issuer: bank, owner: wizard.clone(), amount: dec(10) });
        assert_eq!(l.get::<TicketAgreement>(&ticket).unwrap(),
            TicketAgreement { organizer: wizard, owner: alice });
    }

    /// A consuming choice's contract is archived before its body runs, as Daml's default
    /// (pre-consuming) choice's is, so a body that archives `self_id` again is refused, and the
    /// failed command leaves the cash where it was (#284, S7 and §5).
    #[derive(Payload)]
    pub struct Burn;
    #[choice(controller(owner))]
    impl Choice for Burn {
        fn exercise(self, l: &dyn Ledger, _c: Cash, self_id: ContractId<Cash>) -> Update<()> {
            l.archive(&self_id)
        }
    }

    #[test]
    fn a_consuming_body_cannot_archive_its_own_contract() {
        let l = MockLedger::new();
        let (bank, alice) = (p("ScroogeBank"), p("Alice"));
        let cash = l.create_as(std::slice::from_ref(&bank),
            &Cash { issuer: bank.clone(), owner: alice.clone(), amount: dec(1) }).unwrap();
        assert!(l.exercise_as(&[alice], &cash, Burn).is_err());
        assert!(l.is_active(&cash), "the refused command restores the cash");
    }

    /// The assertion: cash of another amount is refused, and nothing moves.
    #[test]
    fn cash_of_another_amount_is_refused() {
        let l = MockLedger::new();
        let (bank, wizard, alice) = (p("ScroogeBank"), p("TicketWizard"), p("Alice"));
        let (by_bank, by_wizard, by_alice) = ([bank.clone()], [wizard.clone()], [alice.clone()]);
        let cash = l.create_as(&by_bank,
            &Cash { issuer: bank, owner: alice.clone(), amount: dec(9) }).unwrap();
        let offer = l.create_as(&by_wizard,
            &TicketOffer { organizer: wizard, buyer: alice.clone(), price: dec(10) }).unwrap();
        let err = l.exercise_as(&by_alice, &offer, Accept { cash_id: cash.clone() }).unwrap_err();
        assert_eq!(err, "the cash holds 9.0000000000, but the ticket costs 10.0000000000");
        assert!(l.is_active(&cash) && l.is_active(&offer));
    }

    /// Only the controllers act: the organizer cannot accept its own offer, and the buyer cannot
    /// pay with cash someone else owns. That refusal comes first from the fetch, since alice is no
    /// stakeholder of bob's cash; `Transfer`'s controller would refuse it next.
    #[test]
    fn only_the_buyer_accepts_and_only_with_its_own_cash() {
        let l = MockLedger::new();
        let (bank, wizard, alice, bob) = (p("ScroogeBank"), p("TicketWizard"), p("Alice"), p("Bob"));
        let (by_bank, by_wizard, by_alice) = ([bank.clone()], [wizard.clone()], [alice.clone()]);
        let offer = l.create_as(&by_wizard,
            &TicketOffer { organizer: wizard.clone(), buyer: alice.clone(), price: dec(10) }).unwrap();
        let alices = l.create_as(&by_bank,
            &Cash { issuer: bank.clone(), owner: alice.clone(), amount: dec(10) }).unwrap();
        assert!(l.exercise_as(&by_wizard, &offer, Accept { cash_id: alices }).is_err());

        let bobs = l.create_as(&by_bank,
            &Cash { issuer: bank, owner: bob, amount: dec(10) }).unwrap();
        assert!(l.exercise_as(&by_alice, &offer, Accept { cash_id: bobs.clone() }).is_err(),
            "alice neither observes nor owns bob's cash");
        assert!(l.is_active(&bobs) && l.is_active(&offer));
    }
}
