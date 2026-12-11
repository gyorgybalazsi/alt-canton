//! `self` is refused inside a template's party *expression* too, not only as a path's root (the
//! #372 design, Q6). The refusal runs before `this` is rewritten to `self`, so it never catches
//! `this.owner`; `tests/pass/template_party_expressions.rs` pins that side.

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(signatory(if co_signed { vec![issuer.clone(), self.owner.clone()] } else { vec![issuer.clone()] }))]
pub struct Selfish { pub issuer: Party, pub owner: Party, pub co_signed: bool }

fn main() {}
