//! Command deduplication: a client may resend a command it has no answer for,
//! and the participant commits it at most once.
//!
//! A change is a command id and the parties that act, as an unordered set. The
//! participant refuses a change while an earlier submission of it is in flight,
//! and for `window` after one was accepted. A rejected or failed submission frees
//! the change at once, so the client may retry it.
//!
//! **The table lives in the participant's own database** (`altcanton_view::dedup`),
//! so a restarted participant still refuses a change it accepted. A submission
//! writes its record `pending` just before it orders the request, and the apply
//! path marks that record accepted in the same transaction that commits it. What
//! is in flight in this process is held in memory as well, because a running
//! submission is not a fact a restart should keep.
//!
//! Derived from Canton, read 2026-11-30 at commit 3694e3f: `ChangeId` (user id,
//! command id and act-as set, ledger-api-core `ledger/participant/state/ChangeId.scala`),
//! `CommandDeduplicator.checkDeduplication` (participant
//! `protocol/submission/CommandDeduplicator.scala`), which refuses a change whose
//! latest *acceptance* falls inside the deduplication period, and lets a change
//! whose latest answer was a rejection through, and `CommandDeduplicationStore`
//! (participant `store/CommandDeduplicationStore.scala`), which persists that
//! table. Since issue #317's A2 (D7) a change carries its user id, as Canton's does; under
//! `--auth none` that is the empty string, so every client keeps one change space. The two
//! refusals use the gRPC codes Canton's command deduplication guide gives
//! (docs.canton.network, appdev/deep-dives/command-deduplication, read
//! 2026-11-30): `ALREADY_EXISTS` for a duplicate, `ABORTED` for a submission
//! already in flight.

use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use altcanton_model::DomainId;
use altcanton_store::SurrealStore;
use altcanton_validation::Hash;
use altcanton_view::dedup::{self as table, Recorded};
use tonic::Status;

/// How long an accepted change is remembered: alt-canton's own default. Canton
/// leaves its maximum deduplication duration to the participant's configuration.
pub const DEFAULT_WINDOW: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// A command id no other request has used: for a client whose every call is a
/// new change, such as a demo step, a test or the wallet's `submit`.
pub fn fresh_command_id() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the operating system's RNG is available");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One change: the user that submits it, its command id and the parties it acts as
/// (Canton's `ChangeId`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChangeId {
    /// The empty string under `--auth none`.
    pub user_id: String,
    pub command_id: String,
    pub act_as: BTreeSet<String>,
}

impl ChangeId {
    pub fn new(user_id: &str, command_id: &str, act_as: &[String]) -> Self {
        Self { user_id: user_id.to_string(), command_id: command_id.to_string(),
            act_as: act_as.iter().cloned().collect() }
    }

    fn parties(&self) -> Vec<String> { self.act_as.iter().cloned().collect() }
}

use table::now_micros;

/// How often a lookup also deletes the expired records, which it ignores anyway.
const PRUNE_EVERY: Duration = Duration::from_secs(60);

fn unavailable(e: altcanton_validation::StoreError) -> Status {
    Status::unavailable(format!("the command deduplication table: {e}"))
}

/// The participant's deduplication table: the store's records, and the changes
/// this process has in flight.
#[derive(Clone)]
pub struct Dedup {
    window: Duration,
    store: SurrealStore,
    in_flight: Arc<Mutex<HashSet<ChangeId>>>,
    /// When the expired records were last deleted.
    pruned: Arc<Mutex<Option<Instant>>>,
}

impl Dedup {
    pub fn new(window: Duration, store: SurrealStore) -> Self {
        Self { window, store, in_flight: Default::default(), pruned: Default::default() }
    }

    /// Refuses `change` if it is in flight here, or the store holds a record of
    /// it inside the window. Changes nothing but the store's expired records.
    pub async fn check(&self, change: &ChangeId) -> Result<(), Status> {
        if self.in_flight.lock().expect("not poisoned").contains(change) {
            return Err(in_flight(change));
        }
        self.stored_refusal(change).await
    }

    /// Refuses `change` as [`Dedup::check`] does, or marks it in flight until
    /// the returned guard ends. `sequenced` is where the submission records the
    /// sequence its request was given: a guard dropped without an answer, by an
    /// error or by a client that hung up, frees the change if the request never
    /// reached the orderer or the orderer refused it outright, and otherwise
    /// keeps it refused, since the request may commit.
    pub async fn begin<'a>(&self, change: &ChangeId, sequenced: &'a Mutex<Option<u64>>)
        -> Result<Pending<'a>, Status>
    {
        if !self.in_flight.lock().expect("not poisoned").insert(change.clone()) {
            return Err(in_flight(change));
        }
        // From here the guard owns the in-flight mark, so a client that hangs up
        // during the read below still releases it.
        let pending = Pending { dedup: self.clone(), change: change.clone(), sequenced,
            recorded: false, ordering: false, done: false };
        self.stored_refusal(change).await?;
        Ok(pending)
    }

    async fn stored_refusal(&self, change: &ChangeId) -> Result<(), Status> {
        let window = i64::try_from(self.window.as_micros()).unwrap_or(i64::MAX);
        let cutoff = now_micros().saturating_sub(window);
        let recorded = table::lookup(&self.store, &change.user_id, &change.command_id, &change.parties(), cutoff)
            .await.map_err(unavailable)?;
        self.prune(cutoff).await;
        match recorded {
            None => Ok(()),
            Some(r) => Err(duplicate(change, &r)),
        }
    }

    /// Deletes the expired records, at most once per [`PRUNE_EVERY`]. A failure,
    /// such as a conflict with another node's prune, is logged and refuses nothing.
    async fn prune(&self, cutoff: i64) {
        {
            let mut last = self.pruned.lock().expect("not poisoned");
            if last.is_some_and(|t| t.elapsed() < PRUNE_EVERY) { return; }
            *last = Some(Instant::now());
        }
        if let Err(e) = table::prune(&self.store, cutoff).await {
            tracing::debug!(error = %e, "could not delete expired deduplication records");
        }
    }

    fn release(&self, change: &ChangeId) {
        self.in_flight.lock().unwrap_or_else(|e| e.into_inner()).remove(change);
    }
}

/// A change in flight. [`Pending::accepted`] and [`Pending::rejected`] record a
/// definite answer; dropping it without one records what `sequenced` says.
#[must_use = "dropping it at once frees the change, or keeps it refused if sequenced"]
pub struct Pending<'a> {
    dedup: Dedup,
    change: ChangeId,
    sequenced: &'a Mutex<Option<u64>>,
    /// Whether this submission wrote the change's `pending` record.
    recorded: bool,
    /// Whether the request was handed to the orderer, and may have been ordered
    /// even if no sequence came back.
    ordering: bool,
    done: bool,
}

impl Pending<'_> {
    /// Writes the change `pending` in the store, just before its request is
    /// ordered, under the root hash the apply path will find it by. With the
    /// request's `max_record_time`, a record no answer ever reaches is settled
    /// once the domain passes it unsequenced (the ledger time design, T4b).
    pub async fn record(&mut self, domain: &DomainId, root_hash: &Hash, max_record_time: Option<i64>)
        -> Result<(), Status>
    {
        table::record_pending(&self.dedup.store, &self.change.user_id, &self.change.command_id, &self.change.parties(),
            domain.as_str(), &root_hash.0, max_record_time, now_micros()).await.map_err(unavailable)?;
        self.recorded = true;
        Ok(())
    }

    /// The request is about to be handed to the orderer. From here a guard
    /// dropped without an answer keeps the change refused, even with no
    /// sequence: an order call that timed out may still have landed.
    pub fn ordering(&mut self) {
        self.ordering = true;
    }

    /// The orderer refused the request outright, so nothing was ordered.
    pub fn not_ordered(&mut self) {
        self.ordering = false;
    }

    /// The orderer refused the request outright, and the change is freed now, before the
    /// client hears of the refusal, so a retry straight after it is not refused as in
    /// flight. Dropping the guard afterwards does nothing more.
    pub async fn refused(&mut self) {
        self.ordering = false;
        if self.done { return; }
        if self.recorded
            && let Err(e) = table::record_rejected(&self.dedup.store, &self.change.user_id, &self.change.command_id,
                &self.change.parties()).await
        {
            tracing::warn!(command_id = %self.change.command_id, error = %e,
                "could not free a refused command");
        }
        self.dedup.release(&self.change);
        self.done = true;
    }

    /// The request was accepted, its transaction applied at `offset`. The apply
    /// path has already recorded that; this covers a node that applied nothing.
    pub async fn accepted(mut self, offset: u64) {
        if let Err(e) = table::record_accepted(&self.dedup.store, &self.change.user_id, &self.change.command_id,
            &self.change.parties(), offset, now_micros()).await
        {
            tracing::warn!(command_id = %self.change.command_id, error = %e,
                "could not record an accepted command");
        }
        self.dedup.release(&self.change);
        self.done = true;
    }

    /// The request was answered, and the answer does not say whether it
    /// committed: a node addressed no verdict skips it. It stays refused.
    pub async fn unknown(mut self, sequence: u64) {
        if let Err(e) = table::record_unknown(&self.dedup.store, &self.change.user_id, &self.change.command_id,
            &self.change.parties(), Some(sequence)).await
        {
            tracing::warn!(command_id = %self.change.command_id, error = %e,
                "could not record a command with an unknown outcome; it stays refused as pending");
        }
        self.dedup.release(&self.change);
        self.done = true;
    }

    /// The request was rejected: the client may retry the change at once. A
    /// record that cannot be deleted stays, and reads as unknown.
    pub async fn rejected(mut self) {
        if let Err(e) = table::record_rejected(&self.dedup.store, &self.change.user_id, &self.change.command_id,
            &self.change.parties()).await
        {
            tracing::warn!(command_id = %self.change.command_id, error = %e,
                "could not free a rejected command");
        }
        self.dedup.release(&self.change);
        self.done = true;
    }
}

/// **Each answer sets `done` only after its write and the release.** A client that hangs up
/// drops the handler's future mid-await, and with `done` set first `Drop` would return at once
/// and leave the change in flight until the process restarts (found by independent review).
/// Dropped mid-answer, the guard falls back to what `ordering` and the sequence say, which
/// for every answer is a cautious one.
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if self.done { return; }
        if !self.recorded {
            // Nothing written and nothing ordered: the change is free.
            self.dedup.release(&self.change);
            return;
        }
        let sequence = *self.sequenced.lock().unwrap_or_else(|e| e.into_inner());
        // Ordered, or possibly ordered: refused. Never handed over, or refused
        // outright by the orderer: free.
        let maybe_ordered = self.ordering || sequence.is_some();
        let dedup = self.dedup.clone();
        let change = self.change.clone();
        // The change stays in flight here until its record says what happened,
        // so a resend in between reads `ABORTED`, never a stale answer.
        let finish = async move {
            let parties = change.parties();
            let written = if maybe_ordered {
                table::record_unknown(&dedup.store, &change.user_id, &change.command_id, &parties, sequence).await
            } else {
                table::record_rejected(&dedup.store, &change.user_id, &change.command_id, &parties).await
            };
            if let Err(e) = written {
                tracing::warn!(command_id = %change.command_id, error = %e,
                    "could not record an unanswered command; it stays refused as unknown");
            }
            dedup.release(&change);
        };
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => { rt.spawn(finish); }
            // No runtime to write with: the `pending` record stays, and reads
            // as unknown, which is the cautious answer.
            Err(_) => self.dedup.release(&self.change),
        }
    }
}

fn in_flight(change: &ChangeId) -> Status {
    Status::aborted(format!(
        "command {} is already in flight: wait for its answer", change.command_id))
}

fn duplicate(change: &ChangeId, recorded: &Recorded) -> Status {
    let id = &change.command_id;
    Status::already_exists(match recorded {
        Recorded::Accepted { domain, offset } => format!(
            "duplicate command: command {id} was accepted, and committed at offset {offset} on domain {domain}"),
        Recorded::Unknown { sequence } => format!(
            "duplicate command: command {id} was sequenced{} and its outcome is unknown, \
             so it may have committed", sequence.map(|s| format!(" at {s}")).unwrap_or_default()),
        Recorded::Pending => format!(
            "duplicate command: an earlier submission of command {id} ended without an answer, \
             so it may have committed"),
    })
}
