//! Command deduplication: a client may resend a command it has no answer for,
//! and the participant commits it at most once.
//!
//! A change is a command id and the parties that act, as an unordered set. The
//! participant refuses a change while an earlier submission of it is in flight,
//! and for `window` after one was accepted. A rejected or failed submission frees
//! the change at once, so the client may retry it.
//!
//! Derived from Canton, read 2026-11-30 at commit 3694e3f: `ChangeId` (user id,
//! command id and act-as set, ledger-api-core `ledger/participant/state/ChangeId.scala`),
//! and `CommandDeduplicator.checkDeduplication` (participant
//! `protocol/submission/CommandDeduplicator.scala`), which refuses a change whose
//! latest *acceptance* falls inside the deduplication period, and lets a change
//! whose latest answer was a rejection through. alt-canton has no users, so a
//! change carries no user id. Canton persists the table in its store; this one
//! lives in memory, so a participant restart forgets it. The two refusals use
//! the gRPC codes Canton's command deduplication guide gives (docs.canton.network,
//! appdev/deep-dives/command-deduplication, read 2026-11-30): `ALREADY_EXISTS`
//! for a duplicate, `ABORTED` for a submission already in flight.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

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

/// One change: a client's command id and the parties it acts as.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChangeId {
    pub command_id: String,
    pub act_as: BTreeSet<String>,
}

impl ChangeId {
    pub fn new(command_id: &str, act_as: &[String]) -> Self {
        Self { command_id: command_id.to_string(), act_as: act_as.iter().cloned().collect() }
    }
}

#[derive(Clone, Copy, Debug)]
enum State {
    /// A submission of this change is being interpreted, ordered or awaited.
    InFlight,
    /// A submission of this change was sequenced, and its outcome never
    /// arrived. It may have committed, so a resend is refused like an accepted
    /// one until the window passes.
    Unknown { since: Instant, sequence: Option<u64> },
    /// A submission of this change was accepted at `sequence`.
    Accepted { at: Instant, sequence: u64 },
}

/// How one submission of a change ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    /// The request was accepted, applied whole or in part, at this sequence.
    Accepted(u64),
    /// The request may have been sequenced, and no answer arrived.
    Unknown(Option<u64>),
    /// The request was rejected, or failed before it was sequenced.
    Free,
}

/// A change in flight. [`Pending::accepted`] and [`Pending::rejected`] record a
/// definite answer; dropping it without one records what `sequenced` says.
#[must_use = "dropping it at once frees the change, or keeps it refused if sequenced"]
pub struct Pending<'a> {
    dedup: &'a Dedup,
    change: ChangeId,
    sequenced: &'a std::sync::Mutex<Option<u64>>,
    done: bool,
}

impl Pending<'_> {
    /// The request was accepted at `sequence`: refuse the change for the window.
    pub fn accepted(mut self, sequence: u64) {
        self.done = true;
        self.dedup.finish_at(&self.change, Ending::Accepted(sequence), Instant::now());
    }

    /// The request was rejected: the client may retry the change at once.
    pub fn rejected(mut self) {
        self.done = true;
        self.dedup.finish_at(&self.change, Ending::Free, Instant::now());
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if self.done { return; }
        let ending = match *self.sequenced.lock().unwrap_or_else(|e| e.into_inner()) {
            Some(sequence) => Ending::Unknown(Some(sequence)),
            None => Ending::Free,
        };
        self.dedup.finish_at(&self.change, ending, Instant::now());
    }
}

/// The participant's deduplication table.
#[derive(Debug)]
pub struct Dedup {
    window: Duration,
    changes: std::sync::Mutex<HashMap<ChangeId, State>>,
}

impl Default for Dedup {
    fn default() -> Self { Self::new(DEFAULT_WINDOW) }
}

impl Dedup {
    pub fn new(window: Duration) -> Self {
        Self { window, changes: Default::default() }
    }

    /// Refuses `change` if it is in flight or was accepted inside the window.
    /// Changes nothing.
    pub fn check(&self, change: &ChangeId) -> Result<(), Status> {
        let mut changes = self.changes.lock().expect("not poisoned: nothing panics holding it");
        self.prune(&mut changes, Instant::now());
        refusal(change, changes.get(change))
    }

    /// Refuses `change` as [`Dedup::check`] does, or marks it in flight until
    /// the returned guard ends. `sequenced` is where the submission records the
    /// sequence its request was given: a guard dropped without an answer, by an
    /// error or by a client that hung up, frees the change if nothing was
    /// sequenced, and otherwise keeps it refused, since the request may commit.
    pub fn begin<'a>(&'a self, change: &ChangeId, sequenced: &'a std::sync::Mutex<Option<u64>>)
        -> Result<Pending<'a>, Status>
    {
        let mut changes = self.changes.lock().expect("not poisoned: nothing panics holding it");
        self.prune(&mut changes, Instant::now());
        refusal(change, changes.get(change))?;
        changes.insert(change.clone(), State::InFlight);
        Ok(Pending { dedup: self, change: change.clone(), sequenced, done: false })
    }


    fn finish_at(&self, change: &ChangeId, ending: Ending, now: Instant) {
        let mut changes = self.changes.lock().expect("not poisoned: nothing panics holding it");
        match ending {
            Ending::Accepted(sequence) => { changes.insert(change.clone(), State::Accepted { at: now, sequence }); }
            Ending::Unknown(sequence) => { changes.insert(change.clone(), State::Unknown { since: now, sequence }); }
            Ending::Free => { changes.remove(change); }
        }
    }

    /// Forgets every accepted or unknown change older than the window. An
    /// in-flight change has a submission still running, so it stays.
    fn prune(&self, changes: &mut HashMap<ChangeId, State>, now: Instant) {
        changes.retain(|_, state| match *state {
            State::InFlight => true,
            State::Unknown { since: at, .. } | State::Accepted { at, .. } =>
                now.saturating_duration_since(at) < self.window,
        });
    }
}

fn refusal(change: &ChangeId, state: Option<&State>) -> Result<(), Status> {
    match state {
        None => Ok(()),
        Some(State::InFlight) => Err(Status::aborted(format!(
            "command {} is already in flight: wait for its answer", change.command_id))),
        Some(State::Accepted { sequence, .. }) => Err(Status::already_exists(format!(
            "duplicate command: command {} was accepted at sequence {sequence}", change.command_id))),
        Some(State::Unknown { sequence, .. }) => Err(Status::already_exists(format!(
            "duplicate command: command {} was sequenced{} and its outcome is unknown, \
             so it may have committed", change.command_id,
            sequence.map(|s| format!(" at {s}")).unwrap_or_default()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tonic::Code;

    fn change(id: &str, act_as: &[&str]) -> ChangeId {
        ChangeId::new(id, &act_as.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn an_accepted_change_is_refused_until_the_window_passes() {
        let d = Dedup::new(Duration::from_secs(60));
        let c = change("c1", &["alice"]);
        let seq = Mutex::new(None);
        d.begin(&c, &seq).unwrap().accepted(4);
        assert_eq!(d.begin(&c, &seq).err().unwrap().code(), Code::AlreadyExists);
        assert_eq!(d.check(&c).unwrap_err().code(), Code::AlreadyExists);
        // Just inside the window, still refused; at the window, forgotten.
        let t0 = match d.changes.lock().unwrap()[&c] { State::Accepted { at, .. } => at, s => panic!("{s:?}") };
        let mut changes = d.changes.lock().unwrap();
        d.prune(&mut changes, t0 + Duration::from_secs(59));
        assert!(changes.contains_key(&c));
        d.prune(&mut changes, t0 + Duration::from_secs(60));
        assert!(!changes.contains_key(&c));
    }

    #[test]
    fn an_in_flight_change_is_refused_and_survives_pruning() {
        let d = Dedup::new(Duration::ZERO);
        let c = change("c1", &["alice"]);
        let seq = Mutex::new(None);
        let _held = d.begin(&c, &seq).unwrap();
        assert_eq!(d.begin(&c, &seq).err().unwrap().code(), Code::Aborted);
    }

    #[test]
    fn a_rejected_change_may_be_retried() {
        let d = Dedup::default();
        let c = change("c1", &["alice"]);
        let seq = Mutex::new(Some(3));
        d.begin(&c, &seq).unwrap().rejected();
        d.begin(&c, &seq).unwrap().rejected();
    }

    #[test]
    fn a_dropped_submission_frees_the_change_only_if_nothing_was_sequenced() {
        let d = Dedup::default();
        let c = change("c1", &["alice"]);
        let unsequenced = Mutex::new(None);
        drop(d.begin(&c, &unsequenced).unwrap());
        d.check(&c).unwrap();
        let sequenced = Mutex::new(Some(7));
        drop(d.begin(&c, &sequenced).unwrap());
        let e = d.check(&c).unwrap_err();
        assert_eq!(e.code(), Code::AlreadyExists);
        assert!(e.message().contains("at 7 and its outcome is unknown"), "{}", e.message());
    }

    #[test]
    fn a_change_is_its_command_id_and_its_set_of_parties() {
        let d = Dedup::default();
        let seq = Mutex::new(None);
        d.begin(&change("c1", &["alice", "bob"]), &seq).unwrap().accepted(1);
        // The same set in another order is the same change.
        assert!(d.check(&change("c1", &["bob", "alice"])).is_err());
        // Another set, or another id, is another change.
        d.check(&change("c1", &["alice"])).unwrap();
        d.check(&change("c2", &["alice", "bob"])).unwrap();
    }
}
