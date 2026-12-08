//! A type alias cannot launder a banned type past the derive.
//!
//! `Money` is `f64` underneath, and the derive never sees that difference — it emits
//! `ToValue::to_value(&self.rate)` and lets rustc resolve the alias and check the bound. So the
//! reported error must name `f64`, the type the trait is actually missing for, not `Money`, the
//! name written in the struct. That is the whole reason this restriction lives in a trait bound
//! checked after macro expansion rather than a syntactic scan of the field's token stream inside
//! the derive: a scan would see the identifier `Money` and either miss the ban or have to resolve
//! aliases itself.

use altcanton_contract::Payload;

altcanton_contract::module!("t");

pub type Money = f64;

#[derive(Payload)]
pub struct Bad { pub rate: Money }

fn main() {}
