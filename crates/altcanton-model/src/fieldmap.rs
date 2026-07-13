use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Debug)]
pub enum Scalar { Int(i64), Bool(bool), Str(String), List(Vec<Scalar>) }

#[derive(Clone, PartialEq, Debug)]
pub struct FieldMap(pub BTreeMap<String, Scalar>);

#[derive(Clone, PartialEq, Debug)]
pub enum LoweringError { Float(String), OversizedInt(String) }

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
}
