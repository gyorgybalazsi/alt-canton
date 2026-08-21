//! Guard 3: no two listed choices share a dispatch key.
//!
//! Both choices name `Counter` as their template and both derive the `NAME` `Bump`, so the two
//! carry one dispatch triple. Without the guard, one of them would answer for both.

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

#[derive(Serialize, Deserialize)]
pub struct Bump;
#[altcanton_contract::choice]
impl Choice for Bump {
    type Tpl = Counter;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<Party> {
        vec![t.owner.clone()]
    }
    fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }
}

pub mod inner {
    use super::Counter;
    use altcanton_contract::{Choice, Ledger, Party};
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    pub struct Bump;
    #[altcanton_contract::choice]
    impl Choice for Bump {
        type Tpl = Counter;
        const CONSUMING: bool = true;
        fn controllers(&self, t: &Counter) -> Vec<Party> {
            vec![t.owner.clone()]
        }
        fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<Vec<u8>, String> {
            Ok(Vec::new())
        }
    }
}

altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Bump, inner::Bump],
}

fn main() {}
