//! The author surface's struct form, under the same shadowing as `shadowed_prelude.rs`.
//! `#[template(..)]` writes the whole `Template` impl and `#[choice(..)]` infers `Tpl`, `Result`,
//! `CONSUMING` and the party lists, so every name that generated code uses has to be a full path
//! too: `ensure(..)`'s `Err`, `agreement(..)`'s `String`, the party lists' `Vec`.

#![allow(dead_code, non_camel_case_types)]

#[path = "../ui/support/bindings.rs"]
mod bindings;

type Result<T> = core::option::Option<T>;
struct Ok;
struct Err;
struct Some;
struct None;
struct Option;
struct String;
struct Vec;

use altcanton_contract::{choice, template, Choice, Int, Ledger, Party, Update};

#[template(signatory(owner), observer(watchers), ensure(count >= 0, "count must be >= 0"),
           agreement(alloc::format!("{} counts", owner.0)))]
pub struct Counter {
    pub owner: Party,
    pub watchers: alloc::vec::Vec<Party>,
    pub count: Int,
}

#[derive(altcanton_contract::Payload)]
pub struct Bump { pub by: Party }
#[choice(nonconsuming, controller(owner), observer(self.by))]
impl Choice for Bump {
    fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Update<()> {
        core::result::Result::Ok(())
    }
}

extern crate alloc;

altcanton_contract::guest! {
    module:    "demo",
    templates: [Counter],
    choices:   [Bump],
}

fn main() {}
