//! Proves `#[derive(Payload)]`'s *generated* code round-trips real values, not just that its
//! token stream contains the right strings.
//!
//! `altcanton-contract-macros`'s own unit tests only assert on the macro's output as text (for
//! example `out.contains("\"owner\"")`); none of them compile and run the generated
//! `to_value()` or `from_value()`. A reviewer once rewrote the derive's read to answer `None`
//! for every field — every derived struct would then lose all its data on read — and every
//! existing test stayed green, because none of them executes the generated code. This file
//! derives `Payload` on real types in this crate's own integration-test binary and asserts the
//! round trip, so a break like that one shows up here.
//!
//! The four shapes the flat payload refused at compile time — `Option<Option<_>>`,
//! `Vec<Option<_>>`, `Vec<Vec<_>>` and a derived struct as a field — are round trips here since
//! the nested payload values design (N5).

use altcanton_contract::{
    ContractId, Date, FromValue, Int, Numeric, PartyId, Payload, PayloadRecord, Timestamp, ToValue,
    Value,
};
use std::collections::BTreeMap;

// A derived type records the module and version its crate declares (the smart contract
// upgrading design, U2), so every crate that derives a payload declares them.
altcanton_contract::module!("roundtrip");

#[derive(Payload, Debug, PartialEq, Clone)]
struct Everything {
    owner: PartyId,
    counterparty: ContractId<Everything>,
    others: Vec<Option<ContractId<Inner>>>,
    amount: Int,
    price: Numeric<10>,
    label: String,
    settled: bool,
    when: Timestamp,
    on: Date,
    tags: Vec<Int>,
    memo: Option<String>,
    history: Option<Vec<Int>>,
    grid: Vec<Vec<Int>>,
    sparse: Vec<Option<String>>,
    maybe: Option<Option<String>>,
    inner: Inner,
    shape: Shape,
    color: Color,
    by_name: BTreeMap<String, Int>,
    by_party: BTreeMap<PartyId, Vec<Inner>>,
    pair: (Int, String),
    boxed: Box<Inner>,
    generic: Pair<Int, Color>,
    nothing: (),
}

#[derive(Payload, Debug, PartialEq, Clone)]
struct Inner {
    a: Int,
}

/// Every variant shape: unit, one field, a tuple, and named fields.
#[derive(Payload, Debug, PartialEq, Clone)]
enum Shape {
    Dot,
    Circle(Int),
    Segment(Int, Int),
    Rect { w: Int, h: Int },
}

#[derive(Payload, Debug, PartialEq, Clone, PartialOrd, Ord, Eq)]
enum Color {
    Red,
    Green,
}

#[derive(Payload, Debug, PartialEq, Clone)]
struct Pair<A, B> {
    first: A,
    second: B,
}

/// A recursive type, written with a `Box`.
#[derive(Payload, Debug, PartialEq, Clone)]
enum Chain {
    End,
    Link(Box<Chain>),
}

fn sample() -> Everything {
    Everything {
        owner: PartyId("alice".to_string()),
        counterparty: ContractId::new("cid:1"),
        others: vec![Some(ContractId::new("cid:2")), None],
        amount: Int::new(42),
        price: Numeric::from_mantissa(-1_234_500_000_000),
        label: "hello".to_string(),
        settled: true,
        when: Timestamp::from_micros(1_700_000_000_000_000),
        on: Date::from_days(19_000),
        tags: vec![Int::new(1), Int::new(2), Int::new(3)],
        memo: Some("note".to_string()),
        history: Some(vec![Int::new(9), Int::new(8)]),
        grid: vec![vec![Int::new(1)], vec![], vec![Int::new(2), Int::new(3)]],
        sparse: vec![None, Some("x".to_string())],
        maybe: Some(None),
        inner: Inner { a: Int::new(7) },
        shape: Shape::Rect { w: Int::new(2), h: Int::new(3) },
        color: Color::Green,
        by_name: [("k".to_string(), Int::new(1))].into(),
        by_party: [(PartyId("bob".into()), vec![Inner { a: Int::new(1) }])].into(),
        pair: (Int::new(5), "five".to_string()),
        boxed: Box::new(Inner { a: Int::new(8) }),
        generic: Pair { first: Int::new(1), second: Color::Red },
        nothing: (),
    }
}

#[test]
fn a_struct_holding_every_shape_round_trips() {
    let value = sample();
    assert_eq!(Everything::from_value(value.to_value()).unwrap(), value);
    assert_eq!(Everything::from_fields(value.to_fields()).unwrap(), value);
}

/// Each variant shape crosses as the design says: a unit variant carries unit, a one-field
/// variant its field, a wider tuple variant `{_1, _2}`, and a struct variant its fields.
#[test]
fn every_variant_shape_crosses_as_designed() {
    let rec = |pairs: &[(&str, Value)]| {
        Value::Record(pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    };
    let var = |c: &str, v: Value| Value::Variant(c.into(), Box::new(v));
    let cases = [
        (Shape::Dot, var("Dot", Value::Unit)),
        (Shape::Circle(Int::new(1)), var("Circle", Value::Int64(1))),
        (Shape::Segment(Int::new(1), Int::new(2)),
            var("Segment", rec(&[("_1", Value::Int64(1)), ("_2", Value::Int64(2))]))),
        (Shape::Rect { w: Int::new(1), h: Int::new(2) },
            var("Rect", rec(&[("h", Value::Int64(2)), ("w", Value::Int64(1))]))),
    ];
    for (shape, want) in cases {
        assert_eq!(shape.to_value(), want);
        assert_eq!(Shape::from_value(want).unwrap(), shape);
    }
    assert_eq!(Color::Red.to_value(), Value::Enum("Red".into()));
}

#[test]
fn a_recursive_type_round_trips() {
    let c = Chain::Link(Box::new(Chain::Link(Box::new(Chain::End))));
    assert_eq!(Chain::from_value(c.to_value()).unwrap(), c);
}

/// `Some(None)` and `None`, and `None` and `Some(vec![])`, stay apart through the derive.
#[test]
fn nested_optionals_stay_distinct_through_the_derive() {
    for maybe in [None, Some(None), Some(Some("x".to_string()))] {
        let value = Everything { maybe: maybe.clone(), ..sample() };
        assert_eq!(Everything::from_value(value.to_value()).unwrap().maybe, maybe);
    }
    let empty = Everything { history: Some(Vec::new()), ..sample() };
    let none = Everything { history: None, ..sample() };
    assert_ne!(empty.to_value(), none.to_value());
}

#[derive(Payload, Debug, PartialEq)]
struct Nothing;

#[test]
fn a_unit_struct_is_an_empty_record_and_rebuilds() {
    assert_eq!(Nothing.to_value(), Value::Record(BTreeMap::new()));
    assert_eq!(Nothing::from_fields(BTreeMap::new()).unwrap(), Nothing);
}

#[derive(Payload, Debug, PartialEq)]
struct RequiresAmount {
    amount: Option<Int>,
}

/// A missing field is refused even when its type is an `Option`: absence is not `None`, because
/// `None` is a value of its own (V6a).
#[test]
fn a_missing_field_is_refused_and_named_even_for_an_option() {
    let err = RequiresAmount::from_fields(BTreeMap::new()).unwrap_err();
    assert!(err.contains("amount"), "the error should name the missing field: {err}");
}

/// A field the type does not have is refused, as Daml refuses a value that does not
/// type-check against its template, at every level.
#[test]
fn an_unknown_field_is_refused_and_named_at_every_level() {
    let mut top = RequiresAmount { amount: None }.to_fields();
    top.insert("junk".into(), Value::Text("anything".into()));
    let err = RequiresAmount::from_fields(top).unwrap_err();
    assert!(err.contains("junk"), "{err}");

    let Value::Record(mut fields) = sample().to_value() else { panic!() };
    let Some(Value::Record(inner)) = fields.get_mut("inner") else { panic!() };
    inner.insert("deep".into(), Value::Unit);
    let err = Everything::from_value(Value::Record(fields)).unwrap_err();
    assert!(err.contains("field `inner`: unknown field `deep`"), "{err}");

    let mut rect = BTreeMap::new();
    rect.insert("w".to_string(), Value::Int64(1));
    rect.insert("h".to_string(), Value::Int64(1));
    rect.insert("d".to_string(), Value::Int64(1));
    let err = Shape::from_value(Value::Variant("Rect".into(), Box::new(Value::Record(rect)))).unwrap_err();
    assert!(err.contains("constructor `Rect`: unknown field `d`"), "{err}");
}

#[test]
fn a_unit_struct_refuses_any_field() {
    let fields = BTreeMap::from([("x".to_string(), Value::Int64(1))]);
    assert!(Nothing::from_fields(fields).is_err());
}

#[test]
fn an_unknown_constructor_is_refused_and_named() {
    let err = Color::from_value(Value::Enum("Blue".into())).unwrap_err();
    assert!(err.contains("unknown constructor `Blue`"), "{err}");
    let err = Shape::from_value(Value::Variant("Star".into(), Box::new(Value::Unit))).unwrap_err();
    assert!(err.contains("unknown constructor `Star`"), "{err}");
    // A variant's payload must be its constructor's own: `Dot` carries unit, nothing else.
    assert!(Shape::from_value(Value::Variant("Dot".into(), Box::new(Value::Int64(1)))).is_err());
    // An enum and a variant are different kinds.
    assert!(Color::from_value(Value::Variant("Red".into(), Box::new(Value::Unit))).is_err());
}

#[test]
fn a_generic_type_reads_its_parameters_strictly() {
    let p = Pair { first: Int::new(1), second: "x".to_string() };
    let v = p.to_value();
    assert_eq!(Pair::<Int, String>::from_value(v.clone()).unwrap(), p);
    assert!(Pair::<String, String>::from_value(v).is_err());
}

#[test]
fn a_derived_type_is_a_gen_map_key() {
    let m: BTreeMap<Color, Int> = [(Color::Red, Int::new(1)), (Color::Green, Int::new(2))].into();
    let v = m.to_value();
    assert!(matches!(v, Value::GenMap(ref es) if es.len() == 2), "{v:?}");
    assert_eq!(BTreeMap::<Color, Int>::from_value(v).unwrap(), m);
}

/// The `Payload` a template crosses as carries its fields, not a wrapping record.
#[test]
fn a_payload_holds_the_records_fields() {
    let p = Payload {
        module: "m".into(), name: "T".into(), choice: None,
        fields: Inner { a: Int::new(3) }.to_fields(),
    };
    assert_eq!(p.get("a"), Some(&Value::Int64(3)));
}

/// Fields named after the generated code's own locals. A struct variant once bound its fields
/// by their names, so a field `m` was shadowed by the map the write builds, and this failed to
/// compile (the review of N4+N5).
#[derive(Payload, Debug, PartialEq)]
enum Shadows {
    V { m: Int, out: Int, x: Int, v: Int },
}

#[derive(Payload, Debug, PartialEq)]
struct ShadowsToo { m: Int, out: Int, x: Int, v: Int }

#[test]
fn fields_named_like_the_generated_locals_round_trip() {
    let e = Shadows::V { m: Int::new(1), out: Int::new(2), x: Int::new(3), v: Int::new(4) };
    assert_eq!(Shadows::from_value(e.to_value()).unwrap(), e);
    let s = ShadowsToo { m: Int::new(1), out: Int::new(2), x: Int::new(3), v: Int::new(4) };
    assert_eq!(ShadowsToo::from_value(s.to_value()).unwrap(), s);
}
