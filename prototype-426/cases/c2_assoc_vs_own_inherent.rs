#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]
use altcanton_contract::prelude::*;

#[template(signatory(issuer), observer(owner))]
pub struct Cash { pub issuer: Party, pub owner: Party }
impl Cash {
    pub fn owner(&self) -> &str { &self.owner.0 }
}
altcanton_contract::guest! { module: "proto426", version: "1.0.0", templates: [Cash], choices: [], }
