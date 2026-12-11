//! The shorter forms of `#[template]` and `#[choice]` (the contract boilerplate design, B1, B4).
//!
//! `#[choice]` fills in what the `exercise` signature already says, defaults to consuming, and
//! takes the party lists as arguments. `#[template(..)]` on a struct derives the payload
//! conversion and writes the whole `impl Template` from its arguments.

use proc_macro2::{Group, Ident, Spacing, TokenStream, TokenTree};
use quote::{quote, quote_spanned};
use syn::parse::{ParseStream, Parser};
use syn::{Error, Expr, ImplItem, ItemImpl, ItemStruct, Type, parse_quote, spanned::Spanned};

/// One argument: a bare flag such as `nonconsuming`, or a name with its parenthesized body.
pub struct Arg {
    pub name: Ident,
    pub body: Option<TokenStream>,
}

/// Parses `a, b(..), c(..)` into its arguments.
pub fn parse_args(attr: TokenStream) -> syn::Result<Vec<Arg>> {
    let parser = |input: ParseStream| {
        let mut out = Vec::new();
        while !input.is_empty() {
            let name: Ident = input.parse()?;
            let body = if input.peek(syn::token::Paren) {
                let content;
                syn::parenthesized!(content in input);
                Some(content.parse::<TokenStream>()?)
            } else {
                None
            };
            out.push(Arg { name, body });
            if input.is_empty() { break; }
            input.parse::<syn::Token![,]>()?;
        }
        Ok(out)
    };
    parser.parse2(attr)
}

/// The comma-separated items of an argument's body.
fn items(body: &TokenStream) -> syn::Result<Vec<Expr>> {
    let parser = syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated;
    Ok(parser.parse2(body.clone())?.into_iter().collect())
}

/// Rewrites every bare `field` in `tokens` to `<base>.field`. A name after a `.` (not a range's
/// `..`) or a `::`, or before a `!` or a `::`, is not a field and stays as written. It works by
/// name, not by scope, so a closure parameter or binding that shares a field's name is rewritten
/// too and fails to compile; that limit is documented for authors. So `count >= 0` becomes
/// `self.count >= 0` and `owner != watcher` becomes `self.owner != self.watcher`, while
/// `x.owner`, `owner::f`, `Int::new(1)` and `format!` keep their meaning.
pub fn rewrite_fields(tokens: TokenStream, fields: &[String], base: &TokenStream) -> TokenStream {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out = TokenStream::new();
    for (i, tt) in trees.iter().enumerate() {
        match tt {
            TokenTree::Ident(id) if fields.iter().any(|f| id == f) => {
                // A field access's single `.`, not the second `.` of a range's `..`.
                let after_dot = i > 0 && matches!(&trees[i - 1], TokenTree::Punct(p) if p.as_char() == '.')
                    && !(i > 1 && matches!(&trees[i - 2],
                        TokenTree::Punct(p) if p.as_char() == '.' && p.spacing() == Spacing::Joint));
                let after_path = i > 1
                    && matches!(&trees[i - 1], TokenTree::Punct(p) if p.as_char() == ':')
                    && matches!(&trees[i - 2], TokenTree::Punct(p) if p.as_char() == ':' && p.spacing() == Spacing::Joint);
                // A macro's `!` comes before its group; `!=` is a comparison and keeps the field.
                let before_macro = matches!(trees.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!')
                    && matches!(trees.get(i + 2), Some(TokenTree::Group(_)));
                let before_path = matches!(trees.get(i + 1),
                    Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == Spacing::Joint);
                let before_bang_or_path = before_macro || before_path;
                if after_dot || after_path || before_bang_or_path {
                    out.extend([tt.clone()]);
                } else {
                    out.extend(base.clone());
                    out.extend(quote_spanned!(id.span()=> . #id));
                }
            }
            TokenTree::Group(g) => {
                let mut ng = Group::new(g.delimiter(), rewrite_fields(g.stream(), fields, base));
                ng.set_span(g.span());
                out.extend([TokenTree::Group(ng)]);
            }
            other => out.extend([other.clone()]),
        }
    }
    out
}

/// A party list's body: each item a field of `base` or a path into one (`terms.issuer`), or, when
/// `allow_self`, a path into the choice argument (`self.field`).
fn party_list(body: &TokenStream, base: &TokenStream, allow_self: bool, what: &str)
    -> syn::Result<TokenStream>
{
    let mut pushes = Vec::new();
    for e in items(body)? {
        // A field, or a path into a nested record (`terms.issuer`). The root names the template's
        // field; for a choice, `self.x...` names the argument's instead.
        let mut root = &e;
        while let Expr::Field(f) = root { root = &f.base; }
        let access = match root {
            Expr::Path(p) if p.qself.is_none() && p.path.is_ident("self") && allow_self && !std::ptr::eq(root, &e) => quote!(#e),
            Expr::Path(p) if p.qself.is_none() && p.path.get_ident().is_some() && !p.path.is_ident("self") => {
                quote!(#base.#e)
            }
            _ => return Err(Error::new(e.span(), format!(
                "each {what} is a field name or a path into one, such as `terms.issuer`{}",
                if allow_self { ", of the template, or `self.field` of the choice argument" } else { "" },
            ))),
        };
        pushes.push(quote_spanned!(e.span()=>
            ::altcanton_contract::Parties::extend_into(&#access, &mut __parties);));
    }
    Ok(quote! {
        let mut __parties = ::altcanton_contract::__private::Vec::new();
        #(#pushes)*
        __parties
    })
}

/// A template's party list (the #372 design, E1 and E2). Each item is a field path or an
/// expression, mixed freely, and the list is read as a set by the host.
///
/// - **A field path** is a bare field or a `.`-chain rooted at one (`owner`, `terms.issuer`). It
///   generates exactly the tokens it did before expressions were accepted, so a guest that names
///   only paths compiles to the same bytes. A chain rooted at `this` (`this.owner`) is a path too,
///   rooted at the contract.
/// - **Anything else is an expression** over the template's fields, named bare or through `this`,
///   as in `ensure`: `this` becomes `self`, then `rewrite_fields` rewrites every bare field. The
///   value of each item is anything that implements `Parties`.
///
/// **A bare name alone is always a path**, so it is read as a field: `signatory(ADMIN)` is
/// `self.ADMIN`, while `signatory((ADMIN))` is an expression and names the constant. That holds
/// for a bare `this` too: alone it reads a field named `this`, while inside an expression it is
/// the contract, so a field named `this` is `this.this` there (a name after a `.` is never
/// rewritten). Like `rewrite_fields`, the `this` rewrite works by name, not scope, so a closure
/// parameter or a binding named `this` becomes `self` and fails to compile.
///
/// `self` is refused anywhere in an item (Q6), before the `this` rewrite runs, so `this.owner`
/// is never caught by it: in a party clause `self` is a choice's argument, and a template has none.
/// A module path, `self::helpers::f(..)`, is not refused, since there `self` names the module.
fn template_party_list(body: &TokenStream, fields: &[String], what: &str) -> syn::Result<TokenStream> {
    let base = quote!(self);
    let mut pushes = Vec::new();
    for e in items(body)? {
        let tokens = quote!(#e);
        if let Some(span) = find_self(tokens.clone()) {
            return Err(Error::new(span, format!(
                "a template's {what} names its fields as `owner` or `this.owner`; `self` is a \
                 choice's argument, and a template has none")));
        }
        let mut root = &e;
        while let Expr::Field(f) = root { root = &f.base; }
        let root_ident = match root {
            Expr::Path(p) if p.qself.is_none() && p.attrs.is_empty() => p.path.get_ident(),
            _ => None,
        };
        let is_chain = !std::ptr::eq(root, &e);
        let access = match root_ident {
            // `this.owner`: the contract's own field, through `this`.
            Some(id) if id == "this" && is_chain => replace_this(tokens, &base),
            // `owner`, `terms.issuer`: today's form, today's tokens.
            Some(_) => quote!(#base.#e),
            None => {
                let rewritten = rewrite_fields(replace_this(tokens, &base), fields, &base);
                quote!((#rewritten))
            }
        };
        pushes.push(quote_spanned!(e.span()=>
            ::altcanton_contract::Parties::extend_into(&#access, &mut __parties);));
    }
    Ok(quote! {
        let mut __parties = ::altcanton_contract::__private::Vec::new();
        #(#pushes)*
        __parties
    })
}

/// The span of the first `self` token in `tokens` that is not a module path's root (`self::`),
/// groups included.
fn find_self(tokens: TokenStream) -> Option<proc_macro2::Span> {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    trees.iter().enumerate().find_map(|(i, tt)| match tt {
        TokenTree::Ident(id) if id == "self" => {
            let module = matches!(trees.get(i + 1),
                Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == Spacing::Joint);
            (!module).then(|| id.span())
        }
        TokenTree::Group(g) => find_self(g.stream()),
        _ => None,
    })
}

/// Rewrites every bare `this` in `tokens` to `base`. A `this` after a `.` or a `::`, or before a
/// `::` or a macro's `!`, names something else and stays as written.
pub fn replace_this(tokens: TokenStream, base: &TokenStream) -> TokenStream {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out = TokenStream::new();
    for (i, tt) in trees.iter().enumerate() {
        match tt {
            TokenTree::Ident(id) if id == "this" => {
                let punct = |j: Option<usize>, c: char| j.and_then(|j| trees.get(j))
                    .is_some_and(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == c));
                let after_dot = punct(i.checked_sub(1), '.')
                    && !(i > 1 && matches!(&trees[i - 2],
                        TokenTree::Punct(p) if p.as_char() == '.' && p.spacing() == Spacing::Joint));
                let after_path = punct(i.checked_sub(1), ':') && i > 1 && matches!(&trees[i - 2],
                    TokenTree::Punct(p) if p.as_char() == ':' && p.spacing() == Spacing::Joint);
                let before_path = matches!(trees.get(i + 1),
                    Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == Spacing::Joint);
                let before_macro = punct(Some(i + 1), '!')
                    && matches!(trees.get(i + 2), Some(TokenTree::Group(_)));
                if after_dot || after_path || before_path || before_macro {
                    out.extend([tt.clone()]);
                } else {
                    // The author's span, so an error in the rewritten expression points at `this`.
                    out.extend(base.clone().into_iter().map(|mut t| { t.set_span(id.span()); t }));
                }
            }
            TokenTree::Group(g) => {
                let mut ng = Group::new(g.delimiter(), replace_this(g.stream(), base));
                ng.set_span(g.span());
                out.extend([TokenTree::Group(ng)]);
            }
            other => out.extend([other.clone()]),
        }
    }
    out
}

fn has_fn(item: &ItemImpl, name: &str) -> bool {
    item.items.iter().any(|it| matches!(it, ImplItem::Fn(f) if f.sig.ident == name))
}
fn has_type(item: &ItemImpl, name: &str) -> bool {
    item.items.iter().any(|it| matches!(it, ImplItem::Type(t) if t.ident == name))
}
fn has_const(item: &ItemImpl, name: &str) -> bool {
    item.items.iter().any(|it| matches!(it, ImplItem::Const(c) if c.ident == name))
}

/// `R` in a return type written `Update<R>` or `Result<R, E>`.
pub fn result_of(ty: &Type) -> Option<Type> {
    let Type::Path(p) = ty else { return None };
    let last = p.path.segments.last()?;
    let syn::PathArguments::AngleBracketed(args) = &last.arguments else { return None };
    let first = args.args.first()?;
    let syn::GenericArgument::Type(t) = first else { return None };
    let ok = (last.ident == "Update" && args.args.len() == 1)
        || (last.ident == "Result" && args.args.len() == 2);
    ok.then(|| t.clone())
}

/// Refuses a second occurrence of one argument. Keeping only the last `signatory(..)` or
/// `controller(..)` would drop parties from an authorization rule without a word.
fn once(seen: &mut Vec<String>, key: &str, span: proc_macro2::Span, written: &str) -> syn::Result<()> {
    if seen.iter().any(|k| k == key) {
        let parties = if key == "agreement" { "" } else { ", listing every party in one argument" };
        return Err(Error::new(span, format!("`{written}` is given twice; write it once{parties}")));
    }
    seen.push(key.to_string());
    Ok(())
}

/// B1: the choice items the author left out, from the signature and the arguments.
pub fn choice_items(attr: TokenStream, item: &ItemImpl) -> syn::Result<Vec<ImplItem>> {
    let mut out: Vec<ImplItem> = Vec::new();
    let mut consuming: Option<(bool, proc_macro2::Span)> = None;
    let mut controller = None;
    let mut observer = None;
    let mut seen = Vec::new();
    for a in parse_args(attr)? {
        let name = a.name.to_string();
        if name == "consuming" || name == "nonconsuming" {
            if consuming.is_some() {
                return Err(Error::new(a.name.span(),
                    "a choice is `consuming` or `nonconsuming`, once; keep one of the two"));
            }
        } else if name == "controller" || name == "observer" {
            once(&mut seen, &name, a.name.span(), &name)?;
        }
        match (name.as_str(), &a.body) {
            ("consuming", None) => consuming = Some((true, a.name.span())),
            ("nonconsuming", None) => consuming = Some((false, a.name.span())),
            ("controller", Some(b)) => controller = Some((b.clone(), a.name.span())),
            ("observer", Some(b)) => observer = Some((b.clone(), a.name.span())),
            _ => return Err(Error::new(a.name.span(),
                "`#[choice]` takes `consuming`, `nonconsuming`, `controller(..)` and `observer(..)`")),
        }
    }

    let exercise = item.items.iter().find_map(|it| match it {
        ImplItem::Fn(f) if f.sig.ident == "exercise" => Some(f),
        _ => None,
    });

    if !has_type(item, "Tpl") {
        let Some(f) = exercise else {
            return Err(Error::new(item.self_ty.span(), "a choice needs `fn exercise(self, l: &dyn Ledger, t: YourTemplate)`"));
        };
        let Some(syn::FnArg::Typed(pt)) = f.sig.inputs.iter().nth(2) else {
            return Err(Error::new(f.sig.span(),
                "`#[choice]` reads the template from `exercise`'s third parameter; write `type Tpl` or give it one"));
        };
        let ty = &pt.ty;
        out.push(parse_quote!(type Tpl = #ty;));
    }
    if !has_type(item, "Result") {
        let Some(f) = exercise else { return Ok(out) };
        let syn::ReturnType::Type(_, ret) = &f.sig.output else {
            return Err(Error::new(f.sig.span(), "`exercise` returns `Update<R>`"));
        };
        let Some(r) = result_of(ret) else {
            return Err(Error::new(ret.span(),
                "`#[choice]` reads the result from a return type written `Update<R>` or `Result<R, String>`; write `type Result = R;` for any other spelling"));
        };
        out.push(parse_quote!(type Result = #r;));
    }
    match (has_const(item, "CONSUMING"), consuming) {
        (true, Some((_, span))) => return Err(Error::new(span,
            "this choice writes `const CONSUMING` too; keep one of the two")),
        (true, None) => {}
        (false, c) => {
            let v = c.map(|(v, _)| v).unwrap_or(true);
            out.push(parse_quote!(const CONSUMING: bool = #v;));
        }
    }
    let tpl = quote!(__tpl);
    if let Some((body, span)) = controller {
        if has_fn(item, "controllers") {
            return Err(Error::new(span, "this choice writes `fn controllers` too; keep one of the two"));
        }
        if items(&body)?.is_empty() {
            return Err(Error::new(span, "`controller(..)` names at least one party: a choice nobody controls cannot be exercised"));
        }
        let list = party_list(&body, &tpl, true, "controller")?;
        out.push(parse_quote! {
            fn controllers(&self, __tpl: &Self::Tpl) -> ::altcanton_contract::__private::Vec<::altcanton_contract::Party> { #list }
        });
    }
    if let Some((body, span)) = observer {
        if has_fn(item, "choice_observers") {
            return Err(Error::new(span, "this choice writes `fn choice_observers` too; keep one of the two"));
        }
        let list = party_list(&body, &tpl, true, "choice observer")?;
        out.push(parse_quote! {
            fn choice_observers(&self, __tpl: &Self::Tpl) -> ::altcanton_contract::__private::Vec<::altcanton_contract::Party> { #list }
        });
    }
    Ok(out)
}

/// The #284 design, S3: a body that leaves out `self_id` gets it, unnamed, as its fourth
/// parameter, so the trait has one signature and a body names the id only when it uses it. It is
/// named absolutely, so a guest that shadows the prelude still compiles. A body with four
/// parameters passes through, and any other count is refused naming both forms. An impl with no
/// `exercise` is left to rustc, which names the missing item (E0046).
pub fn add_self_id(item: &mut ItemImpl) -> syn::Result<()> {
    let Some(f) = item.items.iter_mut().find_map(|it| match it {
        ImplItem::Fn(f) if f.sig.ident == "exercise" => Some(f),
        _ => None,
    }) else {
        return Ok(());
    };
    match f.sig.inputs.len() {
        3 => {
            f.sig.inputs.push(parse_quote!(_: ::altcanton_contract::ContractId<Self::Tpl>));
            Ok(())
        }
        4 => Ok(()),
        _ => Err(Error::new(f.sig.inputs.span(),
            "`exercise` takes `(self, l: &dyn Ledger, t: YourTemplate)`, or \
             `(self, l: &dyn Ledger, t: YourTemplate, self_id: ContractId<YourTemplate>)` to read \
             the id of the contract it is exercised on")),
    }
}

/// B4: `#[template(..)]` on a struct.
pub fn template_struct(attr: TokenStream, s: ItemStruct) -> syn::Result<TokenStream> {
    if !s.generics.params.is_empty() {
        return Err(Error::new(s.generics.span(),
            "a template may not be generic: its name is a wire identity"));
    }
    for a in &s.attrs {
        if !a.path().is_ident("derive") { continue; }
        let paths = a.parse_args_with(
            syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated)?;
        if paths.iter().any(|p| p.segments.last().is_some_and(|l| l.ident == "Payload")) {
            return Err(Error::new(a.span(),
                "`#[template(..)]` derives `Payload` itself; remove this derive"));
        }
    }
    let syn::Fields::Named(named) = &s.fields else {
        return Err(Error::new(s.ident.span(), "a template is a struct with named fields"));
    };
    let fields: Vec<String> = named.named.iter()
        .map(|f| f.ident.as_ref().expect("named").to_string()).collect();
    let this = quote!(self);

    let mut signatory = None;
    let mut observer = None;
    let mut ensures = Vec::new();
    let mut agreement = None;
    let mut seen = Vec::new();
    for a in parse_args(attr.clone())? {
        let name = a.name.to_string();
        if name != "ensure" && matches!(name.as_str(), "signatory" | "observer" | "agreement") {
            once(&mut seen, &name, a.name.span(), &name)?;
        }
        match (name.as_str(), a.body) {
            ("signatory", Some(b)) => signatory = Some((b, a.name.span())),
            ("observer", Some(b)) => observer = Some(b),
            ("ensure", Some(b)) => ensures.push(b),
            ("agreement", Some(b)) => agreement = Some(b),
            _ => return Err(Error::new(a.name.span(),
                "`#[template(..)]` takes `signatory(..)`, `observer(..)`, `ensure(..)` and `agreement(..)`")),
        }
    }
    let Some((sig, sig_span)) = signatory else {
        return Err(Error::new(attr.span(),
            "a template needs `signatory(..)` naming at least one field: a contract with no signatory cannot be created"));
    };
    if items(&sig)?.is_empty() {
        return Err(Error::new(sig_span, "`signatory(..)` names at least one field"));
    }
    let sig_list = template_party_list(&sig, &fields, "signatory")?;
    let obs_fn = match observer {
        Some(b) => {
            let list = template_party_list(&b, &fields, "observer")?;
            quote!(fn observers(&self) -> ::altcanton_contract::__private::Vec<::altcanton_contract::Party> { #list })
        }
        None => quote!(),
    };

    let mut checks = Vec::new();
    for body in ensures {
        let parts = split_first_comma(body.clone())?;
        let cond = parts.0;
        let parsed: Expr = syn::parse2(cond.clone())?;
        let is_method = matches!(&parsed, Expr::Path(p)
            if p.qself.is_none() && p.path.segments.len() >= 2 && p.path.segments[0].ident == "Self");
        if is_method {
            if parts.1.is_some() {
                return Err(Error::new(cond.span(), "`ensure(Self::method)` takes no message: the method returns its own"));
            }
            checks.push(quote_spanned!(cond.span()=> #parsed(self)?;));
        } else {
            let rewritten = rewrite_fields(cond.clone(), &fields, &this);
            let check = match parts.1 {
                Some(msg) => {
                    let msg = rewrite_fields(msg, &fields, &this);
                    quote_spanned!(cond.span()=> ::altcanton_contract::ensure!(#rewritten, #msg);)
                }
                None => {
                    let text = cond.to_string();
                    quote_spanned!(cond.span()=> ::altcanton_contract::ensure!(#rewritten,
                        "precondition failed: {}", #text);)
                }
            };
            checks.push(check);
        }
    }
    let precond_fn = if checks.is_empty() { quote!() } else {
        quote! {
            fn precond(&self) -> ::core::result::Result<(), ::altcanton_contract::__private::String> {
                #(#checks)*
                ::core::result::Result::Ok(())
            }
        }
    };
    let agreement_fn = match agreement {
        Some(b) => {
            let b = rewrite_fields(b, &fields, &this);
            quote! {
                fn agreement(&self) -> ::core::option::Option<::altcanton_contract::__private::String> {
                    ::core::option::Option::Some(::altcanton_contract::__private::ToString::to_string(&(#b)))
                }
            }
        }
        None => quote!(),
    };

    let name = &s.ident;
    let name_str = name.to_string();
    Ok(quote! {
        #[derive(::altcanton_contract::Payload)]
        #s
        impl ::altcanton_contract::Template for #name {
            const MODULE: &'static str = crate::__ALTCANTON_MODULE;
            const NAME: &'static str = #name_str;
            fn signatories(&self) -> ::altcanton_contract::__private::Vec<::altcanton_contract::Party> { #sig_list }
            #obs_fn
            #precond_fn
            #agreement_fn
        }
    })
}

/// Splits `cond, message..` after the condition, which syn parses as one expression, so a comma
/// inside it (a generic, a call) stays in the condition.
fn split_first_comma(ts: TokenStream) -> syn::Result<(TokenStream, Option<TokenStream>)> {
    let parser = |input: ParseStream| {
        let cond: Expr = input.parse()?;
        if input.is_empty() { return Ok((quote!(#cond), None)); }
        input.parse::<syn::Token![,]>()?;
        let rest: TokenStream = input.parse()?;
        Ok((quote!(#cond), if rest.is_empty() { None } else { Some(rest) }))
    };
    parser.parse2(ts)
}
