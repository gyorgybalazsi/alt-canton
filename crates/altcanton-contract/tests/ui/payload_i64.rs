//! `i64` cannot be a payload field: a ledger integer is `Int`.
//!
//! `i64` arithmetic fails on overflow only when the guest is built with `overflow-checks`, and
//! nothing in the compiled component says whether it was. `Int`'s operators check in this crate's
//! own code, so they fail whatever the build. Accepting `i64` here would keep silent wrapping one
//! keystroke away, so the derive refuses it and the note names `Int`.

use altcanton_contract::Payload;

altcanton_contract::module!("t");

#[derive(Payload)]
pub struct Bad { pub count: i64 }

fn main() {}
