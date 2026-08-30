//! §10's mediator. It runs inside the synchronizer binary as a second service,
//! and nothing wires it into one yet — branch three does that.
//!
//! It reads hashes and the informee data, and never view content. §4's fourth
//! rule is what that preserves, and the informee data was always its input.

use altcanton_model::{PartyId, Topology};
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

/// One participant's answer about one view. §7.2 batches a participant's
/// answers, so a response carries one of these per view it judged.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ViewResponse {
    pub view_hash: Hash,
    pub parties: Vec<PartyId>,
    pub approve: bool,
    pub reason: Option<ViewRejection>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ConfirmationResponse {
    pub sender: String,
    pub root_hash: Hash,
    pub views: Vec<ViewResponse>,
}

/// One answer the aggregation used. A participant recomputes §10's rule over
/// these and compares the answer against the verdict it received, which is what
/// §18's second accept claims the field buys.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CountedResponse {
    pub view_hash: Hash,
    pub party: PartyId,
    pub approve: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Verdict {
    pub root_hash: Hash,
    pub approve: bool,
    pub reason: Option<ViewRejection>,
    pub counted: Vec<CountedResponse>,
}

/// Why a response entry, or part of one, changed nothing. §10 names three, and a
/// response for another transaction is the fourth a real inbox produces.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Ignored {
    WrongRoot { sender: String, root_hash: Hash },
    UnknownView { sender: String, view_hash: Hash },
    /// At least one of an entry's parties was not counted: one this view gives
    /// no confirming role, or one topology says this sender does not host. The
    /// entry's other parties may still have counted.
    NotHosted { sender: String, view_hash: Hash },
    Duplicate { sender: String, view_hash: Hash, party: PartyId },
}

/// §10's aggregation for one transaction.
///
/// **The expected set is built at the request's own sequence, and never a later
/// one.** A mediator that read topology as of the response would let a submitter
/// move the expected set by waiting.
pub struct Aggregator {
    node: String,
    root_hash: Hash,
    seq: u64,
    deadline_seq: u64,
    deadline_at: u64,
    /// Per view, the confirming parties named in the tree. Fixed at `start`,
    /// and never shrunk: it is the permission check a sender's entries pass
    /// through, and a party that already answered still legitimately owns its
    /// view, which `awaited` (below) no longer does once it counts them.
    confirming: BTreeMap<Hash, BTreeSet<PartyId>>,
    /// Per view, the confirming parties not yet counted. Shrinks as responses
    /// are counted; empty across every view is what settles an approval.
    awaited: BTreeMap<Hash, BTreeSet<PartyId>>,
    answered: BTreeSet<(Hash, PartyId)>,
    counted: Vec<CountedResponse>,
    verdict: Option<Verdict>,
}

impl Aggregator {
    /// `now` and `seq` come from the caller. `offset` is §13's deadline in
    /// sequences and `backstop` is its wall-clock milliseconds.
    ///
    /// The caller runs `check_tree` first. A malformed tree never reaches an
    /// aggregation, because §10 rejects it before any participant spends
    /// interpretation work on it.
    ///
    /// # Preconditions
    /// `check_tree(tree)` must already have returned `Ok`. Nothing here
    /// enforces that: a tree with no views builds an `awaited` map that is
    /// empty rather than merely satisfied, and while `on_response`'s own
    /// end-of-loop check refuses to read that as a settled approve, skipping
    /// `check_tree` still means every other shape guard it runs — parent
    /// commitments, root membership, answerability — never ran either.
    pub fn start(node: impl Into<String>, tree: &InformeeTree, seq: u64, offset: u64,
        now: u64, backstop: u64) -> Aggregator
    {
        let mut confirming = BTreeMap::new();
        for v in &tree.views {
            let parties: BTreeSet<PartyId> = v.informees.iter()
                .filter(|i| i.role == Role::Confirming).map(|i| i.party.clone()).collect();
            confirming.insert(v.view_hash, parties);
        }
        let awaited = confirming.clone();
        Aggregator {
            node: node.into(),
            root_hash: tree.root_hash,
            seq,
            deadline_seq: seq.saturating_add(offset),
            deadline_at: now.saturating_add(backstop),
            confirming,
            awaited,
            answered: BTreeSet::new(),
            counted: Vec::new(),
            verdict: None,
        }
    }

    /// The sequence this request was assigned. §10 reads topology as of this
    /// one, and `hosts` takes it on every call.
    pub fn request_sequence(&self) -> u64 { self.seq }

    pub fn verdict(&self) -> Option<&Verdict> { self.verdict.as_ref() }

    /// One participant's batch. Returns what it ignored, and writes a warning
    /// event for each. **The rule applies per entry, not per batch**: one bad
    /// entry must not discard the good ones beside it.
    pub fn on_response(&mut self, r: &ConfirmationResponse, topo: &Topology) -> Vec<Ignored> {
        let mut ignored = Vec::new();
        if self.verdict.is_some() { return ignored; }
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
            // `mine` narrows those to the ones topology says this sender hosts,
            // which is the set it legitimately answers for.
            let eligible: Vec<&PartyId> =
                entry.parties.iter().filter(|p| confirming.contains(p)).collect();
            let mine: Vec<PartyId> = eligible.iter()
                .filter(|p| topo.hosts(p, self.seq) == Some(r.sender.as_str()))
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
                if !self.answered.insert((entry.view_hash, p.clone())) {
                    let i = Ignored::Duplicate {
                        sender: r.sender.clone(), view_hash: entry.view_hash, party: p };
                    self.warn(&i);
                    ignored.push(i);
                    continue;
                }
                fresh.push(p);
            }
            if fresh.is_empty() { continue; }
            for p in &fresh {
                self.counted.push(CountedResponse {
                    view_hash: entry.view_hash, party: p.clone(), approve: entry.approve });
            }
            if !entry.approve {
                // One rejection settles the verdict. The mediator stops waiting,
                // which releases every participant's locks sooner. The
                // rejecting entry is already in `self.counted` (pushed above,
                // before this check), but any entry after it in this same
                // batch is not: the aggregation never used it, and `counted`
                // names what was used. A batch of [reject v1, approve v0] is
                // therefore counted as v1 alone. §11's verdict audit — that a
                // participant's own answers are among the counted ones and
                // unchanged — must expect a participant's later entries in a
                // rejected batch to be legitimately absent, not treat their
                // absence as a dropped or altered response.
                self.settle(false, entry.reason.clone());
                return ignored;
            }
            if let Some(set) = self.awaited.get_mut(&entry.view_hash) {
                for p in &fresh { set.remove(p); }
            }
        }
        // An empty map satisfies `all` vacuously, so an aggregator that never
        // awaited anything (a tree with no views, which `check_tree` should
        // have already rejected) must not settle an approve here too.
        if !self.awaited.is_empty() && self.awaited.values().all(|s| s.is_empty()) {
            self.settle(true, None);
        }
        ignored
    }

    /// §13's deadline in sequences. Deterministic, and a test drives it exactly.
    pub fn on_sequence(&mut self, seq: u64) {
        if self.verdict.is_none() && seq >= self.deadline_seq {
            self.settle(false, Some(ViewRejection::new(ReasonCode::Timeout,
                format!("no verdict by sequence {}", self.deadline_seq))));
        }
    }

    /// §13's wall-clock backstop. A sequence deadline never fires on a network
    /// with no further traffic, so the timer exists for that case alone.
    pub fn on_clock(&mut self, now: u64) {
        if self.verdict.is_none() && now >= self.deadline_at {
            self.settle(false, Some(ViewRejection::new(ReasonCode::Timeout,
                format!("no verdict by time {}", self.deadline_at))));
        }
    }

    fn settle(&mut self, approve: bool, reason: Option<ViewRejection>) {
        self.verdict = Some(Verdict {
            root_hash: self.root_hash, approve, reason, counted: self.counted.clone() });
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
        }
    }
}
