//! §9's check 6: Canton's gap rule for a top view below the root.
//!
//! **Canton's rule** (amended 2026-11-30): the submitters authorize every root
//! action, and an exercise's consequences are authorized by the target's
//! signatories and the exercise's actors, **and by no one else**. Authority
//! goes down one level. Source:
//! <https://docs.canton.network/overview/reference/ledger-model/integrity>,
//! "Authorization context" and "Well-authorization", read 2026-11-30.
//!
//! **Only the gap rule lives here since 2026-12-04.** Until then this check also
//! judged every parent-child edge of a top's subtree, its *internal* half. The
//! interpreter now checks authorization as it goes (design 2026-12-04, A1), so
//! conformance, which re-runs the whole subtree, rejects an internally
//! unauthorized subtree before check 6 is reached. Canton does the same: its
//! engine checks authorization during model conformance, and its
//! `AuthorizationValidator` holds only the rule below. A participant that
//! cannot re-run a subtree rejects it at conformance too, so no view escapes
//! both.
//!
//! **The gap rule.** A root top's action is check 5's, against the submitters.
//! A top below the root hangs from a parent this participant was not sent, so
//! its authority cannot be seen here. Canton then requires that **no required
//! authorizer of that action is hosted here**: had this participant hosted one,
//! that party would sit in the parent's authorization context, would therefore
//! confirm the parent, and this participant would have been sent the parent
//! view. Receiving the view without its parent is itself the evidence of a gap.
//! A required authorizer hosted elsewhere is judged by its own participant,
//! which runs this same check.
//!
//! This reimplements the rule in Canton's
//! `community/participant/src/main/scala/com/digitalasset/canton/participant/protocol/validation/AuthorizationValidator.scala`,
//! `checkAuthorizersAreNotHosted`, read on 2026-11-30 at canton `3694e3f`. Its
//! comment gives the reason: "If this participant hosts an authorizer, it should
//! also have received the parent view."
//!
//! The check quantifies over **required authorizers** and not over confirming
//! parties. The two differ by the target's signatories, which an exercise adds
//! to its consequences' context precisely because they are not required of the
//! exercise itself.

use crate::reason::{ReasonCode, ViewRejection};
use crate::spine::{TopView, ViewEnvelope};
use altcanton_model::transaction::Action;
use altcanton_model::PartyId;
use std::collections::BTreeSet;

/// The parties an action needs authority from: a create's signatories, an
/// exercise's or a fetch's actors. This is `check_root_authorization`'s rule
/// (`partial.rs:17`) and `authorize`'s (`authorization.rs`), stated once for
/// one action.
pub fn required_authorizers(action: &Action) -> Vec<PartyId> {
    match action {
        Action::Create(c) => c.signatories.to_vec(),
        Action::Exercise(ex) => ex.actors.to_vec(),
        Action::Fetch(f) => f.actors.to_vec(),
    }
}

/// §9's check 6 over one envelope. Every top.
///
/// **A caller that answers per view calls [`check_top_grounding`] instead.**
/// This one returns on the first top that fails, so its single answer cannot
/// say which top failed. The recipient pipeline calls the per-top entry, so
/// this one has no caller outside `tests/grounding.rs`.
pub fn check_envelope_grounding(env: &ViewEnvelope, hosted: &BTreeSet<PartyId>)
    -> Result<(), ViewRejection>
{
    env.tops.iter().try_for_each(|top| check_top_grounding(top, hosted))
}

/// §9's check 6 over one top view. A top is the root when its spine is empty,
/// and a root top passes here: its action is check 5's.
///
/// It reads no store, no spine step, no submitter and no declared informee
/// list: only the top's own action and the parties this participant hosts.
pub fn check_top_grounding(top: &TopView, hosted: &BTreeSet<PartyId>)
    -> Result<(), ViewRejection>
{
    if top.spine.is_empty() { return Ok(()); }
    // Unreachable through `validate_envelope`: it runs check 6 for a top only
    // once every verdict under that top is still `Ok`, and `whole_subtree_checks`
    // reassembles the top before any of them can be. A caller without that gate
    // reaches this arm. §7.2's `Reassembly` row (decision 2) is what it reports,
    // and it is a `ViewRejection` rather than an `.expect()` because this
    // function reads attacker-influenced data.
    let subtree = top.view.subtree()
        .map_err(|e| ViewRejection::new(ReasonCode::Reassembly, format!("{e:?}")))?;
    for q in required_authorizers(&subtree) {
        if hosted.contains(&q) {
            return Err(ViewRejection::new(ReasonCode::Grounding, format!(
                "the view's top action needs authority from {}, which this participant \
                 hosts, but this participant was not sent the parent view that would \
                 authorize it", q.0)));
        }
    }
    Ok(())
}
