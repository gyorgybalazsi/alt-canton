#[allow(warnings)]
mod bindings;
use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

altcanton_contract::module!("iou");

#[derive(Serialize, Deserialize)]
pub struct Iou { pub owner: String, pub amount: i64 }
#[altcanton_contract::template]
impl Template for Iou {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
#[derive(Serialize, Deserialize)]
pub struct FetchAndFlag { pub other: String }
#[altcanton_contract::choice]
impl Choice for FetchAndFlag {
    type Tpl = Iou;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Iou) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, me: Iou) -> Result<Vec<u8>, String> {
        let other: Iou = ac::fetch(l, &self.other)?;              // fetch import + decode; ? propagates a Reject
        let amount = if other.amount > me.amount { 999 } else { 0 };
        Ok(ac::create(l, &Iou { owner: me.owner, amount }).into_bytes())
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
