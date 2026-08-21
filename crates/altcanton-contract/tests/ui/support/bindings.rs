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
//! twenty-five lines mirror `crates/altcanton-execution/wit/contract.wit`, and four copies would
//! drift. A missing `Guest` method makes every case fail with `E0407` instead of its guard.
#![allow(dead_code)]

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
    #[derive(Clone, Debug)]
    pub struct CodeRef { pub module: String, pub name: String }
    pub fn create(_code: &CodeRef, _args: &[u8]) -> String { String::new() }
    pub fn fetch(_cid: &str) -> Result<Vec<u8>, String> { Err(String::new()) }
    pub fn exercise(_cid: &str, _c: &str, _a: &[u8]) -> Result<Vec<u8>, String> { Err(String::new()) }
    pub fn log(_msg: &str) {}
}}}

macro_rules! __stub_export { ($($t:tt)*) => {}; }
pub(crate) use __stub_export as export;
