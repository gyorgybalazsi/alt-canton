//! The boundary between the host's types and the WIT records a component sees.
//!
//! **This is the trust boundary.** A guest builds its own values, so the host checks what
//! arrives. A value crosses as an arena of nodes (the nested payload values design, V5), and
//! `altcanton_model::arena::from_arena` refuses a child that is not after its parent, a node
//! named twice or never, a key twice and a value nested too deep, building the value without
//! recursion. Then a payload gets `check_field_map`: no name a store writes structurally, and
//! everything `altcanton_model::value::validate` checks, which is every name an identifier, the
//! nesting, size and node limits, every timestamp and date one a SurrealDB datetime can hold,
//! and every gen map in canonical order. A choice result gets `validate_value`, the same rules
//! for one value. Everything a component sends crosses through `payload_from_wit` or
//! `value_from_wit`.
//!
//! A client's command does not arrive as an arena from a guest, so it misses that path.
//! [`check_field_map`] applies the same rules to a field map, and `Interpreter`'s command entry
//! points call it before any component runs.

use crate::host::ledger as W;
use altcanton_model::arena::{self, Node};
use altcanton_model::fieldmap::FieldMap;
use altcanton_model::value::{validate_value, Value};
use altcanton_model::{CodeRef, ContractId};

pub fn parse_ref(s: &str) -> ContractId {
    ContractId(s.to_string())
}

/// The model type crossing to the WIT record, for an export call. Named
/// functions rather than `From` impls, because `tests/toolchain.rs` carries its
/// own `bindgen!` and so its own, distinct WIT type.
pub fn to_wit(c: &CodeRef) -> W::CodeRef {
    W::CodeRef { module: c.module.clone(), name: c.name.clone() }
}

/// The WIT record crossing back, for the `create` import.
pub fn from_wit(c: W::CodeRef) -> CodeRef {
    CodeRef { module: c.module, name: c.name }
}

/// What a caller says the target of an exercise is.
///
/// A client command carries the choice's template, from `exercise_args`. A guest's
/// nested exercise carries a whole payload, which names both the template and the
/// choice. Both are claims about a contract the host resolves for itself, which is
/// what makes them worth checking; see [`check_agreement`].
#[derive(Clone, Debug, Default)]
pub struct Claim {
    pub code_ref: Option<CodeRef>,
    pub choice: Option<String>,
}


/// The host resolved one code ref; the caller claimed another. They must match.
///
/// Kept pure so the rule has a unit test rather than only an end-to-end one. A
/// claim of `None` asserts nothing, which is how a caller that never named a
/// template passes through.
///
/// **Do not call this where the host built both sides.** An export receives a payload
/// the host itself assembled from the code ref it is passing as `code`, so comparing
/// the two there compares a value with itself and can never fire.
pub fn check_agreement(
    resolved: &CodeRef, claimed: Option<&CodeRef>,
    called_choice: &str, claimed_choice: Option<&str>,
) -> Result<(), String> {
    if let Some(claimed) = claimed.filter(|c| *c != resolved) {
        return Err(format!(
            "choice {called_choice} belongs to {claimed}, but the target is a {resolved}"
        ));
    }
    if let Some(claimed_choice) = claimed_choice.filter(|c| *c != called_choice) {
        return Err(format!(
            "payload names choice {claimed_choice}, but the exercise called {called_choice}"
        ));
    }
    Ok(())
}

/// The one top-level rule `validate` does not hold: a store writes these on the record
/// the payload lands on. A payload is its own `create_arguments` object, so no name in it
/// reaches a structural field; the list stays as a policy. See `RESERVED_CREATED`.
fn check_reserved(name: &str) -> Result<(), String> {
    if altcanton_store::commit::RESERVED_CREATED.contains(&name) {
        return Err(format!(
            "payload field name `{name}` is reserved for a structural store property"
        ));
    }
    Ok(())
}

/// The rules a payload must meet, over a field map from either side.
///
/// A command's arguments never cross as an arena, so they miss `payload_from_wit`
/// entirely. Without this a client submitting a field named `offset` or `_lock` builds
/// a transaction that only fails at commit, which is the store error the rules exist to
/// prevent. A map cannot hold a duplicate, so that rule has nothing to do here.
pub fn check_field_map(fm: &FieldMap) -> Result<(), String> {
    for name in fm.0.keys() {
        check_reserved(name)?;
    }
    fm.validate().map_err(|e| format!("payload refused: {e}"))
}

fn node_from_wit(n: W::Node) -> Node {
    match n {
        W::Node::Unit => Node::Unit,
        W::Node::Boolean(b) => Node::Bool(b),
        W::Node::Int64(x) => Node::Int64(x),
        W::Node::Numeric(n) => Node::Numeric { mantissa: join_mantissa(n.hi, n.lo), scale: n.scale },
        W::Node::Text(t) => Node::Text(t),
        W::Node::Timestamp(t) => Node::Timestamp(t),
        W::Node::Date(d) => Node::Date(d),
        W::Node::Party(p) => Node::Party(p),
        W::Node::ContractId(c) => Node::ContractId(c),
        W::Node::List(cs) => Node::List(cs),
        W::Node::Optional(c) => Node::Optional(c),
        W::Node::TextMap(es) => Node::TextMap(es),
        W::Node::GenMap(es) => Node::GenMap(es),
        W::Node::Record(es) => Node::Record(es),
        W::Node::Variant((c, x)) => Node::Variant(c, x),
        W::Node::Enum(c) => Node::Enum(c),
    }
}

fn node_to_wit(n: Node) -> W::Node {
    match n {
        Node::Unit => W::Node::Unit,
        Node::Bool(b) => W::Node::Boolean(b),
        Node::Int64(x) => W::Node::Int64(x),
        Node::Numeric { mantissa, scale } => {
            let (hi, lo) = split_mantissa(mantissa);
            W::Node::Numeric(W::Numeric { hi, lo, scale })
        }
        Node::Text(t) => W::Node::Text(t),
        Node::Timestamp(t) => W::Node::Timestamp(t),
        Node::Date(d) => W::Node::Date(d),
        Node::Party(p) => W::Node::Party(p),
        Node::ContractId(c) => W::Node::ContractId(c),
        Node::List(cs) => W::Node::List(cs),
        Node::Optional(c) => W::Node::Optional(c),
        Node::TextMap(es) => W::Node::TextMap(es),
        Node::GenMap(es) => W::Node::GenMap(es),
        Node::Record(es) => W::Node::Record(es),
        Node::Variant(c, x) => W::Node::Variant((c, x)),
        Node::Enum(c) => W::Node::Enum(c),
    }
}

/// The WIT's numeric carries a mantissa as two halves, because WIT has no 128-bit integer:
/// `hi` the upper 64 bits, signed, and `lo` the lower 64.
pub fn split_mantissa(m: i128) -> (i64, u64) { ((m >> 64) as i64, m as u64) }
/// The inverse of [`split_mantissa`].
pub fn join_mantissa(hi: i64, lo: u64) -> i128 { ((hi as i128) << 64) | lo as i128 }

/// A value a guest sent, such as a choice's result, with every rule a payload's value meets.
pub fn value_from_wit(v: W::Value) -> Result<Value, String> {
    let value = arena::from_arena(v.nodes.into_iter().map(node_from_wit).collect())
        .map_err(|e| e.to_string())?;
    validate_value(&value).map_err(|e| format!("value refused: {e}"))?;
    Ok(value)
}

/// A host value crossing out to a guest. Every value has an arena form, so this cannot fail.
pub fn value_to_wit(v: &Value) -> W::Value {
    W::Value { nodes: arena::to_arena(v).into_iter().map(node_to_wit).collect() }
}

/// A guest-supplied payload crossing into the host, with the code ref and choice it
/// names. The caller decides what to compare those against; see [`check_agreement`].
pub fn payload_from_wit(p: W::Payload) -> Result<(CodeRef, Option<String>, FieldMap), String> {
    let fields = arena::fields_from_arena(p.args.nodes.into_iter().map(node_from_wit).collect())?;
    let fm = FieldMap(fields);
    check_field_map(&fm)?;
    Ok((from_wit(p.code), p.choice, fm))
}

/// A host payload crossing out to a guest.
pub fn payload_to_wit(code: &CodeRef, choice: Option<&str>, fm: &FieldMap) -> W::Payload {
    W::Payload {
        code: to_wit(code),
        choice: choice.map(|c| c.to_string()),
        args: W::Value { nodes: arena::fields_to_arena(&fm.0).into_iter().map(node_to_wit).collect() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ref_is_a_contract_id() {
        assert_eq!(parse_ref("3#0"), ContractId("3#0".into()));
    }
    /// Field identity, not a round trip: both fields are `String`, so a swap in
    /// both directions round-trips cleanly and proves nothing.
    #[test]
    fn wit_conversions_keep_each_field_in_place() {
        let w = to_wit(&CodeRef::new("counter", "Counter"));
        assert_eq!(w.module, "counter");
        assert_eq!(w.name, "Counter");
        let back = from_wit(crate::host::ledger::CodeRef {
            module: "iou".into(),
            name: "Iou".into(),
        });
        assert_eq!(back, CodeRef::new("iou", "Iou"));
    }

    fn rec(pairs: &[(&str, Value)]) -> Value {
        Value::Record(pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    }

    /// Every kind, nested, host to guest and back. The WIT and the model name some kinds
    /// differently — `boolean` there, `Bool` here — so a swapped arm is a real hazard, and
    /// only a round trip over every kind catches it in both directions.
    #[test]
    fn every_kind_crosses_out_and_back_unchanged() {
        let fm = FieldMap([
            ("u", Value::Unit), ("b", Value::Bool(true)), ("f", Value::Bool(false)), ("n", Value::Int64(-7)),
            ("d", Value::Numeric(altcanton_model::Numeric::new(-(10i128.pow(37)) - 3, 5).unwrap())),
            ("t", Value::Text("x".into())), ("ts", Value::Timestamp(1_700_000_000_000_000)),
            ("dt", Value::Date(-30)), ("p", Value::Party("alice".into())),
            ("c", Value::ContractId("00ab".into())),
            ("xs", Value::List(vec![Value::List(vec![Value::Int64(1)]), Value::List(vec![])])),
            ("o", Value::Optional(Some(Box::new(Value::Optional(None))))),
            ("tm", Value::TextMap([("k".to_string(), Value::Unit)].into())),
            ("gm", Value::gen_map(vec![(Value::Int64(2), Value::Unit), (Value::Int64(1), Value::Unit)]).unwrap()),
            ("r", rec(&[("inner", Value::Enum("Red".into()))])),
            ("v", Value::Variant("K".into(), Box::new(Value::Int64(3)))),
        ].into_iter().map(|(k, v)| (k.to_string(), v)).collect());
        let out = payload_to_wit(&CodeRef::new("m", "T"), Some("Go"), &fm);
        let (code, choice, back) = payload_from_wit(out).unwrap();
        assert_eq!(code, CodeRef::new("m", "T"));
        assert_eq!(choice.as_deref(), Some("Go"));
        assert_eq!(back, fm);
        let v = rec(&fm.0.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>());
        assert_eq!(value_from_wit(value_to_wit(&v)).unwrap(), v);
    }

    #[test]
    fn a_mantissa_splits_and_joins_at_every_sign() {
        for m in [0i128, 1, -1, u64::MAX as i128, -(u64::MAX as i128), 10i128.pow(38) - 1, -(10i128.pow(38) - 1)] {
            let (hi, lo) = split_mantissa(m);
            assert_eq!(join_mantissa(hi, lo), m);
        }
    }

    fn payload(nodes: Vec<W::Node>) -> W::Payload {
        W::Payload { code: to_wit(&CodeRef::new("m", "T")), choice: None, args: W::Value { nodes } }
    }

    /// A payload's root is a record: the fields of one.
    #[test]
    fn a_payload_whose_root_is_not_a_record_is_refused() {
        let err = payload_from_wit(payload(vec![W::Node::Int64(1)])).unwrap_err();
        assert!(err.contains("root must be a record"), "{err}");
    }

    /// The arena's shape checks reach a guest's payload. Each is pinned in `altcanton-model`;
    /// these prove the boundary runs them.
    #[test]
    fn a_malformed_arena_is_refused_at_the_boundary() {
        let cycle = payload(vec![W::Node::Record(vec![("a".into(), 0)])]);
        assert!(payload_from_wit(cycle).unwrap_err().contains("not after it"));
        let shared = payload(vec![
            W::Node::Record(vec![("a".into(), 1), ("b".into(), 1)]), W::Node::Unit,
        ]);
        assert!(payload_from_wit(shared).unwrap_err().contains("named twice"));
    }

    /// After the arena, the payload rules: a reserved name, and `validate`'s, at any depth.
    #[test]
    fn a_payload_rule_is_enforced_after_the_arena() {
        let reserved = payload(vec![W::Node::Record(vec![("domain".into(), 1)]), W::Node::Unit]);
        assert!(payload_from_wit(reserved).unwrap_err().contains("reserved"));
        let deep_bad_name = payload(vec![
            W::Node::Record(vec![("a".into(), 1)]),
            W::Node::Record(vec![("not a name".into(), 2)]),
            W::Node::Unit,
        ]);
        assert!(payload_from_wit(deep_bad_name).unwrap_err().contains("not a name"));
        let bad_ts = payload(vec![W::Node::Record(vec![("a".into(), 1)]), W::Node::List(vec![2]), W::Node::Timestamp(i64::MAX)]);
        assert!(payload_from_wit(bad_ts).unwrap_err().contains("timestamp"));
    }

    /// A choice result is one value and gets the same rules.
    #[test]
    fn a_result_value_is_validated() {
        let ok = W::Value { nodes: vec![W::Node::ContractId("00".into())] };
        assert_eq!(value_from_wit(ok).unwrap(), Value::ContractId("00".into()));
        let bad = W::Value { nodes: vec![W::Node::Enum("not a name".into())] };
        assert!(value_from_wit(bad).unwrap_err().contains("not a name"));
    }
}
