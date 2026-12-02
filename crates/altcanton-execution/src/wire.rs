//! The boundary between the host's types and the WIT records a component sees.
//!
//! **This is the trust boundary.** A guest builds its own leaves now, so the
//! well-formedness `lower` used to guarantee becomes a check here: no empty name, no
//! dot, no duplicate, and no name a store writes structurally. Everything a component
//! sends crosses through `payload_from_wit` or `fieldmap_from_leaves`, and both apply
//! the same four rules.
//!
//! **One rule is about a value, not a name.** A `timestamp` leaf carries an i64, and
//! the extremes have no SurrealDB datetime. Left to the write path that is
//! a store error, and a store error stops the node, so it is rejected here with the
//! four name rules.
//!
//! A client's command does not arrive as leaves, so it misses that path entirely.
//! [`check_field_map`] applies the same rules to a field map, and `Interpreter`'s
//! command entry points call it before any component runs.

use altcanton_model::fieldmap::{FieldMap, Scalar};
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

/// The four name rules, for one field name.
fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("payload leaf has an empty name".into());
    }
    if name.contains('.') {
        return Err(format!("payload leaf name `{name}` contains a dot; payloads are flat"));
    }
    // A store writes these on the node the payload lands on, so a leaf of the same
    // name is overwritten, stripped, or both. Rejecting here keeps the failure a
    // rejection: left to the write path it is a store error, and a store error stops
    // the node. See `RESERVED_CREATED` for the list.
    if altcanton_store::commit::RESERVED_CREATED.contains(&name) {
        return Err(format!(
            "payload leaf name `{name}` is reserved for a structural store property"
        ));
    }
    Ok(())
}

/// The one value rule: a timestamp a SurrealDB datetime cannot hold, at the top
/// level or as an item of a list. `scalar_to_value` converts a list's items too,
/// so an unstorable timestamp inside a list is the same store error, and a store
/// error stops the node.
fn check_value(name: &str, s: &Scalar) -> Result<(), String> {
    match s {
        Scalar::Timestamp(t) if !altcanton_store::commit::timestamp_is_storable(*t) => {
            Err(format!(
                "payload leaf `{name}` holds timestamp {t}, which is outside the range \
                 a SurrealDB datetime can hold"
            ))
        }
        Scalar::List(items) => items.iter().try_for_each(|i| check_value(name, i)),
        _ => Ok(()),
    }
}

/// The leaves a component sent, as a field map.
///
/// Four rules about names and one about a value. A WIT `scalar` otherwise has no shape
/// the host cannot hold.
pub fn fieldmap_from_leaves(leaves: Vec<crate::host::ledger::Leaf>) -> Result<FieldMap, String> {
    let mut m = BTreeMap::new();
    for leaf in leaves {
        check_name(&leaf.path)?;
        let val = scalar_from_wit(leaf.val);
        check_value(&leaf.path, &val)?;
        if m.insert(leaf.path.clone(), val).is_some() {
            return Err(format!("payload names `{}` twice", leaf.path));
        }
    }
    Ok(FieldMap(m))
}

/// The same rules over a field map a client built.
///
/// A command's arguments never become leaves, so they miss `fieldmap_from_leaves`
/// entirely. Without this a client submitting a field named `offset` or `_lock` builds
/// a transaction that only fails at commit, which is the store error the rules exist to
/// prevent. A map cannot hold a duplicate, so the fourth name rule has nothing to do
/// here.
pub fn check_field_map(fm: &FieldMap) -> Result<(), String> {
    for (name, val) in &fm.0 {
        check_name(name)?;
        check_value(name, val)?;
    }
    Ok(())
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

fn scalar_from_wit(s: crate::host::ledger::Scalar) -> Scalar {
    use crate::host::ledger::Scalar as W;
    match s {
        W::Boolean(b) => Scalar::Bool(b),
        W::Num(n) => Scalar::Int(n),
        W::Text(t) => Scalar::Str(t),
        W::Items(xs) => Scalar::List(xs.into_iter().map(leaf_from_wit).collect()),
        W::Timestamp(t) => Scalar::Timestamp(t),
    }
}

fn leaf_from_wit(s: crate::host::ledger::ScalarLeaf) -> Scalar {
    use crate::host::ledger::ScalarLeaf as W;
    match s {
        W::Boolean(b) => Scalar::Bool(b),
        W::Num(n) => Scalar::Int(n),
        W::Text(t) => Scalar::Str(t),
        W::Timestamp(t) => Scalar::Timestamp(t),
    }
}

fn scalar_to_wit(s: &Scalar) -> Result<crate::host::ledger::Scalar, String> {
    use crate::host::ledger::Scalar as W;
    Ok(match s {
        Scalar::Bool(b) => W::Boolean(*b),
        Scalar::Int(i) => W::Num(*i),
        Scalar::Str(t) => W::Text(t.clone()),
        Scalar::Timestamp(t) => W::Timestamp(*t),
        Scalar::List(items) => {
            W::Items(items.iter().map(leaf_to_wit).collect::<Result<Vec<_>, String>>()?)
        }
    })
}

/// A list element. `Scalar::List` has no arm: WIT forbids a recursive variant, so a
/// list cannot hold a list. Reporting that beats substituting something for it.
fn leaf_to_wit(s: &Scalar) -> Result<crate::host::ledger::ScalarLeaf, String> {
    use crate::host::ledger::ScalarLeaf as W;
    Ok(match s {
        Scalar::Bool(b) => W::Boolean(*b),
        Scalar::Int(i) => W::Num(*i),
        Scalar::Str(t) => W::Text(t.clone()),
        Scalar::Timestamp(t) => W::Timestamp(*t),
        Scalar::List(_) => return Err("a nested list is not representable in a payload".into()),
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
            "ts" => Scalar::Timestamp(1_700_000_000_000_000),
            "xs" => vec![Scalar::Bool(false), Scalar::Int(1), Scalar::Str("y".into()),
                         Scalar::Timestamp(2)],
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
        let fm = fm!{"xs" => vec![Scalar::List(vec![Scalar::Int(1)])]};
        let err = payload_to_wit(&CodeRef::new("m", "T"), None, &fm).unwrap_err();
        assert!(err.contains("nested list"), "{err}");
    }
}
