//! A template listed twice, with a choice on it, must be guard 2's error and not guard 1b's.
//!
//! Guard 1b asks whether a listed choice's template has a row in `templates:`. Guard 2 asks whether
//! any template has more than one. They run in that order, so guard 1b sees a duplicated template
//! before guard 2 does.
//!
//! Its first version asked for exactly one row. A template listed twice then failed *there*, and the
//! message told the author to add a row they already had — twice. Guard 1b now asks for at least
//! one, because uniqueness is guard 2's question and guard 2 answers it correctly.
//!
//! Found by review round 10 of PR #35.

altcanton_contract::module!("demo");

#[path = "support/bindings.rs"]
mod bindings;

use altcanton_contract::{Choice, Ledger, Party, Template};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Counter {
    pub owner: String,
}
#[altcanton_contract::template]
impl Template for Counter {
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

pub mod inner {
    use altcanton_contract::{Party, Template};
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    pub struct Counter {
        pub owner: String,
    }
    #[altcanton_contract::template]
    impl Template for Counter {
        fn signatories(&self) -> Vec<Party> {
            vec![self.owner.clone()]
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Tick;
#[altcanton_contract::choice]
impl Choice for Tick {
    type Tpl = Counter;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Counter) -> Vec<Party> {
        vec![t.owner.clone()]
    }
    fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }
}

altcanton_contract::guest! {
    templates: [Counter, inner::Counter],
    choices:   [Tick],
}

fn main() {}
