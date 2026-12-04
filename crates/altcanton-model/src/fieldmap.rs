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

/// The leaves a guest built, as the host's field map.
///
/// **This is a client-side conversion, not the trust boundary.** A client holds both crates
/// and calls `altcanton_contract::create_args`, which hands it `Vec<Leaf>`; a `Command` wants
/// a `FieldMap`. The guest-to-host boundary is `altcanton_execution::wire`, which validates
/// the leaf names a component sends. This does not, because a client's leaves came from its
/// own derive.
///
/// The edge runs this way round on purpose. `altcanton-contract` must never depend on
/// `altcanton-model`, or every guest would compile `sha2` into wasm. Depending the other way
/// costs the host a small crate and gives every client one conversion instead of a private
/// copy each.
impl From<Vec<altcanton_contract::Leaf>> for FieldMap {
    fn from(leaves: Vec<altcanton_contract::Leaf>) -> Self {
        FieldMap(leaves.into_iter().map(|l| (l.path, guest_scalar(l.val))).collect())
    }
}

fn guest_scalar(s: altcanton_contract::Scalar) -> Value {
    use altcanton_contract::Scalar as G;
    match s {
        G::Boolean(b) => Value::Bool(b),
        G::Num(n) => Value::Int64(n),
        G::Text(t) => Value::Text(t),
        G::Items(xs) => Value::List(xs.into_iter().map(guest_leaf_scalar).collect()),
        G::Timestamp(t) => Value::Timestamp(t),
    }
}

fn guest_leaf_scalar(s: altcanton_contract::ScalarLeaf) -> Value {
    use altcanton_contract::ScalarLeaf as G;
    match s {
        G::Boolean(b) => Value::Bool(b),
        G::Num(n) => Value::Int64(n),
        G::Text(t) => Value::Text(t),
        G::Timestamp(t) => Value::Timestamp(t),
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
mod guest_leaves_tests {
    use super::*;
    use altcanton_contract::{Leaf, Scalar as G, ScalarLeaf as GL};

    /// Every guest kind maps to its host twin, in one direction, arm by arm. The two
    /// enums name their integer case differently — `Num` there, `Int` here — so a
    /// swapped arm is a real hazard rather than a theoretical one.
    #[test]
    fn every_guest_scalar_kind_becomes_its_host_twin() {
        let leaves = vec![
            Leaf { path: "b".into(), val: G::Boolean(true) },
            Leaf { path: "n".into(), val: G::Num(-7) },
            Leaf { path: "t".into(), val: G::Text("x".into()) },
            Leaf { path: "ts".into(), val: G::Timestamp(99) },
            Leaf { path: "xs".into(), val: G::Items(vec![
                GL::Boolean(false), GL::Num(1), GL::Text("y".into()), GL::Timestamp(2),
            ]) },
        ];
        let fm: FieldMap = leaves.into();
        assert_eq!(fm, FieldMap(BTreeMap::from([
            ("b".to_string(), Value::Bool(true)),
            ("n".to_string(), Value::Int64(-7)),
            ("t".to_string(), Value::Text("x".into())),
            ("ts".to_string(), Value::Timestamp(99)),
            ("xs".to_string(), Value::List(vec![
                Value::Bool(false), Value::Int64(1), Value::Text("y".into()), Value::Timestamp(2),
            ])),
        ])));
    }

    /// Leaves arrive in the guest's declaration order and land sorted, because the
    /// field map is a `BTreeMap`. That is what makes `canonical_bytes` order-free.
    #[test]
    fn leaf_order_does_not_reach_the_field_map() {
        let a: FieldMap = vec![
            Leaf { path: "z".into(), val: G::Num(1) },
            Leaf { path: "a".into(), val: G::Num(2) },
        ].into();
        let b: FieldMap = vec![
            Leaf { path: "a".into(), val: G::Num(2) },
            Leaf { path: "z".into(), val: G::Num(1) },
        ].into();
        assert_eq!(a, b);
        assert_eq!(canonical_bytes(&a), canonical_bytes(&b));
    }
}
