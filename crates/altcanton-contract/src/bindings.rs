//! See the module comment in `lib.rs`. Signatures mirror `wit/contract.wit`.
#![allow(dead_code)]

/// wit-bindgen aliases three types at the bindings root, so the `guest!` macro can
/// name them `crate::bindings::CodeRef`, `::Payload` and `::Value`. Mirror that.
/// `Node` and `Numeric` get no alias there, so they stay reachable only
/// through `alt::contract::ledger`.
pub type CodeRef = alt::contract::ledger::CodeRef;
pub type Payload = alt::contract::ledger::Payload;
pub type Value = alt::contract::ledger::Value;

pub trait Guest {
    fn exercise_choice(code: CodeRef, cid: String, ca: Payload, c: String, a: Payload) -> Result<Value, String>;
    fn signatories(code: CodeRef, ca: Payload) -> Result<Vec<String>, String>;
    fn observers(code: CodeRef, ca: Payload) -> Result<Vec<String>, String>;
    fn controllers(code: CodeRef, ca: Payload, c: String, a: Payload) -> Result<Vec<String>, String>;
    fn choice_observers(code: CodeRef, ca: Payload, c: String, a: Payload) -> Result<Vec<String>, String>;
    fn consuming(code: CodeRef, c: String) -> Result<bool, String>;
    fn precond(code: CodeRef, ca: Payload) -> Result<(), String>;
    fn agreement(code: CodeRef, ca: Payload) -> Result<Option<String>, String>;
    fn module() -> String;
    fn version() -> String;
    fn schema() -> Vec<u8>;
    fn instance_view(code: CodeRef, iface: CodeRef, ca: Payload) -> Result<Value, String>;
    fn instance_method(code: CodeRef, iface: CodeRef, m: String, ca: Payload, a: Value) -> Result<Value, String>;
    fn interface_consuming(iface: CodeRef, c: String) -> Result<bool, String>;
    fn interface_controllers(iface: CodeRef, h: u32, c: String, a: Value) -> Result<Vec<String>, String>;
    fn interface_choice_observers(iface: CodeRef, h: u32, c: String, a: Value) -> Result<Vec<String>, String>;
    fn interface_exercise(iface: CodeRef, cid: String, h: u32, c: String, a: Value) -> Result<Value, String>;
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
    pub fn fetch_interface(_cid: &str, _i: &CodeRef) -> Result<u32, String> { Err("no fetch".into()) }
    pub fn exercise_interface(_cid: &str, _i: &CodeRef, _c: &str, _a: &Value) -> Result<Value, String> { Err("no exercise".into()) }
    pub fn interface_view(_h: u32) -> Result<Value, String> { Err("no view".into()) }
    pub fn call_method(_h: u32, _m: &str, _a: &Value) -> Result<Value, String> { Err("no method".into()) }
    pub fn cast_interface(_h: u32, _to: &CodeRef) -> Result<Option<u32>, String> { Err("no cast".into()) }
}}}

macro_rules! __stub_export { ($($t:tt)*) => {}; }
pub(crate) use __stub_export as export;
