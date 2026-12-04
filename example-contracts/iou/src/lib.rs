#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;

#[allow(warnings)]
mod bindings;
use altcanton_contract::{self as ac, Choice, ContractId, Ledger, Party, Payload, Template};

altcanton_contract::module!("iou");

#[derive(Payload)]
pub struct Iou { pub owner: Party, pub amount: Int }
#[altcanton_contract::template]
impl Template for Iou {
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    fn agreement(&self) -> Option<String> {
        Some(format!("{} holds an IOU for {}", self.owner.0, self.amount))
    }
}
#[derive(Payload)]
pub struct FetchAndFlag { pub other: ContractId }
#[altcanton_contract::choice]
impl Choice for FetchAndFlag {
    type Tpl = Iou;
    type Result = ContractId;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Iou) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, me: Iou) -> Result<ContractId, String> {
        let other: Iou = ac::fetch(l, &self.other.0)?;            // fetch import + decode; ? propagates a Reject
        let amount = Int::new(if other.amount > me.amount { 999 } else { 0 });
        Ok(ContractId(ac::create(l, &Iou { owner: me.owner, amount })))
    }
}

altcanton_contract::guest! {
    templates: [Iou],
    choices:   [FetchAndFlag],
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for, written down as a fact. The host registry
    /// keys are hand-written at 19 sites and nothing checks them against this.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Iou::MODULE, Iou::NAME), ("iou", "Iou"));
        assert_eq!(<FetchAndFlag as Choice>::NAME, "FetchAndFlag");
    }
}
