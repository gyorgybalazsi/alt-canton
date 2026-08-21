# Derived-name author surface — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development
> (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** A contract author declares a package's module once and never writes a template or choice
name, because two attribute macros derive both names from the Rust identifier.

**Architecture:** A new proc-macro crate, `altcanton-contract-macros`, exports two attribute macros.
Each one takes the author's `impl Template for Iou { .. }` block, injects the name constants, and
emits the block otherwise unchanged. `altcanton-contract` re-exports both, and adds a four-line
`module!` that declares one crate-root constant. The traits do not change, so a hand-written impl
stays legal and `guest!` needs no edit.

**Tech Stack:** Rust 2024, `syn` 2 with the `full` feature, `quote`, `proc-macro2`, `cargo component`
0.21.1 for the guest fixtures, `just` for the recipes.

**Spec:** `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md`

## The pilot's decision, taken 2026-08-21

The spec's §12 item 5 asked one question. **The pilot chose the attribute proc macro.** §10.1 recorded
the reasoning and this plan implements it. The `macro_rules!` surface the spec's §5.1 sketches is not
built.

## Global Constraints

- Rust edition 2024, `rust-version = "1.93"` from `[workspace.package]`. Do not raise either.
- **Zero new third-party dependencies.** `syn` 2.0.118, `quote` 1.0.46 and `proc-macro2` 1.0.106
  already compile in every workspace and guest build, because `serde_derive` is a proc macro. Declare
  those three and nothing else. `syn` gains the `full` feature, which `serde_derive` does not enable.
- No change to the `Template`, `Choice` or `Ledger` traits.
- No change to the WIT world, the proto, the model, the store, or any wire format.
- No change to `guest!`'s invocation form and no change to its four guards.
- No contract id changes. No type is renamed anywhere in this plan.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It rewrites `crate::bindings` to
  `$crate::bindings` inside `guest!` and breaks every guest.
- No reformatting. `cargo fmt --all --check` reports 487 diffs across 68 files at `3b5335b`; this
  plan must leave that number unchanged. See "What the spike corrected", item 3.
- Guest crates sit outside the workspace. Use absolute paths in every manual command, because a
  persisting shell `cd` has cost this project time.

## Baseline, measured at `3b5335b` before any edit

| Measurement | Value |
|---|---|
| `cargo fmt --all --check` | 487 diffs |
| `cargo clippy --all-targets` | 7 warnings, all pre-existing |
| Test suite | 207 passed, 0 failed, 1 ignored: 174 + 13 + 14 + 6 in the four groups below |
| `counter.wasm` | `96f8e2e9fa1256da63dd9fac499aa89cfaeaea8a8d64a1df1753fa69f371629e` |
| `disclosure.wasm` | `616106a026b2bf2d2f44c2138c65e2d69ebafafc9a3eb927ef71b03c20fed331` |
| `iou.wasm` | `7ef1a6ab570ff1d14da1f12ef94b5c990e2ccde336ddab235ce55ebb648ed357` |
| `probes.wasm` | `01356dd4320ea3cd394023ce2ca8f564f749ca2e87b98b7d7105a6be6e4db4d7` |

Measure the suite in four groups, never one command. A single `cargo test --workspace` flakes on this
machine when another project's containers restart, and testcontainers then fails with
`PortNotExposed`.

```
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger -- --test-threads=1
cargo test -p altcanton-store  -- --test-threads=1     # 13, needs Docker
cargo test -p altcanton-view   -- --test-threads=1     # 14, needs Docker
cargo test -p altcanton-ledger -- --test-threads=1     # 6,  needs Docker
```

## What the spike corrected in the spec

A three-crate probe measured the proc-macro form before this plan was written, because the last
sub-project produced two designs that passed review and failed exactly such a probe. The probe holds a
proc-macro crate, a trait crate that re-exports it, and a consumer crate. Four findings change the
spec.

1. **§10.1's fourth count is false.** A proc macro **cannot** author the error for a forgotten
   `module!`. Measured: the error is
   `error[E0425]: cannot find value '__ALTCANTON_MODULE' in the crate root`, identical to the
   `macro_rules!` form, and it appears once per derived template. A macro sees only the item it is
   attached to, so it cannot detect a missing sibling item. §7.1's accepted risk carries over
   unchanged, and `docs/contract-language.md` must answer that error. The decision does not turn on
   this: the other three counts hold, and the spike found two authored errors the `macro_rules!` form
   cannot give at all — see item 4.
2. **§5.2's `use`-line change does not apply.** The author still writes `impl Template for Iou`, so
   `Template` and `Choice` stay used. Measured: all four guests keep
   `use altcanton_contract::{self as ac, Choice, Ledger, Template};` **unchanged**, with no
   `unused import` warning. Under the `macro_rules!` form both traits would have become unused.
3. **§7.3's accepted risk disappears.** rustfmt formats inside an attributed impl block, because the
   block is ordinary Rust. Measured with `rustfmt --emit stdout`. So the fmt count stays at 487
   instead of dropping to 483, and no author's body leaves rustfmt's reach.
4. **The error paths become unit-testable, with no `trybuild` and no rustc stderr.** The expansion is
   an ordinary function over `proc_macro2::TokenStream`, so a test calls it directly and asserts on
   the message it authors. Measured authored errors: `#[template] derives NAME from the type's name;
   remove this line`, and `expected 'impl Template for YourType'`. This respects the pilot's standing
   decision against `trybuild` — such a test reads only our own authored strings.

Five further facts the spike measured, which the plan relies on:

- The derived constants resolve across the crate boundary. `crate::__ALTCANTON_MODULE` in
  proc-macro output resolves against the **consumer** crate, which is what the guest needs.
- `clippy::crate_in_macro_def` does not fire. The lint applies to a `macro_rules!` body, and this is
  not one. So `altcanton-contract` gains no second `#[allow]`, and the `clippy --fix` footgun does not
  widen. This was §10.1's third count and it holds.
- The impl block's own attributes survive. Measured with a control: with
  `#[allow(clippy::needless_return)]` on the impl clippy stays silent, and removing that line makes
  clippy fire. The expansion therefore preserves attributes, doc comments, generics and where-clauses,
  because it mutates the parsed item rather than rebuilding it.
- A template inside a submodule reads the crate root's constant, and a path self type derives its last
  segment. Measured: `impl Template for deep::Far` yields `NAME = "Far"`, which is the wanted answer
  and strictly better than `stringify!`, which would have yielded `"deep::Far"`.
- `#[altcanton_contract::template]` and the aliased `#[ac::template]` both work.

## What this plan decides, closing the spec's open points

- **§12 item 1, where the macros live.** No new file inside `altcanton-contract`. The proc macro form
  moves `template` and `choice` into the new crate, and only the four-line `module!` stays behind. It
  goes in `lib.rs` beside the re-export. `guest.rs` is untouched except for its test module.
- **§12 item 2, where the per-guest test runs.** Option 1, a `#[cfg(test)] mod tests` in each guest,
  run by a new `just test-contracts` recipe. Task 2 measures that a `cdylib` guest with generated
  bindings compiles and tests on the host target, and names the fallback if it does not.
- **§12 item 3, whether `probes` converts.** Yes, in Task 5. Its two trait-level faults are legal for
  any author to write, so the macros carry them unchanged. No hand-written impl stays behind in
  `probes`; `altcanton-contract`'s `lib.rs` already holds that example, per §8.
- **§12 item 4, the order of work.** `altcanton-contract` first, then `iou` alone as the first
  cross-boundary proof, then `counter` and `disclosure`, then `probes`, then the recipes and docs. The
  workspace stays green after every task.

## File Structure

| File | Responsibility |
|---|---|
| **Create** `crates/altcanton-contract-macros/Cargo.toml` | The proc-macro crate. Three declared dependencies, all already in the graph. |
| **Create** `crates/altcanton-contract-macros/src/lib.rs` | `template` and `choice`, one shared `expand`, and the unit tests for both the derived output and the authored errors. |
| **Modify** `crates/altcanton-contract/Cargo.toml` | One path dependency on the new crate. |
| **Modify** `crates/altcanton-contract/src/lib.rs` | Re-export both attributes. Define `module!`. Declare the crate-root constant under `cfg(test)`. Keep `Sample`/`Bump` hand-written. |
| **Modify** `crates/altcanton-contract/src/guest.rs` | Convert the test module's three templates and two choices. Add the three new tests. |
| **Modify** `example-contracts/iou/src/lib.rs` | Convert 1 template and 1 choice. Add the code-ref test. |
| **Modify** `example-contracts/counter/src/lib.rs` | Convert 1 template and 3 choices. Add the code-ref test. |
| **Modify** `example-contracts/disclosure/src/lib.rs` | Convert 3 templates and 2 choices. Add the code-ref test. |
| **Modify** `adversarial-guests/probes/src/lib.rs` | Convert 2 templates and 2 choices. Add the code-ref test. |
| **Modify** `crates/altcanton-execution/tests/fixtures/*.wasm` | Four rebuilt fixtures. |
| **Modify** `justfile` | A `test-contracts` recipe, and a note on `build-contracts`. |
| **Modify** `docs/contract-language.md` | The author-facing surface, in five places, plus the `module!` footgun and the checklist. |
| **Modify** `CHANGELOG.md`, `HANDOVER.md` | The entry, and the next handover. |

The 22 constants this plan removes:

| Guest | Templates | Choices | `MODULE` lines | `NAME` lines |
|---|---|---|---|---|
| `counter` | `Counter` | `Increment`, `IncrementOther`, `Recur` | 1 | 4 |
| `iou` | `Iou` | `FetchAndFlag` | 1 | 2 |
| `disclosure` | `Shared`, `Private`, `Revealed` | `Archive`, `Reveal` | 3 | 5 |
| `probes` | `Ticker`, `Silent` | `Tick`, `Mute` | 2 | 4 |
| **total** | **7** | **8** | **7** | **15** |

---

### Task 1: The proc-macro crate, and `altcanton-contract`'s own test module as its first consumer

**Files:**
- Create: `crates/altcanton-contract-macros/Cargo.toml`
- Create: `crates/altcanton-contract-macros/src/lib.rs`
- Modify: `crates/altcanton-contract/Cargo.toml`
- Modify: `crates/altcanton-contract/src/lib.rs`
- Modify: `crates/altcanton-contract/src/guest.rs:250-300` (the test module's impls)

**Interfaces:**
- Produces: `#[altcanton_contract::template]`, applied to `impl Template for T`, which injects
  `const MODULE: &'static str = crate::__ALTCANTON_MODULE;` and
  `const NAME: &'static str = "T";`.
- Produces: `#[altcanton_contract::choice]`, applied to `impl Choice for C`, which injects
  `const NAME: &'static str = "C";`.
- Produces: `altcanton_contract::module!("m")`, which declares
  `pub(crate) const __ALTCANTON_MODULE: &str = "m";` wherever it is invoked. Invoke it at the crate
  root.
- Consumes: nothing.

- [ ] **Step 1: Write the crate manifest**

`crates/altcanton-contract-macros/Cargo.toml`:

```toml
[package]
name = "altcanton-contract-macros"
edition.workspace = true
rust-version.workspace = true

[lib]
proc-macro = true

[dependencies]
# All three already compile in every workspace and guest build, because serde_derive is a proc
# macro. `full` is the one feature serde_derive does not enable; syn needs it to parse an impl block.
syn = { version = "2", features = ["full"] }
quote = "1"
proc-macro2 = "1"
```

The crate has no `version` field, matching `altcanton-contract`. `members = ["crates/*"]` picks it
up, so no workspace edit is needed.

- [ ] **Step 2: Write the failing tests**

`crates/altcanton-contract-macros/src/lib.rs`, the test module. Write it first and leave the rest of
the file empty, so the compiler names every function the next step must write.

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use quote::quote;

    fn ok(item: proc_macro2::TokenStream, which: &str) -> String {
        expand(proc_macro2::TokenStream::new(), item, which)
            .expect("the expansion succeeds")
            .to_string()
    }

    fn err(item: proc_macro2::TokenStream, which: &str) -> String {
        expand(proc_macro2::TokenStream::new(), item, which)
            .expect_err("the expansion fails")
            .to_string()
    }

    #[test]
    fn template_derives_the_name_from_the_identifier_and_the_module_from_the_crate() {
        let out = ok(quote! { impl Template for Iou { fn signatories(&self) -> Vec<String> { vec![] } } }, "template");
        assert!(out.contains(r#"const NAME : & 'static str = "Iou""#), "{out}");
        assert!(out.contains("const MODULE : & 'static str = crate :: __ALTCANTON_MODULE"), "{out}");
        assert!(out.contains("fn signatories"), "the author's body survives: {out}");
    }

    #[test]
    fn choice_derives_only_the_name_and_passes_the_rest_through() {
        let out = ok(quote! {
            impl Choice for Bump {
                type Tpl = Iou;
                const CONSUMING: bool = true;
                fn controllers(&self, t: &Iou) -> Vec<String> { vec![] }
            }
        }, "choice");
        assert!(out.contains(r#"const NAME : & 'static str = "Bump""#), "{out}");
        assert!(out.contains("type Tpl = Iou"), "{out}");
        assert!(out.contains("const CONSUMING : bool = true"), "{out}");
        assert!(!out.contains("MODULE"), "a choice has no module: {out}");
    }

    #[test]
    fn a_path_self_type_derives_its_last_segment() {
        let out = ok(quote! { impl Template for inner::Nested { fn signatories(&self) -> Vec<String> { vec![] } } }, "template");
        assert!(out.contains(r#"const NAME : & 'static str = "Nested""#), "{out}");
    }

    #[test]
    fn the_impls_own_attributes_survive() {
        let out = ok(quote! {
            #[allow(clippy::needless_return)]
            impl Template for Iou { fn signatories(&self) -> Vec<String> { return vec![]; } }
        }, "template");
        assert!(out.contains("needless_return"), "{out}");
    }

    #[test]
    fn a_hand_written_name_is_rejected_by_name() {
        let out = err(quote! {
            impl Template for Iou {
                const NAME: &'static str = "Iuo";
                fn signatories(&self) -> Vec<String> { vec![] }
            }
        }, "template");
        assert_eq!(out, "`#[template]` derives NAME from the type's name; remove this line");
    }

    #[test]
    fn a_hand_written_module_is_rejected_by_name() {
        let out = err(quote! {
            impl Template for Iou {
                const MODULE: &'static str = "iou";
                fn signatories(&self) -> Vec<String> { vec![] }
            }
        }, "template");
        assert_eq!(out, "`#[template]` derives MODULE from the type's name; remove this line");
    }

    #[test]
    fn the_wrong_trait_is_named_in_the_error() {
        assert_eq!(
            err(quote! { impl Choice for Bump { type Tpl = Iou; } }, "template"),
            "expected `impl Template for YourType`"
        );
        assert_eq!(
            err(quote! { impl Template for Iou { fn signatories(&self) -> Vec<String> { vec![] } } }, "choice"),
            "expected `impl Choice for YourType`"
        );
    }

    #[test]
    fn an_inherent_impl_is_rejected() {
        assert_eq!(
            err(quote! { impl Iou { fn helper(&self) {} } }, "template"),
            "expected `impl Template for YourType`"
        );
    }

    #[test]
    fn a_generic_template_is_rejected_because_a_name_is_a_wire_identity() {
        let out = err(quote! { impl Template for Iou<T> { fn signatories(&self) -> Vec<String> { vec![] } } }, "template");
        assert!(out.contains("may not be generic"), "{out}");
    }

    #[test]
    fn an_argument_is_rejected() {
        let out = expand(quote! { module = "iou" }, quote! { impl Template for Iou {} }, "template")
            .expect_err("arguments are rejected")
            .to_string();
        assert_eq!(out, "`#[template]` takes no arguments");
    }
}
```

- [ ] **Step 3: Run the tests to verify they fail**

Run: `cargo test -p altcanton-contract-macros`
Expected: FAIL. `cannot find function 'expand' in this scope`, ten times.

- [ ] **Step 4: Write the expansion**

Prepend to `crates/altcanton-contract-macros/src/lib.rs`:

```rust
//! Derives the wire names a `Template` or `Choice` impl would otherwise write by hand.
//!
//! A name and its Rust type are two facts that must agree, and nothing made them agree before.
//! See `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md` §2.1.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Error, ImplItem, ItemImpl, Type, parse_quote, spanned::Spanned};

/// Derives `Template::MODULE` from the crate's `module!` declaration, and `Template::NAME`
/// from the type's own name.
///
/// Invoke `altcanton_contract::module!` at your crate root first. Without it the derived
/// `MODULE` does not resolve, and rustc reports a missing `__ALTCANTON_MODULE`.
///
/// ```ignore
/// #[altcanton_contract::template]
/// impl Template for Iou {
///     fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
/// }
/// ```
#[proc_macro_attribute]
pub fn template(attr: proc_macro::TokenStream, item: proc_macro::TokenStream) -> proc_macro::TokenStream {
    dispatch(attr.into(), item.into(), "template").into()
}

/// Derives `Choice::NAME` from the type's own name. `type Tpl` and `const CONSUMING` stay in
/// the body, because both are the author's decisions.
#[proc_macro_attribute]
pub fn choice(attr: proc_macro::TokenStream, item: proc_macro::TokenStream) -> proc_macro::TokenStream {
    dispatch(attr.into(), item.into(), "choice").into()
}

/// Emits the author's item alongside any error, so one mistake in the header does not cascade
/// into an unsatisfied trait bound at every use site.
fn dispatch(attr: TokenStream, item: TokenStream, which: &str) -> TokenStream {
    match expand(attr, item.clone(), which) {
        Ok(out) => out,
        Err(e) => {
            let err = e.to_compile_error();
            quote!(#err #item)
        }
    }
}

fn expand(attr: TokenStream, item: TokenStream, which: &str) -> syn::Result<TokenStream> {
    let mut item: ItemImpl = syn::parse2(item)?;
    if !attr.is_empty() {
        return Err(Error::new(attr.span(), format!("`#[{which}]` takes no arguments")));
    }
    let is_template = which == "template";
    expect_trait(&item, if is_template { "Template" } else { "Choice" })?;
    expect_no_const(&item, "NAME", which)?;
    let name = derived_name(&item)?;
    let mut derived: Vec<ImplItem> = Vec::new();
    if is_template {
        expect_no_const(&item, "MODULE", which)?;
        // `crate::` is deliberate. A proc macro's output resolves `crate` against the crate it
        // expands into, which is the author's crate holding the `module!` declaration.
        derived.push(parse_quote! {
            const MODULE: &'static str = crate::__ALTCANTON_MODULE;
        });
    }
    derived.push(parse_quote! {
        const NAME: &'static str = #name;
    });
    derived.append(&mut item.items);
    item.items = derived;
    Ok(quote!(#item))
}

/// The derived name: the self type's final path segment, as the author wrote it.
fn derived_name(item: &ItemImpl) -> syn::Result<String> {
    match &*item.self_ty {
        Type::Path(p) if p.qself.is_none() => {
            let last = p.path.segments.last().expect("a path has at least one segment");
            if !last.arguments.is_none() {
                return Err(Error::new(
                    last.arguments.span(),
                    "a template or choice may not be generic: its name is a wire identity",
                ));
            }
            Ok(last.ident.to_string())
        }
        other => Err(Error::new(other.span(), "expected a named type")),
    }
}

fn expect_trait(item: &ItemImpl, want: &str) -> syn::Result<()> {
    let named = item.trait_.as_ref().is_some_and(|(bang, path, _)| {
        bang.is_none() && path.segments.last().is_some_and(|s| s.ident == want)
    });
    if named {
        Ok(())
    } else {
        Err(Error::new(item.span(), format!("expected `impl {want} for YourType`")))
    }
}

/// Rejects a constant the attribute is about to derive, so the author reads why rather than
/// rustc's duplicate-definition error.
fn expect_no_const(item: &ItemImpl, name: &str, attr: &str) -> syn::Result<()> {
    for it in &item.items {
        if let ImplItem::Const(c) = it
            && c.ident == name
        {
            return Err(Error::new(
                c.ident.span(),
                format!("`#[{attr}]` derives {name} from the type's name; remove this line"),
            ));
        }
    }
    Ok(())
}
```

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cargo test -p altcanton-contract-macros`
Expected: PASS, 10 tests.

Run: `cargo clippy -p altcanton-contract-macros --all-targets`
Expected: no warnings. Do not accept a warning here; this crate is new, so it starts clean.

- [ ] **Step 6: Wire the crate into `altcanton-contract`**

`crates/altcanton-contract/Cargo.toml`, in `[dependencies]`:

```toml
altcanton-contract-macros = { path = "../altcanton-contract-macros" }
```

`crates/altcanton-contract/src/lib.rs`, after the existing `pub use guest::{..}` line:

```rust
pub use altcanton_contract_macros::{choice, template};

/// Declares this package's module name, once per crate.
///
/// Invoke it at the **crate root**. `#[template]` derives `Template::MODULE` from
/// `crate::__ALTCANTON_MODULE`, so an invocation inside a module is not found, and rustc then
/// reports `cannot find value '__ALTCANTON_MODULE' in the crate root`.
#[macro_export]
macro_rules! module {
    ($m:literal) => {
        pub(crate) const __ALTCANTON_MODULE: &str = $m;
    };
}
```

The `module!` macro body contains no `crate::` path, so it needs no
`#[allow(clippy::crate_in_macro_def)]`. Do not add one.

- [ ] **Step 7: Declare the test module name at this crate's root**

Also in `crates/altcanton-contract/src/lib.rs`, immediately below the `module!` definition:

```rust
// The `guest!` test module's templates derive their MODULE from this. A crate carries one
// derived module name, so `lib.rs`'s `Sample`/`Bump` below stay hand-written on purpose — they
// are the example that keeps §4.4's promise honest, that a hand-written impl stays legal.
#[cfg(test)]
crate::module!("demo");
```

Use `//`, not `///`. A doc comment above a macro invocation gives `warning: unused doc comment`.

**Write `crate::`, not `altcanton_contract::`, everywhere inside this crate.** A crate cannot name
itself in edition 2024 without `extern crate self as`. Measured in the spike: both `crate::module!`
and the attribute form `#[crate::template]` resolve inside the defining crate. The guests write
`altcanton_contract::` instead, because for them it is a foreign crate.

- [ ] **Step 8: Convert `guest.rs`'s test module, and verify its 15 tests still pass**

In `crates/altcanton-contract/src/guest.rs`, inside `mod tests`, make five edits. Each one deletes
the name constants and adds an attribute above the impl. Nothing else changes.

```rust
    #[crate::template]
    impl Template for Counter {
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
        fn observers(&self) -> Vec<Party> { vec!["watcher".to_string()] }
        fn precond(&self) -> Result<(), String> {
            if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) }
        }
    }
```

| Type | Attribute to add | Lines to delete |
|---|---|---|
| `Counter` | `#[crate::template]` | `const MODULE: &'static str = "demo";` and `const NAME: &'static str = "Counter";` |
| `Note` | `#[crate::template]` | `const MODULE: &'static str = "demo";` and `const NAME: &'static str = "Note";` |
| `Ping` | `#[crate::template]` | `const MODULE: &'static str = "demo";` and `const NAME: &'static str = "Ping";` |
| `Bump` | `#[crate::choice]` | `const NAME: &'static str = "Bump";` |
| `Tick` | `#[crate::choice]` | `const NAME: &'static str = "Tick";` |

Leave `type Tpl` and `const CONSUMING` in each choice body. Leave every doc comment where it is.

Run: `cargo test -p altcanton-contract -- --test-threads=1`
Expected: PASS, 16 tests, exactly as before. Those 15 `guest!` tests now run against derived
constants, which is the primary coverage this task earns.

- [ ] **Step 9: Add the three tests §8 of the spec asks for**

Append inside `guest.rs`'s `mod tests`, after the last existing test:

```rust
    #[test]
    fn a_derived_template_takes_its_name_from_the_identifier_and_its_module_from_the_crate() {
        assert_eq!((Counter::MODULE, Counter::NAME), ("demo", "Counter"));
        assert_eq!((Note::MODULE, Note::NAME), ("demo", "Note"));
        assert_eq!((Ping::MODULE, Ping::NAME), ("demo", "Ping"));
    }

    #[test]
    fn a_derived_choice_takes_its_name_and_keeps_its_template_and_consuming_flag() {
        assert_eq!(<Bump as Choice>::NAME, "Bump");
        assert!(<Bump as Choice>::CONSUMING);
        assert_eq!(<Tick as Choice>::NAME, "Tick");
        assert!(!<Tick as Choice>::CONSUMING);
        // `type Tpl` still pairs the choice with its template, which is what guard 4 reads.
        fn pairs<C: Choice<Tpl = Counter>>() {}
        pairs::<Bump>();
    }
```

The third test §8 asks for is `lib.rs`'s existing `author_choice_runs_against_mock_ledger`. It runs a
hand-written `impl Template for Sample` and a hand-written `impl Choice for Bump` through
`run_choice`, so it already pins §4.4 against real code. Add a comment above `Sample` saying so:

```rust
    // Hand-written on purpose. §4.4 of the spec keeps a hand-written impl legal, and this is the
    // example that proves it: a crate carries one derived module name, and `guest.rs`'s test
    // module already claims "demo".
```

- [ ] **Step 10: Verify the whole workspace, then commit**

Run: `cargo test -p altcanton-contract -- --test-threads=1`
Expected: PASS, 18 tests.

Run: `cargo clippy --all-targets 2>&1 | grep -cE "^warning: [a-z]"`
Expected: `7`. The same seven pre-existing warnings, and not one more.

Run: `cargo fmt --all --check 2>/dev/null | grep -c '^Diff in'`
Expected: `487`, unchanged.

```bash
git add crates/altcanton-contract-macros crates/altcanton-contract Cargo.lock
git commit -m "feat(contract): derive a template's and a choice's name

A name and its Rust type were two independent facts. Two attribute
macros now inject both constants into the author's impl block, so the
name cannot disagree with the type it names."
```

---

### Task 2: Convert `iou`, the first proof across the Wasm boundary

`iou` is the smallest guest, at one template and one choice. It goes first alone, because it is the
cheapest way to learn whether a `cdylib` guest with generated bindings accepts a proc-macro
dependency, both under `cargo component build` and under a host-target `cargo test`.

**Files:**
- Modify: `example-contracts/iou/src/lib.rs`
- Modify: `crates/altcanton-execution/tests/fixtures/iou.wasm`

**Interfaces:**
- Consumes: `#[altcanton_contract::template]`, `#[altcanton_contract::choice]` and
  `altcanton_contract::module!` from Task 1.
- Produces: nothing later tasks read. Tasks 3 to 5 repeat this shape on the other guests.

- [ ] **Step 1: Convert the source**

`example-contracts/iou/src/lib.rs` in full, after the edit:

```rust
#[allow(warnings)]
mod bindings;
use altcanton_contract::{self as ac, Choice, Ledger, Template};
use serde::{Deserialize, Serialize};

altcanton_contract::module!("iou");

#[derive(Serialize, Deserialize)]
pub struct Iou { pub owner: String, pub amount: i64 }
#[altcanton_contract::template]
impl Template for Iou {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
#[derive(Serialize, Deserialize)]
pub struct FetchAndFlag { pub other: String }
#[altcanton_contract::choice]
impl Choice for FetchAndFlag {
    type Tpl = Iou;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Iou) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, me: Iou) -> Result<Vec<u8>, String> {
        let other: Iou = ac::fetch(l, &self.other)?;              // fetch import + decode; ? propagates a Reject
        let amount = if other.amount > me.amount { 999 } else { 0 };
        Ok(ac::create(l, &Iou { owner: me.owner, amount }).into_bytes())
    }
}

altcanton_contract::guest! {
    templates: [Iou],
    choices:   [FetchAndFlag],
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for, written down as a fact. The host registry
    /// keys are hand-written at 19 sites and nothing checks them against this.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Iou::MODULE, Iou::NAME), ("iou", "Iou"));
        assert_eq!(<FetchAndFlag as Choice>::NAME, "FetchAndFlag");
    }
}
```

The `use` line does not change. `module!` goes at the crate root, above the first template.

- [ ] **Step 2: Build the component, and measure the fixture**

Run, from the repo root:

```bash
cd /Users/gyorgybalazsi/alt-canton/example-contracts/iou && cargo component build --release
shasum -a 256 /Users/gyorgybalazsi/alt-canton/example-contracts/iou/target/wasm32-wasip1/release/iou_guest.wasm
```

Expected: it builds. Compare the hash against the baseline
`7ef1a6ab570ff1d14da1f12ef94b5c990e2ccde336ddab235ce55ebb648ed357`.

**Record which of the two happens, because both are informative.** The derived constants are equal
to the deleted literals, so the emitted code should be semantically identical. A byte-identical
`.wasm` is therefore the strongest available proof that this conversion changes nothing at the ABI. A
differing hash is not a failure — the producers section embeds build metadata — but then the
execution tests in Step 4 become the only proof, so do not skip them.

If the build fails, stop and report. Do not work around it. The likeliest cause is the proc-macro
dependency under the Wasm target, which would be a finding worth the pilot's attention.

- [ ] **Step 3: Run the guest's own test on the host target**

Run: `cd /Users/gyorgybalazsi/alt-canton/example-contracts/iou && cargo test`
Expected: PASS, 1 test.

This is §12 item 2's option 1, and the spec measured it green for `disclosure`. It compiles the
`cdylib` crate for the host, including the generated `bindings` module and the `export!` call.

**If it does not compile on the host target**, do not add `rlib` to `crate-type`. The spec measured
that adding `rlib` changes the emitted `.wasm`. Instead delete the `mod tests` block from this guest,
record the failure and its exact error in the PR, and rely on the host tests §4.3 names — they were
measured to catch a rename loudly on both paths. Then skip Step 1's test block in Tasks 3 to 5 as
well, and skip Task 6's recipe.

- [ ] **Step 4: Copy the fixture and run the tests that cover `iou`**

```bash
cp /Users/gyorgybalazsi/alt-canton/example-contracts/iou/target/wasm32-wasip1/release/iou_guest.wasm \
   /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/iou.wasm
cargo test -p altcanton-execution -- --test-threads=1
```

Expected: PASS, with the same counts as the baseline. `branching.rs` registers `iou` and is the test
§4.3 names as the one that catches a renamed `Iou`.

- [ ] **Step 5: Commit**

```bash
git add example-contracts/iou/src/lib.rs crates/altcanton-execution/tests/fixtures/iou.wasm
git commit -m "feat(iou): derive the guest's template and choice names

Proves the derived surface across the Wasm boundary on the smallest
guest before the other three follow."
```

---

### Task 3: Convert `counter`

**Files:**
- Modify: `example-contracts/counter/src/lib.rs`
- Modify: `crates/altcanton-execution/tests/fixtures/counter.wasm`

**Interfaces:**
- Consumes: the three macros from Task 1, and Task 2's measured build recipe.

- [ ] **Step 1: Convert the source**

Add `altcanton_contract::module!("counter");` at the crate root, below the `use` lines and above
`pub struct Counter`. Then make four edits.

| Type | Attribute to add above `impl` | Lines to delete from the body |
|---|---|---|
| `Counter` | `#[altcanton_contract::template]` | `const MODULE: &'static str = "counter";`, `const NAME: &'static str = "Counter";` |
| `Increment` | `#[altcanton_contract::choice]` | `const NAME: &'static str = "Increment";` |
| `IncrementOther` | `#[altcanton_contract::choice]` | `const NAME: &'static str = "IncrementOther";` |
| `Recur` | `#[altcanton_contract::choice]` | `const NAME: &'static str = "Recur";` |

Keep every `type Tpl`, every `const CONSUMING`, every comment and the `use` line as they are. The
worked result for the template:

```rust
altcanton_contract::module!("counter");

#[derive(Serialize, Deserialize)]
pub struct Counter { pub owner: String, pub count: i64 }
#[altcanton_contract::template]
impl Template for Counter {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
    fn precond(&self) -> Result<(), String> { if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) } }
}
```

- [ ] **Step 2: Add the code-ref test**

Append to `example-contracts/counter/src/lib.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for, written down as a fact.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Counter::MODULE, Counter::NAME), ("counter", "Counter"));
        assert_eq!(<Increment as Choice>::NAME, "Increment");
        assert_eq!(<IncrementOther as Choice>::NAME, "IncrementOther");
        assert_eq!(<Recur as Choice>::NAME, "Recur");
    }
}
```

- [ ] **Step 3: Build, test and copy the fixture**

```bash
cd /Users/gyorgybalazsi/alt-canton/example-contracts/counter && cargo test && cargo component build --release
shasum -a 256 /Users/gyorgybalazsi/alt-canton/example-contracts/counter/target/wasm32-wasip1/release/counter_guest.wasm
cp /Users/gyorgybalazsi/alt-canton/example-contracts/counter/target/wasm32-wasip1/release/counter_guest.wasm \
   /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/counter.wasm
```

Expected: 1 test passes, the component builds. Baseline hash
`96f8e2e9fa1256da63dd9fac499aa89cfaeaea8a8d64a1df1753fa69f371629e`; record whether it matches.

- [ ] **Step 4: Run the execution suite and commit**

Run: `cd /Users/gyorgybalazsi/alt-canton && cargo test -p altcanton-execution -- --test-threads=1`
Expected: PASS, baseline counts. `counter` carries nine of the registrations, so this is the widest
check in the plan.

```bash
git add example-contracts/counter/src/lib.rs crates/altcanton-execution/tests/fixtures/counter.wasm
git commit -m "feat(counter): derive the guest's template and choice names"
```

---

### Task 4: Convert `disclosure`

**Files:**
- Modify: `example-contracts/disclosure/src/lib.rs`
- Modify: `crates/altcanton-execution/tests/fixtures/disclosure.wasm`

- [ ] **Step 1: Convert the source**

Add `altcanton_contract::module!("disclosure");` at the crate root, below the `use` lines and above
the `// ---- the author's contracts ----` comment. Then make five edits. Every doc comment stays
above its struct, exactly where it is.

| Type | Attribute to add above `impl` | Lines to delete from the body |
|---|---|---|
| `Shared` | `#[altcanton_contract::template]` | `const MODULE: &'static str = "disclosure";`, `const NAME: &'static str = "Shared";` |
| `Private` | `#[altcanton_contract::template]` | `const MODULE: &'static str = "disclosure";`, `const NAME: &'static str = "Private";` |
| `Revealed` | `#[altcanton_contract::template]` | `const MODULE: &'static str = "disclosure";`, `const NAME: &'static str = "Revealed";` |
| `Archive` | `#[altcanton_contract::choice]` | `const NAME: &'static str = "Archive";` |
| `Reveal` | `#[altcanton_contract::choice]` | `const NAME: &'static str = "Reveal";` |

The worked result for the first template:

```rust
altcanton_contract::module!("disclosure");

// ---- the author's contracts ----

/// The owner signs it; the watcher only observes. A consuming exercise on it
/// informs both, so both see it archived.
#[derive(Serialize, Deserialize)]
pub struct Shared { pub owner: String, pub watcher: String, pub amount: i64 }
#[altcanton_contract::template]
impl Template for Shared {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
    fn observers(&self) -> Vec<String> { vec![self.watcher.clone()] }
    fn precond(&self) -> Result<(), String> {
        if self.owner == self.watcher { Err("owner and watcher must differ".into()) } else { Ok(()) }
    }
}
```

- [ ] **Step 2: Add the code-ref test**

Append to `example-contracts/disclosure/src/lib.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for, written down as a fact. `Revealed` is the
    /// one whose name reaches the wire through `ac::create`, so a rename shows up as a differing
    /// contract id rather than a failed dispatch.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Shared::MODULE, Shared::NAME), ("disclosure", "Shared"));
        assert_eq!((Private::MODULE, Private::NAME), ("disclosure", "Private"));
        assert_eq!((Revealed::MODULE, Revealed::NAME), ("disclosure", "Revealed"));
        assert_eq!(<Archive as Choice>::NAME, "Archive");
        assert_eq!(<Reveal as Choice>::NAME, "Reveal");
    }
}
```

- [ ] **Step 3: Build, test, copy, verify and commit**

```bash
cd /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure && cargo test && cargo component build --release
shasum -a 256 /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure/target/wasm32-wasip1/release/disclosure_guest.wasm
cp /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure/target/wasm32-wasip1/release/disclosure_guest.wasm \
   /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/disclosure.wasm
cd /Users/gyorgybalazsi/alt-canton && cargo test -p altcanton-execution -- --test-threads=1
```

Expected: 1 guest test passes, the component builds, the execution suite matches the baseline.
Baseline hash `616106a026b2bf2d2f44c2138c65e2d69ebafafc9a3eb927ef71b03c20fed331`.

```bash
git add example-contracts/disclosure/src/lib.rs crates/altcanton-execution/tests/fixtures/disclosure.wasm
git commit -m "feat(disclosure): derive the guest's template and choice names"
```

---

### Task 5: Convert `probes`, which keeps its hand-written dispatch table

`probes` has no `guest!` invocation, so no guard checks its `module!` against the `"probes"` literals
in its own `match` arms. The spec measured the consequence: changing the declaration to `"probe"`
fails both tests in `determinism.rs`, loudly. That is the cover.

**Files:**
- Modify: `adversarial-guests/probes/src/lib.rs`
- Modify: `crates/altcanton-execution/tests/fixtures/probes.wasm`

- [ ] **Step 1: Convert the four trait impls**

Add `altcanton_contract::module!("probes");` at the crate root, below the `use` lines and above
`pub struct Ticker`. Then make four edits.

| Type | Attribute to add above `impl` | Lines to delete from the body |
|---|---|---|
| `Ticker` | `#[altcanton_contract::template]` | `const MODULE: &'static str = "probes";`, `const NAME: &'static str = "Ticker";` |
| `Silent` | `#[altcanton_contract::template]` | `const MODULE: &'static str = "probes";`, `const NAME: &'static str = "Silent";` |
| `Tick` | `#[altcanton_contract::choice]` | `const NAME: &'static str = "Tick";` |
| `Mute` | `#[altcanton_contract::choice]` | `const NAME: &'static str = "Mute";` |

**Change nothing else.** Both of this guest's trait-level faults stay exactly as they are: `Silent`'s
`signatories` still returns an empty vector, and `Tick::exercise` still holds a mutable global. Both
are legal for any author to write, so the macros carry them unchanged. `Naughty` has no `Template`
impl on purpose and gains none. Every `match` arm in the hand-written `impl Guest` keeps its string
literals, including the `("probes", "Naughty")` arm that must fire before any registry lookup.

- [ ] **Step 2: Add the code-ref test**

Append to `adversarial-guests/probes/src/lib.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol identity this package answers for. This guest keeps a hand-written dispatch
    /// table, so no `guest!` guard ties its `module!` declaration to the `"probes"` literals in
    /// its own match arms. The assertion below is that tie.
    #[test]
    fn code_refs_are_the_ones_the_host_registers() {
        assert_eq!((Ticker::MODULE, Ticker::NAME), ("probes", "Ticker"));
        assert_eq!((Silent::MODULE, Silent::NAME), ("probes", "Silent"));
        assert_eq!(<Tick as Choice>::NAME, "Tick");
        assert_eq!(<Mute as Choice>::NAME, "Mute");
    }
}
```

- [ ] **Step 3: Build, test, copy, verify and commit**

```bash
cd /Users/gyorgybalazsi/alt-canton/adversarial-guests/probes && cargo test && cargo component build --release
shasum -a 256 /Users/gyorgybalazsi/alt-canton/adversarial-guests/probes/target/wasm32-wasip1/release/probes_guest.wasm
cp /Users/gyorgybalazsi/alt-canton/adversarial-guests/probes/target/wasm32-wasip1/release/probes_guest.wasm \
   /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/probes.wasm
cd /Users/gyorgybalazsi/alt-canton && cargo test -p altcanton-execution -- --test-threads=1
```

Expected: 1 guest test passes, the component builds, the execution suite matches the baseline.
`determinism.rs`, `purity.rs` and `error_kinds.rs` all drive this fixture. Baseline hash
`01356dd4320ea3cd394023ce2ca8f564f749ca2e87b98b7d7105a6be6e4db4d7`.

```bash
git add adversarial-guests/probes/src/lib.rs crates/altcanton-execution/tests/fixtures/probes.wasm
git commit -m "feat(probes): derive the names, keep both deliberate faults"
```

---

### Task 6: Give the per-guest tests a runner

Nothing runs a guest crate's tests today. Four `#[cfg(test)] mod tests` blocks that no recipe invokes
are four tests that never fail.

**Files:**
- Modify: `justfile:103-118` (the `build-contracts` recipe and its neighbours)

- [ ] **Step 1: Add the recipe**

Insert immediately above `build-contracts` in `/Users/gyorgybalazsi/alt-canton/justfile`:

```just
# Run each guest crate's own tests on the host target. The guests sit outside the workspace, so
# `cargo test --workspace` does not reach them. Each one pins the code refs the host registers.
test-contracts:
    cd example-contracts/counter && cargo test
    cd example-contracts/iou && cargo test
    cd example-contracts/disclosure && cargo test
    cd adversarial-guests/probes && cargo test
```

- [ ] **Step 2: Make `just test` reach them**

Change the `test` recipe so the guest tests run with the suite:

```just
# Run the full workspace test suite (needs Docker for the integration tests)
test: test-contracts
    cargo test --workspace
```

Do **not** add `test-contracts` to `build-contracts`. Three demo recipes call `build-contracts`, and
a demo should not run tests.

- [ ] **Step 3: Verify the recipes**

Run: `cd /Users/gyorgybalazsi/alt-canton && just test-contracts`
Expected: four crates, 1 test each, all passing.

Run: `cd /Users/gyorgybalazsi/alt-canton && just --list | grep -A1 test-contracts`
Expected: the recipe appears with its comment.

- [ ] **Step 4: Commit**

```bash
git add justfile
git commit -m "chore: run each guest crate's own tests

The guests sit outside the workspace, so cargo test --workspace never
reached their code-ref assertions."
```

---

### Task 7: Update the docs, verify everything, and open the PR

**Files:**
- Modify: `docs/contract-language.md` (lines 27-33, 45-52, 86-99, 117-119, 165-180, 384-395)
- Modify: `CHANGELOG.md`
- Modify: `HANDOVER.md`

- [ ] **Step 1: Correct the two trait blocks**

`docs/contract-language.md` shows the traits as an author reads them. The constants stay in the
traits, so keep both code blocks and annotate the two derived lines:

```rust
pub trait Template: Serialize + DeserializeOwned {
    const MODULE: &'static str;                // derived by #[template] from module!, e.g. "iou"
    const NAME: &'static str;                  // derived by #[template] from the type, e.g. "Iou"
```

Do the same for `Choice::NAME`. Leave `CONSUMING` and `type Tpl` unannotated; the author still
writes both.

- [ ] **Step 2: Rewrite the two worked examples**

The `Counter` example at lines 86-99 and the `FetchAndFlag` example at 117-119 must match the
converted guests byte for byte, because both name their file. Copy the converted source from
`example-contracts/counter/src/lib.rs` and `example-contracts/iou/src/lib.rs`, including the
`module!` line and the attributes.

- [ ] **Step 3: Add a section on the author surface**

Insert into the guest-crate section, after the `guest!` block at lines 165-176:

```markdown
### Declaring the module, once

A package declares its module name once, at its crate root:

```rust
altcanton_contract::module!("counter");
```

`#[altcanton_contract::template]` then derives `Template::MODULE` from that declaration and
`Template::NAME` from the type's own name. `#[altcanton_contract::choice]` derives `Choice::NAME`
the same way. So a name cannot disagree with the type it names, and a rename propagates.

**Invoke `module!` at the crate root, not inside a module.** The derived `MODULE` reads
`crate::__ALTCANTON_MODULE`, so a nested declaration is not found, and rustc reports:

```
error[E0425]: cannot find value `__ALTCANTON_MODULE` in the crate root
```

That error means one of two things: you have not declared the module yet, or you declared it inside
a module. A crate carries one module name, which is the point — every template in a package shares
it.

Both attributes take the trait impl you would write anyway, so `impl Template for Counter` stays in
your source. Neither derives `type Tpl` or `const CONSUMING`: both are your decisions. Writing
`const NAME` or `const MODULE` by hand under an attribute is an error that says so, because two
sources for one name is the defect these attributes remove.

A hand-written `impl Template` with its own constants stays legal, and `guest!` accepts it. The
attributes are the recommended surface, not the only one.
```

- [ ] **Step 4: Extend the "Keeping this current" checklist**

In the first bullet at line 384, after `its guards (...)`, add:

```
  the `module!` macro and the `#[template]` / `#[choice]` attributes in
  `crates/altcanton-contract-macros/src/lib.rs`, including which constants they derive;
```

- [ ] **Step 5: Write the CHANGELOG entry**

Add to `## [Unreleased]` → `### Added`, as one bullet in the register of the entries around it:

```markdown
- Derived template and choice names (`altcanton-contract-macros`, `altcanton-contract`): a contract
  author wrote 22 name constants across the four guests, and each one was a second, independent
  source for a name the Rust type already carried. Writing `NAME = "Iuo"` compiled, and then every
  host call for `Iou` missed the dispatch table. Two new attribute macros remove the repetition:
  `#[altcanton_contract::template]` derives `Template::MODULE` from a once-per-crate
  `altcanton_contract::module!("iou")` declaration and `Template::NAME` from the type's own name,
  and `#[altcanton_contract::choice]` derives `Choice::NAME`. Both take the trait impl the author
  writes anyway and inject the constants, so `impl Template for Iou` stays in the source, rustfmt
  still formats the body, and the traits are unchanged — a hand-written impl stays legal and
  `guest!` needs no edit. The macros live in a new proc-macro crate and add no third-party
  dependency: `syn`, `quote` and `proc-macro2` already compile in every guest build, because
  `serde_derive` is itself a proc macro. Each attribute authors its own errors for a duplicate
  constant, a wrong trait and a generic self type, and ten unit tests assert those messages
  directly, without `trybuild` and without reading rustc's wording. `module!` must be invoked at the
  crate root, because the derived `MODULE` reads `crate::__ALTCANTON_MODULE`; a nested or missing
  declaration reports that constant, which `docs/contract-language.md` now answers. Each guest also
  gains one test that pins the code refs the host registers, and `just test-contracts` runs them,
  because the guests sit outside the workspace and `cargo test --workspace` never reached them. None
  of `guest!`'s four guards is deleted: a hand-written impl can still typo a `MODULE`, so guard 1
  stays fully load-bearing.
```

- [ ] **Step 6: Run the full verification**

Run each, from `/Users/gyorgybalazsi/alt-canton`, and paste the output into the PR:

```bash
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger -- --test-threads=1
cargo test -p altcanton-store  -- --test-threads=1
cargo test -p altcanton-view   -- --test-threads=1
cargo test -p altcanton-ledger -- --test-threads=1
just test-contracts
cargo clippy --all-targets 2>&1 | grep -cE "^warning: [a-z]"
cargo fmt --all --check 2>/dev/null | grep -c '^Diff in'
grep -rn "const NAME\|const MODULE" example-contracts adversarial-guests --include=*.rs
```

Expected: the four suites give 207 passed, 0 failed, 1 ignored, plus 20 new tests — 10 in
`altcanton-contract-macros`, 2 in `altcanton-contract`, 4 in the guests, and 4 more counted by
`just test-contracts` rather than by the workspace run. Clippy gives `7`. Fmt gives `487`. The final
grep finds nothing: every one of the 22 constants is gone.

If Docker is in a restart loop, the three Docker suites fail with `PortNotExposed`. Re-run the crate
rather than reporting a failure, and say in the PR which run produced the number.

- [ ] **Step 7: Rewrite `HANDOVER.md`**

Keep its shape. Update: the title and date; "Next task" to §14 item 1 of the codegen spec, the error
channel on five exports; the verified state, with the new test counts and the measured fixture
hashes; the repo facts, where the `clippy --fix` warning now also names the new crate. Add one trap,
if the spike's finding held in the real tree: **a proc macro cannot author the error for a forgotten
`module!`,** and the searchable constant name is the whole mitigation.

- [ ] **Step 8: Commit and open the PR**

```bash
git add docs/contract-language.md CHANGELOG.md HANDOVER.md docs/superpowers/plans/2026-08-21-altcanton-template-identity.md
git commit -m "docs: record the derived-name surface"
git push -u origin feature/derived-name-surface
```

The PR body follows the `pr-summary` skill: a four-part plain-language lead, then the details. State
the four measured numbers with the commit they were measured at. Name the three spec corrections the
spike found, because a reviewer reading §10.1 will otherwise expect an authored error that does not
exist.

---

## Self-review against the spec

| Spec section | Task |
|---|---|
| §3, the author surface | 1, and 2 to 5 per guest |
| §4.1, the module is declared | 1, `module!` takes a literal |
| §4.2, both names derived | 1 |
| §4.3, the per-guest pinning test | 2 to 5, one per guest; 6 runs them |
| §4.4, hand-written impls stay legal | 1, Step 9, `Sample`/`Bump` |
| §4.5 and §6, no guard deleted | every task; `guest!` is untouched |
| §5.1, `altcanton-contract` | 1 |
| §5.2, the guest crates | 2, 3, 4, 5 |
| §5.3, the docs | 7 |
| §7.1, the forgotten `module!` | 7, Step 3 documents the error |
| §8, testing | 1 Steps 2 and 9; 2 to 5; 7 Step 6 |
| §10.1, the proc macro | the whole plan |
| §11, non-goals | the Global Constraints above |
| §12 items 1 to 5 | answered above under "What this plan decides" |

Two spec items are deliberately not implemented. §5.1's `macro_rules!` `template!` and `choice!` are
not built, because the pilot chose the proc macro. §5.2's `use`-line edit is not made, because the
spike measured that the imports stay used.

---

## Corrections after execution, 2026-08-21

Five things this plan asserted turned out to be wrong or incomplete. They are recorded here rather
than edited away, because each one cost a measurement.

1. **`syn` tracks 3, not 2.** The Global Constraints claimed zero new dependencies, measured on
   `iou`'s lock alone. That measurement was incomplete. `disclosure`'s lock already carried
   **syn 3.0.3**, and syn 3 removes the negative-impl marker from `ItemImpl::trait_`, so one source
   cannot compile against both majors. The pilot chose syn 3. The workspace and three older guest
   locks each gain one syn unit until they update; `disclosure` gains none. `quote` and
   `proc-macro2` were already present everywhere.
2. **`altcanton-contract` cannot name itself.** Inside that crate the paths are `crate::module!` and
   `#[crate::template]`. The guests write `altcanton_contract::`. Both forms are measured working.
3. **The fmt count falls to 485, it does not stay at 487.** Deleting eight compact-style constant
   lines from `altcanton-contract` removes two diffs, and `cargo fmt -p altcanton-contract-macros`
   keeps the new file at zero. The constraint should have said "must not rise".
4. **The committed fixture hashes are not reproducible with today's toolchain**, so Task 2's
   comparison against the baseline table carried no information. Measured: a rebuild of the
   *unmodified* `iou` source gives `8005b6dc…`, not the committed `7ef1a6ab…`. The check with power
   is different — rebuild the pre-change source **today, under the same dependency graph**, and
   compare that against the converted build. Under that control the conversion is byte identical for
   `counter`, `iou` and `disclosure`, and 25 bytes smaller for `probes`. A one-token sabotage of
   `Iou::signatories` moved the hash, which is what gives the comparison power.
   The fixtures also move whenever the macro crate's dependency graph changes, because that graph
   feeds every downstream crate's symbol-mangling hash. The syn 3 bump moved all four for that
   reason alone.
5. **`iou` has one test, and it does not cover the signatory set.** While measuring item 4 a
   sabotaged fixture, whose `Iou::signatories` returned an extra party, was installed by mistake and
   the whole execution suite still passed 44 of 44. `branching.rs::branches_on_fetched_amount` is
   the only test that loads `iou.wasm`, and it asserts the created `amount` and nothing else.
   Conformance cannot catch it either, because it re-runs the same fixture and compares against
   itself. This is a pre-existing coverage gap, out of scope here, and it needs a filed follow-up.
