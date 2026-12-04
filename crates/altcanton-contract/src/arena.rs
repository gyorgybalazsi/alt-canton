//! A [`Value`] as the flat list of nodes the WIT carries, for `guest!`'s bridge.
//!
//! WIT has no recursive types, so a value crosses as an arena: the root at index 0, and every
//! compound node naming its children by index, each after its parent (the nested payload values
//! design, V5). The host's `altcanton_model::arena` checks what a guest sends; this side reads
//! what the host sends back and holds it to the same shape rules, because a check costs a few
//! instructions and a malformed arena would otherwise panic inside a guest.

use crate::payload::Value;
use crate::prelude::*;

/// One arena node, kind for kind with the WIT's `node`. A compound node's `u32`s are indices.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Unit,
    Bool(bool),
    Int64(i64),
    Numeric { mantissa: i128, scale: u8 },
    Text(String),
    Timestamp(i64),
    Date(i32),
    Party(String),
    ContractId(String),
    List(Vec<u32>),
    Optional(Option<u32>),
    TextMap(Vec<(String, u32)>),
    GenMap(Vec<(u32, u32)>),
    Record(Vec<(String, u32)>),
    Variant(String, u32),
    Enum(String),
}

/// The WIT's numeric carries a mantissa as two halves, because WIT has no 128-bit integer.
pub fn split_mantissa(m: i128) -> (i64, u64) { ((m >> 64) as i64, m as u64) }
/// The inverse of [`split_mantissa`].
pub fn join_mantissa(hi: i64, lo: u64) -> i128 { ((hi as i128) << 64) | lo as i128 }

/// A value as an arena, the root at index 0 and every child after its parent.
pub fn to_arena(v: &Value) -> Vec<Node> {
    let mut out = Vec::new();
    push(&mut out, v);
    out
}

/// A payload's fields as an arena whose root is a record.
pub fn fields_to_arena(fields: &BTreeMap<String, Value>) -> Vec<Node> {
    let mut out = vec![Node::Unit];
    let es = fields.iter().map(|(k, v)| (k.clone(), push(&mut out, v))).collect();
    out[0] = Node::Record(es);
    out
}

fn push(out: &mut Vec<Node>, v: &Value) -> u32 {
    let at = out.len();
    out.push(Node::Unit);
    let n = match v {
        Value::Unit => Node::Unit,
        Value::Bool(b) => Node::Bool(*b),
        Value::Int64(x) => Node::Int64(*x),
        Value::Numeric { mantissa, scale } => Node::Numeric { mantissa: *mantissa, scale: *scale },
        Value::Text(s) => Node::Text(s.clone()),
        Value::Timestamp(t) => Node::Timestamp(*t),
        Value::Date(d) => Node::Date(*d),
        Value::Party(s) => Node::Party(s.clone()),
        Value::ContractId(s) => Node::ContractId(s.clone()),
        Value::Enum(s) => Node::Enum(s.clone()),
        Value::List(xs) => Node::List(xs.iter().map(|x| push(out, x)).collect()),
        Value::Optional(x) => Node::Optional(x.as_deref().map(|x| push(out, x))),
        Value::Variant(c, x) => Node::Variant(c.clone(), push(out, x)),
        Value::TextMap(m) => Node::TextMap(m.iter().map(|(k, x)| (k.clone(), push(out, x))).collect()),
        Value::Record(m) => Node::Record(m.iter().map(|(k, x)| (k.clone(), push(out, x))).collect()),
        Value::GenMap(es) => Node::GenMap(es.iter().map(|(k, x)| (push(out, k), push(out, x))).collect()),
    };
    out[at] = n;
    at as u32
}

fn children(n: &Node) -> Vec<u32> {
    match n {
        Node::List(cs) => cs.clone(),
        Node::Optional(c) => c.iter().copied().collect(),
        Node::TextMap(es) | Node::Record(es) => es.iter().map(|(_, c)| *c).collect(),
        Node::GenMap(es) => es.iter().flat_map(|(k, v)| [*k, *v]).collect(),
        Node::Variant(_, c) => vec![*c],
        _ => Vec::new(),
    }
}

/// The value an arena encodes. Refuses an empty arena, a child not after its parent, a child
/// past the end, a node named twice or never, and a record or text map naming one key twice.
/// Builds without recursion, from the last node to the first.
pub fn from_arena(nodes: Vec<Node>) -> Result<Value, String> {
    if nodes.is_empty() {
        return Err("a value arena holds no root node".into());
    }
    let mut named = vec![false; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        for c in children(n) {
            let ci = c as usize;
            if ci <= i || ci >= nodes.len() || named[ci] {
                return Err(format!("arena node {i} names node {c}, which is not a fresh later node"));
            }
            named[ci] = true;
        }
    }
    if let Some(i) = named.iter().skip(1).position(|n| !n) {
        return Err(format!("arena node {} is named by no node", i + 1));
    }
    let mut built: Vec<Option<Value>> = (0..nodes.len()).map(|_| None).collect();
    fn take(b: &mut [Option<Value>], c: u32) -> Value {
        b[c as usize].take().expect("named once, built before")
    }
    fn keyed(b: &mut [Option<Value>], es: Vec<(String, u32)>) -> Result<BTreeMap<String, Value>, String> {
        let mut m = BTreeMap::new();
        for (k, c) in es {
            let v = take(b, c);
            if m.insert(k, v).is_some() {
                return Err("a record or text map names one key twice".into());
            }
        }
        Ok(m)
    }
    for (i, n) in nodes.into_iter().enumerate().rev() {
        let v = match n {
            Node::Unit => Value::Unit,
            Node::Bool(b) => Value::Bool(b),
            Node::Int64(x) => Value::Int64(x),
            Node::Numeric { mantissa, scale } => Value::Numeric { mantissa, scale },
            Node::Text(s) => Value::Text(s),
            Node::Timestamp(t) => Value::Timestamp(t),
            Node::Date(d) => Value::Date(d),
            Node::Party(s) => Value::Party(s),
            Node::ContractId(s) => Value::ContractId(s),
            Node::Enum(s) => Value::Enum(s),
            Node::List(cs) => Value::List(cs.into_iter().map(|c| take(&mut built, c)).collect()),
            Node::Optional(c) => Value::Optional(c.map(|c| Box::new(take(&mut built, c)))),
            Node::Variant(name, c) => Value::Variant(name, Box::new(take(&mut built, c))),
            Node::TextMap(es) => Value::TextMap(keyed(&mut built, es)?),
            Node::Record(es) => Value::Record(keyed(&mut built, es)?),
            Node::GenMap(es) => Value::GenMap(
                es.into_iter().map(|(k, v)| (take(&mut built, k), take(&mut built, v))).collect()),
        };
        built[i] = Some(v);
    }
    Ok(built[0].take().expect("the root is built last"))
}

/// A payload's fields from an arena whose root must be a record.
pub fn fields_from_arena(nodes: Vec<Node>) -> Result<BTreeMap<String, Value>, String> {
    match from_arena(nodes)? {
        Value::Record(m) => Ok(m),
        other => Err(format!("a payload's root must be a record, found {}", other.kind())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nested_value_crosses_and_comes_back() {
        let v = Value::Record([
            ("l".to_string(), Value::List(vec![Value::List(vec![Value::Int64(1)]), Value::Unit])),
            ("o".to_string(), Value::Optional(Some(Box::new(Value::Optional(None))))),
            ("g".to_string(), Value::GenMap(vec![(Value::Int64(2), Value::Unit), (Value::Int64(1), Value::Unit)])),
            ("v".to_string(), Value::Variant("K".into(), Box::new(Value::Numeric { mantissa: -5, scale: 1 }))),
        ].into());
        assert_eq!(from_arena(to_arena(&v)).unwrap(), v);
    }

    #[test]
    fn a_mantissa_splits_and_joins_at_every_sign() {
        for m in [0i128, 1, -1, i64::MAX as i128 + 1, -(10i128.pow(38) - 1), 10i128.pow(38) - 1] {
            let (hi, lo) = split_mantissa(m);
            assert_eq!(join_mantissa(hi, lo), m);
        }
    }

    #[test]
    fn a_malformed_arena_is_refused() {
        assert!(from_arena(vec![]).is_err());
        assert!(from_arena(vec![Node::List(vec![0])]).is_err());
        assert!(from_arena(vec![Node::List(vec![1, 1]), Node::Unit]).is_err());
        assert!(from_arena(vec![Node::List(vec![1]), Node::Unit, Node::Unit]).is_err());
        assert!(from_arena(vec![Node::Record(vec![("a".into(), 1), ("a".into(), 2)]), Node::Unit, Node::Unit]).is_err());
    }
}
