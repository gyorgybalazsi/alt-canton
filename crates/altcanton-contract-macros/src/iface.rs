//! `#[interface]`, `#[implements]`, and `#[choice]` on an `impl InterfaceChoice` (#264, the
//! interfaces design, I2).

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Error, FnArg, ImplItem, ItemImpl, ItemTrait, Pat, ReturnType, TraitItem, Type, parse_quote, spanned::Spanned};

/// One method as the author declared it.
struct Method {
    sig: syn::Signature,
    name: syn::Ident,
    /// The ledger parameter's name, for an update method.
    ledger: Option<syn::Ident>,
    args: Vec<(syn::Ident, Type)>,
    /// What the instance's method returns, as written.
    declared: Type,
    /// Its result: `R` of `Update<R>`, or the declared type.
    result: Type,
    fallible: bool,
}

/// `&dyn Ledger`, however the path to `Ledger` is spelled.
fn is_ledger(ty: &Type) -> bool {
    let Type::Reference(r) = ty else { return false };
    let Type::TraitObject(o) = &*r.elem else { return false };
    o.bounds.iter().any(|b| matches!(b, syn::TypeParamBound::Trait(t)
        if t.path.segments.last().is_some_and(|s| s.ident == "Ledger")))
}

fn method(f: &syn::TraitItemFn) -> syn::Result<Method> {
    // The generated trait is rebuilt from the signature, so an attribute would be dropped; a
    // `#[cfg]` dropped silently would keep a method the author meant to remove.
    if let Some(a) = f.attrs.iter().find(|a| !a.path().is_ident("doc")) {
        return Err(Error::new(a.span(), "an interface method takes no attribute but a doc comment"));
    }
    if f.default.is_some() {
        return Err(Error::new(f.span(), "an interface method has no body: each instance gives it"));
    }
    if !f.sig.generics.params.is_empty() {
        return Err(Error::new(f.sig.generics.span(), "an interface method may not be generic"));
    }
    let mut inputs = f.sig.inputs.iter();
    match inputs.next() {
        Some(FnArg::Receiver(r)) if matches!(r.kind, syn::ReceiverKind::Reference(_, _, None)) => {}
        _ => return Err(Error::new(f.sig.span(), "an interface method takes `&self` first")),
    }
    let mut ledger = None;
    let mut args = Vec::new();
    for (i, a) in inputs.enumerate() {
        let FnArg::Typed(pt) = a else { unreachable!("only the first input is a receiver") };
        let Pat::Ident(id) = &*pt.pat else {
            return Err(Error::new(pt.pat.span(), "an interface method's parameters are plain names"));
        };
        if i == 0 && is_ledger(&pt.ty) {
            ledger = Some(id.ident.clone());
        } else if is_ledger(&pt.ty) {
            return Err(Error::new(pt.span(), "an update method takes the ledger right after `&self`"));
        } else {
            args.push((id.ident.clone(), (*pt.ty).clone()));
        }
    }
    let declared: Type = match &f.sig.output {
        ReturnType::Default => parse_quote!(()),
        ReturnType::Type(_, t) => (**t).clone(),
    };
    let (result, fallible) = match crate::author::result_of(&declared) {
        Some(r) => (r, true),
        None => (declared.clone(), false),
    };
    Ok(Method { sig: f.sig.clone(), name: f.sig.ident.clone(), ledger, args, declared, result, fallible })
}

/// `#[interface(view = V)]` on a trait.
pub fn interface(attr: TokenStream, t: ItemTrait) -> syn::Result<TokenStream> {
    let (view, requires): (Type, Vec<syn::Path>) = {
        let parser = |input: syn::parse::ParseStream| {
            let k: syn::Ident = input.parse()?;
            if k != "view" {
                return Err(Error::new(k.span(), "`#[interface]` takes `view = YourViewType`"));
            }
            input.parse::<syn::Token![=]>()?;
            let ty: Type = input.parse()?;
            let mut requires = Vec::new();
            if !input.is_empty() {
                input.parse::<syn::Token![,]>()?;
                let k: syn::Ident = input.parse()?;
                if k != "requires" {
                    return Err(Error::new(k.span(),
                        "`#[interface]` takes `view = YourViewType` and, optionally, `requires(OtherInterface, ..)`"));
                }
                let content;
                syn::parenthesized!(content in input);
                requires = content.parse_terminated(syn::Path::parse_mod_style, syn::Token![,])?
                    .into_iter().collect();
                if requires.is_empty() {
                    return Err(Error::new(k.span(), "`requires()` names at least one interface; leave it out otherwise"));
                }
                // Two equal paths name one interface. Two different paths to one interface
                // fail later, at the const assert below or as conflicting `Requires` impls.
                for (i, p) in requires.iter().enumerate() {
                    let text = quote!(#p).to_string();
                    if requires[..i].iter().any(|q| quote!(#q).to_string() == text) {
                        return Err(Error::new_spanned(p, "`requires(..)` names each interface once"));
                    }
                }
                input.parse::<Option<syn::Token![,]>>()?;
            }
            if !input.is_empty() {
                return Err(input.error("`#[interface]` takes only `view = YourViewType` and `requires(..)`"));
            }
            Ok((ty, requires))
        };
        syn::parse::Parser::parse2(parser, attr)?
    };
    if !t.generics.params.is_empty() {
        return Err(Error::new(t.generics.span(), "an interface may not be generic: its name is a wire identity"));
    }
    if !t.supertraits.is_empty() {
        return Err(Error::new(t.supertraits.span(),
            "an interface names no supertrait; write `#[interface(view = .., requires(OtherInterface))]` for Daml's `requires`"));
    }
    let mut methods = Vec::new();
    for it in &t.items {
        match it {
            TraitItem::Fn(f) => methods.push(method(f)?),
            other => return Err(Error::new(other.span(), "an interface declares methods only")),
        }
    }
    if let Some(m) = methods.iter().find(|m| m.name == "view") {
        return Err(Error::new(m.name.span(), "`view` is every interface's own; name the method otherwise"));
    }
    // `Iface`'s own methods: a method of one of these names would be shadowed at `this.name()`.
    if let Some(m) = methods.iter().find(|m| ["handle", "from_handle", "__call_pure", "__call_update"]
        .iter().any(|r| m.name == r))
    {
        return Err(Error::new(m.name.span(), "an `Iface` method has this name; name the method otherwise"));
    }

    let vis = &t.vis;
    let name = &t.ident;
    let name_str = name.to_string();
    let instance = format_ident!("{}Instance", name);
    let attrs = &t.attrs;
    let ac = quote!(::altcanton_contract);

    let mut iface_sigs = Vec::new();
    let mut iface_impls = Vec::new();
    let mut inst_sigs = Vec::new();
    let mut metas = Vec::new();
    let mut descs = Vec::new();
    let mut arms = Vec::new();
    for m in &methods {
        let mname = &m.name;
        let mstr = mname.to_string();
        let update = m.ledger.is_some();
        let result = &m.result;
        let arg_names: Vec<&syn::Ident> = m.args.iter().map(|(n, _)| n).collect();
        let arg_tys: Vec<&Type> = m.args.iter().map(|(_, t)| t).collect();
        let n = m.args.len();
        let ledger_param = m.ledger.as_ref().map(|l| quote!(#l: &dyn #ac::Ledger,));
        let sig = quote!(fn #mname(&self, #ledger_param #(#arg_names: #arg_tys),*) -> #ac::Update<#result>);
        iface_sigs.push(quote!(#sig;));
        let call = match &m.ledger {
            Some(l) => quote!(self.__call_update(#l, #mstr, __args)),
            None => quote!(self.__call_pure(#mstr, __args)),
        };
        iface_impls.push(quote! {
            #sig {
                let __args = #ac::interface::pack_args(#ac::__private::vec![
                    #(#ac::ToValue::to_value(&#arg_names)),*
                ]);
                <#result as #ac::FromValue>::from_value(#call?)
            }
        });
        let declared_sig = &m.sig;
        inst_sigs.push(quote!(#declared_sig;));
        metas.push(quote!((#mstr, #update)));
        descs.push(quote! {
            #ac::interface::MethodDesc {
                name: #mstr,
                arg: #ac::interface::args_ty(#ac::__private::vec![
                    #(<#arg_tys as #ac::schema::PayloadType>::describe(b)),*
                ]),
                result: <#result as #ac::schema::PayloadType>::describe(b),
                update: #update,
            }
        });
        let pass_ledger = m.ledger.as_ref().map(|_| quote!(__l,));
        let unwrap = m.fallible.then(|| quote!(?));
        let _ = &m.declared;
        arms.push(quote! {
            #mstr => {
                let mut __a = #ac::interface::unpack_args(__arg, #n)?.into_iter();
                #(let #arg_names: #arg_tys = #ac::FromValue::from_value(
                    __a.next().expect("unpack_args answers exactly n values"))?;)*
                let __r: #result = <__T as #instance>::#mname(__t, #pass_ledger #(#arg_names),*)#unwrap;
                ::core::result::Result::Ok(#ac::ToValue::to_value(&__r))
            }
        });
    }

    Ok(quote! {
        #(#attrs)*
        #vis trait #name {
            #(#iface_sigs)*
        }

        /// What a template gives to implement the interface: its view and every method. Write
        /// `#[implements(..)]` on the impl. A template implements every interface this one
        /// requires first.
        #vis trait #instance: #ac::Template #(+ #ac::Implements<dyn #requires>)* {
            fn view(&self) -> #view;
            #(#inst_sigs)*
        }

        impl #name for #ac::Iface<dyn #name> {
            #(#iface_impls)*
        }

        impl #ac::Interface for dyn #name {
            // `crate::` is deliberate: the constants live in the crate that declares the
            // interface, whose `module!` names its module and version.
            const MODULE: &'static str = crate::__ALTCANTON_MODULE;
            const NAME: &'static str = #name_str;
            const VERSION: &'static str = crate::__ALTCANTON_VERSION;
            const METHODS: &'static [(&'static str, bool)] = &[#(#metas),*];
            const REQUIRES: &'static [(&'static str, &'static str)] = &[
                #((<dyn #requires as #ac::Interface>::MODULE, <dyn #requires as #ac::Interface>::NAME)),*
            ];
            type View = #view;
            fn describe_methods(b: &mut #ac::schema::SchemaBuilder) -> #ac::__private::Vec<#ac::interface::MethodDesc> {
                let _ = &b;
                #ac::__private::vec![#(#descs),*]
            }
        }

        #(impl #ac::Requires<dyn #requires> for dyn #name {})*

        // Daml's `requires` (I10): no interface twice, not itself, and the list transitively
        // closed, so every interface a listed one requires is listed too.
        const _: () = {
            const LIST: &[(&str, &str)] = <dyn #name as #ac::Interface>::REQUIRES;
            assert!(#ac::count_pair(LIST, crate::__ALTCANTON_MODULE, #name_str) == 0,
                concat!("#[interface]: ", #name_str, " requires itself"));
            #(assert!(
                #ac::count_pair(LIST, <dyn #requires as #ac::Interface>::MODULE,
                    <dyn #requires as #ac::Interface>::NAME) == 1,
                concat!("#[interface]: ", #name_str, " requires ", stringify!(#requires), " twice"));
            assert!(
                #ac::all_listed(<dyn #requires as #ac::Interface>::REQUIRES, LIST),
                concat!("#[interface]: ", #name_str, " requires ", stringify!(#requires),
                        ", and not every interface that one requires; list them all, as Daml does"));)*
        };

        impl #ac::schema::PayloadType for dyn #name {
            fn describe(_: &mut #ac::schema::SchemaBuilder) -> #ac::schema::Ty {
                #ac::schema::Ty::Interface(#ac::__private::format!("{}:{}",
                    <dyn #name as #ac::Interface>::MODULE, #name_str))
            }
        }

        impl dyn #name {
            #[doc(hidden)]
            pub fn __altcanton_view<__T: #instance>(__t: &__T) -> #ac::Value {
                #ac::ToValue::to_value(&<__T as #instance>::view(__t))
            }
            #[doc(hidden)]
            pub fn __altcanton_call<__T: #instance>(__t: &__T, __l: &dyn #ac::Ledger, __m: &str, __arg: #ac::Value)
                -> #ac::Update<#ac::Value>
            {
                let _ = (&__t, &__l, &__arg);
                match __m {
                    #(#arms)*
                    _ => ::core::result::Result::Err(#ac::__private::format!(
                        "interface {} has no method {}", #name_str, __m)),
                }
            }
        }
    })
}

/// `#[implements(I)]` on `impl IInstance for T`.
pub fn implements(attr: TokenStream, item: ItemImpl) -> syn::Result<TokenStream> {
    let path: syn::Path = syn::parse2(attr)
        .map_err(|e| Error::new(e.span(), "`#[implements]` names the interface: `#[implements(Asset)]`"))?;
    if item.trait_.is_none() {
        return Err(Error::new(item.span(), "`#[implements(I)]` goes on `impl IInstance for YourTemplate`"));
    }
    let ty = &item.self_ty;
    let ac = quote!(::altcanton_contract);
    Ok(quote! {
        #item
        impl #ac::Implements<dyn #path> for #ty {
            fn view_value(&self) -> #ac::Value { <dyn #path>::__altcanton_view::<Self>(self) }
            fn call_method(&self, l: &dyn #ac::Ledger, method: &str, arg: #ac::Value)
                -> #ac::Update<#ac::Value>
            {
                <dyn #path>::__altcanton_call::<Self>(self, l, method, arg)
            }
        }
    })
}

/// `#[choice]` on `impl InterfaceChoice for X`: the items the author left out.
pub fn interface_choice_items(attr: TokenStream, item: &mut ItemImpl) -> syn::Result<Vec<ImplItem>> {
    let mut out: Vec<ImplItem> = Vec::new();
    let mut consuming: Option<bool> = None;
    for a in crate::author::parse_args(attr)? {
        let name = a.name.to_string();
        match (name.as_str(), &a.body) {
            ("consuming" | "nonconsuming", None) if consuming.is_some() => return Err(Error::new(a.name.span(),
                "a choice is `consuming` or `nonconsuming`, once; keep one of the two")),
            ("consuming", None) => consuming = Some(true),
            ("nonconsuming", None) => consuming = Some(false),
            _ => return Err(Error::new(a.name.span(),
                "an interface choice takes `consuming` or `nonconsuming`; write \
                 `fn controllers(&self, this: &Iface<dyn YourInterface>) -> Update<Vec<Party>>` for its controllers")),
        }
    }
    let has = |n: &str| item.items.iter().any(|it| match it {
        ImplItem::Type(t) => t.ident == n,
        ImplItem::Const(c) => c.ident == n,
        _ => false,
    });
    let has_iface = has("Iface");
    let has_result = has("Result");
    let has_consuming = has("CONSUMING");
    let exercise = item.items.iter_mut().find_map(|it| match it {
        ImplItem::Fn(f) if f.sig.ident == "exercise" => Some(f),
        _ => None,
    });
    let Some(f) = exercise else {
        return Err(Error::new(item.self_ty.span(),
            "an interface choice needs `fn exercise(self, l: &dyn Ledger, this: Iface<dyn YourInterface>)`"));
    };
    if !has_iface {
        let Some(FnArg::Typed(pt)) = f.sig.inputs.iter().nth(2) else {
            return Err(Error::new(f.sig.span(), "`#[choice]` reads the interface from `exercise`'s third parameter, `this: Iface<dyn YourInterface>`"));
        };
        let inner = match &*pt.ty {
            Type::Path(p) => p.path.segments.last().filter(|s| s.ident == "Iface").and_then(|s| match &s.arguments {
                syn::PathArguments::AngleBracketed(a) => match a.args.first() {
                    Some(syn::GenericArgument::Type(t)) => Some(t.clone()),
                    _ => None,
                },
                _ => None,
            }),
            _ => None,
        };
        let Some(inner) = inner else {
            return Err(Error::new(pt.ty.span(), "`this` is written `Iface<dyn YourInterface>`"));
        };
        out.push(parse_quote!(type Iface = #inner;));
    }
    if !has_result {
        let ReturnType::Type(_, ret) = &f.sig.output else {
            return Err(Error::new(f.sig.span(), "`exercise` returns `Update<R>`"));
        };
        let Some(r) = crate::author::result_of(ret) else {
            return Err(Error::new(ret.span(), "`#[choice]` reads the result from `Update<R>`; write `type Result = R;` otherwise"));
        };
        out.push(parse_quote!(type Result = #r;));
    }
    if has_consuming && consuming.is_some() {
        return Err(Error::new(item.self_ty.span(), "this choice writes `const CONSUMING` too; keep one of the two"));
    }
    if !has_consuming {
        let v = consuming.unwrap_or(true);
        out.push(parse_quote!(const CONSUMING: bool = #v;));
    }
    match f.sig.inputs.len() {
        3 => f.sig.inputs.push(parse_quote!(_: ::altcanton_contract::ContractId<Self::Iface>)),
        4 => {}
        _ => return Err(Error::new(f.sig.inputs.span(),
            "`exercise` takes `(self, l: &dyn Ledger, this: Iface<dyn YourInterface>)`, and optionally \
             `self_id: ContractId<dyn YourInterface>` after it")),
    }
    Ok(out)
}
