#[allow(warnings)]
mod bindings;

use bindings::Guest;
use bindings::alt::contract::ledger as imports;   // confirm this path from the generated bindings.rs
use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

// ---- the author's contract ----
#[derive(Serialize, Deserialize)]
pub struct Counter { pub owner: String, pub count: i64 }
impl Template for Counter {
    const CODE_REF: &'static str = "counter#Counter";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
    fn precond(&self) -> Result<(), String> { if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) } }
}
#[derive(Serialize, Deserialize)]
pub struct Increment;
impl Choice for Increment {
    type Tpl = Counter;
    const NAME: &'static str = "Increment";
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<Vec<u8>, String> {
        let next = Counter { owner: t.owner, count: t.count + 1 };
        Ok(ac::create(l, &next).into_bytes())
    }
}

// ---- fixed guest plumbing ----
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
        match (t.as_str(), c.as_str()) {
            ("Counter", "Increment") => ac::run_choice::<Increment>(&HostLedger, &ca, &a),
            _ => Err(format!("no choice {c} on {t}")),
        }
    }
    fn signatories(t: String, ca: Vec<u8>) -> Vec<String> {
        match t.as_str() { "Counter" => ac::tpl_signatories::<Counter>(&ca), _ => vec![] }
    }
    fn observers(t: String, ca: Vec<u8>) -> Vec<String> {
        match t.as_str() { "Counter" => ac::tpl_observers::<Counter>(&ca), _ => vec![] }
    }
    fn controllers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> {
        match (t.as_str(), c.as_str()) { ("Counter", "Increment") => ac::choice_controllers::<Increment>(&ca, &a), _ => vec![] }
    }
    fn choice_observers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> {
        match (t.as_str(), c.as_str()) { ("Counter", "Increment") => ac::choice_observers_of::<Increment>(&ca, &a), _ => vec![] }
    }
    fn consuming(t: String, c: String) -> bool {
        match (t.as_str(), c.as_str()) { ("Counter", "Increment") => ac::choice_consuming::<Increment>(), _ => false }
    }
    fn precond(t: String, ca: Vec<u8>) -> Result<(), String> {
        match t.as_str() { "Counter" => ac::tpl_precond::<Counter>(&ca), _ => Ok(()) }
    }
}

bindings::export!(Component with_types_in bindings);
