//! `f64` cannot be a payload field.
//!
//! Daml has no float, so neither does `Value`, and no `impl ToValue for f64` exists: the ban is
//! enforced by the type system
//! rather than by an author remembering the "no floats" convention. Before this derive, a float
//! field lowered to JSON `null` on `f64::NAN` and reached the *defining* package's `precond` as a
//! decode failure blamed on the wrong package (docs/contract-language.md's "No floats" rule, and
//! `LoweringError::Float`). This is the same ban, moved from a runtime rejection to a compile
//! error the derive cannot let through.

use altcanton_contract::Payload;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct Bad { pub rate: f64 }

fn main() {}
