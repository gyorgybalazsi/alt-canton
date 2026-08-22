//! Guard 4, on the program a key comparison would accept.
//!
//! `Counter` and `twin::Counter` are different Rust types carrying the same `MODULE` and the same
//! `NAME`. `#[template]` derives `MODULE` from the crate root and `NAME` from the identifier, so
//! two modules of one crate reach the same dispatch key without trying.
//!
//! `Bump` names the twin as its template, and only the original is listed. A `const` check that
//! `(Tpl::MODULE, Tpl::NAME)` appears in `TPL_KEYS` finds the key once and passes. The per-template
//! exports would then answer as `Counter` while `exercise_choice` decoded `twin::Counter`.
//!
//! Guard 4 checks type identity, so it rejects. This case is what justifies keeping it a type
//! check rather than a key comparison. See the design spec §4.1.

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

pub mod twin {
    use altcanton_contract::{Party, Template};
    use serde::{Deserialize, Serialize};

    /// Same `MODULE`, same `NAME`, different Rust type.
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
pub struct Bump;
#[altcanton_contract::choice]
impl Choice for Bump {
    type Tpl = twin::Counter;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &twin::Counter) -> Vec<Party> {
        vec![t.owner.clone()]
    }
    fn exercise(self, _l: &dyn Ledger, _t: twin::Counter) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }
}

altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Bump],
}

fn main() {}
