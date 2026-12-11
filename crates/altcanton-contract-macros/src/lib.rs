//! Derives the wire names a `Template` or `Choice` impl would otherwise write by hand.
//!
//! A name and its Rust type are two facts that must agree, and nothing made them agree before.
//! See `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md` §2.1.

use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::{Error, ImplItem, ItemImpl, Type, ext::IdentExt, parse_quote, spanned::Spanned};

mod author;
mod iface;

/// Declares an interface (#264, the interfaces design, I2) on a trait: its view type and its
/// methods. A method with `l: &dyn Ledger` after `&self` is an update method; one without is pure.
/// It generates the instance trait a template implements (`<Name>Instance`, with `view` and every
/// method), the typed calls on `Iface<dyn Name>`, and the interface's schema.
///
/// ```ignore
/// #[interface(view = AssetView)]
/// pub trait Asset {
///     fn describe(&self) -> String;
///     fn give_to(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Asset>>;
/// }
/// ```
#[proc_macro_attribute]
pub fn interface(attr: proc_macro::TokenStream, item: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let item2: TokenStream = item.into();
    match syn::parse2::<syn::ItemTrait>(item2.clone()).and_then(|t| iface::interface(attr.into(), t)) {
        Ok(t) => t.into(),
        Err(e) => {
            let err = e.to_compile_error();
            quote!(#err #item2).into()
        }
    }
}

/// Implements an interface for a template (#264, I2): on `impl AssetInstance for Token`, write
/// `#[implements(Asset)]`.
#[proc_macro_attribute]
pub fn implements(attr: proc_macro::TokenStream, item: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let item2: TokenStream = item.into();
    match syn::parse2::<ItemImpl>(item2.clone()).and_then(|i| iface::implements(attr.into(), i)) {
        Ok(t) => t.into(),
        Err(e) => {
            let err = e.to_compile_error();
            quote!(#err #item2).into()
        }
    }
}

/// Derives `Template::MODULE` from the crate's `module!` declaration, and `Template::NAME` from
/// the type's own name.
///
/// On a **struct** it writes the whole template (the contract boilerplate design, B4): the
/// payload derive and the `impl Template`, from `signatory(..)` (required), `observer(..)`,
/// `ensure(cond[, message..])` or `ensure(Self::method)`, and `agreement(expr)`. A bare field
/// name inside them reads that field.
///
/// ```ignore
/// #[altcanton_contract::template(signatory(owner), ensure(count >= 0, "count must be >= 0"))]
/// pub struct Counter { pub owner: Party, pub count: Int }
/// ```
///
/// Each comma-separated item of `signatory(..)` and `observer(..)` is a field, a path into one
/// (`terms.issuer`), or any expression whose value implements `Parties`: a `Party`, a `Vec`,
/// `Option` or `BTreeSet` of parties, a reference to one, or an array of them (the #372 design,
/// stage S1). An expression names the template's fields bare, as `ensure` does, or through
/// `this`, Daml's name for the contract's data; `this.owner` and `owner` are the same field.
/// `self` is refused in these two clauses, because in a party clause `self` is a choice's
/// argument, and a template has none.
///
/// ```ignore
/// #[altcanton_contract::template(
///     signatory(if co_signed { vec![issuer.clone(), owner.clone()] } else { vec![issuer.clone()] }),
///     observer(regulator, [&this.auditor, &owner]),
/// )]
/// pub struct Bond { pub issuer: Party, pub owner: Party, pub auditor: Party, pub regulator: Party, pub co_signed: bool }
/// ```
///
/// A bare name alone is always read as a field: `signatory(ADMIN)` means the field `ADMIN`,
/// while `signatory((ADMIN))` is an expression and names the constant. The rewrite works by
/// name, not by scope, as `ensure`'s does: a closure parameter or a pattern binding that shares a
/// field's name, or is named `this`, is rewritten too, and fails to compile. A module path,
/// `self::helpers::f(..)`, is accepted.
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

/// Derives `Choice::NAME` from the type's own name, and what the author leaves out (the contract
/// boilerplate design, B1): `type Tpl` from `exercise`'s third parameter, `type Result` from its
/// `Update<R>` return, and `const CONSUMING = true`, Daml's default.
///
/// It takes `nonconsuming`, `controller(..)` and `observer(..)`. A party list names template
/// fields bare, and choice-argument fields as `self.field`.
///
/// A body takes the exercised contract's id, Daml's `self`, as a fourth parameter,
/// `self_id: ContractId<Counter>`, or leaves it out and the macro adds it unnamed (the #284
/// design, S3). Any other parameter count is refused.
///
/// ```ignore
/// #[altcanton_contract::choice(controller(owner))]
/// impl Choice for Increment {
///     fn exercise(self, l: &dyn Ledger, t: Counter) -> Update<ContractId<Counter>> {
///         l.create(&Counter { count: t.count + 1, ..t })
///     }
/// }
/// ```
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
            // The re-emitted body still gets its `self_id`, so a header error is not followed by
            // rustc's E0050 for a three-parameter `exercise` the macro would have completed.
            let item = match which {
                Which::Choice => match syn::parse2::<ItemImpl>(item.clone()) {
                    Ok(mut i) => match author::add_self_id(&mut i) {
                        Ok(()) => quote!(#i),
                        Err(_) => item,
                    },
                    Err(_) => item,
                },
                Which::Template => item,
            };
            quote!(#err #item)
        }
    }
}

fn expand(attr: TokenStream, item: TokenStream, which: Which) -> syn::Result<TokenStream> {
    // B4: `#[template(..)]` on the struct itself writes the whole impl.
    if matches!(which, Which::Template)
        && let Ok(s) = syn::parse2::<syn::ItemStruct>(item.clone())
    {
        return author::template_struct(attr, s);
    }
    let mut item: ItemImpl = syn::parse2(item)?;
    // #264: `#[choice]` on an interface's choice.
    if matches!(which, Which::Choice)
        && item.trait_.as_ref().is_some_and(|(p, _)| p.segments.last().is_some_and(|s| s.ident == "InterfaceChoice"))
    {
        expect_no_const(&item, "NAME", which)?;
        let name = derived_name(&item)?;
        let mut derived: Vec<ImplItem> = vec![parse_quote!(const NAME: &'static str = #name;)];
        derived.extend(iface::interface_choice_items(attr, &mut item)?);
        derived.append(&mut item.items);
        item.items = derived;
        return Ok(quote!(#item));
    }
    if matches!(which, Which::Template) && !attr.is_empty() {
        return Err(Error::new(
            attr.span(),
            "on an impl block `#[template]` takes no arguments; put `signatory(..)` and the \
             others on the struct instead, without the impl",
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
    // A wrong parameter count is reported beside the impl with every derived item in it, so rustc's
    // E0050 for the count is the only error that follows the macro's own.
    let mut self_id = Ok(());
    if matches!(which, Which::Choice) {
        derived.extend(author::choice_items(attr, &item)?);
        self_id = author::add_self_id(&mut item);
    }
    derived.append(&mut item.items);
    item.items = derived;
    match self_id {
        Ok(()) => Ok(quote!(#item)),
        Err(e) => {
            let err = e.to_compile_error();
            Ok(quote!(#err #item))
        }
    }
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

/// Derives a type's payload conversion, `ToValue` and `FromValue`, from its Rust shape (the
/// nested payload values design, V6).
///
/// - A struct with named fields, or a unit struct, is a record, and also `PayloadRecord`, so it
///   can be a template or a choice argument.
/// - An enum whose variants all carry nothing is an enum.
/// - Any other enum is a variant. A unit variant carries the unit value, a one-field tuple
///   variant its field, a wider tuple variant a record `{_1, _2, …}`, and a struct variant a
///   record of its fields.
///
/// Reading a value back is strict at every level: a missing field, a field the type lacks and
/// an unknown constructor are all refused (V6a). A generic type is fine, because the encoding
/// carries no type name; a template stays non-generic, which `#[template]` checks.
#[proc_macro_derive(Payload)]
pub fn derive_payload(item: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = syn::parse_macro_input!(item as syn::DeriveInput);
    payload_impl(input).unwrap_or_else(Error::into_compile_error).into()
}

/// A field or constructor name on the wire: the identifier unraw'd, and ASCII.
///
/// A `syn::Ident` can be raw (`r#type`), and `Ident::to_string` keeps the `r#` prefix, so it is
/// stripped. rustc allows a non-ASCII identifier and only warns about it, so `аmount` (Cyrillic
/// а) and `amount` (Latin a) both compile as distinct fields that render identically. The host
/// refuses a non-identifier name anyway; refusing it here says why at compile time.
fn wire_name(id: &syn::Ident) -> Result<String, Error> {
    let name = id.unraw().to_string();
    if !name.is_ascii() {
        return Err(Error::new(
            id.span(),
            "a payload field or constructor name must be ASCII: a non-ASCII identifier can \
             render identically to a different one, and the wire has no way to tell them apart",
        ));
    }
    Ok(name)
}

/// The generics of `input` with `bound` added to every type parameter, for one impl.
fn bounded(input: &syn::DeriveInput, bound: TokenStream) -> syn::Generics {
    use syn::parse::Parser;
    let bounds = syn::punctuated::Punctuated::<syn::TypeParamBound, syn::Token![+]>::parse_terminated
        .parse2(bound)
        .expect("trait paths");
    let mut g = input.generics.clone();
    for p in g.type_params_mut() {
        p.bounds.extend(bounds.iter().cloned());
    }
    g
}

/// `{ "a": self.a.to_value(), … }`: each name paired with the value `access` reads, written
/// through its type's `ToValue`. The call is spanned to the field's type, so a type that cannot
/// be a payload is reported at the field, not at the derive.
fn write_record(names: &[String], access: &[TokenStream], tys: &[&syn::Type]) -> TokenStream {
    let writes = access.iter().zip(tys).map(|(a, ty)| quote_spanned! { ty.span() =>
        <#ty as ::altcanton_contract::ToValue>::to_value(#a)
    });
    quote! {{
        let mut m = ::altcanton_contract::__private::BTreeMap::new();
        #(m.insert(::altcanton_contract::__private::ToString::to_string(#names), #writes);)*
        m
    }}
}

/// Reads `fields` out of a record held in `m`, then refuses whatever is left.
fn read_record(ctor: TokenStream, idents: &[TokenStream], names: &[String], tys: &[&syn::Type]) -> TokenStream {
    quote! {{
        let out = #ctor { #(#idents: ::altcanton_contract::payload::take_field::<#tys>(&mut m, #names)?,)* };
        ::altcanton_contract::payload::no_unknown_field(&m)?;
        out
    }}
}

/// `#[derive(Payload)]`'s `PayloadType` impl: the type's key, `module:path`, with its generic
/// arguments, and its definition, which `def` builds through the builder `b` (the smart
/// contract upgrading design, U2). The module and version are the defining crate's `module!`.
fn type_impl(input: &syn::DeriveInput, def: TokenStream) -> TokenStream {
    let name = &input.ident;
    let name_str = name.unraw().to_string();
    // Every type and const parameter, in declaration order, so `Amt<2>` and `Amt<4>` are two keys.
    let args: Vec<TokenStream> = input.generics.params.iter().filter_map(|p| match p {
        syn::GenericParam::Type(t) => {
            let id = &t.ident;
            Some(quote! { <#id as ::altcanton_contract::PayloadType>::describe(b).render() })
        }
        syn::GenericParam::Const(c) => {
            let id = &c.ident;
            Some(quote! { ::altcanton_contract::__private::format!("{}", #id) })
        }
        syn::GenericParam::Lifetime(_) => None,
    }).collect();
    let g = bounded(input, quote! { ::altcanton_contract::PayloadType });
    let (i, ty_g, w) = g.split_for_impl();
    quote! {
        impl #i ::altcanton_contract::PayloadType for #name #ty_g #w {
            fn describe(b: &mut ::altcanton_contract::schema::SchemaBuilder) -> ::altcanton_contract::schema::Ty {
                let mut __args = ::altcanton_contract::__private::Vec::new();
                #(__args.push(#args);)*
                let __path = ::altcanton_contract::schema::instance_path(
                    ::altcanton_contract::schema::type_path(::core::module_path!(), #name_str), &__args);
                b.named::<Self>(crate::__ALTCANTON_MODULE, crate::__ALTCANTON_VERSION, &__path, |b| #def)
            }
        }
    }
}

/// `vec![(name, <ty>::describe(b)), …]`, each call spanned to its field's type.
fn describe_fields(names: &[String], tys: &[&syn::Type]) -> TokenStream {
    let ds = tys.iter().map(|ty| quote_spanned! { ty.span() =>
        <#ty as ::altcanton_contract::PayloadType>::describe(b)
    });
    quote! {{
        let mut v = ::altcanton_contract::__private::Vec::new();
        #(v.push((::altcanton_contract::__private::ToString::to_string(#names), #ds));)*
        v
    }}
}

fn payload_impl(input: syn::DeriveInput) -> Result<TokenStream, Error> {
    if let Some(l) = input.generics.lifetimes().next() {
        return Err(Error::new(
            l.span(),
            "a payload type may not borrow: a value read back from the ledger owns its data",
        ));
    }
    match &input.data {
        syn::Data::Struct(data) => struct_impl(&input, data),
        syn::Data::Enum(data) => enum_impl(&input, data),
        syn::Data::Union(_) => Err(Error::new(input.ident.span(), "a payload is a struct or an enum")),
    }
}

fn struct_impl(input: &syn::DeriveInput, data: &syn::DataStruct) -> Result<TokenStream, Error> {
    let name = &input.ident;
    // A unit struct and a fieldless struct are both records with no field. A tuple struct is
    // refused, because a record field needs a name and a tuple field has none.
    let empty: syn::punctuated::Punctuated<syn::Field, syn::Token![,]> = syn::punctuated::Punctuated::new();
    let fields = match &data.fields {
        syn::Fields::Named(f) => &f.named,
        syn::Fields::Unit => &empty,
        syn::Fields::Unnamed(_) => return Err(Error::new(
            input.ident.span(),
            "a payload struct must have named fields: a record field needs a name, and a tuple \
             field has none",
        )),
    };
    let mut names = Vec::new();
    let mut idents = Vec::new();
    let mut access = Vec::new();
    let mut tys = Vec::new();
    for f in fields {
        let id = f.ident.as_ref().expect("named");
        names.push(wire_name(id)?);
        idents.push(quote! { #id });
        access.push(quote! { &self.#id });
        tys.push(&f.ty);
    }
    let write = write_record(&names, &access, &tys);
    let read = read_record(quote! { Self }, &idents, &names, &tys);
    let fields_ty = describe_fields(&names, &tys);
    let ty_impl = type_impl(input, quote! { ::altcanton_contract::schema::TyDef::Record(#fields_ty) });

    let to_g = bounded(input, quote! { ::altcanton_contract::ToValue });
    let from_g = bounded(input, quote! { ::altcanton_contract::FromValue });
    let rec_g = bounded(input, quote! { ::altcanton_contract::ToValue + ::altcanton_contract::FromValue });
    let key_g = bounded(input, quote! { ::altcanton_contract::MapKey });
    let (to_i, ty_g, to_w) = to_g.split_for_impl();
    let (from_i, _, from_w) = from_g.split_for_impl();
    let (rec_i, _, rec_w) = rec_g.split_for_impl();
    let (key_i, _, key_w) = key_g.split_for_impl();
    Ok(quote! {
        impl #to_i ::altcanton_contract::ToValue for #name #ty_g #to_w {
            fn to_value(&self) -> ::altcanton_contract::Value {
                ::altcanton_contract::Value::Record(#write)
            }
        }
        impl #from_i ::altcanton_contract::FromValue for #name #ty_g #from_w {
            fn from_value(v: ::altcanton_contract::Value)
                -> ::core::result::Result<Self, ::altcanton_contract::__private::String>
            {
                let mut m = ::altcanton_contract::payload::record_fields(v)?;
                ::core::result::Result::Ok(#read)
            }
        }
        impl #rec_i ::altcanton_contract::PayloadRecord for #name #ty_g #rec_w {
            fn to_fields(&self) -> ::altcanton_contract::__private::BTreeMap<
                ::altcanton_contract::__private::String, ::altcanton_contract::Value>
            {
                #write
            }
            fn from_fields(mut m: ::altcanton_contract::__private::BTreeMap<
                ::altcanton_contract::__private::String, ::altcanton_contract::Value>)
                -> ::core::result::Result<Self, ::altcanton_contract::__private::String>
            {
                ::core::result::Result::Ok(#read)
            }
        }
        impl #key_i ::altcanton_contract::MapKey for #name #ty_g #key_w {}
        #ty_impl
    })
}

fn enum_impl(input: &syn::DeriveInput, data: &syn::DataEnum) -> Result<TokenStream, Error> {
    let name = &input.ident;
    if data.variants.is_empty() {
        return Err(Error::new(
            input.ident.span(),
            "a payload enum needs a variant: a value of a type with none cannot be built",
        ));
    }
    let unit_only = data.variants.iter().all(|v| matches!(v.fields, syn::Fields::Unit));
    let mut writes = Vec::new();
    let mut reads = Vec::new();
    let mut cons = Vec::new();
    let mut con_tys = Vec::new();
    for v in &data.variants {
        let vid = &v.ident;
        let con = wire_name(vid)?;
        cons.push(con.clone());
        if unit_only {
            writes.push(quote! {
                Self::#vid => ::altcanton_contract::Value::Enum(
                    ::altcanton_contract::__private::ToString::to_string(#con)),
            });
            reads.push(quote! { #con => ::core::result::Result::Ok(Self::#vid), });
            continue;
        }
        let ctx = quote! {
            |e: ::altcanton_contract::__private::String|
                ::altcanton_contract::__private::format!("constructor `{}`: {}", #con, e)
        };
        let con_ty = match &v.fields {
            syn::Fields::Unit => quote! { ::altcanton_contract::schema::Ty::Unit },
            syn::Fields::Unnamed(f) if f.unnamed.len() == 1 => {
                let ty = &f.unnamed[0].ty;
                quote_spanned! { ty.span() => <#ty as ::altcanton_contract::PayloadType>::describe(b) }
            }
            syn::Fields::Unnamed(f) => {
                let names: Vec<String> = (1..=f.unnamed.len()).map(|i| format!("_{i}")).collect();
                let tys: Vec<&syn::Type> = f.unnamed.iter().map(|f| &f.ty).collect();
                let fs = describe_fields(&names, &tys);
                quote! { ::altcanton_contract::schema::Ty::Record(#fs) }
            }
            syn::Fields::Named(f) => {
                let names = f.named.iter().map(|f| wire_name(f.ident.as_ref().expect("named")))
                    .collect::<Result<Vec<_>, _>>()?;
                let tys: Vec<&syn::Type> = f.named.iter().map(|f| &f.ty).collect();
                let fs = describe_fields(&names, &tys);
                quote! { ::altcanton_contract::schema::Ty::Record(#fs) }
            }
        };
        con_tys.push(con_ty);
        let (pat, payload, read) = match &v.fields {
            syn::Fields::Unit => (
                quote! { Self::#vid },
                quote! { ::altcanton_contract::Value::Unit },
                quote! {{
                    <() as ::altcanton_contract::FromValue>::from_value(x).map_err(#ctx)?;
                    Self::#vid
                }},
            ),
            syn::Fields::Unnamed(f) if f.unnamed.len() == 1 => {
                let ty = &f.unnamed[0].ty;
                (
                    quote! { Self::#vid(a) },
                    quote_spanned! { ty.span() => <#ty as ::altcanton_contract::ToValue>::to_value(a) },
                    quote! { Self::#vid(<#ty as ::altcanton_contract::FromValue>::from_value(x).map_err(#ctx)?) },
                )
            }
            syn::Fields::Unnamed(f) => {
                let binds: Vec<syn::Ident> = (0..f.unnamed.len())
                    .map(|i| syn::Ident::new(&format!("a{i}"), proc_macro2::Span::call_site()))
                    .collect();
                let names: Vec<String> = (1..=f.unnamed.len()).map(|i| format!("_{i}")).collect();
                let access: Vec<TokenStream> = binds.iter().map(|b| quote! { #b }).collect();
                let tys: Vec<&syn::Type> = f.unnamed.iter().map(|f| &f.ty).collect();
                let write = write_record(&names, &access, &tys);
                let idx: Vec<TokenStream> = (0..f.unnamed.len())
                    .map(|i| { let i = syn::Index::from(i); quote! { #i } })
                    .collect();
                let read = read_record(quote! { Self::#vid }, &idx, &names, &tys);
                (
                    quote! { Self::#vid(#(#binds),*) },
                    quote! { ::altcanton_contract::Value::Record(#write) },
                    quote! {{
                        let mut m = ::altcanton_contract::payload::record_fields(x).map_err(#ctx)?;
                        (|| -> ::core::result::Result<Self, ::altcanton_contract::__private::String> {
                            ::core::result::Result::Ok(#read)
                        })().map_err(#ctx)?
                    }},
                )
            }
            syn::Fields::Named(f) => {
                let ids: Vec<&syn::Ident> = f.named.iter().map(|f| f.ident.as_ref().expect("named")).collect();
                let names = ids.iter().map(|i| wire_name(i)).collect::<Result<Vec<_>, _>>()?;
                let fields: Vec<TokenStream> = ids.iter().map(|i| quote! { #i }).collect();
                // Bound to generated names, not the fields' own: a field named `m` would
                // otherwise be shadowed by the map `write_record` builds.
                let binds: Vec<syn::Ident> = (0..ids.len())
                    .map(|i| syn::Ident::new(&format!("__altcanton_f{i}"), proc_macro2::Span::call_site()))
                    .collect();
                let access: Vec<TokenStream> = binds.iter().map(|b| quote! { #b }).collect();
                let tys: Vec<&syn::Type> = f.named.iter().map(|f| &f.ty).collect();
                let write = write_record(&names, &access, &tys);
                let read = read_record(quote! { Self::#vid }, &fields, &names, &tys);
                (
                    quote! { Self::#vid { #(#ids: #binds),* } },
                    quote! { ::altcanton_contract::Value::Record(#write) },
                    quote! {{
                        let mut m = ::altcanton_contract::payload::record_fields(x).map_err(#ctx)?;
                        (|| -> ::core::result::Result<Self, ::altcanton_contract::__private::String> {
                            ::core::result::Result::Ok(#read)
                        })().map_err(#ctx)?
                    }},
                )
            }
        };
        writes.push(quote! {
            #pat => ::altcanton_contract::Value::Variant(
                ::altcanton_contract::__private::ToString::to_string(#con),
                ::altcanton_contract::__private::Box::new(#payload),
            ),
        });
        reads.push(quote! { #con => ::core::result::Result::Ok(#read), });
    }

    let read_body = if unit_only {
        quote! {
            match v {
                ::altcanton_contract::Value::Enum(c) => match c.as_str() {
                    #(#reads)*
                    other => ::core::result::Result::Err(::altcanton_contract::__private::format!(
                        "unknown constructor `{}`: the type has no variant of that name", other)),
                },
                other => ::core::result::Result::Err(::altcanton_contract::payload::expected("enum", &other)),
            }
        }
    } else {
        quote! {
            match v {
                ::altcanton_contract::Value::Variant(c, x) => {
                    let x = *x;
                    match c.as_str() {
                        #(#reads)*
                        other => ::core::result::Result::Err(::altcanton_contract::__private::format!(
                            "unknown constructor `{}`: the type has no variant of that name", other)),
                    }
                }
                other => ::core::result::Result::Err(::altcanton_contract::payload::expected("variant", &other)),
            }
        }
    };

    let def = if unit_only {
        quote! {{
            let mut v = ::altcanton_contract::__private::Vec::new();
            #(v.push(::altcanton_contract::__private::ToString::to_string(#cons));)*
            ::altcanton_contract::schema::TyDef::Enum(v)
        }}
    } else {
        quote! {{
            let mut v = ::altcanton_contract::__private::Vec::new();
            #(v.push((::altcanton_contract::__private::ToString::to_string(#cons), #con_tys));)*
            ::altcanton_contract::schema::TyDef::Variant(v)
        }}
    };
    let ty_impl = type_impl(input, def);
    let to_g = bounded(input, quote! { ::altcanton_contract::ToValue });
    let from_g = bounded(input, quote! { ::altcanton_contract::FromValue });
    let key_g = bounded(input, quote! { ::altcanton_contract::MapKey });
    let (to_i, ty_g, to_w) = to_g.split_for_impl();
    let (from_i, _, from_w) = from_g.split_for_impl();
    let (key_i, _, key_w) = key_g.split_for_impl();
    Ok(quote! {
        #ty_impl
        impl #to_i ::altcanton_contract::ToValue for #name #ty_g #to_w {
            fn to_value(&self) -> ::altcanton_contract::Value {
                match self { #(#writes)* }
            }
        }
        impl #from_i ::altcanton_contract::FromValue for #name #ty_g #from_w {
            fn from_value(v: ::altcanton_contract::Value)
                -> ::core::result::Result<Self, ::altcanton_contract::__private::String>
            {
                #read_body
            }
        }
        impl #key_i ::altcanton_contract::MapKey for #name #ty_g #key_w {}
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

    /// The second `.` of a range is not a field access, so the field after it is still rewritten.
    #[test]
    fn a_field_after_a_range_is_rewritten() {
        let fields = vec!["lo".to_string(), "hi".to_string(), "n".to_string()];
        let out = author::rewrite_fields(quote! { (lo..hi).contains(&n) && x.hi > 0 },
            &fields, &quote!(self)).to_string();
        assert_eq!(out, quote! { (self.lo..self.hi).contains(&self.n) && x.hi > 0 }.to_string());
    }

    /// `this` becomes the contract only where it stands for a value (#372, S1). Each guard that
    /// keeps a `this` as written has one case here: after a field access's `.`, in a path
    /// (`x::this`, `this::f`), as a macro (`this!(..)`), and inside a group. After a range's `..`
    /// it is a value, so it is rewritten.
    #[test]
    fn this_is_rewritten_only_where_it_is_a_value() {
        let out = author::replace_this(
            quote! { f(this.owner, x.this, m::this, this::g(), this!(1), (lo..this), [this]) },
            &quote!(self)).to_string();
        assert_eq!(out,
            quote! { f(self.owner, x.this, m::this, this::g(), this!(1), (lo..self), [self]) }.to_string());
    }

    #[test]
    fn an_argument_on_an_impl_is_rejected() {
        let out = expand(
            quote! { module = "iou" },
            quote! { impl Template for Iou {} },
            Which::Template,
        )
        .expect_err("arguments are rejected")
        .to_string();
        assert!(out.starts_with("on an impl block `#[template]` takes no arguments"), "{out}");
    }

    #[test]
    fn a_unit_struct_derives_a_record_with_no_field() {
        let out = payload_impl(syn::parse_quote! { pub struct Archive; }).unwrap().to_string();
        assert!(out.contains("PayloadRecord for Archive"), "{out}");
        assert_eq!(out.matches("take_field ::").count(), 0, "{out}");
    }

    #[test]
    fn derive_rejects_a_tuple_struct_because_a_record_field_needs_a_name() {
        let out = payload_impl(syn::parse_quote! { pub struct Wrong(i64); })
            .unwrap_err()
            .to_compile_error()
            .to_string();
        assert!(out.contains("named fields"), "{out}");
    }

    #[test]
    fn derive_reads_each_field_by_its_name_in_both_impls() {
        let out = payload_impl(syn::parse_quote! {
            pub struct Iou { pub owner: String, pub amount: i64 }
        }).unwrap().to_string();
        // `FromValue` and `PayloadRecord::from_fields` each read both fields.
        assert_eq!(out.matches("take_field ::").count(), 4, "{out}");
        assert!(out.contains("\"owner\""), "{out}");
        assert!(out.contains("\"amount\""), "{out}");
    }

    /// A generic payload is legal: the encoding carries no type name. Each impl bounds the
    /// parameter by the trait it implements.
    #[test]
    fn a_generic_payload_bounds_its_parameters() {
        let out = payload_impl(syn::parse_quote! { pub struct Pair<A, B> { pub a: A, pub b: B } })
            .unwrap()
            .to_string();
        assert!(out.contains("A : :: altcanton_contract :: ToValue"), "{out}");
        assert!(out.contains("B : :: altcanton_contract :: FromValue"), "{out}");
    }

    #[test]
    fn a_borrowing_payload_is_rejected() {
        let out = payload_impl(syn::parse_quote! { pub struct Bad<'a> { pub a: &'a str } })
            .unwrap_err()
            .to_compile_error()
            .to_string();
        assert!(out.contains("may not borrow"), "{out}");
    }

    #[test]
    fn a_raw_field_identifier_unraws_to_its_plain_name() {
        let out = payload_impl(syn::parse_quote! { pub struct Bad { pub r#type: i64 } })
            .unwrap()
            .to_string();
        assert!(out.contains("\"type\""), "{out}");
        assert!(!out.contains("\"r#type\""), "{out}");
    }

    #[test]
    fn a_unit_only_enum_is_an_enum_and_any_other_a_variant() {
        let e = payload_impl(syn::parse_quote! { enum Color { Red, Green } }).unwrap().to_string();
        assert!(e.contains("Value :: Enum"), "{e}");
        assert!(!e.contains("Value :: Variant"), "{e}");
        let v = payload_impl(syn::parse_quote! { enum Shape { Dot, Circle(Int), Rect { w: Int, h: Int } } })
            .unwrap().to_string();
        assert!(v.contains("Value :: Variant"), "{v}");
        assert!(!v.contains("Value :: Enum"), "{v}");
        assert!(!v.contains("PayloadRecord"), "an enum is never a template: {v}");
    }

    #[test]
    fn an_empty_enum_is_rejected() {
        let out = payload_impl(syn::parse_quote! { enum Never {} })
            .unwrap_err().to_compile_error().to_string();
        assert!(out.contains("needs a variant"), "{out}");
    }
}
