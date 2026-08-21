#[allow(warnings)]
mod bindings;

use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

// ---- the author's contract ----
#[derive(Serialize, Deserialize)]
pub struct Counter { pub owner: String, pub count: i64 }
impl Template for Counter {
    const MODULE: &'static str = "counter";
    const NAME: &'static str = "Counter";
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

#[derive(Serialize, Deserialize)]
pub struct IncrementOther { pub other: String }
impl Choice for IncrementOther {
    type Tpl = Counter;
    const NAME: &'static str = "IncrementOther";
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, _t: Counter) -> Result<Vec<u8>, String> {
        ac::exercise(l, &self.other, &Increment)      // nested exercise; result threaded back
    }
}

#[derive(Serialize, Deserialize)]
pub struct Recur;
impl Choice for Recur {
    type Tpl = Counter;
    const NAME: &'static str = "Recur";
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<Vec<u8>, String> {
        let child = ac::create(l, &Counter { owner: t.owner, count: t.count });
        ac::exercise(l, &child, &Recur)               // unbounded recursion
    }
}

altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Increment, IncrementOther, Recur],
}
