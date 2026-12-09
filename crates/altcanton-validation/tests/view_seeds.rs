//! §9's check 2: every node seed a view declares must derive from its parent's,
//! and every create's id from its own node seed.

use altcanton_model::fieldmap::canonical_bytes;
use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{derive_contract_id, derive_node_seed, CodeRef, ContractId, NonEmpty,
    PartyId, Seed};
use altcanton_validation::decompose::decompose;
use altcanton_validation::seeds::{check_seeds_and_ids, SeedError};
use altcanton_validation::view::{Anchor, ContractIndex, CoreKind, InputContract,
    ReassemblyError, View};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

/// The envelope's ledger time every create here was made at: not 0, so a check that
/// ignored it, or a create stamped with a default, does not pass by accident.
const LT: i64 = 1_764_000_123_456_789;

fn target() -> InputContract {
    InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId("t".into()), code_ref: CodeRef::new("m", "T"),
        signatories: vec![p("alice")], observers: vec![], arguments: fm!{"n" => 0i64},
    }
}

fn index() -> ContractIndex {
    let mut ix = ContractIndex::new();
    ix.insert(target());
    ix
}

/// alice exercises a contract she signs; the consequence create adds bob as a
/// signatory, so its roles differ and it becomes a subview. That gives one view
/// with a subview below it — the two places a seed is checked.
fn views() -> Vec<View> {
    let tx = Transaction {
        seed: Seed([7u8; 32]), submitters: vec![p("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("t".into()), choice: "Do".into(),
            actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
            consuming: false,
            consequences: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                contract_id: ContractId("placeholder".into()),
                code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::new(vec![p("alice"), p("bob")]).unwrap(),
                observers: vec![], arguments: fm!{"n" => 1i64},
            })],
            interface: None,
        })],
    };
    let mut views = decompose(&tx, &index()).unwrap();
    // The create's id in the transaction above is a placeholder, because
    // `decompose` copies actions rather than minting ids. Mint the real one
    // from the seed the decomposition assigned, so a valid view exists to
    // perturb.
    let sub = &mut views[0].subviews[0].view;
    let seed = sub.core[0].node_seed;
    if let CoreKind::Create(c) = &mut sub.core[0].kind {
        c.salt = altcanton_model::derive_salt(&seed);
        c.created_at = LT;
        c.contract_id = derive_contract_id(&c.salt, LT, &c.package, &c.code_ref,
            &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
    }
    views
}

/// One exercise, no consequences: a view of one core action, with no subview
/// and no create below it. Every seed it holds is its topmost one.
fn lone_view() -> View {
    let tx = Transaction {
        seed: Seed([7u8; 32]), submitters: vec![p("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("t".into()), choice: "Do".into(),
            actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
            consuming: false, consequences: vec![],
            interface: None,
        })],
    };
    decompose(&tx, &index()).unwrap().remove(0)
}

/// A core that holds two actions. §6.1 folds the create into its parent
/// exercise when their roles match exactly, and then the create's seed has a
/// parent *inside this core* — §9 check 2's other case, which `views()` and
/// `lone_view()` never produce because both give a core one action.
fn folded_view() -> View {
    let tx = Transaction {
        seed: Seed([7u8; 32]), submitters: vec![p("alice")],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("t".into()), choice: "Do".into(),
            actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
            consuming: false,
            consequences: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                contract_id: ContractId("placeholder".into()),
                code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("alice")),
                observers: vec![], arguments: fm!{"n" => 1i64},
            })],
            interface: None,
        })],
    };
    let mut v = decompose(&tx, &index()).unwrap().remove(0);
    let seed = v.core[1].node_seed;
    if let CoreKind::Create(c) = &mut v.core[1].kind {
        c.salt = altcanton_model::derive_salt(&seed);
        c.created_at = LT;
        c.contract_id = derive_contract_id(&c.salt, LT, &c.package, &c.code_ref,
            &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
    }
    v
}

#[test]
fn a_well_formed_view_passes() {
    assert_eq!(check_seeds_and_ids(&views()[0], LT), Ok(()));
}

/// §16: the topmost seed of a received subtree, asserted *not* to be rejected.
/// Its parent sits in a view this participant does not hold, so nothing can
/// check it. Without this test a check that rejected everything would pass the
/// suite.
///
/// It runs on the lone view, and it has to. Changing the topmost seed of a view
/// that *has* children breaks every seed below it, and the check would then
/// reject for a reason this test is not about.
#[test]
fn the_topmost_seed_of_a_view_is_taken_as_given() {
    let mut v = lone_view();
    assert_eq!(v.core.len(), 1);
    assert!(v.subviews.is_empty());
    v.core[0].node_seed = Seed([99u8; 32]);
    assert_eq!(check_seeds_and_ids(&v, LT), Ok(()));
}

/// §16: a node seed that does not derive from its parent's seed and position,
/// rejected where the participant holds the parent. The subview's topmost seed
/// has its parent inside this view, so it is checkable.
#[test]
fn a_subviews_topmost_seed_must_derive_from_the_action_it_hangs_from() {
    let mut v = views().remove(0);
    v.subviews[0].view.core[0].node_seed = Seed([99u8; 32]);
    assert!(matches!(check_seeds_and_ids(&v, LT), Err(SeedError::SubviewSeed { subview: 0, .. })));
}

/// §16: a contract id re-derived inside a view matches the submitter's, and one
/// that does not is rejected.
#[test]
fn a_create_whose_id_does_not_derive_from_its_seed_is_rejected() {
    let mut v = views().remove(0);
    if let CoreKind::Create(c) = &mut v.subviews[0].view.core[0].kind {
        c.contract_id = ContractId("deadbeef".into());
    }
    assert!(matches!(check_seeds_and_ids(&v.subviews[0].view, LT),
        Err(SeedError::ContractId { core_index: 0, .. })));
}

/// Code identity, C2: the id commits to the package. A view that keeps the id but
/// names another build of the template is rejected, so a submitter cannot relabel
/// which code created a contract.
#[test]
fn a_create_whose_package_was_swapped_under_its_id_is_rejected() {
    let mut v = views().remove(0);
    if let CoreKind::Create(c) = &mut v.subviews[0].view.core[0].kind {
        c.package = altcanton_model::PackageId([8; 32]);
    }
    assert!(matches!(check_seeds_and_ids(&v.subviews[0].view, LT),
        Err(SeedError::ContractId { core_index: 0, .. })));
}

/// §16: a create moved to a different position derives a different salt, and so a
/// different id. The seed is what carries the position, so moving the create means
/// moving its seed, and the salt it declares no longer derives from it (L4).
#[test]
fn a_create_moved_to_a_different_position_no_longer_matches_its_id() {
    let mut v = views().remove(0);
    let parent_seed = v.core[0].node_seed;
    let sub = &mut v.subviews[0].view;
    sub.core[0].node_seed = derive_node_seed(&parent_seed, 1);
    assert!(matches!(check_seeds_and_ids(sub, LT), Err(SeedError::Salt { core_index: 0, .. })));
}

/// L4: a create that declares a salt other than its seed's is refused, even when
/// its id derives from the salt it declares. Without the salt check a submitter
/// could mint an id under any salt it liked and still pass.
#[test]
fn a_create_whose_salt_does_not_derive_from_its_seed_is_rejected() {
    let mut v = views().remove(0);
    if let CoreKind::Create(c) = &mut v.subviews[0].view.core[0].kind {
        c.salt = altcanton_model::Salt([9; 32]);
        c.contract_id = derive_contract_id(&c.salt, LT, &c.package, &c.code_ref,
            &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
    }
    assert!(matches!(check_seeds_and_ids(&v, LT), Err(SeedError::Salt { core_index: 0, .. })));
}

/// L3: every create was made at the envelope's ledger time. A create stamped with
/// another, its id derived from that other time, is refused; and the same view
/// checked at the time it was stamped with passes, so the time is what decides.
#[test]
fn a_create_stamped_with_another_time_than_the_ledger_time_is_rejected() {
    let mut v = views().remove(0);
    if let CoreKind::Create(c) = &mut v.subviews[0].view.core[0].kind {
        c.created_at = LT + 1;
        c.contract_id = derive_contract_id(&c.salt, LT + 1, &c.package, &c.code_ref,
            &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
    }
    assert_eq!(check_seeds_and_ids(&v, LT),
        Err(SeedError::CreatedAt { core_index: 0, declared: LT + 1, ledger_time: LT }));
    assert_eq!(check_seeds_and_ids(&v, LT + 1), Ok(()));
}

/// The id commits to the ledger time: a create stamped correctly whose id was
/// derived at another time is refused as a contract id fault.
#[test]
fn a_create_whose_id_derives_from_another_time_is_rejected() {
    let mut v = views().remove(0);
    if let CoreKind::Create(c) = &mut v.subviews[0].view.core[0].kind {
        c.contract_id = derive_contract_id(&c.salt, LT - 1, &c.package, &c.code_ref,
            &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
    }
    assert!(matches!(check_seeds_and_ids(&v, LT), Err(SeedError::ContractId { core_index: 0, .. })));
}

/// An anchor naming a core action that does not exist would index out of
/// bounds. It reports rather than panics.
#[test]
fn an_anchor_out_of_range_is_reported() {
    let mut v = views().remove(0);
    v.subviews[0].anchor.core_index = 9;
    assert_eq!(check_seeds_and_ids(&v, LT), Err(SeedError::SubviewAnchorOutOfRange { subview: 0, names: 9 }));
}

#[test]
fn a_folded_core_holds_two_actions_and_passes() {
    let v = folded_view();
    assert_eq!(v.core.len(), 2, "the create folded into the exercise's core");
    assert_eq!(v.core[1].parent, Some(Anchor { core_index: 0, position: 0 }));
    assert!(v.subviews.is_empty());
    assert_eq!(check_seeds_and_ids(&v, LT), Ok(()));
}

/// §9 check 2's parent-inside-a-core case. A core action's seed must derive
/// from the core action its own anchor names.
#[test]
fn a_core_actions_seed_must_derive_from_its_parent_in_the_same_core() {
    let mut v = folded_view();
    v.core[1].node_seed = Seed([99u8; 32]);
    assert!(matches!(check_seeds_and_ids(&v, LT), Err(SeedError::NodeSeed { core_index: 1, .. })));
}

/// The interior anchor's out-of-range guard. Its twin on the subview path is
/// `an_anchor_out_of_range_is_reported`; before this test only that twin ran.
#[test]
fn a_core_parent_anchor_out_of_range_is_reported() {
    let mut v = folded_view();
    v.core[1].parent = Some(Anchor { core_index: 9, position: 0 });
    assert_eq!(check_seeds_and_ids(&v, LT), Err(SeedError::ParentAnchorOutOfRange { core_index: 1, names: 9 }));
}

/// A fault inside a subview, caught by checking the view *above* it. The two
/// tests below that perturb a subview call `check_seeds_and_ids` on the subview
/// itself, so they pass whether or not the recursion happens. Removing the
/// recursive call leaves every one of them green and only this test red.
#[test]
fn a_fault_inside_a_subview_is_caught_from_the_view_above() {
    let mut v = views().remove(0);
    if let CoreKind::Create(c) = &mut v.subviews[0].view.core[0].kind {
        c.contract_id = ContractId("deadbeef".into());
    }
    assert!(matches!(check_seeds_and_ids(&v, LT), Err(SeedError::ContractId { core_index: 0, .. })));
}

/// The same fault, one level further down: a view holding a subview that
/// itself holds a subview, and the fault sits in the innermost one. alice's
/// exercise, bob's exercise and carol's create each confirm alone, so no two
/// adjacent roles match and the split gives three views rather than folding
/// any of them together — the shape assertions below prove that before the
/// fault is planted, so the test cannot pass vacuously on a folded view.
#[test]
fn a_fault_two_subviews_deep_is_caught_from_the_outermost_view() {
    let alice = p("alice");
    let bob = p("bob");
    let carol = p("carol");
    let mut ix = ContractIndex::new();
    ix.insert(InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId("t1".into()), code_ref: CodeRef::new("m", "T"),
        signatories: vec![alice.clone()], observers: vec![], arguments: fm!{},
    });
    ix.insert(InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId("t2".into()), code_ref: CodeRef::new("m", "T"),
        signatories: vec![bob.clone()], observers: vec![], arguments: fm!{},
    });
    let tx = Transaction {
        seed: Seed([7u8; 32]), submitters: vec![alice.clone()],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId("t1".into()), choice: "Do".into(),
            actors: NonEmpty::one(alice.clone()), choice_observers: vec![], argument: fm!{},
            consuming: false,
            consequences: vec![Action::Exercise(Exercise {
                target: ContractId("t2".into()), choice: "Do".into(),
                actors: NonEmpty::one(bob.clone()), choice_observers: vec![], argument: fm!{},
                consuming: false,
                consequences: vec![Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                    contract_id: ContractId("placeholder".into()),
                    code_ref: CodeRef::new("m", "T"),
                    signatories: NonEmpty::one(carol.clone()),
                    observers: vec![], arguments: fm!{"n" => 1i64},
                })],
                interface: None,
            })],
            interface: None,
        })],
    };
    let mut views = decompose(&tx, &ix).unwrap();
    assert_eq!(views.len(), 1);
    {
        let outer = &mut views[0];
        assert_eq!(outer.core.len(), 1, "alice's exercise did not fold with bob's");
        assert_eq!(outer.subviews.len(), 1);
        let middle = &mut outer.subviews[0].view;
        assert_eq!(middle.core.len(), 1, "bob's exercise did not fold with carol's create");
        assert_eq!(middle.subviews.len(), 1);
        let inner = &mut middle.subviews[0].view;
        assert_eq!(inner.core.len(), 1);
        assert!(inner.subviews.is_empty());

        // Mint the create's real id, so the view is valid before it is perturbed.
        let seed = inner.core[0].node_seed;
        if let CoreKind::Create(c) = &mut inner.core[0].kind {
            c.salt = altcanton_model::derive_salt(&seed);
            c.created_at = LT;
            c.contract_id = derive_contract_id(&c.salt, LT, &c.package, &c.code_ref,
                &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
        }
    }
    assert_eq!(check_seeds_and_ids(&views[0], LT), Ok(()));

    // Plant the fault two levels down, and catch it from the outermost view.
    if let CoreKind::Create(c) =
        &mut views[0].subviews[0].view.subviews[0].view.core[0].kind
    {
        c.contract_id = ContractId("deadbeef".into());
    }
    assert!(matches!(check_seeds_and_ids(&views[0], LT),
        Err(SeedError::ContractId { core_index: 0, .. })));
}

/// A view whose core has no topmost action at all. Both entries anchor to each
/// other, so nothing is the root of anything.
#[test]
fn a_view_with_no_topmost_core_action_is_reported_as_structural() {
    let mut v = folded_view();
    v.core[0].parent = Some(Anchor { core_index: 1, position: 0 });
    assert_eq!(check_seeds_and_ids(&v, LT),
        Err(SeedError::Structure(ReassemblyError::NoTopmost)));
}

/// Two topmost actions, which is the case that passes silently if the
/// structural check is removed. Neither entry carries an anchor, so the seed
/// comparison never runs, and the create's id still verifies against its own
/// untouched seed. Only `topmost()` separates this view from a valid one.
#[test]
fn a_view_with_two_topmost_core_actions_is_reported_as_structural() {
    let mut v = folded_view();
    v.core[1].parent = None;
    assert_eq!(check_seeds_and_ids(&v, LT),
        Err(SeedError::Structure(ReassemblyError::TwoTopmost { first: 0, second: 1 })));
}
