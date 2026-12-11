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
//! `payload*` covers the bans `#[derive(Payload)]` and the `ToValue` bound enforce: an unnamed
//! (tuple-struct) field, a non-ASCII field identifier — which would otherwise render identically
//! to a different one and go unnoticed — a type the value has no kind for (`f64`, `u64`), `i64`
//! where a ledger integer is `Int`, a type alias hiding one of those — proving the bound resolves
//! the alias rather than reading the name written in the struct — a hash map, whose order
//! depends on a seed, an enum offered as a template, which must be a record, and a contract id of
//! one template passed to `exercise`, `fetch` or `archive` where another's is meant (N6). Nesting, generic
//! payload types and enums as fields are legal since the nested payload values design (N5), so
//! the cases that pinned flatness became round trips in `derive_roundtrip.rs`.
//!
//! `author*` covers what the author surface (the contract boilerplate design, B1 to B5) refuses:
//! a template with no signatory or an empty `signatory()`, a second `derive(Payload)` beside the
//! struct form, arguments on an impl-form `#[template]`, a choice that states `CONSUMING` or its
//! controllers twice, a `self` in a template's party clause, as a path's root or inside an
//! expression (#372), a misspelt flag, a return type `#[choice]` cannot read a result from, and an
//! `exercise` with neither three parameters nor four.
//! **The impl-form cases carry a second error on purpose**, rustc's E0046 naming the items the
//! attribute did not add. The attribute re-emits the impl after its own error, so code elsewhere
//! still finds the trait implemented; the first error is the guard, the second is its consequence.
//! `author_exercise_parameter_count` is the other exception: its second error is rustc's E0050 for
//! the `exercise` the macro refused to complete (#284, S3), and its impl is otherwise whole, so no
//! E0046 follows. It passes five parameters; two, or any other count but three and four, take the
//! same arm. Since #264 its E0050 names the trait by its full path, because `InterfaceChoice` in
//! the prelude declares an `exercise` too.
//!
//! `iface*`, `guard6*` and `guard7*` cover interfaces (#264, I-2 and I-3): a supertrait, which
//! Rust would read as Daml's `requires` and the macro refuses in favour of `requires(...)`, a
//! method named `view`, which every interface declares itself, a method named after one of
//! `Iface`'s own, a method attribute the macro would drop, an interface module's choice whose
//! interface it does not list, and guard 6, an instance whose template `templates:` does not list.
//! I-3's `requires` cases: a list that is not transitively closed, one naming the interface
//! itself, one naming an interface twice, an empty `requires()`, an instance whose template lacks
//! an instance the interface requires, and guard 7, a required instance `instances:` does not list.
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
