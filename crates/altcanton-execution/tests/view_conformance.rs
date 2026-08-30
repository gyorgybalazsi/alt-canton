//! §9's check 3, for one view, and the boundary it does not cover.

use altcanton_execution::conformance::{check_view_conformance, ConformanceError};
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, ContractId, PartyId, Scalar, Seed};
use altcanton_validation::decompose::decompose;
use altcanton_validation::view::{Anchor, ContractIndex, CoreKind, InputContract, View};
use std::rc::Rc;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn counter_args(owner: &str, count: i64) -> altcanton_model::FieldMap {
    fm!{"owner" => owner, "count" => count}
}

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
}

fn input(id: &str, owner: &str, count: i64) -> InputContract {
    InputContract {
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("counter", "Counter"),
        signatories: vec![p(owner)], observers: vec![],
        arguments: counter_args(owner, count),
    }
}

/// alice's counter 5#0 carries `IncrementOther` at bob's counter 6#0. The outer
/// exercise informs alice alone; the inner one and its create inform bob alone.
/// So the transaction splits into an outer view with one subview below it, and
/// the subview is a nested core with no ancestor.
fn transaction_and_views() -> (altcanton_model::transaction::Transaction, Vec<View>) {
    let mut own = InMemoryContracts::new();
    own.insert("5#0", CodeRef::new("counter", "Counter"), counter_args("alice", 0), &["alice"], &[]);
    own.insert("6#0", CodeRef::new("counter", "Counter"), counter_args("bob", 40), &["bob"], &[]);
    let tx = interp().with_reader(Rc::new(own))
        .run_exercise_command(vec![p("alice")], Seed([7u8; 32]), "5#0", "IncrementOther",
            fm!{"other" => "6#0"}).unwrap();

    let mut ix = ContractIndex::new();
    ix.insert(input("5#0", "alice", 0));
    ix.insert(input("6#0", "bob", 40));
    let views = decompose(&tx, &ix).unwrap();
    (tx, views)
}

#[test]
fn the_transaction_splits_into_a_view_and_a_nested_one() {
    let (_tx, views) = transaction_and_views();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].core.len(), 1, "the inner exercise informs bob, not alice");
    assert_eq!(views[0].subviews.len(), 1);
    assert_eq!(views[0].subviews[0].view.core.len(), 2, "the create folded into the inner exercise");
}

/// §16: a nested core re-interprets with no ancestor available. The inner view
/// is handed to an interpreter that has never heard of 5#0 or of the outer
/// exercise, and it still conforms.
#[test]
fn a_nested_core_reinterprets_with_no_ancestor() {
    let (_tx, views) = transaction_and_views();
    let inner = &views[0].subviews[0].view;
    assert!(check_view_conformance(&interp(), inner).is_ok());
}

/// §16: a core whose input contract is absent from the recipient's store still
/// re-interprets, because the view carries it. The interpreter above holds no
/// reader at all, so 6#0 can only have come from the view.
#[test]
fn the_view_supplies_the_input_the_recipient_never_stored() {
    let (_tx, views) = transaction_and_views();
    let mut inner = views[0].subviews[0].view.clone();
    assert_eq!(inner.inputs.len(), 1);
    inner.inputs.clear();
    let err = check_view_conformance(&interp(), &inner).unwrap_err();
    assert!(matches!(err, ConformanceError::Interp(_)), "got {err:?}");
}

/// The outer view conforms too, and re-running its core re-runs the subview
/// below it — so it needs the subview's inputs, which `inputs_deep` supplies.
#[test]
fn an_outer_view_conforms_and_reaches_its_subviews_inputs() {
    let (_tx, views) = transaction_and_views();
    assert!(check_view_conformance(&interp(), &views[0]).is_ok());
}

/// §16: a tampered core fails. The create's `count` is derived by the guest
/// from the target's, so a changed value is one re-interpretation contradicts.
#[test]
fn a_tampered_core_fails() {
    let (_tx, views) = transaction_and_views();
    let mut inner = views[0].subviews[0].view.clone();
    if let CoreKind::Create(c) = &mut inner.core[1].kind {
        c.arguments.0.insert("count".into(), Scalar::Int(999));
    }
    assert!(matches!(check_view_conformance(&interp(), &inner),
        Err(ConformanceError::ViewNonconformant { .. })));
}

/// The boundary, asserted so nobody claims conformance covers it. Conformance
/// re-runs the topmost action from its own command inputs, so a changed
/// argument on that action produces a subtree that agrees with the change.
/// §9's check 1 is what binds a view's command inputs, and it arrives with the
/// branch that builds the view hash.
#[test]
fn conformance_does_not_catch_a_changed_argument_on_the_topmost_action() {
    let (_tx, views) = transaction_and_views();
    let mut inner = views[0].subviews[0].view.clone();
    // Point the inner exercise at a different contract, and give the view an
    // input to match. Re-interpretation follows the change and agrees with it.
    if let CoreKind::Exercise(ex) = &mut inner.core[0].kind {
        ex.target = ContractId("7#0".into());
    }
    inner.inputs = vec![input("7#0", "bob", 40)];
    // The create's id still derives from the untouched node seed and the same
    // arguments, so the subtree matches. Only the view hash would notice.
    assert!(check_view_conformance(&interp(), &inner).is_ok());
}

/// A view whose anchors do not reassemble has no subtree to compare against, so
/// conformance reports that rather than a mismatch.
#[test]
fn a_view_that_does_not_reassemble_is_reported_as_such() {
    let (_tx, views) = transaction_and_views();
    let mut inner = views[0].subviews[0].view.clone();
    inner.core[1].parent = Some(Anchor { core_index: 0, position: 4 });
    assert!(matches!(check_view_conformance(&interp(), &inner),
        Err(ConformanceError::Reassembly(_))));
}

/// Every view of the transaction conforms, checked the way a recipient holding
/// the whole tree would.
#[test]
fn every_view_of_the_transaction_conforms() {
    let (tx, views) = transaction_and_views();
    assert_eq!(tx.roots.len(), 1);
    let mut checked = 0;
    let mut queue: Vec<&View> = views.iter().collect();
    while let Some(v) = queue.pop() {
        assert!(check_view_conformance(&interp(), v).is_ok());
        checked += 1;
        queue.extend(v.subviews.iter().map(|s| &s.view));
    }
    assert_eq!(checked, 2);
}

/// The reassembled subtree is the transaction's own root action, which is what
/// makes comparing against it mean something.
#[test]
fn the_outer_views_subtree_is_the_transactions_root() {
    let (tx, views) = transaction_and_views();
    assert_eq!(views[0].subtree().unwrap(), tx.roots[0]);
}
