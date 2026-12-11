//! Running a contract under a build other than its creation build (the smart contract upgrading
//! design, U4 and U5).
//!
//! **U4, translation.** A contract's argument is stored in its creation build's shape. Before
//! another build of the module sees it, [`translate`] rewrites it from the creation build's
//! schema to the target's: an optional field the creation type lacks reads as `None`, and a field
//! the target lacks is dropped only when it is `None`. A `Some` that would be dropped, or a
//! variant or enum constructor the target lacks, fails. The same rules serve an upgrade and a
//! downgrade, because a record's fields are matched by name, as Canton's `importCreateArg`
//! matches them; U3 has already checked that an upgrade's types line up.
//!
//! **U5, metadata.** [`same_stakeholders`] is Canton's `checkContractUpgradable` comparison
//! without keys: the signatories recomputed under the target build equal the recorded ones, and so
//! do the observers that are not signatories. The interpreter runs the target's precondition too.

use std::collections::{BTreeMap, BTreeSet};

use altcanton_model::fieldmap::FieldMap;
use altcanton_model::schema::{NamedType, Schema, Ty, TyDef};
use altcanton_model::{PartyId, Value};

/// `args`, a contract of template `template`, rewritten from `from`'s shape to `to`'s. The error
/// names the template and the field or constructor that could not cross.
pub fn translate(args: &FieldMap, template: &str, from: &Schema, to: &Schema) -> Result<FieldMap, String> {
    let fail = |m: String| format!("{} {} to {}: template {template}: {m}", from.module, from.version, to.version);
    let src = from.templates.get(template).ok_or_else(|| fail(format!("build {} has no such template", from.version)))?;
    let dst = to.templates.get(template).ok_or_else(|| fail(format!("build {} has no such template", to.version)))?;
    let t = Translate { from, to, from_label: format!("build {}", from.version), to_label: format!("build {}", to.version) };
    match t.value(&Value::Record(args.0.clone()), src, dst, 0).map_err(fail)? {
        Value::Record(fields) => Ok(FieldMap(fields)),
        _ => Err(fail("the argument is not a record".into())),
    }
}

/// One side of a payload that crosses between packages (#366): a schema, and how a message names
/// it. The running build is `token 1.1.0`; a caller's view of another module's types is
/// `market 1.0.0's view`.
pub struct Side<'a> {
    pub schema: &'a Schema,
    pub label: String,
}

/// `v`, a value of type `ty`, rewritten from `from`'s view of the types `ty` names to `to`'s, with
/// the rules [`translate`] applies to a contract's argument. `ty` is one type read on both sides:
/// a payload that crosses between packages has its structure fixed by the running build's
/// signature, which U3 holds to the caller's up to its named types, and only the named types
/// differ, each looked up in its own side's table. A named type that one side's table lacks fails,
/// naming the type and the side.
pub fn translate_value(v: &Value, ty: &Ty, from: Side<'_>, to: Side<'_>) -> Result<Value, String> {
    Translate { from: from.schema, to: to.schema, from_label: from.label, to_label: to.label }.value(v, ty, ty, 0)
}

struct Translate<'a> {
    from: &'a Schema,
    to: &'a Schema,
    /// How messages name each side: `build 1.1.0` for one module's builds, or a caller's view.
    from_label: String,
    to_label: String,
}

/// One more than a payload may nest (`value::MAX_DEPTH`), so a value that passed validation
/// never reaches it; a guard all the same, as the schemas come from two builds.
const MAX_DEPTH: usize = 101;

impl Translate<'_> {
    fn named<'s>(schema: &'s Schema, label: &str, key: &str) -> Result<&'s NamedType, String> {
        schema.types.get(key).ok_or_else(|| format!("type {key} is not in {label}"))
    }

    fn value(&self, v: &Value, from: &Ty, to: &Ty, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("the value nests too deep".into());
        }
        let d = depth + 1;
        match (v, from, to) {
            (Value::List(xs), Ty::List(a), Ty::List(b)) =>
                Ok(Value::List(xs.iter().map(|x| self.value(x, a, b, d)).collect::<Result<_, _>>()?)),
            (Value::Optional(x), Ty::Optional(a), Ty::Optional(b)) => Ok(Value::Optional(match x {
                Some(x) => Some(Box::new(self.value(x, a, b, d)?)),
                None => None,
            })),
            (Value::TextMap(m), Ty::TextMap(a), Ty::TextMap(b)) => Ok(Value::TextMap(
                m.iter().map(|(k, x)| Ok((k.clone(), self.value(x, a, b, d)?))).collect::<Result<_, String>>()?)),
            (Value::GenMap(es), Ty::GenMap(ka, va), Ty::GenMap(kb, vb)) => {
                let es = es.iter().map(|(k, x)| Ok((self.value(k, ka, kb, d)?, self.value(x, va, vb, d)?)))
                    .collect::<Result<Vec<_>, String>>()?;
                Value::gen_map(es).map_err(|e| format!("a translated map: {e}"))
            }
            (Value::Record(fs), Ty::Record(a), Ty::Record(b)) => self.record(fs, a, b, d).map(Value::Record),
            (_, Ty::Named(a), Ty::Named(b)) if a == b => {
                let (src, dst) = (Self::named(self.from, &self.from_label, a)?, Self::named(self.to, &self.to_label, b)?);
                match (v, &src.def, &dst.def) {
                    (Value::Record(fs), TyDef::Record(fa), TyDef::Record(fb)) =>
                        self.record(fs, fa, fb, d).map(Value::Record).map_err(|e| format!("type {a}: {e}")),
                    (Value::Variant(c, x), TyDef::Variant(ca), TyDef::Variant(cb)) => {
                        let ta = ca.iter().find(|(n, _)| n == c).map(|(_, t)| t)
                            .ok_or_else(|| format!("type {a}: constructor {c} is not in {}", self.from_label))?;
                        let tb = cb.iter().find(|(n, _)| n == c).map(|(_, t)| t)
                            .ok_or_else(|| format!("type {a}: constructor {c} is not in {}", self.to_label))?;
                        Ok(Value::Variant(c.clone(), Box::new(self.value(x, ta, tb, d)?)))
                    }
                    (Value::Enum(c), TyDef::Enum(ca), TyDef::Enum(cb)) => {
                        if !ca.contains(c) {
                            return Err(format!("type {a}: constructor {c} is not in {}", self.from_label));
                        }
                        if !cb.contains(c) {
                            return Err(format!("type {a}: constructor {c} is not in {}", self.to_label));
                        }
                        Ok(Value::Enum(c.clone()))
                    }
                    _ => Err(format!("type {a} does not match its value")),
                }
            }
            // Every other type carries no named type inside it, so a value of it crosses as it is,
            // once both builds agree on the type. A contract id is an id whatever template it names.
            (Value::ContractId(_), Ty::ContractId(_), Ty::ContractId(_)) => Ok(v.clone()),
            // A scalar is not checked against its kind here. A stored value conforms to its
            // creation build's type, which the strict decoder and the id check guarantee; a value
            // a guest sends across packages (#366) may not, and passes as it is, for the receiving
            // guest's strict decoder to refuse as its own error.
            (_, a, b) if a == b && !matches!(a, Ty::Named(_)) => Ok(v.clone()),
            (_, a, b) => Err(format!("a value of type {} cannot become {}", a.render(), b.render())),
        }
    }

    /// A record's fields, matched by name: each of the target's from the source's, or `None` for
    /// an optional field the source lacks; each of the source's the target lacks, dropped only
    /// when it is `None`.
    fn record(&self, fs: &BTreeMap<String, Value>, from: &[(String, Ty)], to: &[(String, Ty)], d: usize)
        -> Result<BTreeMap<String, Value>, String>
    {
        let mut out = BTreeMap::new();
        for (name, tb) in to {
            let x = match (fs.get(name), from.iter().find(|(n, _)| n == name)) {
                (Some(x), Some((_, ta))) => self.value(x, ta, tb, d).map_err(|e| format!("field {name}: {e}"))?,
                (None, None) if matches!(tb, Ty::Optional(_)) => Value::Optional(None),
                (None, None) => return Err(format!("field {name} is new in {} and not optional", self.to_label)),
                _ => return Err(format!("field {name} does not match its type")),
            };
            out.insert(name.clone(), x);
        }
        for (name, x) in fs {
            if !to.iter().any(|(n, _)| n == name) && !matches!(x, Value::Optional(None)) {
                return Err(format!("field {name} holds a value and {} has no such field", self.to_label));
            }
        }
        Ok(out)
    }
}

/// U5: the stakeholders a contract has under the target build are the ones it was recorded with.
/// The signatories must be equal, and so must the observers that are not signatories, each as a
/// set.
pub fn same_stakeholders(recorded_sigs: &[PartyId], recorded_obs: &[PartyId], sigs: &[PartyId], obs: &[PartyId])
    -> Result<(), String>
{
    let set = |ps: &[PartyId]| ps.iter().cloned().collect::<BTreeSet<_>>();
    let (rs, s) = (set(recorded_sigs), set(sigs));
    if rs != s {
        return Err(format!("its signatories would become {}, not {}", list(&s), list(&rs)));
    }
    let (ro, o) = (&set(recorded_obs) - &rs, &set(obs) - &s);
    if ro != o {
        return Err(format!("its observers would become {}, not {}", list(&o), list(&ro)));
    }
    Ok(())
}

fn list(ps: &BTreeSet<PartyId>) -> String {
    let names: Vec<&str> = ps.iter().map(|p| p.0.as_str()).collect();
    format!("[{}]", names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }

    use altcanton_model::schema::Version;

    fn named(def: TyDef, version: &str) -> NamedType {
        NamedType { module: "m".into(), version: Version::parse(version).unwrap(), def }
    }

    /// A build of module `m` whose template `T` is a record of `fields`, and whose named types
    /// are `types`.
    fn build(version: &str, fields: Vec<(&str, Ty)>, types: Vec<(&str, TyDef)>) -> Schema {
        let mut all: BTreeMap<String, NamedType> =
            types.into_iter().map(|(k, d)| (k.to_string(), named(d, version))).collect();
        all.insert("m:T".into(), named(TyDef::Record(fields.into_iter().map(|(n, t)| (n.to_string(), t)).collect()), version));
        Schema { module: "m".into(), version: Version::parse(version).unwrap(), types: all,
            templates: [("T".to_string(), Ty::Named("m:T".into()))].into(), choices: BTreeMap::new(),
            interfaces: BTreeMap::new(), instances: BTreeMap::new() }
    }

    fn fields(fs: Vec<(&str, Value)>) -> FieldMap { FieldMap(fs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()) }
    fn opt(v: Option<Value>) -> Value { Value::Optional(v.map(Box::new)) }
    fn optional(t: Ty) -> Ty { Ty::Optional(Box::new(t)) }

    /// A field appended deep inside a list of records reads as `None`, and translating back drops
    /// it again: the upgrade and the downgrade are the same walk.
    #[test]
    fn a_nested_optional_field_is_added_and_dropped() {
        let item = |extra: bool| {
            let mut fs = vec![("n".to_string(), Ty::Int64)];
            if extra { fs.push(("note".to_string(), optional(Ty::Text))); }
            ("m:Item", TyDef::Record(fs))
        };
        let v1 = build("1.0.0", vec![("items", Ty::List(Box::new(Ty::Named("m:Item".into()))))], vec![item(false)]);
        let v2 = build("1.1.0", vec![("items", Ty::List(Box::new(Ty::Named("m:Item".into()))))], vec![item(true)]);
        let rec = |fs: Vec<(&str, Value)>| Value::Record(fields(fs).0);
        let old = fields(vec![("items", Value::List(vec![rec(vec![("n", Value::Int64(1))])]))]);
        let new = translate(&old, "T", &v1, &v2).unwrap();
        assert_eq!(new, fields(vec![("items", Value::List(vec![rec(vec![("n", Value::Int64(1)), ("note", opt(None))])]))]));
        assert_eq!(translate(&new, "T", &v2, &v1).unwrap(), old);
        let some = fields(vec![("items", Value::List(vec![rec(vec![("n", Value::Int64(1)), ("note", opt(Some(Value::Text("x".into()))))])]))]);
        let err = translate(&some, "T", &v2, &v1).unwrap_err();
        assert!(err.contains("field note holds a value"), "{err}");
    }

    /// A map whose keys are records that gain a field is re-sorted into canonical order, and a
    /// tuple and a text map translate their insides.
    #[test]
    fn map_keys_tuples_and_text_maps_translate_their_insides() {
        let key = |extra: bool| {
            let mut fs = vec![("k".to_string(), Ty::Int64)];
            if extra { fs.push(("z".to_string(), optional(Ty::Text))); }
            ("m:K", TyDef::Record(fs))
        };
        let tys = |_: ()| vec![
            ("g", Ty::GenMap(Box::new(Ty::Named("m:K".into())), Box::new(Ty::Int64))),
            ("t", Ty::Record(vec![("_1".into(), Ty::Named("m:K".into())), ("_2".into(), Ty::Text)])),
            ("x", Ty::TextMap(Box::new(Ty::Named("m:K".into())))),
        ];
        let v1 = build("1.0.0", tys(()), vec![key(false)]);
        let v2 = build("1.1.0", tys(()), vec![key(true)]);
        let k = |n: i64, z: bool| {
            let mut fs = vec![("k", Value::Int64(n))];
            if z { fs.push(("z", opt(None))); }
            Value::Record(fields(fs).0)
        };
        let val = |z: bool| fields(vec![
            ("g", Value::gen_map(vec![(k(2, z), Value::Int64(20)), (k(1, z), Value::Int64(10))]).unwrap()),
            ("t", Value::Record(fields(vec![("_1", k(3, z)), ("_2", Value::Text("s".into()))]).0)),
            ("x", Value::TextMap([("a".to_string(), k(4, z))].into())),
        ]);
        assert_eq!(translate(&val(false), "T", &v1, &v2).unwrap(), val(true));
        assert_eq!(translate(&val(true), "T", &v2, &v1).unwrap(), val(false));
    }

    /// A field new in the target and not optional cannot be filled in. U3 refuses such a build,
    /// so this is the guard behind it.
    #[test]
    fn a_new_field_that_is_not_optional_is_refused() {
        let v1 = build("1.0.0", vec![("a", Ty::Int64)], vec![]);
        let v2 = build("1.1.0", vec![("a", Ty::Int64), ("b", Ty::Int64)], vec![]);
        let err = translate(&fields(vec![("a", Value::Int64(1))]), "T", &v1, &v2).unwrap_err();
        assert!(err.contains("field b is new in build 1.1.0 and not optional"), "{err}");
    }

    /// A constructor the target lacks does not cross; one it has does, its payload translated.
    #[test]
    fn a_variant_or_enum_constructor_the_target_lacks_is_refused() {
        let ty = vec![("v", Ty::Named("m:V".into())), ("e", Ty::Named("m:E".into()))];
        let v1 = build("1.0.0", ty.clone(), vec![
            ("m:V", TyDef::Variant(vec![("A".into(), Ty::Int64)])), ("m:E", TyDef::Enum(vec!["X".into()]))]);
        let v2 = build("1.1.0", ty, vec![
            ("m:V", TyDef::Variant(vec![("A".into(), Ty::Int64), ("B".into(), Ty::Text)])),
            ("m:E", TyDef::Enum(vec!["X".into(), "Y".into()]))]);
        let val = |v: Value, e: &str| fields(vec![("v", v), ("e", Value::Enum(e.into()))]);
        let a = val(Value::Variant("A".into(), Box::new(Value::Int64(3))), "X");
        assert_eq!(translate(&a, "T", &v1, &v2).unwrap(), a);
        assert_eq!(translate(&a, "T", &v2, &v1).unwrap(), a);
        let b = val(Value::Variant("B".into(), Box::new(Value::Text("t".into()))), "X");
        assert!(translate(&b, "T", &v2, &v1).unwrap_err().contains("constructor B is not in build 1.0.0"));
        let y = val(Value::Variant("A".into(), Box::new(Value::Int64(3))), "Y");
        assert!(translate(&y, "T", &v2, &v1).unwrap_err().contains("constructor Y is not in build 1.0.0"));
    }

    /// A value whose type changed between builds is refused, and so is a template the target does
    /// not define.
    #[test]
    fn a_changed_type_or_a_missing_template_is_refused() {
        let v1 = build("1.0.0", vec![("a", Ty::Int64)], vec![]);
        let v2 = build("1.1.0", vec![("a", Ty::Text)], vec![]);
        let err = translate(&fields(vec![("a", Value::Int64(1))]), "T", &v1, &v2).unwrap_err();
        assert!(err.contains("field a") && err.contains("cannot become"), "{err}");
        let err = translate(&fields(vec![("a", Value::Int64(1))]), "U", &v1, &v1).unwrap_err();
        assert!(err.contains("has no such template"), "{err}");
    }

    /// A value crossing between packages (#366) reads one type on both sides, and each side's
    /// table supplies its named types: a field appended in the running build reads as `None` on
    /// the way in and is dropped on the way out, and a named type one side's table lacks is
    /// refused, naming the type and the side.
    #[test]
    fn a_value_crosses_by_one_type_read_in_each_sides_table() {
        let t = |extra: bool| {
            let mut fs = vec![("n".to_string(), Ty::Int64)];
            if extra { fs.push(("note".to_string(), optional(Ty::Text))); }
            ("m:U", TyDef::Record(fs))
        };
        let (v1, v2) = (build("1.0.0", vec![], vec![]), build("1.1.0", vec![], vec![]));
        let mut caller = v1.clone();
        caller.types.insert("m:U".into(), named(t(false).1, "1.0.0"));
        let mut running = v2.clone();
        running.types.insert("m:U".into(), named(t(true).1, "1.1.0"));
        fn side<'a>(s: &'a Schema, l: &str) -> Side<'a> { Side { schema: s, label: l.to_string() } }
        let ty = Ty::List(Box::new(Ty::Named("m:U".into())));
        let old = Value::List(vec![Value::Record(fields(vec![("n", Value::Int64(1))]).0)]);
        let new = Value::List(vec![Value::Record(fields(vec![("n", Value::Int64(1)), ("note", opt(None))]).0)]);
        assert_eq!(translate_value(&old, &ty, side(&caller, "c"), side(&running, "r")).unwrap(), new);
        assert_eq!(translate_value(&new, &ty, side(&running, "r"), side(&caller, "c")).unwrap(), old);
        let noted = Value::List(vec![Value::Record(fields(vec![("n", Value::Int64(1)),
            ("note", opt(Some(Value::Text("x".into()))))]).0)]);
        let err = translate_value(&noted, &ty, side(&running, "r"), side(&caller, "the view")).unwrap_err();
        assert!(err.contains("field note holds a value and the view has no such field"), "{err}");
        let err = translate_value(&old, &ty, side(&v1, "the caller's view"), side(&running, "r")).unwrap_err();
        assert_eq!(err, "type m:U is not in the caller's view");
    }

    #[test]
    fn stakeholders_compare_as_sets_and_observers_without_signatories() {
        same_stakeholders(&[p("a"), p("b")], &[p("c")], &[p("b"), p("a")], &[p("c"), p("a")]).unwrap();
        assert!(same_stakeholders(&[p("a")], &[], &[p("a"), p("b")], &[]).unwrap_err().contains("signatories"));
        assert!(same_stakeholders(&[p("a")], &[p("c")], &[p("a")], &[]).unwrap_err().contains("observers"));
        assert!(same_stakeholders(&[p("a")], &[], &[p("a")], &[p("d")]).unwrap_err().contains("observers"));
    }
}
