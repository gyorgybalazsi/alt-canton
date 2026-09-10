//! §11's two-phase apply path.
//!
//! Phase one: a delivered confirmation request. Run §9's checks over every
//! view received, take the locks for the views this participant would apply,
//! and answer the mediator for the views it confirms.
//!
//! Phase two: a delivered verdict. Audit it, then write the views that passed
//! and release the locks, or release them and write nothing.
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
    LockRegistry, ReasonCode, Role, SettlementNotice, StoreError, Verdict, View, ViewEnvelope,
    ViewRejection, ViewResponse};
use std::collections::{BTreeMap, BTreeSet};

/// One top every check passed, reassembled, beside the view hashes it covers.
///
/// **The hashes are what design section 5 needs.** A verdict that credits this
/// participant with none of a top's views drops that top, and an `Action` alone
/// cannot say which views it came from.
pub struct PassedTop {
    pub views: Vec<Hash>,
    pub subtree: Action,
}

/// What this participant needs at verdict time about one request it answered.
pub struct Pending {
    pub root_hash: Hash,
    pub submitters: Vec<PartyId>,
    /// The tops that passed every check, reassembled. Written on an approve.
    pub passed: Vec<PassedTop>,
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
        let mut passed: Vec<PassedTop> = Vec::new();
        let mut lock_ids: Vec<ContractId> = Vec::new();
        let mut at = 0usize;
        for top in &env.tops {
            let n = views_in_order(&top.view).len();
            let all_ok = verdicts[at..at + n].iter().all(|v| v.outcome.is_ok());
            if all_ok && let Ok(sub) = top.view.subtree() {
                let views = verdicts[at..at + n].iter().map(|v| v.view_hash).collect();
                passed.push(PassedTop { views, subtree: sub });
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

/// §11's verdict audit. **All three checks apply to an approve verdict, and
/// only the first applies to a reject** — where it is vacuous, because the
/// first check is about a verdict that approves.
///
/// **Scoping checks 2 and 3 to an approve is not tidiness.** §10 settles on the
/// first rejection and stops reading, so a reject verdict's `counted` is
/// truncated by construction: views after the rejecting entry have no parties
/// in it, and this participant's own later answers are legitimately absent.
/// Checks 2 and 3 would fail on both counts, and `verdict_evidence` would become
/// the reason code on ordinary rejections — burying the dropped-response
/// detector §18.4's fourth item depends on.
///
/// **Check 2 subsumes an omission, and check 3 catches only an alteration.**
/// Check 2 quantifies over every confirming party of every held view, and check
/// 3 over this participant's own answers, which are a strict subset of those
/// pairs. So a `counted` missing an entry fails check 2 first, and what reaches
/// check 3 is an entry that is present and says something else.
/// `a_verdict_omitting_this_participants_own_answer_is_detected` is built on an
/// alteration for exactly that reason.
///
/// **It cannot check the fourth thing.** Recomputing §10's rule in full needs
/// the confirming parties of *every* view. This participant holds informee data
/// only for the views it is an informee of; every other view reaches it as a
/// hash, and nothing reads a party out of a hash. §19 point 15 is the accept,
/// and a fabricated approve for a view it does not hold is undetectable here.
///
/// **Check 1 reads this recipient's own views and no others, since the verdict
/// went addressed.** `narrow` (`altcanton-sync::mediator`) filters `counted` to
/// the views this participant received, so a verdict that approves while
/// carrying a rejecting entry for a view addressed elsewhere is caught by that
/// view's recipients rather than by everyone. **This is a neighbour of §19
/// point 15 and not the same statement:** that point accepts a fabricated
/// *approve* for a view this participant does not hold, and this accepts a
/// visible *rejection* it can no longer see. The verdict-privacy design records
/// it as its own accept, taken by the pilot on 2026-09-08.
///
/// **No detail here names a party.** This rejection is local, but §10's rule is
/// the one to follow when in doubt, and nothing an operator needs is lost: the
/// view hash identifies the row.
/// §11's check 2 carries design section 5's exception. A view this participant
/// holds that the verdict does not mention at all is **not** evidence of a
/// tampered verdict: it is what a submitter and a synchronizer disagreeing about
/// one party's participant produces. Rejecting the transaction for it would make
/// one misconfigured line diverge the ledger, so the view is dropped and named
/// in the `Ok` payload.
///
/// **A view the verdict does mention is checked exactly as before.** A missing
/// approve for a party of a credited view is still a rejection.
pub fn audit_verdict(v: &Verdict, p: &Pending) -> Result<Vec<Hash>, ViewRejection> {
    if !v.approve {
        return Ok(Vec::new());
    }
    for c in &v.counted {
        if !c.approve {
            return Err(ViewRejection::new(
                ReasonCode::VerdictEvidence,
                format!("the verdict approves while its counted entry for view {} rejects",
                    c.view_hash),
            ));
        }
    }
    let mut omitted = Vec::new();
    for (view_hash, parties) in &p.confirming_by_view {
        if !v.counted.iter().any(|c| c.view_hash == *view_hash) {
            // The verdict credits this participant with no such view. It was
            // sent a view the mediator did not address to it, which means two
            // party maps disagree. One view is lost, not the transaction.
            omitted.push(*view_hash);
            continue;
        }
        for party in parties {
            let found = v.counted.iter()
                .any(|c| c.view_hash == *view_hash && &c.party == party && c.approve);
            if !found {
                return Err(ViewRejection::new(
                    ReasonCode::VerdictEvidence,
                    format!("the verdict counts no approve for a confirming party of view {view_hash}"),
                ));
            }
        }
    }
    // **Check 3 does not follow check 2's skip, and that is deliberate.** An
    // uncredited view this participant *answered for* cannot come from two party
    // maps disagreeing: it answers only where it hosts a confirming party, it
    // declares that set on subscribe (`run.rs`), and `service.rs` refuses the
    // subscription unless the set equals the synchronizer's map for this node —
    // which is the map the mediator builds `recipients` from. So the only cause
    // is a mediator that dropped a view it should have credited, and §18.4 item
    // 4's own-answer check is what exists to catch that. Design section 5's
    // reason — one misconfigured line must not diverge the ledger — does not
    // reach this shape, so the tolerance stops here. The pilot settled it on
    // 2026-09-09, against a review that proposed skipping here too.
    for entry in &p.sent {
        for party in &entry.parties {
            match v.counted.iter()
                .find(|c| c.view_hash == entry.view_hash && &c.party == party)
            {
                Some(c) if c.approve == entry.approve => {}
                _ => {
                    return Err(ViewRejection::new(
                        ReasonCode::VerdictEvidence,
                        format!("the verdict does not carry this participant's own answer for view {}",
                            entry.view_hash),
                    ))
                }
            }
        }
    }
    Ok(omitted)
}

/// What a settled verdict leaves the caller to do.
pub struct Settled {
    pub root_hash: Hash,
    pub submitters: Vec<PartyId>,
    pub subtrees: Vec<Action>,
    /// One per view this participant's own checks rejected, carrying its gate.
    /// The caller writes one warning each, per §11.
    pub discarded: Vec<ViewRejection>,
    pub tolerated: Vec<ContractId>,
    /// `Some` when nothing is to be written: a reject verdict, or an audit this
    /// verdict failed.
    pub rejected: Option<ViewRejection>,
    /// Views this participant holds that the verdict does not mention. Design
    /// section 5: two party maps disagree, and the caller writes one warning
    /// each.
    pub omitted: Vec<Hash>,
    /// Views lost because the top holding them was dropped whole. **The caller
    /// counts these into `apply_views`' `discarded`**, or a node that wrote a
    /// strictly partial projection reports `Applied` to its client — the
    /// `discarded == 0` branch — and `PartiallyApplied` exists for exactly this
    /// meaning.
    pub dropped_views: usize,
}

impl ApplyState {
    /// Phase two. **The locks are released whichever way the verdict went**, and
    /// before the write: a failed write stops the loop, and a lock held by a
    /// stopped node is held by nobody.
    ///
    /// Returns `None` for a verdict naming a root this participant never had
    /// pending. A settled verdict is addressed to the participants that
    /// received a view, so normally this node never sees one for a root it did
    /// not answer. `None` means the root was dropped here — a restart loses
    /// pending state — or a `check_tree` rejection, which still broadcasts.
    /// Either way there is nothing to write and nothing to release.
    /// §7.1's settlement notice. **This root settled and no verdict was
    /// addressed here, so release and forget.**
    ///
    /// Issue #117, measured: a participant receives a view envelope this
    /// transaction's mediator does not place it for — one disagreeing
    /// `--party-map` line is enough — records a `Pending`, and locks every
    /// consumed contract its store holds, because `consumed_and_held` reads the
    /// store rather than the hosted parties. `on_verdict` is the only other
    /// caller of `release`, so without this the contract stays locked for the
    /// process's life and every later transaction consuming it fails with
    /// `conflict`.
    ///
    /// **It writes nothing.** A node the verdict was not addressed to holds no
    /// evidence that the transaction was approved, and §11 writes only against
    /// a verdict it audited. Returns whether an entry was actually dropped, so
    /// the caller warns exactly once and only when it means something.
    pub fn on_settlement_notice(&mut self, n: &SettlementNotice) -> bool {
        let had = self.pending.remove(&n.root_hash).is_some();
        self.locks.release(n.root_hash);
        had
    }

    pub fn on_verdict(&mut self, v: &Verdict) -> Option<Settled> {
        let p = self.pending.remove(&v.root_hash)?;
        self.locks.release(v.root_hash);
        let (rejected, omitted) = match audit_verdict(v, &p) {
            Err(r) => (Some(r), Vec::new()),
            Ok(_) if !v.approve => (Some(v.reason.clone().unwrap_or_else(|| {
                ViewRejection::new(ReasonCode::VerdictEvidence,
                    "the verdict rejects and carries no reason")
            })), Vec::new()),
            Ok(omitted) => (None, omitted),
        };
        // A top holding a view the verdict never credited is dropped whole,
        // exactly as a top holding a locally discarded view already is: no
        // verdict blessed it for this participant.
        let mut dropped_views = 0usize;
        let subtrees = if rejected.is_some() { Vec::new() } else {
            p.passed.into_iter()
                .filter(|t| {
                    let keep = !t.views.iter().any(|h| omitted.contains(h));
                    if !keep { dropped_views += t.views.len(); }
                    keep
                })
                .map(|t| t.subtree)
                .collect()
        };
        Some(Settled {
            root_hash: v.root_hash,
            submitters: p.submitters,
            subtrees,
            discarded: p.discarded,
            tolerated: p.tolerated,
            rejected,
            omitted,
            dropped_views,
        })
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
///
/// **Untested, and issue #112 says why.** The case needs one transaction in
/// which one view creates a contract another view consumes, and none of the six
/// example contracts can express that: `disclosure` has no consuming choice on
/// `Revealed`, and `counter`'s `Recur` exercises the child it creates
/// non-consuming. A hand-built envelope cannot stand in either, because §9's
/// check 3 re-interprets every view, so a fabricated view is discarded rather
/// than kept — and only a kept view tolerates an input.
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
