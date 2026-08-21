#[allow(warnings)]
mod bindings;
use bindings::Guest;
use bindings::alt::contract::ledger as imports;
use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Ticker { pub owner: String, pub seq: i64 }
impl Template for Ticker {
    const MODULE: &'static str = "probes";
    const NAME: &'static str = "Ticker";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
/// A template whose signatories export computes nothing. The host MUST reject
/// a create of it: an unwitnessed contract would vanish from every projection.
#[derive(Serialize, Deserialize)]
pub struct Silent { pub owner: String }
impl Template for Silent {
    const MODULE: &'static str = "probes";
    const NAME: &'static str = "Silent";
    fn signatories(&self) -> Vec<String> { Vec::new() }
}

#[derive(Serialize, Deserialize)]
pub struct Tick;
static mut SEQ: i64 = 0;
impl Choice for Tick {
    type Tpl = Ticker;
    const NAME: &'static str = "Tick";
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Ticker) -> Result<Vec<u8>, String> {
        let n = unsafe { SEQ += 1; SEQ };                        // mutable global; Task 10 asserts no leak across calls
        Ok(ac::create(l, &Ticker { owner: t.owner, seq: n }).into_bytes())
    }
}

/// A choice wired into exercise_choice but NOT into the controllers export, so
/// that export falls through to vec![]. This is the hand-written dispatch
/// omission from #18. The host MUST reject the exercise.
#[derive(Serialize, Deserialize)]
pub struct Mute;
impl Choice for Mute {
    type Tpl = Ticker;
    const NAME: &'static str = "Mute";
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Ticker) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: Ticker) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
}

struct HostLedger;
impl Ledger for HostLedger {
    // No macro generates this one, so it builds the WIT record by hand.
    fn create(&self, module: &str, name: &str, args: &[u8]) -> String {
        imports::create(&bindings::CodeRef { module: module.to_string(), name: name.to_string() }, args)
    }
    fn fetch(&self, cid: &str) -> Result<Vec<u8>, String> { imports::fetch(cid) }
    fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String> { imports::exercise(cid, choice, arg) }
    fn log(&self, msg: &str) { imports::log(msg) }
}

struct Component;
impl Guest for Component {
    fn exercise_choice(code: bindings::CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String> {
        match (code.module.as_str(), code.name.as_str(), c.as_str()) {
            ("probes", "Ticker", "Tick") => ac::run_choice::<Tick>(&HostLedger, &ca, &a),
            ("probes", "Ticker", "Mute") => ac::run_choice::<Mute>(&HostLedger, &ca, &a),
            _ => Err(format!("no choice {c} on {}#{}", code.module, code.name)),
        }
    }
    fn signatories(code: bindings::CodeRef, ca: Vec<u8>) -> Vec<String> {
        match (code.module.as_str(), code.name.as_str()) {
            ("probes", "Ticker") => ac::tpl_signatories::<Ticker>(&ca),
            ("probes", "Silent") => ac::tpl_signatories::<Silent>(&ca),
            // Adversarial: bypass the trait and cause a ledger effect from a pure export. The host MUST trap this.
            // The module stays `probes`, because purity.rs reaches this arm as
            // `probes#Naughty` and the trap must fire before any registry lookup.
            ("probes", "Naughty") => {
                let _ = imports::create(
                    &bindings::CodeRef { module: "probes".into(), name: "Naughty".into() }, &ca);
                vec!["alice".into()]
            }
            _ => vec![],
        }
    }
    // Deliberate, in the same way as the missing `Mute` row noted just below: this export
    // ignores its template argument entirely. It is currently harmless only because `Ticker`
    // and `Silent` declare no observer. Adding an observer to either without wiring this
    // export would hide it from every projection.
    fn observers(_code: bindings::CodeRef, _ca: Vec<u8>) -> Vec<String> { vec![] }
    // `Mute` deliberately has no arm here: this export falls through to vec![]
    // for it, even though exercise_choice and consuming both know it. See `Mute`.
    fn controllers(code: bindings::CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> {
        match (code.module.as_str(), code.name.as_str(), c.as_str()) {
            ("probes", "Ticker", "Tick") => ac::choice_controllers::<Tick>(&ca, &a),
            _ => vec![],
        }
    }
    fn choice_observers(_code: bindings::CodeRef, _ca: Vec<u8>, _c: String, _a: Vec<u8>) -> Vec<String> { vec![] }
    fn consuming(code: bindings::CodeRef, c: String) -> bool {
        match (code.module.as_str(), code.name.as_str(), c.as_str()) {
            ("probes", "Ticker", "Tick") => ac::choice_consuming::<Tick>(),
            ("probes", "Ticker", "Mute") => ac::choice_consuming::<Mute>(),
            _ => false,
        }
    }
    fn precond(code: bindings::CodeRef, ca: Vec<u8>) -> Result<(), String> {
        match (code.module.as_str(), code.name.as_str()) {
            ("probes", "Ticker") => ac::tpl_precond::<Ticker>(&ca),
            ("probes", "Silent") => ac::tpl_precond::<Silent>(&ca),
            _ => Ok(()),
        }
    }
}
bindings::export!(Component with_types_in bindings);
