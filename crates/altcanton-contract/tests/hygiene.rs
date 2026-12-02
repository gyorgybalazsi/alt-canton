//! Programs that must compile. `tests/pass/shadowed_prelude.rs` shadows every prelude name the
//! macros' expansions use, so an expansion that names one bare fails to build there.

#[test]
fn the_macros_compile_whatever_the_author_names_at_the_crate_root() {
    trybuild::TestCases::new().pass("tests/pass/*.rs");
}
