//! Every program `guest!` rejects is a test, and every rejection's wording is pinned.
//!
//! A rejection is a compile failure, so no ordinary test can reach one. Before this, every guard
//! could be deleted and the suite stayed green. Guard 4 matters most: the per-template exports
//! dropped their union with `Choice::Tpl` **because** that guard replaced it, so deleting it
//! re-opens the hole the union used to cover. See issue #23.
//!
//! Eight cases, in two families. `guard*` covers the four dispatch-table guards, three of which are
//! `const`-evaluated assertions and one of which is the `ListedIn` trait bound. Guard 4 gets three
//! cases: an unlisted template, a twin type carrying a listed template's `MODULE` and `NAME`, and a
//! choice on another package's template. The twin is the program a key comparison would accept, so
//! it is the case that justifies guard 4's mechanism. `form*` covers the two `compile_error!` arms
//! that reject a malformed invocation.
//!
//! Each case's expected output lives beside it in `tests/ui/<case>.stderr`. Regenerate with
//! `TRYBUILD=overwrite cargo test -p altcanton-contract --test compile_fail`, then read the diff:
//! an expected-output file nobody read asserts whatever bug produced it. `rust-toolchain.toml` pins
//! the compiler, so a wording change arrives as an edit somebody approves.

#[test]
fn guest_rejects_every_program_it_exists_to_reject() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/*.rs");
}
