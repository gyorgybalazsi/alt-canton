//! See the module comment in `lib.rs`. Signatures mirror `wit/contract.wit`.
#![allow(dead_code)]

/// wit-bindgen aliases the record at the bindings root, so the `guest!` macro
/// can name it `crate::bindings::CodeRef`. Mirror that.
pub type CodeRef = alt::contract::ledger::CodeRef;

pub trait Guest {
    fn exercise_choice(code: CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String>;
    fn signatories(code: CodeRef, ca: Vec<u8>) -> Result<Vec<String>, String>;
    fn observers(code: CodeRef, ca: Vec<u8>) -> Result<Vec<String>, String>;
    fn controllers(code: CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<String>, String>;
    fn choice_observers(code: CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<String>, String>;
    fn consuming(code: CodeRef, c: String) -> Result<bool, String>;
    fn precond(code: CodeRef, ca: Vec<u8>) -> Result<(), String>;
}

pub mod alt { pub mod contract { pub mod ledger {
    // wit-bindgen derives `Clone` and hand-writes `Debug`, and derives nothing
    // else. Offering more here would let this crate compile something no guest
    // can, and only `just build-contracts` would notice.
    #[derive(Clone, Debug)]
    pub struct CodeRef { pub module: String, pub name: String }
    pub fn create(_code: &CodeRef, _args: &[u8]) -> String { "cid:0".to_string() }
    pub fn fetch(_cid: &str) -> Result<Vec<u8>, String> { Err("no fetch".into()) }
    pub fn exercise(_cid: &str, _c: &str, _a: &[u8]) -> Result<Vec<u8>, String> { Err("no exercise".into()) }
    pub fn log(_msg: &str) {}
}}}

macro_rules! __stub_export { ($($t:tt)*) => {}; }
pub(crate) use __stub_export as export;
