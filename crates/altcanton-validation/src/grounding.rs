//! §9's check 6: every required authorizer of every core action is grounded.
//!
//! A party is grounded when it is a submitter, or when it confirms a strict
//! action-ancestor of the action it authorizes. §18 proves this is the inductive
//! step that Layer 1's whole-transaction authorization gives, restricted to what
//! one participant can see.
//!
//! The check quantifies over **required authorizers** and not over confirming
//! parties. The two differ by the target's signatories, which an exercise adds
//! to the child scope precisely because they are not in the parent's. A check
//! over confirming parties would reject almost every nested exercise, and
//! `a_nested_exercise_whose_target_signatory_is_not_in_scope_is_accepted` is the
//! test that says so.

use crate::projection::{action_confirmers, index_local_stakeholders, LocalIndex};
use crate::reason::{ReasonCode, ViewRejection};
use crate::store::{LedgerStore, StoreError};
use crate::spine::{TopView, ViewEnvelope};
use crate::view::{ContractIndex, View};
use altcanton_model::transaction::Action;
use altcanton_model::PartyId;
use std::collections::BTreeSet;

/// The parties an action needs authority from: a create's signatories, an
/// exercise's or a fetch's actors. This is `check_root_authorization`'s rule
/// (`partial.rs:17`) and `authorize`'s (`authorization.rs:45`), stated once for
/// one action.
pub fn required_authorizers(action: &Action) -> Vec<PartyId> {
    match action {
        Action::Create(c) => c.signatories.to_vec(),
        Action::Exercise(ex) => ex.actors.to_vec(),
        Action::Fetch(f) => f.actors.to_vec(),
    }
}

/// What descending into an exercise adds to the authorization scope: the
/// target's signatories, and the actors. `authorization.rs:50` opens that
/// block, and its two `extend` calls are the lines below it. §18.3's
/// identity says this equals that exercise's view's confirming parties, and
/// `action_confirmers` computes the same two sets for an exercise.
///
/// It exists as its own function so §18.3's test asserts the two **sets**
/// rather than an outcome. An outcome test stays green while the theorem's
/// load-bearing step drifts.
pub fn scope_increment(action: &Action, store: &dyn LedgerStore, locals: &LocalIndex)
    -> Result<Vec<PartyId>, StoreError>
{
    match action {
        Action::Exercise(_) => action_confirmers(action, store, locals),
        _ => Ok(Vec::new()),
    }
}

/// §9's check 6 over one envelope. Every top, and every view below it.
///
/// **It reads `submitters` and the views, and never a spine step.** The whole
/// envelope is the argument because a caller holds one, and because narrowing
/// it would hide that the spine is deliberately unused here. `check_inclusion`
/// is what makes the nesting trustworthy, and this walks the nesting.
///
/// # Preconditions
/// Check 7 (`check_view_informees`, in `checks.rs`) must already have passed
/// for every view of every top in `env`. This check reads a held ancestor's
/// *declared* informees (`v.informees`) as if they already equal that view's
/// recomputed informee set — it never recomputes them itself. Running this
/// before check 7 lets a mis-declared informee list ground a party that the
/// view's own content never actually confirmed. Nothing here enforces the
/// ordering.
///
/// That is the stronger form, stated here because a whole envelope is the unit.
/// [`check_top_grounding`] states the exact one.
///
/// **A caller that answers per view calls [`check_top_grounding`] instead.**
/// This one returns on the first top that fails, so its single answer cannot
/// say which top failed, and a caller folding that answer rejects every top.
/// The recipient pipeline calls the per-top entry for exactly that reason, so
/// this one has no caller outside `tests/grounding.rs` today. The tests there
/// that call it cover the per-top entry as well, through this thin loop.
pub fn check_envelope_grounding(env: &ViewEnvelope, hosted: &BTreeSet<PartyId>,
    store: &dyn LedgerStore) -> Result<Result<(), ViewRejection>, StoreError>
{
    for top in &env.tops {
        if let Err(r) = check_top_grounding(top, &env.submitters, hosted, store)? {
            return Ok(Err(r));
        }
    }
    Ok(Ok(()))
}

/// §9's check 6 over one top view and its subviews, which is the whole unit the
/// check reads: `check_view` starts a top with an empty ancestor chain and
/// extends it only with views below that same top, so no top's answer depends
/// on another's.
///
/// # Preconditions
/// Check 7 must already have passed for every view of this top that **has a
/// subview**. `check_view` reads a view's informees only through the
/// `held_ancestors` chain it hands down, so a leaf's own informees are read by
/// nobody, and a leaf's check 7 grounds nothing.
///
/// A caller that cannot tell the two apart passes the stronger condition —
/// check 7 passed for every view of the top — and loses only diagnosis. Issue
/// #90 carries that.
pub fn check_top_grounding(top: &TopView, submitters: &[PartyId],
    hosted: &BTreeSet<PartyId>, store: &dyn LedgerStore)
    -> Result<Result<(), ViewRejection>, StoreError>
{
    // A top view's ancestors sit outside this participant, so the chain starts
    // empty. Every view below it inherits a chain that is held in full.
    check_view(&top.view, &[], submitters, hosted, store)
}

fn check_view(v: &View, held_ancestors: &[&View], submitters: &[PartyId],
    hosted: &BTreeSet<PartyId>, store: &dyn LedgerStore)
    -> Result<Result<(), ViewRejection>, StoreError>
{
    // Unreachable through `validate_envelope`, and its gate is what makes that
    // true rather than §9's order alone: it runs check 6 for a top only once
    // every verdict under that top is still `Ok`, and `whole_subtree_checks`
    // reassembles the top before any of them can be. `View::subtree` reassembles
    // the subviews too, so a top that reassembled leaves nothing here to fail.
    // A caller without that gate reaches this arm.
    //
    // §7.2's `Reassembly` row (decision 2) is what this arm
    // reports rather than `Conformance` — a view that fails to reassemble here
    // is a structural fault in its own right, not check 3's fault under a
    // borrowed code. The arm stays a `ViewRejection` rather than an
    // `.expect()` because this function reads attacker-influenced data, and a
    // graceful rejection is worth more than a panic if a caller ever reaches
    // check 6 before check 3.
    let subtree = match v.subtree() {
        Ok(s) => s,
        Err(e) => return Ok(Err(ViewRejection::new(ReasonCode::Reassembly, format!("{e:?}")))),
    };
    let mut index = ContractIndex::new();
    for c in v.inputs_deep() { index.insert(c); }
    let layered = crate::checks::LayeredStore { inputs: &index, store };
    let locals = index_local_stakeholders(&crate::checks::shell(&subtree, submitters));

    let submitter_set: BTreeSet<&PartyId> = submitters.iter().collect();
    // Every party that confirms some held ancestor view. Check 7 has already
    // proved a view's declared informees equal its recomputed ones, so reading
    // the declaration here reads a checked value.
    let mut from_ancestors: BTreeSet<&PartyId> = BTreeSet::new();
    for a in held_ancestors {
        for i in &a.informees {
            if i.role == crate::view::Role::Confirming { from_ancestors.insert(&i.party); }
        }
    }

    for (i, action) in v.core.iter().enumerate() {
        let bare = action.kind.as_bare_action();
        // The strict action-ancestors of this core action, inside this core.
        let mut from_core: BTreeSet<PartyId> = BTreeSet::new();
        let mut at = action.parent;
        while let Some(anchor) = at {
            // Unreachable today: `v.subtree()` above already rejected any
            // parent anchor with `core_index >= v.core.len()`, so `.get` here
            // cannot miss. It stays a `ViewRejection` rather than an
            // `.expect()` because this function reads attacker-influenced
            // data, and a graceful rejection is worth more than a panic. It
            // becomes live the day a caller reaches this loop without having
            // reassembled the view first.
            let parent = match v.core.get(anchor.core_index) {
                Some(parent) => parent,
                None => return Ok(Err(ViewRejection::new(ReasonCode::Conformance,
                    format!("core action {i} anchors to {} which this view does not hold",
                        anchor.core_index)))),
            };
            for p in action_confirmers(&parent.kind.as_bare_action(), &layered, &locals)? {
                from_core.insert(p);
            }
            at = parent.parent;
        }

        for q in required_authorizers(&bare) {
            if submitter_set.contains(&q) { continue; }
            if from_core.contains(&q) { continue; }
            if from_ancestors.contains(&q) { continue; }
            // §18.6 bounds this. A party this participant does not host is
            // grounded, if at all, in a view delivered to the participant that
            // does host it. Nothing here can see that view, and nothing here
            // votes for that party either.
            if !hosted.contains(&q) { continue; }
            return Ok(Err(ViewRejection::new(ReasonCode::Grounding, format!(
                "core action {i} needs authority from {}, which is neither a submitter nor a \
                 confirmer of any ancestor this participant holds", q.0))));
        }
    }

    let mut below = held_ancestors.to_vec();
    below.push(v);
    for s in &v.subviews {
        if let Err(r) = check_view(&s.view, &below, submitters, hosted, store)? {
            return Ok(Err(r));
        }
    }
    Ok(Ok(()))
}
