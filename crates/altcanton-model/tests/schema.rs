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
    assert_eq!(field("link"), Ty::Optional(Box::new(Ty::ContractId(Box::new(Ty::Named("shop:Item".into()))))));
    // Declaration order is kept: it is what an upgrade appends to.
    assert_eq!(item.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(),
               ["owner", "colour", "shape", "price", "tags", "by_party", "tree", "a", "b", "link"]);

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
    use altcanton_contract::schema::SchemaBuilder;
    let mut b = SchemaBuilder::new();
    b.named::<u8>("m", "1.0.0", "X", |_| TyDef::Enum(vec!["A".into()]));
    b.named::<u16>("m", "1.0.0", "X", |_| TyDef::Enum(vec!["A".into()]));
    b.encode("m", "1.0.0", &[], &[]);
}

/// A reference nothing defines, and a definition nothing reaches, are both refused: the table is
/// exactly what the templates and choices reach.
#[test]
fn the_type_table_is_exactly_what_is_reached() {
    use altcanton_contract::schema::SchemaBuilder;
    let mut b = SchemaBuilder::new();
    let t = b.named::<u8>("m", "1.0.0", "T", |_| TyDef::Record(vec![("x".into(), Ty::Named("m:Gone".into()))]));
    let bytes = b.encode("m", "1.0.0", &[("T", t)], &[]);
    assert_eq!(decode(&bytes).unwrap_err(), SchemaError::UnknownType("m:Gone".into()));
    let mut b = SchemaBuilder::new();
    let t = b.named::<u8>("m", "1.0.0", "T", |_| TyDef::Record(vec![]));
    b.named::<u16>("m", "1.0.0", "Extra", |_| TyDef::Enum(vec!["A".into()]));
    let bytes = b.encode("m", "1.0.0", &[("T", t)], &[]);
    assert_eq!(decode(&bytes).unwrap_err(), SchemaError::Unreached("m:Extra".into()));
}
