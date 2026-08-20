//! See the module comment in `lib.rs`. Signatures mirror `wit/contract.wit`.
#![allow(dead_code)]

pub trait Guest {
    fn exercise_choice(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String>;
    fn signatories(t: String, ca: Vec<u8>) -> Vec<String>;
    fn observers(t: String, ca: Vec<u8>) -> Vec<String>;
    fn controllers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String>;
    fn choice_observers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String>;
    fn consuming(t: String, c: String) -> bool;
    fn precond(t: String, ca: Vec<u8>) -> Result<(), String>;
}

pub mod alt { pub mod contract { pub mod ledger {
    pub fn create(_code_ref: &str, _args: &[u8]) -> String { "cid:0".to_string() }
    pub fn fetch(_cid: &str) -> Result<Vec<u8>, String> { Err("no fetch".into()) }
    pub fn exercise(_cid: &str, _c: &str, _a: &[u8]) -> Result<Vec<u8>, String> { Err("no exercise".into()) }
    pub fn log(_msg: &str) {}
}}}

macro_rules! __stub_export { ($($t:tt)*) => {}; }
pub(crate) use __stub_export as export;
