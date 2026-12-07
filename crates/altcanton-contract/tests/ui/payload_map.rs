//! A `HashMap` field cannot derive a payload.
//!
//! docs/contract-language.md lists a dynamic-key map as an *author convention*, not an enforced
//! rule: the old `fieldmap::lower` could not tell a map from a struct once both were JSON, so a
//! `HashMap<String, _>` field was silently accepted and quietly broke the "field names are
//! statically known from the type" assumption the rest of the scheme relies on. What used to be a
//! convention an author could
//! violate by accident is now a rejected type. A `BTreeMap` is a payload map; a `HashMap`'s
//! iteration order depends on a hash seed, so no `impl ToValue for HashMap<_, _>` exists.

use altcanton_contract::Payload;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct Bad { pub m: std::collections::HashMap<String, i64> }

fn main() {}
