//! The invocation form: `choices:` is required, even when it is empty.
//!
//! Omitting the list and declaring no choice look identical at the call site, and they are not the
//! same claim. The macro makes the author write `choices: []` to say "this package declares none",
//! so a forgotten list cannot pass as a deliberate one.
//!
//! Like the empty-templates case, this needs no stand-in `bindings` module. The arm expands to
//! `compile_error!` alone.

altcanton_contract::guest! {
    templates: [Counter],
}

fn main() {}
