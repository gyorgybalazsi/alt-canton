//! `f64` cannot be a payload field.
//!
//! `Scalar` has no float variant — `Boolean`, `Num(i64)`, `Text`, and `Timestamp` are the whole
//! set — so no `impl PayloadScalar for f64` exists, and the ban is enforced by the type system
//! rather than by an author remembering the "no floats" convention. Before this derive, a float
//! field lowered to JSON `null` on `f64::NAN` and reached the *defining* package's `precond` as a
//! decode failure blamed on the wrong package (docs/contract-language.md's "No floats" rule, and
//! `LoweringError::Float`). This is the same ban, moved from a runtime rejection to a compile
//! error the derive cannot let through.

use altcanton_contract::DerivePayload;

#[derive(DerivePayload)]
pub struct Bad { pub rate: f64 }

fn main() {}
