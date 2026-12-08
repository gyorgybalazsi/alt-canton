//! `guest!` needs `module!`, and this pins the error an author actually sees.
//!
//! Guard 1 compares every listed template against `crate::__ALTCANTON_MODULE`, so the declaration
//! became a hard requirement of invoking `guest!` — including in a crate that defines no template of
//! its own and lists only a library crate's. `example-contracts/token` is that crate.
//!
//! Three places quote the resulting message. Nothing pinned it, which made it the one rejection
//! `guest!` produces without a case. A refactor that resolved the module name differently, or a
//! rustc wording change, would have invalidated all three with the suite green.
//!
//! `Counter`'s `Template` impl is hand-written on purpose. `#[template]` reads the same constant, so
//! deriving it here would report the same error twice and this case would stop being about `guest!`.
//! Its payload impls are hand-written for the same reason, since `#[derive(Payload)]` reads the
//! constant too, for the schema (the smart contract upgrading design, U2). `guest!` itself names
//! the module and the version, so the case pins both errors.
//!
//! Found by review round 11 of PR #35.

use altcanton_contract::schema::{SchemaBuilder, Ty, TyDef};
use altcanton_contract::{FromValue, MapKey, Party, PayloadRecord, PayloadType, Template, ToValue, Value};
use std::collections::BTreeMap;

pub struct Counter {
    pub owner: altcanton_contract::PartyId,
}
impl ToValue for Counter {
    fn to_value(&self) -> Value { Value::Record(self.to_fields()) }
}
impl FromValue for Counter {
    fn from_value(v: Value) -> Result<Self, String> {
        Self::from_fields(altcanton_contract::payload::record_fields(v)?)
    }
}
impl PayloadRecord for Counter {
    fn to_fields(&self) -> BTreeMap<String, Value> {
        BTreeMap::from([("owner".to_string(), self.owner.to_value())])
    }
    fn from_fields(mut m: BTreeMap<String, Value>) -> Result<Self, String> {
        let owner = altcanton_contract::payload::take_field(&mut m, "owner")?;
        altcanton_contract::payload::no_unknown_field(&m)?;
        Ok(Counter { owner })
    }
}
impl MapKey for Counter {}
impl PayloadType for Counter {
    fn describe(b: &mut SchemaBuilder) -> Ty {
        b.named::<Self>("demo", "0.0.0", "Counter", |_| TyDef::Record(vec![("owner".into(), Ty::Party)]))
    }
}
impl Template for Counter {
    const MODULE: &'static str = "demo";
    const NAME: &'static str = "Counter";
    fn signatories(&self) -> Vec<Party> {
        vec![self.owner.clone()]
    }
}

altcanton_contract::guest! {
    templates: [Counter],
    choices:   [],
}

fn main() {}
