//! `guest!` and `#[derive(Payload)]` expand at the author's crate root, so a name the author
//! defines there must not change what the expansion means. Every prelude name the expansion uses
//! is shadowed here; the expansion compiles because it names each one by its full path.

#![allow(dead_code, non_camel_case_types)]

altcanton_contract::module!("demo");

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

use altcanton_contract::{Choice, Ledger, Party, Template};

#[derive(altcanton_contract::Payload)]
pub struct Counter {
    pub owner: altcanton_contract::PartyId,
}
#[altcanton_contract::template]
impl Template for Counter {
    fn signatories(&self) -> alloc::vec::Vec<Party> {
        alloc::vec![self.owner.clone()]
    }
}

#[derive(altcanton_contract::Payload)]
pub struct Bump;
#[altcanton_contract::choice]
impl Choice for Bump {
    type Tpl = Counter;
    type Result = ();
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> alloc::vec::Vec<Party> {
        alloc::vec![t.owner.clone()]
    }
    fn exercise(self, _l: &dyn Ledger, _t: Counter)
        -> core::result::Result<(), alloc::string::String>
    {
        core::result::Result::Ok(())
    }
}

extern crate alloc;

altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Bump],
}

fn main() {}
