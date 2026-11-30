//! §9's check 6: every action a recipient holds is authorized by Canton's rule.
//!
//! **Canton's rule** (amended 2026-11-30): the submitters authorize every root
//! action, and an exercise's consequences are authorized by the target's
//! signatories and the exercise's actors, **and by no one else**. Authority
//! goes down one level. Canton's ledger model calls a subtree whose every
//! consequence meets that rule *internally well-authorized*, and calls the
//! property common knowledge: every recipient can check it on what it holds.
//! Source: <https://docs.canton.network/overview/reference/ledger-model/integrity>,
//! "Authorization context" and "Well-authorization", read 2026-11-30.
//!
//! The check has two halves, one per top:
//!
//! - **Internal well-authorization** of the top's reassembled subtree. A
//!   recipient holds its top and every subview below it in full, so it can
//!   check every parent-child edge in that subtree, for every party, hosted or
//!   not.
//! - **The top's own action.** A root top's action is check 5's, against the
//!   submitters. A top below the root hangs from a parent this participant was
//!   not sent, so its authority cannot be seen here. Canton then requires that
//!   **no required authorizer of that action is hosted here**: had this
//!   participant hosted one, that party would sit in the parent's authorization
//!   context, would therefore confirm the parent, and this participant would
//!   have been sent the parent view. Receiving the view without its parent is
//!   itself the evidence of a gap. A required authorizer hosted elsewhere is
//!   judged by its own participant, which runs this same check.
//!
//! The second half reimplements the rule in Canton's
//! `community/participant/src/main/scala/com/digitalasset/canton/participant/protocol/validation/AuthorizationValidator.scala`,
//! `checkAuthorizersAreNotHosted`, read on 2026-11-30 at canton `3694e3f`. Its
//! comment gives the reason: "If this participant hosts an authorizer, it should
//! also have received the parent view." Canton checks the first half inside
//! its engine, during model conformance. Here the interpreter does not check
//! authorization, so the first half is explicit.
//!
//! Until 2026-11-30 this check grounded a party against any confirming party
//! of any held ancestor, and against the submitters at any depth. That was the
//! cumulative scope `authorization.rs` used to have, and Canton does not have it.
//!
//! The check quantifies over **required authorizers** and not over confirming
//! parties. The two differ by the target's signatories, which an exercise adds
//! to its consequences' context precisely because they are not required of the
//! exercise itself.

use crate::projection::{action_confirmers, index_local_stakeholders, LocalIndex};
use crate::reason::{ReasonCode, ViewRejection};
use crate::store::{LedgerStore, StoreError};
use crate::spine::{TopView, ViewEnvelope};
use crate::view::ContractIndex;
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

/// The authorization context an exercise gives its consequences: the target's
/// signatories, and the actors. Under Canton's rule this is the **whole**
/// context of a consequence, not an increment on its parent's. §18.3's identity
/// says this equals that exercise's view's confirming parties, and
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
/// **It reads the views, and never a spine step or the submitters.** The
/// root's own action against the submitters is check 5's. The whole
/// envelope is the argument because a caller holds one, and because narrowing
/// it would hide that the spine is deliberately unused here. `check_inclusion`
/// is what makes the nesting trustworthy, and this walks the nesting.
///
/// It reads no declared informee list. Every party set it compares comes from
/// the views' content and their input contracts, so it has no precondition on
/// check 7.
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
        if let Err(r) = check_top_grounding(top, hosted, store)? {
            return Ok(Err(r));
        }
    }
    Ok(Ok(()))
}

/// §9's check 6 over one top view and its subviews, which is the whole unit the
/// check reads. No top's answer depends on another's.
///
/// A top is the root when its spine is empty, which is how the recipient
/// pipeline tells check 5 to run.
pub fn check_top_grounding(top: &TopView,
    hosted: &BTreeSet<PartyId>, store: &dyn LedgerStore)
    -> Result<Result<(), ViewRejection>, StoreError>
{
    let v = &top.view;
    // Unreachable through `validate_envelope`: it runs check 6 for a top only
    // once every verdict under that top is still `Ok`, and `whole_subtree_checks`
    // reassembles the top before any of them can be. A caller without that gate
    // reaches this arm.
    //
    // §7.2's `Reassembly` row (decision 2) is what this arm reports rather than
    // `Conformance`: a view that fails to reassemble here is a structural fault
    // in its own right. The arm stays a `ViewRejection` rather than an
    // `.expect()` because this function reads attacker-influenced data.
    let subtree = match v.subtree() {
        Ok(s) => s,
        Err(e) => return Ok(Err(ViewRejection::new(ReasonCode::Reassembly, format!("{e:?}")))),
    };

    // The top's own action, when it hangs from a parent this participant was
    // not sent. See the module documentation for why a hosted authorizer here
    // is a gap. A root top's action is check 5's, not this one's.
    if !top.spine.is_empty() {
        for q in required_authorizers(&subtree) {
            if hosted.contains(&q) {
                return Ok(Err(ViewRejection::new(ReasonCode::Grounding, format!(
                    "the view's top action needs authority from {}, which this participant \
                     hosts, but this participant was not sent the parent view that would \
                     authorize it", q.0))));
            }
        }
    }

    let mut index = ContractIndex::new();
    for c in v.inputs_deep() { index.insert(c); }
    let layered = crate::checks::LayeredStore { inputs: &index, store };
    let locals = index_local_stakeholders(&crate::checks::shell(&subtree, &[]));
    check_internal(&subtree, &layered, &locals)
}

/// Internal well-authorization of one action: every consequence's required
/// authorizers lie in the context its parent exercise gives, and so on down.
/// The context is **only** the parent's target signatories and actors. Nothing
/// from above the parent reaches it.
fn check_internal(action: &Action, store: &dyn LedgerStore, locals: &LocalIndex)
    -> Result<Result<(), ViewRejection>, StoreError>
{
    let Action::Exercise(ex) = action else { return Ok(Ok(())) };
    let context: BTreeSet<PartyId> = scope_increment(action, store, locals)?.into_iter().collect();
    for child in &ex.consequences {
        for q in required_authorizers(child) {
            if !context.contains(&q) {
                return Ok(Err(ViewRejection::new(ReasonCode::Grounding, format!(
                    "a consequence of exercising {} on {} needs authority from {}, which is \
                     neither a signatory of that contract nor an actor of that exercise",
                    ex.choice, ex.target.0, q.0))));
            }
        }
        if let Err(r) = check_internal(child, store, locals)? { return Ok(Err(r)); }
    }
    Ok(Ok(()))
}
