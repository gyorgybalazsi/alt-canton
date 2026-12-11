//! The schema a derive and `Assembly` write, read back by `altcanton_model::schema::decode`
//! (the smart contract upgrading design, U2). The guest side and the host side are written
//! apart, so this runs one against the other.

use altcanton_contract::prelude::*;
use altcanton_contract::schema::{Assembly, Ty, TyDef};
use altcanton_contract::{Date, Numeric, PayloadType};
use altcanton_model::schema::{decode, SchemaError, Version};

altcanton_contract::module!("shop", "1.2.0");

#[derive(Payload)]
pub enum Colour { Red, Green }

#[derive(Payload)]
pub enum Shape { Dot, Circle(Int), Rect { w: Int, h: Int }, Pair(Int, String) }

#[derive(Payload)]
pub struct Tree { pub label: String, pub kids: Vec<Tree> }

#[derive(Payload)]
pub struct Boxed<T> { pub inner: T }

#[derive(Payload)]
pub struct Amt<const S: u8> { pub v: Numeric<S> }

#[template(signatory(owner))]
pub struct Item {
    pub owner: Party,
    pub colour: Colour,
    pub shape: Option<Shape>,
    pub price: Numeric<2>,
    pub tags: BTreeMap<String, bool>,
    pub by_party: BTreeMap<Party, (Int, Date)>,
    pub tree: Tree,
    pub a: Boxed<Int>,
    pub b: Boxed<String>,
    pub link: Option<ContractId<Item>>,
    pub cents: Amt<2>,
    pub mills: Amt<3>,
}

#[derive(Payload)]
pub struct Paint { pub colour: Colour }
#[choice(controller(owner))]
impl Choice for Paint {
    fn exercise(self, _l: &dyn Ledger, _t: Item) -> Update<Colour> { Ok(self.colour) }
}

fn schema() -> Vec<u8> {
    let mut a = Assembly::new();
    a.template::<Item>();
    a.choice::<Paint>();
    a.encode("shop", "1.2.0")
}

#[test]
fn a_derived_schema_reads_back_kind_for_kind() {
    let s = decode(&schema()).unwrap();
    assert_eq!(s.module, "shop");
    assert_eq!(s.version, Version::parse("1.2.0").unwrap());
    assert_eq!(s.templates["Item"], Ty::Named("shop:Item".into()));
    let paint = &s.choices[&("Item".to_string(), "Paint".to_string())];
    assert_eq!(paint.arg, Ty::Named("shop:Paint".into()));
    assert_eq!(paint.result, Ty::Named("shop:Colour".into()));
    assert!(paint.consuming);

    let TyDef::Record(item) = &s.types["shop:Item"].def else { panic!("Item is a record") };
    let field = |n: &str| item.iter().find(|(f, _)| f == n).map(|(_, t)| t.clone()).unwrap();
    assert_eq!(field("owner"), Ty::Party);
    assert_eq!(field("shape"), Ty::Optional(Box::new(Ty::Named("shop:Shape".into()))));
    assert_eq!(field("price"), Ty::Numeric(2));
    assert_eq!(field("tags"), Ty::TextMap(Box::new(Ty::Bool)));
    assert_eq!(field("by_party"), Ty::GenMap(Box::new(Ty::Party), Box::new(Ty::Record(vec![
        ("_1".into(), Ty::Int64), ("_2".into(), Ty::Date)]))));
    assert_eq!(field("a"), Ty::Named("shop:Boxed<int64>".into()));
    assert_eq!(field("b"), Ty::Named("shop:Boxed<text>".into()));
    // A const parameter names the instance too, so two scales are two types.
    assert_eq!(field("cents"), Ty::Named("shop:Amt<2>".into()));
    assert_eq!(s.types["shop:Amt<3>"].def, TyDef::Record(vec![("v".into(), Ty::Numeric(3))]));
    assert_eq!(field("link"), Ty::Optional(Box::new(Ty::ContractId(Box::new(Ty::Named("shop:Item".into()))))));
    // Declaration order is kept: it is what an upgrade appends to.
    assert_eq!(item.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(),
               ["owner", "colour", "shape", "price", "tags", "by_party", "tree", "a", "b", "link", "cents", "mills"]);

    assert_eq!(s.types["shop:Colour"].def, TyDef::Enum(vec!["Red".into(), "Green".into()]));
    assert_eq!(s.types["shop:Shape"].def, TyDef::Variant(vec![
        ("Dot".into(), Ty::Unit),
        ("Circle".into(), Ty::Int64),
        ("Rect".into(), Ty::Record(vec![("w".into(), Ty::Int64), ("h".into(), Ty::Int64)])),
        ("Pair".into(), Ty::Record(vec![("_1".into(), Ty::Int64), ("_2".into(), Ty::Text)])),
    ]));
    // A recursive type ends, and refers to itself by name.
    assert_eq!(s.types["shop:Tree"].def, TyDef::Record(vec![
        ("label".into(), Ty::Text),
        ("kids".into(), Ty::List(Box::new(Ty::Named("shop:Tree".into())))),
    ]));
    assert_eq!(s.types["shop:Boxed<text>"].def, TyDef::Record(vec![("inner".into(), Ty::Text)]));
    assert!(s.types.values().all(|t| t.module == "shop" && t.version == s.version));
    assert!(s.dependencies().is_empty());
}

#[test]
fn the_schema_is_deterministic() {
    assert_eq!(schema(), schema());
}

#[test]
fn a_type_of_the_package_at_another_version_is_refused() {
    let mut a = Assembly::new();
    a.template::<Item>();
    // The component says 2.0.0 while its types' crate says 1.2.0.
    let e = decode(&a.encode("shop", "2.0.0")).unwrap_err();
    assert!(matches!(e, SchemaError::OwnVersion { .. }), "{e}");
}

#[test]
fn another_module_s_types_are_its_declared_dependency() {
    // `Item`'s types, read as a `market` 1.0.0 component that uses them.
    let mut a = Assembly::new();
    a.template::<Item>();
    let s = decode(&a.encode("market", "1.0.0")).unwrap();
    assert_eq!(s.dependencies().into_iter().collect::<Vec<_>>(),
               [("shop".to_string(), Version::parse("1.2.0").unwrap())]);
}

#[test]
fn malformed_schemas_are_refused() {
    let good = schema();
    // Every truncation is refused, and so is a trailing byte.
    for n in 0..good.len() {
        assert!(decode(&good[..n]).is_err(), "truncated at {n}");
    }
    let mut long = good.clone();
    long.push(0);
    assert_eq!(decode(&long).unwrap_err(), SchemaError::TrailingBytes(1));
    // A version that is not one.
    let mut a = Assembly::new();
    a.template::<Item>();
    assert!(matches!(decode(&a.encode("shop", "1.x")).unwrap_err(), SchemaError::BadVersion(_)));
}

#[test]
fn leaf_descriptions_are_their_kinds() {
    let mut b = altcanton_contract::schema::SchemaBuilder::new();
    assert_eq!(<Box<Int>>::describe(&mut b), Ty::Int64);
    assert_eq!(<Vec<Option<Timestamp>>>::describe(&mut b),
               Ty::List(Box::new(Ty::Optional(Box::new(Ty::Timestamp)))));
    assert_eq!(<()>::describe(&mut b), Ty::Unit);
}

/// Two Rust types that claim one key would let one describe the other's values, so the guest
/// traps in `schema()` and the host refuses the component at load.
#[test]
#[should_panic(expected = "two types claim `m:X`")]
fn two_types_claiming_one_key_trap() {
    use altcanton_contract::schema::{Parts, SchemaBuilder};
    let mut b = SchemaBuilder::new();
    b.named::<u8>("m", "1.0.0", "X", |_| TyDef::Enum(vec!["A".into()]));
    b.named::<u16>("m", "1.0.0", "X", |_| TyDef::Enum(vec!["A".into()]));
    b.encode("m", "1.0.0", &Parts::default());
}

/// A reference nothing defines, and a definition nothing reaches, are both refused: the table is
/// exactly what the templates and choices reach.
#[test]
fn the_type_table_is_exactly_what_is_reached() {
    use altcanton_contract::schema::{Parts, SchemaBuilder};
    let mut b = SchemaBuilder::new();
    let t = b.named::<u8>("m", "1.0.0", "T", |_| TyDef::Record(vec![("x".into(), Ty::Named("m:Gone".into()))]));
    let bytes = b.encode("m", "1.0.0", &Parts { templates: vec![("T", t)], ..Parts::default() });
    assert_eq!(decode(&bytes).unwrap_err(), SchemaError::UnknownType("m:Gone".into()));
    let mut b = SchemaBuilder::new();
    let t = b.named::<u8>("m", "1.0.0", "T", |_| TyDef::Record(vec![]));
    b.named::<u16>("m", "1.0.0", "Extra", |_| TyDef::Enum(vec!["A".into()]));
    let bytes = b.encode("m", "1.0.0", &Parts { templates: vec![("T", t)], ..Parts::default() });
    assert_eq!(decode(&bytes).unwrap_err(), SchemaError::Unreached("m:Extra".into()));
}

// A schema written byte by byte, so each check of the decoder meets the one fault it refuses.
fn u32b(out: &mut Vec<u8>, n: u32) { out.extend_from_slice(&n.to_be_bytes()); }
fn strb(out: &mut Vec<u8>, s: &str) { u32b(out, s.len() as u32); out.extend_from_slice(s.as_bytes()); }
/// One named record `m:T` with `fields` (name, type bytes), its template `T`, and `choices`
/// (template, name, consuming byte), each taking `T` and returning unit.
struct Raw<'a> {
    tag: &'a str,
    module: &'a str,
    types: Vec<(&'a str, &'a str, &'a str, Vec<u8>)>,
    templates: Vec<(&'a str, Vec<u8>)>,
    choices: Vec<(&'a str, &'a str, u8)>,
    /// The interfaces, interface choices and instances sections (#264), or three empty ones.
    tail: Option<Vec<u8>>,
}
fn named(k: &str) -> Vec<u8> { let mut v = vec![13]; strb(&mut v, k); v }
fn record(fields: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut v = vec![0];
    u32b(&mut v, fields.len() as u32);
    for (n, t) in fields { strb(&mut v, n); v.extend_from_slice(t); }
    v
}
fn good<'a>() -> Raw<'a> {
    Raw { tag: altcanton_model::schema::SCHEMA_TAG, module: "m",
        types: vec![("m:T", "m", "1.0.0", record(&[("a", vec![2])]))],
        templates: vec![("T", named("m:T"))],
        choices: vec![("T", "C", 1)], tail: None }
}
impl Raw<'_> {
    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        strb(&mut out, self.tag);
        strb(&mut out, self.module);
        strb(&mut out, "1.0.0");
        u32b(&mut out, self.types.len() as u32);
        for (k, m, v, d) in &self.types { strb(&mut out, k); strb(&mut out, m); strb(&mut out, v); out.extend_from_slice(d); }
        u32b(&mut out, self.templates.len() as u32);
        for (n, t) in &self.templates { strb(&mut out, n); out.extend_from_slice(t); }
        u32b(&mut out, self.choices.len() as u32);
        for (t, c, b) in &self.choices { strb(&mut out, t); strb(&mut out, c); out.extend(named("m:T")); out.push(0); out.push(*b); }
        // #264: no interface, no interface choice, no instance, unless the case gives them.
        match &self.tail { Some(t) => out.extend_from_slice(t), None => for _ in 0..3 { u32b(&mut out, 0); } }
        out
    }
}

#[test]
fn the_hand_written_schema_reads() {
    let s = decode(&good().bytes()).unwrap();
    assert!(s.choices[&("T".to_string(), "C".to_string())].consuming);
}

/// Each check refuses its own fault. The order and uniqueness checks are what make the bytes
/// canonical: without them one schema would have several encodings.
#[test]
fn every_malformation_is_refused_by_its_own_check() {
    use SchemaError::*;
    let refused = |r: Raw| decode(&r.bytes()).unwrap_err();
    assert!(matches!(refused(Raw { tag: "altcanton-schema-v0", ..good() }), BadTag(_)));
    // A build from before I-3 carries v2, whose interfaces have no `requires` list: the
    // decoder refuses it rather than reading its bytes under v3's layout.
    assert!(matches!(refused(Raw { tag: "altcanton-schema-v2", ..good() }), BadTag(_)));
    assert!(matches!(refused(Raw { module: "a-b", ..good() }), BadName(_)));
    // Two types, in the wrong order, and one twice.
    let two = |a: &'static str, b: &'static str| Raw { types: vec![
        (a, "m", "1.0.0", record(&[("x", named(b))])), (b, "m", "1.0.0", record(&[]))], ..good() };
    assert!(decode(&Raw { templates: vec![("T", named("m:T"))], ..two("m:T", "m:U") }.bytes()).is_ok());
    assert_eq!(refused(Raw { templates: vec![("T", named("m:U"))], ..two("m:U", "m:T") }), NotCanonical("types"));
    assert_eq!(refused(Raw { types: vec![("m:T", "m", "1.0.0", record(&[])), ("m:T", "m", "1.0.0", record(&[]))], ..good() }),
        NotCanonical("types"));
    assert_eq!(refused(Raw { templates: vec![("T", named("m:T")), ("T", named("m:T"))], ..good() }), NotCanonical("templates"));
    assert_eq!(refused(Raw { templates: vec![("U", named("m:T")), ("T", named("m:T"))], choices: vec![], ..good() }),
        NotCanonical("templates"));
    assert_eq!(refused(Raw { choices: vec![("T", "C", 1), ("T", "C", 1)], ..good() }), NotCanonical("choices"));
    assert_eq!(refused(Raw { choices: vec![("T", "D", 1), ("T", "C", 1)], ..good() }), NotCanonical("choices"));
    assert_eq!(refused(Raw { types: vec![("m:T", "m", "1.0.0", record(&[("a", vec![2]), ("a", vec![2])]))], ..good() }),
        NotCanonical("record fields"));
    let mut enum_twice = vec![2];
    u32b(&mut enum_twice, 2); strb(&mut enum_twice, "A"); strb(&mut enum_twice, "A");
    let with_enum = |d: Vec<u8>| Raw { types: vec![("m:E", "m", "1.0.0", d), ("m:T", "m", "1.0.0", record(&[("e", named("m:E"))]))], ..good() };
    assert_eq!(refused(with_enum(enum_twice)), NotCanonical("constructors"));
    let mut variant_twice = vec![1];
    u32b(&mut variant_twice, 2); strb(&mut variant_twice, "A"); variant_twice.push(0); strb(&mut variant_twice, "A"); variant_twice.push(0);
    assert_eq!(refused(with_enum(variant_twice)), NotCanonical("constructors"));
    assert_eq!(refused(with_enum(vec![3, 0, 0, 0, 0])), UnknownDefTag(3));
    assert!(matches!(refused(Raw { types: vec![("m:T", "m", "1.0.0", record(&[("a-b", vec![2])]))], ..good() }), BadName(_)));
    // Type faults.
    assert_eq!(refused(Raw { types: vec![("m:T", "m", "1.0.0", record(&[("a", vec![16])]))], ..good() }), UnknownTyTag(16));
    // #264: tag 15 is an interface, named `module:Name`.
    let iface = |k: &str| { let mut v = vec![15]; strb(&mut v, k); v };
    assert_eq!(refused(Raw { types: vec![("m:T", "m", "1.0.0", record(&[("a", iface("Pet"))]))], ..good() }), BadInterfaceRef("Pet".into()));
    assert!(decode(&Raw { types: vec![("m:T", "m", "1.0.0", record(&[("a", iface("pets:Pet"))]))], ..good() }.bytes()).is_ok());
    assert_eq!(refused(Raw { types: vec![("m:T", "m", "1.0.0", record(&[("a", vec![3, 38])]))], ..good() }), NumericScale(38));
    assert!(decode(&Raw { types: vec![("m:T", "m", "1.0.0", record(&[("a", vec![3, 37])]))], ..good() }.bytes()).is_ok());
    let deep = |n: usize| { let mut t = vec![9; n]; t.push(2); t };
    assert!(decode(&Raw { types: vec![("m:T", "m", "1.0.0", record(&[("a", deep(99))]))], ..good() }.bytes()).is_ok());
    assert_eq!(refused(Raw { types: vec![("m:T", "m", "1.0.0", record(&[("a", deep(101))]))], ..good() }), TooDeep);
    // Table faults.
    assert!(matches!(refused(Raw { types: vec![("n:T", "m", "1.0.0", record(&[]))], templates: vec![("T", named("n:T"))], ..good() }), BadKey(_)));
    assert!(matches!(refused(Raw { types: vec![("m:", "m", "1.0.0", record(&[]))], templates: vec![("T", named("m:"))], choices: vec![], ..good() }), BadKey(_)));
    let deps = Raw { types: vec![
        ("d:A", "d", "1.0.0", record(&[])), ("d:B", "d", "2.0.0", record(&[])),
        ("m:T", "m", "1.0.0", record(&[("a", named("d:A")), ("b", named("d:B"))]))], ..good() };
    assert_eq!(refused(deps), TwoVersions("d".into()));
    assert!(matches!(refused(Raw { templates: vec![("T", vec![2])], ..good() }), NotARecord(_)));
    let mut e = vec![2]; u32b(&mut e, 1); strb(&mut e, "A");
    assert!(matches!(refused(Raw { types: vec![("m:T", "m", "1.0.0", e)], ..good() }), NotARecord(_)));
    assert_eq!(refused(Raw { choices: vec![("U", "C", 1)], ..good() }), UnlistedTemplate("U".into()));
    assert_eq!(refused(Raw { choices: vec![("T", "C", 2)], ..good() }), BadBool(2));
}

/// The interfaces, interface choices and instances sections, each a list of raw entries.
fn tail(interfaces: &[Vec<u8>], choices: &[Vec<u8>], instances: &[Vec<u8>]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for section in [interfaces, choices, instances] {
        u32b(&mut out, section.len() as u32);
        section.iter().for_each(|e| out.extend_from_slice(e));
    }
    Some(out)
}
/// Methods, each taking and returning unit, with its update flag byte.
fn methods(ms: &[(&str, u8)]) -> Vec<u8> {
    let mut v = Vec::new();
    u32b(&mut v, ms.len() as u32);
    for (m, f) in ms { strb(&mut v, m); v.push(0); v.push(0); v.push(*f); }
    v
}
fn iface(name: &str, view: Vec<u8>, ms: &[(&str, u8)]) -> Vec<u8> { iface_req(name, view, ms, &[]) }
/// An interface with its `requires` list (I-3), written in the order given.
fn iface_req(name: &str, view: Vec<u8>, ms: &[(&str, u8)], reqs: &[&str]) -> Vec<u8> {
    let mut v = Vec::new();
    strb(&mut v, name); v.extend(view); v.extend(methods(ms));
    u32b(&mut v, reqs.len() as u32);
    reqs.iter().for_each(|r| strb(&mut v, r));
    v
}
fn iface_choice(i: &str, c: &str, arg: Vec<u8>) -> Vec<u8> {
    let mut v = Vec::new();
    strb(&mut v, i); strb(&mut v, c); v.extend(arg); v.push(0); v.push(1);
    v
}
fn instance(tpl: &str, name: &str, view: Vec<u8>) -> Vec<u8> {
    let mut v = Vec::new();
    strb(&mut v, tpl); strb(&mut v, "n"); strb(&mut v, name); strb(&mut v, "1.0.0"); v.extend(view);
    v.extend(methods(&[]));
    v
}

/// #264: each check on the interface sections refuses its own fault. An interface module lists
/// no template (I-3), so the interface cases run on a schema without one, and the instance cases
/// on `good()`'s template, implementing interfaces of module `n`.
#[test]
fn every_interface_section_malformation_is_refused_by_its_own_check() {
    use SchemaError::*;
    let with_i = |t| decode(&Raw { templates: vec![], choices: vec![], tail: t, ..good() }.bytes());
    let with_t = |t| decode(&Raw { tail: t, ..good() }.bytes());
    let i = || iface("I", named("m:T"), &[("a", 0), ("b", 1)]);
    let s = with_i(tail(&[i()], &[iface_choice("I", "Go", named("m:T"))], &[])).unwrap();
    assert!(s.interfaces["I"].methods["b"].update && !s.interfaces["I"].methods["a"].update);
    assert!(s.interfaces["I"].choices.contains_key("Go"));
    let s = with_t(tail(&[], &[], &[instance("T", "I", named("m:T"))])).unwrap();
    assert!(s.instance("T", "n", "I").is_some());

    assert_eq!(with_i(tail(&[iface("J", named("m:T"), &[]), iface("I", named("m:T"), &[])], &[], &[])).unwrap_err(),
        NotCanonical("interfaces"));
    assert_eq!(with_i(tail(&[iface("I", named("m:T"), &[("b", 0), ("a", 0)])], &[], &[])).unwrap_err(), NotCanonical("methods"));
    assert_eq!(with_i(tail(&[iface("I", named("m:T"), &[("a", 2)])], &[], &[])).unwrap_err(), BadBool(2));
    assert!(matches!(with_i(tail(&[iface("I", vec![2], &[])], &[], &[])).unwrap_err(), NotARecord(_)));
    assert_eq!(with_i(tail(&[i()], &[iface_choice("J", "Go", named("m:T"))], &[])).unwrap_err(), UnlistedInterface("J".into()));
    assert!(matches!(with_i(tail(&[i()], &[iface_choice("I", "Go", vec![2])], &[])).unwrap_err(), NotARecord(_)));
    assert_eq!(with_i(tail(&[i()], &[iface_choice("I", "Go", named("m:T")), iface_choice("I", "Ask", named("m:T"))], &[]))
        .unwrap_err(), NotCanonical("interface choices"));
    assert_eq!(with_t(tail(&[], &[], &[instance("T", "J", named("m:T")), instance("T", "I", named("m:T"))])).unwrap_err(),
        NotCanonical("instances"));
    assert_eq!(with_t(tail(&[], &[], &[instance("U", "I", named("m:T"))])).unwrap_err(), UnlistedTemplate("U".into()));
    assert!(matches!(with_t(tail(&[], &[], &[instance("T", "I", vec![2])])).unwrap_err(), NotARecord(_)));

    // I-3: `requires`, code refs in canonical order.
    let req = |reqs: &[&str]| iface_req("I", named("m:T"), &[], reqs);
    let s = with_i(tail(&[req(&["n:A", "n:B"])], &[], &[])).unwrap();
    assert_eq!(s.interfaces["I"].requires.iter().collect::<Vec<_>>(), ["n:A", "n:B"]);
    assert_eq!(with_i(tail(&[req(&["n:B", "n:A"])], &[], &[])).unwrap_err(), NotCanonical("requires"));
    assert_eq!(with_i(tail(&[req(&["n:A", "n:A"])], &[], &[])).unwrap_err(), NotCanonical("requires"));
    assert_eq!(with_i(tail(&[req(&["A"])], &[], &[])).unwrap_err(), BadInterfaceRef("A".into()));
    // I-3: a module with templates and interfaces both.
    assert_eq!(with_t(tail(&[i()], &[], &[])).unwrap_err(), TemplatesAndInterfaces);
}
