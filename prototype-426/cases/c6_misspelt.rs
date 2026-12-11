#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]
use altcanton_contract::prelude::*;

#[template(signatory(isuer))]
pub struct Cash { pub issuer: Party, pub owner: Party }
#[derive(Payload)]
pub struct Give { pub to: Party }
#[choice(controller(ownr))]
impl Choice for Give {
    fn exercise(self, l: &dyn Ledger, c: Cash) -> Update<ContractId<Cash>> { l.create(&Cash { owner: self.to, ..c }) }
}
altcanton_contract::guest! { module: "proto426", version: "1.0.0", templates: [Cash], choices: [Give], }
