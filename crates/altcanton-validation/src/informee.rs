//! §7.2's informee tree: the blinded projection of a view tree that the mediator
//! receives.
//!
//! A view's content reaches the mediator as three opaque field hashes. Its
//! informee data reaches it in the clear, which it needs anyway to know who to
//! wait for. §6.6's field-wise hash is what makes those six values the whole
//! preimage of the view hash, so the mediator recomputes it and reads nothing.

use crate::hash::{field_hashes, root_hash_from_parts, submitters_hash, subview_hashes, view_hash,
    Hash};
use crate::signature::Signature;
use crate::view::{Informee, View};
use altcanton_model::PartyId;

/// One view, blinded. There is no threshold field on `AncestorStep` because a
/// recipient needs only the informee hash; the mediator needs the threshold in
/// the clear, so it is here.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct InformeeView {
    pub view_hash: Hash,
    pub core_hash: Hash,
    pub inputs_hash: Hash,
    pub anchors_hash: Hash,
    pub informees: Vec<Informee>,
    pub threshold: usize,
    pub subview_hashes: Vec<Hash>,
}

/// The whole transaction, blinded. `submitters_hash` rather than the submitters:
/// the mediator needs the root hash to recompute and it never reads a submitter
/// name, so §4's fourth rule keeps the names away from it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct InformeeTree {
    pub root_hash: Hash,
    pub submitters_hash: Hash,
    pub root_view_hashes: Vec<Hash>,
    /// The ledger time design, L2: a transaction's ledger time, which its root
    /// hash covers, and `None` for a reassignment, whose root hash carries none.
    /// The mediator recomputes the root hash in the form this selects.
    pub ledger_time: Option<i64>,
    pub views: Vec<InformeeView>,
    /// Piece 5-2: the submitting participant's member key over
    /// `signature::request_hash`. [`informee_tree`] leaves it zero, and the
    /// submitter signs once the domain is chosen.
    pub request_signature: Signature,
}

/// Build the tree a submitter sends to the mediator. Every view in the
/// transaction appears, root views first, each view before its own subviews.
pub fn informee_tree(root_views: &[View], submitters: &[PartyId], ledger_time: i64) -> InformeeTree {
    let root_view_hashes: Vec<Hash> = root_views.iter().map(view_hash).collect();
    let subs = submitters_hash(submitters);
    let mut views = Vec::new();
    for v in root_views { push_view(v, &mut views); }
    InformeeTree {
        root_hash: root_hash_from_parts(&root_view_hashes, subs, ledger_time),
        submitters_hash: subs,
        root_view_hashes,
        ledger_time: Some(ledger_time),
        views,
        request_signature: altcanton_model::Signature::unsigned(),
    }
}

fn push_view(v: &View, out: &mut Vec<InformeeView>) {
    let f = field_hashes(v);
    out.push(InformeeView {
        view_hash: view_hash(v),
        core_hash: f.core,
        inputs_hash: f.inputs,
        anchors_hash: f.anchors,
        informees: v.informees.clone(),
        threshold: v.threshold,
        subview_hashes: subview_hashes(v),
    });
    for s in &v.subviews { push_view(&s.view, out); }
}
