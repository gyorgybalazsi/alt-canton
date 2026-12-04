//! §7.2's response and verdict, the messages a participant and the mediator
//! exchange about one transaction.
//!
//! They live here rather than in `altcanton-sync` because three crates read
//! them. `altcanton-proto` encodes them, and `altcanton-sync` already depends on
//! `altcanton-proto`, so defining them in the synchronizer's crate would close a
//! dependency cycle. `altcanton-view` and `altcanton-participant` need them too,
//! and neither may depend on the synchronizer.
//!
//! The mediator's own machinery — the aggregation, its deadlines and the entries
//! it ignores — stays in `altcanton-sync::mediator`, because only the mediator
//! runs it.

use crate::hash::Hash;
use crate::reason::{ReasonCode, ViewRejection};
use crate::signature::Signature;
use altcanton_model::PartyId;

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
    /// Piece 5-2: the sender's member key over `signature::response_hash`.
    /// The mediator ignores a response whose signature does not verify.
    pub signature: Signature,
}

/// One answer the aggregation used. A participant recomputes §10's rule over
/// these and compares the answer against the verdict it received, which is what
/// §18's second accept claims the field buys.
///
/// **Piece 6, H10: it names the host that gave the vote.** A party with several
/// confirming hosts settles at its threshold, so the audit needs to see `t`
/// approves from distinct hosts, and an outvoted host's dissent beside them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CountedResponse {
    pub view_hash: Hash,
    pub party: PartyId,
    pub participant: String,
    pub approve: bool,
}

/// §7.1's settlement notice: this root settled, and whether it approved.
///
/// **It carries no detail and no counted list.** A recipient of this and
/// nothing else was addressed no verdict, so it writes nothing; the fields are
/// what let it answer its own client rather than hang. `rejected` holds §7.2's
/// closed code, which names no party.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SettlementNotice {
    pub root_hash: Hash,
    /// `None` when the transaction approved.
    pub rejected: Option<ReasonCode>,
    /// Piece 5-2: the domain's topology key over `signature::notice_hash`
    /// (K11).
    pub signature: Signature,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Verdict {
    pub root_hash: Hash,
    pub approve: bool,
    pub reason: Option<ViewRejection>,
    pub counted: Vec<CountedResponse>,
    /// The view whose rejecting answer settled this verdict. `None` on an
    /// approve, and `None` for a rejection the mediator authored itself — a
    /// deadline, or a tree that failed §10's shape checks. §7.1's per-recipient
    /// narrowing gates the reason's detail on it: a recipient that did not
    /// receive this view reads the reason code with an empty detail.
    pub reject_view_hash: Option<Hash>,
    /// Piece 5-2: the domain's topology key over `signature::verdict_hash`
    /// (K11). A participant applies no verdict whose signature fails.
    pub signature: Signature,
}
