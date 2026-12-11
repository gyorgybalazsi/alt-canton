//! #426 prototype, pass case: the ticket model's Cash, TicketOffer and TicketAgreement, with
//! party clauses written through the generated field functions.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;


/// A nested record, to try `terms.issuer` through the generated `terms` function.
#[derive(Payload, Clone)]
pub struct Terms {
    pub issuer: Party,
}

// Bare names: `Self::issuer(self)`, `Self::owner(self)`, `&Self::terms(self).issuer`,
// `Self::witness(self)` (an `Option<Party>` field).
#[template(signatory(issuer, terms.issuer), observer(owner, witness))]
pub struct Cash {
    pub issuer: Party,
    pub owner: Party,
    pub witness: Option<Party>,
    pub terms: Terms,
    pub amount: Int,
}

// Daml's spelling: a function path, applied to the contract.
#[template(signatory(TicketOffer::organizer), observer(TicketOffer::buyer))]
pub struct TicketOffer {
    pub organizer: Party,
    pub buyer: Party,
    pub price: Int,
}

#[template(signatory(organizer, owner))]
pub struct TicketAgreement {
    pub organizer: Party,
    pub owner: Party,
}

/// A user-written function, composed the way Daml writes `owner . account`.
pub fn terms_issuer(c: &Cash) -> &Party { &c.terms.issuer }

#[derive(Payload)]
pub struct Transfer {
    pub new_owner: Party,
}
// Bare name in a choice: `<Self::Tpl>::owner(__tpl)`; a user function path, applied.
#[choice(nonconsuming, controller(owner), observer(crate::terms_issuer))]
impl Choice for Transfer {
    fn exercise(self, l: &dyn Ledger, c: Cash, self_id: ContractId<Cash>) -> Update<ContractId<Cash>> {
        let paid = l.create(&Cash { owner: self.new_owner, ..c })?;
        l.archive(&self_id)?;
        Ok(paid)
    }
}

#[derive(Payload)]
pub struct Accept {
    pub cash_id: ContractId<Cash>,
}
// The template's function by its full path, and the choice argument by `self`.
#[choice(controller(TicketOffer::buyer))]
impl Choice for Accept {
    fn exercise(self, l: &dyn Ledger, o: TicketOffer) -> Update<ContractId<TicketAgreement>> {
        let cash = l.fetch(&self.cash_id)?;
        ensure!(cash.amount == o.price, "wrong amount");
        l.exercise(&self.cash_id, Transfer { new_owner: o.organizer.clone() })?;
        l.create(&TicketAgreement { organizer: o.organizer, owner: o.buyer })
    }
}

altcanton_contract::guest! {
    module:    "proto426",
    version:   "1.0.0",
    templates: [Cash, TicketOffer, TicketAgreement],
    choices:   [Transfer, Accept],
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(s: &str) -> Party { PartyId(s.into()) }
    fn cash() -> Cash {
        Cash { issuer: p("bank"), owner: p("alice"), witness: Some(p("auditor")),
            terms: Terms { issuer: p("regulator") }, amount: Int::new(5) }
    }
    #[test]
    fn template_clauses_call_the_field_functions() {
        let c = cash();
        assert_eq!(c.signatories(), vec![p("bank"), p("regulator")]);
        assert_eq!(c.observers(), vec![p("alice"), p("auditor")]);
        assert_eq!(Cash::owner(&c), &p("alice"));
        let o = TicketOffer { organizer: p("org"), buyer: p("bob"), price: Int::new(5) };
        assert_eq!(o.signatories(), vec![p("org")]);
        assert_eq!(o.observers(), vec![p("bob")]);
    }
    #[test]
    fn choice_clauses_reach_the_template_functions_through_tpl() {
        let t = Transfer { new_owner: p("carol") };
        assert_eq!(t.controllers(&cash()), vec![p("alice")]);
        assert_eq!(t.choice_observers(&cash()), vec![p("regulator")]);
        let o = TicketOffer { organizer: p("org"), buyer: p("bob"), price: Int::new(5) };
        let a = Accept { cash_id: ContractId::new("00") };
        assert_eq!(a.controllers(&o), vec![p("bob")]);
    }
}
