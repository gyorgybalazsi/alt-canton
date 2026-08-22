//! Guard 3: no two listed choices share a dispatch key.
//!
//! Both choices name `Counter` as their template and both derive the `NAME` `Bump`, so the two
//! carry one dispatch triple. Without the guard, one of them would answer for both.

altcanton_contract::module!("demo");

#[path = "support/bindings.rs"]
mod bindings;

use altcanton_contract::{Choice, Ledger, Party, Template};

#[derive(altcanton_contract::Payload)]
pub struct Counter {
    pub owner: altcanton_contract::PartyId,
}
#[altcanton_contract::template]
impl Template for Counter {
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

#[derive(altcanton_contract::Payload)]
pub struct Bump;
#[altcanton_contract::choice]
impl Choice for Bump {
    type Tpl = Counter;
    type Result = ();
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<Party> {
        vec![t.owner.clone()]
    }
    fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<(), String> {
        Ok(())
    }
}

pub mod inner {
    use super::Counter;
    use altcanton_contract::{Choice, Ledger, Party};

    #[derive(altcanton_contract::Payload)]
    pub struct Bump;
    #[altcanton_contract::choice]
    impl Choice for Bump {
        type Tpl = Counter;
        type Result = ();
        const CONSUMING: bool = true;
        fn controllers(&self, t: &Counter) -> Vec<Party> {
            vec![t.owner.clone()]
        }
        fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<(), String> {
            Ok(())
        }
    }
}

altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Bump, inner::Bump],
}

fn main() {}
