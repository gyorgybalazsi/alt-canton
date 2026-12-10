//! The guest-side payload value, and the traits that say which Rust types a payload may hold.
//!
//! This crate owns these types, and `guest!` converts them to the WIT bindings' at the
//! boundary, so an author never meets a generated type.
//!
//! [`Value`] is the twin of `altcanton_model::value::Value`, kind for kind. This crate must
//! never depend on `altcanton-model`, or every guest would compile `sha2` into wasm, so the
//! model converts from this one (the nested payload values design, V6).

use crate::prelude::*;

/// One payload value: the sixteen kinds of the host's value, in the same order.
///
/// A record's fields and a text map's keys are `BTreeMap`s, so a name cannot appear twice. A
/// gen map's entries are in whatever order the guest built them; the host sorts them into
/// canonical order at the boundary.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Unit,
    Bool(bool),
    Int64(i64),
    /// `mantissa × 10^-scale`.
    Numeric { mantissa: i128, scale: u8 },
    Text(String),
    /// Microseconds since the Unix epoch, UTC.
    Timestamp(i64),
    /// Days since the Unix epoch.
    Date(i32),
    Party(String),
    ContractId(String),
    List(Vec<Value>),
    Optional(Option<Box<Value>>),
    TextMap(BTreeMap<String, Value>),
    GenMap(Vec<(Value, Value)>),
    Record(BTreeMap<String, Value>),
    Variant(String, Box<Value>),
    Enum(String),
}

impl Value {
    /// The kind's name, for an error message.
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Unit => "unit", Value::Bool(_) => "bool", Value::Int64(_) => "int64",
            Value::Numeric { .. } => "numeric", Value::Text(_) => "text",
            Value::Timestamp(_) => "timestamp", Value::Date(_) => "date", Value::Party(_) => "party",
            Value::ContractId(_) => "contract id", Value::List(_) => "list",
            Value::Optional(_) => "optional", Value::TextMap(_) => "text map",
            Value::GenMap(_) => "gen map", Value::Record(_) => "record",
            Value::Variant(..) => "variant", Value::Enum(_) => "enum",
        }
    }
}

/// The error a `from_value` answers when the value is of another kind.
pub fn expected(want: &str, got: &Value) -> String {
    format!("expected {want}, found {}", got.kind())
}

/// A template's or a choice argument's payload: the fields of one record, named by the type
/// it was built from. A choice payload carries its template's code ref and sets `choice`.
#[derive(Clone, Debug, PartialEq)]
pub struct Payload {
    pub module: String,
    pub name: String,
    pub choice: Option<String>,
    pub fields: BTreeMap<String, Value>,
}

impl Payload {
    pub fn get(&self, name: &str) -> Option<&Value> { self.fields.get(name) }
}

/// A party, distinct from `String` so an author cannot pass one for the other.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PartyId(pub String);
/// The id of a contract of template `T`, distinct from `String` and from another template's id
/// (#215's D5, in nested form). The type parameter exists only at compile time: on the ledger a
/// contract id is one kind, `Value::ContractId`, carrying no template, so `fetch` still checks
/// the template the host resolved, as Daml does.
///
/// `T` is not bounded by `Template`, as Daml's `ContractId a` is not, though only a template makes
/// a useful id. A bound would refuse a generic payload such as `struct Link<T> { c: ContractId<T> }`
/// unless every user restated it, and the derive does not add it.
/// [`Ledger`](crate::Ledger)'s typed calls carry the bound.
///
/// The text is private and no `From` conversion exists, so an id changes template only through
/// [`coerce`](Self::coerce) or [`new`](Self::new), both of which a reader can find.
///
/// `T` may be `dyn I` for an interface `I` (#264): an id that names a contract through the
/// interface, without saying which template it is.
pub struct ContractId<T: ?Sized>(pub(crate) String, core::marker::PhantomData<fn() -> *const T>);

impl<T: ?Sized> ContractId<T> {
    /// The id `s`, claimed to name a `T`. Nothing is checked until the ledger is asked.
    pub fn new(s: impl Into<String>) -> Self { ContractId(s.into(), core::marker::PhantomData) }
    /// The same id, claimed to name a `U`, as Daml's `coerceContractId`. A `fetch` through it
    /// is refused unless the contract really is a `U`.
    pub fn coerce<U: ?Sized>(self) -> ContractId<U> { ContractId::new(self.0) }
    /// The id's text.
    pub fn as_str(&self) -> &str { &self.0 }
}

// Written out rather than derived, because a derive would bound `T` too, and a template need
// be neither `Clone` nor `Ord` for its ids to be.
impl<T: ?Sized> Clone for ContractId<T> { fn clone(&self) -> Self { ContractId::new(self.0.clone()) } }
impl<T: ?Sized> core::fmt::Debug for ContractId<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("ContractId").field(&self.0).finish()
    }
}
impl<T: ?Sized> core::fmt::Display for ContractId<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { f.write_str(&self.0) }
}
impl<T: ?Sized> PartialEq for ContractId<T> { fn eq(&self, o: &Self) -> bool { self.0 == o.0 } }
impl<T: ?Sized> Eq for ContractId<T> {}
impl<T: ?Sized> PartialOrd for ContractId<T> {
    fn partial_cmp(&self, o: &Self) -> Option<core::cmp::Ordering> { Some(self.cmp(o)) }
}
impl<T: ?Sized> Ord for ContractId<T> { fn cmp(&self, o: &Self) -> core::cmp::Ordering { self.0.cmp(&o.0) } }
pub use crate::time::{Date, Timestamp};
pub use crate::numeric::Numeric;

// `"alice".into()` is how an author writes a party, and the newtype should not make
// that harder than the `String` field it replaced. The conversion only wraps: it is
// not a parse, and nothing about a party id is validated here.
impl From<&str> for PartyId { fn from(s: &str) -> Self { PartyId(s.to_string()) } }
impl From<String> for PartyId { fn from(s: String) -> Self { PartyId(s) } }

/// A Rust type a payload may hold, written out as a [`Value`].
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot appear in a contract payload",
    label = "not a payload type",
    note = "a payload holds (), bool, Int, Numeric<S>, String, Timestamp, Date, PartyId, ContractId<T>, \
            Vec, Option, BTreeMap, Box, tuples, and types with #[derive(Payload)]; an integer is `Int`, \
            not `i64` or an unsigned type, because `Int` fails on overflow whatever the build; a map is \
            `BTreeMap`, not `HashMap`, because a payload's order must not depend on a hash seed"
)]
pub trait ToValue {
    fn to_value(&self) -> Value;
}

/// A Rust type a payload may hold, read back from a [`Value`]. Strict: a value of another
/// kind, a record with a field missing or a field the type lacks, and an unknown constructor
/// are all refused (the nested payload values design, V6a).
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot appear in a contract payload",
    label = "not a payload type",
    note = "a payload holds (), bool, Int, Numeric<S>, String, Timestamp, Date, PartyId, ContractId<T>, \
            Vec, Option, BTreeMap, Box, tuples, and types with #[derive(Payload)]; an integer is `Int`, \
            not `i64` or an unsigned type, because `Int` fails on overflow whatever the build; a map is \
            `BTreeMap`, not `HashMap`, because a payload's order must not depend on a hash seed"
)]
pub trait FromValue: Sized {
    fn from_value(v: Value) -> Result<Self, String>;
}

/// A type that crosses as a record: a struct with `#[derive(Payload)]`. Templates and choice
/// arguments are records, because a payload is the fields of one.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a payload record",
    label = "a template or a choice argument must be a struct with #[derive(Payload)]"
)]
pub trait PayloadRecord: ToValue + FromValue {
    fn to_fields(&self) -> BTreeMap<String, Value>;
    /// Rebuilds `Self` from `fields`, by name, refusing a missing field and an unknown one.
    ///
    /// **This does not check a payload's module, name or choice against `Self`.** Identity is
    /// checked at the host boundary instead, where the host resolves a code ref independently
    /// of the payload it received, so the two can genuinely disagree. A guest-side check here
    /// has no independent second source to compare against. See
    /// `docs/superpowers/specs/2026-08-22-altcanton-payload-encoding-design.md` §7.
    fn from_fields(fields: BTreeMap<String, Value>) -> Result<Self, String>;
}

/// Reads one record field for a derived `from_fields`, naming the field in any error.
#[doc(hidden)]
pub fn take_field<T: FromValue>(fields: &mut BTreeMap<String, Value>, name: &str) -> Result<T, String> {
    let v = fields.remove(name).ok_or_else(|| format!("missing field `{name}`"))?;
    T::from_value(v).map_err(|e| format!("field `{name}`: {e}"))
}

/// Refuses whatever a derived `from_fields` left unread: a field the type does not have.
/// Daml type-checks a value against its template; without this a contract could carry data no
/// template ever saw, and that data would reach the contract id and the store (safety report,
/// finding 4).
#[doc(hidden)]
pub fn no_unknown_field(fields: &BTreeMap<String, Value>) -> Result<(), String> {
    match fields.keys().next() {
        None => Ok(()),
        Some(k) => Err(format!("unknown field `{k}`: the type has no field of that name")),
    }
}

/// A record's fields, for a derived `from_value`.
#[doc(hidden)]
pub fn record_fields(v: Value) -> Result<BTreeMap<String, Value>, String> {
    match v {
        Value::Record(m) => Ok(m),
        other => Err(expected("record", &other)),
    }
}

/// A map key. A `BTreeMap` whose key is text crosses as a text map, and any other as a gen map,
/// as in Daml. A derived type is a key too.
pub trait MapKey: ToValue + FromValue {
    /// Whether the key crosses as text. Only `String` says yes.
    const TEXT: bool = false;
}

macro_rules! leaf_kind {
    ($t:ty, $var:ident, $kind:literal, |$s:ident| $to:expr, |$v:ident| $from:expr) => {
        impl ToValue for $t {
            fn to_value(&self) -> Value { let $s = self; Value::$var($to) }
        }
        impl FromValue for $t {
            fn from_value(v: Value) -> Result<Self, String> {
                match v {
                    Value::$var($v) => $from,
                    other => Err(expected($kind, &other)),
                }
            }
        }
        impl MapKey for $t {}
    };
}

leaf_kind!(bool, Bool, "bool", |s| *s, |v| Ok(v));
// `Int`, not `i64`: a ledger integer fails on overflow whatever the build profile says.
leaf_kind!(crate::Int, Int64, "int64", |s| s.get(), |v| Ok(crate::Int::new(v)));
leaf_kind!(PartyId, Party, "party", |s| s.0.clone(), |v| Ok(PartyId(v)));
impl<T: ?Sized> ToValue for ContractId<T> { fn to_value(&self) -> Value { Value::ContractId(self.0.clone()) } }
impl<T: ?Sized> FromValue for ContractId<T> {
    fn from_value(v: Value) -> Result<Self, String> {
        match v { Value::ContractId(c) => Ok(ContractId::new(c)), other => Err(expected("contract id", &other)) }
    }
}
impl<T: ?Sized> MapKey for ContractId<T> {}
leaf_kind!(Timestamp, Timestamp, "timestamp", |s| s.micros(), |v| Timestamp::checked_from_micros(v)
    .ok_or_else(|| format!("timestamp {v} µs is outside the storable range")));
leaf_kind!(Date, Date, "date", |s| s.days(), |v| Date::checked_from_days(v)
    .ok_or_else(|| format!("date {v} is outside the storable range")));

impl ToValue for String { fn to_value(&self) -> Value { Value::Text(self.clone()) } }
impl FromValue for String {
    fn from_value(v: Value) -> Result<Self, String> {
        match v { Value::Text(t) => Ok(t), other => Err(expected("text", &other)) }
    }
}
impl MapKey for String { const TEXT: bool = true; }

impl ToValue for () { fn to_value(&self) -> Value { Value::Unit } }
impl FromValue for () {
    fn from_value(v: Value) -> Result<Self, String> {
        match v { Value::Unit => Ok(()), other => Err(expected("unit", &other)) }
    }
}
impl MapKey for () {}

impl<const S: u8> ToValue for Numeric<S> {
    fn to_value(&self) -> Value { Value::Numeric { mantissa: self.mantissa(), scale: S } }
}
impl<const S: u8> FromValue for Numeric<S> {
    fn from_value(v: Value) -> Result<Self, String> {
        match v {
            Value::Numeric { mantissa, scale } if scale == S => Numeric::checked_from_mantissa(mantissa)
                .ok_or_else(|| format!("numeric mantissa {mantissa} has more than 38 digits")),
            Value::Numeric { scale, .. } => Err(format!("expected a numeric at scale {S}, found scale {scale}")),
            other => Err(expected("numeric", &other)),
        }
    }
}
impl<const S: u8> MapKey for Numeric<S> {}

impl<T: ToValue> ToValue for Vec<T> {
    fn to_value(&self) -> Value { Value::List(self.iter().map(ToValue::to_value).collect()) }
}
impl<T: FromValue> FromValue for Vec<T> {
    fn from_value(v: Value) -> Result<Self, String> {
        match v {
            Value::List(xs) => xs.into_iter().enumerate()
                .map(|(i, x)| T::from_value(x).map_err(|e| format!("element {i}: {e}")))
                .collect(),
            other => Err(expected("list", &other)),
        }
    }
}
impl<T: MapKey> MapKey for Vec<T> {}

// Explicit, so `Some(None)` and `None` stay apart at any depth.
impl<T: ToValue> ToValue for Option<T> {
    fn to_value(&self) -> Value { Value::Optional(self.as_ref().map(|x| Box::new(x.to_value()))) }
}
impl<T: FromValue> FromValue for Option<T> {
    fn from_value(v: Value) -> Result<Self, String> {
        match v {
            Value::Optional(None) => Ok(None),
            Value::Optional(Some(x)) => T::from_value(*x).map(Some),
            other => Err(expected("optional", &other)),
        }
    }
}
impl<T: MapKey> MapKey for Option<T> {}

// A `Box` is how a recursive type is written, and it crosses as what it holds.
impl<T: ToValue> ToValue for Box<T> { fn to_value(&self) -> Value { (**self).to_value() } }
impl<T: FromValue> FromValue for Box<T> {
    fn from_value(v: Value) -> Result<Self, String> { T::from_value(v).map(Box::new) }
}
impl<T: MapKey> MapKey for Box<T> {}

impl<K: MapKey + Ord, V: ToValue> ToValue for BTreeMap<K, V> {
    fn to_value(&self) -> Value {
        if K::TEXT {
            Value::TextMap(self.iter().map(|(k, v)| match k.to_value() {
                Value::Text(t) => (t, v.to_value()),
                other => unreachable!("a text key wrote a {}", other.kind()),
            }).collect())
        } else {
            Value::GenMap(self.iter().map(|(k, v)| (k.to_value(), v.to_value())).collect())
        }
    }
}
impl<K: MapKey + Ord, V: FromValue> FromValue for BTreeMap<K, V> {
    fn from_value(v: Value) -> Result<Self, String> {
        let entries: Vec<(Value, Value)> = match v {
            Value::TextMap(m) if K::TEXT => m.into_iter().map(|(k, v)| (Value::Text(k), v)).collect(),
            Value::GenMap(es) if !K::TEXT => es,
            other => return Err(expected(if K::TEXT { "text map" } else { "gen map" }, &other)),
        };
        let mut out = BTreeMap::new();
        for (k, v) in entries {
            let k = K::from_value(k).map_err(|e| format!("map key: {e}"))?;
            let v = V::from_value(v).map_err(|e| format!("map value: {e}"))?;
            if out.insert(k, v).is_some() {
                return Err("a map holds one key twice".into());
            }
        }
        Ok(out)
    }
}

// A tuple is a record `{_1, _2, …}`, as Daml's tuples are.
macro_rules! tuple {
    ($($t:ident $n:literal $i:tt),+) => {
        impl<$($t: ToValue),+> ToValue for ($($t,)+) {
            fn to_value(&self) -> Value {
                Value::Record([$(($n.to_string(), self.$i.to_value())),+].into_iter().collect())
            }
        }
        impl<$($t: FromValue),+> FromValue for ($($t,)+) {
            fn from_value(v: Value) -> Result<Self, String> {
                let mut m = record_fields(v)?;
                let out = ($(take_field::<$t>(&mut m, $n)?,)+);
                no_unknown_field(&m)?;
                Ok(out)
            }
        }
        impl<$($t: MapKey),+> MapKey for ($($t,)+) {}
    };
}
tuple!(A "_1" 0, B "_2" 1);
tuple!(A "_1" 0, B "_2" 1, C "_3" 2);
tuple!(A "_1" 0, B "_2" 1, C "_3" 2, D "_4" 3);
tuple!(A "_1" 0, B "_2" 1, C "_3" 2, D "_4" 3, E "_5" 4);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Int;

    fn round<T: ToValue + FromValue + PartialEq + core::fmt::Debug>(x: T) -> Value {
        let v = x.to_value();
        assert_eq!(T::from_value(v.clone()).unwrap(), x);
        v
    }

    /// Each kind writes its own value kind: a copy-paste from one impl to another, such as a
    /// party written as text, reddens here.
    #[test]
    fn every_leaf_type_writes_its_own_kind() {
        assert_eq!(round(()), Value::Unit);
        assert_eq!(round(true), Value::Bool(true));
        assert_eq!(round(Int::new(-7)), Value::Int64(-7));
        assert_eq!(round(String::from("x")), Value::Text("x".into()));
        assert_eq!(round(PartyId::from("alice")), Value::Party("alice".into()));
        assert_eq!(round(ContractId::<()>::new("00ab")), Value::ContractId("00ab".into()));
        assert_eq!(round(Timestamp::from_micros(5)), Value::Timestamp(5));
        assert_eq!(round(Date::from_days(-3)), Value::Date(-3));
        assert_eq!(round(Numeric::<2>::from_mantissa(-12345)), Value::Numeric { mantissa: -12345, scale: 2 });
    }

    #[test]
    fn a_value_of_another_kind_is_refused() {
        assert_eq!(PartyId::from_value(Value::Text("alice".into())).unwrap_err(), "expected party, found text");
        assert!(Numeric::<2>::from_value(Value::Numeric { mantissa: 1, scale: 3 }).is_err());
        assert!(Timestamp::from_value(Value::Timestamp(i64::MAX)).is_err());
    }

    /// `Some(None)` and `None` differ, and so do `None` and `Some(vec![])`.
    #[test]
    fn optionals_nest_and_stay_apart() {
        let a: Option<Option<Int>> = None;
        let b: Option<Option<Int>> = Some(None);
        assert_ne!(round(a), round(b));
        let c: Option<Vec<Int>> = Some(vec![]);
        assert_ne!(round(c), round(None::<Vec<Int>>));
    }

    #[test]
    fn lists_nest() {
        let v = round(vec![vec![Int::new(1)], vec![]]);
        assert_eq!(v, Value::List(vec![Value::List(vec![Value::Int64(1)]), Value::List(vec![])]));
    }

    #[test]
    fn a_text_keyed_map_is_a_text_map_and_any_other_a_gen_map() {
        let tm: BTreeMap<String, Int> = [("a".to_string(), Int::new(1))].into();
        assert!(matches!(round(tm), Value::TextMap(_)));
        let gm: BTreeMap<PartyId, bool> = [(PartyId::from("p"), true)].into();
        assert_eq!(round(gm), Value::GenMap(vec![(Value::Party("p".into()), Value::Bool(true))]));
        let wrong = BTreeMap::<PartyId, bool>::from_value(Value::TextMap(BTreeMap::new()));
        assert!(wrong.is_err());
    }

    #[test]
    fn a_map_key_twice_is_refused() {
        let twice = Value::GenMap(vec![(Value::Int64(1), Value::Unit), (Value::Int64(1), Value::Unit)]);
        assert!(BTreeMap::<Int, ()>::from_value(twice).is_err());
    }

    #[test]
    fn a_tuple_is_a_record_of_numbered_fields_and_refuses_extras() {
        let v = round((Int::new(1), String::from("x")));
        let Value::Record(mut m) = v else { panic!() };
        assert_eq!(m.keys().collect::<Vec<_>>(), ["_1", "_2"]);
        m.insert("_3".into(), Value::Unit);
        let err = <(Int, String)>::from_value(Value::Record(m)).unwrap_err();
        assert!(err.contains("unknown field `_3`"), "{err}");
    }
}
