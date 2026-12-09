//! §6.1's split, and the fold predicate that decides it.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, InterfaceRef, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed, derive_node_seed};
use altcanton_validation::decompose::{decompose, DecomposeError};
use altcanton_validation::view::{Anchor, ContractIndex, CoreKind, InputContract, Role};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

fn input(id: &str, sigs: &[&str], obs: &[&str]) -> InputContract {
    InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: sigs.iter().map(|s| p(s)).collect(),
        observers: obs.iter().map(|s| p(s)).collect(),
        arguments: fm!{"n" => 1i64},
    }
}

fn index(cs: Vec<InputContract>) -> ContractIndex {
    let mut ix = ContractIndex::new();
    for c in cs { ix.insert(c); }
    ix
}

fn create(id: &str, sigs: &[&str], obs: &[&str]) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(id.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::new(sigs.iter().map(|s| p(s)).collect()).unwrap(),
        observers: obs.iter().map(|s| p(s)).collect(),
        arguments: fm!{"n" => 1i64},
    })
}

fn exercise(target: &str, actors: &[&str], cobs: &[&str], consuming: bool,
    consequences: Vec<Action>) -> Action
{
    Action::Exercise(Exercise {
        target: ContractId(target.into()), choice: "Do".into(),
        actors: NonEmpty::new(actors.iter().map(|s| p(s)).collect()).unwrap(),
        choice_observers: cobs.iter().map(|s| p(s)).collect(),
        argument: fm!{}, consuming, consequences,
        interface: None,
    })
}

fn tx(roots: Vec<Action>) -> Transaction {
    Transaction { seed: Seed([7u8; 32]), submitters: vec![p("alice")], roots }
}

/// The plain fold: a create whose informees and confirmers match its parent
/// exercise's joins that exercise's core.
#[test]
fn a_child_with_the_same_roles_folds_into_its_parents_core() {
    // Target `t` has signatory alice. The exercise informs {alice} and alice
    // confirms it; the create has signatory alice and no observer, so it
    // informs {alice} and alice confirms it too.
    let t = tx(vec![exercise("t", &["alice"], &[], false, vec![create("c0", &["alice"], &[])])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &[])])).unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].core.len(), 2, "the create folded in");
    assert!(views[0].subviews.is_empty());
    assert_eq!(views[0].core[1].parent, Some(Anchor { core_index: 0, position: 0 }));
}

/// §16's merge-predicate test: two actions with equal informees and different
/// confirmers must not fold. The exercise's target has signatory alice and
/// observer bob, and the exercise is consuming, so it informs {alice, bob} and
/// only alice confirms. The create has signatories alice and bob, so it informs
/// {alice, bob} too — and both confirm. Equal informees, different roles.
#[test]
fn equal_informees_with_different_confirmers_do_not_fold() {
    let t = tx(vec![exercise("t", &["alice"], &[], true, vec![create("c0", &["alice", "bob"], &[])])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &["bob"])])).unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].core.len(), 1, "the create did not fold in");
    assert_eq!(views[0].subviews.len(), 1);
    assert_eq!(views[0].subviews[0].anchor, Anchor { core_index: 0, position: 0 });
    // And the roles are what separated them.
    let outer: Vec<(String, Role)> = views[0].informees.iter()
        .map(|i| (i.party.0.clone(), i.role)).collect();
    assert_eq!(outer, vec![("alice".into(), Role::Confirming), ("bob".into(), Role::Plain)]);
    let inner: Vec<(String, Role)> = views[0].subviews[0].view.informees.iter()
        .map(|i| (i.party.0.clone(), i.role)).collect();
    assert_eq!(inner, vec![("alice".into(), Role::Confirming), ("bob".into(), Role::Confirming)]);
}

/// The fold is transitive (§6.1): a grandchild matching its parent joins the
/// core its parent already belongs to.
#[test]
fn the_fold_is_transitive() {
    let inner = exercise("t", &["alice"], &[], false, vec![create("c1", &["alice"], &[])]);
    let t = tx(vec![exercise("t", &["alice"], &[], false, vec![inner])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &[])])).unwrap();
    assert_eq!(views[0].core.len(), 3);
    assert_eq!(views[0].core[2].parent, Some(Anchor { core_index: 1, position: 0 }));
}

/// A view's threshold is the count of its confirming parties (§6.2).
#[test]
fn the_threshold_counts_the_confirming_parties() {
    let t = tx(vec![create("c0", &["alice", "bob"], &["carol"])]);
    let views = decompose(&t, &index(vec![])).unwrap();
    assert_eq!(views[0].threshold, 2);
    assert_eq!(views[0].informees.len(), 3);
}

/// A core's inputs are the targets it does not create below itself. `t` comes
/// from outside and is an input; `c0` is created in the same subtree and is not.
#[test]
fn a_cores_inputs_exclude_what_the_subtree_creates() {
    let t = tx(vec![exercise("t", &["alice"], &[], false, vec![
        create("c0", &["alice"], &[]),
        Action::Fetch(Fetch { target: ContractId("c0".into()), actors: NonEmpty::one(p("alice")), interface: None }),
    ])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &[])])).unwrap();
    let ids: Vec<String> = views[0].inputs.iter().map(|c| c.contract_id.0.clone()).collect();
    assert_eq!(ids, vec!["t".to_string()]);
}

/// A second root exercising the first root's create. The contract is created
/// in this transaction, so the index has never heard of it — and it is created
/// outside *this* view's subtree, so re-interpreting this view does not mint
/// it. The view has to carry it, with its content, or its recipient cannot
/// re-interpret. The content comes from the create action itself.
#[test]
fn a_target_another_root_created_is_an_input_with_its_content() {
    let t = tx(vec![
        create("c0", &["alice"], &[]),
        exercise("c0", &["alice"], &[], false, vec![]),
    ]);
    let views = decompose(&t, &index(vec![])).unwrap();
    assert_eq!(views.len(), 2);
    let inputs = &views[1].inputs;
    assert_eq!(inputs.len(), 1, "the second root's view carries the first root's contract");
    assert_eq!(inputs[0].contract_id.0, "c0");
    assert_eq!(inputs[0].code_ref, CodeRef::new("m", "T"));
    assert_eq!(inputs[0].signatories, vec![p("alice")]);
    assert_eq!(inputs[0].arguments, fm!{"n" => 1i64});
    // And the first root's own view does not list what it creates.
    assert!(views[0].inputs.is_empty());
}

/// A view carries its core's inputs, so a target the index does not hold stops
/// the decomposition rather than producing a view with an empty informee set.
#[test]
fn a_target_the_index_does_not_hold_is_an_error() {
    let t = tx(vec![exercise("nowhere", &["alice"], &[], false, vec![])]);
    match decompose(&t, &index(vec![])) {
        Err(DecomposeError::MissingInput(id)) => assert_eq!(id.0, "nowhere"),
        other => panic!("expected MissingInput, got {other:?}"),
    }
}

/// Every node seed a view declares is the one the transaction's own tree gives
/// that node. A create's id derives from it, so a wrong seed here would mint a
/// different contract.
#[test]
fn a_cores_node_seeds_are_the_transactions_own() {
    let t = tx(vec![
        create("c0", &["alice"], &[]),
        exercise("t", &["alice"], &[], false, vec![create("c1", &["alice"], &[])]),
    ]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &[])])).unwrap();
    assert_eq!(views.len(), 2, "one view per root action");
    assert_eq!(views[0].core[0].node_seed, derive_node_seed(&t.seed, 0));
    let second = derive_node_seed(&t.seed, 1);
    assert_eq!(views[1].core[0].node_seed, second);
    assert_eq!(views[1].core[1].node_seed, derive_node_seed(&second, 0));
}

/// Decomposition and reassembly are inverses. This is the property §9's check 3
/// rests on: what a recipient reassembles is what the submitter interpreted.
#[test]
fn decompose_then_reassemble_returns_the_original_roots() {
    let t = tx(vec![exercise("t", &["alice"], &[], true, vec![
        create("c0", &["alice", "bob"], &[]),
        create("c1", &["alice"], &[]),
    ])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &["bob"])])).unwrap();
    let rebuilt: Vec<Action> = views.iter().map(|v| v.subtree().unwrap()).collect();
    assert_eq!(rebuilt, t.roots);
}

/// #264 I6: an action's interface survives the split and the reassembly, in a core action,
/// in a folded one and in a subview's topmost one. `decompose` and `View::subtree` each
/// rebuild an exercise field by field, so a field either forgets reads back as `None`.
#[test]
fn decompose_then_reassemble_keeps_every_interface() {
    let iface = |name: &str, b: u8| Some(InterfaceRef { code_ref: CodeRef::new("asset", name),
        package: altcanton_model::PackageId([b; 32]) });
    let with = |a: Action, i: Option<InterfaceRef>| match a {
        Action::Exercise(mut e) => { e.interface = i; Action::Exercise(e) }
        other => other,
    };
    // Bob acts on `u`, so that exercise informs bob alone and becomes a subview; the fetch
    // folds into the root's core.
    let fetch = Action::Fetch(Fetch { target: ContractId("t".into()), actors: NonEmpty::one(p("alice")),
        interface: iface("Holding", 10) });
    let inner = with(exercise("u", &["bob"], &[], false, vec![]), iface("Asset", 11));
    let t = tx(vec![with(exercise("t", &["alice"], &[], false, vec![fetch, inner]), iface("Asset", 9))]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &[]), input("u", &["bob"], &[])])).unwrap();
    assert!(views.iter().any(|v| !v.subviews.is_empty()), "the fixture must reach a subview");
    let rebuilt: Vec<Action> = views.iter().map(|v| v.subtree().unwrap()).collect();
    assert_eq!(rebuilt, t.roots);
}

/// A subview's core action carries no parent anchor of its own: it is the
/// topmost of its view, and the anchor that places it lives on the `Subview`.
#[test]
fn a_subviews_topmost_action_carries_no_parent_anchor() {
    let t = tx(vec![exercise("t", &["alice"], &[], true, vec![create("c0", &["alice", "bob"], &[])])]);
    let views = decompose(&t, &index(vec![input("t", &["alice"], &["bob"])])).unwrap();
    let sub = &views[0].subviews[0].view;
    assert_eq!(sub.core[0].parent, None);
    assert!(matches!(sub.core[0].kind, CoreKind::Create(_)));
}
