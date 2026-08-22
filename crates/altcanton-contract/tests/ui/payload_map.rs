//! A `HashMap` field cannot derive a payload.
//!
//! docs/contract-language.md lists a dynamic-key map as an *author convention*, not an enforced
//! rule: the old `fieldmap::lower` could not tell a map from a struct once both were JSON, so a
//! `HashMap<String, _>` field was silently accepted and quietly broke the "field names are
//! statically known from the type" assumption the rest of the scheme relies on. No
//! `impl PayloadField for HashMap<_, _>` exists, so what used to be a convention an author could
//! violate by accident is now a rejected type.

use altcanton_contract::DerivePayload;

#[derive(DerivePayload)]
pub struct Bad { pub m: std::collections::HashMap<String, i64> }

fn main() {}
