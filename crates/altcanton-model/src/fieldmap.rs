use std::collections::BTreeMap;

pub use crate::value::Value;

/// A payload: a top-level record, field names to values. A name is an identifier, and a
/// value may nest, up to the limits `value::validate` enforces.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct FieldMap(pub BTreeMap<String, Value>);

/// Builds a `FieldMap` literal: `fm!{"owner" => "alice", "count" => 4}`.
#[macro_export]
macro_rules! fm {
    () => { $crate::fieldmap::FieldMap::default() };
    ($($k:expr => $v:expr),+ $(,)?) => {{
        let mut m = ::std::collections::BTreeMap::new();
        $(m.insert($k.to_string(), $crate::value::Value::from($v));)+
        $crate::fieldmap::FieldMap(m)
    }};
}

impl FieldMap {
    /// Every rule a payload must meet. See `value::validate`.
    pub fn validate(&self) -> Result<(), crate::value::ValueError> { crate::value::validate(&self.0) }

    /// A payload from its canonical bytes, by the strict decoder. See `value::decode_fields`.
    pub fn decode(bytes: &[u8]) -> Result<FieldMap, crate::value::ValueError> {
        crate::value::decode_fields(bytes).map(FieldMap)
    }
}

/// Deterministic byte encoding of a field map: a count, then each (length-prefixed name,
/// value), sorted by name, which is a record's body without its tag. Every encoding is
/// framed by a tag and a fixed width, a length or a count (u32 big-endian), so distinct
/// maps never produce equal bytes. `value.rs` holds the per-kind encoding.
pub fn canonical_bytes(fm: &FieldMap) -> Vec<u8> {
    let mut out = Vec::new();
    crate::value::put_entries(&mut out, &fm.0);
    out
}

/// The fields a guest type wrote, as the host's field map.
///
/// **This is a client-side conversion, not the trust boundary.** A client holds both crates
/// and calls `altcanton_contract::create_args`, which hands it the fields of
/// `altcanton_contract::Value`s; a `Command` wants a `FieldMap`. The guest-to-host boundary is
/// `altcanton_execution::wire`, which checks the arena a component sends. This checks only what
/// a value of the host's kind must hold: a numeric's bounds, and a gen map's keys, which it
/// sorts into canonical order. The command entry points run `validate` on the result.
///
/// The edge runs this way round on purpose. `altcanton-contract` must never depend on
/// `altcanton-model`, or every guest would compile `sha2` into wasm. Depending the other way
/// costs the host a small crate and gives every client one conversion instead of a private
/// copy each.
impl FieldMap {
    pub fn from_guest(
        fields: BTreeMap<String, altcanton_contract::Value>,
    ) -> Result<FieldMap, crate::value::ValueError> {
        fields.into_iter()
            .map(|(k, v)| Ok((k, Value::from_guest(v)?)))
            .collect::<Result<_, _>>()
            .map(FieldMap)
    }
}

impl TryFrom<BTreeMap<String, altcanton_contract::Value>> for FieldMap {
    type Error = crate::value::ValueError;
    fn try_from(fields: BTreeMap<String, altcanton_contract::Value>) -> Result<Self, Self::Error> {
        FieldMap::from_guest(fields)
    }
}

impl Value {
    /// A guest type's value as the host's, kind for kind. See [`FieldMap::from_guest`].
    pub fn from_guest(v: altcanton_contract::Value) -> Result<Value, crate::value::ValueError> {
        use altcanton_contract::Value as G;
        let map = |m: BTreeMap<String, G>| -> Result<BTreeMap<String, Value>, crate::value::ValueError> {
            m.into_iter().map(|(k, v)| Ok((k, Value::from_guest(v)?))).collect()
        };
        Ok(match v {
            G::Unit => Value::Unit,
            G::Bool(b) => Value::Bool(b),
            G::Int64(x) => Value::Int64(x),
            G::Numeric { mantissa, scale } => Value::Numeric(crate::value::Numeric::new(mantissa, scale)?),
            G::Text(s) => Value::Text(s),
            G::Timestamp(t) => Value::Timestamp(t),
            G::Date(d) => Value::Date(d),
            G::Party(s) => Value::Party(s),
            G::ContractId(s) => Value::ContractId(s),
            G::List(xs) => Value::List(xs.into_iter().map(Value::from_guest).collect::<Result<_, _>>()?),
            G::Optional(x) => Value::Optional(match x {
                None => None,
                Some(x) => Some(Box::new(Value::from_guest(*x)?)),
            }),
            G::TextMap(m) => Value::TextMap(map(m)?),
            G::Record(m) => Value::Record(map(m)?),
            G::GenMap(es) => Value::gen_map(es.into_iter()
                .map(|(k, v)| Ok((Value::from_guest(k)?, Value::from_guest(v)?)))
                .collect::<Result<_, crate::value::ValueError>>()?)?,
            G::Variant(c, x) => Value::Variant(c, Box::new(Value::from_guest(*x)?)),
            G::Enum(c) => Value::Enum(c),
        })
    }

    /// The host's value as a guest type's, kind for kind: the way back for a client that
    /// reads a value off the ledger and decodes it with the contract's own `FromValue`
    /// (#260, R11). Infallible, since every host value has a guest form.
    pub fn to_guest(&self) -> altcanton_contract::Value {
        use altcanton_contract::Value as G;
        let map = |m: &BTreeMap<String, Value>| -> BTreeMap<String, G> {
            m.iter().map(|(k, v)| (k.clone(), v.to_guest())).collect()
        };
        match self {
            Value::Unit => G::Unit,
            Value::Bool(b) => G::Bool(*b),
            Value::Int64(x) => G::Int64(*x),
            Value::Numeric(n) => G::Numeric { mantissa: n.mantissa(), scale: n.scale() },
            Value::Text(s) => G::Text(s.clone()),
            Value::Timestamp(t) => G::Timestamp(*t),
            Value::Date(d) => G::Date(*d),
            Value::Party(s) => G::Party(s.clone()),
            Value::ContractId(s) => G::ContractId(s.clone()),
            Value::List(xs) => G::List(xs.iter().map(Value::to_guest).collect()),
            Value::Optional(x) => G::Optional(x.as_ref().map(|x| Box::new(x.to_guest()))),
            Value::TextMap(m) => G::TextMap(map(m)),
            Value::Record(m) => G::Record(map(m)),
            Value::GenMap(es) => G::GenMap(es.iter().map(|(k, v)| (k.to_guest(), v.to_guest())).collect()),
            Value::Variant(c, x) => G::Variant(c.clone(), Box::new(x.to_guest())),
            Value::Enum(c) => G::Enum(c.clone()),
        }
    }
}

#[cfg(test)]
mod canon_tests {
    use super::*;

    #[test]
    fn key_order_is_irrelevant_to_bytes() {
        let a = canonical_bytes(&fm!{"x" => 1i64, "y" => 2i64});
        let b = canonical_bytes(&fm!{"y" => 2i64, "x" => 1i64});
        assert_eq!(a, b);
    }

    #[test]
    fn distinct_values_differ() {
        assert_ne!(canonical_bytes(&fm!{"x" => 1i64}), canonical_bytes(&fm!{"x" => 2i64}));
    }

    #[test]
    fn int_and_string_do_not_alias() {
        assert_ne!(canonical_bytes(&fm!{"x" => 1i64}), canonical_bytes(&fm!{"x" => "1"}));
    }

    /// A timestamp carries the same `i64` an `Int` would, so only its own tag separates
    /// the two. Without `0x05` a contract holding `Timestamp(1)` would hash exactly like
    /// one holding `Int(1)`, and two different contracts would share an id.
    #[test]
    fn a_timestamp_and_an_int_of_the_same_value_do_not_alias() {
        let ts = canonical_bytes(&fm!{"x" => Value::Timestamp(1)});
        let int = canonical_bytes(&fm!{"x" => 1i64});
        assert_ne!(ts, int);
        assert_eq!(ts.len(), int.len(), "they differ by the tag byte, not by length");
    }

    #[test]
    fn framing_prevents_boundary_collision() {
        // {"a":"bc"} must not equal {"ab":"c"}: without length prefixes both would
        // encode the same bytes in the same order.
        assert_ne!(canonical_bytes(&fm!{"a" => "bc"}), canonical_bytes(&fm!{"ab" => "c"}));
    }

    #[test]
    fn a_list_leaf_is_framed_by_its_length() {
        let one = canonical_bytes(&fm!{"xs" => vec!["a", "b"]});
        let two = canonical_bytes(&fm!{"xs" => vec!["ab"]});
        assert_ne!(one, two);
    }

    #[test]
    fn the_empty_map_encodes_its_own_length() {
        assert_eq!(canonical_bytes(&fm!{}), vec![0, 0, 0, 0]);
    }
}

#[cfg(test)]
mod guest_value_tests {
    use super::*;
    use altcanton_contract::Value as G;

    /// Every guest kind maps to its host twin, arm by arm. A swapped arm, such as a party
    /// landing as text, reddens here.
    #[test]
    fn every_guest_kind_becomes_its_host_twin() {
        let fields = BTreeMap::from([
            ("u".to_string(), G::Unit),
            ("b".to_string(), G::Bool(true)),
            ("n".to_string(), G::Int64(-7)),
            ("d".to_string(), G::Numeric { mantissa: -5, scale: 2 }),
            ("t".to_string(), G::Text("x".into())),
            ("ts".to_string(), G::Timestamp(99)),
            ("dt".to_string(), G::Date(3)),
            ("p".to_string(), G::Party("alice".into())),
            ("c".to_string(), G::ContractId("00ab".into())),
            ("xs".to_string(), G::List(vec![G::List(vec![G::Int64(1)])])),
            ("o".to_string(), G::Optional(Some(Box::new(G::Optional(None))))),
            ("tm".to_string(), G::TextMap(BTreeMap::from([("k".to_string(), G::Unit)]))),
            ("gm".to_string(), G::GenMap(vec![(G::Int64(2), G::Unit), (G::Int64(1), G::Unit)])),
            ("r".to_string(), G::Record(BTreeMap::from([("a".to_string(), G::Enum("Red".into()))]))),
            ("v".to_string(), G::Variant("K".into(), Box::new(G::Bool(false)))),
        ]);
        let fm = FieldMap::from_guest(fields).unwrap();
        assert_eq!(fm, FieldMap(BTreeMap::from([
            ("u".to_string(), Value::Unit),
            ("b".to_string(), Value::Bool(true)),
            ("n".to_string(), Value::Int64(-7)),
            ("d".to_string(), Value::Numeric(crate::value::Numeric::new(-5, 2).unwrap())),
            ("t".to_string(), Value::Text("x".into())),
            ("ts".to_string(), Value::Timestamp(99)),
            ("dt".to_string(), Value::Date(3)),
            ("p".to_string(), Value::Party("alice".into())),
            ("c".to_string(), Value::ContractId("00ab".into())),
            ("xs".to_string(), Value::List(vec![Value::List(vec![Value::Int64(1)])])),
            ("o".to_string(), Value::Optional(Some(Box::new(Value::Optional(None))))),
            ("tm".to_string(), Value::TextMap(BTreeMap::from([("k".to_string(), Value::Unit)]))),
            // Sorted into canonical order on the way in.
            ("gm".to_string(), Value::GenMap(vec![(Value::Int64(1), Value::Unit), (Value::Int64(2), Value::Unit)])),
            ("r".to_string(), Value::Record(BTreeMap::from([("a".to_string(), Value::Enum("Red".into()))]))),
            ("v".to_string(), Value::Variant("K".into(), Box::new(Value::Bool(false)))),
        ])));
        fm.validate().unwrap();
    }

    #[test]
    fn a_numeric_out_of_range_and_a_gen_map_key_twice_are_refused() {
        let bad = BTreeMap::from([("d".to_string(), G::Numeric { mantissa: 1, scale: 38 })]);
        assert!(FieldMap::from_guest(bad).is_err());
        let twice = BTreeMap::from([("m".to_string(), G::GenMap(vec![(G::Unit, G::Unit), (G::Unit, G::Unit)]))]);
        assert!(FieldMap::from_guest(twice).is_err());
    }
}
