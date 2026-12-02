//! Derives the wire names a `Template` or `Choice` impl would otherwise write by hand.
//!
//! A name and its Rust type are two facts that must agree, and nothing made them agree before.
//! See `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md` §2.1.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Error, ImplItem, ItemImpl, Type, ext::IdentExt, parse_quote, spanned::Spanned};

/// Derives `Template::MODULE` from the crate's `module!` declaration, and `Template::NAME` from
/// the type's own name.
///
/// Invoke `altcanton_contract::module!` at your crate root first. Without it the derived `MODULE`
/// does not resolve, and rustc reports a missing `__ALTCANTON_MODULE`.
///
/// ```ignore
/// #[altcanton_contract::template]
/// impl Template for Iou {
///     fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
/// }
/// ```
#[proc_macro_attribute]
pub fn template(
    attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    dispatch(attr.into(), item.into(), Which::Template).into()
}

/// Derives `Choice::NAME` from the type's own name. `type Tpl` and `const CONSUMING` stay in the
/// body, because both are the author's decisions.
#[proc_macro_attribute]
pub fn choice(
    attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    dispatch(attr.into(), item.into(), Which::Choice).into()
}

/// Which of the two attributes is expanding. An enum rather than a string, because a string here
/// would be one more name that can disagree with the thing it names.
#[derive(Copy, Clone)]
enum Which {
    Template,
    Choice,
}

impl Which {
    /// The trait the author's impl block must name.
    fn trait_name(self) -> &'static str {
        match self {
            Which::Template => "Template",
            Which::Choice => "Choice",
        }
    }

    /// The attribute as the author writes it, for the authored errors.
    fn attr(self) -> &'static str {
        match self {
            Which::Template => "template",
            Which::Choice => "choice",
        }
    }
}

/// Emits the author's item alongside any error, so one mistake in the header does not cascade into
/// an unsatisfied trait bound at every use site.
fn dispatch(attr: TokenStream, item: TokenStream, which: Which) -> TokenStream {
    match expand(attr, item.clone(), which) {
        Ok(out) => out,
        Err(e) => {
            let err = e.to_compile_error();
            quote!(#err #item)
        }
    }
}

fn expand(attr: TokenStream, item: TokenStream, which: Which) -> syn::Result<TokenStream> {
    let mut item: ItemImpl = syn::parse2(item)?;
    if !attr.is_empty() {
        return Err(Error::new(
            attr.span(),
            format!("`#[{}]` takes no arguments", which.attr()),
        ));
    }
    expect_trait(&item, which.trait_name())?;
    expect_no_const(&item, "NAME", which)?;
    let name = derived_name(&item)?;
    let mut derived: Vec<ImplItem> = Vec::new();
    if matches!(which, Which::Template) {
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
            let last = p
                .path
                .segments
                .last()
                .expect("a path has at least one segment");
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
    let named = item
        .trait_
        .as_ref()
        .is_some_and(|(path, _)| path.segments.last().is_some_and(|s| s.ident == want));
    if named {
        Ok(())
    } else {
        Err(Error::new(
            item.span(),
            format!("expected `impl {want} for YourType`"),
        ))
    }
}

/// Rejects a constant the attribute is about to derive, so the author reads why rather than
/// rustc's duplicate-definition error.
fn expect_no_const(item: &ItemImpl, name: &str, which: Which) -> syn::Result<()> {
    for it in &item.items {
        if let ImplItem::Const(c) = it
            && c.ident == name
        {
            return Err(Error::new(
                c.ident.span(),
                format!(
                    "`#[{}]` derives {name} from the type's name; remove this line",
                    which.attr()
                ),
            ));
        }
    }
    Ok(())
}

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
    if !input.generics.params.is_empty() {
        return Err(Error::new(
            input.generics.params.span(),
            "a payload struct may not be generic: its field names and types are a wire identity",
        ));
    }
    // The struct's own shape is checked here rather than by a trait bound. The
    // derive sees its own item, so no type alias can hide its shape.
    // A unit struct and a fieldless struct are both fine. They were banned in an
    // earlier draft because serde could not deserialize a unit struct from the `{}`
    // the field map returned. This derive uses no serde and no JSON: it emits no
    // leaves and reconstructs the value from the type, so nothing is ambiguous.
    // A tuple struct is still rejected, because a leaf needs a field name.
    let empty: syn::punctuated::Punctuated<syn::Field, syn::Token![,]> = syn::punctuated::Punctuated::new();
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
    let mut paths = Vec::new();
    for f in fields {
        let id = f.ident.as_ref().expect("named");
        let ty = &f.ty;
        // A `syn::Ident` on a named field can never contain a dot, but it can be
        // raw (`r#type`), and `Ident::to_string` keeps the `r#` prefix. Strip it
        // with `unraw`, or a field named `r#type` leaves a leaf path of `r#type`
        // rather than `type`.
        let path = id.unraw().to_string();
        // rustc allows a non-ASCII identifier and only warns about it, so `аmount`
        // (Cyrillic а) and `amount` (Latin a) both compile as distinct fields and
        // become two leaf paths that are byte-distinct but render identically. That
        // passes every host-side check a leaf path gets: non-empty, no dot, no
        // duplicate, not reserved. Reject it here, the same way a raw identifier's
        // `r#` prefix is stripped rather than left for a host-side check to catch.
        if !path.is_ascii() {
            return Err(Error::new(
                id.span(),
                "a payload field name must be ASCII: a non-ASCII identifier can render \
                 identically to a different one, and the wire has no way to tell them apart",
            ));
        }
        paths.push(path.clone());
        asserts.push(quote! {
            const _: fn() = || {
                fn assert_field<T: ::altcanton_contract::PayloadField>() {}
                assert_field::<#ty>();
            };
        });
        writes.push(quote! {
            if let ::core::option::Option::Some(v) = ::altcanton_contract::PayloadField::to_leaf(&self.#id) {
                out.push(::altcanton_contract::Leaf { path: ::altcanton_contract::__private::ToString::to_string(#path), val: v });
            }
        });
        reads.push(quote! {
            #id: <#ty as ::altcanton_contract::PayloadField>::from_leaf(p.get(#path))
                .map_err(|e| ::altcanton_contract::__private::format!("field `{}`: {}", #path, e))?,
        });
    }

    let ctor = match &data.fields {
        syn::Fields::Unit => quote! { Self },
        _ => quote! { Self { #(#reads)* } },
    };

    Ok(quote! {
        #(#asserts)*
        impl ::altcanton_contract::ToPayload for #name {
            fn leaves(&self) -> ::altcanton_contract::__private::Vec<::altcanton_contract::Leaf> {
                let mut out = ::altcanton_contract::__private::Vec::new();
                #(#writes)*
                out
            }
            fn from_leaves(p: &::altcanton_contract::Payload)
                -> ::core::result::Result<Self, ::altcanton_contract::__private::String>
            {
                // Every leaf must name a field of this type. Daml type-checks a
                // value against its template; without this a contract could carry
                // data no template ever saw, and that data would reach the
                // contract id and the store (safety report, finding 4).
                const FIELDS: &[&str] = &[#(#paths),*];
                if let ::core::option::Option::Some(l) =
                    p.leaves.iter().find(|l| !FIELDS.contains(&l.path.as_str()))
                {
                    return ::core::result::Result::Err(::altcanton_contract::__private::format!(
                        "unknown field `{}`: the type has no field of that name", l.path));
                }
                ::core::result::Result::Ok(#ctor)
            }
        }
        // A derived struct is also usable as a choice result, so a result may
        // carry more than one value. `ChoiceResult` cannot be blanket-implemented
        // for `ToPayload` types, because that would overlap the scalar impls.
        impl ::altcanton_contract::ChoiceResult for #name {
            fn to_leaves(&self) -> ::altcanton_contract::__private::Vec<::altcanton_contract::Leaf> {
                ::altcanton_contract::ToPayload::leaves(self)
            }
            fn from_leaves(leaves: &[::altcanton_contract::Leaf])
                -> ::core::result::Result<Self, ::altcanton_contract::__private::String>
            {
                let p = ::altcanton_contract::Payload {
                    module: ::altcanton_contract::__private::String::new(),
                    name: ::altcanton_contract::__private::String::new(),
                    choice: ::core::option::Option::None,
                    leaves: leaves.to_vec(),
                };
                <Self as ::altcanton_contract::ToPayload>::from_leaves(&p)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use quote::quote;

    fn ok(item: proc_macro2::TokenStream, which: Which) -> String {
        expand(proc_macro2::TokenStream::new(), item, which)
            .expect("the expansion succeeds")
            .to_string()
    }

    fn err(item: proc_macro2::TokenStream, which: Which) -> String {
        expand(proc_macro2::TokenStream::new(), item, which)
            .expect_err("the expansion fails")
            .to_string()
    }

    #[test]
    fn template_derives_the_name_from_the_identifier_and_the_module_from_the_crate() {
        let out = ok(
            quote! { impl Template for Iou { fn signatories(&self) -> Vec<String> { vec![] } } },
            Which::Template,
        );
        assert!(
            out.contains(r#"const NAME : & 'static str = "Iou""#),
            "{out}"
        );
        assert!(
            out.contains("const MODULE : & 'static str = crate :: __ALTCANTON_MODULE"),
            "{out}"
        );
        assert!(
            out.contains("fn signatories"),
            "the author's body survives: {out}"
        );
    }

    #[test]
    fn choice_derives_only_the_name_and_passes_the_rest_through() {
        let out = ok(
            quote! {
                impl Choice for Bump {
                    type Tpl = Iou;
                    const CONSUMING: bool = true;
                    fn controllers(&self, t: &Iou) -> Vec<String> { vec![] }
                }
            },
            Which::Choice,
        );
        assert!(
            out.contains(r#"const NAME : & 'static str = "Bump""#),
            "{out}"
        );
        assert!(out.contains("type Tpl = Iou"), "{out}");
        assert!(out.contains("const CONSUMING : bool = true"), "{out}");
        assert!(!out.contains("MODULE"), "a choice has no module: {out}");
    }

    #[test]
    fn a_path_self_type_derives_its_last_segment() {
        let out = ok(
            quote! { impl Template for inner::Nested { fn signatories(&self) -> Vec<String> { vec![] } } },
            Which::Template,
        );
        assert!(
            out.contains(r#"const NAME : & 'static str = "Nested""#),
            "{out}"
        );
    }

    #[test]
    fn the_impls_own_attributes_survive() {
        let out = ok(
            quote! {
                #[allow(clippy::needless_return)]
                impl Template for Iou { fn signatories(&self) -> Vec<String> { return vec![]; } }
            },
            Which::Template,
        );
        assert!(out.contains("needless_return"), "{out}");
    }

    #[test]
    fn a_hand_written_name_is_rejected_by_name() {
        let out = err(
            quote! {
                impl Template for Iou {
                    const NAME: &'static str = "Iuo";
                    fn signatories(&self) -> Vec<String> { vec![] }
                }
            },
            Which::Template,
        );
        assert_eq!(
            out,
            "`#[template]` derives NAME from the type's name; remove this line"
        );
    }

    #[test]
    fn a_hand_written_module_is_rejected_by_name() {
        let out = err(
            quote! {
                impl Template for Iou {
                    const MODULE: &'static str = "iou";
                    fn signatories(&self) -> Vec<String> { vec![] }
                }
            },
            Which::Template,
        );
        assert_eq!(
            out,
            "`#[template]` derives MODULE from the type's name; remove this line"
        );
    }

    #[test]
    fn the_wrong_trait_is_named_in_the_error() {
        assert_eq!(
            err(
                quote! { impl Choice for Bump { type Tpl = Iou; } },
                Which::Template
            ),
            "expected `impl Template for YourType`"
        );
        assert_eq!(
            err(
                quote! { impl Template for Iou { fn signatories(&self) -> Vec<String> { vec![] } } },
                Which::Choice
            ),
            "expected `impl Choice for YourType`"
        );
    }

    #[test]
    fn an_inherent_impl_is_rejected() {
        assert_eq!(
            err(quote! { impl Iou { fn helper(&self) {} } }, Which::Template),
            "expected `impl Template for YourType`"
        );
    }

    #[test]
    fn a_generic_template_is_rejected_because_a_name_is_a_wire_identity() {
        let out = err(
            quote! { impl Template for Iou<T> { fn signatories(&self) -> Vec<String> { vec![] } } },
            Which::Template,
        );
        assert!(out.contains("may not be generic"), "{out}");
    }

    #[test]
    fn an_argument_is_rejected() {
        let out = expand(
            quote! { module = "iou" },
            quote! { impl Template for Iou {} },
            Which::Template,
        )
        .expect_err("arguments are rejected")
        .to_string();
        assert_eq!(out, "`#[template]` takes no arguments");
    }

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
        // Count the call form (`assert_field ::<...>()`), not the bare identifier: the
        // local `fn assert_field<T: ...>() {}` declaration also contains the identifier,
        // so counting it too would double the count and couple the test to that
        // incidental repetition rather than to "one call per field".
        assert_eq!(out.matches("assert_field ::").count(), 2, "{out}");
        assert!(out.contains("\"owner\""), "{out}");
        assert!(out.contains("\"amount\""), "{out}");
    }

    #[test]
    fn a_generic_payload_is_rejected_because_its_fields_are_a_wire_identity() {
        let out = payload_impl(syn::parse_quote! { pub struct Generic<T> { pub a: T } })
            .unwrap_err()
            .to_compile_error()
            .to_string();
        assert!(out.contains("may not be generic"), "{out}");
    }

    #[test]
    fn a_raw_field_identifier_unraws_to_its_plain_leaf_path() {
        let out = payload_impl(syn::parse_quote! { pub struct Bad { pub r#type: i64 } })
            .unwrap()
            .to_string();
        assert!(out.contains("\"type\""), "{out}");
        assert!(!out.contains("\"r#type\""), "{out}");
    }
}
