//! A value as a flat list of nodes, for the two boundaries that cannot carry a recursive type.
//!
//! WIT has no recursive types, and prost refuses a message nested deeper than 100 levels, so a
//! component's values and a client's command arguments both cross as an arena: a list of
//! nodes, the root at index 0, where a compound node names its children by index (the nested
//! payload values design, V5). `altcanton-execution::wire` and `altcanton-proto::codec` each map
//! their own node type onto [`Node`] one to one, so the checks below are written once.
//!
//! **An arena is untrusted input.** [`from_arena`] refuses a child index that is not greater than
//! its parent's, which rules out a cycle; a node named twice, which rules out sharing; a node
//! never named, which rules out an orphan; and a node deeper than [`MAX_DEPTH`]. It builds the
//! value without recursion, so a hostile arena cannot exhaust the host's stack before the depth
//! check runs. The value it returns has **not** been through [`crate::value::validate`]: the
//! caller runs that, because a payload's root is a field map and a choice result's is a value.

use crate::value::{Numeric, Value, ValueError, MAX_CANONICAL_BYTES, MAX_DEPTH, MAX_NODES};
use std::collections::BTreeMap;

/// One arena node. A compound node's `u32`s are indices into the same arena.
#[derive(Clone, PartialEq, Eq, Debug)]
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

/// Why an arena is refused, before its value is built.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ArenaError {
    /// No nodes at all: the root is missing.
    Empty,
    /// Node `parent` names `child`, which is not after it. Rules out a cycle.
    ChildNotAfterParent { parent: u32, child: u32 },
    /// Node `parent` names `child`, past the arena's end.
    ChildOutOfRange { parent: u32, child: u32 },
    /// Node `child` is named twice: a shared node.
    NamedTwice(u32),
    /// Node `index`, not the root, is named by no node: an orphan.
    Orphan(u32),
    /// A value rule, which the arena's shape already breaks: too deep, too many nodes, a key
    /// twice, a numeric out of range.
    Value(ValueError),
}

impl std::fmt::Display for ArenaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArenaError::Empty => write!(f, "a value arena holds no root node"),
            ArenaError::ChildNotAfterParent { parent, child } => write!(
                f, "arena node {parent} names node {child}, which is not after it"),
            ArenaError::ChildOutOfRange { parent, child } => write!(
                f, "arena node {parent} names node {child}, past the arena's end"),
            ArenaError::NamedTwice(c) => write!(f, "arena node {c} is named twice"),
            ArenaError::Orphan(i) => write!(f, "arena node {i} is named by no node"),
            ArenaError::Value(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ArenaError {}

impl From<ValueError> for ArenaError {
    fn from(e: ValueError) -> Self { ArenaError::Value(e) }
}

/// A node's own share of the canonical encoding, without its tag or its children's: what
/// `value::validate` adds for it.
fn own_size(n: &Node) -> usize {
    match n {
        Node::Unit => 0,
        Node::Bool(_) => 1,
        Node::Int64(_) | Node::Timestamp(_) => 8,
        Node::Date(_) => 4,
        Node::Numeric { .. } => 17,
        Node::Text(s) | Node::Party(s) | Node::ContractId(s) | Node::Enum(s) => 4 + s.len(),
        Node::List(_) | Node::GenMap(_) => 4,
        Node::Optional(_) => 1,
        Node::TextMap(es) | Node::Record(es) => {
            4usize.saturating_add(es.iter().fold(0usize, |a, (k, _)| a.saturating_add(4 + k.len())))
        }
        Node::Variant(c, _) => 4 + c.len(),
    }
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

/// The value an arena encodes, with the shape checks the module comment lists.
///
/// The root sits at depth 0 and its children at 1, as a payload's fields do under
/// [`crate::value::validate`]; a choice result's root is a value at depth 1, and
/// [`crate::value::validate_value`] then holds it to the same limit.
pub fn from_arena(nodes: Vec<Node>) -> Result<Value, ArenaError> {
    if nodes.is_empty() {
        return Err(ArenaError::Empty);
    }
    if nodes.len() > MAX_NODES + 1 {
        return Err(ValueError::TooManyNodes.into());
    }
    // One forward pass: every child after its parent, in range, named once, and no deeper
    // than the limit. A parent's depth is known before its children's, because it comes first.
    let mut named = vec![false; nodes.len()];
    let mut depth = vec![0usize; nodes.len()];
    // The canonical size, counted as `value::validate` counts it, less the root's tag, which a
    // payload's root record does not write. Counted here, a value over the 1 MiB rule is
    // refused before anything is built: building a gen map encodes its keys, so an oversized
    // text under many gen maps would cost its size at every level first.
    let mut size = 0usize;
    for (i, n) in nodes.iter().enumerate() {
        size = size.saturating_add(usize::from(i > 0) + own_size(n));
        if size > MAX_CANONICAL_BYTES {
            return Err(ValueError::TooLarge.into());
        }
        let parent = i as u32;
        for c in children(n) {
            if c <= parent {
                return Err(ArenaError::ChildNotAfterParent { parent, child: c });
            }
            let ci = c as usize;
            if ci >= nodes.len() {
                return Err(ArenaError::ChildOutOfRange { parent, child: c });
            }
            if named[ci] {
                return Err(ArenaError::NamedTwice(c));
            }
            named[ci] = true;
            depth[ci] = depth[i] + 1;
            if depth[ci] > MAX_DEPTH {
                return Err(ValueError::TooDeep.into());
            }
        }
    }
    if let Some(i) = named.iter().skip(1).position(|n| !n) {
        return Err(ArenaError::Orphan(i as u32 + 1));
    }
    // One backward pass builds each value after all of its children, so no recursion. Each
    // slot is taken exactly once, because each node is named exactly once.
    let mut built: Vec<Option<Value>> = (0..nodes.len()).map(|_| None).collect();
    let take = |b: &mut Vec<Option<Value>>, c: u32| b[c as usize].take().expect("named once, built before");
    for (i, n) in nodes.into_iter().enumerate().rev() {
        let v = match n {
            Node::Unit => Value::Unit,
            Node::Bool(b) => Value::Bool(b),
            Node::Int64(x) => Value::Int64(x),
            Node::Numeric { mantissa, scale } => Value::Numeric(Numeric::new(mantissa, scale)?),
            Node::Text(s) => Value::Text(s),
            Node::Timestamp(t) => Value::Timestamp(t),
            Node::Date(d) => Value::Date(d),
            Node::Party(s) => Value::Party(s),
            Node::ContractId(s) => Value::ContractId(s),
            Node::Enum(s) => Value::Enum(s),
            Node::List(cs) => Value::List(cs.into_iter().map(|c| take(&mut built, c)).collect()),
            Node::Optional(c) => Value::Optional(c.map(|c| Box::new(take(&mut built, c)))),
            Node::Variant(name, c) => Value::Variant(name, Box::new(take(&mut built, c))),
            Node::TextMap(es) => Value::TextMap(keyed(es, &mut built, "text map")?),
            Node::Record(es) => Value::Record(keyed(es, &mut built, "record")?),
            Node::GenMap(es) => {
                let entries = es.into_iter()
                    .map(|(k, v)| (take(&mut built, k), take(&mut built, v)))
                    .collect();
                Value::gen_map_of_canonical(entries)?
            }
        };
        built[i] = Some(v);
    }
    Ok(built[0].take().expect("the root is built last"))
}

/// A record's or a text map's entries, refusing a key twice. Order on the arena carries no
/// meaning: the map sorts them.
fn keyed(
    es: Vec<(String, u32)>, built: &mut [Option<Value>], kind: &'static str,
) -> Result<BTreeMap<String, Value>, ValueError> {
    let mut m = BTreeMap::new();
    for (k, c) in es {
        let v = built[c as usize].take().expect("named once, built before");
        if m.insert(k, v).is_some() {
            return Err(ValueError::Duplicate(kind));
        }
    }
    Ok(m)
}

/// A value as an arena, the root at index 0 and every child after its parent.
///
/// Recursive, so it is for values the host already holds, which every entry point has held to
/// [`MAX_DEPTH`].
pub fn to_arena(v: &Value) -> Vec<Node> {
    let mut out = Vec::new();
    push(&mut out, v);
    out
}

/// The fields of a payload as an arena whose root is a record.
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
        Value::Numeric(n) => Node::Numeric { mantissa: n.mantissa(), scale: n.scale() },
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

/// A payload's fields from an arena: the root must be a record.
pub fn fields_from_arena(nodes: Vec<Node>) -> Result<BTreeMap<String, Value>, String> {
    match from_arena(nodes).map_err(|e| e.to_string())? {
        Value::Record(m) => Ok(m),
        other => Err(format!("a payload's root must be a record, found {}", kind(&other))),
    }
}

/// A value's kind, for an error message.
pub fn kind(v: &Value) -> &'static str {
    match v {
        Value::Unit => "unit", Value::Bool(_) => "bool", Value::Int64(_) => "int64",
        Value::Numeric(_) => "numeric", Value::Text(_) => "text", Value::Timestamp(_) => "timestamp",
        Value::Date(_) => "date", Value::Party(_) => "party", Value::ContractId(_) => "contract id",
        Value::List(_) => "list", Value::Optional(_) => "optional", Value::TextMap(_) => "text map",
        Value::GenMap(_) => "gen map", Value::Record(_) => "record", Value::Variant(..) => "variant",
        Value::Enum(_) => "enum",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(pairs: &[(&str, Value)]) -> Value {
        Value::Record(pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    }

    /// Every kind, nested, out and back.
    #[test]
    fn every_kind_crosses_an_arena_and_back_unchanged() {
        let v = rec(&[
            ("u", Value::Unit), ("b", Value::Bool(true)), ("f", Value::Bool(false)), ("i", Value::Int64(-7)),
            ("n", Value::Numeric(Numeric::new(-12345, 2).unwrap())),
            ("t", Value::Text("x".into())), ("ts", Value::Timestamp(1_700_000_000_000_000)),
            ("d", Value::Date(19_000)), ("p", Value::Party("alice".into())),
            ("c", Value::ContractId("00ab".into())),
            ("l", Value::List(vec![Value::List(vec![Value::Int64(1)]), Value::List(vec![])])),
            ("o", Value::Optional(Some(Box::new(Value::Optional(None))))),
            ("tm", Value::TextMap([("k".to_string(), Value::Unit)].into())),
            ("gm", Value::gen_map(vec![
                (Value::Int64(2), Value::Text("two".into())),
                (Value::Int64(1), Value::Text("one".into())),
            ]).unwrap()),
            ("r", rec(&[("inner", Value::Enum("Red".into()))])),
            ("v", Value::Variant("Some_".into(), Box::new(Value::Int64(3)))),
        ]);
        let arena = to_arena(&v);
        assert!(arena.len() > 20);
        assert_eq!(from_arena(arena).unwrap(), v);
    }

    #[test]
    fn an_empty_arena_is_refused() {
        assert_eq!(from_arena(vec![]), Err(ArenaError::Empty));
    }

    /// A node naming itself is the smallest cycle, and a node naming an earlier one the next.
    /// Both are refused by the after-the-parent rule; nothing else checks it.
    #[test]
    fn a_cycle_is_refused() {
        assert_eq!(
            from_arena(vec![Node::List(vec![0])]),
            Err(ArenaError::ChildNotAfterParent { parent: 0, child: 0 }),
        );
        assert_eq!(
            from_arena(vec![Node::List(vec![1]), Node::Optional(Some(0))]),
            Err(ArenaError::ChildNotAfterParent { parent: 1, child: 0 }),
        );
    }

    /// Two parents naming one child would share it. Refused at the second name.
    #[test]
    fn a_shared_node_is_refused() {
        let arena = vec![Node::List(vec![1, 2]), Node::Optional(Some(2)), Node::Unit];
        assert_eq!(from_arena(arena), Err(ArenaError::NamedTwice(2)));
    }

    /// One parent naming one child twice is the same fault, inside one node.
    #[test]
    fn a_child_named_twice_by_one_parent_is_refused() {
        let arena = vec![Node::List(vec![1, 1]), Node::Unit];
        assert_eq!(from_arena(arena), Err(ArenaError::NamedTwice(1)));
    }

    #[test]
    fn an_orphan_is_refused() {
        let arena = vec![Node::List(vec![1]), Node::Unit, Node::Unit];
        assert_eq!(from_arena(arena), Err(ArenaError::Orphan(2)));
    }

    #[test]
    fn a_child_past_the_end_is_refused() {
        assert_eq!(
            from_arena(vec![Node::List(vec![5])]),
            Err(ArenaError::ChildOutOfRange { parent: 0, child: 5 }),
        );
    }

    /// A chain of optionals `depth` deep under the root.
    fn chain(depth: usize) -> Vec<Node> {
        let mut nodes: Vec<Node> = (0..depth).map(|i| Node::Optional(Some(i as u32 + 1))).collect();
        nodes.push(Node::Unit);
        nodes
    }

    /// The boundary: a leaf at depth exactly `MAX_DEPTH` is accepted, one deeper is not. A
    /// `>` flipped to `>=` reddens the first assertion.
    #[test]
    fn the_depth_limit_holds_at_its_boundary() {
        assert!(from_arena(chain(MAX_DEPTH)).is_ok());
        assert_eq!(from_arena(chain(MAX_DEPTH + 1)), Err(ArenaError::Value(ValueError::TooDeep)));
    }

    /// A chain far past the limit is refused by the forward pass, before any value is built,
    /// so a hostile arena cannot overflow the stack while building or dropping it.
    #[test]
    fn a_very_deep_arena_is_refused_without_building_it() {
        assert_eq!(from_arena(chain(90_000)), Err(ArenaError::Value(ValueError::TooDeep)));
    }

    /// `levels` gen maps, each the one key of the one before, around a text of `len` bytes,
    /// each map's value a unit. The shape the review of N4+N5 built: before the size was
    /// counted in the forward pass, a 10 MB text under 99 maps took 15.7 s to build.
    fn gen_map_chain(levels: u32, len: usize) -> Vec<Node> {
        let mut nodes: Vec<Node> = (0..levels).map(|i| Node::GenMap(vec![(i + 1, levels + 1 + i)])).collect();
        nodes.push(Node::Text("x".repeat(len)));
        nodes.extend((0..levels).map(|_| Node::Unit));
        nodes
    }

    #[test]
    fn an_oversized_value_is_refused_before_it_is_built() {
        let t = std::time::Instant::now();
        assert_eq!(from_arena(gen_map_chain(99, 2 << 20)), Err(ArenaError::Value(ValueError::TooLarge)));
        // Counting is linear in the arena; building it took seconds.
        assert!(t.elapsed() < std::time::Duration::from_secs(1), "{:?}", t.elapsed());
    }

    /// The forward count is a lower bound on `validate`'s, never above it: a value at the limit
    /// passes the count, and `validate_value` decides it.
    #[test]
    fn the_forward_count_never_refuses_what_validate_accepts() {
        // A text's node writes a tag, a length and the bytes; the root record its count, and
        // the key's length and name. `validate_value` also counts the root's tag.
        let fill = MAX_CANONICAL_BYTES - 1 - 4 - (4 + 1) - (1 + 4);
        let arena = vec![Node::Record(vec![("a".into(), 1)]), Node::Text("x".repeat(fill))];
        let v = from_arena(arena.clone()).expect("at the limit");
        assert_eq!(crate::value::validate_value(&v), Ok(()));
        let mut over = arena;
        over[1] = Node::Text("x".repeat(fill + 1));
        let v = from_arena(over).expect("the forward count leaves the root's tag to validate");
        assert_eq!(crate::value::validate_value(&v), Err(ValueError::TooLarge));
    }

    /// Gen maps nested as keys come out canonical, exactly as `Value::gen_map` builds them, so
    /// the arena's faster key encoding changes no hash.
    #[test]
    fn nested_gen_map_keys_are_built_as_gen_map_builds_them() {
        // An outer map with two keys, each a gen map whose own keys arrive out of order.
        let arena = vec![
            Node::GenMap(vec![(1, 2), (7, 8)]),
            Node::GenMap(vec![(3, 4), (5, 6)]),
            Node::Unit,
            Node::Int64(9), Node::Bool(false), Node::Int64(1), Node::Bool(true),
            Node::GenMap(vec![(9, 10)]),
            Node::Unit,
            Node::Text("k".into()), Node::Unit,
        ];
        let inner = |es| Value::gen_map(es).unwrap();
        let want = Value::gen_map(vec![
            (inner(vec![(Value::Int64(9), Value::Bool(false)), (Value::Int64(1), Value::Bool(true))]), Value::Unit),
            (inner(vec![(Value::Text("k".into()), Value::Unit)]), Value::Unit),
        ]).unwrap();
        let got = from_arena(arena).unwrap();
        assert_eq!(got, want);
        assert_eq!(crate::value::encode(&got), crate::value::encode(&want));
    }

    #[test]
    fn a_record_key_twice_is_refused() {
        let arena = vec![
            Node::Record(vec![("a".into(), 1), ("a".into(), 2)]), Node::Unit, Node::Unit,
        ];
        assert_eq!(from_arena(arena), Err(ArenaError::Value(ValueError::Duplicate("record"))));
    }

    #[test]
    fn a_gen_map_key_twice_is_refused() {
        let arena = vec![
            Node::GenMap(vec![(1, 2), (3, 4)]),
            Node::Int64(1), Node::Unit, Node::Int64(1), Node::Unit,
        ];
        assert_eq!(from_arena(arena), Err(ArenaError::Value(ValueError::Duplicate("gen map"))));
    }

    /// A guest sends a gen map in its own key order; the host sorts it into canonical order.
    #[test]
    fn a_gen_map_in_any_order_arrives_sorted() {
        let arena = vec![
            Node::GenMap(vec![(1, 2), (3, 4)]),
            Node::Int64(9), Node::Unit, Node::Int64(1), Node::Unit,
        ];
        let want = Value::gen_map(vec![(Value::Int64(1), Value::Unit), (Value::Int64(9), Value::Unit)]).unwrap();
        assert_eq!(from_arena(arena).unwrap(), want);
    }

    #[test]
    fn a_numeric_out_of_range_is_refused() {
        let arena = vec![Node::Numeric { mantissa: 1, scale: 38 }];
        assert_eq!(from_arena(arena), Err(ArenaError::Value(ValueError::NumericScale(38))));
    }

    #[test]
    fn a_payload_root_must_be_a_record() {
        let err = fields_from_arena(vec![Node::Int64(1)]).unwrap_err();
        assert!(err.contains("root must be a record"), "{err}");
        let fields: BTreeMap<String, Value> = [("x".to_string(), Value::Int64(1))].into();
        assert_eq!(fields_from_arena(fields_to_arena(&fields)).unwrap(), fields);
    }
}
