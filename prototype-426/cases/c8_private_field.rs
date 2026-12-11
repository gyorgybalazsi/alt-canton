#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]
use altcanton_contract::prelude::*;

mod tpl {
    use altcanton_contract::prelude::*;
    #[template(signatory(issuer))]
    pub struct Cash { issuer: Party, pub owner: Party }
}
pub use tpl::Cash;
#[derive(Payload)]
pub struct Give { pub to: Party }
#[choice(controller(issuer))]
impl Choice for Give {
    fn exercise(self, _l: &dyn Ledger, _c: Cash) -> Update<()> { Ok(()) }
}
altcanton_contract::guest! { module: "proto426", version: "1.0.0", templates: [Cash], choices: [Give], }
