//! Each of `guest!`'s four guards rejects a program, and each rejection is now a test.
//!
//! A guard is a compile failure, so no ordinary test can reach it. Before this, every guard could be
//! deleted and the suite stayed green. Guard 4 matters most: the per-template exports dropped their
//! union with `Choice::Tpl` **because** that guard replaced it, so deleting it re-opens the hole the
//! union used to cover. See issue #23.
//!
//! Each case's expected output lives beside it in `tests/ui/<case>.stderr`. Regenerate with
//! `TRYBUILD=overwrite cargo test -p altcanton-contract --test compile_fail`, then read the diff:
//! an expected-output file nobody read asserts whatever bug produced it. `rust-toolchain.toml` pins
//! the compiler, so a wording change arrives as an edit somebody approves.

#[test]
fn each_guest_guard_rejects_the_program_it_exists_to_reject() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/*.rs");
}
