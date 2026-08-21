//! Guard 2: no two listed templates share a dispatch key.
//!
//! `#[template]` derives `NAME` from the type's identifier and `MODULE` from the crate root, so a
//! twin in a nested module carries the same key as the one beside it. The two are different Rust
//! types, which is exactly the program a key comparison alone would wave through.

altcanton_contract::module!("demo");

#[path = "support/bindings.rs"]
mod bindings;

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

altcanton_contract::guest! {
    templates: [Counter, inner::Counter],
    choices:   [],
}

fn main() {}
