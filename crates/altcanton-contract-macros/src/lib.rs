//! Derives the wire names a `Template` or `Choice` impl would otherwise write by hand.
//!
//! A name and its Rust type are two facts that must agree, and nothing made them agree before.
//! See `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md` §2.1.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Error, ImplItem, ItemImpl, Type, parse_quote, spanned::Spanned};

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
}
