use std::collections::BTreeMap;

/// One payload leaf's value.
///
/// `Timestamp` is a distinct case rather than an `Int`, because the store writes it as a
/// Neo4j temporal value and `canonical_bytes` tags it separately. An `i64` of micros that
/// merely *means* a time would hash like any other integer.
#[derive(Clone, PartialEq, Debug)]
pub enum Scalar { Int(i64), Bool(bool), Str(String), List(Vec<Scalar>), Timestamp(i64) }

/// A payload: flat field names to scalars. Names carry no dots, because payloads
/// do not nest.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct FieldMap(pub BTreeMap<String, Scalar>);

/// Builds a `FieldMap` literal: `fm!{"owner" => "alice", "count" => 4}`.
#[macro_export]
macro_rules! fm {
    () => { $crate::fieldmap::FieldMap::default() };
    ($($k:expr => $v:expr),+ $(,)?) => {{
        let mut m = ::std::collections::BTreeMap::new();
        $(m.insert($k.to_string(), $crate::fieldmap::Scalar::from($v));)+
        $crate::fieldmap::FieldMap(m)
    }};
}

impl From<i64> for Scalar { fn from(v: i64) -> Self { Scalar::Int(v) } }
impl From<bool> for Scalar { fn from(v: bool) -> Self { Scalar::Bool(v) } }
impl From<&str> for Scalar { fn from(v: &str) -> Self { Scalar::Str(v.to_string()) } }
impl From<String> for Scalar { fn from(v: String) -> Self { Scalar::Str(v) } }
// A list literal, so `fm!{"tags" => vec!["a", "b"]}` works. The element bound is
// `Into<Scalar>`, which is what makes a nested list expressible here even though a
// payload cannot carry one — the payload traits are what forbid it, on the guest side.
impl<T: Into<Scalar>> From<Vec<T>> for Scalar {
    fn from(v: Vec<T>) -> Self { Scalar::List(v.into_iter().map(Into::into).collect()) }
}

// No `From<i64>` for Timestamp: i64 already means Int. A test that wants a
// timestamp writes `Scalar::Timestamp(micros)` directly.

/// Deterministic byte encoding of a field map. Leaves are already sorted by the
/// `BTreeMap`. Every variable-length field is length-prefixed (u32 big-endian),
/// so distinct maps never produce equal bytes.
pub fn canonical_bytes(fm: &FieldMap) -> Vec<u8> {
    let mut out = Vec::new();
    put_u32(&mut out, fm.0.len() as u32);
    for (path, scalar) in &fm.0 {
        put_bytes(&mut out, path.as_bytes());
        put_scalar(&mut out, scalar);
    }
    out
}

fn put_u32(out: &mut Vec<u8>, n: u32) { out.extend_from_slice(&n.to_be_bytes()); }
fn put_bytes(out: &mut Vec<u8>, b: &[u8]) { put_u32(out, b.len() as u32); out.extend_from_slice(b); }

fn put_scalar(out: &mut Vec<u8>, s: &Scalar) {
    match s {
        Scalar::Int(i) => { out.push(0x01); out.extend_from_slice(&i.to_be_bytes()); }
        Scalar::Bool(b) => { out.push(0x02); out.push(*b as u8); }
        Scalar::Str(s) => { out.push(0x03); put_bytes(out, s.as_bytes()); }
        Scalar::List(items) => {
            out.push(0x04);
            put_u32(out, items.len() as u32);
            for it in items { put_scalar(out, it); }
        }
        Scalar::Timestamp(t) => { out.push(0x05); out.extend_from_slice(&t.to_be_bytes()); }
    }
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

fn guest_scalar(s: altcanton_contract::Scalar) -> Scalar {
    use altcanton_contract::Scalar as G;
    match s {
        G::Boolean(b) => Scalar::Bool(b),
        G::Num(n) => Scalar::Int(n),
        G::Text(t) => Scalar::Str(t),
        G::Items(xs) => Scalar::List(xs.into_iter().map(guest_leaf_scalar).collect()),
        G::Timestamp(t) => Scalar::Timestamp(t),
    }
}

fn guest_leaf_scalar(s: altcanton_contract::ScalarLeaf) -> Scalar {
    use altcanton_contract::ScalarLeaf as G;
    match s {
        G::Boolean(b) => Scalar::Bool(b),
        G::Num(n) => Scalar::Int(n),
        G::Text(t) => Scalar::Str(t),
        G::Timestamp(t) => Scalar::Timestamp(t),
    }
}

#[cfg(test)]
mod canon_tests {
    use super::*;
    use crate::fm;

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
        let ts = canonical_bytes(&fm!{"x" => Scalar::Timestamp(1)});
        let int = canonical_bytes(&fm!{"x" => 1i64});
        assert_ne!(ts, int);
        assert_eq!(ts.len(), int.len(), "they differ by the tag byte, not by length");
    }

    /// Every kind gets its own tag. A pair sharing one would let two distinct payloads
    /// mint the same contract id, and no other test compares the tags to each other.
    #[test]
    fn every_scalar_kind_has_its_own_tag() {
        let kinds = [
            Scalar::Int(0), Scalar::Bool(false), Scalar::Str(String::new()),
            Scalar::List(Vec::new()), Scalar::Timestamp(0),
        ];
        let tags: Vec<u8> = kinds.iter().map(|s| {
            let mut out = Vec::new();
            put_scalar(&mut out, s);
            out[0]
        }).collect();
        let mut sorted = tags.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), kinds.len(), "two kinds share a tag: {tags:?}");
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
            ("b".to_string(), Scalar::Bool(true)),
            ("n".to_string(), Scalar::Int(-7)),
            ("t".to_string(), Scalar::Str("x".into())),
            ("ts".to_string(), Scalar::Timestamp(99)),
            ("xs".to_string(), Scalar::List(vec![
                Scalar::Bool(false), Scalar::Int(1), Scalar::Str("y".into()), Scalar::Timestamp(2),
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
