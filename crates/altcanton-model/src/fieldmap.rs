use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Debug)]
pub enum Scalar { Int(i64), Bool(bool), Str(String), List(Vec<Scalar>) }

#[derive(Clone, PartialEq, Debug)]
pub struct FieldMap(pub BTreeMap<String, Scalar>);

#[derive(Clone, PartialEq, Debug)]
pub enum LoweringError { Float(String), OversizedInt(String) }

impl std::fmt::Display for LoweringError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoweringError::Float(path) => {
                write!(f, "payload field `{path}` is a float; payloads carry only integers")
            }
            LoweringError::OversizedInt(path) => {
                write!(f, "payload field `{path}` does not fit in an i64")
            }
        }
    }
}

impl std::error::Error for LoweringError {}

/// Lower a payload JSON value to a sorted field map (§3.1). Records nest via
/// dotted paths; scalar arrays are a single `List` leaf; arrays of non-scalars
/// use indexed paths (`items.0.sku`). Floats and out-of-`i64`-range integers are
/// rejected (the payload number rule).
pub fn lower(v: &Value) -> Result<FieldMap, LoweringError> {
    let mut out = BTreeMap::new();
    flatten("", v, &mut out)?;
    Ok(FieldMap(out))
}

fn join(prefix: &str, seg: &str) -> String {
    if prefix.is_empty() { seg.to_string() } else { format!("{prefix}.{seg}") }
}

fn is_scalar(v: &Value) -> bool {
    matches!(v, Value::Bool(_) | Value::Number(_) | Value::String(_))
}

fn scalar_of(path: &str, v: &Value) -> Result<Scalar, LoweringError> {
    match v {
        Value::Bool(b) => Ok(Scalar::Bool(*b)),
        Value::String(s) => Ok(Scalar::Str(s.clone())),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() { Ok(Scalar::Int(i)) }
            else if n.is_f64() { Err(LoweringError::Float(path.to_string())) }
            else { Err(LoweringError::OversizedInt(path.to_string())) } // u64 > i64::MAX
        }
        _ => unreachable!("scalar_of called on non-scalar"),
    }
}

fn flatten(prefix: &str, v: &Value, out: &mut BTreeMap<String, Scalar>) -> Result<(), LoweringError> {
    match v {
        Value::Null => Ok(()), // Optional::None -> no leaf
        Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            out.insert(prefix.to_string(), scalar_of(prefix, v)?);
            Ok(())
        }
        Value::Array(items) => {
            if items.iter().all(is_scalar) {
                let mut list = Vec::with_capacity(items.len());
                for (i, it) in items.iter().enumerate() {
                    list.push(scalar_of(&format!("{prefix}.{i}"), it)?);
                }
                out.insert(prefix.to_string(), Scalar::List(list));
            } else {
                for (i, it) in items.iter().enumerate() {
                    flatten(&join(prefix, &i.to_string()), it, out)?;
                }
            }
            Ok(())
        }
        Value::Object(map) => {
            for (k, val) in map {
                flatten(&join(prefix, k), val, out)?;
            }
            Ok(())
        }
    }
}

/// Invert `lower` (§3.2). All-digit path segments denote array indices; every
/// other segment a record field. Scalar `List` leaves become JSON arrays.
pub fn to_json(fm: &FieldMap) -> Value {
    let mut root = Value::Null;
    for (path, scalar) in &fm.0 {
        let segs: Vec<&str> = path.split('.').collect();
        insert(&mut root, &segs, scalar_to_json(scalar));
    }
    if root.is_null() { Value::Object(serde_json::Map::new()) } else { root }
}

fn scalar_to_json(s: &Scalar) -> Value {
    match s {
        Scalar::Int(i) => Value::from(*i),
        Scalar::Bool(b) => Value::from(*b),
        Scalar::Str(s) => Value::from(s.clone()),
        Scalar::List(items) => Value::Array(items.iter().map(scalar_to_json).collect()),
    }
}

/// Largest array index `to_json` will rebuild. `lower` only ever emits indices
/// below the array's real length, so any payload this code produced stays well
/// under it. The bound matters for field maps that arrive from elsewhere: a
/// dotted key is just a string, and rebuilding `{"9999999999": 1}` as an array
/// would allocate ten billion nulls. Allocation failure aborts the process
/// without unwinding, so no error path can catch it — the bound is the defence.
const MAX_ARRAY_INDEX: usize = 65_535;

fn as_index(seg: &str) -> Option<usize> {
    if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) { return None; }
    seg.parse().ok().filter(|i| *i <= MAX_ARRAY_INDEX)
}

fn insert(node: &mut Value, segs: &[&str], leaf: Value) {
    let seg = segs[0];
    let last = segs.len() == 1;
    if let Some(idx) = as_index(seg) {
        if !node.is_array() { *node = Value::Array(Vec::new()); }
        let arr = node.as_array_mut().unwrap();
        while arr.len() <= idx { arr.push(Value::Null); }
        if last { arr[idx] = leaf; } else { insert(&mut arr[idx], &segs[1..], leaf); }
    } else {
        if !node.is_object() { *node = Value::Object(serde_json::Map::new()); }
        let obj = node.as_object_mut().unwrap();
        if last { obj.insert(seg.to_string(), leaf); }
        else { insert(obj.entry(seg.to_string()).or_insert(Value::Null), &segs[1..], leaf); }
    }
}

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
    }
}

#[cfg(test)]
mod lower_tests {
    use super::*;
    use serde_json::json;

    fn s(k: &str) -> String { k.to_string() }

    #[test]
    fn flat_scalars() {
        let fm = lower(&json!({"owner": "alice", "n": 3, "ok": true})).unwrap();
        assert_eq!(fm.0.get("owner"), Some(&Scalar::Str(s("alice"))));
        assert_eq!(fm.0.get("n"), Some(&Scalar::Int(3)));
        assert_eq!(fm.0.get("ok"), Some(&Scalar::Bool(true)));
    }

    #[test]
    fn nested_records_use_dotted_paths() {
        let fm = lower(&json!({"meta": {"ref": "x"}})).unwrap();
        assert_eq!(fm.0.get("meta.ref"), Some(&Scalar::Str(s("x"))));
    }

    #[test]
    fn scalar_array_is_one_list_leaf() {
        let fm = lower(&json!({"tags": ["a", "b"]})).unwrap();
        assert_eq!(fm.0.get("tags"), Some(&Scalar::List(vec![Scalar::Str(s("a")), Scalar::Str(s("b"))])));
    }

    #[test]
    fn record_array_uses_indexed_paths() {
        let fm = lower(&json!({"items": [{"sku": "p"}, {"sku": "q"}]})).unwrap();
        assert_eq!(fm.0.get("items.0.sku"), Some(&Scalar::Str(s("p"))));
        assert_eq!(fm.0.get("items.1.sku"), Some(&Scalar::Str(s("q"))));
    }

    #[test]
    fn null_is_omitted() {
        let fm = lower(&json!({"a": 1, "b": null})).unwrap();
        assert!(fm.0.contains_key("a"));
        assert!(!fm.0.contains_key("b"));
    }

    #[test]
    fn float_is_rejected_with_path() {
        assert_eq!(lower(&json!({"amount": 1.5})), Err(LoweringError::Float("amount".into())));
    }

    #[test]
    fn oversized_uint_is_rejected() {
        let big = json!({"x": u64::MAX});
        assert_eq!(lower(&big), Err(LoweringError::OversizedInt("x".into())));
    }

    // Callers propagate this with `?` into a boxed error, so it has to be a real
    // error and its message has to name the offending field.
    #[test]
    fn lowering_error_reports_the_field_and_boxes_as_an_error() {
        let err = lower(&json!({"price": 1.5})).unwrap_err();
        assert!(err.to_string().contains("price"), "message was: {err}");
        let boxed: Box<dyn std::error::Error + Send + Sync> = Box::new(err);
        assert!(boxed.to_string().contains("float"));
    }
}

#[cfg(test)]
mod invert_tests {
    use super::*;
    use serde_json::json;

    fn roundtrip(v: serde_json::Value) {
        let fm = lower(&v).unwrap();
        assert_eq!(to_json(&fm), v, "round-trip mismatch");
    }

    #[test] fn rt_flat() { roundtrip(json!({"owner": "alice", "n": 3, "ok": true})); }
    #[test] fn rt_nested() { roundtrip(json!({"meta": {"ref": "x", "deep": {"y": 2}}})); }
    #[test] fn rt_scalar_array() { roundtrip(json!({"tags": ["a", "b"]})); }
    #[test] fn rt_record_array() { roundtrip(json!({"items": [{"sku": "p"}, {"sku": "q"}]})); }
    #[test] fn rt_empty_scalar_array() { roundtrip(json!({"tags": []})); }
    #[test] fn rt_mixed() { roundtrip(json!({"a": 1, "b": {"c": ["x", "y"]}, "d": [{"e": 2}]})); }

    #[test]
    fn to_json_falls_back_to_object_key_on_oversized_numeric_segment() {
        let fm = FieldMap(BTreeMap::from([("99999999999999999999999999999999".to_string(), Scalar::Int(1))]));
        assert_eq!(to_json(&fm), json!({"99999999999999999999999999999999": 1}));
    }

    // A field map can arrive from outside this process, where a dotted key is
    // just a string. Rebuilding a huge numeric segment as an array would try to
    // allocate that many nulls, and allocation failure aborts without unwinding,
    // so nothing could catch it. Anything past the bound is an object key.
    #[test]
    fn to_json_does_not_build_a_huge_array_from_a_large_numeric_segment() {
        let fm = FieldMap(BTreeMap::from([("9999999999".to_string(), Scalar::Int(1))]));
        assert_eq!(to_json(&fm), json!({"9999999999": 1}));
    }

    #[test]
    fn to_json_still_builds_arrays_at_ordinary_indices() {
        let fm = FieldMap(BTreeMap::from([
            ("items.0.sku".to_string(), Scalar::Str("a".into())),
            ("items.1.sku".to_string(), Scalar::Str("b".into())),
        ]));
        assert_eq!(to_json(&fm), json!({"items": [{"sku": "a"}, {"sku": "b"}]}));
    }
}

#[cfg(test)]
mod canon_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn key_order_is_irrelevant_to_bytes() {
        let a = canonical_bytes(&lower(&json!({"x": 1, "y": 2})).unwrap());
        let b = canonical_bytes(&lower(&json!({"y": 2, "x": 1})).unwrap());
        assert_eq!(a, b);
    }

    #[test]
    fn distinct_values_differ() {
        let a = canonical_bytes(&lower(&json!({"x": 1})).unwrap());
        let b = canonical_bytes(&lower(&json!({"x": 2})).unwrap());
        assert_ne!(a, b);
    }

    #[test]
    fn int_and_string_do_not_alias() {
        let a = canonical_bytes(&lower(&json!({"x": 1})).unwrap());
        let b = canonical_bytes(&lower(&json!({"x": "1"})).unwrap());
        assert_ne!(a, b);
    }

    #[test]
    fn framing_prevents_boundary_collision() {
        // {"a":"b","c":"d"} must not equal {"ab":"","cd":""}-style reshuffles.
        let a = canonical_bytes(&lower(&json!({"a": "bc"})).unwrap());
        let b = canonical_bytes(&lower(&json!({"ab": "c"})).unwrap());
        assert_ne!(a, b);
    }
}
