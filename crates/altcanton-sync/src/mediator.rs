//! §10's mediator. It runs inside the synchronizer binary as a second service,
//! and nothing wires it into one yet — branch three does that.
//!
//! It reads hashes and the informee data, and never view content. §4's fourth
//! rule is what that preserves, and the informee data was always its input.

use altcanton_validation::hash::{informee_hash, root_hash_from_parts, view_hash_from_parts,
    FieldHashes, Hash};
use altcanton_validation::informee::{InformeeTree, InformeeView};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::view::Role;
use std::collections::{BTreeMap, BTreeSet};

/// §10's first two checks, run before the mediator waits for any response.
///
/// A malformed tree is rejected at once, so no participant spends interpretation
/// work on it. An unanswerable view is rejected for a different reason: a view
/// that nobody must answer for is a view that nobody checks, and §18's theorem
/// loses its coverage at exactly that view.
pub fn check_tree(tree: &InformeeTree) -> Result<(), ViewRejection> {
    // 1. Every view's own hash must come out of the six fields beside it. This
    //    is what stops a submitter declaring one confirming set to the mediator
    //    and another to the recipients. §18.2's unanimity rests on it.
    let mut by_hash: BTreeMap<Hash, &InformeeView> = BTreeMap::new();
    for (i, v) in tree.views.iter().enumerate() {
        let recomputed = recompute(v);
        if recomputed != v.view_hash {
            return Err(ViewRejection::new(ReasonCode::MalformedTree, format!(
                "view {i} declares {} and its fields produce {recomputed}", v.view_hash)));
        }
        if by_hash.insert(v.view_hash, v).is_some() {
            return Err(ViewRejection::new(ReasonCode::MalformedTree,
                format!("view {i} repeats a view hash already in the tree")));
        }
    }

    // 2. Every parent hash must commit to its children's hashes, and every
    //    child must have one parent at most.
    let mut claimed: BTreeSet<Hash> = BTreeSet::new();
    for (i, v) in tree.views.iter().enumerate() {
        for h in &v.subview_hashes {
            if !by_hash.contains_key(h) {
                return Err(ViewRejection::new(ReasonCode::MalformedTree,
                    format!("view {i} names subview {h}, which is not in this tree")));
            }
            if !claimed.insert(*h) {
                return Err(ViewRejection::new(ReasonCode::MalformedTree,
                    format!("two parents claim subview {h}")));
            }
        }
    }

    // 3. The declared roots must be exactly the views nobody claims. A declared
    //    root that does not match its own tree would otherwise pass, and every
    //    response would then name a view the mediator does not know.
    let declared: BTreeSet<Hash> = tree.root_view_hashes.iter().copied().collect();
    let unclaimed: BTreeSet<Hash> =
        tree.views.iter().map(|v| v.view_hash).filter(|h| !claimed.contains(h)).collect();
    if declared != unclaimed {
        return Err(ViewRejection::new(ReasonCode::MalformedTree,
            "the declared root views are not the views nobody claims".to_string()));
    }
    let computed = root_hash_from_parts(&tree.root_view_hashes, tree.submitters_hash);
    if computed != tree.root_hash {
        return Err(ViewRejection::new(ReasonCode::MalformedTree,
            format!("the tree declares root {} and computes {computed}", tree.root_hash)));
    }

    // 4. Answerability. This runs against declared data, and that is why it
    //    exists: §6.2 guarantees a confirming party from a view's true content,
    //    and §4 keeps the mediator away from content.
    for (i, v) in tree.views.iter().enumerate() {
        let confirming = v.informees.iter().filter(|inf| inf.role == Role::Confirming).count();
        if confirming == 0 {
            return Err(ViewRejection::new(ReasonCode::UnanswerableView,
                format!("view {i} declares no confirming party")));
        }
        if v.threshold != confirming {
            return Err(ViewRejection::new(ReasonCode::UnanswerableView, format!(
                "view {i} declares threshold {} against {confirming} confirming parties",
                v.threshold)));
        }
    }
    Ok(())
}

fn recompute(v: &InformeeView) -> Hash {
    view_hash_from_parts(&FieldHashes {
        core: v.core_hash,
        inputs: v.inputs_hash,
        informees: informee_hash(&v.informees, v.threshold),
        anchors: v.anchors_hash,
    }, &v.subview_hashes)
}
