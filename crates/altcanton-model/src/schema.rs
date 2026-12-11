//! A package's version and type description, read from its `version()` and `schema()` exports
//! (the smart contract upgrading design, U1 and U2).
//!
//! `altcanton_contract::schema` writes the bytes inside every guest; this module reads them
//! strictly, so a host compares two builds' schemas without trusting either. The type language,
//! [`Ty`] and [`TyDef`], is the contract crate's own, because this crate already depends on it
//! and the two sides must agree kind for kind.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use altcanton_contract::schema::{Ty, TyDef, SCHEMA_TAG};

use crate::value::MAX_NUMERIC_SCALE;

/// A version: dot-separated non-negative integers, compared numerically, as Daml's package
/// versions are. `1.10.0` is above `1.9.0`, and `1.0` is below `1.0.0`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version(Vec<u64>);

impl Version {
    /// Parses `1.2.0`. Refuses an empty part, a sign, a leading zero (`01`), and anything but
    /// ASCII digits and dots, so one version has one spelling.
    pub fn parse(s: &str) -> Result<Version, SchemaError> {
        let bad = || SchemaError::BadVersion(s.to_string());
        if s.is_empty() || s.len() > 64 {
            return Err(bad());
        }
        let mut parts = Vec::new();
        for p in s.split('.') {
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0')) {
                return Err(bad());
            }
            parts.push(p.parse::<u64>().map_err(|_| bad())?);
        }
        Ok(Version(parts))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts: Vec<String> = self.0.iter().map(u64::to_string).collect();
        f.write_str(&parts.join("."))
    }
}

/// A named type in a schema, with the module and version whose `module!` declared it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedType {
    pub module: String,
    pub version: Version,
    pub def: TyDef,
}

/// A choice's signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceSig {
    pub arg: Ty,
    pub result: Ty,
    pub consuming: bool,
}

/// An interface method's signature (#264, I9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodSig {
    /// The arguments as one type: unit for none, else a record `_1`, `_2`, ….
    pub arg: Ty,
    pub result: Ty,
    /// Whether the method is an update method, which the host refuses in a party-set function.
    pub update: bool,
}

/// An interface an interface module declares (#264, I9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterfaceDef {
    /// The view type, a named record.
    pub view: Ty,
    pub methods: BTreeMap<String, MethodSig>,
    /// The interface's choices, by name.
    pub choices: BTreeMap<String, ChoiceSig>,
    /// The interfaces every instance of this one must also implement, Daml's `requires`
    /// (#264, I10), as code refs `module:Name`. Transitively closed, as Daml requires.
    pub requires: BTreeSet<String>,
}

/// An instance a template build implements, with the interface's types as the build was compiled
/// against them (#264, I9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceDef {
    /// The version of the interface's module the build was compiled against.
    pub version: Version,
    pub view: Ty,
    pub methods: BTreeMap<String, MethodSig>,
}

/// A package's decoded schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schema {
    pub module: String,
    pub version: Version,
    /// Every named type the templates and choices reach, by key (`module:path`).
    pub types: BTreeMap<String, NamedType>,
    /// Each template's argument type, by template name.
    pub templates: BTreeMap<String, Ty>,
    /// Each choice's signature, by template name and choice name.
    pub choices: BTreeMap<(String, String), ChoiceSig>,
    /// Each interface this package declares, by name (#264). An interface module's own.
    pub interfaces: BTreeMap<String, InterfaceDef>,
    /// Each instance this package's templates implement, by template name and the interface's
    /// module and name (#264).
    pub instances: BTreeMap<(String, String, String), InstanceDef>,
}

impl Schema {
    /// The instance of interface `module:name` for `template`, if this build declares one.
    pub fn instance(&self, template: &str, module: &str, name: &str) -> Option<&InstanceDef> {
        self.instances.get(&(template.to_string(), module.to_string(), name.to_string()))
    }

    /// The other modules this build was compiled against, each at the version its types
    /// declare: the build's declared dependencies (U2), which U6 reads.
    pub fn dependencies(&self) -> BTreeMap<String, Version> {
        self.types
            .values()
            .filter(|t| t.module != self.module)
            .map(|t| (t.module.clone(), t.version.clone()))
            .collect()
    }
}

/// Why a schema's bytes, or a version, are refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SchemaError {
    Truncated,
    TrailingBytes(usize),
    BadTag(String),
    UnknownTyTag(u8),
    UnknownDefTag(u8),
    BadBool(u8),
    NotUtf8,
    BadVersion(String),
    NumericScale(u8),
    /// A type nested deeper than [`MAX_TY_DEPTH`].
    TooDeep,
    /// A list (types, templates, choices, fields or constructors) out of canonical order, or
    /// holding one name twice.
    NotCanonical(&'static str),
    /// A module, template, choice, field or constructor name that is not an identifier.
    BadName(String),
    /// A named reference with no entry in the type table.
    UnknownType(String),
    /// An entry in the type table nothing reaches.
    Unreached(String),
    /// A key that is not `module:path` of its own entry's module.
    BadKey(String),
    /// A named type of the package's own module that declares another version: a library
    /// crate's `module!` disagrees with the component's.
    OwnVersion { key: String, declared: String },
    /// One module declared at two versions.
    TwoVersions(String),
    /// A choice of a template the schema does not list.
    UnlistedTemplate(String),
    /// A template or a choice argument that is not a named record.
    NotARecord(String),
    /// An interface choice of an interface the schema does not list (#264).
    UnlistedInterface(String),
    /// An interface code ref that is not `module:Name` (#264).
    BadInterfaceRef(String),
    /// A module that declares templates and interfaces both (#264, I1): an interface lives in a
    /// module of its own.
    TemplatesAndInterfaces,
    /// An interface whose `requires` names itself, or is not transitively closed within its
    /// module (#264, I10).
    RequiresNotClosed(String),
    /// An instance of an interface of the package's own module, which declares templates and
    /// so no interface (#264, I1).
    InstanceOfOwnModule(String),
    /// An instance that records one version of its interface's module while the schema's types
    /// of that module record another (#264, I9).
    InstanceVersion { instance: String, recorded: String, types: String },
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SchemaError::Truncated => write!(f, "the schema ends early"),
            SchemaError::TrailingBytes(n) => write!(f, "{n} bytes follow the schema"),
            SchemaError::BadTag(t) => write!(f, "the schema's tag is {t:?}, not {SCHEMA_TAG:?}"),
            SchemaError::UnknownTyTag(t) => write!(f, "unknown type tag {t}"),
            SchemaError::UnknownDefTag(t) => write!(f, "unknown definition tag {t}"),
            SchemaError::BadBool(b) => write!(f, "a flag byte of {b}"),
            SchemaError::NotUtf8 => write!(f, "a name that is not UTF-8"),
            SchemaError::BadVersion(v) => write!(f, "{v:?} is not a version: dot-separated non-negative integers, without leading zeros"),
            SchemaError::NumericScale(s) => write!(f, "numeric scale {s} is above {MAX_NUMERIC_SCALE}"),
            SchemaError::TooDeep => write!(f, "a type nests deeper than {MAX_TY_DEPTH}"),
            SchemaError::NotCanonical(what) => write!(f, "the schema's {what} are out of order or repeat a name"),
            SchemaError::BadName(n) => write!(f, "{n:?} is not a name: an identifier [A-Za-z_][A-Za-z0-9_]*"),
            SchemaError::UnknownType(k) => write!(f, "the schema names type {k:?} and does not define it"),
            SchemaError::Unreached(k) => write!(f, "the schema defines type {k:?} and nothing reaches it"),
            SchemaError::BadKey(k) => write!(f, "type key {k:?} does not start with its own module"),
            SchemaError::OwnVersion { key, declared } => write!(f, "type {key:?} of this package declares version {declared}"),
            SchemaError::TwoVersions(m) => write!(f, "module {m:?} is declared at two versions"),
            SchemaError::UnlistedTemplate(t) => write!(f, "a choice of template {t:?}, which the schema does not list"),
            SchemaError::NotARecord(w) => write!(f, "{w} is not a named record"),
            SchemaError::UnlistedInterface(i) => write!(f, "a choice of interface {i:?}, which the schema does not list"),
            SchemaError::BadInterfaceRef(i) => write!(f, "{i:?} is not an interface's module:Name"),
            SchemaError::TemplatesAndInterfaces =>
                write!(f, "the module declares templates and interfaces both; an interface lives in a module of its own"),
            SchemaError::RequiresNotClosed(w) => write!(f, "{w}"),
            SchemaError::InstanceOfOwnModule(i) =>
                write!(f, "an instance of {i}, an interface of the package's own module, which declares templates"),
            SchemaError::InstanceVersion { instance, recorded, types } => write!(f,
                "the instance {instance} records its interface's module at {recorded}, and the schema's types of that module at {types}"),
        }
    }
}

impl std::error::Error for SchemaError {}

/// How deep a type may nest, as a payload value may (`value::validate`).
pub const MAX_TY_DEPTH: usize = 100;

struct Reader<'a> {
    b: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], SchemaError> {
        if self.b.len() < n {
            return Err(SchemaError::Truncated);
        }
        let (h, t) = self.b.split_at(n);
        self.b = t;
        Ok(h)
    }
    fn u8(&mut self) -> Result<u8, SchemaError> { Ok(self.take(1)?[0]) }
    fn u32(&mut self) -> Result<u32, SchemaError> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().expect("four bytes")))
    }
    fn str(&mut self) -> Result<String, SchemaError> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| SchemaError::NotUtf8)
    }
    /// A field, constructor, template, choice or module name: an identifier, as a payload's
    /// names are (`value::is_name`), so no name holds a delimiter a type's rendering uses.
    fn name(&mut self) -> Result<String, SchemaError> {
        let n = self.str()?;
        if crate::value::is_name(&n) { Ok(n) } else { Err(SchemaError::BadName(n)) }
    }
    /// A count, bounded by the bytes left so a forged count cannot reserve memory.
    fn count(&mut self) -> Result<usize, SchemaError> {
        let n = self.u32()? as usize;
        if n > self.b.len() {
            return Err(SchemaError::Truncated);
        }
        Ok(n)
    }
    /// Choices keyed by their template's (or interface's) name and their own, in canonical order.
    fn choices(&mut self, what: &'static str) -> Result<BTreeMap<(String, String), ChoiceSig>, SchemaError> {
        let mut choices = BTreeMap::new();
        let mut last: Option<(String, String)> = None;
        for _ in 0..self.count()? {
            let key = (self.name()?, self.name()?);
            if last.as_ref().is_some_and(|l| *l >= key) {
                return Err(SchemaError::NotCanonical(what));
            }
            last = Some(key.clone());
            let arg = self.ty(0)?;
            let result = self.ty(0)?;
            let consuming = self.flag()?;
            choices.insert(key, ChoiceSig { arg, result, consuming });
        }
        Ok(choices)
    }
    /// An interface's methods, in canonical order.
    fn methods(&mut self) -> Result<BTreeMap<String, MethodSig>, SchemaError> {
        let mut methods = BTreeMap::new();
        let mut last: Option<String> = None;
        for _ in 0..self.count()? {
            let name = self.name()?;
            if last.as_ref().is_some_and(|l| *l >= name) {
                return Err(SchemaError::NotCanonical("methods"));
            }
            last = Some(name.clone());
            let arg = self.ty(0)?;
            let result = self.ty(0)?;
            let update = self.flag()?;
            methods.insert(name, MethodSig { arg, result, update });
        }
        Ok(methods)
    }
    /// An interface's `requires`, code refs `module:Name` in canonical order (#264, I10).
    fn requires(&mut self) -> Result<BTreeSet<String>, SchemaError> {
        let mut out = BTreeSet::new();
        let mut last: Option<String> = None;
        for _ in 0..self.count()? {
            let k = self.str()?;
            if !is_code_ref(&k) {
                return Err(SchemaError::BadInterfaceRef(k));
            }
            if last.as_ref().is_some_and(|l| *l >= k) {
                return Err(SchemaError::NotCanonical("requires"));
            }
            last = Some(k.clone());
            out.insert(k);
        }
        Ok(out)
    }
    fn flag(&mut self) -> Result<bool, SchemaError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            b => Err(SchemaError::BadBool(b)),
        }
    }
    fn ty(&mut self, depth: usize) -> Result<Ty, SchemaError> {
        if depth > MAX_TY_DEPTH {
            return Err(SchemaError::TooDeep);
        }
        Ok(match self.u8()? {
            0 => Ty::Unit,
            1 => Ty::Bool,
            2 => Ty::Int64,
            3 => {
                let s = self.u8()?;
                if s > MAX_NUMERIC_SCALE {
                    return Err(SchemaError::NumericScale(s));
                }
                Ty::Numeric(s)
            }
            4 => Ty::Text,
            5 => Ty::Timestamp,
            6 => Ty::Date,
            7 => Ty::Party,
            8 => Ty::ContractId(Box::new(self.ty(depth + 1)?)),
            9 => Ty::List(Box::new(self.ty(depth + 1)?)),
            10 => Ty::Optional(Box::new(self.ty(depth + 1)?)),
            11 => Ty::TextMap(Box::new(self.ty(depth + 1)?)),
            12 => {
                let k = self.ty(depth + 1)?;
                Ty::GenMap(Box::new(k), Box::new(self.ty(depth + 1)?))
            }
            13 => Ty::Named(self.str()?),
            14 => Ty::Record(self.fields(depth + 1, "record fields")?),
            15 => {
                let k = self.str()?;
                if !is_code_ref(&k) {
                    return Err(SchemaError::BadInterfaceRef(k));
                }
                Ty::Interface(k)
            }
            t => return Err(SchemaError::UnknownTyTag(t)),
        })
    }
    /// Named entries, in the order the guest's `BTreeMap`-free writer keeps: declaration order.
    /// A name twice is refused; order is the author's and is kept.
    fn fields(&mut self, depth: usize, what: &'static str) -> Result<Vec<(String, Ty)>, SchemaError> {
        // No `with_capacity`: a count is bounded by the bytes left, but each element is wider
        // than a byte, and nested lists would each reserve that much at once.
        let n = self.count()?;
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for _ in 0..n {
            let name = self.name()?;
            if !seen.insert(name.clone()) {
                return Err(SchemaError::NotCanonical(what));
            }
            out.push((name, self.ty(depth)?));
        }
        Ok(out)
    }
    fn def(&mut self) -> Result<TyDef, SchemaError> {
        Ok(match self.u8()? {
            0 => TyDef::Record(self.fields(0, "record fields")?),
            1 => TyDef::Variant(self.fields(0, "constructors")?),
            2 => {
                let n = self.count()?;
                let mut cs = Vec::new();
                let mut seen = BTreeSet::new();
                for _ in 0..n {
                    let c = self.name()?;
                    if !seen.insert(c.clone()) {
                        return Err(SchemaError::NotCanonical("constructors"));
                    }
                    cs.push(c);
                }
                TyDef::Enum(cs)
            }
            t => return Err(SchemaError::UnknownDefTag(t)),
        })
    }
}

/// Whether `k` is an interface's code ref, `module:Name`, both names identifiers.
fn is_code_ref(k: &str) -> bool {
    matches!(k.split_once(':'), Some((m, n)) if crate::value::is_name(m) && crate::value::is_name(n))
}

fn method_refs<'t>(ms: &'t BTreeMap<String, MethodSig>, out: &mut Vec<&'t str>) {
    ms.values().for_each(|m| { named_refs(&m.arg, out); named_refs(&m.result, out); });
}

fn named_refs<'t>(t: &'t Ty, out: &mut Vec<&'t str>) {
    match t {
        Ty::List(x) | Ty::Optional(x) | Ty::TextMap(x) | Ty::ContractId(x) => named_refs(x, out),
        Ty::GenMap(k, v) => { named_refs(k, out); named_refs(v, out); }
        Ty::Named(n) => out.push(n),
        Ty::Record(fs) => fs.iter().for_each(|(_, t)| named_refs(t, out)),
        _ => {}
    }
}

fn def_refs<'t>(d: &'t TyDef, out: &mut Vec<&'t str>) {
    match d {
        TyDef::Record(fs) | TyDef::Variant(fs) => fs.iter().for_each(|(_, t)| named_refs(t, out)),
        TyDef::Enum(_) => {}
    }
}

/// Reads a `schema()` export's bytes, strictly: the tag, canonical order in every sorted list,
/// no trailing byte, every named reference defined and every definition reached, the
/// package's own types at its own version, and one version per other module.
pub fn decode(bytes: &[u8]) -> Result<Schema, SchemaError> {
    let mut r = Reader { b: bytes };
    let tag = r.str()?;
    if tag != SCHEMA_TAG {
        return Err(SchemaError::BadTag(tag));
    }
    let module = r.name()?;
    let version_text = r.str()?;
    let version = Version::parse(&version_text)?;

    let mut types = BTreeMap::new();
    let mut last: Option<String> = None;
    for _ in 0..r.count()? {
        let key = r.str()?;
        if last.as_ref().is_some_and(|l| *l >= key) {
            return Err(SchemaError::NotCanonical("types"));
        }
        last = Some(key.clone());
        let m = r.name()?;
        let v = r.str()?;
        let def = r.def()?;
        if !key.strip_prefix(m.as_str()).is_some_and(|rest| rest.starts_with(':') && rest.len() > 1) {
            return Err(SchemaError::BadKey(key));
        }
        let v = Version::parse(&v)?;
        types.insert(key, NamedType { module: m, version: v, def });
    }

    let mut templates = BTreeMap::new();
    let mut last: Option<String> = None;
    for _ in 0..r.count()? {
        let name = r.name()?;
        if last.as_ref().is_some_and(|l| *l >= name) {
            return Err(SchemaError::NotCanonical("templates"));
        }
        last = Some(name.clone());
        templates.insert(name, r.ty(0)?);
    }

    let choices = r.choices("choices")?;

    let mut interfaces = BTreeMap::new();
    let mut last: Option<String> = None;
    for _ in 0..r.count()? {
        let name = r.name()?;
        if last.as_ref().is_some_and(|l| *l >= name) {
            return Err(SchemaError::NotCanonical("interfaces"));
        }
        last = Some(name.clone());
        let view = r.ty(0)?;
        let methods = r.methods()?;
        let requires = r.requires()?;
        interfaces.insert(name, InterfaceDef { view, methods, choices: BTreeMap::new(), requires });
    }
    for ((iface, ch), sig) in r.choices("interface choices")? {
        let Some(i) = interfaces.get_mut(&iface) else { return Err(SchemaError::UnlistedInterface(iface)) };
        i.choices.insert(ch, sig);
    }

    let mut instances = BTreeMap::new();
    let mut last: Option<(String, String, String)> = None;
    for _ in 0..r.count()? {
        let key = (r.name()?, r.name()?, r.name()?);
        if last.as_ref().is_some_and(|l| *l >= key) {
            return Err(SchemaError::NotCanonical("instances"));
        }
        last = Some(key.clone());
        let version = Version::parse(&r.str()?)?;
        let view = r.ty(0)?;
        let methods = r.methods()?;
        instances.insert(key, InstanceDef { version, view, methods });
    }
    if !r.b.is_empty() {
        return Err(SchemaError::TrailingBytes(r.b.len()));
    }

    let s = Schema { module, version, types, templates, choices, interfaces, instances };
    check(&s)?;
    Ok(s)
}

fn check(s: &Schema) -> Result<(), SchemaError> {
    // #264, I1: an interface module declares no template, so a template build cannot change
    // the interface beside it. Canton's compiler only warns; its documentation forbids it.
    if !s.templates.is_empty() && !s.interfaces.is_empty() {
        return Err(SchemaError::TemplatesAndInterfaces);
    }
    let is_record = |t: &Ty| matches!(t, Ty::Named(k) if matches!(s.types.get(k), Some(NamedType { def: TyDef::Record(_), .. })));
    for (name, t) in &s.templates {
        if !is_record(t) {
            return Err(SchemaError::NotARecord(format!("template {name}'s argument")));
        }
    }
    for ((tpl, ch), sig) in &s.choices {
        if !s.templates.contains_key(tpl) {
            return Err(SchemaError::UnlistedTemplate(tpl.clone()));
        }
        if !is_record(&sig.arg) {
            return Err(SchemaError::NotARecord(format!("choice {tpl}.{ch}'s argument")));
        }
    }

    for (name, i) in &s.interfaces {
        if !is_record(&i.view) {
            return Err(SchemaError::NotARecord(format!("interface {name}'s view")));
        }
        for (ch, sig) in &i.choices {
            if !is_record(&sig.arg) {
                return Err(SchemaError::NotARecord(format!("choice {name}.{ch}'s argument")));
            }
        }
        // #264, I10: `requires` never names the interface itself, and is transitively closed
        // over the interfaces of this module, which is all one schema can see. The macro checks
        // the same at compile time across crates.
        let own = format!("{}:{name}", s.module);
        if i.requires.contains(&own) {
            return Err(SchemaError::RequiresNotClosed(format!("interface {own} requires itself")));
        }
        for r in &i.requires {
            let Some(n) = r.strip_prefix(&format!("{}:", s.module)) else { continue };
            let Some(j) = s.interfaces.get(n) else { return Err(SchemaError::UnlistedInterface(n.to_string())) };
            if let Some(missing) = j.requires.iter().find(|k| !i.requires.contains(*k)) {
                return Err(SchemaError::RequiresNotClosed(format!(
                    "interface {own} requires {r}, which requires {missing}, and {own} does not list it")));
            }
        }
    }
    for ((tpl, m, n), i) in &s.instances {
        if !s.templates.contains_key(tpl) {
            return Err(SchemaError::UnlistedTemplate(tpl.clone()));
        }
        if !is_record(&i.view) {
            return Err(SchemaError::NotARecord(format!("{tpl}'s instance of {m}:{n}'s view")));
        }
        if *m == s.module {
            return Err(SchemaError::InstanceOfOwnModule(format!("{m}:{n}")));
        }
        // The version the instance names is the version of the interface module this build was
        // compiled against, so its types of that module carry the same one (#264, I9).
        if let Some(t) = s.types.values().find(|t| t.module == *m && t.version != i.version) {
            return Err(SchemaError::InstanceVersion { instance: format!("{tpl}: {m}:{n}"),
                recorded: i.version.to_string(), types: t.version.to_string() });
        }
    }

    // Every reference resolves, and every definition is reached from a template, a choice, an
    // interface or an instance.
    let mut roots = Vec::new();
    s.templates.values().for_each(|t| named_refs(t, &mut roots));
    s.choices.values().for_each(|c| { named_refs(&c.arg, &mut roots); named_refs(&c.result, &mut roots); });
    for i in s.interfaces.values() {
        named_refs(&i.view, &mut roots);
        method_refs(&i.methods, &mut roots);
        i.choices.values().for_each(|c| { named_refs(&c.arg, &mut roots); named_refs(&c.result, &mut roots); });
    }
    for i in s.instances.values() {
        named_refs(&i.view, &mut roots);
        method_refs(&i.methods, &mut roots);
    }
    let mut reached: BTreeSet<&str> = BTreeSet::new();
    let mut todo = roots;
    while let Some(k) = todo.pop() {
        let Some(t) = s.types.get(k) else { return Err(SchemaError::UnknownType(k.to_string())) };
        if reached.insert(k) {
            def_refs(&t.def, &mut todo);
        }
    }
    if let Some(k) = s.types.keys().find(|k| !reached.contains(k.as_str())) {
        return Err(SchemaError::Unreached(k.clone()));
    }

    let mut versions: BTreeMap<&str, &Version> = BTreeMap::new();
    for (key, t) in &s.types {
        if t.module == s.module && t.version != s.version {
            return Err(SchemaError::OwnVersion { key: key.clone(), declared: t.version.to_string() });
        }
        if let Some(v) = versions.insert(&t.module, &t.version)
            && v != &t.version
        {
            return Err(SchemaError::TwoVersions(t.module.clone()));
        }
    }
    Ok(())
}

/// Whether template build `build`'s instance of `module:name` was compiled against the interface
/// `iface` declares (#264, I9): the same view type and the same methods, each with the same
/// argument and result types and update flag, down through every named type they reach. Versions
/// are not compared, so every build of a frozen interface module (I1) matches. And, Daml's
/// `requires` (I10): the build declares the template's instance of every interface `iface`'s
/// interface requires.
pub fn check_instance(build: &Schema, template: &str, module: &str, name: &str, iface: &Schema)
    -> Result<(), String>
{
    let Some(inst) = build.instance(template, module, name) else {
        return Err(format!("{template} declares no instance of {module}:{name}"));
    };
    let Some(def) = iface.interfaces.get(name) else {
        return Err(format!("{module} {} declares no interface {name}", iface.version));
    };
    let differs = |what: &str| Err(format!(
        "{template}'s instance of {module}:{name} was compiled against another {what} than {module} {} declares",
        iface.version));
    let mut deep = Deep::new(build, iface);
    if !deep.ty(&inst.view, &def.view) {
        return differs("view type");
    }
    if inst.methods.len() != def.methods.len() {
        return differs("method list");
    }
    for (m, sig) in &inst.methods {
        let Some(d) = def.methods.get(m) else { return differs("method list") };
        if sig.update != d.update || !deep.ty(&sig.arg, &d.arg) || !deep.ty(&sig.result, &d.result) {
            return differs(&format!("method {m}"));
        }
    }
    if let Err(k) = deep.finish() {
        return differs(&format!("type {k}"));
    }
    for r in &def.requires {
        let (rm, rn) = r.split_once(':').expect("a decoded requires entry is module:Name");
        if build.instance(template, rm, rn).is_none() {
            return Err(format!(
                "{template} implements {module}:{name}, which requires {r}, and declares no instance of {r}"));
        }
    }
    Ok(())
}

/// A deep comparison of types across two schemas, by key and definition and never by version:
/// two named types are the same when their keys, modules and definitions are, down through every
/// named type they reach. A worklist, not recursion, as `Compare` is.
struct Deep<'a> {
    a: &'a Schema,
    b: &'a Schema,
    pending: Vec<String>,
}

impl<'a> Deep<'a> {
    fn new(a: &'a Schema, b: &'a Schema) -> Self { Deep { a, b, pending: Vec::new() } }

    /// Whether `x` and `y` are the same type on their face; their named types are queued.
    fn ty(&mut self, x: &Ty, y: &Ty) -> bool {
        if x != y {
            return false;
        }
        let mut refs = Vec::new();
        named_refs(x, &mut refs);
        self.pending.extend(refs.into_iter().map(str::to_string));
        true
    }

    /// Compares every queued named type, answering the first key that differs.
    fn finish(mut self) -> Result<(), String> {
        let mut done = BTreeSet::new();
        while let Some(k) = self.pending.pop() {
            if !done.insert(k.clone()) {
                continue;
            }
            match (self.a.types.get(&k), self.b.types.get(&k)) {
                (Some(x), Some(y)) if x.module == y.module && x.def == y.def => {
                    let mut refs = Vec::new();
                    def_refs(&x.def, &mut refs);
                    self.pending.extend(refs.into_iter().map(str::to_string));
                }
                _ => return Err(k),
            }
        }
        Ok(())
    }
}

/// Whether interface `name` is declared alike in `earlier` and `later`, two builds of its module
/// (#264, I1 and I9): the same view type, methods, `requires` and choices, deep and without the
/// versions. `Err` names what differs.
fn same_interface(earlier: &Schema, later: &Schema, name: &str) -> Result<(), String> {
    let (Some(e), Some(l)) = (earlier.interfaces.get(name), later.interfaces.get(name)) else {
        return Err("the interface is declared in one build only".into());
    };
    let mut deep = Deep::new(earlier, later);
    if !deep.ty(&e.view, &l.view) {
        return Err("the view type".into());
    }
    if e.requires != l.requires {
        return Err("requires".into());
    }
    if e.methods.keys().ne(l.methods.keys()) {
        return Err("the method list".into());
    }
    for (m, sig) in &e.methods {
        let n = &l.methods[m];
        if sig.update != n.update || !deep.ty(&sig.arg, &n.arg) || !deep.ty(&sig.result, &n.result) {
            return Err(format!("method {m}"));
        }
    }
    if e.choices.keys().ne(l.choices.keys()) {
        return Err("the choice list".into());
    }
    for (c, sig) in &e.choices {
        let n = &l.choices[c];
        if sig.consuming != n.consuming || !deep.ty(&sig.arg, &n.arg) || !deep.ty(&sig.result, &n.result) {
            return Err(format!("choice {c}"));
        }
    }
    deep.finish().map_err(|k| format!("type {k}"))
}

/// Which upgrade rule a later build breaks (the smart contract upgrading design, U3). A case
/// Canton's `UpgradeError` has (`TypecheckUpgrades`, Canton `3694e3f`, read 2026-12-07) carries
/// its name; the rest are ours, and each says why it exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpgradeRule {
    /// Not Canton's: the two builds serve different modules. Canton's lineage groups packages by
    /// name, so it never compares two names.
    ModuleChanged,
    /// The later build's version is not above the earlier's (`UpgradeVersion`), or two builds of
    /// one version describe different types. Canton refuses two packages of one name at one
    /// version outright; here two builds with equal schemas pass, which [`check_lineage`] says why.
    UpgradeVersion,
    MissingTemplate,
    MissingChoice,
    ChoiceChangedReturnType,
    /// Not in `TypecheckUpgrades` at `3694e3f`; the documentation's rule that a choice may not
    /// switch between consuming and nonconsuming.
    ChoiceChangedConsuming,
    /// Not Canton's: a template's argument names another type. Canton's template argument is the
    /// template's own type and cannot be renamed; ours names the struct, which can.
    TemplateChangedArgType,
    /// Not Canton's, for the same reason: a choice's argument names another type.
    ChoiceChangedArgType,
    RecordFieldsMissing,
    RecordFieldsExistingChanged,
    RecordFieldsNewNonOptional,
    RecordFieldsOrderChanged,
    VariantRemovedVariant,
    VariantChangedVariantType,
    VariantVariantsOrderChanged,
    EnumRemovedVariant,
    EnumVariantsOrderChanged,
    MismatchDataConsVariety,
    /// A named type either schema does not define. A decoded schema defines every type it names,
    /// so only a schema built by hand reaches it.
    MissingDataCon,
    /// Not a case of its own in Canton, where `checkIdentifiers` refuses it: a named type from
    /// another module at a lower version than the earlier build was compiled against.
    DependencyDowngraded,
    /// A later build drops an instance an earlier one declared (#264, I9). Canton's
    /// `MissingImplementation`, which `Upgrading.scala` enforces at `3694e3f`. The instance's
    /// implementation may change.
    MissingImplementation,
    /// A later build of an interface module declares its interfaces otherwise: one added or
    /// removed, or a view type, method, `requires` or choice signature changed (#264, I1).
    /// Named after Canton's `TriedToUpgradeIface`, and **a departure from both Canton's code and
    /// its documentation** (design Q3). Canton's `checkContinuedIfaces` (`3694e3f`) builds that
    /// error for any interface continued into a later package and discards it, and its upgrade
    /// documentation asks that an interface be removed from every later version. An interface's
    /// identity here is `module:Name`, with no package, so a later build cannot drop it or carry
    /// another one of the same name; we freeze it instead, and only the choices' bodies change.
    TriedToUpgradeIface,
}

/// A later build that is no upgrade of an earlier one: the rule, the two versions, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeError {
    pub rule: UpgradeRule,
    pub module: String,
    pub earlier: Version,
    pub later: Version,
    /// The template, choice, type, field or constructor the rule failed at.
    pub at: String,
}

impl fmt::Display for UpgradeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} is no upgrade of {}: {:?} at {}", self.module, self.later, self.earlier, self.rule, self.at)
    }
}

impl std::error::Error for UpgradeError {}

/// Checks that `later` upgrades `earlier` (U3): Canton's rules, minus keys, which alt-canton
/// does not have, plus the consuming flag. Interfaces (#264, I9): a later build keeps every
/// instance (`MissingImplementation`), and an interface module's builds all declare the same
/// interfaces (`TriedToUpgradeIface`). No template or choice goes away; a record
/// keeps its fields, in order, with compatible types, and adds only optional fields at its end; a
/// variant or an enum only appends constructors; a record stays a record and a variant a
/// variant. Canton compares named types by name; our schemas carry every named type's
/// definition, so a named type keeps its key and is compared once, by definition, which is the
/// check Canton runs on the type's own package.
pub fn check_upgrade(earlier: &Schema, later: &Schema) -> Result<(), UpgradeError> {
    let fail = |rule, at: String| UpgradeError {
        rule, module: earlier.module.clone(), earlier: earlier.version.clone(), later: later.version.clone(), at };
    if earlier.module != later.module {
        return Err(fail(UpgradeRule::ModuleChanged, later.module.clone()));
    }
    if later.version <= earlier.version {
        return Err(fail(UpgradeRule::UpgradeVersion, format!("version {}", later.version)));
    }
    let mut cmp = Compare { earlier, later, done: BTreeSet::new(), pending: Vec::new() };
    for (name, arg) in &earlier.templates {
        let Some(new) = later.templates.get(name) else {
            return Err(fail(UpgradeRule::MissingTemplate, format!("template {name}")));
        };
        cmp.ty(arg, new, UpgradeRule::TemplateChangedArgType, &format!("template {name}"))
            .map_err(|(r, at)| fail(r, at))?;
    }
    for ((tpl, ch), sig) in &earlier.choices {
        let at = format!("choice {tpl}.{ch}");
        let Some(new) = later.choices.get(&(tpl.clone(), ch.clone())) else {
            return Err(fail(UpgradeRule::MissingChoice, at));
        };
        if new.consuming != sig.consuming {
            return Err(fail(UpgradeRule::ChoiceChangedConsuming, at));
        }
        cmp.ty(&sig.arg, &new.arg, UpgradeRule::ChoiceChangedArgType, &at).map_err(|(r, at)| fail(r, at))?;
        cmp.ty(&sig.result, &new.result, UpgradeRule::ChoiceChangedReturnType, &format!("{at}'s result"))
            .map_err(|(r, at)| fail(r, at))?;
    }
    if let Some((t, m, n)) = earlier.instances.keys().find(|k| !later.instances.contains_key(*k)) {
        return Err(fail(UpgradeRule::MissingImplementation, format!("{t}'s instance of {m}:{n}")));
    }
    for name in earlier.interfaces.keys().chain(later.interfaces.keys()) {
        same_interface(earlier, later, name)
            .map_err(|what| fail(UpgradeRule::TriedToUpgradeIface, format!("interface {name}, {what}")))?;
    }
    // Named types are compared from a worklist, not by recursion, so a chain of thousands of
    // types, each holding the next, cannot overflow the stack, as the decoder's own check avoids.
    while let Some(key) = cmp.pending.pop() {
        cmp.def(&key).map_err(|(r, at)| fail(r, at))?;
    }
    Ok(())
}

/// Checks a lineage, one module's builds (U3): sorted by version, every adjacent pair must pass
/// [`check_upgrade`], as Canton's `validatePackageLineage` checks `sliding(2)`. Two builds at one
/// version pass only when their schemas are equal: the same source built twice, such as with and
/// without overflow checks. The rules compose, so every later build upgrades every earlier one.
pub fn check_lineage<'a>(builds: impl IntoIterator<Item = &'a Schema>) -> Result<(), UpgradeError> {
    let mut builds: Vec<&Schema> = builds.into_iter().collect();
    builds.sort_by(|a, b| a.version.cmp(&b.version));
    for pair in builds.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a.module == b.module && a.version == b.version {
            if a != b {
                return Err(UpgradeError { rule: UpgradeRule::UpgradeVersion, module: a.module.clone(),
                    earlier: a.version.clone(), later: b.version.clone(),
                    at: "a second build of the same version, whose schema differs".into() });
            }
            continue;
        }
        check_upgrade(a, b)?;
    }
    Ok(())
}

/// One comparison of two schemas' types. A named type is compared once: `done` holds the keys
/// already queued, which also ends a recursive type's descent, and `pending` those not yet
/// compared.
struct Compare<'a> {
    earlier: &'a Schema,
    later: &'a Schema,
    done: BTreeSet<String>,
    pending: Vec<String>,
}

impl Compare<'_> {
    /// `later` is compatible with `earlier` where `at` names it; a replaced type fails `rule`.
    fn ty(&mut self, earlier: &Ty, later: &Ty, rule: UpgradeRule, at: &str) -> Result<(), (UpgradeRule, String)> {
        match (earlier, later) {
            (Ty::ContractId(a), Ty::ContractId(b)) | (Ty::List(a), Ty::List(b))
            | (Ty::Optional(a), Ty::Optional(b)) | (Ty::TextMap(a), Ty::TextMap(b)) => self.ty(a, b, rule, at),
            (Ty::GenMap(ka, va), Ty::GenMap(kb, vb)) => {
                self.ty(ka, kb, rule, at)?;
                self.ty(va, vb, rule, at)
            }
            // A tuple has no name to grow under, so its fields stay exactly as they were.
            (Ty::Record(a), Ty::Record(b)) => {
                if a.len() != b.len() || a.iter().zip(b).any(|((x, _), (y, _))| x != y) {
                    return Err((rule, at.to_string()));
                }
                a.iter().zip(b).try_for_each(|((_, x), (_, y))| self.ty(x, y, rule, at))
            }
            (Ty::Named(a), Ty::Named(b)) if a == b => {
                if self.done.insert(a.clone()) {
                    self.pending.push(a.clone());
                }
                Ok(())
            }
            (a, b) if a == b && !matches!(a, Ty::Named(_)) => Ok(()),
            _ => Err((rule, at.to_string())),
        }
    }

    /// A named type's two definitions, which `ty` queued.
    fn def(&mut self, key: &str) -> Result<(), (UpgradeRule, String)> {
        // Both schemas decoded, so each defines every key it names.
        let (Some(e), Some(l)) = (self.earlier.types.get(key), self.later.types.get(key)) else {
            return Err((UpgradeRule::MissingDataCon, format!("type {key}")));
        };
        if l.version < e.version {
            return Err((UpgradeRule::DependencyDowngraded, format!("type {key}, {} below {}", l.version, e.version)));
        }
        let at = |what: &str, name: &str| format!("type {key}, {what} {name}");
        match (&e.def, &l.def) {
            (TyDef::Record(a), TyDef::Record(b)) => {
                for (i, (name, t)) in a.iter().enumerate() {
                    match b.get(i) {
                        Some((n, u)) if n == name =>
                            self.ty(t, u, UpgradeRule::RecordFieldsExistingChanged, &at("field", name))?,
                        _ if b.iter().any(|(n, _)| n == name) =>
                            return Err((UpgradeRule::RecordFieldsOrderChanged, at("field", name))),
                        _ => return Err((UpgradeRule::RecordFieldsMissing, at("field", name))),
                    }
                }
                if let Some((name, _)) = b[a.len().min(b.len())..].iter().find(|(_, t)| !matches!(t, Ty::Optional(_))) {
                    return Err((UpgradeRule::RecordFieldsNewNonOptional, at("field", name)));
                }
                Ok(())
            }
            (TyDef::Variant(a), TyDef::Variant(b)) => {
                for (i, (name, t)) in a.iter().enumerate() {
                    match b.get(i) {
                        Some((n, u)) if n == name =>
                            self.ty(t, u, UpgradeRule::VariantChangedVariantType, &at("constructor", name))?,
                        _ if b.iter().any(|(n, _)| n == name) =>
                            return Err((UpgradeRule::VariantVariantsOrderChanged, at("constructor", name))),
                        _ => return Err((UpgradeRule::VariantRemovedVariant, at("constructor", name))),
                    }
                }
                Ok(())
            }
            (TyDef::Enum(a), TyDef::Enum(b)) => {
                for (i, name) in a.iter().enumerate() {
                    match b.get(i) {
                        Some(n) if n == name => {}
                        _ if b.contains(name) => return Err((UpgradeRule::EnumVariantsOrderChanged, at("constructor", name))),
                        _ => return Err((UpgradeRule::EnumRemovedVariant, at("constructor", name))),
                    }
                }
                Ok(())
            }
            _ => Err((UpgradeRule::MismatchDataConsVariety, format!("type {key}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically_and_have_one_spelling() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("1.10.0") > v("1.9.0"));
        assert!(v("1.0") < v("1.0.0"));
        assert_eq!(v("0.0.0").to_string(), "0.0.0");
        for bad in ["", "1..0", "1.0.", "01.0", "1.-1", "+1", "1.a", " 1"] {
            assert!(Version::parse(bad).is_err(), "{bad:?}");
        }
    }
}
