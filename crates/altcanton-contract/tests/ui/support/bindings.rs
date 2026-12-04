//! The `bindings` module every ui case needs, shared by all of them.
//!
//! `guest!` expands `impl crate::bindings::Guest for Component` and
//! `crate::bindings::export!(..)`. A trybuild case is compiled as its own crate, so `crate::` there
//! is the case, not `altcanton-contract`. Without this module every case reports an unresolved
//! module beside the guard failure, and the `.stderr` files stop being readable evidence.
//!
//! It cannot import `crates/altcanton-contract/src/bindings.rs`: `lib.rs` gates that behind
//! `#[cfg(test)]`, so it does not exist in a normal build.
//!
//! One file feeds every case through `#[path]`, so each case crate still compiles its own module.
//! trybuild's idiom is a self-contained case file, and this deviates from it on purpose: these
//! lines mirror `crates/altcanton-execution/wit/contract.wit`, and four copies would drift. A
//! missing `Guest` method makes every case fail with `E0407` instead of its guard.
#![allow(dead_code)]

pub type CodeRef = alt::contract::ledger::CodeRef;
pub type Payload = alt::contract::ledger::Payload;
pub type Value = alt::contract::ledger::Value;

pub trait Guest {
    fn exercise_choice(code: CodeRef, ca: Payload, c: String, a: Payload) -> Result<Value, String>;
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
    pub struct Numeric { pub hi: i64, pub lo: u64, pub scale: u8 }
    #[derive(Clone, Debug)]
    pub enum Node {
        Unit, Boolean(bool), Int64(i64), Numeric(Numeric), Text(String), Timestamp(i64), Date(i32),
        Party(String), ContractId(String), List(Vec<u32>), Optional(Option<u32>),
        TextMap(Vec<(String, u32)>), GenMap(Vec<(u32, u32)>), Record(Vec<(String, u32)>),
        Variant((String, u32)), Enum(String),
    }
    #[derive(Clone, Debug)]
    pub struct Value { pub nodes: Vec<Node> }
    #[derive(Clone, Debug)]
    pub struct Payload { pub code: CodeRef, pub choice: Option<String>, pub args: Value }

    pub fn create(_args: &Payload) -> String { "cid:0".to_string() }
    pub fn fetch(_cid: &str) -> Result<Payload, String> { Err("no fetch".into()) }
    pub fn exercise(_cid: &str, _c: &str, _a: &Payload) -> Result<Value, String> { Err("no exercise".into()) }
    pub fn log(_msg: &str) {}
    pub fn abort(_msg: &str) {}
    pub fn ledger_time() -> i64 { 0 }
    pub fn ledger_time_before(_t: i64) -> bool { false }
}}}

macro_rules! __stub_export { ($($t:tt)*) => {}; }
pub(crate) use __stub_export as export;
