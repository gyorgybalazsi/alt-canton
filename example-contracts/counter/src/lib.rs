#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;

#[allow(warnings)]
mod bindings;

use altcanton_contract::{self as ac, Choice, ContractId, Ledger, Party, Payload, Template};

altcanton_contract::module!("counter");

// ---- the author's contract ----
#[derive(Payload)]
pub struct Counter { pub owner: Party, pub count: i64 }
#[altcanton_contract::template]
impl Template for Counter {
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    fn precond(&self) -> Result<(), String> { if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) } }
}
#[derive(Payload)]
pub struct Increment;
#[altcanton_contract::choice]
impl Choice for Increment {
    type Tpl = Counter;
    type Result = ContractId;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<ContractId, String> {
        let next = Counter { owner: t.owner, count: t.count + 1 };
        Ok(ContractId(ac::create(l, &next)))
    }
}

/// `other` is a contract id, and the type now says so. A `Party` here would compile
/// before this change.
#[derive(Payload)]
pub struct IncrementOther { pub other: ContractId }
#[altcanton_contract::choice]
impl Choice for IncrementOther {
    type Tpl = Counter;
    type Result = ContractId;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Counter) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, _t: Counter) -> Result<ContractId, String> {
        ac::exercise(l, &self.other.0, &Increment)    // nested exercise; result threaded back
    }
}

#[derive(Payload)]
pub struct Recur;
#[altcanton_contract::choice]
impl Choice for Recur {
    type Tpl = Counter;
    type Result = ContractId;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Counter) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<ContractId, String> {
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
