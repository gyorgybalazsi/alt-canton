//! §6.5's per-view inclusion spine, and §9's check 1.
//!
//! A step carries one ancestor's four field hashes and its full list of subview
//! hashes. §6.6 makes those exactly what recomputing that ancestor's view hash
//! needs, so a recipient walks from its own view hash to the root hash and the
//! walk is an inclusion proof rather than a tour of opaque values.
//!
//! A step carries no informees and no content. §6.5 is explicit: a recipient
//! learns how many subviews each ancestor has and nothing else about it. That
//! bound is why `grounding.rs` judges authorization only over views the
//! recipient holds in full, and never reads a spine step.

use crate::hash::{field_hashes, root_hash, subview_hashes, view_hash, view_hash_from_parts,
    FieldHashes, Hash};
use crate::signature::Signature;
use crate::view::View;
use altcanton_model::PartyId;
use std::collections::BTreeSet;

/// One ancestor, and the whole preimage of its view hash.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AncestorStep {
    pub fields: FieldHashes,
    pub subview_hashes: Vec<Hash>,
}

impl AncestorStep {
    fn of(v: &View) -> AncestorStep {
        AncestorStep { fields: field_hashes(v), subview_hashes: subview_hashes(v) }
    }

    fn recompute(&self) -> Hash {
        view_hash_from_parts(&self.fields, &self.subview_hashes)
    }
}

/// One maximal view, with its own ancestor chain, root-first.
#[derive(Clone, PartialEq, Debug)]
pub struct TopView {
    pub spine: Vec<AncestorStep>,
    pub view: View,
}

/// What one recipient participant receives for one transaction. `submitters` and
/// `root_view_hashes` are the whole preimage of `root_hash`, so a recipient
/// recomputes it (§6.6, as settled on 2026-08-30).
#[derive(Clone, PartialEq, Debug)]
pub struct ViewEnvelope {
    pub root_hash: Hash,
    pub submitters: Vec<PartyId>,
    pub root_view_hashes: Vec<Hash>,
    /// The ledger time design, L2: the time the submitter chose, which the root
    /// hash covers. A recipient re-runs the contract at it, and L5 checks it
    /// against the record time.
    pub ledger_time: i64,
    pub tops: Vec<TopView>,
    /// Piece 5-2: the submitting participant's signature over
    /// `signature::request_hash`, the same one its informee tree carries.
    /// [`envelope_for`] leaves it zero; check 0 verifies it.
    pub request_signature: Signature,
    /// Piece 5-3 (K4): each external submitter's signatures, by its own party
    /// keys over `signature::party_hash`, as many as its threshold asks (A4b).
    /// Empty for a request whose submitters are all local; check 0 requires
    /// exactly the external ones.
    pub party_signatures: Vec<(PartyId, Signature)>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InclusionError {
    /// This view's hash is absent from the subview hashes of the ancestor
    /// directly above it.
    NotInParent { top: usize, step: usize },
    /// The outermost recomputed hash is not one of the transaction's root views.
    RootViewNotListed { top: usize },
    /// The root view hashes and the submitters do not produce the declared root
    /// hash. An edited submitter list arrives here.
    RootHashMismatch { declared: Hash, computed: Hash },
}

fn meets(v: &View, parties: &BTreeSet<PartyId>) -> bool {
    v.informees.iter().any(|i| parties.contains(&i.party))
}

/// §6.5's addressing: the maximal views whose informees meet these parties, each
/// with its spine. A maximal view carries its subviews inside it, so no view is
/// selected twice.
///
/// This computes the addressing and does not deliver it. Putting the result on
/// the wire is branch three's work.
pub fn envelope_for(root_views: &[View], submitters: &[PartyId], ledger_time: i64,
    parties: &BTreeSet<PartyId>) -> ViewEnvelope
{
    let root_view_hashes: Vec<Hash> = root_views.iter().map(view_hash).collect();
    let mut tops = Vec::new();
    for v in root_views {
        collect_tops(v, &mut Vec::new(), parties, &mut tops);
    }
    ViewEnvelope {
        root_hash: root_hash(&root_view_hashes, submitters, ledger_time),
        submitters: submitters.to_vec(),
        root_view_hashes,
        ledger_time,
        tops,
        request_signature: altcanton_model::Signature::unsigned(),
        party_signatures: vec![],
    }
}

fn collect_tops(v: &View, spine: &mut Vec<AncestorStep>, parties: &BTreeSet<PartyId>,
    out: &mut Vec<TopView>)
{
    if meets(v, parties) {
        out.push(TopView { spine: spine.clone(), view: v.clone() });
        return;
    }
    spine.push(AncestorStep::of(v));
    for s in &v.subviews {
        collect_tops(&s.view, spine, parties, out);
    }
    spine.pop();
}

/// §9's check 1, for every top view in one envelope. Recompute each view's hash,
/// walk its spine outward, and land on a root view the declared root hash
/// commits to.
pub fn check_inclusion(env: &ViewEnvelope) -> Result<(), InclusionError> {
    for (t, top) in env.tops.iter().enumerate() {
        let mut here = view_hash(&top.view);
        // The spine is root-first, so the walk outward runs it backwards.
        for (s, step) in top.spine.iter().enumerate().rev() {
            if !step.subview_hashes.contains(&here) {
                return Err(InclusionError::NotInParent { top: t, step: s });
            }
            here = step.recompute();
        }
        if !env.root_view_hashes.contains(&here) {
            return Err(InclusionError::RootViewNotListed { top: t });
        }
    }
    let computed = root_hash(&env.root_view_hashes, &env.submitters, env.ledger_time);
    if computed != env.root_hash {
        return Err(InclusionError::RootHashMismatch { declared: env.root_hash, computed });
    }
    Ok(())
}
