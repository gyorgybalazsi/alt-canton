//! The struct form: a template must name its signatories.
//!
//! A contract nobody signs binds nobody, and the interpreter refuses its create at run time. The
//! attribute refuses it first, so the mistake never reaches a ledger.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(observer(owner))]
pub struct Unsigned { pub owner: Party }

fn main() {}
