//! A derived struct cannot be nested inside another payload as a field.
//!
//! `#[derive(DerivePayload)]` gives `Inner` `ToPayload` and `ChoiceResult`, not `PayloadField`,
//! `PayloadInner`, or `PayloadScalar` — those three stay sealed to the handful of leaf types this
//! crate implements them for, and the derive adds no impl of any of them. So `Inner` composes
//! only at the top level, as a template's own fields or a choice's own result, never as one field
//! nested inside a larger payload. Without this ban, "shape is records, lists, scalars, and
//! optionals only" (docs/contract-language.md) would gain an exception the traits do not actually
//! support: a nested record lowers to dotted paths in the old JSON scheme, and the typed payload
//! has no equivalent path-composition step to fall back on.

use altcanton_contract::DerivePayload;

#[derive(DerivePayload)]
pub struct Inner { pub a: i64 }

#[derive(DerivePayload)]
pub struct Bad { pub inner: Inner }

fn main() {}
