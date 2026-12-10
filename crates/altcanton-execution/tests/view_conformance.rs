//! §9's check 3, for one view, and the boundary it does not cover.

use altcanton_execution::testing::fixture_package;
use altcanton_execution::conformance::{check_view_conformance, ConformanceError};
use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PartyId, Value, Seed};
use altcanton_validation::decompose::decompose;
use altcanton_validation::view::{Anchor, ContractIndex, CoreAction, CoreExercise, CoreKind,
    InputContract, View};
use std::sync::Arc;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn counter_args(owner: &str, count: i64) -> altcanton_model::FieldMap {
    fm!{"owner" => altcanton_model::Value::Party(owner.into()), "count" => count}
}

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
}

fn input(id: &str, owner: &str, count: i64) -> InputContract {
    InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: fixture_package("counter"),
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
async fn transaction_and_views() -> (altcanton_model::transaction::Transaction, Vec<View>) {
    let mut own = InMemoryContracts::new();
    // bob co-signs 5#0, so the body's context holds bob's authority for the inner
    // exercise of his counter (design 2026-12-04 A1: the interpreter checks as it goes).
    // No real create makes this contract: a counter's signatories export answers its owner
    // alone. The body's context comes from the signatories the reader records, which is
    // why the fixture can say so. A check that recomputes them would refuse this fixture.
    own.insert(fixture_package("counter"), "5#0", CodeRef::new("counter", "Counter"), counter_args("alice", 0), &["alice", "bob"], &[]);
    own.insert(fixture_package("counter"), "6#0", CodeRef::new("counter", "Counter"), counter_args("bob", 40), &["bob"], &[]);
    let tx = interp().with_reader(Arc::new(own))
        .run_exercise_command(vec![p("alice")], Seed([7u8; 32]), "5#0", "IncrementOther",
            fm!{"other" => altcanton_model::Value::ContractId("6#0".into())}).await.unwrap();

    let mut ix = ContractIndex::new();
    ix.insert(InputContract { signatories: vec![p("alice"), p("bob")], ..input("5#0", "alice", 0) });
    ix.insert(input("6#0", "bob", 40));
    let views = decompose(&tx, &ix).unwrap();
    (tx, views)
}

#[tokio::test]
async fn the_transaction_splits_into_a_view_and_a_nested_one() {
    let (_tx, views) = transaction_and_views().await;
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].core.len(), 1, "the inner exercise informs bob, not alice");
    assert_eq!(views[0].subviews.len(), 1);
    assert_eq!(views[0].subviews[0].view.core.len(), 2, "the create folded into the inner exercise");
}

/// §16: a nested core re-interprets with no ancestor available. The inner view
/// is handed to an interpreter that has never heard of 5#0 or of the outer
/// exercise, and it still conforms.
#[tokio::test]
async fn a_nested_core_reinterprets_with_no_ancestor() {
    let (_tx, views) = transaction_and_views().await;
    let inner = &views[0].subviews[0].view;
    assert!(check_view_conformance(&interp(), inner).await.is_ok());
}

/// §16: a core whose input contract is absent from the recipient's store still
/// re-interprets, because the view carries it. The interpreter above holds no
/// reader at all, so 6#0 can only have come from the view.
#[tokio::test]
async fn the_view_supplies_the_input_the_recipient_never_stored() {
    let (_tx, views) = transaction_and_views().await;
    let mut inner = views[0].subviews[0].view.clone();
    assert_eq!(inner.inputs.len(), 1);
    inner.inputs.clear();
    let err = check_view_conformance(&interp(), &inner).await.unwrap_err();
    assert!(matches!(err, ConformanceError::Interp(_)), "got {err:?}");
}

/// The outer view conforms too, and re-running its core re-runs the subview
/// below it — so it needs the subview's inputs, which `inputs_deep` supplies.
#[tokio::test]
async fn an_outer_view_conforms_and_reaches_its_subviews_inputs() {
    let (_tx, views) = transaction_and_views().await;
    assert!(check_view_conformance(&interp(), &views[0]).await.is_ok());
}

/// §16: a tampered core fails. The create's `count` is derived by the guest
/// from the target's, so a changed value is one re-interpretation contradicts.
#[tokio::test]
async fn a_tampered_core_fails() {
    let (_tx, views) = transaction_and_views().await;
    let mut inner = views[0].subviews[0].view.clone();
    if let CoreKind::Create(c) = &mut inner.core[1].kind {
        c.arguments.0.insert("count".into(), Value::Int64(999));
    }
    assert!(matches!(check_view_conformance(&interp(), &inner).await,
        Err(ConformanceError::ViewNonconformant { .. })));
}

/// The boundary, asserted so nobody claims conformance covers it. Conformance
/// re-runs the topmost action from its own command inputs, so a changed
/// argument on that action produces a subtree that agrees with the change.
/// §9's check 1 is what binds a view's command inputs, and it arrives with the
/// branch that builds the view hash.
#[tokio::test]
async fn conformance_does_not_catch_a_changed_argument_on_the_topmost_action() {
    let (_tx, views) = transaction_and_views().await;
    let mut inner = views[0].subviews[0].view.clone();
    // Point the inner exercise at a different contract, and give the view an
    // input to match. Re-interpretation follows the change and agrees with it.
    if let CoreKind::Exercise(ex) = &mut inner.core[0].kind {
        ex.target = ContractId("7#0".into());
    }
    inner.inputs = vec![input("7#0", "bob", 40)];
    // The create's id still derives from the untouched node seed and the same
    // arguments, so the subtree matches. Only the view hash would notice.
    assert!(check_view_conformance(&interp(), &inner).await.is_ok());
}

/// A view whose anchors do not reassemble has no subtree to compare against, so
/// conformance reports that rather than a mismatch.
#[tokio::test]
async fn a_view_that_does_not_reassemble_is_reported_as_such() {
    let (_tx, views) = transaction_and_views().await;
    let mut inner = views[0].subviews[0].view.clone();
    inner.core[1].parent = Some(Anchor { core_index: 0, position: 4 });
    assert!(matches!(check_view_conformance(&interp(), &inner).await,
        Err(ConformanceError::Reassembly(_))));
}

/// A view with no topmost core action fails before reassembly, on the line
/// that looks for one. Its neighbour above reaches the reassembly line instead,
/// so the two together cover both `Reassembly` sources.
#[tokio::test]
async fn a_view_with_no_topmost_action_is_reported_as_such() {
    let (_tx, views) = transaction_and_views().await;
    let mut inner = views[0].subviews[0].view.clone();
    inner.core[0].parent = Some(Anchor { core_index: 0, position: 0 });
    assert!(matches!(check_view_conformance(&interp(), &inner).await,
        Err(ConformanceError::Reassembly(_))));
}

/// The commonest view of all: one create, nothing below it. Every other test
/// here puts an exercise on top, so this arm of the command match had no test.
#[tokio::test]
async fn a_view_whose_topmost_action_is_a_create_conforms() {
    let tx = interp().run_create_command(vec![p("alice")], Seed([7u8; 32]),
        &CodeRef::new("counter", "Counter"), counter_args("alice", 5)).await.unwrap();
    let views = decompose(&tx, &ContractIndex::new()).unwrap();
    assert_eq!(views.len(), 1);
    assert!(matches!(views[0].core[0].kind, CoreKind::Create(_)));
    assert!(check_view_conformance(&interp(), &views[0]).await.is_ok());
}

/// A fetch on top. It reads a contract and records the read; the view carries
/// that contract as its input, exactly as an exercise's target would be.
#[tokio::test]
async fn a_view_whose_topmost_action_is_a_fetch_conforms() {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("counter"), "5#0", CodeRef::new("counter", "Counter"), counter_args("alice", 0), &["alice"], &[]);
    let tx = interp().with_reader(Arc::new(own))
        .run_commands(vec![p("alice")], Seed([7u8; 32]), &[Command::Fetch {
            target: "5#0".into(), interface: None }]).await.unwrap();
    let mut ix = ContractIndex::new();
    ix.insert(input("5#0", "alice", 0));
    let views = decompose(&tx, &ix).unwrap();
    assert!(matches!(views[0].core[0].kind, CoreKind::Fetch(_)));
    assert!(check_view_conformance(&interp(), &views[0]).await.is_ok());
}

/// A fetch on top whose recorded actors name a party who is no stakeholder of the
/// target. The core re-runs with the recorded actors as its context, as Canton's
/// `RootAction.authorizers` does, and keeps only the stakeholders among them, so the
/// produced fetch disagrees with the recorded one (design 2026-12-04 A2).
#[tokio::test]
async fn a_fetch_on_top_naming_a_non_stakeholder_actor_does_not_conform() {
    let mut own = InMemoryContracts::new();
    own.insert(fixture_package("counter"), "5#0", CodeRef::new("counter", "Counter"), counter_args("alice", 0), &["alice"], &[]);
    let tx = interp().with_reader(Arc::new(own))
        .run_commands(vec![p("alice")], Seed([7u8; 32]), &[Command::Fetch {
            target: "5#0".into(), interface: None }]).await.unwrap();
    let mut ix = ContractIndex::new();
    ix.insert(input("5#0", "alice", 0));
    let mut views = decompose(&tx, &ix).unwrap();
    let CoreKind::Fetch(f) = &mut views[0].core[0].kind else { panic!("expected a fetch on top") };
    f.actors = altcanton_model::NonEmpty::new(vec![p("alice"), p("mallory")]).unwrap();
    let r = check_view_conformance(&interp(), &views[0]).await;
    assert!(matches!(r, Err(ConformanceError::ViewNonconformant { .. })), "got {r:?}");
}

/// The view path reaches the same error mapping the transaction path does.
/// An interpreter with no components registered cannot resolve the core's
/// module, and that must surface as `MissingCode`, not as a nonconformance.
/// The outer view's core still resolves its target (5#0, from the view's own
/// inputs) before the missing module is what fails, so the variant is always
/// `MissingCode`, never `Interp` — confirmed by printing the error before
/// writing this assertion.
#[tokio::test]
async fn a_core_naming_an_unregistered_module_reports_missing_code() {
    let (_tx, views) = transaction_and_views().await;
    let empty = Interpreter::new(vec![]).unwrap();
    let want = format!("counter (package {})", fixture_package("counter"));
    assert!(matches!(check_view_conformance(&empty, &views[0]).await,
        Err(ConformanceError::MissingCode(m)) if m == want));
}

/// Every view of the transaction conforms, checked the way a recipient holding
/// the whole tree would.
#[tokio::test]
async fn every_view_of_the_transaction_conforms() {
    let (tx, views) = transaction_and_views().await;
    assert_eq!(tx.roots.len(), 1);
    let mut checked = 0;
    let mut queue: Vec<&View> = views.iter().collect();
    while let Some(v) = queue.pop() {
        assert!(check_view_conformance(&interp(), v).await.is_ok());
        checked += 1;
        queue.extend(v.subviews.iter().map(|s| &s.view));
    }
    assert_eq!(checked, 2);
}

/// The reassembled subtree is the transaction's own root action, which is what
/// makes comparing against it mean something.
#[tokio::test]
async fn the_outer_views_subtree_is_the_transactions_root() {
    let (tx, views) = transaction_and_views().await;
    assert_eq!(views[0].subtree().unwrap(), tx.roots[0]);
}

/// `ExErr::Reject` through the view path. A hand-built view whose topmost
/// action is a create of `probes#Refuses`, which declines to answer
/// `signatories` before the create body ever runs. `error_of` maps
/// `ExErr::Reject` to `NonconformantReject`; see
/// `a_guest_refusing_to_compute_signatories_names_the_export` in
/// `error_kinds.rs` for the transaction-path version of the same guest.
#[tokio::test]
async fn a_view_whose_create_is_refused_reports_nonconformant_reject() {
    let interp = Interpreter::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap();
    let view = View {
        core: vec![CoreAction {
            node_seed: Seed::ZERO,
            parent: None,
            kind: CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                contract_id: ContractId("probes#0".into()),
                code_ref: CodeRef::new("probes", "Refuses"),
                signatories: NonEmpty::one(p("alice")),
                observers: vec![],
                arguments: fm!{"owner" => altcanton_model::Value::Party("alice".into())},
            }),
        }],
        inputs: vec![], informees: vec![], threshold: 0, subviews: vec![],
    };
    assert!(matches!(check_view_conformance(&interp, &view).await,
        Err(ConformanceError::NonconformantReject(_))));
}

/// `ExErr::Trap` through the view path. A hand-built view whose topmost
/// action is an exercise of `Recur`, which recurses without bound and trips
/// `MAX_DEPTH` inside the guest. `error_of` maps `ExErr::Trap` to `Interp`;
/// see `unbounded_recursion_traps_at_depth_limit` in `nesting.rs` for the
/// transaction-path version of the same recursion.
#[tokio::test]
async fn a_view_whose_exercise_recurses_without_bound_reports_interp() {
    let view = View {
        core: vec![CoreAction {
            node_seed: Seed::ZERO,
            parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("9#0".into()),
                choice: "Recur".into(),
                actors: NonEmpty::one(p("alice")),
                choice_observers: vec![],
                argument: fm!{},
                consuming: false,
                interface: None,
            }),
        }],
        inputs: vec![input("9#0", "alice", 0)],
        informees: vec![], threshold: 0, subviews: vec![],
    };
    assert!(matches!(check_view_conformance(&interp(), &view).await,
        Err(ConformanceError::Interp(_))));
}

struct FailingStore;
#[async_trait::async_trait]
impl altcanton_execution::reader::ContractReader for FailingStore {
    async fn resolve(&self, _: &ContractId)
        -> Result<altcanton_execution::reader::ResolvedContract, altcanton_execution::reader::ReadError>
    {
        Err(altcanton_execution::reader::ReadError::Backend("the store is down".into()))
    }
}

fn strip_inputs(v: &mut View) {
    v.inputs.clear();
    for s in &mut v.subviews { strip_inputs(&mut s.view); }
}

/// A store failure under re-interpretation is `ConformanceError::Store`, which the
/// participant's check 3 turns into a stopped node. It used to be `Interp`, a
/// `Conformance` rejection of a view that may have been valid (safety report,
/// finding 10). The view carries no inputs here, so the interpreter has to ask the
/// store for the target.
#[tokio::test]
async fn a_store_failure_under_re_interpretation_is_a_store_error() {
    let (_tx, mut views) = transaction_and_views().await;
    strip_inputs(&mut views[0]);
    let err = check_view_conformance(&interp().with_reader(Arc::new(FailingStore)), &views[0])
        .await.unwrap_err();
    assert!(matches!(&err, ConformanceError::Store(altcanton_validation::StoreError::Backend(m))
        if m == "the store is down"), "got {err:?}");
}

/// #264 I6: a confirmer re-runs a core with the interface the view recorded, so a view whose
/// exercise names an interface dispatches through it. The target has no instance of `asset`'s
/// `Asset`, so the re-run is refused naming the interface. A re-run that dropped the recorded
/// interface would run the template choice and come back `ViewNonconformant` instead, which
/// is what this test tells apart.
#[tokio::test]
async fn a_recorded_interface_reaches_the_confirmers_rerun() {
    let (_tx, views) = transaction_and_views().await;
    let mut inner = views[0].subviews[0].view.clone();
    match &mut inner.core[0].kind {
        CoreKind::Exercise(ex) => ex.interface = Some(altcanton_model::transaction::InterfaceRef {
            code_ref: CodeRef::new("asset", "Asset"), package: altcanton_model::PackageId([9; 32]) }),
        other => panic!("expected the inner exercise, got {other:?}"),
    }
    match check_view_conformance(&interp(), &inner).await {
        Err(ConformanceError::NonconformantReject(m)) => assert!(m.contains("does not implement interface asset:Asset"), "{m}"),
        other => panic!("expected the interface refusal, got {other:?}"),
    }
}
