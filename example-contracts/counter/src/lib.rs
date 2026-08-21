#[allow(warnings)]
mod bindings;

use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

altcanton_contract::module!("counter");

// ---- the author's contract ----
#[derive(Serialize, Deserialize)]
pub struct Counter { pub owner: String, pub count: i64 }
#[altcanton_contract::template]
impl Template for Counter {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
    fn precond(&self) -> Result<(), String> { if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) } }
}
#[derive(Serialize, Deserialize)]
pub struct Increment;
#[altcanton_contract::choice]
impl Choice for Increment {
    type Tpl = Counter;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<Vec<u8>, String> {
        let next = Counter { owner: t.owner, count: t.count + 1 };
        Ok(ac::create(l, &next).into_bytes())
    }
}

#[derive(Serialize, Deserialize)]
pub struct IncrementOther { pub other: String }
#[altcanton_contract::choice]
impl Choice for IncrementOther {
    type Tpl = Counter;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, _t: Counter) -> Result<Vec<u8>, String> {
        ac::exercise(l, &self.other, &Increment)      // nested exercise; result threaded back
    }
}

#[derive(Serialize, Deserialize)]
pub struct Recur;
#[altcanton_contract::choice]
impl Choice for Recur {
    type Tpl = Counter;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for, written down as a fact.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Counter::MODULE, Counter::NAME), ("counter", "Counter"));
        assert_eq!(<Increment as Choice>::NAME, "Increment");
        assert_eq!(<IncrementOther as Choice>::NAME, "IncrementOther");
        assert_eq!(<Recur as Choice>::NAME, "Recur");
    }
}
