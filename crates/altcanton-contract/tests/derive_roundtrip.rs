//! Proves `#[derive(Payload)]`'s *generated* code round-trips real values, not just that its
//! token stream contains the right strings.
//!
//! `altcanton-contract-macros`'s own unit tests only assert on the macro's output as text (for
//! example `out.contains("\"owner\"")`); none of them compile and run the generated `leaves()`
//! or `from_leaves()`. A reviewer once rewrote the derive's `from_leaves` to read `None` for
//! every field — every derived struct would then lose all its data on read — and all 46 existing
//! tests stayed green, because none of them executes the generated code. This file derives
//! `Payload` on real structs in this crate's own integration-test binary and asserts the round
//! trip, so a break like that one shows up here.

use altcanton_contract::{ContractId, Int, Leaf, PartyId, Payload, Scalar, Timestamp, ToPayload};

#[derive(Payload, Debug, PartialEq)]
struct Everything {
    owner: PartyId,
    counterparty: ContractId,
    amount: Int,
    label: String,
    settled: bool,
    when: Timestamp,
    tags: Vec<Int>,
    memo: Option<String>,
    history: Option<Vec<Int>>,
}

fn sample() -> Everything {
    Everything {
        owner: PartyId("alice".to_string()),
        counterparty: ContractId("cid:1".to_string()),
        amount: Int::new(42),
        label: "hello".to_string(),
        settled: true,
        when: Timestamp::from_micros(1_700_000_000_000_000),
        tags: vec![Int::new(1), Int::new(2), Int::new(3)],
        memo: Some("note".to_string()),
        history: Some(vec![Int::new(9), Int::new(8)]),
    }
}

// The derive only produces `ToPayload`; the wrapping `Payload` (module/name/choice) is not what
// `from_leaves` checks (see its doc comment) — only the leaves matter to these tests.
fn wrap(leaves: Vec<Leaf>) -> Payload {
    Payload { module: "m".to_string(), name: "Everything".to_string(), choice: None, leaves }
}

#[test]
fn a_multi_field_struct_round_trips_through_leaves_and_from_leaves() {
    let value = sample();
    let leaves = value.leaves();
    let back = Everything::from_leaves(&wrap(leaves)).unwrap();
    assert_eq!(back, value);
}

#[test]
fn a_none_option_field_writes_no_leaf_and_reads_back_as_none() {
    let value = Everything { memo: None, history: None, ..sample() };
    let leaves = value.leaves();
    assert!(leaves.iter().all(|l| l.path != "memo" && l.path != "history"));
    let back = Everything::from_leaves(&wrap(leaves)).unwrap();
    assert_eq!(back.memo, None);
    assert_eq!(back.history, None);
}

// The design's load-bearing claim: `None` and `Some(vec![])` must stay distinguishable through
// the derive, exactly as `payload.rs`'s own unit tests pin it at the hand-written `PayloadField`
// level. This proves the derive's generated code preserves that distinction too.
#[test]
fn some_empty_vec_stays_distinct_from_none_through_the_derive() {
    let with_empty = Everything { history: Some(Vec::new()), ..sample() };
    let with_none = Everything { history: None, ..sample() };

    let empty_leaves = with_empty.leaves();
    let none_leaves = with_none.leaves();
    assert!(empty_leaves.iter().any(|l| l.path == "history"), "Some(vec![]) writes a present leaf");
    assert!(none_leaves.iter().all(|l| l.path != "history"), "None writes no leaf at all");

    let back_empty = Everything::from_leaves(&wrap(empty_leaves)).unwrap();
    let back_none = Everything::from_leaves(&wrap(none_leaves)).unwrap();
    assert_eq!(back_empty.history, Some(Vec::new()));
    assert_eq!(back_none.history, None);
    assert_ne!(back_empty.history, back_none.history);
}

#[derive(Payload, Debug, PartialEq)]
struct Nothing;

#[test]
fn a_unit_struct_emits_no_leaves_and_rebuilds() {
    let value = Nothing;
    let leaves = value.leaves();
    assert!(leaves.is_empty());
    let back = Nothing::from_leaves(&wrap(leaves)).unwrap();
    assert_eq!(back, value);
}

#[derive(Payload, Debug, PartialEq)]
struct RequiresAmount {
    amount: Int,
}

#[test]
fn a_missing_leaf_for_a_required_field_names_the_field_in_the_error() {
    let err = RequiresAmount::from_leaves(&wrap(Vec::new())).unwrap_err();
    assert!(err.contains("amount"), "the error should name the missing field: {err}");
}

/// A leaf the type has no field for is refused, as Daml refuses a value that does not
/// type-check against its template. Before this the derive looked up the fields it knew
/// and ignored the rest, so a contract could carry data no template had seen.
#[test]
fn a_leaf_naming_no_field_is_rejected_and_named() {
    let mut leaves = RequiresAmount { amount: Int::new(1) }.leaves();
    leaves.push(Leaf { path: "junk".to_string(), val: Scalar::Text("anything".to_string()) });
    let err = RequiresAmount::from_leaves(&wrap(leaves)).unwrap_err();
    assert!(err.contains("junk"), "the error should name the unknown leaf: {err}");
}

/// The same rule on a unit struct, whose constructor reads no leaf at all.
#[test]
fn a_unit_struct_refuses_any_leaf() {
    let leaves = vec![Leaf { path: "x".to_string(), val: Scalar::Num(1) }];
    assert!(Nothing::from_leaves(&wrap(leaves)).is_err());
}
