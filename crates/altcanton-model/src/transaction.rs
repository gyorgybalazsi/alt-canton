use crate::fieldmap::FieldMap;
use crate::{CodeRef, ContractId, NonEmpty, PackageId, PartyId, Salt};

#[derive(Clone, Debug, PartialEq)]
pub struct Create {
    pub contract_id: ContractId,
    /// The salt the id commits to (the ledger time design, L4): `derive_salt` of the
    /// create's node seed. A later input of this contract carries it, so a recipient
    /// can recompute the id.
    pub salt: Salt,
    /// The ledger time of the transaction that created it, in microseconds since the
    /// epoch (L3). The id commits to it.
    pub created_at: i64,
    /// The build of the code `code_ref` names, which this contract runs for life.
    pub package: PackageId,
    pub code_ref: CodeRef,
    pub signatories: NonEmpty<PartyId>,
    pub observers: Vec<PartyId>,
    pub arguments: FieldMap,
}

/// The interface an action reached its target through, and the build of the interface's
/// module that ran (#264, I6). Canton's `Node.Exercise` and `Node.Fetch` carry an
/// `interfaceId`, a `TypeConId` with its package id, which is the same pair
/// (`community/daml-lf/transaction/.../transaction/Node.scala`, `digital-asset/canton` at
/// `3694e3f`, read 2026-12-08).
///
/// The choice an `Exercise` names is qualified by this interface, as Canton's
/// `QualifiedChoiceId` qualifies it: a choice `Give` through `asset:Asset` and a template
/// choice `Give` on the same contract are different choices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterfaceRef {
    /// The interface's name in its module.
    pub code_ref: CodeRef,
    /// The build of the interface's module whose code ran. A `Fetch` runs no interface
    /// code, but records the build all the same, as Canton's does, so the vetting check
    /// covers it.
    pub package: PackageId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Exercise {
    pub target: ContractId,
    pub choice: String,
    pub actors: NonEmpty<PartyId>,
    pub choice_observers: Vec<PartyId>,
    pub argument: FieldMap,
    pub consuming: bool,
    pub consequences: Vec<Action>,
    /// `None` for a template choice; the interface, for a choice exercised through one.
    pub interface: Option<InterfaceRef>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fetch {
    pub target: ContractId,
    pub actors: NonEmpty<PartyId>,
    /// `None` for a fetch by template; the interface, for a fetch through one.
    pub interface: Option<InterfaceRef>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Create(Create),
    Exercise(Exercise),
    Fetch(Fetch),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Transaction {
    pub seed: crate::Seed,
    pub submitters: Vec<PartyId>,
    pub roots: Vec<Action>,
}

/// One action in a transaction's preorder walk, carrying enough tree context to
/// wire its graph edges without re-walking: its own preorder `index`, its
/// `parent`'s index (`None` for a root), and its `child_pos` (position among its
/// siblings — root order for roots, `CONSEQUENCE` order for consequences). This is
/// the single source of node ordering + parent linkage the commit layer consumes,
/// so it cannot drift from `preorder()`.
#[derive(Clone, Copy, Debug)]
pub struct PreorderNode<'a> {
    pub index: usize,
    pub parent: Option<usize>,
    pub child_pos: usize,
    pub action: &'a Action,
}

impl Transaction {
    /// Actions in preorder (depth-first, children in `Vec` order) with full tree
    /// context (see [`PreorderNode`]). The `index` is the within-transaction action
    /// order (§4). A create's `contract_id` derives from its node seed, which comes
    /// from `parent` and `child_pos` rather than from this index (§6.4).
    pub fn preorder_nodes(&self) -> Vec<PreorderNode<'_>> {
        let mut out = Vec::new();
        let mut counter = 0usize;
        for (pos, root) in self.roots.iter().enumerate() {
            visit(root, None, pos, &mut counter, &mut out);
        }
        out
    }

    /// Actions in preorder, each paired with its zero-based preorder index.
    /// Thin projection of [`Transaction::preorder_nodes`] for callers that only
    /// need the index (consistency, projection).
    pub fn preorder(&self) -> Vec<(usize, &Action)> {
        self.preorder_nodes()
            .iter()
            .map(|n| (n.index, n.action))
            .collect()
    }
}

fn visit<'a>(
    action: &'a Action,
    parent: Option<usize>,
    child_pos: usize,
    counter: &mut usize,
    out: &mut Vec<PreorderNode<'a>>,
) {
    let index = *counter;
    *counter += 1;
    out.push(PreorderNode { index, parent, child_pos, action });
    if let Action::Exercise(ex) = action {
        for (pos, child) in ex.consequences.iter().enumerate() {
            visit(child, Some(index), pos, counter, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CodeRef, ContractId, PartyId};
    use crate::fm;

    fn create(local: u32) -> Action {
        Action::Create(Create { salt: crate::Salt([0; 32]), created_at: 0, package: crate::PackageId([7; 32]),
            contract_id: ContractId(format!("c{local}")),
            code_ref: CodeRef::new("mod", "Iou"),
            signatories: crate::NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: fm!{"amount" => 1i64},
        })
    }

    #[test]
    fn preorder_visits_roots_then_consequences_depth_first() {
        // root0 = Exercise with two consequences [create(1), create(2)]; root1 = create(3)
        let tx = Transaction {
            seed: crate::Seed::ZERO,
            submitters: vec![PartyId("alice".into())],
            roots: vec![
                Action::Exercise(Exercise {
                    target: crate::ContractId("0#0".into()),
                    choice: "Do".into(),
                    actors: crate::NonEmpty::one(PartyId("alice".into())),
                    choice_observers: vec![],
                    argument: fm!{},
                    consuming: false,
                    consequences: vec![create(1), create(2)],
                    interface: None,
                }),
                create(3),
            ],
        };
        let order: Vec<usize> = tx.preorder().iter().map(|(i, _)| *i).collect();
        assert_eq!(order, vec![0, 1, 2, 3]);
    }

    #[test]
    fn preorder_nodes_carry_parent_and_child_position() {
        // Same shape as above: root0 = Exercise[create(1), create(2)]; root1 = create(3).
        let tx = Transaction {
            seed: crate::Seed::ZERO,
            submitters: vec![PartyId("alice".into())],
            roots: vec![
                Action::Exercise(Exercise {
                    target: crate::ContractId("0#0".into()),
                    choice: "Do".into(),
                    actors: crate::NonEmpty::one(PartyId("alice".into())),
                    choice_observers: vec![],
                    argument: fm!{},
                    consuming: false,
                    consequences: vec![create(1), create(2)],
                    interface: None,
                }),
                create(3),
            ],
        };
        let nodes = tx.preorder_nodes();
        let shape: Vec<(usize, Option<usize>, usize)> =
            nodes.iter().map(|n| (n.index, n.parent, n.child_pos)).collect();
        assert_eq!(
            shape,
            vec![
                (0, None, 0),    // root0 exercise, first root
                (1, Some(0), 0), // create(1), first consequence of node 0
                (2, Some(0), 1), // create(2), second consequence of node 0
                (3, None, 1),    // root1 create, second root
            ]
        );
    }

    #[test]
    fn transactions_compare_by_value() {
        let mk = || Transaction {
            seed: crate::Seed::ZERO,
            submitters: vec![PartyId("alice".into())],
            roots: vec![create(0)],
        };
        assert_eq!(mk(), mk());
        let mut different = mk();
        different.submitters = vec![PartyId("bob".into())];
        assert_ne!(mk(), different);
    }
}
