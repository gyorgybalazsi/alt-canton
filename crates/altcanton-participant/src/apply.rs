//! §11's two-phase apply path.
//!
//! Phase one: a delivered confirmation request. Run §9's checks over every
//! view received, take the locks for the views this participant would apply,
//! and answer the mediator for the views it confirms.
//!
//! Phase two: a delivered verdict. Audit it, then write the views that passed
//! and release the locks, or release them and write nothing.
//!
//! **Pending state lives in memory, keyed by domain and root hash, and locks
//! by root hash alone.** A participant reading two domains runs one worker, so
//! a verdict from one domain's mediator must never settle a request pending on
//! another; the key's domain half is what stops that. Delivery is
//! live-only, so a restart already loses everything in flight. Persisting this
//! buys nothing until durable catch-up exists, and §17 keeps that out of scope.

use crate::confirm::{validate_envelope_with_results, views_in_order};
use altcanton_execution::interp::Interpreter;
use altcanton_model::transaction::Action;
use altcanton_model::{ContractId, DomainId, PartyId};
#[cfg(test)]
use altcanton_model::{fieldmap::FieldMap, transaction::Create, CodeRef, NonEmpty, Seed};
use altcanton_validation::view::CoreKind;
#[cfg(test)]
use altcanton_validation::view::{Anchor, CoreAction, CoreExercise, Subview};
use altcanton_validation::{consumed_and_held, ConfirmationResponse, Hash, LedgerStore,
    LockRegistry, ReasonCode, Role, SettlementNotice, StoreError, Verdict, View, ViewEnvelope,
    ViewRejection, ViewResponse};
use altcanton_validation::reassignment::{self, check_reassignment, confirming_hosted,
    root_hash_of, Judge, ReassignmentEnvelope, ReassignmentState};
use altcanton_validation::ContractStatus;
use altcanton_validation::signature::Signature;
use std::collections::{BTreeMap, BTreeSet};

/// One top's contribution to §19 point 5's set.
///
/// **Both halves are per top, and that is the whole point.** A top is written
/// whole or not at all: `on_envelope` admits one only when every view of it
/// passed, and `on_verdict` drops one whole when the verdict credits none of
/// its views. A set keyed per view answers a question nothing acts on.
#[derive(Default)]
pub struct TopEffects {
    /// Contracts this top's views create.
    pub creates: BTreeSet<ContractId>,
    /// Contracts this top's views consume, from consuming exercises alone.
    pub consumes: BTreeSet<ContractId>,
}

/// One top every check passed, reassembled, beside the view hashes it covers.
///
/// **The hashes are what design section 5 needs.** A verdict that credits this
/// participant with none of a top's views drops that top, and an `Action` alone
/// cannot say which views it came from.
pub struct PassedTop {
    pub views: Vec<Hash>,
    pub subtree: Action,
    /// What this top writes, if the verdict lets it. §19 point 5.
    pub effects: TopEffects,
    /// Each node's result in the subtree's preorder, from this participant's own check 3
    /// (#260, R3). Empty when check 3 did not run to a pass.
    pub results: Vec<Option<altcanton_model::Value>>,
    /// The contracts the subtree declares as inputs (`inputs_deep`), so the write can name
    /// an exercise's template and informees for a target this store does not hold (R4, R5).
    pub inputs: Vec<altcanton_validation::InputContract>,
}

/// The parties this participant hosts on the delivering domain, as of the
/// request's sequence (piece 6). **Two sets, because hosting no longer implies
/// voting**: `all` holds every party it hosts, observers included, and is what
/// the gap rule reads (H13); `confirming` holds the parties it hosts with a
/// confirming permission, and is what it answers for (H2).
///
/// `rules` holds, for each confirming party of the request, its threshold and
/// its confirming hosts at the request's sequence, which the verdict audit
/// reads (H10). A party it does not name is audited as piece 3 audited every
/// party: one approve, from any host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hosted {
    pub all: BTreeSet<PartyId>,
    pub confirming: BTreeSet<PartyId>,
    pub rules: BTreeMap<PartyId, VoteRule>,
}

/// One confirming party's vote, as the topology gave it at the request's
/// sequence (piece 6, H4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoteRule {
    pub threshold: u32,
    /// Every host with a confirming permission.
    pub confirmers: BTreeSet<String>,
}

impl VoteRule {
    /// `party`'s rule in `topo` at `seq`. A party nobody hosts gets threshold
    /// 1 and no confirmer, so no approve for it can pass the audit.
    pub fn of(topo: &altcanton_model::Topology, party: &PartyId, seq: u64) -> VoteRule {
        VoteRule {
            threshold: topo.threshold_of(party, seq).unwrap_or(1),
            confirmers: topo.hosts_of(party, seq).into_iter().flatten()
                .filter(|(_, p)| p.can_confirm()).map(|(h, _)| h.clone()).collect(),
        }
    }
}

/// A host of every party in the set, confirming for each: the shape every
/// hosting had before piece 6, and what a test that names one set means.
impl From<&BTreeSet<PartyId>> for Hosted {
    fn from(s: &BTreeSet<PartyId>) -> Hosted {
        Hosted { all: s.clone(), confirming: s.clone(), rules: BTreeMap::new() }
    }
}

impl From<&Hosted> for Hosted {
    fn from(h: &Hosted) -> Hosted { h.clone() }
}

/// What this participant needs at verdict time about one request it answered.
pub struct Pending {
    /// This participant, whose own counted entries §11's check 3 looks for.
    pub node: String,
    /// Piece 6, H10: each confirming party's rule, from [`Hosted::rules`].
    pub rules: BTreeMap<PartyId, VoteRule>,
    pub root_hash: Hash,
    pub submitters: Vec<PartyId>,
    /// Piece 5-2, K14: the submitting participant's request signature, which
    /// check 0 verified and the store keeps as evidence. Zero for a
    /// reassignment half until 5-3 signs its envelope (K13).
    pub request_signature: Signature,
    /// Piece 5-3, K4 and K14: each external submitter's own signature, which
    /// check 0 verified, kept beside the request signature.
    pub party_signatures: Vec<(PartyId, Signature)>,
    /// The tops that passed every check, reassembled. Written on an approve.
    pub passed: Vec<PassedTop>,
    /// Piece 6, H9: the tops whose views failed only overrulable checks, with
    /// the first such failure. Written on an approve too, with a warning: this
    /// participant was outvoted, and its co-hosts must hold what it holds.
    pub overrulable: Vec<(PassedTop, ViewRejection)>,
    /// One entry per view this participant's own checks rejected, carrying the
    /// gate it failed. **Not a count**: §11 has the apply path write one
    /// warning per discarded view naming that view's failed gate, and a count
    /// cannot name a gate.
    pub discarded: Vec<ViewRejection>,
    /// What it told the mediator, so §11's own-answer check can compare.
    pub sent: Vec<ViewResponse>,
    /// The envelope's ledger time, which the `transaction` record keeps (#260, R9).
    /// `None` for a reassignment half.
    pub ledger_time: Option<i64>,
    /// Every party this participant hosts on the domain at the request's sequence, which
    /// names the witnesses of what it writes (#260, R5).
    pub hosted: BTreeSet<PartyId>,
    /// Every view this participant holds, with the confirming parties that
    /// view declares. §11's second audit check quantifies over exactly this,
    /// and §19 point 15 is the accept: a view it does not hold reaches it as a
    /// hash, and nothing reads a party out of a hash.
    pub confirming_by_view: BTreeMap<Hash, Vec<PartyId>>,
    /// The effects of every top this participant's own checks dropped. **Only
    /// `creates` is read.** A dropped top writes nothing, so what it consumes is
    /// not a tolerated input; a verdict-dropped top joins this list in
    /// `on_verdict`, which is where the two sources of a drop meet.
    pub dropped: Vec<TopEffects>,
    /// Piece 2c. The half to write on an approve, and the sequence its request
    /// was ordered at, which an unassignment's id derives from. `None` for a
    /// transaction, and for a half this participant's own checks rejected: a
    /// rejected view is discarded here exactly as a transaction's is.
    pub reassignment: Option<(ReassignmentEnvelope, u64)>,
    /// The sequence the request was ordered at (#306, A4a). Its verdict and settlement
    /// notice are checked against the topology key in force there, the key the mediator
    /// signed them with. `None` for a request validated without one, as a Layer 2 test's.
    pub request_seq: Option<u64>,
}

#[derive(Default)]
pub struct ApplyState {
    locks: LockRegistry,
    /// **Keyed by the delivering domain as well as the root.** Each domain has
    /// its own mediator, so two mediators can send a verdict naming one root —
    /// the second for a copy of the request this node refused as a duplicate.
    /// Keyed on the root alone, that verdict would settle the first domain's
    /// request under the second domain's answer.
    pending: BTreeMap<(DomainId, Hash), Pending>,
}

impl ApplyState {
    pub fn new() -> ApplyState { ApplyState::default() }

    /// What this participant recorded for one request it answered, if it is
    /// still in flight. Task 8's verdict phase reads it; a test reads it to
    /// show the duplicate path left it alone.
    pub fn pending(&self, domain: &DomainId, root: &Hash) -> Option<&Pending> {
        self.pending.get(&(domain.clone(), *root))
    }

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
    ///
    /// `domain` is the domain that delivered the envelope. The domain check
    /// reads it, and the pending entry is filed under it. `ordered` is its topology,
    /// the request's sequence and its record time, for the vetting and ledger time
    /// checks (`validate_envelope`).
    #[allow(clippy::too_many_arguments)]
    pub async fn on_envelope(
        &mut self,
        node: &str,
        domain: &DomainId,
        env: &ViewEnvelope,
        interp: &Interpreter,
        own: &dyn altcanton_execution::reader::ContractReader,
        hosted: impl Into<Hosted>,
        store: &(dyn LedgerStore + Sync),
        declared: Option<&[Hash]>,
        ordered: Option<crate::confirm::Ordered<'_>>,
    ) -> Result<Option<ConfirmationResponse>, StoreError> {
        let hosted: Hosted = hosted.into();
        let request_seq = ordered.as_ref().map(|o| o.sequence);
        // §11: two in-flight requests can share a root hash, because §6.6
        // makes it content-addressed. **Rejected before validation, and
        // recorded nowhere.** `self.pending` is keyed by root hash, so an
        // insert here would overwrite the live entry and lose the first
        // request's `passed` subtrees — §16 asks for a test of exactly that.
        //
        // **The lock registry is keyed by root alone, so this refuses a root in
        // flight on any domain.** No honest request is ordered on two domains,
        // so a second copy is a replay, and refusing it before validation is
        // the safe answer. `pending` carries the domain for the verdict phase.
        if self.locks.is_pending(env.root_hash) {
            let r = ViewRejection::new(
                ReasonCode::DuplicateRequest,
                format!("root {} is already in flight on this participant", env.root_hash),
            );
            return Ok(refusal(node, env, &hosted.confirming, &r));
        }

        let (verdicts, mut results) = validate_envelope_with_results(env, domain, interp, own, &hosted,
            &self.locks, store, declared, ordered).await?;

        // The tops every one of whose views passed, reassembled, and the
        // contracts those tops consume. `at` walks the verdict list in the
        // order `validate_envelope` built it, which is `views_in_order` per
        // top — the two orders agree by construction, which is why
        // `views_in_order` is public rather than duplicated here.
        let mut passed: Vec<PassedTop> = Vec::new();
        let mut overrulable: Vec<(PassedTop, ViewRejection)> = Vec::new();
        let mut dropped: Vec<TopEffects> = Vec::new();
        let mut discarded = Vec::new();
        let mut lock_ids: Vec<ContractId> = Vec::new();
        let mut at = 0usize;
        for (ti, top) in env.tops.iter().enumerate() {
            let n = views_in_order(&top.view).len();
            let all_ok = verdicts[at..at + n].iter().all(|v| v.outcome.is_ok());
            let effects = effects_of(&top.view);
            // **`all_ok` is what reaches the `else`, and reassembly never does.**
            // A view that cannot reassemble already carries an `Err` outcome —
            // `confirm.rs:94` and `:186` give it `ReasonCode::Reassembly` — so
            // `all_ok` is false before `subtree()` is consulted here.
            let writable = verdicts[at..at + n].iter().all(|v| !v.blocking);
            let first_failure = verdicts[at..at + n].iter().find_map(|v| v.outcome.clone().err());
            match top.view.subtree() {
                Ok(sub) if all_ok || writable => {
                    let views = verdicts[at..at + n].iter().map(|v| v.view_hash).collect();
                    let t = PassedTop { views, subtree: sub, effects,
                        results: std::mem::take(&mut results[ti]), inputs: top.view.inputs_deep() };
                    // H9: an overrulable top may be written, so it locks what
                    // it consumes exactly as a passed one does.
                    lock_ids.extend(consumed_and_held(&top.view, store)?);
                    match first_failure {
                        None => passed.push(t),
                        Some(r) => overrulable.push((t, r)),
                    }
                }
                _ => {
                    // A dropped top's every failure is discarded, the
                    // overrulable ones beside the one that blocked it.
                    discarded.extend(verdicts[at..at + n].iter().filter_map(|v| v.outcome.clone().err()));
                    dropped.push(effects)
                }
            }
            at += n;
        }

        // §11: it locks for the views it would apply. `take` also records this
        // root as pending even when it locks nothing, which is what lets
        // `release` run one way at verdict time.
        if let Err(r) = self.locks.take(env.root_hash, domain, lock_ids) {
            // Unreachable while check 8 runs before this and the duplicate
            // guard above has already returned: check 8 rejects a view
            // consuming a contract another root holds. Rejected rather than
            // unwrapped all the same, because this reads attacker-influenced
            // data. **`take` failed, so it recorded nothing** — returning here
            // leaves no half-built pending entry behind.
            return Ok(refusal(node, env, &hosted.confirming, &r));
        }

        // One response entry per view this participant confirms, and one
        // `Pending` for the verdict phase.
        let mut sent = Vec::new();
        let mut confirming_by_view = BTreeMap::new();
        let mut at = 0usize;
        for top in &env.tops {
            for v in views_in_order(&top.view) {
                let verdict = &verdicts[at];
                at += 1;
                confirming_by_view.insert(verdict.view_hash, confirming(v));
                let mine = mine(v, &hosted.confirming);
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

        self.pending.insert((domain.clone(), env.root_hash), Pending {
            node: node.to_string(),
            rules: hosted.rules.clone(),
            root_hash: env.root_hash,
            submitters: env.submitters.clone(),
            request_signature: env.request_signature.clone(),
            party_signatures: env.party_signatures.clone(),
            passed,
            overrulable,
            discarded,
            sent: sent.clone(),
            ledger_time: Some(env.ledger_time),
            hosted: hosted.all.clone(),
            confirming_by_view,
            dropped,
            reassignment: None,
            request_seq,
        });
        Ok(response(node, env.root_hash, sent))
    }

    /// Piece 2c's phase one: one delivered reassignment half. `state` is what
    /// this participant's store says about the contract, read by the caller;
    /// `judge` carries who is judging and on which domain.
    ///
    /// **An abstain still applies on an approve.** A participant that is not
    /// reassigning does not judge the target side, but it holds the contract
    /// and must record where it went, which is Canton's rule: it abstains, and
    /// it commits. Only a rejection — a fault this participant could judge —
    /// discards the half here.
    ///
    /// **The lock is taken for a contract this store holds**, as
    /// `consumed_and_held` takes one for a transaction: an unassignment and a
    /// transaction consuming the same contract must not both confirm.
    #[allow(clippy::too_many_arguments)]
    pub fn on_reassignment(
        &mut self,
        node: &str,
        domain: &DomainId,
        seq: u64,
        sender: &str,
        target_seen: Option<u64>,
        maps: &BTreeMap<DomainId, altcanton_model::Topology>,
        env: &ReassignmentEnvelope,
        hosted: &BTreeSet<PartyId>,
        state: &ReassignmentState,
        declared: Option<&[Hash]>,
    ) -> Option<ConfirmationResponse> {
        let root = root_hash_of(env);
        let vh = reassignment::view_hash(&env.view);
        let mine = confirming_hosted(&env.view, hosted);
        // Piece 6, H11: an approve speaks only for the parties this node hosts
        // on both domains, and every other confirming party it hosts abstains.
        let both = reassignment::reassigning_for(&env.view, seq, maps, node);
        let answer = |outcome: &Result<(), ViewRejection>| {
            if mine.is_empty() { return None; }
            let (approving, abstaining): (Vec<PartyId>, Vec<PartyId>) = match outcome {
                Ok(()) => mine.iter().cloned().partition(|q| both.contains(q)),
                Err(_) => (Vec::new(), mine.clone()),
            };
            let mut views = Vec::new();
            if !approving.is_empty() {
                views.push(ViewResponse { view_hash: vh, parties: approving, approve: true, reason: None });
            }
            if !abstaining.is_empty() {
                let reason = outcome.as_ref().err().cloned().unwrap_or_else(|| ViewRejection::new(
                    ReasonCode::NotReassigning, "this participant does not host the party on both domains"));
                views.push(ViewResponse { view_hash: vh, parties: abstaining, approve: false, reason: Some(reason) });
            }
            response(node, root, views)
        };
        if self.locks.is_pending(root) {
            return answer(&Err(ViewRejection::new(ReasonCode::DuplicateRequest,
                format!("root {root} is already in flight on this participant"))));
        }
        let outcome = {
            let j = Judge { node, delivering: domain, seq, sender, target_seen, maps, locks: &self.locks };
            // Piece 4, N7 and N13: the half declared its nullifier, which every
            // recipient recomputes from the view alone.
            // Piece 5-3, K13: who signed it, before what it says. An empty map
            // is Layer 1's, which signs nothing, as `check_reassignment`
            // concedes the hosting check there.
            let signed = match maps.get(domain) {
                Some(map) if !map.is_empty() => altcanton_validation::reassignment::
                    check_reassignment_signatures(env, root, sender, domain, map, seq),
                _ => Ok(()),
            };
            match declared.map(|d| altcanton_validation::check_reassignment_coverage(&env.view, d)) {
                _ if signed.is_err() => signed,
                Some(Err(r)) => Err(r),
                _ => check_reassignment(env, root, &j, state),
            }
        };
        // **An outvoted reassigning host does not record the half, a named
        // accept (piece 6).** Unlike a transaction's checks 5 and 6 (H9), no
        // reassignment rejection depends on what a host hosts: every one reads
        // the envelope, this node's own store, and the topology at a sequence
        // the envelope fixes. Issue #256's vetting check reads the target that
        // way, and a host that has not read the target that far abstains
        // instead (`Judge::target_seen`). Issue #280's reads the source, the
        // delivering domain, at the unassignment's own sequence, which every
        // recipient has folded in order. Co-hosts that disagree here
        // already hold different states, and writing the half onto this one
        // would apply a move to a contract it holds otherwise. It is discarded,
        // with its warning, and the stores stay as divergent as they were.
        let writes = match &outcome {
            Ok(()) => true,
            Err(r) => r.code.is_abstain(),
        };
        let lock_ids = if writes && state.status != ContractStatus::Unknown {
            vec![env.view.contract.contract_id.clone()]
        } else {
            Vec::new()
        };
        if let Err(r) = self.locks.take(root, domain, lock_ids) {
            return answer(&Err(r));
        }
        // Piece 6, H10: each confirming stakeholder's rule on the delivering
        // domain, which is the topology the mediator counts it under.
        let rules = maps.get(domain).filter(|m| !m.is_empty())
            .map(|m| altcanton_validation::reassignment::confirming(&env.view).into_iter().map(|party| {
                let rule = VoteRule::of(m, &party, seq);
                (party, rule)
            }).collect())
            .unwrap_or_default();
        self.pending.insert((domain.clone(), root), Pending {
            node: node.to_string(),
            rules,
            root_hash: root,
            submitters: vec![env.submitter.clone()],
            request_signature: env.request_signature.clone(),
            party_signatures: env.party_signatures.iter().map(|s| (env.submitter.clone(), s.clone())).collect(),
            passed: Vec::new(),
            overrulable: Vec::new(),
            discarded: if writes { Vec::new() } else { outcome.clone().err().into_iter().collect() },
            sent: answer(&outcome).map(|r| r.views).unwrap_or_default(),
            ledger_time: None,
            hosted: hosted.clone(),
            confirming_by_view: BTreeMap::from([(vh, reassignment::confirming(&env.view))]),
            dropped: Vec::new(),
            reassignment: writes.then(|| (env.clone(), seq)),
            request_seq: Some(seq),
        });
        answer(&outcome)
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
/// **Piece 6 (H10) changes all three for a party with several hosts.** Check
/// 1 accepts a counted dissent whose party still reached its threshold, an
/// outvote. Check 2 counts approves from distinct confirming hosts against
/// each party's threshold, and refuses an entry naming a host that does not
/// confirm. Check 3 looks for this participant's own answer by its name, and
/// an absent one is no evidence once its party settled without it. A party
/// with one host and threshold 1 is audited exactly as before.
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
    let evidence = |detail: String| Err(ViewRejection::new(ReasonCode::VerdictEvidence, detail));
    // The distinct confirming hosts the verdict counts approving `party` on
    // `view_hash`. A party without a rule counts any host, as piece 3 did.
    let approvers = |view_hash: &Hash, party: &PartyId| -> BTreeSet<&str> {
        v.counted.iter()
            .filter(|c| c.view_hash == *view_hash && &c.party == party && c.approve)
            .filter(|c| p.rules.get(party).is_none_or(|r| r.confirmers.contains(&c.participant)))
            .map(|c| c.participant.as_str()).collect()
    };
    let reached = |view_hash: &Hash, party: &PartyId| {
        // At least one: a threshold of 0 would pass with no approve at all.
        let t = p.rules.get(party).map_or(1, |r| r.threshold).max(1) as usize;
        approvers(view_hash, party).len() >= t
    };
    // Check 1, piece 6 (H10): a counted dissent is legitimate when its party
    // still reached its threshold, because the mediator keeps the votes that
    // settled a party and the dissent before them. A dissent this participant
    // cannot weigh, on a view it does not hold or for a party that view does
    // not ask to confirm, is evidence as before.
    for c in &v.counted {
        let held = p.confirming_by_view.get(&c.view_hash).is_some_and(|ps| ps.contains(&c.party));
        // A party without a rule has one host, so any dissent for it is
        // evidence, as piece 3 had it.
        let outvoted = held && p.rules.contains_key(&c.party) && reached(&c.view_hash, &c.party);
        if !c.approve && !outvoted {
            return evidence(format!("the verdict approves while its counted entry for view {} \
                rejects and its party did not reach its threshold", c.view_hash));
        }
        // H10: a counted entry names a host with a confirming permission.
        if let Some(rule) = p.rules.get(&c.party) && !rule.confirmers.contains(&c.participant) {
            return evidence(format!("the verdict counts an entry for view {} from a host \
                that does not confirm for its party", c.view_hash));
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
        // Check 2, piece 6 (H10): every confirming party of a held view reached
        // its threshold in approves from distinct confirming hosts.
        for party in parties {
            if !reached(view_hash, party) {
                return evidence(format!(
                    "the verdict counts too few approves for a confirming party of view {view_hash}"));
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
    //
    // **Piece 6 (H10, question 9) narrows it to a view the verdict credits at
    // all, and to an answer that is present.** A party with several hosts can
    // settle before this one's answer arrives, so its absence is no evidence;
    // what is present must be this participant's answer unchanged. A sole host
    // loses nothing: check 2 needs its own approve.
    for entry in &p.sent {
        if !v.counted.iter().any(|c| c.view_hash == entry.view_hash) {
            return evidence(format!(
                "the verdict does not carry this participant's own answer for view {}: it credits \
                 the view with nothing",
                entry.view_hash));
        }
        // A party without a rule is settled by its sole host, so its answer
        // must be present, as piece 3 had it.
        for party in entry.parties.iter().filter(|party| !p.rules.contains_key(*party)) {
            if !v.counted.iter().any(|c| c.view_hash == entry.view_hash && &c.party == party
                && c.participant == p.node) {
                return evidence(format!(
                    "the verdict does not carry this participant's own answer for view {}, \
                     for a party it settles alone", entry.view_hash));
            }
        }
    }
    // **Every counted entry that names this participant must be its answer,
    // unchanged**, each one and not only the first: a mediator that counts this
    // host twice, once as sent and once approving, would otherwise turn its
    // reject into an approve that `approvers` counts.
    for c in v.counted.iter().filter(|c| c.participant == p.node) {
        let own = p.sent.iter().find(|e| e.view_hash == c.view_hash && e.parties.contains(&c.party));
        if own.is_none_or(|e| e.approve != c.approve) {
            return evidence(format!(
                "the verdict alters this participant's own answer for view {}", c.view_hash));
        }
    }
    Ok(omitted)
}

/// What a settled verdict leaves the caller to do.
pub struct Settled {
    pub root_hash: Hash,
    pub submitters: Vec<PartyId>,
    /// The request signature its `Pending` held, for the `Transaction` node.
    pub request_signature: Signature,
    /// And the external submitters' own, beside it.
    pub party_signatures: Vec<(PartyId, Signature)>,
    pub subtrees: Vec<Action>,
    /// What the write needs beside the subtrees (#260): their results and inputs, the
    /// ledger time and the hosted parties at the request's sequence.
    pub meta: altcanton_view::ApplyMeta,
    /// One per view this participant's own checks rejected, carrying its gate.
    /// The caller writes one warning each, per §11.
    pub discarded: Vec<ViewRejection>,
    /// Piece 6, H9: one per top this participant rejected and writes anyway,
    /// because the verdict approved it. The caller writes one warning each,
    /// naming the overruled check.
    pub overruled: Vec<ViewRejection>,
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
    /// Piece 2c. The half to write, and its request's sequence, when the
    /// verdict approved one this participant kept.
    pub reassignment: Option<(ReassignmentEnvelope, u64)>,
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
    ///
    /// **Only a notice from the domain holding the entry releases it.** A notice
    /// from another domain's mediator names a root this node refused there, and
    /// the locks belong to the request still pending here.
    pub fn on_settlement_notice(&mut self, domain: &DomainId, n: &SettlementNotice) -> bool {
        let had = self.pending.remove(&(domain.clone(), n.root_hash)).is_some();
        if had { self.locks.release(n.root_hash); }
        had
    }

    /// `domain` is the domain that delivered the verdict. A verdict names a
    /// request pending on that domain or on none.
    pub fn on_verdict(&mut self, domain: &DomainId, v: &Verdict) -> Option<Settled> {
        let p = self.pending.remove(&(domain.clone(), v.root_hash))?;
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
        let mut dropped: Vec<TopEffects> = p.dropped;
        let mut written: Vec<TopEffects> = Vec::new();
        let mut overruled = Vec::new();
        let mut discarded = p.discarded;
        // H9: on an approve, an overrulable top joins the passed ones; on a
        // reject, it is discarded with the rest, as every rejected view is.
        let mut passed: Vec<(PassedTop, Option<ViewRejection>)> =
            p.passed.into_iter().map(|t| (t, None)).collect();
        for (t, r) in p.overrulable {
            if rejected.is_some() {
                discarded.extend(t.views.iter().map(|_| r.clone()));
                dropped.push(t.effects);
            } else {
                passed.push((t, Some(r)));
            }
        }
        let mut meta = altcanton_view::ApplyMeta { ledger_time: p.ledger_time, hosted: Some(p.hosted),
            ..Default::default() };
        let subtrees = if rejected.is_some() { Vec::new() } else {
            let mut subtrees = Vec::new();
            for (t, overrule) in passed {
                if t.views.iter().any(|h| omitted.contains(h)) {
                    dropped_views += t.views.len();
                    dropped.push(t.effects);
                } else {
                    overruled.extend(overrule);
                    written.push(t.effects);
                    meta.push_top(&t.subtree, t.results, t.inputs);
                    subtrees.push(t.subtree);
                }
            }
            subtrees
        };
        // **Nothing is written on a rejected verdict, so nothing is tolerated**,
        // and the partition's placement above is the whole of what guarantees
        // it. A rejected verdict never enters that `else`, so `written` is
        // empty here and the intersection is empty whatever `dropped` holds.
        //
        // **This line carries no guard of its own, deliberately.** It had one
        // for a day. Two guards on one condition meant neither was load-bearing
        // while the other stood, and
        // `a_reject_verdict_tolerates_nothing_because_it_writes_nothing` then
        // pinned only their conjunction: measured 2026-09-11, removing either
        // alone left all 23 tests green and only removing both reddened it. One
        // mechanism, one test that fails when it breaks.
        let tolerated = tolerated_inputs(&written, &dropped);
        let reassignment = if rejected.is_some() { None } else { p.reassignment };
        Some(Settled {
            root_hash: v.root_hash,
            submitters: p.submitters,
            request_signature: p.request_signature,
            party_signatures: p.party_signatures,
            subtrees,
            meta,
            discarded,
            overruled,
            tolerated,
            rejected,
            omitted,
            dropped_views,
            reassignment,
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
    // Signed by `run::respond`, which holds this node's key for the domain.
    Some(ConfirmationResponse { sender: node.to_string(), root_hash, views, signature: altcanton_model::Signature::unsigned() })
}

/// Every view refused under one rejection, for the three paths that reject an
/// envelope whole: a duplicate root, a failed lock, and check 0, which the
/// apply loop runs before `on_envelope`. **It records no `Pending`**: every
/// caller is refusing before any state exists for this root, and the duplicate
/// path would otherwise overwrite a live entry.
pub fn refusal(node: &str, env: &ViewEnvelope, hosted: &BTreeSet<PartyId>, r: &ViewRejection)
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

/// §19 point 5's set: every contract a written top consumes that a dropped top
/// created.
///
/// **It asks which tops will be written, not which views passed a check.** Two
/// things drop a top — this participant's own checks in phase one, and a
/// verdict crediting none of its views in phase two — and both belong in
/// `dropped`. A phase-one-only answer misses the second, which is issue #121.
///
/// `check_consistency_tolerant` passes such a contract, as an input this
/// participant does not hold: the top that would have created it is one this
/// participant will not write, so the id resolves to nothing here. The apply
/// path names every one of them in a warning of its own, which is why this
/// returns the ids rather than a count.
fn tolerated_inputs(written: &[TopEffects], dropped: &[TopEffects]) -> Vec<ContractId> {
    let created_by_dropped: BTreeSet<&ContractId> =
        dropped.iter().flat_map(|e| e.creates.iter()).collect();
    // Deduplicated by the collect into a set: one contract two written tops
    // consume is one warning, not two.
    written
        .iter()
        .flat_map(|e| e.consumes.iter())
        .filter(|id| created_by_dropped.contains(id))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// One top's effects, over every view of it. `views_in_order` is the same walk
/// `on_envelope` uses to line a top's views up with their verdicts, so the two
/// cannot disagree about which views belong to which top.
fn effects_of(top: &View) -> TopEffects {
    let mut e = TopEffects::default();
    for v in views_in_order(top) {
        for a in &v.core {
            match &a.kind {
                CoreKind::Create(c) => { e.creates.insert(c.contract_id.clone()); }
                CoreKind::Exercise(ex) if ex.consuming => { e.consumes.insert(ex.target.clone()); }
                _ => {}
            }
        }
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cid(s: &str) -> ContractId { ContractId(s.into()) }

    fn effects(creates: &[&str], consumes: &[&str]) -> TopEffects {
        TopEffects {
            creates: creates.iter().map(|s| cid(s)).collect(),
            consumes: consumes.iter().map(|s| cid(s)).collect(),
        }
    }

    /// The base case §19 point 5 describes.
    #[test]
    fn a_written_top_consuming_a_dropped_tops_create_is_named() {
        let written = vec![effects(&[], &["c0"])];
        let dropped = vec![effects(&["c0"], &[])];
        assert_eq!(tolerated_inputs(&written, &dropped), vec![cid("c0")]);
    }

    /// Without this, an implementation returning every consumed contract passes
    /// the test above.
    #[test]
    fn a_consume_no_dropped_top_created_is_not_named() {
        let written = vec![effects(&[], &["c0"])];
        let dropped = vec![effects(&["c9"], &[])];
        assert_eq!(tolerated_inputs(&written, &dropped), Vec::<ContractId>::new());
    }

    /// The false-positive half of the defect beside #121. A dropped top writes
    /// nothing, so what it consumes is not a tolerated input — it is nothing at
    /// all. **The written top consumes something else**, so an empty `written`
    /// does not satisfy this on its own.
    #[test]
    fn a_dropped_tops_own_consume_is_never_named() {
        let written = vec![effects(&[], &["c1"])];
        let dropped = vec![effects(&["c0"], &[]), effects(&[], &["c0"])];
        assert_eq!(tolerated_inputs(&written, &dropped), Vec::<ContractId>::new());
    }

    /// One warning per contract, not one per consumer.
    #[test]
    fn one_contract_two_written_tops_consume_is_named_once() {
        let written = vec![effects(&[], &["c0"]), effects(&[], &["c0"])];
        let dropped = vec![effects(&["c0"], &[])];
        assert_eq!(tolerated_inputs(&written, &dropped), vec![cid("c0")]);
    }

    /// A written top that consumes nothing names nothing, however the dropped
    /// side looks.
    ///
    /// **This test does not reach `effects_of`'s `ex.consuming` guard**, and an
    /// earlier docstring here claimed it did. It hands `tolerated_inputs` a
    /// `TopEffects` built by hand, so the guard never runs.
    /// `effects_of_walks_subviews_and_records_only_consuming_exercises` is what
    /// covers the guard.
    #[test]
    fn a_written_top_that_consumes_nothing_names_nothing() {
        let written = vec![effects(&[], &[])];
        let dropped = vec![effects(&["c0"], &[])];
        assert_eq!(tolerated_inputs(&written, &dropped), Vec::<ContractId>::new());
    }

    /// The signature returns a `Vec`, and the order is the `BTreeSet`'s. Every
    /// other expectation here holds one element, so nothing else pins it.
    ///
    /// **Two written tops, and one of them is not enough.** `TopEffects.consumes`
    /// is a `BTreeSet` itself, so one top's contribution arrives sorted whatever
    /// the outer collect does. Measured 2026-09-10: with a single top holding
    /// `c9` and `c1`, deleting the outer `collect::<BTreeSet<_>>()` leaves this
    /// green. Splitting them across two tops is what makes the walk emit `c9`
    /// before `c1`.
    #[test]
    fn two_named_contracts_come_back_in_sorted_order() {
        let written = vec![effects(&[], &["c9"]), effects(&[], &["c1"])];
        let dropped = vec![effects(&["c1", "c9"], &[])];
        assert_eq!(tolerated_inputs(&written, &dropped), vec![cid("c1"), cid("c9")]);
    }

    fn party(s: &str) -> PartyId { PartyId(s.into()) }

    fn core(kind: CoreKind) -> CoreAction {
        CoreAction { node_seed: Seed([0u8; 32]), parent: None, kind }
    }

    fn create_of(id: &str) -> CoreKind {
        CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: cid(id),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(party("acme")),
            observers: Vec::new(),
            arguments: FieldMap::default(),
        })
    }

    fn exercise_of(id: &str, consuming: bool) -> CoreKind {
        CoreKind::Exercise(CoreExercise {
            target: cid(id),
            choice: "C".to_string(),
            actors: NonEmpty::one(party("acme")),
            choice_observers: Vec::new(),
            argument: FieldMap::default(),
            consuming,
            interface: None,
        })
    }

    fn view(core: Vec<CoreAction>, subviews: Vec<Subview>) -> View {
        View { core, inputs: Vec::new(), informees: Vec::new(), threshold: 0, subviews }
    }

    /// **The two things `effects_of` does that nothing else detects**, in one
    /// test: it walks a top's subviews, and it records a consume only for a
    /// *consuming* exercise.
    ///
    /// The `token` fixture in `tests/two_phase.rs` covers neither. Its
    /// assertions turn on a create and a consume that both sit in a top's own
    /// core, so a walk that never descends still satisfies them, and no fixture
    /// there carries a non-consuming exercise at all. Measured 2026-09-11
    /// against the branch as reviewed: replacing `views_in_order(top)` with
    /// `[top]` left all 32 tests green, and deleting the `ex.consuming` guard
    /// left all 32 green too.
    ///
    /// **The create lives in the subview and the consume in the core**, so one
    /// assertion cannot stand in for the other.
    #[test]
    fn effects_of_walks_subviews_and_records_only_consuming_exercises() {
        let sub = view(vec![core(create_of("made-in-a-subview"))], Vec::new());
        let top = view(
            vec![core(exercise_of("eaten", true)), core(exercise_of("merely-read", false))],
            vec![Subview { anchor: Anchor { core_index: 0, position: 0 }, view: sub }],
        );

        let e = effects_of(&top);
        assert_eq!(e.creates.iter().cloned().collect::<Vec<_>>(), vec![cid("made-in-a-subview")],
            "a create in a subview is this top's create too");
        assert_eq!(e.consumes.iter().cloned().collect::<Vec<_>>(), vec![cid("eaten")],
            "the non-consuming exercise leaves its target active, so it is no consume");
    }
}
