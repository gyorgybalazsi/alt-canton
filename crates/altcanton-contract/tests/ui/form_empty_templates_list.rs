//! The invocation form: `templates:` needs at least one entry.
//!
//! A package with no template exports nothing a host can reach, so an empty list is always a
//! mistake. The macro answers with `compile_error!` rather than expanding an empty dispatch table.
//!
//! This case declares no template, and needs none: the arm expands to `compile_error!` alone.

altcanton_contract::guest! {
    templates: [],
    choices:   [],
}

fn main() {}
