#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]
use altcanton_contract::prelude::*;

#[template(signatory(issuer), observer(owner))]
pub struct Cash { pub issuer: Party, pub owner: Party }
#[derive(Payload)]
pub struct Give { pub owner: Party }
#[choice(controller(owner), observer(self.owner))]
impl Choice for Give {
    fn exercise(self, l: &dyn Ledger, c: Cash) -> Update<ContractId<Cash>> { l.create(&Cash { owner: self.owner, ..c }) }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bare_owner_is_the_templates_and_self_owner_the_arguments() {
        let c = Cash { issuer: PartyId("bank".into()), owner: PartyId("alice".into()) };
        let g = Give { owner: PartyId("bob".into()) };
        assert_eq!(g.controllers(&c), vec![PartyId("alice".into())]);
        assert_eq!(g.choice_observers(&c), vec![PartyId("bob".into())]);
    }
}
altcanton_contract::guest! { module: "proto426", version: "1.0.0", templates: [Cash], choices: [Give], }
