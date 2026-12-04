//! §9's check 2, for one view: the node seeds it declares, and the contract ids
//! its creates declare.
//!
//! The outermost view's topmost seed is taken as given. Its parent sits in a
//! view this participant does not hold, and §6.5's spine carries hashes rather
//! than seeds, so nothing here can check it. Every other seed in the subtree
//! has its parent inside the view or inside the view above it.

use crate::view::{CoreKind, ReassemblyError, View};
use altcanton_model::fieldmap::canonical_bytes;
use altcanton_model::{derive_contract_id, derive_node_seed, derive_salt, ContractId, Salt, Seed};

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SeedError {
    /// A core action's declared seed does not derive from its parent core
    /// action's seed and the position the anchor gives.
    NodeSeed { core_index: usize, declared: Seed, derived: Seed },
    /// A subview's topmost seed does not derive from the core action it hangs
    /// from.
    SubviewSeed { subview: usize, declared: Seed, derived: Seed },
    /// A create's declared id does not derive from its own salt, the ledger time and
    /// its fields.
    ContractId { core_index: usize, declared: ContractId, derived: ContractId },
    /// A create's declared salt does not derive from its own node seed (L4).
    Salt { core_index: usize, declared: Salt, derived: Salt },
    /// A create's declared creation time is not the envelope's ledger time (L3).
    CreatedAt { core_index: usize, declared: i64, ledger_time: i64 },
    /// A core action's own parent anchor names a core action this view does
    /// not hold, so nothing says which seed it should derive from.
    ParentAnchorOutOfRange { core_index: usize, names: usize },
    /// A subview's anchor names a core action this view does not hold, so
    /// nothing says which seed the subview's topmost action should derive from.
    SubviewAnchorOutOfRange { subview: usize, names: usize },
    /// The view has no topmost core action, or two.
    Structure(ReassemblyError),
}

/// Check the view, and every view below it. Recursing is what makes a
/// subview's topmost seed checkable: the core action it hangs from is in the
/// view above, which the recipient holds by §6.5.
///
/// `ledger_time` is the envelope's, which the root hash covers. Every create in the
/// transaction was made at it (L3), so a create stamped with another time is refused
/// here, and so is an id that does not derive from it.
pub fn check_seeds_and_ids(view: &View, ledger_time: i64) -> Result<(), SeedError> {
    view.topmost().map_err(SeedError::Structure)?;

    for (i, action) in view.core.iter().enumerate() {
        if let Some(anchor) = action.parent {
            let parent = view.core.get(anchor.core_index)
                .ok_or(SeedError::ParentAnchorOutOfRange { core_index: i, names: anchor.core_index })?;
            let derived = derive_node_seed(&parent.node_seed, anchor.position);
            if derived != action.node_seed {
                return Err(SeedError::NodeSeed { core_index: i, declared: action.node_seed, derived });
            }
        }
        if let CoreKind::Create(c) = &action.kind {
            let salt = derive_salt(&action.node_seed);
            if salt != c.salt {
                return Err(SeedError::Salt { core_index: i, declared: c.salt, derived: salt });
            }
            if c.created_at != ledger_time {
                return Err(SeedError::CreatedAt { core_index: i, declared: c.created_at, ledger_time });
            }
            let derived = derive_contract_id(&salt, ledger_time, &c.package, &c.code_ref,
                &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
            if derived != c.contract_id {
                return Err(SeedError::ContractId {
                    core_index: i, declared: c.contract_id.clone(), derived });
            }
        }
    }

    for (i, sub) in view.subviews.iter().enumerate() {
        let parent = view.core.get(sub.anchor.core_index)
            .ok_or(SeedError::SubviewAnchorOutOfRange { subview: i, names: sub.anchor.core_index })?;
        let top = sub.view.topmost().map_err(SeedError::Structure)?;
        let derived = derive_node_seed(&parent.node_seed, sub.anchor.position);
        let declared = sub.view.core[top].node_seed;
        if derived != declared {
            return Err(SeedError::SubviewSeed { subview: i, declared, derived });
        }
        check_seeds_and_ids(&sub.view, ledger_time)?;
    }
    Ok(())
}
