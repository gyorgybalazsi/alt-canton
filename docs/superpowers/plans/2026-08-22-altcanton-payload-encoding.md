# Typed payload encoding — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace opaque JSON payloads with a typed value the WIT boundary checks. A contract author's field types are then enforced at compile time, and JSON leaves the payload path.

**Architecture:** A payload becomes a flat set of named scalar leaves carrying its own code ref. Three sealed traits and a field-aware derive restrict what a payload field may be. The kinds are capped at what a Neo4j property can hold. The guest emits leaves, the host validates and stores them, `canonical_bytes` hashes them, and protobuf carries them.

**Tech Stack:** Rust 1.97.1 (pinned), `wasmtime` component model, `cargo-component`, `wit-bindgen`, `syn` 3 / `quote`, `neo4rs` 0.8.0, `prost`/`tonic`, `trybuild`.

**Spec:** `docs/superpowers/specs/2026-08-22-altcanton-payload-encoding-design.md`

## Global Constraints

- **Toolchain is pinned** to `1.97.1` in `rust-toolchain.toml`. Do not bump it. Do not add `rust-src` to components — it changes the emitted `.wasm` bytes (issue #30).
- **`num` accepts `i64` only.** Not `i32`, not `u32`. Confirmed by the pilot 2026-08-22.
- **Payloads are flat.** A field name is one identifier and carries no dot. Nested records, `Vec<Record>` and `Vec<Vec<T>>` are compile errors.
- **`altcanton-contract` must never depend on `altcanton-model`.** Every guest would then compile `altcanton-model`, `sha2` included, into wasm.
- **`Party` becomes `PartyId`.** `pub type Party = String` today, so an author who typed a field as `PartyId` could not return it from `signatories()`. The alias changes, the four party-returning trait methods return `Vec<PartyId>`, and every contract's party field becomes `PartyId`. Without this the domain newtypes buy nothing.
- **Two `PartyId` types exist, and they are not the same type.** `altcanton_contract::PartyId` is the guest's; `altcanton_model::PartyId` is the host's. They convert at the boundary, exactly as `CodeRef` already does.
- **Two `Scalar` enums exist, and they are not the same type.** `altcanton_contract::Scalar` mirrors the WIT and names its integer case `Num`. `altcanton_model::Scalar` is the host's, and names it `Int`. They are converted at the boundary, exactly as `CodeRef` already is. Do not try to share one enum: that would put `altcanton-model` into every guest.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It rewrites `guest!`'s `crate::bindings` to `$crate::bindings`, which breaks every guest.
- **`cargo fmt --all --check` is not a gate.** Never reformat an existing line. Write a new line in the style of the file it joins.
- **Never append a command after the one being measured.** `just build-contracts > log 2>&1; echo "EXIT=$?"` reports success whatever the recipe does.
- **Measure the suite in five groups**, never one command: non-Docker workspace, `altcanton-store`, `altcanton-view`, `altcanton-ledger`, `just test-contracts`. Use `-- --test-threads=3` if containers time out.
- **A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest.** Only `just build-contracts` catches drift from wit-bindgen's real output.

---

## Staging: three pull requests, not four

**The spec's four-stage split cannot land as four green PRs, and this plan corrects it.**

The host generates its bindings with `bindgen!({ path: "wit", ... })` in
`crates/altcanton-execution/src/host.rs:10`. Every guest points at the **same** directory
through `[package.metadata.component.target]`. So one edit to `wit/contract.wit` breaks the
host and every guest in the same commit. Stages 2 and 3 of the spec cannot be separated.

| PR | Contents | Green on its own |
|---|---|---|
| **PR 1** | The payload vocabulary: value types, three sealed traits, the derive, `trybuild` cases | yes, purely additive |
| **PR 2** | The boundary: WIT, `guest!`, host, model, proto, store, view, contracts, fixtures, test conversion | yes, but large |
| **PR 3** | Hostile-guest probes, documentation, optional dedup | yes |

**PR 2 is large — roughly 650 hand-written lines — and that is deliberate.** The
alternative is expand-and-contract: add typed exports beside the byte ones, migrate, then
delete. That keeps PRs small and creates two live payload representations that can diverge,
which is issue #41's shape. The spec chose atomicity. **Overrule this by saying so before
PR 2 starts.**

---

## File structure

**Created**

- `crates/altcanton-contract/src/payload.rs` — the guest-side value types and the three
  sealed traits. Owns nothing else.
- `crates/altcanton-contract/tests/ui/payload_*.rs` — one `trybuild` case per ban.
- `adversarial-guests/probes/src/malformed.rs` — a hostile guest emitting bad leaves.

**Modified**

- `crates/altcanton-execution/wit/contract.wit` — all 14 `list<u8>` positions.
- `crates/altcanton-contract-macros/src/lib.rs` — the derive.
- `crates/altcanton-contract/src/lib.rs` — `Ledger`, `Template`, `Choice`, the helpers.
- `crates/altcanton-contract/src/guest.rs` — `guest!`'s dispatch and the conversion.
- `crates/altcanton-contract/src/bindings.rs` and `tests/ui/support/bindings.rs` — the two
  hand-written stand-ins that mirror the WIT.
- `crates/altcanton-model/src/fieldmap.rs`, `transaction.rs`, `lib.rs`.
- `crates/altcanton-proto/proto/transaction.proto`, `src/codec.rs`.
- `crates/altcanton-execution/src/{host,interp,builder,reader,wire}.rs`.
- `crates/altcanton-store/src/{commit,reads}.rs`, `crates/altcanton-view/src/pipeline.rs`.
- Test payload sites across `altcanton-ledger`, `altcanton-validation`, `altcanton-proto`
  and `altcanton-view` (Task 11).
- The five guest crates and two library crates under `example-contracts/`.

---

# PR 1 — the payload vocabulary

Purely additive. Nothing consumes it yet, so the workspace stays green throughout.

### Task 1: The value types and the three sealed traits

**Files:**
- Create: `crates/altcanton-contract/src/payload.rs`
- Modify: `crates/altcanton-contract/src/lib.rs` (add `pub mod payload;` and re-exports)
- Test: `crates/altcanton-contract/src/payload.rs` (unit tests in the same file, matching this crate's style)

**Interfaces:**
- Consumes: nothing.
- Produces: `Scalar`, `ScalarLeaf`, `Leaf`, `Payload`, `PayloadScalar`, `PayloadInner`,
  `PayloadField`, `ToPayload`, `ChoiceResult`. Task 2's derive emits `impl ToPayload`.
  Task 6's `guest!` converts `Payload` to and from the generated bindings.

- [ ] **Step 1: Write the failing test**

Add to `crates/altcanton-contract/src/payload.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_none_field_writes_no_leaf_and_reads_back_as_none() {
        let some: Option<i64> = Some(7);
        let none: Option<i64> = None;
        assert_eq!(some.to_leaf(), Some(Scalar::Num(7)));
        assert_eq!(none.to_leaf(), None);
        assert_eq!(<Option<i64> as PayloadField>::from_leaf(None).unwrap(), None);
    }

    #[test]
    fn an_empty_vec_is_a_present_leaf_and_none_is_not() {
        let empty: Option<Vec<i64>> = Some(vec![]);
        assert_eq!(empty.to_leaf(), Some(Scalar::Items(vec![])));
        let absent: Option<Vec<i64>> = None;
        assert_eq!(absent.to_leaf(), None);
    }

    #[test]
    fn a_missing_leaf_for_a_required_field_is_an_error() {
        let got = <i64 as PayloadField>::from_leaf(None);
        assert_eq!(got.unwrap_err(), "missing field");
    }
}
```

- [ ] **Step 2: Run the test and watch it fail**

Run: `cargo test -p altcanton-contract --lib payload`
Expected: FAIL — `payload` module does not exist.

- [ ] **Step 3: Write the implementation**

Create `crates/altcanton-contract/src/payload.rs`:

```rust
//! The guest-side payload value, and the sealed traits that restrict what a
//! payload field may be.
//!
//! `altcanton-contract` cannot name `crate::bindings`, because that module belongs
//! to the guest crate. So it owns these types and `guest!` converts at the
//! boundary, the same reason `CodeRef` is built inside that expansion.

#[derive(Clone, Debug, PartialEq)]
pub enum ScalarLeaf { Boolean(bool), Num(i64), Text(String), Timestamp(i64) }

#[derive(Clone, Debug, PartialEq)]
pub enum Scalar { Boolean(bool), Num(i64), Text(String), Items(Vec<ScalarLeaf>), Timestamp(i64) }

#[derive(Clone, Debug, PartialEq)]
pub struct Leaf { pub path: String, pub val: Scalar }

#[derive(Clone, Debug, PartialEq)]
pub struct Payload {
    pub module: String,
    pub name: String,
    pub choice: Option<String>,
    pub leaves: Vec<Leaf>,
}

impl Payload {
    pub fn get(&self, path: &str) -> Option<&Scalar> {
        self.leaves.iter().find(|l| l.path == path).map(|l| &l.val)
    }
}

/// A party, distinct from `String` so an author cannot pass one for the other.
#[derive(Clone, Debug, PartialEq)]
pub struct PartyId(pub String);
/// A contract id, distinct from `String` for the same reason.
#[derive(Clone, Debug, PartialEq)]
pub struct ContractId(pub String);
/// Microseconds since the Unix epoch, UTC. An i64 of nanoseconds spans only
/// 1678 to 2262; micros span roughly plus or minus 292,000 years.
#[derive(Clone, Debug, PartialEq)]
pub struct Timestamp(pub i64);

mod sealed {
    pub trait Scalar {}
    pub trait Inner {}
    pub trait Field {}
}

/// One leaf value. No struct implements it, which is what makes a nested record
/// a compile error.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot appear in a contract payload",
    label = "not a payload type",
    note = "a payload field is bool, i64, String, PartyId, ContractId, Timestamp, Vec of those, or Option of those"
)]
pub trait PayloadScalar: sealed::Scalar + Sized {
    fn to_scalar(&self) -> Scalar;
    fn from_scalar(s: &Scalar) -> Result<Self, String>;
    fn to_leaf_scalar(&self) -> ScalarLeaf;
    fn from_leaf_scalar(s: &ScalarLeaf) -> Result<Self, String>;
}

/// May sit inside an `Option`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be nested inside Option or Vec in a payload",
    note = "a Neo4j list cannot hold null, and Some(None) is indistinguishable from None"
)]
pub trait PayloadInner: sealed::Inner + Sized {
    fn to_scalar(&self) -> Scalar;
    fn from_scalar(s: &Scalar) -> Result<Self, String>;
}

/// May be a payload field.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot appear in a contract payload",
    label = "not a payload type"
)]
pub trait PayloadField: sealed::Field + Sized {
    /// `None` writes no leaf. Absence is how an optional field says `None`.
    fn to_leaf(&self) -> Option<Scalar>;
    fn from_leaf(s: Option<&Scalar>) -> Result<Self, String>;
}

macro_rules! scalar_kind {
    ($t:ty, $var:ident, $to:expr, $from:expr) => {
        impl sealed::Scalar for $t {}
        impl PayloadScalar for $t {
            fn to_scalar(&self) -> Scalar { let f: fn(&$t) -> Scalar = $to; f(self) }
            fn from_scalar(s: &Scalar) -> Result<Self, String> {
                match s {
                    Scalar::$var(v) => { let g: fn(&_) -> $t = $from; Ok(g(v)) }
                    other => Err(format!("expected {}, found {:?}", stringify!($var), other)),
                }
            }
            fn to_leaf_scalar(&self) -> ScalarLeaf {
                // Disambiguated: this macro implements `to_scalar` for both
                // `PayloadScalar` and `PayloadInner` on the same type, so a bare
                // `self.to_scalar()` is E0034.
                match <$t as PayloadScalar>::to_scalar(self) {
                    Scalar::Boolean(b) => ScalarLeaf::Boolean(b),
                    Scalar::Num(n) => ScalarLeaf::Num(n),
                    Scalar::Text(t) => ScalarLeaf::Text(t),
                    Scalar::Timestamp(t) => ScalarLeaf::Timestamp(t),
                    Scalar::Items(_) => unreachable!("a PayloadScalar never lowers to Items"),
                }
            }
            fn from_leaf_scalar(s: &ScalarLeaf) -> Result<Self, String> {
                let widened = match s {
                    ScalarLeaf::Boolean(b) => Scalar::Boolean(*b),
                    ScalarLeaf::Num(n) => Scalar::Num(*n),
                    ScalarLeaf::Text(t) => Scalar::Text(t.clone()),
                    ScalarLeaf::Timestamp(t) => Scalar::Timestamp(*t),
                };
                <$t as PayloadScalar>::from_scalar(&widened)
            }
        }
        // A scalar is also an inner type and a field type.
        impl sealed::Inner for $t {}
        impl PayloadInner for $t {
            fn to_scalar(&self) -> Scalar { <$t as PayloadScalar>::to_scalar(self) }
            fn from_scalar(s: &Scalar) -> Result<Self, String> { <$t as PayloadScalar>::from_scalar(s) }
        }
        impl sealed::Field for $t {}
        impl PayloadField for $t {
            fn to_leaf(&self) -> Option<Scalar> { Some(<$t as PayloadScalar>::to_scalar(self)) }
            fn from_leaf(s: Option<&Scalar>) -> Result<Self, String> {
                match s {
                    Some(v) => <$t as PayloadScalar>::from_scalar(v),
                    None => Err("missing field".to_string()),
                }
            }
        }
    };
}

scalar_kind!(bool, Boolean, |v| Scalar::Boolean(*v), |v: &bool| *v);
scalar_kind!(i64, Num, |v| Scalar::Num(*v), |v: &i64| *v);
scalar_kind!(String, Text, |v: &String| Scalar::Text(v.clone()), |v: &String| v.clone());

impl sealed::Scalar for PartyId {}
impl PayloadScalar for PartyId {
    fn to_scalar(&self) -> Scalar { Scalar::Text(self.0.clone()) }
    fn from_scalar(s: &Scalar) -> Result<Self, String> {
        match s { Scalar::Text(t) => Ok(PartyId(t.clone())), other => Err(format!("expected Text, found {other:?}")) }
    }
    fn to_leaf_scalar(&self) -> ScalarLeaf { ScalarLeaf::Text(self.0.clone()) }
    fn from_leaf_scalar(s: &ScalarLeaf) -> Result<Self, String> {
        match s { ScalarLeaf::Text(t) => Ok(PartyId(t.clone())), other => Err(format!("expected Text, found {other:?}")) }
    }
}
impl sealed::Inner for PartyId {}
impl PayloadInner for PartyId {
    fn to_scalar(&self) -> Scalar { <PartyId as PayloadScalar>::to_scalar(self) }
    fn from_scalar(s: &Scalar) -> Result<Self, String> { <PartyId as PayloadScalar>::from_scalar(s) }
}
impl sealed::Field for PartyId {}
impl PayloadField for PartyId {
    fn to_leaf(&self) -> Option<Scalar> { Some(<PartyId as PayloadScalar>::to_scalar(self)) }
    fn from_leaf(s: Option<&Scalar>) -> Result<Self, String> {
        match s { Some(v) => <PartyId as PayloadScalar>::from_scalar(v), None => Err("missing field".to_string()) }
    }
}

// `ContractId` and `Timestamp` repeat the `PartyId` block exactly, with
// `Scalar::Text` for `ContractId` and `Scalar::Timestamp` for `Timestamp`.
// Write them out; a macro over three shapes is harder to read than three blocks.

// A `Vec` of scalars is one `items` leaf. Its element must be a `PayloadScalar`,
// which is what makes `Vec<Vec<T>>` and `Vec<Option<T>>` compile errors.
impl<T: PayloadScalar> sealed::Inner for Vec<T> {}
impl<T: PayloadScalar> PayloadInner for Vec<T> {
    fn to_scalar(&self) -> Scalar { Scalar::Items(self.iter().map(|v| v.to_leaf_scalar()).collect()) }
    fn from_scalar(s: &Scalar) -> Result<Self, String> {
        match s {
            Scalar::Items(xs) => xs.iter().map(T::from_leaf_scalar).collect(),
            other => Err(format!("expected Items, found {other:?}")),
        }
    }
}
impl<T: PayloadScalar> sealed::Field for Vec<T> {}
impl<T: PayloadScalar> PayloadField for Vec<T> {
    fn to_leaf(&self) -> Option<Scalar> { Some(<Vec<T> as PayloadInner>::to_scalar(self)) }
    fn from_leaf(s: Option<&Scalar>) -> Result<Self, String> {
        match s { Some(v) => <Vec<T> as PayloadInner>::from_scalar(v), None => Err("missing field".to_string()) }
    }
}

// `Option` is a field type only, never an inner one. That is what makes
// `Option<Option<T>>` and `Vec<Option<T>>` compile errors.
impl<T: PayloadInner> sealed::Field for Option<T> {}
impl<T: PayloadInner> PayloadField for Option<T> {
    fn to_leaf(&self) -> Option<Scalar> { self.as_ref().map(|v| v.to_scalar()) }
    fn from_leaf(s: Option<&Scalar>) -> Result<Self, String> {
        match s { Some(v) => T::from_scalar(v).map(Some), None => Ok(None) }
    }
}

/// A struct the derive has processed.
pub trait ToPayload: Sized {
    fn leaves(&self) -> Vec<Leaf>;
    fn from_leaves(p: &Payload) -> Result<Self, String>;
}

/// What a choice returns. `()` emits nothing; any payload field emits one leaf
/// named `result`.
pub trait ChoiceResult: Sized {
    fn to_leaves(&self) -> Vec<Leaf>;
    fn from_leaves(leaves: &[Leaf]) -> Result<Self, String>;
}

/// The single leaf name a bare (non-struct) choice result uses. Fixed here so two
/// implementations cannot disagree.
pub const RESULT_LEAF: &str = "result";

impl ChoiceResult for () {
    fn to_leaves(&self) -> Vec<Leaf> { Vec::new() }
    fn from_leaves(_: &[Leaf]) -> Result<Self, String> { Ok(()) }
}

// Explicit impls, not a blanket `impl<T: PayloadField> ChoiceResult for T`.
// A blanket would overlap the `()` impl, because coherence cannot prove that
// `()` is not a `PayloadField`. The spike hit this shape of problem once with
// PayloadField itself.
macro_rules! choice_result {
    ($($t:ty),*) => { $(
        impl ChoiceResult for $t {
            fn to_leaves(&self) -> Vec<Leaf> {
                match <$t as PayloadField>::to_leaf(self) {
                    Some(v) => vec![Leaf { path: RESULT_LEAF.to_string(), val: v }],
                    None => Vec::new(),
                }
            }
            fn from_leaves(leaves: &[Leaf]) -> Result<Self, String> {
                <$t as PayloadField>::from_leaf(
                    leaves.iter().find(|l| l.path == RESULT_LEAF).map(|l| &l.val))
            }
        }
    )* };
}

choice_result!(bool, i64, String, PartyId, ContractId, Timestamp);
choice_result!(Option<bool>, Option<i64>, Option<String>, Option<PartyId>, Option<ContractId>, Option<Timestamp>);
choice_result!(Vec<bool>, Vec<i64>, Vec<String>, Vec<PartyId>, Vec<ContractId>, Vec<Timestamp>);
```

**`ChoiceResult` covers a fixed list on purpose.** A result type outside that list is a
compile error naming the missing impl. Every result in the repo is `()` or `ContractId`, so
the list is generous already. Extend it in `payload.rs` if a contract needs more.

- [ ] **Step 4: Wire the module in**

In `crates/altcanton-contract/src/lib.rs`, beside the existing `mod guest;`:

```rust
pub mod payload;
pub use payload::{
    ChoiceResult, ContractId, Leaf, PartyId, Payload, PayloadField, PayloadInner,
    PayloadScalar, Scalar, ScalarLeaf, Timestamp, ToPayload, RESULT_LEAF,
};
```

- [ ] **Step 5: Run the tests and watch them pass**

Run: `cargo test -p altcanton-contract --lib payload`
Expected: PASS, three tests.

- [ ] **Step 6: Prove each test can fail**

Change `Option::to_leaf` to return `Some(Scalar::Num(0))` for `None`. Run the tests. Expect
`a_none_field_writes_no_leaf_and_reads_back_as_none` to fail and name the wrong value.
Restore the line and confirm the tests pass again. A test that cannot fail proves nothing.

- [ ] **Step 7: Commit**

```bash
git add crates/altcanton-contract/src/payload.rs crates/altcanton-contract/src/lib.rs
git commit -m "feat(contract): add the payload value and its three sealed traits

The tiers are what enforce the rules. A Vec element must be a
PayloadScalar, so Vec<Vec<T>> cannot compile. Option is a field type
only, so Option<Option<T>> and Vec<Option<T>> cannot either. No struct
is a PayloadScalar, so a nested record cannot.

Option<Vec<T>> is deliberately allowed: None writes no property and
Some(vec![]) writes an empty list property, so the two stay distinct."
```

### Task 2: The field-aware derive

**Files:**
- Modify: `crates/altcanton-contract-macros/src/lib.rs`
- Test: `crates/altcanton-contract-macros/src/lib.rs` (unit tests, matching the existing `dispatch` tests)

**Interfaces:**
- Consumes: Task 1's `PayloadField`, `ToPayload`, `Leaf`, `Payload`.
- Produces: `#[derive(Payload)]`, re-exported from `altcanton-contract` under its own name.
  Task 8's example contracts use it.

- [ ] **Step 1: Write the failing test**

Append to the existing `#[cfg(test)] mod tests` in `crates/altcanton-contract-macros/src/lib.rs`:

```rust
#[test]
fn a_unit_struct_derives_and_emits_no_leaf() {
    let out = payload_impl(syn::parse_quote! { pub struct Archive; }).unwrap().to_string();
    assert!(out.contains("impl :: altcanton_contract :: ToPayload for Archive"), "{out}");
    assert_eq!(out.matches("assert_field ::").count(), 0, "{out}");
}

#[test]
fn derive_rejects_a_tuple_struct_because_a_leaf_needs_a_name() {
    let out = payload_impl(syn::parse_quote! { pub struct Wrong(i64); })
        .unwrap_err()
        .to_compile_error()
        .to_string();
    assert!(out.contains("named fields"), "{out}");
}

#[test]
fn derive_emits_one_assertion_and_one_leaf_per_field() {
    let out = payload_impl(syn::parse_quote! {
        pub struct Iou { pub owner: String, pub amount: i64 }
    }).unwrap().to_string();
    // Count the call form. The bare identifier appears twice per field — once
    // declaring the local fn, once calling it — so counting it would pin an
    // implementation detail rather than "one assertion per field".
    assert_eq!(out.matches("assert_field ::").count(), 2, "{out}");
    assert!(out.contains("\"owner\""), "{out}");
    assert!(out.contains("\"amount\""), "{out}");
}
```

- [ ] **Step 2: Run the tests and watch them fail**

Run: `cargo test -p altcanton-contract-macros derive_`
Expected: FAIL — `payload_impl` is not defined.

- [ ] **Step 3: Write the implementation**

Append to `crates/altcanton-contract-macros/src/lib.rs`:

```rust
/// Derives the payload conversion from a struct's Rust field types, and asserts
/// that each field's type is a legal payload field.
#[proc_macro_derive(Payload)]
pub fn derive_payload(item: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = syn::parse_macro_input!(item as syn::DeriveInput);
    payload_impl(input).unwrap_or_else(Error::into_compile_error).into()
}

fn payload_impl(input: syn::DeriveInput) -> Result<TokenStream, Error> {
    let name = &input.ident;
    let syn::Data::Struct(data) = &input.data else {
        return Err(Error::new(input.ident.span(), "a payload must be a struct"));
    };
    // The struct's own shape is checked here rather than by a trait bound. The
    // derive sees its own item, so no type alias can hide its shape.
    // A generic struct is rejected, for the reason `derived_name` rejects a generic
    // template: a payload's identity is its field names and types, which is a wire
    // identity, and a type parameter has no wire meaning.
    // A unit struct and a fieldless struct are both fine. They were banned in an
    // earlier draft because serde could not deserialize a unit struct from the `{}`
    // the field map returned. This derive uses no serde and no JSON: it emits no
    // leaves and reconstructs the value from the type, so nothing is ambiguous.
    // A tuple struct is still rejected, because a leaf needs a field name.
    let empty = syn::punctuated::Punctuated::new();
    let fields = match &data.fields {
        syn::Fields::Named(f) => &f.named,
        syn::Fields::Unit => &empty,
        syn::Fields::Unnamed(_) => return Err(Error::new(
            input.ident.span(),
            "a payload must have named fields: a leaf needs a name, and a tuple field has none",
        )),
    };

    let mut asserts = Vec::new();
    let mut writes = Vec::new();
    let mut reads = Vec::new();
    for f in fields {
        let id = f.ident.as_ref().expect("named");
        let ty = &f.ty;
        // No dot check: `f.ident` is a `syn::Ident`, which cannot contain one.
        let path = syn::ext::IdentExt::unraw(id).to_string();
        // `unraw` matters: a raw identifier such as `r#type` would otherwise reach the
        // wire as the literal path "r#type", which passes every host check the design
        // specifies and lands in Neo4j as a property nobody meant. A `syn::Ident` cannot
        // contain a dot, so no dot check is needed — but it can be raw.
        asserts.push(quote! {
            const _: fn() = || {
                fn assert_field<T: ::altcanton_contract::PayloadField>() {}
                assert_field::<#ty>();
            };
        });
        writes.push(quote! {
            if let Some(v) = ::altcanton_contract::PayloadField::to_leaf(&self.#id) {
                out.push(::altcanton_contract::Leaf { path: #path.to_string(), val: v });
            }
        });
        reads.push(quote! {
            #id: <#ty as ::altcanton_contract::PayloadField>::from_leaf(p.get(#path))
                .map_err(|e| ::std::format!("field `{}`: {}", #path, e))?,
        });
    }

    let ctor = match &data.fields {
        syn::Fields::Unit => quote! { Self },
        _ => quote! { Self { #(#reads)* } },
    };

    Ok(quote! {
        #(#asserts)*
        impl ::altcanton_contract::ToPayload for #name {
            fn leaves(&self) -> ::std::vec::Vec<::altcanton_contract::Leaf> {
                let mut out = ::std::vec::Vec::new();
                #(#writes)*
                out
            }
            fn from_leaves(p: &::altcanton_contract::Payload)
                -> ::std::result::Result<Self, ::std::string::String>
            {
                Ok(#ctor)
            }
        }
        // A derived struct is also usable as a choice result, so a result may
        // carry more than one value. `ChoiceResult` cannot be blanket-implemented
        // for `ToPayload` types, because that would overlap the scalar impls.
        impl ::altcanton_contract::ChoiceResult for #name {
            fn to_leaves(&self) -> ::std::vec::Vec<::altcanton_contract::Leaf> {
                ::altcanton_contract::ToPayload::leaves(self)
            }
            fn from_leaves(leaves: &[::altcanton_contract::Leaf])
                -> ::std::result::Result<Self, ::std::string::String>
            {
                let p = ::altcanton_contract::Payload {
                    module: ::std::string::String::new(),
                    name: ::std::string::String::new(),
                    choice: ::std::option::Option::None,
                    leaves: leaves.to_vec(),
                };
                <Self as ::altcanton_contract::ToPayload>::from_leaves(&p)
            }
        }
    })
}
```

- [ ] **Step 4: Re-export the derive**

In `crates/altcanton-contract/src/lib.rs`, extend the existing re-export line:

```rust
// No alias needed: a derive lives in the macro namespace and the `Payload` struct in
// the type namespace, exactly as serde ships trait `Serialize` beside derive `Serialize`.
pub use altcanton_contract_macros::{choice, template, Payload};
```

- [ ] **Step 5: Run the tests and watch them pass**

Run: `cargo test -p altcanton-contract-macros derive_`
Expected: PASS, three tests.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-contract-macros/src/lib.rs crates/altcanton-contract/src/lib.rs
git commit -m "feat(macros): derive a payload from a struct's Rust field types

Two layers, split by what each can see. The trait bound catches field
types and resolves an alias, which a macro reading tokens cannot. The
derive's own check catches the struct's shape, which is sound because
the derive sees its own item."
```

### Task 3: A `trybuild` case per ban

**Files:**
- Create: `crates/altcanton-contract/tests/ui/payload_tuple_struct.rs`,
  `payload_float.rs`, `payload_float_alias.rs`,
  `payload_u64.rs`, `payload_map.rs`, `payload_nested_option.rs`,
  `payload_vec_of_option.rs`, `payload_vec_of_vec.rs`, `payload_nested_record.rs`,
  `payload_downstream_impl.rs`
- Modify: `crates/altcanton-contract/tests/compile_fail.rs` (the existing harness)

**Interfaces:**
- Consumes: Tasks 1 and 2.
- Produces: nothing. This task only proves the bans.

- [ ] **Step 1: Write the first case**

Create `crates/altcanton-contract/tests/ui/payload_float.rs`:

```rust
use altcanton_contract::Payload;

#[derive(Payload)]
pub struct Bad { pub rate: f64 }

fn main() {}
```

**Four things the case files must get right**, found while executing this plan:

- **The harness needs no edit.** `tests/compile_fail.rs` globs `tests/ui/*.rs`. Its **doc
  comment** is the only change there: it maps the existing `guard*` and `form*` families and
  gains a `payload*` one. **Do not add a count** — that file says a number in its prose went
  stale four times, once per case added.
- **Every case opens with a `//!` block** saying which rule it defends and what would go
  wrong if that rule vanished. See `tests/ui/guard2_duplicate_template_key.rs` for the style.
- **No `#[path = "support/bindings.rs"]` line.** Unlike the `guard*` cases, these exercise
  only the derive and the traits, never the dispatch table.
- **`payload_downstream_impl.rs` must supply both method bodies.** `PayloadField` declares
  `to_leaf` and `from_leaf`, so an empty impl fails twice: E0046 for the missing items and
  E0277 for the sealed supertrait. Left empty, its `.stderr` pins "you forgot two methods",
  which any trait produces and which stays green even if the seal is deleted. The case exists
  to prove an author outside the crate cannot opt a type back in.

- [ ] **Step 2: Write the remaining cases**

Each is the same three lines with a different field or shape:

| File | Body |
|---|---|
| `payload_tuple_struct.rs` | `pub struct Bad(i64);` |
| `payload_float_alias.rs` | `pub type Money = f64;` then `pub rate: Money` |
| `payload_u64.rs` | `pub n: u64` |
| `payload_map.rs` | `pub m: std::collections::HashMap<String, i64>` |
| `payload_nested_option.rs` | `pub x: Option<Option<String>>` |
| `payload_vec_of_option.rs` | `pub x: Vec<Option<String>>` |
| `payload_vec_of_vec.rs` | `pub x: Vec<Vec<i64>>` |
| `payload_nested_record.rs` | a second `#[derive(Payload)] struct Inner { pub a: i64 }`, then `pub inner: Inner` |
| `payload_downstream_impl.rs` | `pub struct Sneaky(f64);` then `impl altcanton_contract::PayloadField for Sneaky {}` |

- [ ] **Step 3: Generate the expected output and read the diff**

Run: `TRYBUILD=overwrite cargo test -p altcanton-contract --test compile_fail`
Then: `git diff crates/altcanton-contract/tests/ui/`

**Read every `.stderr` before staging it.** Confirm `payload_float_alias.stderr` names
`f64` rather than `Money` — that is the whole reason the bound exists rather than a
syntactic check. Confirm `payload_downstream_impl.stderr` names the **sealed** supertrait,
not the orphan rule. This repo has confused those two before.

- [ ] **Step 4: Run the harness**

Run: `cargo test -p altcanton-contract --test compile_fail`
Expected: PASS. All cases share one `#[test]`, so the test count does not move.

- [ ] **Step 5: Prove the cases can fail**

Remove the `assert_field` emission from Task 2's derive. Run the harness. Expect the
field-type cases to go red and the tuple-struct case to stay green. Restore it and confirm
green.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-contract/tests/ui crates/altcanton-contract/tests/compile_fail.rs
git commit -m "test(contract): pin every payload rejection

Ten cases, one per ban. The alias case is the one that matters: it
names f64 while pointing at Money, which a syntactic check in the derive
could not do. The downstream case fails on the sealed supertrait rather
than the orphan rule."
```

**PR 1 ends here.** Run the five test groups, confirm green, and open the PR.

---

# PR 2 — the boundary

**Atomic.** The WIT edit breaks the host and every guest in the same commit, so this PR is
green only at its end. Commit each task anyway; the branch is not expected to build until
Task 10.

### Task 4: The WIT world

**Files:**
- Modify: `crates/altcanton-execution/wit/contract.wit`

**Interfaces:**
- Produces: `scalar-leaf`, `scalar`, `leaf`, `payload` for both `bindgen!` and
  `cargo-component`. Tasks 5 to 8 consume the generated forms.

- [ ] **Step 1: Replace the world**

The full file, which was built and verified with `cargo component` before this plan was
written:

```wit
package alt:contract@0.1.0;

interface ledger {
  /// Names one template: the package that defines it, and its name in that package.
  record code-ref { module: string, name: string }

  /// A scalar that may sit inside a list. WIT forbids recursive types, so a list
  /// element cannot be a `scalar`; this variant holds the non-list cases.
  variant scalar-leaf { boolean(bool), num(s64), text(string), timestamp(s64) }

  /// A payload leaf's value.
  variant scalar {
    boolean(bool), num(s64), text(string), items(list<scalar-leaf>), timestamp(s64),
  }

  /// One leaf of a flat payload. `path` is a single field name and carries no dot.
  record leaf { path: string, val: scalar }

  /// A payload, naming the type it was built from. A choice payload carries its
  /// template's code ref and sets `choice`.
  record payload { code: code-ref, choice: option<string>, leaves: list<leaf> }

  create: func(args: payload) -> string;
  fetch: func(cid: string) -> result<payload, string>;
  exercise: func(cid: string, choice: string, arg: payload) -> result<list<leaf>, string>;
  log: func(msg: string);
}

world contract {
  use ledger.{code-ref, payload, leaf};
  import ledger;
  export exercise-choice: func(code: code-ref, contract-arg: payload, choice: string, choice-arg: payload) -> result<list<leaf>, string>;
  export signatories: func(code: code-ref, contract-arg: payload) -> result<list<string>, string>;
  export observers: func(code: code-ref, contract-arg: payload) -> result<list<string>, string>;
  export controllers: func(code: code-ref, contract-arg: payload, choice: string, choice-arg: payload) -> result<list<string>, string>;
  export choice-observers: func(code: code-ref, contract-arg: payload, choice: string, choice-arg: payload) -> result<list<string>, string>;
  export consuming: func(code: code-ref, choice: string) -> result<bool, string>;
  export precond: func(code: code-ref, contract-arg: payload) -> result<_, string>;
}
```

**`create` takes no `code-ref`.** It is an import, so the payload is the only thing naming
the template. A second parameter there would invent a disagreement rather than detect one.
The exports keep theirs, because the host resolved a code ref independently and the two can
genuinely disagree.

- [ ] **Step 2: Prove it parses**

Run: `cd example-contracts/counter && cargo component build --release 2>&1 | head -20`
Expected: bindings generate, then Rust errors from the unconverted guest. A WIT parse error
would appear before any Rust error.

- [ ] **Step 3: Commit**

```bash
git add crates/altcanton-execution/wit/contract.wit
git commit -m "feat(wit): carry typed payloads and typed results

All 14 list<u8> positions become typed: 12 payloads, and the two result
returns as leaf lists. create drops its code-ref parameter because it is
an import, where the payload is the only source."
```

### Task 5: The two hand-written stand-in bindings

**Files:**
- Modify: `crates/altcanton-contract/src/bindings.rs`
- Modify: `crates/altcanton-contract/tests/ui/support/bindings.rs`

**Interfaces:**
- Consumes: Task 4's WIT.
- Produces: the module `guest!` expands against in `altcanton-contract`'s own tests and in
  the `trybuild` cases.

- [ ] **Step 1: Mirror the new WIT in both files**

Both stand in for what `cargo component` generates. Give each the same shapes Task 4 declares: `CodeRef`, `ScalarLeaf`,
`Scalar`, `Leaf` and `Payload`. Each also needs a `Guest` trait whose seven methods take
`Payload`, and which returns `Vec<Leaf>` wherever the WIT says `list<leaf>`.

**These are the files the spec calls the expensive part.** A stale stand-in compiles green
and fails only inside a real guest, so `just build-contracts` in Task 10 is the only thing
that catches drift.

- [ ] **Step 2: Check both stand-ins against the WIT, field by field**

There is no test that can catch a mismatch here, which is the point. Read
`crates/altcanton-execution/wit/contract.wit` beside each file and confirm every record
field and every variant case matches, including order. `just build-contracts` in Task 10 is
the only thing that will catch a mistake, and that does not happen until Task 10.

- [ ] **Step 3: Commit**

```bash
git add crates/altcanton-contract/src/bindings.rs crates/altcanton-contract/tests/ui/support/bindings.rs
git commit -m "refactor(contract): move both stand-in bindings to the typed world"
```

### Task 6: `guest!`, the `Ledger` trait and the helpers

**Files:**
- Modify: `crates/altcanton-contract/src/lib.rs`
- Modify: `crates/altcanton-contract/src/guest.rs`
- Modify: `crates/altcanton-contract/Cargo.toml` (serde becomes a dev-dependency)

**Interfaces:**
- Consumes: Tasks 1, 4, 5.
- Produces: `payload_of`, `choice_payload`, `create_args`, `exercise_args`, and the seven
  dispatch functions. Task 8's contracts and PR 3's tests use them.

- [ ] **Step 1: Change the traits and helpers**

In `crates/altcanton-contract/src/lib.rs`:

```rust
pub trait Ledger {
    fn create(&self, args: &Payload) -> String;
    fn fetch(&self, cid: &str) -> Result<Payload, String>;
    fn exercise(&self, cid: &str, choice: &str, arg: &Payload) -> Result<Vec<Leaf>, String>;
    fn log(&self, msg: &str);
}

// `Party` is now `PartyId`, not `String`. Without that an author who typed a
// field as PartyId could not return it here.
pub type Party = PartyId;

pub trait Template: ToPayload {
    const MODULE: &'static str;
    const NAME: &'static str;
    fn signatories(&self) -> Vec<Party>;
    fn observers(&self) -> Vec<Party> { Vec::new() }
    fn precond(&self) -> Result<(), String> { Ok(()) }
}

pub trait Choice: ToPayload {
    type Tpl: Template;
    type Result: ChoiceResult;
    const NAME: &'static str;
    const CONSUMING: bool;
    fn controllers(&self, tpl: &Self::Tpl) -> Vec<Party>;
    fn choice_observers(&self, _tpl: &Self::Tpl) -> Vec<Party> { Vec::new() }
    fn exercise(self, ledger: &dyn Ledger, tpl: Self::Tpl) -> Result<Self::Result, String>;
}

/// A template's payload: its leaves, named by its own code ref.
pub fn payload_of<T: Template>(tpl: &T) -> Payload {
    Payload { module: T::MODULE.into(), name: T::NAME.into(), choice: None, leaves: tpl.leaves() }
}

/// A choice argument's payload: its leaves, named by its **template's** code ref
/// and its own choice name. That pairing is what issue #40 says is missing.
pub fn choice_payload<C: Choice>(arg: &C) -> Payload {
    Payload {
        module: <C::Tpl as Template>::MODULE.into(),
        name: <C::Tpl as Template>::NAME.into(),
        choice: Some(<C as Choice>::NAME.into()),
        leaves: arg.leaves(),
    }
}

pub fn create<T: Template>(l: &dyn Ledger, tpl: &T) -> String { l.create(&payload_of(tpl)) }
pub fn fetch<T: Template>(l: &dyn Ledger, cid: &str) -> Result<T, String> {
    T::from_leaves(&l.fetch(cid)?)
}
pub fn exercise<C: Choice>(l: &dyn Ledger, cid: &str, arg: &C) -> Result<C::Result, String> {
    let leaves = l.exercise(cid, <C as Choice>::NAME, &choice_payload(arg))?;
    <C::Result as ChoiceResult>::from_leaves(&leaves)
}

/// Builds a client's command from a template type, through a constructor the caller
/// supplies.
///
/// The closure is not decoration. `altcanton-contract` is a **dev**-dependency of
/// `altcanton-execution`, so this crate cannot name `Command` or `CodeRef`. The caller
/// has both crates and passes the constructor in.
///
/// It is also what closes #44. Every part arrives in one call, derived from one `T`, so
/// a client never holds a code ref and an argument set separately and cannot pair one
/// template's ref with another's values.
pub fn create_args<T: Template, R>(
    tpl: &T, make: impl FnOnce(&'static str, &'static str, Vec<Leaf>) -> R,
) -> R {
    make(T::MODULE, T::NAME, tpl.leaves())
}

/// The same, for a choice. It passes the **template's** module and name beside the
/// choice's own name, which is the pairing issue #40 says is missing.
pub fn exercise_args<C: Choice, R>(
    arg: &C, make: impl FnOnce(&'static str, &'static str, &'static str, Vec<Leaf>) -> R,
) -> R {
    make(
        <C::Tpl as Template>::MODULE,
        <C::Tpl as Template>::NAME,
        <C as Choice>::NAME,
        arg.leaves(),
    )
}

pub fn tpl_signatories<T: Template>(ca: &Payload) -> Result<Vec<Party>, String> {
    Ok(T::from_leaves(ca)?.signatories())
}
pub fn tpl_observers<T: Template>(ca: &Payload) -> Result<Vec<Party>, String> {
    Ok(T::from_leaves(ca)?.observers())
}
pub fn tpl_precond<T: Template>(ca: &Payload) -> Result<(), String> {
    T::from_leaves(ca)?.precond()
}
pub fn choice_controllers<C: Choice>(ca: &Payload, a: &Payload) -> Result<Vec<Party>, String> {
    let tpl = <C::Tpl as ToPayload>::from_leaves(ca)?;
    Ok(C::from_leaves(a)?.controllers(&tpl))
}
pub fn choice_observers_of<C: Choice>(ca: &Payload, a: &Payload) -> Result<Vec<Party>, String> {
    let tpl = <C::Tpl as ToPayload>::from_leaves(ca)?;
    Ok(C::from_leaves(a)?.choice_observers(&tpl))
}
pub fn choice_consuming<C: Choice>() -> bool { C::CONSUMING }
pub fn run_choice<C: Choice>(l: &dyn Ledger, ca: &Payload, a: &Payload) -> Result<Vec<Leaf>, String> {
    let tpl = <C::Tpl as ToPayload>::from_leaves(ca)?;
    Ok(C::from_leaves(a)?.exercise(l, tpl)?.to_leaves())
}
```

Delete `encode` and `decode`. Move `serde` and `serde_json` to `[dev-dependencies]`.

- [ ] **Step 2: Add the conversion to `guest!`**

`altcanton-contract` cannot name `crate::bindings`, so the expansion converts. Add a private
module inside the macro body that maps each of `ScalarLeaf`, `Scalar`, `Leaf` and `Payload`
between `$crate::` and `crate::bindings::alt::contract::ledger::`, in both directions. The
spike wrote this at about 90 lines; it is mechanical and every arm is a one-to-one variant
map.

- [ ] **Step 3: Change the seven dispatch signatures**

Each `Vec<u8>` payload parameter becomes `crate::bindings::Payload`, converted on entry with
the module from Step 2. `exercise_choice` returns `Vec<crate::bindings::Leaf>`.

**Two conversions are easy to miss.** The four party-returning exports declare
`result<list<string>, string>` in the WIT, while the helpers now return `Vec<PartyId>`. The
expansion maps `PartyId` to `String` on the way out. And `run_choice` returns
`Vec<$crate::Leaf>`, which the expansion converts to `Vec<crate::bindings::Leaf>`.

- [ ] **Step 4: Prove the crate still builds and its tests pass**

Run: `cargo test -p altcanton-contract`
Expected: PASS. Its test module uses the stand-in bindings from Task 5.

- [ ] **Step 5: Commit**

```bash
git add crates/altcanton-contract
git commit -m "feat(contract): type the author surface end to end

Ledger, Template and Choice carry payloads. Choice gains an associated
Result, so no byte channel is left. create_args and exercise_args return
one payload instead of a crossable pair, which closes #44, and a choice
Command::Exercise carries the choice's template, and the
interpreter rejects one whose resolved target disagrees, which closes #40."
```

### Task 7: The model

**Files:**
- Modify: `crates/altcanton-model/src/fieldmap.rs`, `src/transaction.rs`, `src/lib.rs`

- [ ] **Step 1: Delete the JSON machinery**

Remove `lower`, `flatten`, `scalar_of`, `is_scalar`, `join`, `to_json`, `insert`,
`as_index`, `scalar_to_json`, `MAX_ARRAY_INDEX` and `LoweringError` with its `Display` and
`Error` impls. Keep `Scalar`, `FieldMap`, `canonical_bytes` and the `put_*` helpers.

- [ ] **Step 2: Add `Timestamp` and the `fm!` builder**

```rust
#[derive(Clone, PartialEq, Debug)]
pub enum Scalar { Int(i64), Bool(bool), Str(String), List(Vec<Scalar>), Timestamp(i64) }

/// A payload: flat field names to scalars. Names carry no dots, because payloads
/// do not nest.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct FieldMap(pub std::collections::BTreeMap<String, Scalar>);

/// Builds a `FieldMap` literal: `fm!{"owner" => "alice", "count" => 4}`.
#[macro_export]
macro_rules! fm {
    () => { $crate::fieldmap::FieldMap::default() };
    ($($k:expr => $v:expr),+ $(,)?) => {{
        let mut m = ::std::collections::BTreeMap::new();
        $(m.insert($k.to_string(), $crate::fieldmap::Scalar::from($v));)+
        $crate::fieldmap::FieldMap(m)
    }};
}

impl From<i64> for Scalar { fn from(v: i64) -> Self { Scalar::Int(v) } }
impl From<bool> for Scalar { fn from(v: bool) -> Self { Scalar::Bool(v) } }
impl From<&str> for Scalar { fn from(v: &str) -> Self { Scalar::Str(v.to_string()) } }
impl From<String> for Scalar { fn from(v: String) -> Self { Scalar::Str(v) } }

// No `From<i64>` for Timestamp: i64 already means Int. A test that wants a
// timestamp writes `Scalar::Timestamp(micros)` directly.
```

Add the `Timestamp` arm to `put_scalar` with tag `0x05`:

```rust
Scalar::Timestamp(t) => { out.push(0x05); out.extend_from_slice(&t.to_be_bytes()); }
```

- [ ] **Step 3: Change the transaction tree**

In `transaction.rs`, `Create.arguments` and `Exercise.argument` become
`crate::fieldmap::FieldMap`. Remove `Serialize` and `Deserialize` from `Transaction`,
`Create`, `Exercise`, `Fetch` and `Action`, and drop the now-unused `use serde::...`.

**Check whether `FieldMap` needs serde derives at all.** The spike added them only because
the tree derived them. With the tree's gone, it may need none.

- [ ] **Step 4: Rewrite the id tests**

`crates/altcanton-model/src/ids.rs` pins a literal hash and its helper calls `lower`. Rewrite
the helper to build a `FieldMap` with `fm!`, run the test, and re-pin the literal from the
new output. **Read the new value before staging it.** A changed hash has two causes, and one of them
is an input that changed in a way you did not intend.

- [ ] **Step 5: Prove the crate builds and its tests pass**

Run: `cargo test -p altcanton-model`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/altcanton-model
git commit -m "refactor(model): delete the JSON machinery, type the payload field

126 of 166 production lines in fieldmap.rs existed only to convert JSON
to and from the field map. The tree loses its serde derives too: nothing
serialized those types, the client-facing wire is protobuf, and Debug
still prints a tree.

Contract ids change, because canonical_bytes gains a timestamp tag. That
is free while every docker run uses --rm with no volume."
```

### Task 8: The protobuf codec

**Files:**
- Modify: `crates/altcanton-proto/proto/transaction.proto`, `src/codec.rs`

- [ ] **Step 1: Add the timestamp variant**

In `transaction.proto`'s `Value` oneof: `int64 timestamp = 5;`

- [ ] **Step 2: Make the conversion structural and the encode path infallible**

`args_to_proto` takes a `&FieldMap` and returns `Vec<tx::FieldEntry>` with no `Result`.
`proto_to_args` returns a `FieldMap`. Both gain a timestamp arm:

```rust
// in scalar_to_proto
Scalar::Timestamp(t) => tx::value::V::Timestamp(*t),
// in proto_to_scalar
tx::value::V::Timestamp(t) => Scalar::Timestamp(*t),
``` `encode`, `encode_bytes` and `action_to_proto` lose
their `Result` entirely: lowering was the only thing that could reject, and the payload
traits now reject at compile time.

- [ ] **Step 3: Prove it**

Run: `cargo test -p altcanton-proto`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add crates/altcanton-proto
git commit -m "refactor(proto): map the field map straight to the wire

Encoding becomes infallible. It returned a Result only because lowering
could reject a float or an oversized int."
```

### Task 9: The host, the store and the view

**Files:**
- Modify: `crates/altcanton-execution/src/{wire,host,interp,builder,reader}.rs`
- Modify: `crates/altcanton-store/src/{commit,reads}.rs`
- Modify: `crates/altcanton-view/src/pipeline.rs`
- Modify: `crates/altcanton-store/Cargo.toml` (chrono becomes a direct dependency)

**Interfaces:**
- Produces: `wire::payload_from_wit`, `wire::payload_to_wit`. `interp::do_fetch` returns
  `(CodeRef, FieldMap)`. `Command::Create.args` and `Command::Exercise.arg` are `FieldMap`.

- [ ] **Step 1: Write the failing validation test**

Create `crates/altcanton-execution/tests/payload_validation.rs`:

```rust
use altcanton_execution::host::ledger;
use altcanton_execution::interp::{Command, ExErr, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_execution::wire::{check_agreement, payload_from_wit};
use altcanton_model::{CodeRef, PartyId, Seed};
use std::rc::Rc;

// `ExErr` derives Debug and `Seed::ZERO` exists, both checked against the tree.

fn leaf(path: &str) -> ledger::Leaf {
    ledger::Leaf { path: path.into(), val: ledger::Scalar::Num(1) }
}
fn payload(leaves: Vec<ledger::Leaf>) -> ledger::Payload {
    ledger::Payload {
        code: ledger::CodeRef { module: "m".into(), name: "T".into() },
        choice: None,
        leaves,
    }
}

#[test]
fn a_duplicate_name_is_rejected_and_named() {
    let err = payload_from_wit(payload(vec![leaf("a"), leaf("a")])).unwrap_err();
    assert!(err.contains("`a` twice"), "{err}");
}

#[test]
fn an_empty_name_is_rejected() {
    let err = payload_from_wit(payload(vec![leaf("")])).unwrap_err();
    assert!(err.contains("empty name"), "{err}");
}

#[test]
fn a_dotted_name_is_rejected_because_payloads_are_flat() {
    let err = payload_from_wit(payload(vec![leaf("a.b")])).unwrap_err();
    assert!(err.contains("flat"), "{err}");
}

#[test]
fn a_payload_naming_another_template_is_rejected() {
    // The host resolved `m#T`; the payload claims `m#Other`. That is the wiring
    // bug the redundant export parameter exists to catch.
    let err = check_agreement(
        &CodeRef::new("m", "T"), &CodeRef::new("m", "Other"), None, None,
    ).unwrap_err();
    assert!(err.contains("m#T") && err.contains("m#Other"), "{err}");
}

#[test]
fn a_command_naming_the_wrong_template_is_rejected() {
    // The check fires straight after `resolve` and before any wasm call, so this
    // needs a reader and no component. That ordering is the point: a wrong-target
    // command never reaches contract code.
    let mut reader = InMemoryContracts::new();
    reader.insert("c0", CodeRef::new("token", "Token"),
                  altcanton_model::fm!{"owner" => "alice"}, &["alice"], &[]);
    let interp = Interpreter::new(vec![]).unwrap().with_reader(Rc::new(reader));
    let err = interp.run_commands(
        vec![PartyId("alice".into())],
        Seed::ZERO,
        &[Command::Exercise {
            target: "c0".into(),
            code_ref: CodeRef::new("market", "Listing"),   // wrong template
            choice: "Transfer".into(),
            arg: altcanton_model::fm!{},
        }],
    ).unwrap_err();
    let ExErr::Reject(msg) = err else { panic!("expected a rejection, got {err:?}") };
    assert!(msg.contains("market#Listing") && msg.contains("token#Token"), "{msg}");
}

#[test]
fn a_choice_payload_naming_another_choice_is_rejected() {
    let err = check_agreement(
        &CodeRef::new("m", "T"), &CodeRef::new("m", "T"), Some("Archive"), Some("Reveal"),
    ).unwrap_err();
    assert!(err.contains("Archive") && err.contains("Reveal"), "{err}");
}
```

- [ ] **Step 2: Run it and watch it fail**

Run: `cargo test -p altcanton-execution --test payload_validation`
Expected: FAIL — `payload_from_wit` does not exist.

- [ ] **Step 3: Write the conversion and the validation**

In `crates/altcanton-execution/src/wire.rs`:

```rust
/// A guest-supplied payload crossing into the host.
///
/// **This is the trust boundary.** The guest builds the leaves now, so the
/// well-formedness the host used to get from `lower` becomes a check here.
pub fn payload_from_wit(
    p: crate::host::ledger::Payload,
) -> Result<(CodeRef, Option<String>, FieldMap), String> {
    let mut m = BTreeMap::new();
    for leaf in p.leaves {
        if leaf.path.is_empty() {
            return Err("payload leaf has an empty name".into());
        }
        if leaf.path.contains('.') {
            return Err(format!("payload leaf name `{}` contains a dot; payloads are flat", leaf.path));
        }
        if m.insert(leaf.path.clone(), scalar_from_wit(leaf.val)).is_some() {
            return Err(format!("payload names `{}` twice", leaf.path));
        }
    }
    Ok((from_wit(p.code), p.choice, FieldMap(m)))
}

/// A host payload crossing out to a guest. Fallible, because a nested list has
/// no representation and substituting one silently would hide a host bug.
pub fn payload_to_wit(
    code: &CodeRef, choice: Option<&str>, fm: &FieldMap,
) -> Result<crate::host::ledger::Payload, String> {
    let leaves = fm.0.iter()
        .map(|(k, v)| Ok(crate::host::ledger::Leaf { path: k.clone(), val: scalar_to_wit(v)? }))
        .collect::<Result<Vec<_>, String>>()?;
    Ok(crate::host::ledger::Payload {
        code: to_wit(code),
        choice: choice.map(|c| c.to_string()),
        leaves,
    })
}
```

Write `scalar_from_wit`, `scalar_to_wit`, `leaf_from_wit` and `leaf_to_wit` as one-to-one
variant maps.

**`leaf_to_wit` and `scalar_to_wit` both return a `Result`, and `payload_to_wit`
propagates it.** A `Scalar::List`
cannot be a list element: WIT has no such shape, and Neo4j cannot store one either. An
infallible signature would force a silent substitution, which hides the bug instead of
reporting it. So:

```rust
fn leaf_to_wit(s: &Scalar) -> Result<crate::host::ledger::ScalarLeaf, String> {
    use crate::host::ledger::ScalarLeaf as W;
    Ok(match s {
        Scalar::Bool(b) => W::Boolean(*b),
        Scalar::Int(i) => W::Num(*i),
        Scalar::Str(t) => W::Text(t.clone()),
        Scalar::Timestamp(t) => W::Timestamp(*t),
        Scalar::List(_) => return Err("a nested list is not representable in a payload".into()),
    })
}
```

`scalar_to_wit` propagates that error from its `Items` arm. `payload_to_wit` therefore
returns `Result<Payload, String>`. Its callers in `interp.rs` map the error to
`ExErr::Trap`, because a nested list reaching here is a host bug rather than a contract one.

The three inbound functions — `scalar_from_wit`, `leaf_from_wit` and the leaf loop inside
`payload_from_wit` — stay infallible for values. A WIT `scalar` has no shape the host cannot
hold, so only the *names* need checking, which `payload_from_wit` already does.

- [ ] **Step 4: Convert the rest of the host**

`host.rs`: `create(&mut self, args: ledger::Payload)`, `fetch` returns
`Result<ledger::Payload, String>`, `exercise` takes `arg: ledger::Payload` and returns
`Vec<ledger::Leaf>`. Each converts through `payload_from_wit` and maps its error to
`wasmtime::Error::msg`.

`interp.rs`: the export helpers take `&FieldMap` and build the WIT payload at the call site
with `payload_to_wit`. That call is now fallible, so each site uses `?` and maps the error
with `.map_err(|e| ExErr::Trap(anyhow!(e)))`. `do_fetch` returns `(CodeRef, FieldMap)`, because the guest now
receives a payload that names its own template. `Command::Create.args` and
`Command::Exercise.arg` become `FieldMap`.

**The exports assert that the two code refs agree.** Each export receives a `code` the host
resolved independently and a payload that names itself. `wire.rs` gains a pure function so
the rule is testable without a guest:

```rust
/// The host resolved one code ref; the payload names another. They must match.
/// Kept pure so the rule has a unit test rather than only an end-to-end one.
pub fn check_agreement(
    resolved: &CodeRef, payload_code: &CodeRef,
    export_choice: Option<&str>, payload_choice: Option<&str>,
) -> Result<(), String> {
    if resolved != payload_code {
        return Err(format!("payload names {payload_code}, but the host resolved {resolved}"));
    }
    if export_choice != payload_choice {
        return Err(format!(
            "payload names choice {payload_choice:?}, but the export was called with {export_choice:?}"
        ));
    }
    Ok(())
}
```

`interp.rs` calls it before each export and maps the error to `ExErr::Reject`. A choice payload
is checked twice: its `code` against the export's `code`, and its `choice` against the
export's `choice` parameter. **`create` is exempt** — it is an import, and the payload is
the only source there (Task 4).

**`Command::Create` needs no assertion, and cannot have one.** It carries a `CodeRef`
beside a `FieldMap`, and a `FieldMap` holds no identity to check the `CodeRef` against.
Nothing is lost: `create_args` hands every part to one constructor call derived from one
`T`, so the halves are atomic where a client builds them.

**`Command::Exercise` gains a `code_ref`, and that is what closes #40.** Today it carries
`{ target, choice, arg }`. The host resolves the target's own code ref and calls that
package's choice. A client meaning package B's `Transfer` silently gets package A's when
both declare one. The variant becomes `{ target, code_ref, choice, arg }`, where `code_ref`
names the choice's **template**. The interpreter then rejects a command whose resolved
target disagrees:

Do the check inside `run_exercise`, which already resolves the target. A second `resolve`
at the call site would look the contract up twice:

```rust
pub fn run_exercise(
    ctx: &InterpCtx, cid: &str, expected: Option<&CodeRef>, choice: &str, arg: FieldMap,
) -> Result<FieldMap, ExErr> {
    // ... existing depth guard ...
    let r = resolve(ctx, cid)?;
    if let Some(expected) = expected {
        if &r.code_ref != expected {
            return Err(ExErr::Reject(format!(
                "choice {choice} belongs to {expected}, but {cid} is a {}", r.code_ref
            )));
        }
    }
    // ... rest unchanged ...
}
```

`expected` is `Some` for a client command and `None` for a guest's nested exercise, where
the guest never names a template. `exercise_args`'s constructor supplies that identity,
which is why it passes the template's module and name beside the choice name.

**Every existing caller of `Command::Exercise` gains the field.** The demo is Task 10; the
tests are Task 11.

**#42's transposition hazard is unchanged by this work.** A constructor taking two `&str`
can still be handed them in the wrong order. That is the hazard #42 recorded and closed by
taking a constructor rather than two loose strings, and this design keeps that shape.

**The result path changes too, and it is easy to overlook.** `run_choice_body` and
`run_exercise` return `Vec<u8>` today. Both now return `FieldMap`, and `run_exercise` gains
the `expected: Option<&CodeRef>` parameter above. `Host::exercise` passes `None`, because a
guest making a nested exercise never names a template. Task 4 made
`exercise-choice` return `list<leaf>`, and the host has no `Leaf` type of its own — a
`FieldMap` is already a set of named scalars. `Host::exercise` converts that `FieldMap` back
to `Vec<ledger::Leaf>` on the way out, through the same helper `payload_to_wit` uses.

**Validate a result's leaves the same way.** They come from the same untrusted guest, so
reuse the empty-name, dotted-name and duplicate-name checks. Being a result rather than a
payload makes them no more trustworthy.

`Exercise`'s recorded consequences are unaffected. Only the returned value changes.

`builder.rs`: `record_create` loses its `Result` and calls `canonical_bytes(&arguments)`
directly. `reader.rs`: `ResolvedContract.arguments` becomes `FieldMap`.

`commit.rs` and `pipeline.rs`: the payload already **is** the field map, so pass it straight
through. Add the `Timestamp` arm to both copies of `scalar_to_bolt`, writing a `BoltDateTime`
at offset zero through chrono.

Add `chrono = "0.4"` to the root `[workspace.dependencies]` table, then
`chrono = { workspace = true }` to `crates/altcanton-store/Cargo.toml`. Every shared
dependency in this repo goes through that table. It is already in the lock file via
`neo4rs`, so this is a new **direct** dependency, not a new compiled one. `BoltDateTime`'s
fields are `pub(crate)`, and its only public constructor is
`From<chrono::DateTime<FixedOffset>>`, so there is no way around chrono here. `reads.rs`: return the `FieldMap` it built, and drop the JSON
reconstruction.

- [ ] **Step 5: Run the validation tests and watch them pass**

Run: `cargo test -p altcanton-execution --test payload_validation`
Expected: PASS, three tests.

- [ ] **Step 6: Prove each can fail**

Delete the duplicate check. Run. Expect `a_duplicate_name_is_rejected_and_named` to fail and
the other two to pass. Restore and confirm green.

- [ ] **Step 7: Commit**

```bash
git add crates/altcanton-execution crates/altcanton-store crates/altcanton-view
git commit -m "refactor(host): take typed payloads, and validate what a guest sends

Flattening moved into the guest, so the well-formedness lower used to
guarantee becomes a check at the boundary: no empty name, no dot, no
duplicate. The reserved-key lists stop being belt-and-braces and become
the only remaining guard."
```

### Task 10: The contracts and the fixtures

**Files:**
- Modify: all five guest crates and both library crates under `example-contracts/` and
  `adversarial-guests/`
- Modify: `crates/altcanton-testkit/src/lib.rs`

- [ ] **Step 1: Convert every contract**

For each: replace `#[derive(Serialize, Deserialize)]` with `#[derive(Payload)]`, drop
the `serde` imports and dependencies, change every party field from `String` to `PartyId`,
and add `type Result = ...` to every `Choice` impl. Measured across the repo, that is `()`
for two choices and `ContractId` for seven.

**Unit structs stay unit structs.** `Archive`, `Increment`, `Recur`, `Tick` and `Mute` need
no dummy field. The derive emits no leaves for them and rebuilds them from the type. This is
the bug that started the whole encoding project, and the encoding fixes it with no
author-visible workaround.

- [ ] **Step 2: Rebuild every fixture**

Run: `just build-contracts`
Expected: six `.wasm` files rebuilt.

**Read the build log before reading any hash.** An unchanged fixture has two causes: the
build produced the same bytes, or the build never ran.

- [ ] **Step 3: Record the size change**

Run: `ls -l crates/altcanton-execution/tests/fixtures/*.wasm`
The spike measured `counter` at 196,168 bytes before and 104,356 after. Record all six in
the PR body.

- [ ] **Step 4: Commit**

```bash
git add example-contracts adversarial-guests crates/altcanton-testkit crates/altcanton-execution/tests/fixtures
git commit -m "refactor(contracts): move every guest to the typed payload

Party fields become PartyId, so an author cannot pass a contract id
where a party belongs. Every choice declares its result type: two
return nothing and seven return a contract id. Unit structs stay unit
structs; the derive rebuilds them from the type."
```

**Do not run the suite yet.** The tests still build payloads with `json!`, so it cannot be
green until Task 11.

### Task 11: Convert the remaining payload sites

**This task is in PR 2, not PR 3.** The suite cannot go green without it, and PR 2 must be
green at its end.

**Files:**
- Modify: the test and example files holding the value-carrying `json!` payload sites

- [ ] **Step 1: Find them**

Run: `rg -n "arguments: json!|argument: json!|args: json!|arg: json!" crates/`
The spike measured 60 sites, of which 43 were an empty `json!({})` and 17 carried values.

- [ ] **Step 2: Convert the empty ones mechanically**

`json!({})` becomes `altcanton_model::fm!{}`. Inside `altcanton-model` itself write
`crate::fm!{}` — the spike got this wrong once and turned 24 errors into 126.

- [ ] **Step 3: Convert the value-carrying ones**

`json!({"owner": "alice", "amount": 100})` becomes
`fm!{"owner" => "alice", "amount" => 100}`.

- [ ] **Step 4: Commit**

```bash
git add crates
git commit -m "test: build payloads with fm! instead of json!"
```

### Task 12: The PR 2 gate

Nothing to write. PR 2 is the first time any test runs against this design. The run
deserves its own gate rather than a step buried inside another task.

- [ ] **Step 1: Run every group**

```
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger
cargo test -p altcanton-store
cargo test -p altcanton-view -- --test-threads=3
cargo test -p altcanton-ledger
just test-contracts
```

- [ ] **Step 2: Lint**

Run: `just lint`
Expected: exit 0. It runs clippy in each of the seven example crates as well, because
`cargo clippy --workspace` does not reach crates outside the workspace.

- [ ] **Step 3: Run the demo**

Run: `just demo-layer3-up`
Expected: five transactions, two graphs, and both participants rejecting `seq=4`.
Afterwards: `pkill -f demo_layer3` then `just neo4j-layer3-stop`. Use `git -C <path> status`
to check the tree — a `cd` inside a `just` recipe leaks into the next shell command.

- [ ] **Step 4: Record the numbers**

Put all six fixture sizes and all five test-group counts in the PR body, each with the
commit they were measured at.

**PR 2 ends here.** It is green only now.

---

# PR 3 — probes, documentation and cleanup

### Task 13: The hostile guest

**Files:**
- Create: `adversarial-guests/probes/src/malformed.rs`
- Modify: `adversarial-guests/probes/src/lib.rs`
- Test: `crates/altcanton-execution/tests/hostile_payload.rs`

**Interfaces:**
- Consumes: Task 9's `payload_from_wit`.

- [ ] **Step 1: Write a guest that emits bad leaves**

A hand-written `ToPayload` impl that emits a duplicate name, an empty name, a dotted name,
and a reserved key. It must be hand-written: the derive would reject all four, which is the
point.

- [ ] **Step 2: Write the test**

One test per malformation. Each asserts the host rejects the payload and that the message
names the offending field. Assert the message, not just the failure — a wrong error is a bug
a bare `is_err()` cannot see.

- [ ] **Step 3: Prove each can fail, run every group, and commit**

```bash
git add adversarial-guests crates/altcanton-execution/tests/hostile_payload.rs
git commit -m "test: prove the host rejects every malformed payload a guest can send

The derive cannot produce these, so the probe writes its ToPayload impl
by hand. These checks are the only guard once the host stops flattening."
```

### Task 14: Documentation

**Files:**
- Modify: `docs/contract-language.md`, `docs/demo-cypher.md`, `CHANGELOG.md`

- [ ] **Step 1: Update the contract-language reference**

Cover the derive, the three sealed traits, every banned field type with its reason,
`Choice`'s new `type Result` and `ChoiceResult`, the `Ledger` trait's new signatures, the
removal of the `Serialize + DeserializeOwned` supertraits, the constructor form of
`create_args` and `exercise_args`, and the scaled-integer rule for money.

- [ ] **Step 2: Update the Cypher reference**

Cover the temporal property, and the rule that a missing property means `None` or a fault.

- [ ] **Step 3: Update the changelog and commit**

```bash
git add docs CHANGELOG.md
git commit -m "docs: record the typed payload surface"
```

### Task 15: The two duplications

**Only if the pilot said to fold them in** (spec §19.1 point 1). If not, skip this task and
record the reason in the PR body.

**Files:**
- Modify: `crates/altcanton-store/src/commit.rs`, `crates/altcanton-view/src/pipeline.rs`

- [ ] **Step 1: Converge `scalar_to_bolt`**

`altcanton-view` already depends on `altcanton-store`, so move the function into
`altcanton-store` and make it `pub(crate)`-plus-`pub` as the call sites need. Do the same for
`RESERVED_CREATED` and `RESERVED`.

- [ ] **Step 2: Run every group and commit**

```bash
git add crates/altcanton-store crates/altcanton-view
git commit -m "refactor: one scalar_to_bolt and one reserved-key list"
```

---

## Self-review of this plan

**Spec coverage.** Every section maps to a task.

| Spec | Task |
|---|---|
| §5 the model | 1, 7 |
| §6 the author surface | 1, 2, 3 |
| §7 the boundary | 4, 5, 6 |
| §9 host validation | 9 |
| §10 deletions | 7, 8 |
| §11 storage and temporal | 9 |
| §12 identity | 6, 9 |
| §13 documentation | 14 |
| §17 testing | 3, 9, 11, 13 |

§19.1's two decisions appear as Task 15 and as a PR body note.

**Type consistency.** Names defined once and reused with the same spelling:

- Task 1 defines `Payload`, `Leaf`, `Scalar`, `ScalarLeaf`, `PayloadScalar`,
  `PayloadInner`, `PayloadField`, `ToPayload`, `ChoiceResult`, `RESULT_LEAF`. Tasks 2, 5, 6,
  9 and 13 use them.
- Task 7 defines `FieldMap` and `fm!`. Tasks 9 and 11 use them.
- Task 9 defines `payload_from_wit`, `payload_to_wit` and `check_agreement`. Task 13 uses
  the first two.

**One thing this plan does not know.**

No test has ever run against this design. Both spikes proved it compiles, and Task 12 is the
first time the suite runs. Expect Task 12 to find things, and treat that as the plan working
rather than failing.

**Two things it knows and has already handled.** `ChoiceResult` uses explicit impls rather
than a blanket, because a blanket would overlap the `()` impl. And the unit-struct ban an
earlier draft carried is gone, because it was a property of serde over JSON rather than of
unit structs.
