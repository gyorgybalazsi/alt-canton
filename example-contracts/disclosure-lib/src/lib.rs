//! The `disclosure` package's templates, in a plain library crate.
//!
//! Contracts for the Layer 3 demo, where the question is who sees what. `Shared` has an observer
//! distinct from its signatory, which is what makes two participants hold different views of one
//! ledger. The other example contracts declare no observers, so every party is a signatory and
//! there is nothing to project. `Reveal` adds the second half: a choice observer witnesses an
//! exercise on a contract it is not a stakeholder of, and so learns of the contract that exercise
//! creates.
//!
//! **The templates live here so a submitter can name them.** `demo_network.rs` builds the demo's
//! commands with `altcanton_contract::create_args` and `exercise_args`, which take the template and
//! choice *types*. A client can only name a type that lives in a plain library crate: a guest
//! declaring `crate-type = ["cdylib", "rlib"]` does produce an rlib, and a second crate depending
//! on it fails at link with fourteen duplicate WIT export symbols. See the cross-package design
//! spec §3.1, and `docs/contract-language.md` under "Importing another package".
//!
//! `module!` places the constant at *this* crate's root, and `#[template]` reads it here. So
//! `Shared::MODULE` is `"disclosure"` whichever crate imports the type, which is exactly what an
//! import needs.

#![cfg_attr(not(test), no_std)]

use altcanton_contract::prelude::*;

use altcanton_contract::{self as ac, Choice, ContractId, Ledger, Party, Payload, Template};

altcanton_contract::module!("disclosure");

/// The owner signs it; the watcher only observes. A consuming exercise on it
/// informs both, so both see it archived.
#[derive(Payload)]
pub struct Shared { pub owner: Party, pub watcher: Party, pub amount: i64 }
#[altcanton_contract::template]
impl Template for Shared {
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    fn observers(&self) -> Vec<Party> { vec![self.watcher.clone()] }
    fn precond(&self) -> Result<(), String> {
        if self.owner == self.watcher { Err("owner and watcher must differ".into()) } else { Ok(()) }
    }
}

/// The owner alone. Nobody else learns it exists.
#[derive(Payload)]
pub struct Private { pub owner: Party, pub amount: i64 }
#[altcanton_contract::template]
impl Template for Private {
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
}

/// What `Reveal` leaves behind. Its signatory is the owner, so a choice observer
/// of the `Reveal` holds it only by divulgence.
#[derive(Payload)]
pub struct Revealed { pub owner: Party, pub amount: i64 }
#[altcanton_contract::template]
impl Template for Revealed {
    fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
}

/// Ends a `Shared` contract. Consuming, so it informs the watcher as well as the
/// owner — that is what stops the two of them disagreeing about its state.
#[derive(Payload)]
pub struct Archive;
#[altcanton_contract::choice]
impl Choice for Archive {
    type Tpl = Shared;
    type Result = ();
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Shared) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: Shared) -> Result<(), String> { Ok(()) }
}

/// Consumes a `Private` contract and creates a `Revealed` one. `to` witnesses the
/// exercise as a choice observer without being a stakeholder of either contract.
#[derive(Payload)]
pub struct Reveal { pub to: Party }
#[altcanton_contract::choice]
impl Choice for Reveal {
    type Tpl = Private;
    type Result = ContractId;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Private) -> Vec<Party> { vec![t.owner.clone()] }
    fn choice_observers(&self, _t: &Private) -> Vec<Party> { vec![self.to.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Private) -> Result<ContractId, String> {
        Ok(ContractId(ac::create(l, &Revealed { owner: t.owner, amount: t.amount })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for, written down as a fact. The module comes
    /// from this crate's `module!`, not from whichever crate lists the type. `Revealed` is the one
    /// whose name reaches the wire through `ac::create`, so a rename there shows up as a differing
    /// contract id rather than as a failed dispatch.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Shared::MODULE, Shared::NAME), ("disclosure", "Shared"));
        assert_eq!((Private::MODULE, Private::NAME), ("disclosure", "Private"));
        assert_eq!((Revealed::MODULE, Revealed::NAME), ("disclosure", "Revealed"));
        assert_eq!(<Archive as Choice>::NAME, "Archive");
        assert_eq!(<Reveal as Choice>::NAME, "Reveal");
    }
}
