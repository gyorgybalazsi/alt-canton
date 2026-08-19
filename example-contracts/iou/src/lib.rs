#[allow(warnings)]
mod bindings;
use bindings::Guest;
use bindings::alt::contract::ledger as imports;
use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Iou { pub owner: String, pub amount: i64 }
impl Template for Iou {
    const CODE_REF: &'static str = "iou#Iou";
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

struct HostLedger;
impl Ledger for HostLedger {
    fn create(&self, code_ref: &str, args: &[u8]) -> String { imports::create(code_ref, args) }
    fn fetch(&self, cid: &str) -> Result<Vec<u8>, String> { imports::fetch(cid) }
    fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String> { imports::exercise(cid, choice, arg) }
    fn log(&self, msg: &str) { imports::log(msg) }
}

struct Component;
impl Guest for Component {
    fn exercise_choice(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String> {
        match (t.as_str(), c.as_str()) { ("Iou", "FetchAndFlag") => ac::run_choice::<FetchAndFlag>(&HostLedger, &ca, &a), _ => Err(format!("no choice {c} on {t}")) }
    }
    fn signatories(t: String, ca: Vec<u8>) -> Vec<String> { match t.as_str() { "Iou" => ac::tpl_signatories::<Iou>(&ca), _ => vec![] } }
    fn observers(t: String, ca: Vec<u8>) -> Vec<String> { match t.as_str() { "Iou" => ac::tpl_observers::<Iou>(&ca), _ => vec![] } }
    fn controllers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> { match (t.as_str(), c.as_str()) { ("Iou", "FetchAndFlag") => ac::choice_controllers::<FetchAndFlag>(&ca, &a), _ => vec![] } }
    fn choice_observers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> { match (t.as_str(), c.as_str()) { ("Iou", "FetchAndFlag") => ac::choice_observers_of::<FetchAndFlag>(&ca, &a), _ => vec![] } }
    fn consuming(t: String, c: String) -> bool { match (t.as_str(), c.as_str()) { ("Iou", "FetchAndFlag") => ac::choice_consuming::<FetchAndFlag>(), _ => false } }
    fn precond(t: String, ca: Vec<u8>) -> Result<(), String> { match t.as_str() { "Iou" => ac::tpl_precond::<Iou>(&ca), _ => Ok(()) } }
}
bindings::export!(Component with_types_in bindings);
