//! §11's two-phase apply path.
//!
//! Phase one: a delivered confirmation request. Run §9's checks over every
//! view received, take the locks for the views this participant would apply,
//! and answer the mediator for the views it confirms.
//!
//! Phase two: a delivered verdict. Audit it, then write the views that passed
//! and release the locks, or release them and write nothing. Task 8 adds it.
//!
//! **Pending state and locks live in memory, keyed by root hash.** Delivery is
//! live-only, so a restart already loses everything in flight. Persisting this
//! buys nothing until durable catch-up exists, and §17 keeps that out of scope.

use crate::confirm::{validate_envelope, views_in_order};
use altcanton_execution::interp::Interpreter;
use altcanton_model::transaction::Action;
use altcanton_model::{ContractId, PartyId};
use altcanton_validation::view::CoreKind;
use altcanton_validation::{consumed_and_held, ConfirmationResponse, Hash, LedgerStore,
    LockRegistry, ReasonCode, Role, StoreError, View, ViewEnvelope, ViewRejection, ViewResponse};
use std::collections::{BTreeMap, BTreeSet};

/// What this participant needs at verdict time about one request it answered.
pub struct Pending {
    pub root_hash: Hash,
    pub submitters: Vec<PartyId>,
    /// The tops that passed every check, reassembled. Written on an approve.
    pub passed: Vec<Action>,
    /// One entry per view this participant's own checks rejected, carrying the
    /// gate it failed. **Not a count**: §11 has the apply path write one
    /// warning per discarded view naming that view's failed gate, and a count
    /// cannot name a gate.
    pub discarded: Vec<ViewRejection>,
    /// What it told the mediator, so §11's own-answer check can compare.
    pub sent: Vec<ViewResponse>,
    /// Every view this participant holds, with the confirming parties that
    /// view declares. §11's second audit check quantifies over exactly this,
    /// and §19 point 15 is the accept: a view it does not hold reaches it as a
    /// hash, and nothing reads a party out of a hash.
    pub confirming_by_view: BTreeMap<Hash, Vec<PartyId>>,
    /// Contracts a kept view consumes that a discarded view created. §19 point
    /// 5: the apply path names every one of them, in a warning of its own.
    pub tolerated: Vec<ContractId>,
}

#[derive(Default)]
pub struct ApplyState {
    locks: LockRegistry,
    pending: BTreeMap<Hash, Pending>,
}

impl ApplyState {
    pub fn new() -> ApplyState { ApplyState::default() }

    /// What this participant recorded for one request it answered, if it is
    /// still in flight. Task 8's verdict phase reads it; a test reads it to
    /// show the duplicate path left it alone.
    pub fn pending(&self, root: &Hash) -> Option<&Pending> { self.pending.get(root) }

    /// Phase one. Returns the response to send, or `None` when this
    /// participant confirms no view of this request — §11's participant with
    /// nothing to reject with.
    ///
    /// `node` is this participant's identifier, and it fills
    /// `ConfirmationResponse.sender`. §7.2 keeps the sender out of the encoded
    /// body, so the codec takes it as an argument; the model type carries it
    /// and nothing else here can supply it.
    ///
    /// **A `StoreError` leaves through `?`**, per §19 point 18: the
    /// participant answers for no view of that request, and stops.
    pub fn on_envelope(
        &mut self,
        node: &str,
        env: &ViewEnvelope,
        interp: &Interpreter,
        hosted: &BTreeSet<PartyId>,
        store: &dyn LedgerStore,
    ) -> Result<Option<ConfirmationResponse>, StoreError> {
        // §11: two in-flight requests can share a root hash, because §6.6
        // makes it content-addressed. **Rejected before validation, and
        // recorded nowhere.** `self.pending` is keyed by root hash, so an
        // insert here would overwrite the live entry and lose the first
        // request's `passed` subtrees — §16 asks for a test of exactly that.
        if self.locks.is_pending(env.root_hash) {
            let r = ViewRejection::new(
                ReasonCode::DuplicateRequest,
                format!("root {} is already in flight on this participant", env.root_hash),
            );
            return Ok(refusal(node, env, hosted, &r));
        }

        let verdicts = validate_envelope(env, interp, hosted, &self.locks, store)?;

        // The tops every one of whose views passed, reassembled, and the
        // contracts those tops consume. `at` walks the verdict list in the
        // order `validate_envelope` built it, which is `views_in_order` per
        // top — the two orders agree by construction, which is why
        // `views_in_order` is public rather than duplicated here.
        let mut passed: Vec<Action> = Vec::new();
        let mut lock_ids: Vec<ContractId> = Vec::new();
        let mut at = 0usize;
        for top in &env.tops {
            let n = views_in_order(&top.view).len();
            let all_ok = verdicts[at..at + n].iter().all(|v| v.outcome.is_ok());
            if all_ok && let Ok(sub) = top.view.subtree() {
                passed.push(sub);
                lock_ids.extend(consumed_and_held(&top.view, store)?);
            }
            at += n;
        }

        // §11: it locks for the views it would apply. `take` also records this
        // root as pending even when it locks nothing, which is what lets
        // `release` run one way at verdict time.
        if let Err(r) = self.locks.take(env.root_hash, lock_ids) {
            // Unreachable while check 8 runs before this and the duplicate
            // guard above has already returned: check 8 rejects a view
            // consuming a contract another root holds. Rejected rather than
            // unwrapped all the same, because this reads attacker-influenced
            // data. **`take` failed, so it recorded nothing** — returning here
            // leaves no half-built pending entry behind.
            return Ok(refusal(node, env, hosted, &r));
        }

        // One response entry per view this participant confirms, and one
        // `Pending` for the verdict phase.
        let mut sent = Vec::new();
        let mut discarded = Vec::new();
        let mut confirming_by_view = BTreeMap::new();
        let mut at = 0usize;
        for top in &env.tops {
            for v in views_in_order(&top.view) {
                let verdict = &verdicts[at];
                at += 1;
                confirming_by_view.insert(verdict.view_hash, confirming(v));
                if let Err(r) = &verdict.outcome { discarded.push(r.clone()); }
                let mine = mine(v, hosted);
                // §11: it answers only for views where it hosts a confirming
                // party. §10 warns on a response from a participant hosting
                // none of that view's confirming parties, so an entry here
                // would make the mediator warn on every honest participant.
                if mine.is_empty() { continue; }
                sent.push(ViewResponse {
                    view_hash: verdict.view_hash,
                    parties: mine,
                    approve: verdict.outcome.is_ok(),
                    reason: verdict.outcome.as_ref().err().cloned(),
                });
            }
        }

        let tolerated = tolerated_inputs(env, &verdicts);
        self.pending.insert(env.root_hash, Pending {
            root_hash: env.root_hash,
            submitters: env.submitters.clone(),
            passed,
            discarded,
            sent: sent.clone(),
            confirming_by_view,
            tolerated,
        });
        Ok(response(node, env.root_hash, sent))
    }
}

/// A response, or `None` when there is nothing to say. §11: a participant that
/// confirms nothing has nothing to reject with — it discards what failed,
/// applies what passed, and warns.
fn response(node: &str, root_hash: Hash, views: Vec<ViewResponse>)
    -> Option<ConfirmationResponse>
{
    if views.is_empty() { return None; }
    Some(ConfirmationResponse { sender: node.to_string(), root_hash, views })
}

/// Every view refused under one rejection, for the two paths that reject an
/// envelope whole. **It records no `Pending`**: both callers are refusing
/// before any state exists for this root, and the duplicate path would
/// otherwise overwrite a live entry.
fn refusal(node: &str, env: &ViewEnvelope, hosted: &BTreeSet<PartyId>, r: &ViewRejection)
    -> Option<ConfirmationResponse>
{
    let mut views = Vec::new();
    for top in &env.tops {
        for v in views_in_order(&top.view) {
            let mine = mine(v, hosted);
            if mine.is_empty() { continue; }
            views.push(ViewResponse {
                view_hash: altcanton_validation::hash::view_hash(v),
                parties: mine,
                approve: false,
                reason: Some(r.clone()),
            });
        }
    }
    response(node, env.root_hash, views)
}

/// The confirming informees this participant hosts.
fn mine(v: &View, hosted: &BTreeSet<PartyId>) -> Vec<PartyId> {
    v.informees.iter()
        .filter(|i| i.role == Role::Confirming && hosted.contains(&i.party))
        .map(|i| i.party.clone())
        .collect()
}

/// Every confirming party a view declares, hosted here or not. §11's second
/// audit check reads this, and it must not be narrowed to the hosted ones.
fn confirming(v: &View) -> Vec<PartyId> {
    v.informees.iter()
        .filter(|i| i.role == Role::Confirming)
        .map(|i| i.party.clone())
        .collect()
}

/// §19's fifth point. Every contract a kept view consumes that a discarded view
/// created.
///
/// **`check_consistency_tolerant` passes such a contract**, as an input this
/// participant does not hold: the view that would have created it is one this
/// participant rejected, so the id resolves to nothing here. The apply path
/// names every one of them in a warning of its own, which is why this returns
/// the ids rather than a count.
///
/// It walks `env.tops` with `views_in_order` in step with `verdicts`, exactly
/// as `on_envelope` does above, so the two agree about which verdict belongs
/// to which view.
fn tolerated_inputs(env: &ViewEnvelope, verdicts: &[crate::confirm::ViewVerdict])
    -> Vec<ContractId>
{
    let mut created_by_discarded: BTreeSet<ContractId> = BTreeSet::new();
    let mut consumed_by_kept: Vec<ContractId> = Vec::new();
    let mut at = 0usize;
    for top in &env.tops {
        for v in views_in_order(&top.view) {
            let kept = verdicts[at].outcome.is_ok();
            at += 1;
            for a in &v.core {
                match &a.kind {
                    CoreKind::Create(c) if !kept => {
                        created_by_discarded.insert(c.contract_id.clone());
                    }
                    CoreKind::Exercise(ex) if kept && ex.consuming => {
                        consumed_by_kept.push(ex.target.clone());
                    }
                    _ => {}
                }
            }
        }
    }
    // Deduplicated by the intersection itself: a `BTreeSet` on one side, and a
    // second set on the other so one contract consumed twice is named once.
    consumed_by_kept
        .into_iter()
        .filter(|id| created_by_discarded.contains(id))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
