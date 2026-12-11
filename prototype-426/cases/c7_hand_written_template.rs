#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]
use altcanton_contract::prelude::*;

#[derive(Payload)]
pub struct Ticker { pub owner: Party }
impl Template for Ticker {
    const MODULE: &'static str = crate::__ALTCANTON_MODULE;
    const NAME: &'static str = "Ticker";
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
}
#[derive(Payload)]
pub struct Tick { pub n: Int }
#[choice(nonconsuming, controller(owner))]
impl Choice for Tick {
    fn exercise(self, _l: &dyn Ledger, _t: Ticker) -> Update<()> { Ok(()) }
}
altcanton_contract::guest! { module: "proto426", version: "1.0.0", templates: [Ticker], choices: [Tick], }
