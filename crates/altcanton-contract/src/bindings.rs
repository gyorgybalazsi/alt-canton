//! See the module comment in `lib.rs`. Signatures mirror `wit/contract.wit`.
#![allow(dead_code)]

/// wit-bindgen aliases three types at the bindings root, so the `guest!` macro can
/// name them `crate::bindings::CodeRef`, `::Payload` and `::Leaf`. Mirror that.
/// `Scalar` and `ScalarLeaf` get no alias there, so they stay reachable only
/// through `alt::contract::ledger`.
pub type CodeRef = alt::contract::ledger::CodeRef;
pub type Payload = alt::contract::ledger::Payload;
pub type Leaf = alt::contract::ledger::Leaf;

pub trait Guest {
    fn exercise_choice(code: CodeRef, ca: Payload, c: String, a: Payload) -> Result<Vec<Leaf>, String>;
    fn signatories(code: CodeRef, ca: Payload) -> Result<Vec<String>, String>;
    fn observers(code: CodeRef, ca: Payload) -> Result<Vec<String>, String>;
    fn controllers(code: CodeRef, ca: Payload, c: String, a: Payload) -> Result<Vec<String>, String>;
    fn choice_observers(code: CodeRef, ca: Payload, c: String, a: Payload) -> Result<Vec<String>, String>;
    fn consuming(code: CodeRef, c: String) -> Result<bool, String>;
    fn precond(code: CodeRef, ca: Payload) -> Result<(), String>;
    fn agreement(code: CodeRef, ca: Payload) -> Result<Option<String>, String>;
    fn module() -> String;
}

pub mod alt { pub mod contract { pub mod ledger {
    // wit-bindgen derives `Clone` and hand-writes `Debug`, and derives nothing
    // else. Offering more here would let this crate compile something no guest
    // can, and only `just build-contracts` would notice.
    #[derive(Clone, Debug)]
    pub struct CodeRef { pub module: String, pub name: String }
    #[derive(Clone, Debug)]
    pub enum ScalarLeaf { Boolean(bool), Num(i64), Text(String), Timestamp(i64) }
    #[derive(Clone, Debug)]
    pub enum Scalar { Boolean(bool), Num(i64), Text(String), Items(Vec<ScalarLeaf>), Timestamp(i64) }
    #[derive(Clone, Debug)]
    pub struct Leaf { pub path: String, pub val: Scalar }
    #[derive(Clone, Debug)]
    pub struct Payload { pub code: CodeRef, pub choice: Option<String>, pub leaves: Vec<Leaf> }

    pub fn create(_args: &Payload) -> String { "cid:0".to_string() }
    pub fn fetch(_cid: &str) -> Result<Payload, String> { Err("no fetch".into()) }
    pub fn exercise(_cid: &str, _c: &str, _a: &Payload) -> Result<Vec<Leaf>, String> { Err("no exercise".into()) }
    pub fn log(_msg: &str) {}
    pub fn abort(_msg: &str) {}
    pub fn ledger_time() -> i64 { 0 }
    pub fn ledger_time_before(_t: i64) -> bool { false }
}}}

macro_rules! __stub_export { ($($t:tt)*) => {}; }
pub(crate) use __stub_export as export;
