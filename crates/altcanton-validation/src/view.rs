//! The view tree (§6.1–§6.3 of the 3d design), and the inverse of the split:
//! reassembling a view and its subviews into the subtree they came from.
//!
//! There are no hashes here. §6.6's field-wise view hash and the per-view
//! inclusion spine arrive with the branch that puts views on the wire, and
//! nothing in this file anticipates them.

use crate::store::{ContractInfo, ContractStatus, LedgerStore, StoreError};
use altcanton_model::fieldmap::FieldMap;
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, InterfaceRef};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed};
use std::collections::BTreeMap;

/// An informee's role in one view (§6.2). A confirming party has authority over
/// one of the core's actions and votes on the view. A plain informee sees the
/// view, checks the view, and never votes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role { Confirming, Plain }

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Informee { pub party: PartyId, pub role: Role }

/// An exercise without its consequences. A view's core holds actions; the
/// consequences that did not fold in are subviews, and the ones that did are
/// core actions of their own.
#[derive(Clone, PartialEq, Debug)]
pub struct CoreExercise {
    pub target: ContractId,
    pub choice: String,
    pub actors: NonEmpty<PartyId>,
    pub choice_observers: Vec<PartyId>,
    pub argument: FieldMap,
    pub consuming: bool,
    /// As `Exercise::interface` (#264, I6).
    pub interface: Option<InterfaceRef>,
}

/// `Create` and `Fetch` carry no consequences already, so they are reused whole.
#[derive(Clone, PartialEq, Debug)]
pub enum CoreKind { Create(Create), Exercise(CoreExercise), Fetch(Fetch) }

impl CoreKind {
    /// This action with an empty consequence list. Only the informee and
    /// confirmer rules may read the result, and neither reads consequences.
    ///
    /// This is **not** `View::subtree`'s reconstruction, which puts the real
    /// consequences back. Using this where the consequences matter would judge
    /// a subtree by its topmost action alone.
    pub fn as_bare_action(&self) -> Action {
        match self {
            CoreKind::Create(c) => Action::Create(c.clone()),
            CoreKind::Fetch(f) => Action::Fetch(f.clone()),
            CoreKind::Exercise(ex) => Action::Exercise(Exercise {
                target: ex.target.clone(), choice: ex.choice.clone(), actors: ex.actors.clone(),
                choice_observers: ex.choice_observers.clone(), argument: ex.argument.clone(),
                consuming: ex.consuming, consequences: Vec::new(), interface: ex.interface.clone(),
            }),
        }
    }
}

/// Where a child hangs: the core action it belongs to, and its position among
/// that action's consequences. Explicit rather than positional, so a wrong
/// anchor is detectable and a missing child does not shift every later one
/// (§6.3).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Anchor { pub core_index: usize, pub position: u32 }

/// One action of a core, the seed it was minted under (§6.3 item 1), and the
/// anchor that says where it sits (§6.3 item 8). The core's topmost action
/// carries no anchor.
#[derive(Clone, PartialEq, Debug)]
pub struct CoreAction { pub node_seed: Seed, pub parent: Option<Anchor>, pub kind: CoreKind }

#[derive(Clone, PartialEq, Debug)]
pub struct Subview { pub anchor: Anchor, pub view: View }

/// A contract a view carries so its core can be re-interpreted (§6.3 item 3).
/// A recipient is often an informee through `actors` alone and has never stored
/// the target, so the view has to supply it.
#[derive(Clone, PartialEq, Debug)]
pub struct InputContract {
    pub contract_id: ContractId,
    /// The salt and the creation time the id commits to (the ledger time design, L3
    /// and L4). With the fields below they recompute the id, which a recipient does
    /// before it believes any of them.
    pub salt: altcanton_model::Salt,
    pub created_at: i64,
    /// The package the contract's code came from: the SHA-256 of its component.
    pub package: altcanton_model::PackageId,
    pub code_ref: CodeRef,
    pub signatories: Vec<PartyId>,
    pub observers: Vec<PartyId>,
    pub arguments: FieldMap,
}

impl InputContract {
    /// The id this copy's own salt, creation time and fields derive (the ledger time
    /// design, L4). A copy is authentic when it equals `contract_id`.
    pub fn derived_id(&self) -> ContractId {
        altcanton_model::derive_contract_id(&self.salt, self.created_at, &self.package,
            &self.code_ref, &altcanton_model::fieldmap::canonical_bytes(&self.arguments),
            &self.signatories, &self.observers)
    }
}

/// §6.3's eight things a view holds. The two anchors are fields of `CoreAction`
/// and `Subview` rather than lists of their own, which is why six fields carry
/// eight items.
#[derive(Clone, PartialEq, Debug)]
pub struct View {
    pub core: Vec<CoreAction>,
    pub inputs: Vec<InputContract>,
    pub informees: Vec<Informee>,
    pub threshold: usize,
    pub subviews: Vec<Subview>,
}

/// The committed contracts a transaction references, keyed by contract id. A
/// decomposition reads a target's stakeholders from it and copies a view's
/// input contracts out of it.
///
/// A `BTreeMap` rather than the `HashMap` the rest of this crate uses: the
/// order it yields becomes the order of a view's `inputs`, and §6.6 will hash
/// that list.
#[derive(Clone, Default, Debug)]
pub struct ContractIndex(BTreeMap<ContractId, InputContract>);

impl ContractIndex {
    pub fn new() -> Self { Self::default() }
    pub fn insert(&mut self, c: InputContract) { self.0.insert(c.contract_id.clone(), c); }
    pub fn get(&self, id: &ContractId) -> Option<&InputContract> { self.0.get(id) }
    /// The latest creation time among the contracts, `None` when it holds none. A
    /// submitter's ledger time is no earlier (the ledger time design, L2).
    pub fn latest_creation(&self) -> Option<i64> { self.0.values().map(|c| c.created_at).max() }
}

/// The stakeholder half of an input contract, so a decomposition reuses
/// `projection`'s informee rules instead of restating them.
///
/// `status` is always `Unknown`, and deliberately: this index records what a
/// contract *is* and nothing about whether it is still active.
/// `check_consistency_tolerant` passes an `Unknown` target, so a caller that
/// hands this to Layer 1 by mistake gets tolerance rather than a wrong `Active`.
impl LedgerStore for ContractIndex {
    fn contract_info(&self, id: &ContractId) -> Result<ContractInfo, StoreError> {
        Ok(match self.0.get(id) {
            Some(c) => ContractInfo { status: ContractStatus::Unknown,
                signatories: c.signatories.clone(), observers: c.observers.clone(), domain: None, counter: 0 },
            None => ContractInfo { status: ContractStatus::Unknown,
                signatories: vec![], observers: vec![], domain: None, counter: 0 },
        })
    }
}

/// Why a view and its subviews do not reassemble into a subtree. Every variant
/// is a wrong anchor or a wrong shape, which is what §6.3 made the anchors
/// explicit to catch.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ReassemblyError {
    NoTopmost,
    TwoTopmost { first: usize, second: usize },
    ParentOutOfRange { child: usize, names: usize },
    SubviewAnchorOutOfRange { subview: usize, names: usize },
    NotAnExercise { core_index: usize, position: u32 },
    DuplicatePosition { core_index: usize, position: u32 },
    PositionGap { core_index: usize, missing: u32 },
    Unreachable { core_index: usize },
    InSubview { subview: usize, source: Box<ReassemblyError> },
}

#[derive(Clone, Copy)]
enum Child { Core(usize), Sub(usize) }

/// The children of one core action, by position.
type Children = BTreeMap<usize, BTreeMap<u32, Child>>;

impl View {
    /// The one core action nothing in this view hangs from.
    pub fn topmost(&self) -> Result<usize, ReassemblyError> {
        let mut found: Option<usize> = None;
        for (i, a) in self.core.iter().enumerate() {
            if a.parent.is_none() {
                match found {
                    None => found = Some(i),
                    Some(first) => return Err(ReassemblyError::TwoTopmost { first, second: i }),
                }
            }
        }
        found.ok_or(ReassemblyError::NoTopmost)
    }

    /// Every input contract in this view's subtree, deduplicated by id and
    /// ordered by it. Re-running a core runs the whole subtree below it, so it
    /// needs the subviews' inputs as well as its own.
    pub fn inputs_deep(&self) -> Vec<InputContract> {
        let mut out = BTreeMap::new();
        self.collect_inputs(&mut out);
        out.into_values().collect()
    }

    fn collect_inputs(&self, out: &mut BTreeMap<ContractId, InputContract>) {
        for c in &self.inputs {
            out.entry(c.contract_id.clone()).or_insert_with(|| c.clone());
        }
        for s in &self.subviews {
            s.view.collect_inputs(out);
        }
    }

    /// The subtree this view and its subviews came from: §6.1's fold and §6.5's
    /// split, run backwards. §9's check 3 compares re-interpretation against it.
    pub fn subtree(&self) -> Result<Action, ReassemblyError> {
        let top = self.topmost()?;
        let mut children: Children = BTreeMap::new();
        for (i, a) in self.core.iter().enumerate() {
            let Some(anchor) = a.parent else { continue };
            if anchor.core_index >= self.core.len() {
                return Err(ReassemblyError::ParentOutOfRange { child: i, names: anchor.core_index });
            }
            place(&mut children, anchor, Child::Core(i))?;
        }
        for (i, s) in self.subviews.iter().enumerate() {
            if s.anchor.core_index >= self.core.len() {
                return Err(ReassemblyError::SubviewAnchorOutOfRange { subview: i, names: s.anchor.core_index });
            }
            place(&mut children, s.anchor, Child::Sub(i))?;
        }
        let mut seen_core = vec![false; self.core.len()];
        seen_core[top] = true;
        let out = self.build(top, &children, &mut seen_core)?;
        // This covers an orphaned subview too, and is why no separate check for
        // one exists: a subview's anchor names a core action, so a subview
        // `build` never reached hangs from a core action `build` never reached,
        // and that core action is what this reports.
        if let Some(i) = seen_core.iter().position(|v| !v) {
            return Err(ReassemblyError::Unreachable { core_index: i });
        }
        Ok(out)
    }

    fn build(&self, at: usize, children: &Children,
        seen_core: &mut [bool]) -> Result<Action, ReassemblyError>
    {
        let kids = children.get(&at);
        Ok(match &self.core[at].kind {
            CoreKind::Create(c) => { deny_children(at, kids)?; Action::Create(c.clone()) }
            CoreKind::Fetch(f) => { deny_children(at, kids)?; Action::Fetch(f.clone()) }
            CoreKind::Exercise(ex) => {
                let mut consequences = Vec::new();
                if let Some(kids) = kids {
                    // A recipient holds the whole subtree (§6.5), so every
                    // consequence is either folded in or a subview. The
                    // positions must therefore fill 0..n with no hole.
                    for (expected, (&position, child)) in kids.iter().enumerate() {
                        if position != expected as u32 {
                            return Err(ReassemblyError::PositionGap { core_index: at, missing: expected as u32 });
                        }
                        consequences.push(match *child {
                            Child::Core(i) => {
                                seen_core[i] = true;
                                self.build(i, children, seen_core)?
                            }
                            Child::Sub(i) => {
                                self.subviews[i].view.subtree()
                                    .map_err(|e| ReassemblyError::InSubview { subview: i, source: Box::new(e) })?
                            }
                        });
                    }
                }
                Action::Exercise(Exercise {
                    target: ex.target.clone(), choice: ex.choice.clone(), actors: ex.actors.clone(),
                    choice_observers: ex.choice_observers.clone(), argument: ex.argument.clone(),
                    consuming: ex.consuming, consequences,
                    interface: ex.interface.clone(),
                })
            }
        })
    }
}

fn place(children: &mut Children, anchor: Anchor, child: Child) -> Result<(), ReassemblyError> {
    let slots = children.entry(anchor.core_index).or_default();
    if slots.insert(anchor.position, child).is_some() {
        return Err(ReassemblyError::DuplicatePosition {
            core_index: anchor.core_index, position: anchor.position });
    }
    Ok(())
}

fn deny_children(at: usize, kids: Option<&BTreeMap<u32, Child>>) -> Result<(), ReassemblyError> {
    match kids.and_then(|k| k.keys().next()) {
        None => Ok(()),
        Some(&position) => Err(ReassemblyError::NotAnExercise { core_index: at, position }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::fm;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }
    fn seed(b: u8) -> Seed { Seed([b; 32]) }

    fn create(id: &str) -> CoreKind {
        CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId(id.into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(p("alice")),
            observers: vec![],
            arguments: fm!{"n" => 1i64},
        })
    }

    fn exercise(target: &str) -> CoreKind {
        CoreKind::Exercise(CoreExercise {
            target: ContractId(target.into()),
            choice: "Do".into(),
            actors: NonEmpty::one(p("alice")),
            choice_observers: vec![],
            argument: fm!{},
            consuming: false,
            interface: None,
        })
    }

    /// A view of one exercise, holding one folded create under it and one
    /// subview beside that create.
    fn two_children() -> View {
        View {
            core: vec![
                CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") },
                CoreAction { node_seed: seed(2),
                    parent: Some(Anchor { core_index: 0, position: 0 }), kind: create("c0") },
            ],
            inputs: vec![],
            informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
            threshold: 1,
            subviews: vec![Subview {
                anchor: Anchor { core_index: 0, position: 1 },
                view: View {
                    core: vec![CoreAction { node_seed: seed(3), parent: None, kind: create("c1") }],
                    inputs: vec![],
                    informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                    threshold: 1,
                    subviews: vec![],
                },
            }],
        }
    }

    #[test]
    fn a_view_reassembles_its_core_and_its_subviews_into_one_subtree() {
        let action = two_children().subtree().unwrap();
        let ex = match &action { Action::Exercise(e) => e, _ => panic!("expected an exercise") };
        assert_eq!(ex.consequences.len(), 2);
        // Position 0 is the folded create; position 1 is the subview's.
        match &ex.consequences[0] { Action::Create(c) => assert_eq!(c.contract_id.0, "c0"), _ => panic!() }
        match &ex.consequences[1] { Action::Create(c) => assert_eq!(c.contract_id.0, "c1"), _ => panic!() }
    }

    /// §16: a wrong subview anchor that a recipient detects. Moving the
    /// subview to position 2 leaves position 1 empty, and a consequence list
    /// with a hole is not a subtree.
    #[test]
    fn a_subview_anchored_past_the_end_leaves_a_gap() {
        let mut v = two_children();
        v.subviews[0].anchor.position = 2;
        assert_eq!(v.subtree(), Err(ReassemblyError::PositionGap { core_index: 0, missing: 1 }));
    }

    /// §16: a wrong core parent anchor that a recipient detects. The create now
    /// claims position 1, which the subview already holds.
    #[test]
    fn two_children_claiming_one_position_are_rejected() {
        let mut v = two_children();
        v.core[1].parent = Some(Anchor { core_index: 0, position: 1 });
        assert_eq!(v.subtree(), Err(ReassemblyError::DuplicatePosition { core_index: 0, position: 1 }));
    }

    #[test]
    fn an_anchor_naming_a_core_action_that_does_not_exist_is_rejected() {
        let mut v = two_children();
        v.core[1].parent = Some(Anchor { core_index: 7, position: 0 });
        assert_eq!(v.subtree(), Err(ReassemblyError::ParentOutOfRange { child: 1, names: 7 }));
    }

    /// A create has no consequences, so nothing may hang from it.
    #[test]
    fn a_child_anchored_to_a_create_is_rejected() {
        let mut v = two_children();
        v.core[0].kind = create("c9");
        assert_eq!(v.subtree(), Err(ReassemblyError::NotAnExercise { core_index: 0, position: 0 }));
    }

    #[test]
    fn a_core_with_no_topmost_action_is_rejected() {
        let mut v = two_children();
        v.core[0].parent = Some(Anchor { core_index: 1, position: 0 });
        assert_eq!(v.subtree(), Err(ReassemblyError::NoTopmost));
    }

    #[test]
    fn a_core_with_two_topmost_actions_is_rejected() {
        let mut v = two_children();
        v.core[1].parent = None;
        assert_eq!(v.subtree(), Err(ReassemblyError::TwoTopmost { first: 0, second: 1 }));
    }

    /// Two core actions pointing at each other are in range and at distinct
    /// positions, and are still not part of the tree. Only reachability sees it.
    #[test]
    fn a_core_action_that_hangs_below_nothing_is_rejected() {
        let mut v = two_children();
        v.core.push(CoreAction { node_seed: seed(4),
            parent: Some(Anchor { core_index: 3, position: 0 }), kind: exercise("u") });
        v.core.push(CoreAction { node_seed: seed(5),
            parent: Some(Anchor { core_index: 2, position: 0 }), kind: create("c2") });
        assert_eq!(v.subtree(), Err(ReassemblyError::Unreachable { core_index: 2 }));
    }

    /// A subview anchor naming a core action this view does not hold. Its twin
    /// on the core-parent path is
    /// `an_anchor_naming_a_core_action_that_does_not_exist_is_rejected`.
    #[test]
    fn a_subview_anchored_outside_the_core_is_rejected() {
        let mut v = two_children();
        v.subviews[0].anchor.core_index = 7;
        assert_eq!(v.subtree(), Err(ReassemblyError::SubviewAnchorOutOfRange { subview: 0, names: 7 }));
    }

    /// A subview that does not reassemble on its own carries its own error up,
    /// named by the subview it came from. Without the wrapper the message would
    /// read as though the outer view held the fault.
    #[test]
    fn a_subviews_own_failure_is_reported_against_that_subview() {
        let mut v = two_children();
        // Takes away the inner view's only topmost action.
        v.subviews[0].view.core[0].parent = Some(Anchor { core_index: 99, position: 0 });
        assert_eq!(v.subtree(), Err(ReassemblyError::InSubview {
            subview: 0, source: Box::new(ReassemblyError::NoTopmost) }));
    }

    #[test]
    fn inputs_deep_unions_the_subviews_inputs_and_dedups_by_id() {
        let mut v = two_children();
        let shared = InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("t".into()), code_ref: CodeRef::new("m", "T"),
            signatories: vec![p("alice")], observers: vec![], arguments: fm!{"n" => 1i64},
        };
        let only_below = InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId("u".into()), code_ref: CodeRef::new("m", "T"),
            signatories: vec![p("bob")], observers: vec![], arguments: fm!{"n" => 2i64},
        };
        v.inputs = vec![shared.clone()];
        v.subviews[0].view.inputs = vec![shared, only_below];
        let ids: Vec<String> = v.inputs_deep().into_iter().map(|c| c.contract_id.0).collect();
        assert_eq!(ids, vec!["t".to_string(), "u".to_string()]);
    }
}
