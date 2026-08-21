//! Contracts for the Layer 3 demo, where the question is who sees what.
//!
//! `Shared` has an observer distinct from its signatory, which is what makes two
//! participants hold different views of one ledger. The other example contracts
//! declare no observers, so every party is a signatory and there is nothing to
//! project. `Reveal` adds the second half: a choice observer witnesses an
//! exercise on a contract it is not a stakeholder of, and so learns of the
//! contract that exercise creates.

#[allow(warnings)]
mod bindings;

use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

// ---- the author's contracts ----

/// The owner signs it; the watcher only observes. A consuming exercise on it
/// informs both, so both see it archived.
#[derive(Serialize, Deserialize)]
pub struct Shared { pub owner: String, pub watcher: String, pub amount: i64 }
impl Template for Shared {
    const MODULE: &'static str = "disclosure";
    const NAME: &'static str = "Shared";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
    fn observers(&self) -> Vec<String> { vec![self.watcher.clone()] }
    fn precond(&self) -> Result<(), String> {
        if self.owner == self.watcher { Err("owner and watcher must differ".into()) } else { Ok(()) }
    }
}

/// The owner alone. Nobody else learns it exists.
#[derive(Serialize, Deserialize)]
pub struct Private { pub owner: String, pub amount: i64 }
impl Template for Private {
    const MODULE: &'static str = "disclosure";
    const NAME: &'static str = "Private";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}

/// What `Reveal` leaves behind. Its signatory is the owner, so a choice observer
/// of the `Reveal` holds it only by divulgence.
#[derive(Serialize, Deserialize)]
pub struct Revealed { pub owner: String, pub amount: i64 }
impl Template for Revealed {
    const MODULE: &'static str = "disclosure";
    const NAME: &'static str = "Revealed";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}

/// Ends a `Shared` contract. Consuming, so it informs the watcher as well as the
/// owner — that is what stops the two of them disagreeing about its state.
#[derive(Serialize, Deserialize)]
pub struct Archive;
impl Choice for Archive {
    type Tpl = Shared;
    const NAME: &'static str = "Archive";
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Shared) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: Shared) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
}

/// Consumes a `Private` contract and creates a `Revealed` one. `to` witnesses the
/// exercise as a choice observer without being a stakeholder of either contract.
#[derive(Serialize, Deserialize)]
pub struct Reveal { pub to: String }
impl Choice for Reveal {
    type Tpl = Private;
    const NAME: &'static str = "Reveal";
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Private) -> Vec<String> { vec![t.owner.clone()] }
    fn choice_observers(&self, _t: &Private) -> Vec<String> { vec![self.to.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Private) -> Result<Vec<u8>, String> {
        Ok(ac::create(l, &Revealed { owner: t.owner, amount: t.amount }).into_bytes())
    }
}

altcanton_contract::guest! {
    templates: [Shared, Private, Revealed],
    choices:   [Archive, Reveal],
}
