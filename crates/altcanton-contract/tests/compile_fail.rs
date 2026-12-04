//! Every program this crate rejects at compile time is a test, and every rejection's wording is
//! pinned. Most of these come from `guest!`; the `payload*` family rejects on a derive or a
//! trait bound instead, and never touches `guest!` at all.
//!
//! A rejection is a compile failure, so no ordinary test can reach one. Before this, every guard
//! could be deleted and the suite stayed green. Guard 4 matters most: the per-template exports
//! dropped their union with `Choice::Tpl` **because** that guard replaced it, so deleting it
//! re-opens the hole the union used to cover. See issue #23.
//!
//! Three families of case. **Deliberately no count here**: a number in prose went stale four times
//! during this file's own review, once per case added. `ls tests/ui/*.rs` is the count.
//!
//! `guard*` covers the six dispatch-table guards. Five are `const`-evaluated assertions; guard 4
//! is the `ListedIn` trait bound. Guard 5 refuses a listed choice named `Archive`, the choice
//! `guest!` generates for every template. Guard 1 gets two cases, one per position a foreign template can
//! sit in. Guard 1b gets two, because a hand-written marker reaches both another package's template
//! and an unlisted one of this package's own. Guard 4 gets three: an unlisted template, a twin type
//! carrying a listed template's `MODULE` and `NAME`, and a choice on another package's template.
//! The twin is the program a key comparison would accept, so it is the case that justifies guard 4's
//! mechanism, and guard 1b deliberately does not catch it.
//!
//! Guard 2 gets two: a duplicated template, and a duplicated template with a choice on it, which
//! pins that guard 1b runs first and must not answer guard 2's question.
//!
//! `form*` covers the two `compile_error!` arms that reject a malformed invocation, and the missing
//! `module!` declaration that guard 1 made a requirement of invoking `guest!` at all.
//!
//! `payload*` covers the bans `#[derive(Payload)]` and the three sealed payload traits
//! enforce: an unnamed (tuple-struct) field, a generic struct — its field names and types are a
//! wire identity, so a type parameter has no wire meaning — a non-ASCII field identifier — which
//! would otherwise render identically to a different one and go unnoticed — a scalar the
//! boundary has no representation for (`f64`, `u64`), a type alias hiding one of those — proving
//! the bound resolves the alias rather than reading the name written in the struct — a
//! dynamic-key map, the nesting shapes `PayloadInner`/`PayloadScalar` are missing on purpose
//! (`Option<Option<_>>`, `Vec<Option<_>>`, `Vec<Vec<_>>`), a derived struct nested as another
//! payload's field, and a downstream crate hand-implementing `PayloadField` for a type the
//! derive never touched. The last proves the traits are sealed against an outside `impl`, not
//! merely undocumented.
//!
//! Each case's expected output lives beside it in `tests/ui/<case>.stderr`. Regenerate with
//! `TRYBUILD=overwrite cargo test -p altcanton-contract --test compile_fail`, then read the diff:
//! an expected-output file nobody read asserts whatever bug produced it. `rust-toolchain.toml` pins
//! the compiler, so a wording change arrives as an edit somebody approves.

#[test]
fn this_crate_rejects_every_program_it_exists_to_reject() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/*.rs");
}
