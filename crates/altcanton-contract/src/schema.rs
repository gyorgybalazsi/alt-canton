//! A package's type description, the `schema()` export (the smart contract upgrading design, U2).
//!
//! Every payload type describes itself through [`PayloadType`], which `#[derive(Payload)]`
//! implements, and `guest!` assembles the description from its `templates:` and `choices:`
//! lists, so an author writes nothing. The bytes follow `altcanton-model::canon`'s convention
//! (big-endian `u32` counts, length-prefixed strings), and `altcanton_model::schema` decodes
//! them. This crate must never depend on the model, so the two sides are written apart and a
//! test in `altcanton-execution` runs one against the other.
//!
//! A named type, a struct or an enum with `#[derive(Payload)]`, is recorded once, under its
//! module and its path inside the crate that defines it (`token:Token`), with the module and
//! version that crate's `module!` declares. That is how a build records the version of another
//! package's types it was compiled against, its declared dependency.

use crate::prelude::*;
use crate::interface::{Implements, Interface, InterfaceChoice, MethodDesc};

/// The schema format's tag, the first field of every schema.
pub const SCHEMA_TAG: &str = "altcanton-schema-v3";

/// One type, as a field or an argument names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ty {
    Unit,
    Bool,
    Int64,
    /// A numeric at this scale.
    Numeric(u8),
    Text,
    Timestamp,
    Date,
    Party,
    /// A contract id, with the type it names: a template's record, or `()` for "any
    /// template", as `ContractId<()>` writes it. Recording it is what puts another package's
    /// template, and so its module and version, in this build's schema (U2's dependencies).
    ContractId(Box<Ty>),
    List(Box<Ty>),
    Optional(Box<Ty>),
    TextMap(Box<Ty>),
    GenMap(Box<Ty>, Box<Ty>),
    /// A named type: its key in the schema's type table.
    Named(String),
    /// A tuple, which crosses as a record of `_1`, `_2`, … and has no name.
    Record(Vec<(String, Ty)>),
    /// An interface, by its code ref `module:Name` (#264): the `I` of `ContractId<dyn I>`.
    Interface(String),
}

impl Ty {
    /// A short text for the type, which names a generic type's instance.
    pub fn render(&self) -> String {
        match self {
            Ty::Unit => "unit".into(),
            Ty::Bool => "bool".into(),
            Ty::Int64 => "int64".into(),
            Ty::Numeric(s) => format!("numeric({s})"),
            Ty::Text => "text".into(),
            Ty::Timestamp => "timestamp".into(),
            Ty::Date => "date".into(),
            Ty::Party => "party".into(),
            Ty::ContractId(t) => format!("contract-id({})", t.render()),
            Ty::List(t) => format!("list({})", t.render()),
            Ty::Optional(t) => format!("optional({})", t.render()),
            Ty::TextMap(t) => format!("text-map({})", t.render()),
            Ty::GenMap(k, v) => format!("gen-map({},{})", k.render(), v.render()),
            Ty::Named(n) => n.clone(),
            Ty::Interface(k) => format!("interface({k})"),
            Ty::Record(fs) => {
                let inner: Vec<String> = fs.iter().map(|(n, t)| format!("{n}:{}", t.render())).collect();
                format!("{{{}}}", inner.join(","))
            }
        }
    }

    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Ty::Unit => out.push(0),
            Ty::Bool => out.push(1),
            Ty::Int64 => out.push(2),
            Ty::Numeric(s) => { out.push(3); out.push(*s); }
            Ty::Text => out.push(4),
            Ty::Timestamp => out.push(5),
            Ty::Date => out.push(6),
            Ty::Party => out.push(7),
            Ty::ContractId(t) => { out.push(8); t.encode(out); }
            Ty::List(t) => { out.push(9); t.encode(out); }
            Ty::Optional(t) => { out.push(10); t.encode(out); }
            Ty::TextMap(t) => { out.push(11); t.encode(out); }
            Ty::GenMap(k, v) => { out.push(12); k.encode(out); v.encode(out); }
            Ty::Named(n) => { out.push(13); put_str(out, n); }
            Ty::Record(fs) => { out.push(14); put_fields(out, fs); }
            Ty::Interface(k) => { out.push(15); put_str(out, k); }
        }
    }
}

/// What a named type is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TyDef {
    /// A struct: its fields, by name.
    Record(Vec<(String, Ty)>),
    /// An enum with a variant that carries data: each constructor and its payload's type.
    Variant(Vec<(String, Ty)>),
    /// An enum whose every variant is a unit: its constructors.
    Enum(Vec<String>),
}

impl TyDef {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            TyDef::Record(fs) => { out.push(0); put_fields(out, fs); }
            TyDef::Variant(cs) => { out.push(1); put_fields(out, cs); }
            TyDef::Enum(cs) => {
                out.push(2);
                put_u32(out, cs.len() as u32);
                for c in cs { put_str(out, c); }
            }
        }
    }
}

struct Entry {
    module: &'static str,
    version: &'static str,
    /// `core::any::type_name` of the Rust type, so two types that claim one key are caught.
    rust: &'static str,
    /// `None` while the type's own description is being built, so a recursive type ends.
    def: Option<TyDef>,
}

/// Collects the named types a package's templates and choices reach.
pub struct SchemaBuilder {
    types: BTreeMap<String, Entry>,
    clash: Option<String>,
}

impl Default for SchemaBuilder {
    fn default() -> Self { SchemaBuilder::new() }
}

impl SchemaBuilder {
    pub fn new() -> Self { SchemaBuilder { types: BTreeMap::new(), clash: None } }

    /// A named type, keyed `module:path`. `def` runs once per key, after the key is entered, so
    /// a type that holds itself (through a `Box`, a `Vec` or an `Option`) ends.
    pub fn named<T: ?Sized>(
        &mut self,
        module: &'static str,
        version: &'static str,
        path: &str,
        def: impl FnOnce(&mut Self) -> TyDef,
    ) -> Ty {
        let key = format!("{module}:{path}");
        let rust = core::any::type_name::<T>();
        match self.types.get(&key) {
            Some(e) => {
                if e.rust != rust && self.clash.is_none() {
                    self.clash = Some(format!("two types claim `{key}`: {} and {rust}", e.rust));
                }
            }
            None => {
                self.types.insert(key.clone(), Entry { module, version, rust, def: None });
                let d = def(self);
                if let Some(e) = self.types.get_mut(&key) { e.def = Some(d); }
            }
        }
        Ty::Named(key)
    }

    /// The type `T` describes.
    pub fn ty<T: PayloadType + ?Sized>(&mut self) -> Ty { T::describe(self) }

    /// The package's schema: its module and version, the named types, each template's
    /// argument type and each choice's argument type, result type and consuming flag, then each
    /// interface the package declares and each instance it implements (#264, I9).
    ///
    /// Panics when two Rust types claim one key, which the guest reports as a trap from
    /// `schema()`, so the host refuses the component at load.
    pub fn encode(self, module: &str, version: &str, parts: &Parts) -> Vec<u8> {
        if let Some(c) = self.clash {
            panic!("schema: {c}");
        }
        let mut out = Vec::new();
        put_str(&mut out, SCHEMA_TAG);
        put_str(&mut out, module);
        put_str(&mut out, version);
        put_u32(&mut out, self.types.len() as u32);
        for (key, e) in &self.types {
            put_str(&mut out, key);
            put_str(&mut out, e.module);
            put_str(&mut out, e.version);
            e.def.as_ref().expect("every entered type is defined once its description returns").encode(&mut out);
        }
        let mut tpls: Vec<&(&str, Ty)> = parts.templates.iter().collect();
        tpls.sort_by(|a, b| a.0.cmp(b.0));
        put_u32(&mut out, tpls.len() as u32);
        for (name, arg) in tpls {
            put_str(&mut out, name);
            arg.encode(&mut out);
        }
        put_choices(&mut out, &parts.choices);
        let mut ifs: Vec<&IfaceDesc> = parts.interfaces.iter().collect();
        ifs.sort_by(|a, b| a.name.cmp(b.name));
        put_u32(&mut out, ifs.len() as u32);
        for i in ifs {
            put_str(&mut out, i.name);
            i.view.encode(&mut out);
            put_methods(&mut out, &i.methods);
            // `requires` (I10), as code refs, sorted and once each.
            let reqs: BTreeSet<String> = i.requires.iter().map(|(m, n)| format!("{m}:{n}")).collect();
            put_u32(&mut out, reqs.len() as u32);
            reqs.iter().for_each(|r| put_str(&mut out, r));
        }
        put_choices(&mut out, &parts.interface_choices);
        let mut ins: Vec<&Instance> = parts.instances.iter().collect();
        ins.sort_by(|a, b| (a.template, a.module, a.name).cmp(&(b.template, b.module, b.name)));
        put_u32(&mut out, ins.len() as u32);
        for i in ins {
            put_str(&mut out, i.template);
            put_str(&mut out, i.module);
            put_str(&mut out, i.name);
            put_str(&mut out, i.version);
            i.view.encode(&mut out);
            put_methods(&mut out, &i.methods);
        }
        out
    }
}

/// What a package lists, beside its named types.
#[doc(hidden)]
#[derive(Default)]
pub struct Parts {
    pub templates: Vec<(&'static str, Ty)>,
    /// Template (or, for an interface choice, interface) name, choice name, argument, result,
    /// consuming.
    pub choices: Vec<(&'static str, &'static str, Ty, Ty, bool)>,
    /// Each interface this package declares.
    pub interfaces: Vec<IfaceDesc>,
    pub interface_choices: Vec<(&'static str, &'static str, Ty, Ty, bool)>,
    pub instances: Vec<Instance>,
}

/// An interface a package declares: its name, its view type, its methods and the interfaces it
/// requires (#264, I9 and I10).
#[doc(hidden)]
pub struct IfaceDesc {
    pub name: &'static str,
    pub view: Ty,
    pub methods: Vec<MethodDesc>,
    pub requires: &'static [(&'static str, &'static str)],
}

/// An instance a template build implements, with the interface's view and method types as this
/// build was compiled against them, so a host can compare them with the interface's own (I9).
#[doc(hidden)]
pub struct Instance {
    pub template: &'static str,
    pub module: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    pub view: Ty,
    pub methods: Vec<MethodDesc>,
}

fn put_choices(out: &mut Vec<u8>, choices: &[(&str, &str, Ty, Ty, bool)]) {
    let mut chs: Vec<&(&str, &str, Ty, Ty, bool)> = choices.iter().collect();
    chs.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    put_u32(out, chs.len() as u32);
    for (tpl, name, arg, result, consuming) in chs {
        put_str(out, tpl);
        put_str(out, name);
        arg.encode(out);
        result.encode(out);
        out.push(*consuming as u8);
    }
}

fn put_methods(out: &mut Vec<u8>, methods: &[MethodDesc]) {
    let mut ms: Vec<&MethodDesc> = methods.iter().collect();
    ms.sort_by(|a, b| a.name.cmp(b.name));
    put_u32(out, ms.len() as u32);
    for m in ms {
        put_str(out, m.name);
        m.arg.encode(out);
        m.result.encode(out);
        out.push(m.update as u8);
    }
}

fn put_u32(out: &mut Vec<u8>, n: u32) { out.extend_from_slice(&n.to_be_bytes()); }
fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}
fn put_fields(out: &mut Vec<u8>, fs: &[(String, Ty)]) {
    put_u32(out, fs.len() as u32);
    for (n, t) in fs {
        put_str(out, n);
        t.encode(out);
    }
}

/// The path of a type inside its crate: `module_path!()` without the crate's own name, then
/// the type's name. `"token_lib::types"` and `"Cash"` give `"types::Cash"`.
#[doc(hidden)]
pub fn type_path(module_path: &str, name: &str) -> String {
    match module_path.split_once("::") {
        Some((_, rest)) => format!("{rest}::{name}"),
        None => name.into(),
    }
}

/// The name of a generic type's instance, its arguments rendered in declaration order, a type by
/// [`Ty::render`] and a const by its value: `Pair<int64,text>`, `Amount<2>`.
#[doc(hidden)]
pub fn instance_path(path: String, args: &[String]) -> String {
    if args.is_empty() {
        return path;
    }
    format!("{path}<{}>", args.join(","))
}

/// Whether `s` is a version: dot-separated non-negative integers without a leading zero, as
/// `altcanton_model::schema::Version::parse` reads one. `module!` asserts it at compile time.
#[doc(hidden)]
pub const fn valid_version(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 64 {
        return false;
    }
    let mut i = 0;
    let mut start = 0;
    while i <= b.len() {
        if i == b.len() || b[i] == b'.' {
            let len = i - start;
            if len == 0 || (len > 1 && b[start] == b'0') {
                return false;
            }
            start = i + 1;
        } else if !b[i].is_ascii_digit() {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether `s` is a module name: an identifier `[A-Za-z_][A-Za-z0-9_]*`, as a payload's names
/// are. `module!` asserts it at compile time, so no module holds a delimiter a type key uses.
#[doc(hidden)]
pub const fn valid_module(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b[0].is_ascii_digit() {
        return false;
    }
    let mut i = 0;
    while i < b.len() {
        if !(b[i].is_ascii_alphanumeric() || b[i] == b'_') {
            return false;
        }
        i += 1;
    }
    true
}

/// A Rust type a payload may hold, described for the schema. `#[derive(Payload)]` implements
/// it; the leaf kinds and the containers are implemented here.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot appear in a contract payload",
    label = "not a payload type",
    note = "a payload holds (), bool, Int, Numeric<S>, String, Timestamp, Date, PartyId, ContractId<T>, \
            Vec, Option, BTreeMap, Box, tuples, and types with #[derive(Payload)]; an integer is `Int`, \
            not `i64` or an unsigned type, because `Int` fails on overflow whatever the build; a map is \
            `BTreeMap`, not `HashMap`, because a payload's order must not depend on a hash seed"
)]
pub trait PayloadType {
    fn describe(b: &mut SchemaBuilder) -> Ty;
}

macro_rules! leaf {
    ($t:ty, $ty:expr) => {
        impl PayloadType for $t { fn describe(_: &mut SchemaBuilder) -> Ty { $ty } }
    };
}
leaf!((), Ty::Unit);
leaf!(bool, Ty::Bool);
leaf!(crate::Int, Ty::Int64);
leaf!(String, Ty::Text);
leaf!(crate::Timestamp, Ty::Timestamp);
leaf!(crate::Date, Ty::Date);
leaf!(crate::PartyId, Ty::Party);
// `T: PayloadType`, not `T: Template`, so a generic payload such as `Link<T>`, whose derived
// impl bounds `T` by `PayloadType`, still describes itself. A template derives it.
impl<T: PayloadType + ?Sized> PayloadType for crate::ContractId<T> {
    fn describe(b: &mut SchemaBuilder) -> Ty { Ty::ContractId(Box::new(T::describe(b))) }
}
impl<const S: u8> PayloadType for crate::Numeric<S> {
    fn describe(_: &mut SchemaBuilder) -> Ty { Ty::Numeric(S) }
}
impl<T: PayloadType> PayloadType for Vec<T> {
    fn describe(b: &mut SchemaBuilder) -> Ty { Ty::List(Box::new(T::describe(b))) }
}
impl<T: PayloadType> PayloadType for Option<T> {
    fn describe(b: &mut SchemaBuilder) -> Ty { Ty::Optional(Box::new(T::describe(b))) }
}
// A `Box` crosses as what it holds, so it describes as that.
impl<T: PayloadType> PayloadType for Box<T> {
    fn describe(b: &mut SchemaBuilder) -> Ty { T::describe(b) }
}
impl<K: crate::MapKey + PayloadType, V: PayloadType> PayloadType for BTreeMap<K, V> {
    fn describe(b: &mut SchemaBuilder) -> Ty {
        if K::TEXT {
            Ty::TextMap(Box::new(V::describe(b)))
        } else {
            let k = K::describe(b);
            Ty::GenMap(Box::new(k), Box::new(V::describe(b)))
        }
    }
}
macro_rules! tuple {
    ($($t:ident $n:literal),+) => {
        impl<$($t: PayloadType),+> PayloadType for ($($t,)+) {
            fn describe(b: &mut SchemaBuilder) -> Ty {
                Ty::Record(vec![$(($n.to_string(), $t::describe(b))),+])
            }
        }
    };
}
tuple!(A "_1", B "_2");
tuple!(A "_1", B "_2", C "_3");
tuple!(A "_1", B "_2", C "_3", D "_4");
tuple!(A "_1", B "_2", C "_3", D "_4", E "_5");

/// The schema of a package that lists `templates` and `choices`, or `interfaces` and their
/// choices, and its instances. `guest!` calls it with its lists; a test can call it directly.
#[doc(hidden)]
pub struct Assembly {
    pub builder: SchemaBuilder,
    pub parts: Parts,
}

impl Default for Assembly {
    fn default() -> Self { Assembly::new() }
}

impl Assembly {
    pub fn new() -> Self { Assembly { builder: SchemaBuilder::new(), parts: Parts::default() } }
    pub fn template<T: crate::Template + PayloadType>(&mut self) {
        let t = T::describe(&mut self.builder);
        self.parts.templates.push((T::NAME, t));
    }
    pub fn choice<C: crate::Choice + PayloadType>(&mut self)
    where
        C::Result: PayloadType,
    {
        let a = C::describe(&mut self.builder);
        let r = <C::Result as PayloadType>::describe(&mut self.builder);
        self.parts.choices.push((<C::Tpl as crate::Template>::NAME, C::NAME, a, r, C::CONSUMING));
    }
    /// An interface this package declares (#264, I9).
    pub fn interface<I: Interface + ?Sized>(&mut self) {
        let v = <I::View as PayloadType>::describe(&mut self.builder);
        let ms = I::describe_methods(&mut self.builder);
        self.parts.interfaces.push(IfaceDesc { name: I::NAME, view: v, methods: ms, requires: I::REQUIRES });
    }
    /// A choice of an interface this package declares.
    pub fn interface_choice<C: InterfaceChoice + PayloadType>(&mut self)
    where
        C::Result: PayloadType,
    {
        let a = C::describe(&mut self.builder);
        let r = <C::Result as PayloadType>::describe(&mut self.builder);
        self.parts.interface_choices.push((<C::Iface as Interface>::NAME, C::NAME, a, r, C::CONSUMING));
    }
    /// An instance of `I` this package's template `T` implements.
    pub fn instance<T: Implements<I>, I: Interface + ?Sized>(&mut self) {
        let view = <I::View as PayloadType>::describe(&mut self.builder);
        let methods = I::describe_methods(&mut self.builder);
        self.parts.instances.push(Instance {
            template: T::NAME, module: I::MODULE, name: I::NAME, version: I::VERSION, view, methods,
        });
    }
    pub fn encode(self, module: &str, version: &str) -> Vec<u8> {
        self.builder.encode(module, version, &self.parts)
    }
}
