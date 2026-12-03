//! The boundary between the host's types and the WIT records a component sees.
//!
//! **This is the trust boundary.** A guest builds its own leaves, so the host checks
//! what arrives: no duplicate name, no name a store writes structurally, and everything
//! `altcanton_model::value::validate` checks, which is every name an identifier, the
//! nesting, size and node limits, and every timestamp one a SurrealDB datetime can hold.
//! Everything a component sends crosses through `payload_from_wit` or
//! `fieldmap_from_leaves`, and both apply the same rules.
//!
//! The WIT leaves are still flat (stage N4 of the nested payload values design makes them
//! a tree), so a guest's payload maps into the flat subset of `Value`: an int, a bool,
//! text, a timestamp, and a list of those.
//!
//! A client's command does not arrive as leaves, so it misses that path entirely.
//! [`check_field_map`] applies the same rules to a field map, and `Interpreter`'s
//! command entry points call it before any component runs.

use altcanton_model::fieldmap::FieldMap;
use altcanton_model::value::Value;
use altcanton_model::{CodeRef, ContractId};
use std::collections::BTreeMap;

pub fn parse_ref(s: &str) -> ContractId {
    ContractId(s.to_string())
}

/// The model type crossing to the WIT record, for an export call. Named
/// functions rather than `From` impls, because `tests/toolchain.rs` carries its
/// own `bindgen!` and so its own, distinct WIT type.
pub fn to_wit(c: &CodeRef) -> crate::host::ledger::CodeRef {
    crate::host::ledger::CodeRef { module: c.module.clone(), name: c.name.clone() }
}

/// The WIT record crossing back, for the `create` import.
pub fn from_wit(c: crate::host::ledger::CodeRef) -> CodeRef {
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
            "payload leaf name `{name}` is reserved for a structural store property"
        ));
    }
    Ok(())
}

/// The leaves a component sent, as a field map.
pub fn fieldmap_from_leaves(leaves: Vec<crate::host::ledger::Leaf>) -> Result<FieldMap, String> {
    let mut m = BTreeMap::new();
    for leaf in leaves {
        let val = scalar_from_wit(leaf.val);
        if m.insert(leaf.path.clone(), val).is_some() {
            return Err(format!("payload names `{}` twice", leaf.path));
        }
    }
    let fm = FieldMap(m);
    check_field_map(&fm)?;
    Ok(fm)
}

/// The same rules over a field map a client built.
///
/// A command's arguments never become leaves, so they miss `fieldmap_from_leaves`
/// entirely. Without this a client submitting a field named `offset` or `_lock` builds
/// a transaction that only fails at commit, which is the store error the rules exist to
/// prevent. A map cannot hold a duplicate, so that rule has nothing to do here.
pub fn check_field_map(fm: &FieldMap) -> Result<(), String> {
    for name in fm.0.keys() {
        check_reserved(name)?;
    }
    fm.validate().map_err(|e| format!("payload refused: {e}"))
}

/// A guest-supplied payload crossing into the host, with the code ref and choice it
/// names. The caller decides what to compare those against; see [`check_agreement`].
pub fn payload_from_wit(
    p: crate::host::ledger::Payload,
) -> Result<(CodeRef, Option<String>, FieldMap), String> {
    let fm = fieldmap_from_leaves(p.leaves)?;
    Ok((from_wit(p.code), p.choice, fm))
}

/// A host payload crossing out to a guest.
///
/// Fallible, because a nested list has no representation on the wire and the store refuses
/// one too. An infallible signature would force a silent substitution, which
/// hides a host bug instead of reporting it.
pub fn payload_to_wit(
    code: &CodeRef, choice: Option<&str>, fm: &FieldMap,
) -> Result<crate::host::ledger::Payload, String> {
    Ok(crate::host::ledger::Payload {
        code: to_wit(code),
        choice: choice.map(|c| c.to_string()),
        leaves: leaves_to_wit(fm)?,
    })
}

/// A field map as a WIT leaf list, for a choice result crossing back to a guest.
pub fn leaves_to_wit(fm: &FieldMap) -> Result<Vec<crate::host::ledger::Leaf>, String> {
    fm.0.iter()
        .map(|(k, v)| Ok(crate::host::ledger::Leaf { path: k.clone(), val: scalar_to_wit(v)? }))
        .collect()
}

fn scalar_from_wit(s: crate::host::ledger::Scalar) -> Value {
    use crate::host::ledger::Scalar as W;
    match s {
        W::Boolean(b) => Value::Bool(b),
        W::Num(n) => Value::Int64(n),
        W::Text(t) => Value::Text(t),
        W::Items(xs) => Value::List(xs.into_iter().map(leaf_from_wit).collect()),
        W::Timestamp(t) => Value::Timestamp(t),
    }
}

fn leaf_from_wit(s: crate::host::ledger::ScalarLeaf) -> Value {
    use crate::host::ledger::ScalarLeaf as W;
    match s {
        W::Boolean(b) => Value::Bool(b),
        W::Num(n) => Value::Int64(n),
        W::Text(t) => Value::Text(t),
        W::Timestamp(t) => Value::Timestamp(t),
    }
}

fn scalar_to_wit(s: &Value) -> Result<crate::host::ledger::Scalar, String> {
    use crate::host::ledger::Scalar as W;
    Ok(match s {
        Value::Bool(b) => W::Boolean(*b),
        Value::Int64(i) => W::Num(*i),
        Value::Text(t) => W::Text(t.clone()),
        Value::Timestamp(t) => W::Timestamp(*t),
        Value::List(items) => {
            W::Items(items.iter().map(leaf_to_wit).collect::<Result<Vec<_>, String>>()?)
        }
        other => return Err(not_flat(other)),
    })
}

/// A value the WIT leaves have no shape for yet (stage N4 gives them one). A peer's
/// canonical bytes can carry one into a view's core or input contracts, so this is
/// reachable: the error becomes a trap, and conformance rejects the view. Reporting it
/// beats substituting something the guest would then read as real data.
fn not_flat(v: &Value) -> String {
    format!("{v:?} is not representable in a flat payload")
}

/// A list element. `Value::List` has no arm: the flat WIT leaf has no recursive case, so a
/// list cannot hold a list. Reporting that beats substituting something for it.
fn leaf_to_wit(s: &Value) -> Result<crate::host::ledger::ScalarLeaf, String> {
    use crate::host::ledger::ScalarLeaf as W;
    Ok(match s {
        Value::Bool(b) => W::Boolean(*b),
        Value::Int64(i) => W::Num(*i),
        Value::Text(t) => W::Text(t.clone()),
        Value::Timestamp(t) => W::Timestamp(*t),
        Value::List(_) => return Err("a nested list is not representable in a flat payload".into()),
        other => return Err(not_flat(other)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::fm;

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

    /// Every kind, host to guest and back. The two enums name their integer case
    /// differently — `Int` here, `Num` there — so a swapped arm is a real hazard.
    #[test]
    fn every_scalar_kind_crosses_out_and_back_unchanged() {
        let fm = fm!{
            "b" => true, "n" => -7i64, "t" => "x",
            "ts" => Value::Timestamp(1_700_000_000_000_000),
            "xs" => vec![Value::Bool(false), Value::Int64(1), Value::Text("y".into()),
                         Value::Timestamp(2)],
        };
        let out = payload_to_wit(&CodeRef::new("m", "T"), Some("Go"), &fm).unwrap();
        let (code, choice, back) = payload_from_wit(out).unwrap();
        assert_eq!(code, CodeRef::new("m", "T"));
        assert_eq!(choice.as_deref(), Some("Go"));
        assert_eq!(back, fm);
    }

    /// A nested list reaching here is a host bug, and reporting it beats
    /// substituting something the guest would then read as real data.
    #[test]
    fn a_nested_list_is_reported_rather_than_substituted() {
        let fm = fm!{"xs" => vec![Value::List(vec![Value::Int64(1)])]};
        let err = payload_to_wit(&CodeRef::new("m", "T"), None, &fm).unwrap_err();
        assert!(err.contains("nested list"), "{err}");
    }

    /// The same for every kind the flat leaves lack, at the top and inside a list.
    #[test]
    fn a_kind_the_flat_leaves_lack_is_reported_rather_than_substituted() {
        for v in [Value::Unit, Value::Party("alice".into()), Value::Enum("Red".into())] {
            let top = payload_to_wit(&CodeRef::new("m", "T"), None, &fm!{"x" => v.clone()});
            assert!(top.unwrap_err().contains("not representable"));
            let inner = payload_to_wit(&CodeRef::new("m", "T"), None, &fm!{"x" => vec![v]});
            assert!(inner.unwrap_err().contains("not representable"));
        }
    }
}
