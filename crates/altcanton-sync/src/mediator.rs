//! §10's mediator. It runs inside the synchronizer binary as a second service:
//! `run` at the foot of this file is the loop `main` spawns beside the sequencer.
//!
//! It reads hashes and the informee data, and never view content. §4's fourth
//! rule is what that preserves, and the informee data was always its input.

use crate::config::{MediatorConfig, MediatorLimits};
use altcanton_chain::{OrderError, OrderItem, Orderer, Release};
use altcanton_model::{DomainId, PartyId, Topology};
use altcanton_proto::confirmation::{decode_confirmation_response_bytes,
    decode_informee_tree_bytes, decode_settlement_notice_bytes, decode_verdict_bytes,
    encode_settlement_notice_bytes, encode_verdict_bytes};
use altcanton_proto::order::nullifiers_from_wire;
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_validation::hash::{informee_hash, reassignment_root_hash_from_parts, root_hash_from_parts, view_hash_from_parts,
    FieldHashes, Hash};
use altcanton_validation::informee::{InformeeTree, InformeeView};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::signature::{request_hash, response_hash, sign_notice, sign_verdict,
    verify};
use altcanton_validation::view::Role;
use altcanton_validation::topology::SigningKey;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio::task::{JoinError, JoinSet};

/// §10's first two checks, run before the mediator waits for any response.
///
/// A malformed tree is rejected at once, so no participant spends interpretation
/// work on it. An unanswerable view is rejected for a different reason: a view
/// that nobody must answer for is a view that nobody checks, and §18's theorem
/// loses its coverage at exactly that view.
///
/// `topo` and `seq` serve answerability alone. §10 reads topology as of the
/// request's own sequence, so the caller passes the sequence the sequencer
/// assigned this tree, never the current one.
///
/// # No rejection here may name a party
///
/// `handle_payload` puts the rejection this returns into a `Verdict`, and §7.1
/// delivers a verdict to every subscriber rather than to the transaction's
/// informees. A detail naming a party makes the mediator an oracle for
/// topology: send a tree naming P, read the broadcast, and learn whether
/// anyone hosts P. §5 makes the party map the mediator's own.
///
/// So every detail below names the view index and the sequence, both of which
/// the subscriber already has, and nothing else. **The cost is local
/// diagnosis:** the mediator's own warning carries the same detail, so an
/// operator recovers the party from the tree at that index rather than from the
/// log line. `no_check_tree_rejection_names_a_party` pins the rule over every
/// arm together, because an arm's own test pins only that arm.
pub fn check_tree(tree: &InformeeTree, topo: &Topology, seq: u64)
    -> Result<(), ViewRejection>
{
    // 0. A tree with no views has nothing to confirm. Without this guard,
    //    `declared` and `unclaimed` are both empty below, the empty root hash
    //    verifies, and `Aggregator::start` would build an empty `awaited` map
    //    that the first response settles as an approve with zero
    //    confirmations. This is the guard's own copy of that defense; the
    //    other is `Aggregator`'s end-of-loop check, and nothing enforces that
    //    this one runs first.
    if tree.views.is_empty() {
        return Err(ViewRejection::new(ReasonCode::MalformedTree,
            "a tree with no views has nothing to confirm".to_string()));
    }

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
        // A party may appear once in a view's informee list. Check 4 below
        // counts the confirming parties against the declared threshold, and
        // `Aggregator::start` builds the awaited set from the same list with a
        // `BTreeSet`. Without this guard the two disagree: a list naming one
        // party twice counts 2 against the threshold and awaits 1, so that
        // party's single approve settles a view declaring it needed two.
        //
        // Check 7 rejects the same shape recipient-side (`checks.rs`), which is
        // why no honest tree arrives with one. That is not a reason for the
        // mediator's own count to disagree with the set it is about to await.
        let mut seen: BTreeSet<&PartyId> = BTreeSet::new();
        for inf in &v.informees {
            if !seen.insert(&inf.party) {
                return Err(ViewRejection::new(ReasonCode::MalformedTree,
                    format!("view {i} names one party twice in its informee list")));
            }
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
    // The ledger time design, L2: a transaction's tree carries its ledger time,
    // and a reassignment's carries none, so each recomputes in its own form. A
    // transaction tree that dropped its time computes the reassignment form,
    // which no view envelope's recipients recompute, and they reject it.
    let computed = match tree.ledger_time {
        Some(t) => root_hash_from_parts(&tree.root_view_hashes, tree.submitters_hash, t),
        None => reassignment_root_hash_from_parts(&tree.root_view_hashes, tree.submitters_hash),
    };
    if computed != tree.root_hash {
        return Err(ViewRejection::new(ReasonCode::MalformedTree,
            format!("the tree declares root {} and computes {computed}", tree.root_hash)));
    }

    // 4. Answerability, in two parts. The counts run against declared data,
    //    and that is why they exist: §6.2 guarantees a confirming party from a
    //    view's true content, and §4 keeps the mediator away from content. The
    //    hosting check below reads topology instead, which §5 makes the
    //    mediator's own map rather than anything the tree declares.
    for (i, v) in tree.views.iter().enumerate() {
        let confirming: Vec<&PartyId> = v.informees.iter()
            .filter(|inf| inf.role == Role::Confirming).map(|inf| &inf.party).collect();
        if confirming.is_empty() {
            return Err(ViewRejection::new(ReasonCode::UnanswerableView,
                format!("view {i} declares no confirming party")));
        }
        if v.threshold != confirming.len() {
            return Err(ViewRejection::new(ReasonCode::UnanswerableView, format!(
                "view {i} declares threshold {} against {} confirming parties",
                v.threshold, confirming.len())));
        }
        // A count is not answerability. `on_response` counts a vote only from
        // the participant `hosts` names, so a party topology does not resolve
        // is one no response can ever cover: `awaited` keeps that name and
        // never empties. §13's backstop then settles the root, and its verdict
        // blames silence rather than the tree that caused it.
        //
        // This is the one place check 4 reads something other than the tree,
        // and topology is not view content: §4's fourth rule still holds.
        //
        // **Piece 6, H8: a party answers through its confirming hosts**, and
        // settles at its threshold. A party with fewer confirming hosts than
        // its threshold, which a host's unilateral removal can leave behind,
        // or with none, is one no set of responses can settle, so it is
        // refused here for the same reason as an unhosted one.
        for party in confirming {
            let confirmers = topo.hosts_of(party, seq).map_or(0, |h| h.values()
                .filter(|p| p.can_confirm()).count());
            let threshold = topo.threshold_of(party, seq).unwrap_or(1) as usize;
            if confirmers == 0 || confirmers < threshold {
                return Err(ViewRejection::new(ReasonCode::UnanswerableView, format!(
                    "view {i} names a confirming party with fewer confirming hosts than its \
                     threshold at sequence {seq}")));
            }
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

/// §6.5's addressing, recomputed over the informee tree. **It must equal
/// `envelope_for`'s selection for the same party set**, because §11's audit
/// check 2 quantifies over every view a recipient received; a narrower map drops
/// counted entries the audit requires and every transaction then rejects with
/// `verdict_evidence`. `the_mediators_recipient_map_is_the_submitters_own_addressing`
/// is what holds the two together.
///
/// **Every view in the tree is reachable from a root**, so this walk sees the
/// same views `awaited` does. `check_tree`'s check 3 refuses a tree whose
/// declared roots are not exactly the views nobody claims, check 2 gives a
/// claimed view one parent, and a claim cycle would be a hash cycle because
/// check 1 recomputes each hash from its own `subview_hashes`. Nothing checks
/// acyclicity and nothing needs to.
fn recipient_views(tree: &InformeeTree, topo: &Topology, seq: u64, node: &str)
    -> BTreeMap<String, BTreeSet<Hash>>
{
    // Step one: each participant's parties, over every informee of every view,
    // plain as well as confirming. A plain informee receives an envelope and
    // records a `Pending`, so it needs the verdict to release it. This is
    // `altcanton_participant::request::confirmation_request`'s own grouping.
    let mut parties: BTreeMap<String, BTreeSet<PartyId>> = BTreeMap::new();
    // **Counted here and reported in one line after the loop, not one line per
    // informee.** A tree is the submitter's, `check_tree` bounds neither the
    // view count nor the informee count, and its check 4 refuses only an
    // unhosted *confirming* party — so a plain informee list is attacker-chosen
    // and a warning per informee lets a sender choose how many lines this
    // mediator writes. The subscriber's queue is lossy (issue #62), so a flood of
    // them would push out other nodes' events, `sequenced` and verdicts among
    // them, and issue #63 carries that volume. `on_response`
    // draws the same line for `entry.parties` and for the same reason.
    let mut unplaced = 0usize;
    let mut unplaced_views: BTreeSet<Hash> = BTreeSet::new();
    for v in &tree.views {
        for inf in &v.informees {
            // Piece 6: every host, observers included, as `envelope_for`'s
            // callers address them.
            match topo.hosts_of(&inf.party, seq) {
                Some(hosts) => for host in hosts.keys() {
                    parties.entry(host.clone()).or_default().insert(inf.party.clone());
                },
                None => {
                    unplaced += 1;
                    unplaced_views.insert(v.view_hash);
                }
            }
        }
    }
    // The warning says this mediator's map and the submitter's disagree, which
    // is the fault worth reporting. It counts and never names a party: §10's
    // rule.
    //
    // **The skip is not free, and saying "nobody hosts it" reads the wrong
    // map.** The submitter's may have placed the party, so a participant can
    // hold a `Pending` for a view no verdict will ever mention. **It may also
    // hold a contract lock.** An earlier revision said it could not, on the
    // grounds that a view that locks a contract names a party its holder hosts.
    // `consumed_and_held` (`altcanton-validation::locks`) does not support
    // that: it keeps a consumed contract when this participant's *store* holds
    // it, with no reference to hosted parties or to informee role. §7.1's
    // settlement notice is what releases that lock, and issue #117 carries the
    // measurement.
    if unplaced > 0 {
        tracing::warn!(node = %node, seq = seq, informees = unplaced,
            views = unplaced_views.len(), root_hash = %tree.root_hash,
            "informees of this tree resolve to no participant");
    }

    // Step two: each participant's views, by `collect_tops`'s rule. A view whose
    // informees meet the parties contributes its whole subtree and the walk
    // stops there; one that does not, the walk descends past.
    let by_hash: BTreeMap<Hash, &InformeeView> =
        tree.views.iter().map(|v| (v.view_hash, v)).collect();
    let mut out = BTreeMap::new();
    for (participant, ps) in parties {
        let mut views = BTreeSet::new();
        for root in &tree.root_view_hashes {
            collect_addressed(*root, &by_hash, &ps, &mut views);
        }
        out.insert(participant, views);
    }
    out
}

/// **Iterative, and the stack is explicit because the tree is the submitter's.**
/// A recursive walk here overflowed the thread stack and aborted the process:
/// `check_tree` accepted a chain of 20 000 views — every hash valid, every view
/// answerable — and `Aggregator::start` then died with
/// `fatal runtime error: stack overflow`. The synchronizer hosts the sequencer,
/// so that abort takes the network down from one submitted message.
/// `check_tree` bounds neither the depth nor the view count, and it is itself
/// flat, so these two walks are the only place the mediator's depth follows the
/// submitter's. `a_deep_chain_does_not_overflow_the_mediators_stack` pins it.
/// Measured 2026-09-09 on a 2 MB thread; the heap `Vec` below is bounded by the
/// number of views, which the message size already bounds.
fn collect_addressed(root: Hash, by_hash: &BTreeMap<Hash, &InformeeView>,
    parties: &BTreeSet<PartyId>, out: &mut BTreeSet<Hash>)
{
    let mut stack = vec![root];
    while let Some(h) = stack.pop() {
        // `check_tree` puts every named hash in the tree, so this reads
        // attacker-influenced data that has already been checked. Skipping
        // rather than unwrapping keeps that true if the order of the two ever
        // changes.
        let Some(v) = by_hash.get(&h) else { continue };
        if v.informees.iter().any(|i| parties.contains(&i.party)) {
            collect_subtree(h, by_hash, out);
            continue;
        }
        stack.extend(v.subview_hashes.iter().copied());
    }
}

/// Iterative for the same reason as `collect_addressed`, and `out` is what
/// stops a revisit. **The order differs from a recursive walk and nothing reads
/// it:** `out` is a `BTreeSet`, so the result is the same set either way, which
/// is what `the_mediators_recipient_map_is_the_submitters_own_addressing`
/// compares against `envelope_for`.
fn collect_subtree(root: Hash, by_hash: &BTreeMap<Hash, &InformeeView>,
    out: &mut BTreeSet<Hash>)
{
    let mut stack = vec![root];
    while let Some(h) = stack.pop() {
        let Some(v) = by_hash.get(&h) else { continue };
        // A hash cycle is infeasible, and this does not rely on that being true.
        if !out.insert(h) { continue; }
        stack.extend(v.subview_hashes.iter().copied());
    }
}

pub use altcanton_validation::confirmation::{ConfirmationResponse, CountedResponse,
    SettlementNotice, Verdict, ViewResponse};

/// Why a response entry, or part of one, changed nothing. §10 names three, and a
/// response for another transaction is the fourth a real inbox produces.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Ignored {
    WrongRoot { sender: String, root_hash: Hash },
    UnknownView { sender: String, view_hash: Hash },
    /// At least one of an entry's parties was not counted: one this view gives
    /// no confirming role, or one topology says this sender does not host with
    /// a confirming permission. The entry's other parties may still have
    /// counted.
    NotHosted { sender: String, view_hash: Hash },
    Duplicate { sender: String, view_hash: Hash, party: PartyId },
    /// Piece 5-2: the response's signature does not verify against its
    /// sender's member key at the request's sequence, so none of its entries
    /// counts. A response under another member's key arrives here.
    BadSignature { sender: String },
}

/// §10's aggregation for one transaction.
///
/// **The expected set is built at the request's own sequence, and never a later
/// one.** A mediator that read topology as of the response would let a submitter
/// move the expected set by waiting.
pub struct Aggregator {
    node: String,
    /// The domain every response's signature binds (K9).
    domain: DomainId,
    root_hash: Hash,
    seq: u64,
    /// The ledger time the tree's root binds, which `check_tree` verified, or `None` for a
    /// reassignment. It anchors the settled root's window (issue #165).
    ledger_time: Option<i64>,
    /// §13's deadline in record time, microseconds since the epoch: the request's
    /// own record time plus the confirmation timeout (issue #86).
    deadline_rt: i64,
    deadline_at: u64,
    /// Per view, the confirming parties named in the tree. Fixed at `start`,
    /// and never shrunk: it is the permission check a sender's entries pass
    /// through, and a party that already answered still legitimately owns its
    /// view, which `awaited` (below) no longer does once it counts them.
    confirming: BTreeMap<Hash, BTreeSet<PartyId>>,
    /// Per view, the confirming parties not yet settled as approving. Shrinks
    /// as parties reach their thresholds; empty across every view is what
    /// settles an approval.
    awaited: BTreeMap<Hash, BTreeSet<PartyId>>,
    /// Piece 6, H4: one voting state per (view, confirming party), with the
    /// party's threshold and confirming hosts fixed at the request's sequence.
    votes: BTreeMap<(Hash, PartyId), Vote>,
    /// Per participant, every view hash that participant received. **Not the
    /// views it is an informee of:** `collect_tops`
    /// (`altcanton-validation/src/spine.rs`) addresses a maximal view with its
    /// whole subtree, so a recipient holds subviews it is no informee of, and
    /// §11's audit check 2 quantifies over all of them. Fixed at `start`.
    recipients: BTreeMap<String, BTreeSet<Hash>>,
    /// Every (view, party, host) whose vote arrived. A host's first vote
    /// stands; a second is a duplicate.
    answered: BTreeSet<(Hash, PartyId, String)>,
    counted: Vec<CountedResponse>,
    verdict: Option<Verdict>,
}

/// Piece 6, H4: one confirming party's vote on one view, Canton's
/// `ConsortiumVotingState` (`ConfirmationResponseProcessor`, read 2026-11-30 at
/// c548c9ba). It approves at `threshold` approvals, and rejects at `threshold`
/// rejections or once `threshold` approvals are unreachable. An abstain counts
/// only towards unreachable.
#[derive(Clone, Debug, Default)]
pub struct Vote {
    pub threshold: usize,
    /// The hosts that may vote: a confirming permission at the request's
    /// sequence.
    pub confirmers: BTreeSet<String>,
    pub approvals: usize,
    pub rejections: usize,
    pub abstains: usize,
    /// `Some` once the party has settled; later votes change nothing.
    pub settled: Option<bool>,
}

impl Vote {
    /// Count one host's vote and answer whether it settled the party.
    pub fn count(&mut self, approve: bool, abstain: bool) -> Option<bool> {
        if self.settled.is_some() { return None; }
        match (approve, abstain) {
            (true, _) => self.approvals += 1,
            (false, true) => self.abstains += 1,
            (false, false) => self.rejections += 1,
        }
        let n = self.confirmers.len();
        if self.approvals >= self.threshold {
            self.settled = Some(true);
        } else if self.rejections >= self.threshold
            || self.rejections + self.abstains + self.threshold > n
        {
            self.settled = Some(false);
        }
        self.settled
    }
}

impl Aggregator {
    /// `now`, `seq` and `record_time` come from the caller. `record_time` is the
    /// request's own, in microseconds, and `timeout_ms` is §13's confirmation
    /// timeout added to it. `backstop` is the wall-clock milliseconds.
    ///
    /// The caller runs `check_tree` first. A malformed tree never reaches an
    /// aggregation, because §10 rejects it before any participant spends
    /// interpretation work on it.
    ///
    /// # Preconditions
    /// `check_tree(tree, topo, seq)` must already have returned `Ok`, at the
    /// same `seq` passed here. Nothing here enforces that: a tree with no views
    /// builds an `awaited` map that is empty rather than merely satisfied, and
    /// while `on_response`'s own end-of-loop check refuses to read that as a
    /// settled approve, skipping `check_tree` still means every other shape
    /// guard it runs — parent commitments, root membership, answerability —
    /// never ran either. Answerability includes the hosting check, so skipping
    /// it also admits an `awaited` party no response can ever remove.
    #[allow(clippy::too_many_arguments)]
    pub fn start(node: impl Into<String>, domain: &DomainId, tree: &InformeeTree, topo: &Topology,
        seq: u64, record_time: i64, timeout_ms: u64, now: u64, backstop: u64) -> Aggregator
    {
        let node = node.into();
        let mut confirming = BTreeMap::new();
        for v in &tree.views {
            let parties: BTreeSet<PartyId> = v.informees.iter()
                .filter(|i| i.role == Role::Confirming).map(|i| i.party.clone()).collect();
            confirming.insert(v.view_hash, parties);
        }
        let awaited = confirming.clone();
        let mut votes = BTreeMap::new();
        for (view_hash, parties) in &confirming {
            for party in parties {
                let confirmers = topo.hosts_of(party, seq).into_iter().flatten()
                    .filter(|(_, p)| p.can_confirm()).map(|(h, _)| h.clone()).collect();
                let threshold = topo.threshold_of(party, seq).unwrap_or(1) as usize;
                votes.insert((*view_hash, party.clone()),
                    Vote { threshold, confirmers, ..Vote::default() });
            }
        }
        let recipients = recipient_views(tree, topo, seq, &node);
        Aggregator {
            node,
            domain: domain.clone(),
            root_hash: tree.root_hash,
            seq,
            ledger_time: tree.ledger_time,
            deadline_rt: record_deadline(record_time, timeout_ms),
            deadline_at: now.saturating_add(backstop),
            confirming,
            awaited,
            votes,
            recipients,
            answered: BTreeSet::new(),
            counted: Vec::new(),
            verdict: None,
        }
    }

    /// Per participant, the views it received. `settle_finished` reads it to
    /// address the verdict and to narrow each recipient's body.
    pub fn recipients(&self) -> &BTreeMap<String, BTreeSet<Hash>> { &self.recipients }

    /// The sequence this request was assigned. §10 reads topology as of this
    /// one, and `hosts` takes it on every call.
    pub fn request_sequence(&self) -> u64 { self.seq }

    pub fn verdict(&self) -> Option<&Verdict> { self.verdict.as_ref() }

    /// Per view, the confirming parties not yet settled as approving. Issue #499's
    /// conformance test compares it with the Quint model's `awaited` after every step.
    pub fn awaited(&self) -> &BTreeMap<Hash, BTreeSet<PartyId>> { &self.awaited }

    /// One participant's batch. Returns what it ignored, and writes a warning
    /// event for each. **The rule applies per entry, not per batch**: one bad
    /// entry must not discard the good ones beside it.
    pub fn on_response(&mut self, r: &ConfirmationResponse, topo: &Topology) -> Vec<Ignored> {
        let mut ignored = Vec::new();
        if self.verdict.is_some() { return ignored; }
        // Piece 5-2 (K10): judged against the sender's key at the request's own
        // sequence, as hosting is, so a member that rotates its key mid-request
        // still answers under the key it held when the request was ordered.
        let signed = topo.member_key(&r.sender, self.seq)
            .is_some_and(|key| verify(&key, &response_hash(&self.domain, r), &r.signature));
        if !signed {
            ignored.push(Ignored::BadSignature { sender: r.sender.clone() });
            self.warn(&ignored[0]);
            return ignored;
        }
        if r.root_hash != self.root_hash {
            ignored.push(Ignored::WrongRoot { sender: r.sender.clone(), root_hash: r.root_hash });
            self.warn(&ignored[0]);
            return ignored;
        }
        for entry in &r.views {
            let Some(confirming) = self.confirming.get(&entry.view_hash).cloned() else {
                let i = Ignored::UnknownView {
                    sender: r.sender.clone(), view_hash: entry.view_hash };
                self.warn(&i);
                ignored.push(i);
                continue;
            };
            // `eligible` is the parties this view gives a confirming role.
            // `mine` narrows those to the ones this sender confirms for, at the
            // request's sequence, which is the set it legitimately answers for.
            let eligible: Vec<&PartyId> =
                entry.parties.iter().filter(|p| confirming.contains(p)).collect();
            let mine: Vec<PartyId> = eligible.iter()
                .filter(|p| self.votes.get(&(entry.view_hash, (**p).clone()))
                    .is_some_and(|v| v.confirmers.contains(&r.sender)))
                .map(|p| (*p).clone()).collect();
            // A sender naming a confirming party it does not host is a fault
            // worth reporting **even when the rest of the entry counts**. A
            // stale topology produces exactly that shape, and without this the
            // dropped vote would leave the transaction to time out with no
            // signal saying why.
            //
            // One warning per entry rather than one per party: `entry.parties`
            // is attacker-controlled, so a per-party warning would let a sender
            // choose how many lines the mediator writes.
            if mine.len() != eligible.len() || mine.is_empty() {
                let i = Ignored::NotHosted {
                    sender: r.sender.clone(), view_hash: entry.view_hash };
                self.warn(&i);
                ignored.push(i);
            }
            if mine.is_empty() { continue; }
            let mut fresh = Vec::new();
            for p in mine {
                if !self.answered.insert((entry.view_hash, p.clone(), r.sender.clone())) {
                    let i = Ignored::Duplicate {
                        sender: r.sender.clone(), view_hash: entry.view_hash, party: p };
                    self.warn(&i);
                    ignored.push(i);
                    continue;
                }
                fresh.push(p);
            }
            if fresh.is_empty() { continue; }
            let abstain = entry.reason.as_ref().is_some_and(|reason| reason.code.is_abstain());
            if !entry.approve && abstain && let Some(reason) = &entry.reason {
                // Piece 2c's abstain, logged as what it is, so an operator does
                // not read "could not judge" as "judged invalid". It counts
                // only towards unreachable (H4).
                tracing::info!(node = %self.node, sender = %r.sender,
                    view_hash = %entry.view_hash, code = reason.code.as_str(),
                    "abstained");
            }
            let mut rejected = false;
            for p in &fresh {
                let vote = self.votes.get_mut(&(entry.view_hash, p.clone()))
                    .expect("`mine` keeps only parties with a vote");
                // **A vote for a party already settled is not counted** (H4):
                // the verdict names the votes that settled each party and the
                // dissent before them, and nothing after.
                if vote.settled.is_some() { continue; }
                self.counted.push(CountedResponse { view_hash: entry.view_hash, party: p.clone(),
                    participant: r.sender.clone(), approve: entry.approve });
                match vote.count(entry.approve, abstain) {
                    Some(true) => {
                        if let Some(set) = self.awaited.get_mut(&entry.view_hash) { set.remove(p); }
                    }
                    Some(false) => rejected = true,
                    None => {}
                }
            }
            if rejected {
                // A party that can no longer approve settles the verdict. The
                // mediator stops waiting, which releases every participant's
                // locks sooner. Any entry after this one in the same batch is
                // not counted: the aggregation never used it, and `counted`
                // names what was used. §11's audit therefore expects a
                // participant's later entries in a rejected batch to be
                // legitimately absent.
                self.settle(false, entry.reason.clone(), Some(entry.view_hash));
                return ignored;
            }
        }
        // An empty map satisfies `all` vacuously, so an aggregator that never
        // awaited anything (a tree with no views, which `check_tree` should
        // have already rejected) must not settle an approve here too.
        if !self.awaited.is_empty() && self.awaited.values().all(|s| s.is_empty()) {
            self.settle(true, None, None);
        }
        ignored
    }

    /// §13's deadline in record time (issue #86), as Canton's mediator times a
    /// request out by sequencer time. Deterministic, and a test drives it exactly.
    ///
    /// **It fires only once a message's record time is strictly past the
    /// deadline**, so a response stamped exactly at the deadline still counts.
    /// Canton: `MediatorState.pendingTimedoutRequest` takes the deadlines
    /// `rangeUntil(cutoff)`, strictly before the event's timestamp, and
    /// `ConfirmationRequestAndResponseProcessor` accepts a response while
    /// `ts <= participantResponseDeadline` (canton 3694e3f, read 2026-12-06).
    ///
    /// Junk traffic cannot hurry it: record time runs at the ordering authority's
    /// clock however many messages are ordered.
    pub fn on_record_time(&mut self, record_time: i64) {
        if self.verdict.is_none() && record_time > self.deadline_rt {
            self.settle(false, Some(ViewRejection::new(ReasonCode::Timeout,
                format!("no verdict by record time {}", self.deadline_rt))), None);
        }
    }

    /// §13's wall-clock backstop. A record-time deadline never fires on a network
    /// with no further traffic, so the timer exists for that case alone.
    pub fn on_clock(&mut self, now: u64) {
        if self.verdict.is_none() && now >= self.deadline_at {
            self.settle(false, Some(ViewRejection::new(ReasonCode::Timeout,
                format!("no verdict by time {}", self.deadline_at))), None);
        }
    }

    fn settle(&mut self, approve: bool, reason: Option<ViewRejection>,
        reject_view_hash: Option<Hash>)
    {
        self.verdict = Some(Verdict { root_hash: self.root_hash, approve, reason,
            counted: self.counted.clone(), reject_view_hash, signature: altcanton_model::Signature::unsigned() });
    }

    /// Every event carries `node` as a field of its own, at every level. A span
    /// is a convenience and the field is the guarantee.
    fn warn(&self, i: &Ignored) {
        match i {
            Ignored::WrongRoot { sender, root_hash } => tracing::warn!(
                node = %self.node, sender = %sender, root_hash = %root_hash,
                "response names another transaction"),
            Ignored::UnknownView { sender, view_hash } => tracing::warn!(
                node = %self.node, sender = %sender, view_hash = %view_hash,
                "response names a view this mediator does not know"),
            Ignored::NotHosted { sender, view_hash } => tracing::warn!(
                node = %self.node, sender = %sender, view_hash = %view_hash,
                "response names a party this sender may not answer for"),
            Ignored::Duplicate { sender, view_hash, party } => tracing::warn!(
                node = %self.node, sender = %sender, view_hash = %view_hash, party = %party.0,
                "duplicate response entry"),
            Ignored::BadSignature { sender } => tracing::warn!(
                node = %self.node, sender = %sender,
                "response signature does not verify against the sender's key"),
        }
    }
}

/// Milliseconds since the epoch, which is the scale §13's `deadline_backstop_ms`
/// is configured in.
///
/// One function, read at both call sites — `handle_payload`, which passes it to
/// `Aggregator::start`, and the tick that fires the deadline: `deadline_at` and
/// the clock it is compared against must never come from two different readings
/// of time. A clock set before the epoch reads as 0.
/// `Aggregator::start` then sets `deadline_at` to that same 0 plus the backstop,
/// so `on_clock`'s `now >= deadline_at` check compares 0 against a positive
/// backstop and stays false forever: the backstop fires never, not at once. That
/// is the unsafe direction for a deadline whose whole job is to stop a
/// transaction waiting forever, and it is a known limit, not a considered choice.
fn now_ms() -> u64 {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX)
}

/// §13's record-time deadline: `record_time` in microseconds plus `timeout_ms`,
/// saturating, so a timeout too large to add puts the deadline out of reach rather
/// than wrapping it into the past.
fn record_deadline(record_time: i64, timeout_ms: u64) -> i64 {
    let timeout_us = i64::try_from(timeout_ms).unwrap_or(i64::MAX).saturating_mul(1_000);
    record_time.saturating_add(timeout_us)
}

/// §10's mediator as a running service. It subscribes under §13's configured
/// identifier, and every message it acts on arrives through the sequencer, so
/// its view of the order is the network's.
///
/// **The inbox is an argument.** Delivery is live-only, and `tokio::spawn`
/// returns before the future has run, so a `run` that subscribed inside itself
/// would let a tree be sequenced and delivered before the mediator was on the
/// subscriber list. The caller subscribes first and spawns second, which is the
/// rule `altcanton_participant::run::subscribe` already states.
///
/// **It returns only when its inbox closes or a verdict fails to order.** The
/// second is an error naming the root, and the binary exits on it. A failed order
/// does not prove the verdict went undelivered, but a verdict that never reaches
/// the order strands every recipient's locks, and a mediator that carried on would
/// hide that behind ordinary traffic.
///
/// The gRPC sequencer delivers live and runs in this process, so this mediator has no
/// history to read: [`run_from`] is the one that does.
pub async fn run<O>(orderer: O, cfg: MediatorConfig,
    inbox: mpsc::Receiver<SequencedMessage>) -> Result<(), VerdictNotOrdered>
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    run_from(orderer, cfg, inbox, 0).await
}

/// [`run`], for an inbox that starts with the order's history (issue #165). Every
/// message below sequence `live_from` was ordered before this process started. The
/// mediator folds its topology and reads back the verdicts it ordered itself, so a
/// root settled before a restart is remembered for the rest of its window, and it acts
/// on none of that history: those requests were settled, or timed out, before this
/// process ran, and a verdict ordered for one now would reach nobody waiting on it
/// (piece 3, T9).
///
/// A chain domain reads its order from genesis, and the chain keeps the mediator's
/// verdicts for it, so nothing here is written to disk of its own.
pub async fn run_from<O>(orderer: O, cfg: MediatorConfig,
    mut inbox: mpsc::Receiver<SequencedMessage>, live_from: u64) -> Result<(), VerdictNotOrdered>
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    let mut live = Live::default();
    // **Every verdict orders in a task of its own, and this set holds the tasks.**
    // An orderer may wait for finality before it answers. Awaited inline, that wait
    // holds this loop: no inbox is drained, no `on_record_time` runs, no tick is
    // serviced, the deadlines fire late, and the sequencer drops a subscriber whose
    // channel fills (§7). The Solana ordering design, decision 9.
    let mut in_flight: InFlight = JoinSet::new();
    // **Every root this mediator has sent a verdict for, for its window** (issues
    // #84 and #165). A later tree naming a rejected root orders the same reject
    // again, and one naming an approved root orders that root's settlement notice
    // again. So one root never draws two different verdicts while a tree for it can
    // still be approved, and `window` says why that is long enough.
    let mut settled = Settled::new(&cfg.mediator, cfg.limits.max_settled_roots,
        cfg.limits.max_settled_bytes, window(&cfg.parties.read().topology, u64::MAX));
    // While the history is read, the ledger time each tree addressed to this mediator
    // binds, by root, until its verdict is read back.
    let mut history: Notes = BTreeMap::new();
    // Piece 4's bookkeeping: which request each verdict releases (N8), and the
    // items that took locks no verdict will release (N15).
    let mut releases = Releases::default();
    // §13 names four settings and no tick, so the tick derives from the backstop
    // rather than becoming a fifth one a deployment can mis-set. The floor keeps
    // a small backstop from spinning the loop.
    let mut tick = tokio::time::interval(
        Duration::from_millis((cfg.deadline_backstop_ms / 10).max(10)));
    loop {
        tokio::select! {
            msg = inbox.recv() => {
                let Some(msg) = msg else { break };
                settled.on_record_time(msg.record_time);
                if msg.sequence < live_from {
                    cfg.parties.fold_message(&cfg.mediator, cfg.topology_key.as_ref(), &msg);
                    settled.widen(window(&cfg.parties.read().topology, u64::MAX));
                    recall(&cfg, &mut settled, &mut history, &msg);
                    continue;
                }
                // Every live aggregation sees every message's record time, which
                // is what makes §10's deadline fire on a network that is still
                // moving. Any message carries the authority's clock, its own
                // verdicts included, and however many arrive, record time
                // advances only as fast as that clock (issue #86).
                for agg in live.values_mut() { agg.on_record_time(msg.record_time); }
                releases.on_record_time(msg.record_time);
                // Piece 3. Topology first, so a request ordered after a topology
                // transaction is judged with it, and before the sender filter
                // below: on the chain the mediator orders topology itself.
                cfg.parties.fold_message(&cfg.mediator, cfg.topology_key.as_ref(), &msg);
                settled.widen(window(&cfg.parties.read().topology, u64::MAX));
                // **A verdict the previous process ordered can land after the live head**,
                // for a tree the history held, so no aggregation here will settle it.
                // Read back as the history is, it is remembered all the same. A verdict
                // this process sent is already remembered, and this changes nothing.
                if msg.sender == cfg.mediator && !history.is_empty() {
                    recall(&cfg, &mut settled, &mut history, &msg);
                }
                // The mediator never acts on its own message. The envelope
                // filter below already drops a settled verdict, because that
                // one names a participant rather than this mediator; the
                // `check_tree` rejection still broadcasts, and this check is
                // what drops that one.
                if msg.sender != cfg.mediator {
                    // Piece 4. Whether this item's locks already have a verdict
                    // coming. One that took locks and starts nothing here is N15's
                    // orphan, released at its own deadline.
                    let mut claimed = false;
                    for env in &msg.envelopes {
                        // **Only an envelope that names the mediator.** §7.1
                        // delivers an empty recipient list to every subscriber,
                        // and B1's submission path broadcasts every transaction,
                        // so without this the mediator reads a whole `Transaction`
                        // per submission. It decodes as neither a tree nor a
                        // response — measured — so `handle_payload` would write
                        // its warning once per legitimate transaction, and the
                        // warning would then mean nothing. §13 has a submitter
                        // address the tree to this identifier, which is what
                        // makes the filter the right one rather than a mute.
                        if env.recipients.iter().any(|r| r == &cfg.mediator) {
                            handle_payload(&orderer, &cfg, &mut live, &mut in_flight,
                                &mut settled, &mut releases, &mut claimed, &msg, &env.payload);
                        }
                    }
                    if !claimed && !msg.nullifiers.is_empty() {
                        tracing::info!(node = %cfg.mediator, sender = %msg.sender, seq = msg.sequence,
                            nullifiers = msg.nullifiers.len(), "an item took locks no verdict will release");
                        releases.orphan(release_of(&msg), msg.record_time, cfg.confirmation_timeout_ms, now_ms(),
                            cfg.deadline_backstop_ms);
                    }
                }
            }
            // §13's wall-clock backstop. `on_record_time` cannot fire on a silent
            // network, and a silent network is the only case the backstop is for.
            _ = tick.tick() => {
                let now = now_ms();
                for agg in live.values_mut() { agg.on_clock(now); }
                releases.on_clock(now);
                // A noted tree whose verdict never came, its aggregation lost with the
                // process before, is dropped once no verdict for it can still land.
                if !history.is_empty() {
                    let past = record_deadline(settled.record_time, cfg.confirmation_timeout_ms)
                        .saturating_sub(settled.window);
                    history.retain(|_, (_, at)| *at >= past);
                }
            }
            // A verdict that finished ordering. On an empty set `join_next` answers
            // `None` at once, which fails the pattern, and `select!` then disables this
            // arm for the call and waits on the other two.
            Some(joined) = in_flight.join_next() => {
                if let Some((root_hash, envelopes)) = ordered(joined)? {
                    // The root's entry keeps its anchor. One a cap evicted while its
                    // verdict was ordering starts a window of its own.
                    settled.insert(root_hash, Remembered::Rejected(envelopes), None);
                }
            }
        }
        settle_finished(&orderer, &cfg, &mut live, &mut in_flight, &mut settled, &mut releases);
        for release in releases.expired() {
            send_release(&orderer, &cfg, &mut in_flight, release);
        }
    }
    // **The inbox closed, and a verdict already handed to the orderer still
    // counts.** Returning now would drop the set, abort those tasks, and report a
    // clean stop over a verdict that may be failing.
    while let Some(joined) = in_flight.join_next().await {
        ordered(joined)?;
    }
    Ok(())
}

/// The trees the history addressed to this mediator, by root, while each waits for its
/// verdict to be read back: the ledger time its root binds, and the tree's record time.
type Notes = BTreeMap<Hash, (Option<i64>, i64)>;

/// One message of the order's history, read for the settled record (issue #165). A tree
/// addressed to this mediator notes the ledger time its root binds. One of the mediator's
/// own batches remembers the root it settled, from that ledger time, as the live path
/// would have.
fn recall(cfg: &MediatorConfig, settled: &mut Settled, history: &mut Notes, msg: &SequencedMessage)
{
    if msg.sender != cfg.mediator {
        for env in msg.envelopes.iter().filter(|e| e.recipients.iter().any(|r| r == &cfg.mediator)) {
            if let Ok(tree) = decode_informee_tree_bytes(&env.payload) {
                // A forged tree for the same root binds no time, and does not erase one an
                // earlier tree for it bound.
                let bound = bound_ledger_time(&tree);
                // Bounded like the record. A dropped note leaves its root's window to
                // start at its verdict's record time, so it is reported.
                if history.len() >= cfg.limits.max_settled_roots && !history.contains_key(&tree.root_hash) {
                    tracing::warn!(node = %cfg.mediator, seq = msg.sequence, root_hash = %tree.root_hash,
                        "too many trees in the history await a verdict; its ledger time is not noted");
                    continue;
                }
                let noted = history.entry(tree.root_hash).or_insert((bound, msg.record_time));
                if noted.0.is_none() { noted.0 = bound; }
            }
        }
        return;
    }
    if let Some((root_hash, remembered)) = Remembered::of_batch(&msg.envelopes) {
        let ledger_time = history.remove(&root_hash).and_then(|(t, _)| t);
        settled.insert(root_hash, remembered, ledger_time);
    }
}

/// The verdicts still ordering. Each task answers for one root.
/// A task answers `Some` when its verdict fell back to a reject (N8's stale
/// release), and the root is then remembered as rejected with that batch.
type InFlight = JoinSet<Ordered>;

/// What one ordering task answers: `Some` names a root that fell back to a reject.
type Ordered = Result<Option<(Hash, Vec<Envelope>)>, VerdictNotOrdered>;

/// Piece 4's bookkeeping in the mediator.
#[derive(Default)]
struct Releases {
    /// The request a live aggregation's verdict releases (N8). A request that took
    /// no locks has no entry, and its verdict releases nothing.
    by_root: BTreeMap<Hash, Release>,
    /// N15: an item that took locks and started no aggregation here, by its
    /// sequence, with §13's two deadlines: record time in microseconds and the
    /// wall clock in milliseconds. At either one the mediator orders a
    /// release-only item.
    orphans: BTreeMap<u64, (i64, u64, Release)>,
    /// Orphans past a deadline, waiting for `expired` to hand them out.
    due: Vec<Release>,
}

impl Releases {
    fn orphan(&mut self, release: Release, record_time: i64, timeout_ms: u64, now: u64, backstop: u64) {
        let seq = release.holder;
        self.orphans.insert(seq,
            (record_deadline(record_time, timeout_ms), now.saturating_add(backstop), release));
    }

    /// The same rule as `Aggregator::on_record_time`: strictly past the deadline.
    fn on_record_time(&mut self, record_time: i64) {
        let due: Vec<u64> = self.orphans.iter().filter(|(_, (d, _, _))| record_time > *d).map(|(s, _)| *s).collect();
        for s in due { self.due.extend(self.orphans.remove(&s).map(|(_, _, r)| r)); }
    }

    fn on_clock(&mut self, now: u64) {
        let due: Vec<u64> = self.orphans.iter().filter(|(_, (_, t, _))| now >= *t).map(|(s, _)| *s).collect();
        for s in due { self.due.extend(self.orphans.remove(&s).map(|(_, _, r)| r)); }
    }

    fn expired(&mut self) -> Vec<Release> { std::mem::take(&mut self.due) }
}

/// The release a request's own item names: its sequence and the nullifiers it
/// declared. The chain needs both (4-3). **A nullifier list that does not decode
/// is released by sequence alone**: the gRPC sequencer needs nothing more, and the
/// chain then answers a stale release, which the callers already handle. The
/// ordering authority encoded the list itself, so this arm is not expected.
fn release_of(msg: &SequencedMessage) -> Release {
    let nullifiers = nullifiers_from_wire(&msg.nullifiers).unwrap_or_else(|e| {
        tracing::warn!(seq = msg.sequence, sender = %msg.sender, error = %e,
            "an ordered item's nullifiers do not decode; releasing by sequence alone");
        Vec::new()
    });
    Release { holder: msg.sequence, nullifiers }
}

/// How long the mediator keeps a settled root (issue #165): **twice the ledger time
/// tolerance, in record time**, from the later of the record time it settled at and the
/// ledger time its tree binds. Canton's `mediatorDeduplicationTimeout`, which must be at
/// least twice the time tolerance its requests are checked against
/// (`DynamicSynchronizerParameters`, read 2026-12-08 at `3694e3f`), and which its
/// `MediatorEventDeduplicator` keeps every request UUID for.
///
/// **Why twice is enough.** A confirmer approves a request only while its record time is
/// within the tolerance of its ledger time (L5), and the root hash binds the ledger time,
/// so every tree for one root carries the same one. A root settled at record time `r` with
/// ledger time `l` can draw an approve again only at a record time no later than
/// `l + tolerance`, and the window runs to `max(r, l) + 2 × tolerance`. Past it, an honest
/// confirmer rejects any tree for the root on its own, so forgetting the root lets no
/// verdict through that contradicts the first one's outcome.
///
/// **A tree whose root does not bind its own ledger time has none to read**, and its root
/// is kept from its record time alone. That covers a reassignment, which carries no ledger
/// time and is held to its contract's activeness instead, and a tree that misstates its
/// ledger time. A sender who learns a root more than the tolerance before its ledger time
/// can still have it rejected early and approved after the window: issue #165's pull
/// request names that accept.
///
/// **A raised tolerance reaches every root still kept** ([`Settled::widen`]), but not one
/// already forgotten: raise 60 s to 600 s, and a root forgotten at 120 s can be approved
/// at 300 s. Canton refuses a raise past its deduplication timeout without a `force` flag;
/// here it is the second named accept, and the topology fold does not refuse it.
fn window(topology: &Topology, seq: u64) -> i64 {
    topology.ledger_time_tolerance(seq).max(0).saturating_mul(2)
}

/// The ledger time `tree`'s root hash binds, or `None` when the root does not recompute
/// from the tree's own fields with it. Read apart from `check_tree`, so a rejected tree
/// that still binds its time keeps its root for that time's window.
fn bound_ledger_time(tree: &InformeeTree) -> Option<i64> {
    tree.ledger_time.filter(|t|
        root_hash_from_parts(&tree.root_view_hashes, tree.submitters_hash, *t) == tree.root_hash)
}

/// What the mediator keeps of one root's verdict.
#[derive(Clone, Debug, PartialEq)]
enum Remembered {
    /// The batch a reject went out in, ordered again for a later tree.
    Rejected(Vec<Envelope>),
    /// The broadcast envelopes an approved root's batch carried, which is its
    /// settlement notice. **The verdict itself is not kept.** An approve ordered
    /// again fails §11's check 3 at every honest recipient of a replay, because
    /// the replay's own answer is a reject. The notice carries no counted answer,
    /// so no check reads it, and it releases a replay's pending request.
    Approved(Vec<Envelope>),
}

impl Remembered {
    /// What one of the mediator's own ordered batches settled, read back from the order
    /// (issue #165): the root and what a later tree for it draws. An aggregation's batch
    /// carries a settlement notice, which names the outcome; `check_tree`'s reject is one
    /// broadcast verdict. Anything else the mediator orders — a topology transaction, a
    /// release — settles no root.
    fn of_batch(envelopes: &[Envelope]) -> Option<(Hash, Remembered)> {
        let broadcasts = || envelopes.iter().filter(|e| e.recipients.is_empty());
        if let Some(notice) = broadcasts().find_map(|e| decode_settlement_notice_bytes(&e.payload).ok()) {
            return Some((notice.root_hash, match notice.rejected {
                None => Remembered::Approved(broadcasts().cloned().collect()),
                Some(_) => Remembered::Rejected(envelopes.to_vec()),
            }));
        }
        let verdict = broadcasts().find_map(|e| decode_verdict_bytes(&e.payload).ok())?;
        (!verdict.approve).then(|| (verdict.root_hash, Remembered::Rejected(envelopes.to_vec())))
    }
}

/// Every root the mediator has sent a verdict for, until its window passes (issue #165),
/// and at most `cap` of them, holding at most `cap_bytes` of envelopes.
///
/// **The window is the domain's, and only grows.** Each root keeps its anchor, the later
/// of the record time it settled at and the ledger time its tree binds, and is forgotten
/// once the record time passes the anchor by the widest [`window`] this mediator has read.
/// A tolerance raised while a root is kept stretches that root's window with it, since a
/// confirmer judges a replay by the tolerance at the replay's own sequence. A lowered one
/// shortens nothing, which only keeps a root longer.
///
/// **The caps are a memory bound, not the retention rule.** Any sender can add a root by
/// addressing the mediator a tree, and a rejected root keeps its whole verdict batch, whose
/// details a confirmer wrote, so a flood fills the record faster than the window empties
/// it. Past either cap the root settled first goes, with a warning, because it can then
/// draw a second verdict while its window is still open. The caps evict in the order roots
/// settled rather than the order they expire, so a sender cannot pin its own roots with a
/// far ledger time and push everyone else's out.
#[derive(Default)]
struct Settled {
    by_root: BTreeMap<Hash, Entry>,
    /// Each root by its anchor.
    by_anchor: BTreeSet<(i64, Hash)>,
    /// Each root by the order it settled in, for the caps.
    by_arrival: BTreeMap<u64, Hash>,
    arrivals: u64,
    /// The envelope bytes every entry keeps, summed.
    bytes: usize,
    /// The latest record time the mediator has read.
    record_time: i64,
    /// The widest window this mediator has read.
    window: i64,
    cap: usize,
    cap_bytes: usize,
    node: String,
}

struct Entry {
    remembered: Remembered,
    anchor: i64,
    arrival: u64,
    bytes: usize,
}

/// What a remembered batch holds, roughly: its payloads and the names it addresses.
fn batch_bytes(remembered: &Remembered) -> usize {
    let (Remembered::Rejected(envelopes) | Remembered::Approved(envelopes)) = remembered;
    envelopes.iter().map(|e| e.payload.len() + e.recipients.iter().map(String::len).sum::<usize>()).sum()
}

impl Settled {
    fn new(node: &str, cap: usize, cap_bytes: usize, window: i64) -> Settled {
        Settled { cap, cap_bytes, window, node: node.to_string(), record_time: i64::MIN,
            ..Settled::default() }
    }

    fn get(&self, root_hash: &Hash) -> Option<&Remembered> {
        self.by_root.get(root_hash).map(|e| &e.remembered)
    }

    /// Take the window the topology sets now, if it is wider than every one before.
    fn widen(&mut self, window: i64) { self.window = self.window.max(window); }

    /// Forget every root whose window `record_time` has passed. **Strictly past**, the
    /// rule `Aggregator::on_record_time` and N15's orphans follow: at the closing record
    /// time itself a root is still remembered.
    fn on_record_time(&mut self, record_time: i64) {
        self.record_time = self.record_time.max(record_time);
        while let Some(&(anchor, root)) = self.by_anchor.first() {
            if record_time <= anchor.saturating_add(self.window) { break; }
            self.by_anchor.pop_first();
            if let Some(entry) = self.by_root.remove(&root) {
                self.by_arrival.remove(&entry.arrival);
                self.bytes -= entry.bytes;
            }
        }
    }

    /// Remember one root's verdict from the later of the latest record time and the ledger
    /// time its tree binds. **A root already remembered keeps its anchor**, and only what a
    /// later tree draws changes: it is the same transaction, and a sender must not stretch
    /// its own entry by replaying it.
    fn insert(&mut self, root_hash: Hash, remembered: Remembered, ledger_time: Option<i64>) {
        let bytes = batch_bytes(&remembered);
        if let Some(entry) = self.by_root.get_mut(&root_hash) {
            self.bytes = self.bytes - entry.bytes + bytes;
            entry.bytes = bytes;
            entry.remembered = remembered;
        } else {
            let anchor = self.record_time.max(ledger_time.unwrap_or(i64::MIN));
            let arrival = self.arrivals;
            self.arrivals += 1;
            self.by_root.insert(root_hash, Entry { remembered, anchor, arrival, bytes });
            self.by_anchor.insert((anchor, root_hash));
            self.by_arrival.insert(arrival, root_hash);
            self.bytes += bytes;
        }
        while self.by_root.len() > self.cap || (self.bytes > self.cap_bytes && self.by_root.len() > 1) {
            let Some((_, oldest)) = self.by_arrival.pop_first() else { break };
            if let Some(entry) = self.by_root.remove(&oldest) {
                self.by_anchor.remove(&(entry.anchor, oldest));
                self.bytes -= entry.bytes;
                tracing::warn!(node = %self.node, root_hash = %oldest, cap = self.cap,
                    cap_bytes = self.cap_bytes, closes = entry.anchor.saturating_add(self.window),
                    record_time = self.record_time,
                    "the record of settled roots is full; forgetting a root before its window closes");
            }
        }
    }
}

/// Where a verdict's root's window starts: the ledger time its tree binds, when it binds
/// one, if that is later than the record time.
#[derive(Clone, Copy)]
struct Keep {
    ledger_time: Option<i64>,
}

/// Hand one verdict batch to the orderer, and remember it under its root. The one
/// place a verdict leaves the mediator, so no path can order a verdict it does not
/// remember.
///
/// **An approve is remembered by its broadcasts alone.** Those are the settlement
/// notice, which `submit_addressed_verdict` puts in every batch it settles. The
/// addressed verdict bodies are dropped, so a replay draws the notice and nothing
/// a recipient audits.
///
/// **Piece 4: `release` names the request whose locks this verdict releases**, in
/// the same order item (N8). `fallback` is what goes out instead when that release
/// is stale: an approve then becomes a `timeout` reject, because an approve is
/// safe only while its request still holds every lock. A reject needs no
/// fallback; it goes out again without the release.
#[allow(clippy::too_many_arguments)]
fn send_verdict<O>(orderer: &O, cfg: &MediatorConfig, in_flight: &mut InFlight,
    settled: &mut Settled, keep: Keep, root_hash: Hash, approve: bool, envelopes: Vec<Envelope>,
    release: Option<Release>, fallback: Option<Vec<Envelope>>)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    settled.insert(root_hash, if approve {
        Remembered::Approved(
            envelopes.iter().filter(|e| e.recipients.is_empty()).cloned().collect())
    } else {
        Remembered::Rejected(envelopes.clone())
    }, keep.ledger_time);
    let fallback = fallback.unwrap_or_else(|| envelopes.clone());
    in_flight.spawn(order(orderer.clone(), cfg.mediator.clone(), root_hash, envelopes, release,
        if approve { Some(fallback) } else { None }));
}

/// N15. Order a release-only item for an orphan's locks: no envelopes, so no
/// recipient reads anything, and the order advances the counter.
fn send_release<O>(orderer: &O, cfg: &MediatorConfig, in_flight: &mut InFlight, release: Release)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    let seq = release.holder;
    tracing::info!(node = %cfg.mediator, release = seq, "releasing an orphan's locks");
    let orderer = orderer.clone();
    let mediator = cfg.mediator.clone();
    in_flight.spawn(async move {
        let item = OrderItem { sender: mediator.clone(), envelopes: Vec::new(),
            nullifiers: Vec::new(), release: Some(release), max_record_time: None };
        match orderer.order(item).await {
            Ok(_) => Ok(None),
            // A lock already taken over, or released, leaves nothing to release.
            Err(OrderError::StaleRelease { .. }) => {
                tracing::warn!(node = %mediator, release = seq,
                    "an orphan's locks were already taken over; nothing to release");
                Ok(None)
            }
            Err(error) => {
                tracing::error!(node = %mediator, release = seq, error = %error,
                    "a release failed to order; the mediator stops");
                Err(VerdictNotOrdered { root_hash: None, error })
            }
        }
    });
}

/// A verdict the orderer did not accept, and the root it was for.
#[derive(Debug, thiserror::Error)]
#[error("an order of the mediator's failed (root {root_hash:?}): {error}")]
pub struct VerdictNotOrdered {
    /// The verdict's root, or `None` for N15's release-only item.
    pub root_hash: Option<Hash>,
    #[source]
    pub error: OrderError,
}

/// One finished ordering task. A panic inside the task is raised again here
/// rather than read as a failed order, because it is a bug, not a refusal.
fn ordered(joined: Result<Ordered, JoinError>) -> Ordered
{
    match joined {
        Ok(result) => result,
        // **Only a runtime shutdown cancels a task that `run` then joins.** `run`
        // aborts none itself, and a set it drops is never joined again. The
        // shutdown cancels the mediator or lets it finish its last poll, and
        // nothing reads the value either way. `into_panic` would panic here with a
        // message about the join error, not the verdict.
        Err(e) if e.is_cancelled() => Ok(None),
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// Order one verdict batch under the mediator's own identifier. The ERROR is
/// written here, where the root is known, and the loop stops on the value.
///
/// **A stale release falls back** (N8): the request's locks expired and another
/// request may hold them, so the same root goes out again with no release, as a
/// `timeout` reject when it was an approve. The fallback is answered `Some` so the
/// loop remembers the root as rejected.
async fn order<O: Orderer>(orderer: O, mediator: String, root_hash: Hash,
    envelopes: Vec<Envelope>, release: Option<Release>, approve_fallback: Option<Vec<Envelope>>)
    -> Result<Option<(Hash, Vec<Envelope>)>, VerdictNotOrdered>
{
    let item = OrderItem { sender: mediator.clone(), envelopes: envelopes.clone(),
        nullifiers: Vec::new(), release, max_record_time: None };
    let (result, remembered) = match orderer.order(item).await {
        Err(OrderError::StaleRelease { release }) => {
            tracing::warn!(node = %mediator, root_hash = %root_hash, release,
                "the request's locks expired before its verdict; ordering a reject without a release");
            let fallback = approve_fallback.unwrap_or(envelopes);
            let remembered = Some((root_hash, fallback.clone()));
            (orderer.order(OrderItem::new(mediator.clone(), fallback)).await, remembered)
        }
        other => (other, None),
    };
    match result {
        Ok(_) => Ok(remembered),
        Err(error) => {
            tracing::error!(node = %mediator, root_hash = %root_hash, error = %error,
                "a verdict failed to order; the mediator stops");
            Err(VerdictNotOrdered { root_hash: Some(root_hash), error })
        }
    }
}

/// One envelope's payload: a tree, a response, or neither.
///
/// **A tree is tried first, and no encoded response reaches the tree arm.**
/// Field 2 of a response is a `ViewResponse` where a tree carries
/// `submitters_hash`, and `encode_confirmation_response` always writes a
/// 32-byte `view_hash` into that message, so every `ViewResponse` runs to at
/// least 34 bytes and `hash_of` rejects it with `CodecError::BadHashLength`. A
/// response with no entries omits field 2 and fails the same way, on a length
/// of zero.
///
/// **The order decides nothing for raw bytes, and it does not need to.** A
/// sender writes what it likes and can reach either arm, so no guard here rests
/// on the order. `check_tree`, the live check and the settled check below are
/// what actually judge a tree.
///
/// **A payload that decodes as neither is dropped with one warning.** The caller
/// hands this only an envelope addressed to the mediator, so the warning names
/// traffic that was sent here on purpose and arrived unreadable.
#[allow(clippy::too_many_arguments)]
fn handle_payload<O>(orderer: &O, cfg: &MediatorConfig,
    live: &mut Live, in_flight: &mut InFlight, settled: &mut Settled,
    releases: &mut Releases, claimed: &mut bool, msg: &SequencedMessage, payload: &[u8])
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    if let Ok(tree) = decode_informee_tree_bytes(payload) {
        // Piece 4. The item's locks, if it took any, are released by the first
        // verdict this item draws, and by no second one.
        let release = (!*claimed && !msg.nullifiers.is_empty()).then(|| release_of(msg));
        // **The live check comes before `check_tree`, and the order is the
        // whole guard.** A root already aggregating has its verdict coming, and
        // nothing a later tree says about that root may change it. Reject first
        // and any sender settles a live transaction negatively for everyone, by
        // sending a tree that names the live root and fails a shape check — an
        // empty view list is enough. §6.6's root hash covers the views and the
        // submitters, so a second tree for the same root is the same
        // transaction, whether it is well formed or not.
        if live.contains_key(&tree.root_hash) {
            tracing::warn!(node = %cfg.mediator, sender = %msg.sender, seq = msg.sequence,
                root_hash = %tree.root_hash, "tree repeats a root already aggregating");
            return;
        }
        // **A settled root draws no second verdict** (issue #84). A malformed tree
        // arriving before the valid one draws a reject, and the valid one would
        // otherwise aggregate and settle the same root a second time.
        //
        // **A reject is ordered again.** The later tree's view envelopes still
        // reach their recipients, which record a request and lock its inputs, and
        // only a verdict releases them. The same reject settles them with the
        // root's one outcome, and a recipient already settled ignores it.
        //
        // **An approve is not: its settlement notice goes instead.** A replayed
        // request re-validates against a store that already holds its effects, so a
        // recipient answers reject. §11's check 3 would then read the old approve as
        // a verdict without that answer, which is `verdict_evidence` on honest
        // traffic. The notice carries no answer to audit, and it is what releases
        // the replay's pending request and its locks: `on_settlement_notice` is the
        // other caller of `LockRegistry::release`. Without it every replay would
        // strand both for the recipient's life.
        let keep = Keep { ledger_time: bound_ledger_time(&tree) };
        match settled.get(&tree.root_hash) {
            Some(Remembered::Rejected(envelopes)) => {
                tracing::warn!(node = %cfg.mediator, sender = %msg.sender, seq = msg.sequence,
                    root_hash = %tree.root_hash, "tree repeats a rejected root; ordering its reject again");
                let envelopes = resign(envelopes, cfg, &signer_for(cfg, msg.sequence));
                *claimed |= release.is_some();
                send_verdict(orderer, cfg, in_flight, settled, keep, tree.root_hash, false, envelopes,
                    release, None);
                return;
            }
            Some(Remembered::Approved(envelopes)) => {
                tracing::warn!(node = %cfg.mediator, sender = %msg.sender, seq = msg.sequence,
                    root_hash = %tree.root_hash,
                    "tree repeats an approved root; ordering its settlement notice again");
                let envelopes = resign(envelopes, cfg, &signer_for(cfg, msg.sequence));
                *claimed |= release.is_some();
                send_verdict(orderer, cfg, in_flight, settled, keep, tree.root_hash, true, envelopes,
                    release, None);
                return;
            }
            None => {}
        }
        // Piece 5-2 (K10): the request's signature, against its sender's member key
        // at the request's own sequence, before any shape check. A failure is a
        // reject like `check_tree`'s, broadcast for the same reason, and its detail
        // names a member and a sequence, never a party.
        let signed = cfg.parties.read().topology.member_key(&msg.sender, msg.sequence)
            .is_some_and(|key| verify(&key, &request_hash(&cfg.domain, &tree.root_hash),
                &tree.request_signature));
        // Issue #95: the view count before `check_tree`, whose own work is linear in
        // it, and the mediator's room after both, so a tree that is malformed is
        // reported as malformed whether or not the mediator is full.
        let checked = if signed {
            check_tree_size(&tree, &cfg.limits)
                .and_then(|()| check_tree(&tree, &cfg.parties.read().topology, msg.sequence))
                .and_then(|()| live.room_for(payload.len(), &cfg.limits))
        } else {
            Err(ViewRejection::new(ReasonCode::SubmitterAuthentication, format!(
                "the request signature does not verify against the sender's key at sequence {}",
                msg.sequence)))
        };
        if let Err(rejection) = checked {
            tracing::warn!(node = %cfg.mediator, sender = %msg.sender, seq = msg.sequence,
                root_hash = %tree.root_hash, code = rejection.code.as_str(),
                detail = %rejection.detail, "rejecting a tree");
            // No aggregation starts, and no response is waited for: §10 rejects a
            // malformed tree before any participant spends interpretation work.
            *claimed |= release.is_some();
            submit_verdict(orderer, cfg, in_flight, settled, keep, msg.sequence, &Verdict { root_hash: tree.root_hash,
                approve: false, reason: Some(rejection), counted: Vec::new(),
                reject_view_hash: None, signature: altcanton_model::Signature::unsigned() }, release);
            return;
        }
        tracing::info!(node = %cfg.mediator, sender = %msg.sender, seq = msg.sequence,
            root_hash = %tree.root_hash, views = tree.views.len(), "aggregating");
        if let Some(release) = release {
            *claimed = true;
            releases.by_root.insert(tree.root_hash, release);
        }
        live.insert(tree.root_hash, Aggregator::start(cfg.mediator.clone(), &cfg.domain, &tree,
            &cfg.parties.read().topology, msg.sequence, msg.record_time, cfg.confirmation_timeout_ms, now_ms(),
            cfg.deadline_backstop_ms), payload.len());
        return;
    }
    match decode_confirmation_response_bytes(payload, &msg.sender) {
        Ok(response) => match live.get_mut(&response.root_hash) {
            // `on_response` writes its own warning per `Ignored`, so the return
            // value is the caller's to use and this caller has no use for it.
            Some(agg) => { agg.on_response(&response, &cfg.parties.read().topology); }
            // Not `Ignored::WrongRoot`: that one names a live aggregation the
            // response does not match. This response matches nothing at all —
            // a settled transaction, or one this mediator never saw.
            None => tracing::warn!(node = %cfg.mediator, sender = %msg.sender,
                seq = msg.sequence, root_hash = %response.root_hash,
                "response names no live aggregation"),
        },
        Err(error) => tracing::warn!(node = %cfg.mediator, sender = %msg.sender,
            seq = msg.sequence, bytes = payload.len(), error = ?error,
            "payload is neither a tree nor a response"),
    }
}

/// One recipient's copy of a verdict. **This is the whole privacy rule**, so it
/// is one function and one test quantifies over it.
///
/// `counted` narrows to the views this recipient received. §11's audit check 2
/// quantifies over exactly those and check 3 over a subset of them, so neither
/// loses anything. Check 1 narrows with them, which is where §19 point 15's
/// accept already puts a view this participant does not hold.
///
/// **The detail travels only to a recipient that received the rejecting view.**
/// `checks.rs`'s check 7 builds a detail holding a whole view's informee map,
/// and `grounding.rs` builds one naming a party. A rejection the mediator
/// authored names no view, and its detail travels to everyone: §10 forbids one
/// of those from naming a party, and `no_check_tree_rejection_names_a_party`
/// pins it.
fn narrow(v: &Verdict, views: &BTreeSet<Hash>) -> Verdict {
    Verdict {
        root_hash: v.root_hash,
        approve: v.approve,
        reason: v.reason.as_ref().map(|r| ViewRejection::new(r.code,
            match v.reject_view_hash {
                Some(h) if !views.contains(&h) => String::new(),
                _ => r.detail.clone(),
            })),
        counted: v.counted.iter().filter(|c| views.contains(&c.view_hash)).cloned().collect(),
        // **Gated by the same test as the detail.** The hash is not opaque to a
        // recipient: `AncestorStep` carries `pub subview_hashes: Vec<Hash>`
        // (`spine.rs:23`), every child of that ancestor, so a participant
        // holding a middle view already sees its siblings' hashes. Passing this
        // through ungated would name which withheld sibling failed. Nothing on
        // the recipient side reads the field, so gating it costs nothing.
        reject_view_hash: v.reject_view_hash.filter(|h| views.contains(h)),
        // Signed after narrowing, by `verdict_bytes`, so each copy's signature
        // covers exactly what its recipient reads.
        signature: altcanton_model::Signature::unsigned(),
    }
}

/// A verdict's bytes, signed with the domain's topology key (K11). Every verdict
/// leaves through here, so none goes out unsigned.
fn verdict_bytes(cfg: &MediatorConfig, signer: &SigningKey, verdict: &Verdict) -> Vec<u8> {
    let mut verdict = verdict.clone();
    sign_verdict(signer, &cfg.domain, &mut verdict);
    encode_verdict_bytes(&verdict)
}

/// A remembered outcome's envelopes, each verdict and notice signed again with `signer`
/// (#306, A4a). A replayed root is a new request at a new sequence, and its recipients check
/// the outcome against the topology key in force there, which a rotation since the first
/// copy may have changed. Same fields, same recipients; only the signature moves. A replay
/// that arrives while the first verdict is still ordering is re-signed too; a participant
/// still holding the first request then refuses that copy with a WARN, and the first verdict
/// settles it.
fn resign(envelopes: &[Envelope], cfg: &MediatorConfig, signer: &SigningKey) -> Vec<Envelope> {
    envelopes.iter().map(|e| {
        let payload = if let Ok(mut n) = decode_settlement_notice_bytes(&e.payload) {
            sign_notice(signer, &cfg.domain, &mut n);
            encode_settlement_notice_bytes(&n)
        } else if let Ok(mut v) = decode_verdict_bytes(&e.payload) {
            sign_verdict(signer, &cfg.domain, &mut v);
            encode_verdict_bytes(&v)
        } else {
            e.payload.clone()
        };
        Envelope { recipients: e.recipients.clone(), payload }
    }).collect()
}

/// The topology key that signs the verdict and the notice for a request ordered at
/// `seq`: the one in force there (#306, A4a), which is what a participant checks them
/// against. A rotation ordered after the request leaves its verdict the old key's, so no
/// verdict races a rotation. **Not reached today**: the admin call refuses a rotation to
/// a key this process lacks, and a restarted gRPC synchronizer starts from genesis, so it
/// forgets the rotation along with the key. Should it be reached, the verdict goes out
/// under the genesis key, which every participant refuses, and the ERROR says why.
fn signer_for(cfg: &MediatorConfig, seq: u64) -> SigningKey {
    match cfg.signers.at(&cfg.parties.read().topology, seq) {
        Ok(k) => k.clone(),
        Err(key) => {
            tracing::error!(node = %cfg.mediator, seq, key = %key.fingerprint(),
                "this synchronizer does not hold the topology key in force at the request's sequence; \
                 its verdict will not verify");
            let genesis = cfg.signers.genesis();
            cfg.signers.holding(&genesis).expect("the genesis key is always held").clone()
        }
    }
}

/// **Addressed, one body per recipient.** Issue #105: a broadcast verdict told
/// every subscriber which parties confirmed which views of every transaction.
///
/// **One `submit`, whatever the recipient count.** The sequencer assigns one
/// sequence to a batch, and two recipients reading this verdict at different
/// sequences would break what §11's watermark means.
#[allow(clippy::too_many_arguments)]
fn submit_addressed_verdict<O>(orderer: &O, cfg: &MediatorConfig, in_flight: &mut InFlight,
    settled: &mut Settled, keep: Keep, seq: u64, verdict: &Verdict,
    recipients: &BTreeMap<String, BTreeSet<Hash>>,
    release: Option<Release>)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    tracing::info!(node = %cfg.mediator, root_hash = %verdict.root_hash,
        approve = verdict.approve, counted = verdict.counted.len(),
        recipients = recipients.len(), "verdict");
    if recipients.is_empty() {
        // `check_tree`'s check 4 refuses a view with no confirming party and
        // refuses one whose confirming party no participant hosts, so an
        // aggregation that started has at least one recipient. Reported rather
        // than asserted: this reads a map built from attacker-influenced data.
        // The empty batch still goes out, so the sequence exists and every
        // live aggregation's deadline still sees it.
        tracing::warn!(node = %cfg.mediator, root_hash = %verdict.root_hash,
            "a settled verdict addresses nobody");
    }
    let signer = signer_for(cfg, seq);
    let envelopes = addressed_batch(verdict, cfg, &signer, recipients);
    // N8's fallback for a stale release: the same recipients, a `timeout` reject.
    let fallback = (verdict.approve && release.is_some()).then(|| addressed_batch(&Verdict {
        root_hash: verdict.root_hash, approve: false,
        reason: Some(ViewRejection::new(ReasonCode::Timeout,
            "the request's locks expired before its verdict")),
        counted: Vec::new(), reject_view_hash: None, signature: altcanton_model::Signature::unsigned() }, cfg, &signer,
        recipients));
    send_verdict(orderer, cfg, in_flight, settled, keep, verdict.root_hash, verdict.approve, envelopes,
        release, fallback);
}

/// One verdict's batch: a body per recipient, then the settlement notice.
fn addressed_batch(verdict: &Verdict, cfg: &MediatorConfig, signer: &SigningKey,
    recipients: &BTreeMap<String, BTreeSet<Hash>>) -> Vec<Envelope>
{
    let mut envelopes: Vec<Envelope> = recipients.iter().map(|(participant, views)| {
        Envelope::to(vec![participant.clone()], verdict_bytes(cfg, signer, &narrow(verdict, views)))
    }).collect();
    // **The settlement notice, broadcast in this same batch.** Issue #117,
    // measured: a participant can receive a view envelope this mediator's map
    // does not place it for — a submitter's `--party-map` disagreeing about one
    // party is enough — and it then records a `Pending` and locks every
    // consumed contract its store holds. `consumed_and_held` reads the store,
    // not the hosted parties. `ApplyState::on_verdict` is the only caller of
    // `LockRegistry::release`, so without this the contract is wedged on that
    // node for the process's life.
    //
    // **It carries the root, the outcome and §7.2's code**, and it costs almost
    // no privacy:
    // §7.1 already delivers every sequence to every subscriber, so a
    // transaction's existence and timing are visible whatever this does. A
    // recipient that was addressed a verdict ignores the notice, because
    // `on_verdict` has already taken that root's entry. **The outcome fields
    // are what let an unaddressed submitter answer its own client**:
    // `wait_for_outcome` has no timeout, so a node with nothing to report hangs
    // that RPC for ever.
    let mut notice = SettlementNotice {
        root_hash: verdict.root_hash,
        // The code and never the detail. §7.2's set is closed and names no
        // party, which is the same split `narrow` makes for a recipient that
        // did not receive the rejecting view.
        rejected: if verdict.approve { None } else { verdict.reason.as_ref().map(|r| r.code) },
        signature: altcanton_model::Signature::unsigned(),
    };
    sign_notice(signer, &cfg.domain, &mut notice);
    envelopes.push(Envelope::broadcast(encode_settlement_notice_bytes(&notice)));
    envelopes
}

/// **The verdict broadcasts, and `handle_payload`'s `check_tree` arm is the only
/// caller.** That verdict carries `counted: Vec::new()` and a mediator-authored
/// detail, so it names no party and leaks nothing;
/// `no_check_tree_rejection_names_a_party` pins that. Broadcasting it is what
/// keeps a recipient of a rejected tree from waiting for a verdict addressed by
/// an informee list the submitter authored and `check_tree` refused. Every
/// settled aggregation goes out through `submit_addressed_verdict` instead.
#[allow(clippy::too_many_arguments)]
fn submit_verdict<O>(orderer: &O, cfg: &MediatorConfig, in_flight: &mut InFlight,
    settled: &mut Settled, keep: Keep, seq: u64, verdict: &Verdict, release: Option<Release>)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    tracing::info!(node = %cfg.mediator, root_hash = %verdict.root_hash,
        approve = verdict.approve, counted = verdict.counted.len(), "verdict");
    send_verdict(orderer, cfg, in_flight, settled, keep, verdict.root_hash, verdict.approve,
        vec![Envelope::broadcast(verdict_bytes(cfg, &signer_for(cfg, seq), verdict))], release, None);
}

/// Every aggregation that has settled: its verdict goes out and it stops being
/// live. Run after every arm of the loop, because a response, a sequence and the
/// clock each settle one, and a single exit is what keeps the three paths from
/// each needing their own copy of this.
fn settle_finished<O>(orderer: &O, cfg: &MediatorConfig,
    live: &mut Live, in_flight: &mut InFlight, settled: &mut Settled,
    releases: &mut Releases)
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    let finished: Vec<Hash> = live.finished();
    for root_hash in finished {
        let agg = live.remove(&root_hash).expect("just listed from this map");
        let verdict = agg.verdict().expect("only settled aggregations are listed").clone();
        let release = releases.by_root.remove(&root_hash);
        let keep = Keep { ledger_time: agg.ledger_time };
        submit_addressed_verdict(orderer, cfg, in_flight, settled, keep, agg.request_sequence(), &verdict,
            agg.recipients(), release);
    }
}

/// Issue #95: a tree declaring more views than `max_tree_views` is malformed. Its
/// detail names a count and a limit, never a party, as `check_tree`'s rule asks.
pub fn check_tree_size(tree: &InformeeTree, limits: &MediatorLimits) -> Result<(), ViewRejection> {
    if tree.views.len() > limits.max_tree_views {
        return Err(ViewRejection::new(ReasonCode::MalformedTree, format!(
            "the tree declares {} views and this mediator accepts at most {}",
            tree.views.len(), limits.max_tree_views)));
    }
    Ok(())
}

/// **Every aggregation the mediator is running, with the bytes of the tree that
/// started each** (issue #95). The total is kept as entries come and go, so the
/// check a new tree passes costs nothing per live entry.
#[derive(Default)]
struct Live {
    by_root: BTreeMap<Hash, (Aggregator, usize)>,
    bytes: usize,
}

impl Live {
    fn contains_key(&self, root_hash: &Hash) -> bool { self.by_root.contains_key(root_hash) }

    fn get_mut(&mut self, root_hash: &Hash) -> Option<&mut Aggregator> {
        self.by_root.get_mut(root_hash).map(|(agg, _)| agg)
    }

    fn values_mut(&mut self) -> impl Iterator<Item = &mut Aggregator> {
        self.by_root.values_mut().map(|(agg, _)| agg)
    }

    /// Whether one more tree of `bytes` fits. **A full mediator rejects, and does
    /// not drop.** The tree is already ordered, so its recipients hold a pending
    /// request and its inputs' locks, and only a verdict releases them at once.
    fn room_for(&self, bytes: usize, limits: &MediatorLimits) -> Result<(), ViewRejection> {
        if self.by_root.len() >= limits.max_live {
            return Err(ViewRejection::new(ReasonCode::MediatorOverloaded, format!(
                "this mediator already runs {} aggregations, its limit", self.by_root.len())));
        }
        if self.bytes.saturating_add(bytes) > limits.max_live_bytes {
            return Err(ViewRejection::new(ReasonCode::MediatorOverloaded, format!(
                "a tree of {bytes} bytes would take this mediator's live trees past {} bytes",
                limits.max_live_bytes)));
        }
        Ok(())
    }

    fn insert(&mut self, root_hash: Hash, agg: Aggregator, bytes: usize) {
        // The caller checked `contains_key` first, so no entry is replaced and
        // the total never counts one twice.
        let replaced = self.by_root.insert(root_hash, (agg, bytes));
        debug_assert!(replaced.is_none(), "a live root is never started twice");
        // Should that ever break, the total still counts each live entry once.
        if let Some((_, old)) = replaced { self.bytes -= old; }
        self.bytes += bytes;
    }

    fn remove(&mut self, root_hash: &Hash) -> Option<Aggregator> {
        let (agg, bytes) = self.by_root.remove(root_hash)?;
        self.bytes -= bytes;
        Some(agg)
    }

    fn finished(&self) -> Vec<Hash> {
        self.by_root.iter().filter(|(_, (a, _))| a.verdict().is_some()).map(|(h, _)| *h).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// N15's orphan deadline follows `Aggregator::on_record_time`'s rule: an item
    /// stamped at 1 000 µs with a 5 ms timeout is still held at 6 000 µs and
    /// released at 6 001 µs. The backstop is out of reach.
    #[test]
    fn an_orphan_is_released_only_past_its_record_time_deadline() {
        let mut r = Releases::default();
        r.orphan(Release { holder: 7, nullifiers: Vec::new() }, 1_000, 5, 0, u64::MAX);
        r.on_record_time(6_000);
        assert!(r.expired().is_empty(), "a record time at the deadline is still in time");
        r.on_record_time(6_001);
        let due = r.expired();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].holder, 7);
    }

    fn root(n: usize) -> Hash {
        let mut bytes = [0u8; 32];
        bytes[..8].copy_from_slice(&(n as u64).to_le_bytes());
        Hash(bytes)
    }

    fn rejected(n: u8) -> Remembered {
        Remembered::Rejected(vec![Envelope::broadcast(vec![n])])
    }

    /// **The record is capped, and the cap takes the root settled first**, whatever its
    /// window. Root 0 is kept far longer than the rest, with a ledger time well ahead, and
    /// still goes first, so a sender cannot pin its own roots past everyone else's.
    ///
    /// **A repeat neither refreshes its place nor moves its anchor.** Root 0 is settled
    /// again before the cap is reached, and the eviction below still takes it.
    #[test]
    fn the_cap_forgets_the_root_settled_first() {
        let mut settled = Settled::new("mediator", 3, usize::MAX, 10);
        settled.on_record_time(0);
        settled.insert(root(0), rejected(0), Some(1_000_000));
        settled.insert(root(1), rejected(1), None);
        settled.insert(root(0), rejected(9), None);
        settled.insert(root(2), rejected(2), None);
        assert_eq!(settled.get(&root(0)), Some(&rejected(9)), "a repeat changes what the root draws");
        assert_eq!(settled.by_root[&root(0)].anchor, 1_000_000, "a repeat moved the anchor");

        settled.insert(root(3), rejected(3), None);

        assert_eq!(settled.by_root.len(), 3);
        assert!(settled.get(&root(0)).is_none(), "the root settled first survived the cap");
        assert!(settled.get(&root(1)).is_some(), "the cap took a second root");
        assert_eq!(settled.by_anchor.len(), 3, "the evicted root's anchor is still indexed");
        assert_eq!(settled.by_arrival.len(), 3);
        assert_eq!(settled.bytes, 3, "the evicted root's bytes are still counted");
    }

    /// **The byte cap takes the root settled first too**, and counts a repeat's new batch
    /// in place of its old one. Each batch here is one byte, root 1's repeat three, and
    /// the cap five.
    #[test]
    fn the_byte_cap_forgets_the_root_settled_first() {
        let big = Remembered::Rejected(vec![Envelope::broadcast(vec![0; 3])]);
        let mut settled = Settled::new("mediator", usize::MAX, 5, 10);
        settled.on_record_time(0);
        settled.insert(root(0), rejected(0), None);
        settled.insert(root(1), rejected(1), None);
        settled.insert(root(2), rejected(2), None);
        assert_eq!(settled.bytes, 3);
        settled.insert(root(1), big.clone(), None);
        assert_eq!(settled.bytes, 5, "the cap counted a repeat's old batch");
        assert!(settled.get(&root(0)).is_some(), "at the cap nothing goes");
        settled.insert(root(3), rejected(3), None);
        assert!(settled.get(&root(0)).is_none(), "the root settled first survived the byte cap");
        assert_eq!(settled.get(&root(1)), Some(&big));
        assert_eq!(settled.bytes, 5);
    }

    /// **A root is forgotten strictly past its window**, from the later of the record time
    /// it settled at and the ledger time its tree binds, and a repeat does not stretch it.
    #[test]
    fn a_root_is_forgotten_strictly_past_its_window() {
        let mut settled = Settled::new("mediator", 10, usize::MAX, 10);
        settled.on_record_time(100);
        settled.insert(root(0), rejected(0), None);
        settled.insert(root(1), rejected(1), Some(50));
        settled.insert(root(2), rejected(2), Some(200));

        // A repeat later on draws again, and does not stretch the window it is drawn in.
        settled.on_record_time(105);
        settled.insert(root(0), rejected(9), None);
        settled.on_record_time(110);
        assert!(settled.get(&root(0)).is_some(), "at its closing record time the root is still kept");
        assert!(settled.get(&root(1)).is_some(), "an earlier ledger time shortened the window");
        settled.on_record_time(111);
        assert!(settled.get(&root(0)).is_none() && settled.get(&root(1)).is_none());
        assert!(settled.get(&root(2)).is_some(), "a later ledger time did not lengthen the window");
        settled.on_record_time(211);
        assert!(settled.by_root.is_empty() && settled.by_anchor.is_empty() && settled.by_arrival.is_empty());
        assert_eq!(settled.bytes, 0);
    }

    /// **A wider window stretches every kept root's, and a narrower one shortens none.**
    /// A confirmer judges a replay by the tolerance at the replay's sequence, so a raise
    /// must reach roots settled before it.
    #[test]
    fn a_raised_tolerance_stretches_every_kept_window() {
        let mut settled = Settled::new("mediator", 10, usize::MAX, 10);
        settled.on_record_time(100);
        settled.insert(root(0), rejected(0), None);
        settled.widen(30);
        settled.widen(5);
        settled.on_record_time(130);
        assert!(settled.get(&root(0)).is_some(), "the raise did not reach a root kept before it");
        settled.on_record_time(131);
        assert!(settled.get(&root(0)).is_none());
    }

    /// **A record time that runs backwards does not reopen a window.** The latest record
    /// time anchors a new root, so a message stamped earlier cannot start one shorter.
    #[test]
    fn a_root_settled_after_an_earlier_record_time_keeps_the_latest_anchor() {
        let mut settled = Settled::new("mediator", 10, usize::MAX, 10);
        settled.on_record_time(100);
        settled.on_record_time(50);
        settled.insert(root(0), rejected(0), None);
        assert_eq!(settled.by_root[&root(0)].anchor, 100);
    }

    /// One of the mediator's own batches names the root it settled and what a later tree
    /// for it draws: an approved root its broadcasts alone, a rejected one the whole batch.
    /// A batch that settles nothing, such as a topology transaction, names no root.
    #[test]
    fn a_batch_of_the_mediators_names_the_root_it_settled() {
        let key = altcanton_validation::testing::topology_key();
        let domain = DomainId::default_domain();
        let notice = |rejected| {
            let mut n = SettlementNotice { root_hash: root(7), rejected,
                signature: altcanton_model::Signature::unsigned() };
            sign_notice(&key, &domain, &mut n);
            Envelope::broadcast(encode_settlement_notice_bytes(&n))
        };
        let addressed = Envelope::to(vec!["p1".into()], vec![1, 2, 3]);
        let approved = vec![addressed.clone(), notice(None)];
        assert_eq!(Remembered::of_batch(&approved),
            Some((root(7), Remembered::Approved(vec![notice(None)]))));
        let rejected_batch = vec![addressed, notice(Some(ReasonCode::Conflict))];
        assert_eq!(Remembered::of_batch(&rejected_batch),
            Some((root(7), Remembered::Rejected(rejected_batch.clone()))));

        let mut verdict = Verdict { root_hash: root(8), approve: false,
            reason: Some(ViewRejection::new(ReasonCode::MalformedTree, "x")), counted: Vec::new(),
            reject_view_hash: None, signature: altcanton_model::Signature::unsigned() };
        sign_verdict(&key, &domain, &mut verdict);
        let broadcast = vec![Envelope::broadcast(encode_verdict_bytes(&verdict))];
        assert_eq!(Remembered::of_batch(&broadcast), Some((root(8), Remembered::Rejected(broadcast.clone()))));
        assert_eq!(Remembered::of_batch(&[Envelope::broadcast(vec![0xff])]), None);
        assert_eq!(Remembered::of_batch(&[]), None);
    }

    /// **A cancelled ordering task is not a panic.** A multi-thread runtime
    /// cancels every task while another worker may still be polling the
    /// mediator, so `run` can join a cancelled verdict task during shutdown.
    /// `JoinError::into_panic` panics on a cancellation, with a message about
    /// the join error rather than the verdict. The task here is aborted rather
    /// than cancelled by a shutdown, because the `JoinError` is the same and
    /// the abort is deterministic.
    #[tokio::test]
    async fn a_cancelled_ordering_task_is_not_raised_as_a_panic() {
        let mut in_flight: InFlight = JoinSet::new();
        in_flight.spawn(std::future::pending());
        in_flight.abort_all();

        let joined = in_flight.join_next().await.expect("one task was spawned");

        assert!(matches!(&joined, Err(e) if e.is_cancelled()), "{joined:?}");
        assert!(ordered(joined).is_ok());
    }
}
