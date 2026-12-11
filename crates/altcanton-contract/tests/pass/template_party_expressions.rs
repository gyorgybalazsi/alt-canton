//! A template's party clauses take any expression over its fields (the #372 design, E1, E2, E4):
//! bare fields, `this.field`, a conditional, references and arrays without clones, a mixed list
//! of a path and an expression, an `Option` built inline, and a field named `this`, which stays
//! reachable as `this.this`. `party_expressions.rs` runs the same shapes.

#![allow(dead_code)]

use altcanton_contract::prelude::*;

altcanton_contract::module!("t");

#[template(
    signatory(issuer, if co_signed { vec![this.issuer.clone(), owner.clone()] } else { vec![issuer.clone()] }),
    observer([&this.owner, &auditor], if co_signed { None } else { Some(owner.clone()) }),
    ensure(issuer != owner, "issuer and owner differ"),
)]
pub struct Bond { pub issuer: Party, pub owner: Party, pub auditor: Party, pub co_signed: bool }

#[template(signatory(this.this, if flag { &this.this } else { &this.this }), observer(this))]
pub struct Odd { pub this: Party, pub flag: bool }

fn main() {}
