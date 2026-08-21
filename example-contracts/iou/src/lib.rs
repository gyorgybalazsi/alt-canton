#[allow(warnings)]
mod bindings;
use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Iou { pub owner: String, pub amount: i64 }
impl Template for Iou {
    const MODULE: &'static str = "iou";
    const NAME: &'static str = "Iou";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
#[derive(Serialize, Deserialize)]
pub struct FetchAndFlag { pub other: String }
impl Choice for FetchAndFlag {
    type Tpl = Iou;
    const NAME: &'static str = "FetchAndFlag";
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
