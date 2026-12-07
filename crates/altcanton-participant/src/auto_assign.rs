//! Issue #245's automatic assignment: a contract left in transit is assigned by
//! every participant that hosts one of its stakeholders on the target, after a
//! randomized delay, as Canton's `AutomaticAssignment` does
//! (`participant/protocol/reassignment/AutomaticAssignment.scala`, read at
//! `3694e3f` on 2026-12-05). `docs/design/245-assign-only-reassignment.md`, §5,
//! holds the rules.
//!
//! **Two things feed it.** The apply loop hands over every unassignment it
//! applies whose target this node orders on ([`Feed::Unassigned`]), and, once it
//! has rebuilt its topologies at start, asks it to read every contract the store
//! holds in transit ([`Feed::Started`], Canton's `completeAssignment`). Either
//! way the contract is queued once per counter: one handed over twice is
//! scheduled once.
//!
//! **When it fires**: at the unassignment verdict's record time plus a delay
//! drawn uniformly from `[d, 2d)`, on the local clock; a time already past fires
//! at once. The delay leaves the initiator's own attempts the first chance,
//! which is Canton's stated reason, and the randomization spreads the
//! participants that would otherwise all assign at once.
//!
//! **What it does then** ([`fire`]): re-read the store and stop unless the
//! contract is still in transit at that counter; order one assignment; on
//! anything but `Applied`, re-read first, so a lost race ends quietly; then
//! retry with backoff only on `unassignment_unknown`, `timeout`,
//! `mediator_overloaded`, an order
//! refused as a conflict, or a failed wait, and give up with one WARN on
//! anything else.

use crate::submission::{HalfError, SubmissionService, Transit};
use altcanton_chain::{OrderError, Orderer};
use altcanton_model::{ContractId, DomainId, PartyId};
use altcanton_validation::{ReasonCode, ViewRejection};
use altcanton_view::ApplyOutcome;
use std::collections::BTreeSet;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// `d`, as Canton's `automaticAssignmentDelay` default.
pub const DEFAULT_DELAY: Duration = Duration::from_secs(60);

/// The start-up read's page, as Canton's `completeAssignment` pages.
pub const PAGE: usize = 1000;

/// How many assignments may be in flight at once. Each holds an outcome
/// receiver open, as a router move does.
const PARALLEL: usize = 16;

/// One contract in transit, as the assigner keys it: a contract is queued once
/// per counter, so a later move of the same contract is a new entry.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub contract_id: ContractId,
    pub counter: u64,
    pub target: DomainId,
}

/// What the assigner is handed.
#[derive(Debug)]
pub enum Feed {
    /// The apply loop applied this unassignment. `record_time` is its verdict's,
    /// in microseconds, and the delay's base.
    Unassigned { key: Key, stakeholders: Vec<PartyId>, record_time: Option<i64> },
    /// The apply loop has rebuilt its topologies: read what the store holds in
    /// transit.
    Started,
}

/// How the assigner waits and retries. [`Policy::new`] is Canton's: backoff
/// from 1 s doubling to 10 s, at most five retries.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub delay: Duration,
    pub backoff_start: Duration,
    pub backoff_max: Duration,
    pub retries: u32,
}

impl Policy {
    pub fn new(delay: Duration) -> Policy {
        Policy { delay, backoff_start: Duration::from_secs(1), backoff_max: Duration::from_secs(10), retries: 5 }
    }
}

/// One assignment attempt's result, as [`fire`] judges it.
#[derive(Debug)]
pub enum Attempt {
    Applied,
    /// The store already held the contract on the target when the attempt was built.
    Arrived,
    Rejected(ViewRejection),
    /// The orderer refused the order as a conflict (piece 4, N4): another
    /// request on the contract is in flight.
    Conflict(String),
    /// Ordered, and this node's outcome never arrived.
    WaitFailed(String),
    /// Refused before ordering, or by the orderer for any other reason.
    Refused(String),
}

impl Attempt {
    /// Whether a retry can change the answer (§5, step 3). Canton retries a
    /// mediator timeout and a submission already in flight; an abstain for an
    /// unassignment not yet applied clears as the other domain catches up. A
    /// mediator that was full (issue #95) may have room by the next attempt.
    pub fn retryable(&self) -> bool {
        match self {
            Attempt::Rejected(r) => matches!(r.code, ReasonCode::UnassignmentUnknown | ReasonCode::Timeout
                | ReasonCode::MediatorOverloaded),
            Attempt::Conflict(_) | Attempt::WaitFailed(_) => true,
            Attempt::Applied | Attempt::Arrived | Attempt::Refused(_) => false,
        }
    }

    fn reason(&self) -> String {
        match self {
            Attempt::Applied => "applied".into(),
            Attempt::Arrived => "arrived".into(),
            Attempt::Rejected(r) => format!("rejected under {}: {}", r.code, r.detail),
            Attempt::Conflict(m) => format!("order refused as a conflict: {m}"),
            Attempt::WaitFailed(m) => format!("no outcome: {m}"),
            Attempt::Refused(m) => format!("refused: {m}"),
        }
    }
}

/// Where a queued contract stands now, against its key.
#[derive(Debug, PartialEq, Eq)]
pub enum Standing {
    /// Still in transit to the key's target at the key's counter.
    InTransit,
    /// Active on the key's target at the key's counter.
    Arrived,
    /// Anything else: moved on, archived, or no longer held.
    Gone,
}

/// How [`fire`] ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Fired {
    Applied,
    AlreadyDone,
    Gone,
    GaveUp,
}

/// What the assigner needs of a participant. [`SubmissionService`] is the one
/// implementation outside tests; a trait so the queue and the retry rules have
/// tests of their own.
pub trait Assigner: Send + Sync + 'static {
    fn node(&self) -> &str;
    /// Whether this node orders on `key.target` and may submit there for one of
    /// `stakeholders` (A9).
    fn may_assign(&self, key: &Key, stakeholders: &[PartyId]) -> bool;
    fn standing(&self, key: &Key) -> impl Future<Output = Result<Standing, String>> + Send;
    /// Order one assignment of the contract, with a fresh seed.
    fn attempt(&self, key: &Key) -> impl Future<Output = Attempt> + Send;
    /// One page of the contracts the store holds in transit, after `after`,
    /// each with its stakeholders and the delay's base, and where the next
    /// page starts (`None` after the last).
    fn in_transit(&self, after: Option<&ContractId>, limit: usize)
        -> impl Future<Output = Result<Page, String>> + Send;
}

/// One page of [`Assigner::in_transit`].
#[derive(Debug, Default)]
pub struct Page {
    pub found: Vec<(Key, Vec<PartyId>, Option<i64>)>,
    pub next: Option<ContractId>,
}

/// When a contract whose unassignment's verdict was stamped `base` fires, in
/// microseconds: `base + d + (draw mod d)`, so in `[base + d, base + 2d)`. A
/// `base` of `None` fires at once (a record written before issue #245).
pub fn fire_at(base: Option<i64>, delay: Duration, draw: u64) -> Option<i64> {
    let base = base?;
    let d = i64::try_from(delay.as_micros()).unwrap_or(i64::MAX);
    let spread = if d == 0 { 0 } else { (draw % d as u64) as i64 };
    Some(base.saturating_add(d).saturating_add(spread))
}

fn now_micros() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as i64).unwrap_or(0)
}

fn draw() -> u64 {
    let mut b = [0u8; 8];
    // A failed draw only loses the spread, never the lower bound.
    let _ = getrandom::fill(&mut b);
    u64::from_le_bytes(b)
}

/// Assign `key`'s contract, under `policy`'s retries (§5, "What it does when it
/// fires").
pub async fn fire<A: Assigner>(a: &A, key: &Key, policy: &Policy) -> Fired {
    let node = a.node();
    let cid = &key.contract_id.0;
    let mut backoff = policy.backoff_start;
    let mut retry = 0u32;
    loop {
        // Step 1: is it still ours to do?
        match a.standing(key).await {
            Ok(Standing::InTransit) => {}
            Ok(Standing::Arrived) => {
                tracing::info!(node, contract = %cid, target = %key.target, "automatic assignment: already done");
                return Fired::AlreadyDone;
            }
            Ok(Standing::Gone) => {
                tracing::info!(node, contract = %cid, counter = key.counter,
                    "automatic assignment: the contract is no longer in transit at this counter");
                return Fired::Gone;
            }
            Err(e) => {
                tracing::warn!(node, contract = %cid, reason = %e, "automatic assignment gave up");
                return Fired::GaveUp;
            }
        }
        let attempt = a.attempt(key).await;
        match attempt {
            Attempt::Applied => {
                tracing::info!(node, contract = %cid, target = %key.target, retry,
                    "automatic assignment applied");
                return Fired::Applied;
            }
            Attempt::Arrived => {
                tracing::info!(node, contract = %cid, target = %key.target, "automatic assignment: already done");
                return Fired::AlreadyDone;
            }
            _ => {}
        }
        // A6: after any refusal or reject, re-read first. A lost race ends here,
        // whatever the reject said.
        if let Ok(Standing::Arrived) = a.standing(key).await {
            tracing::info!(node, contract = %cid, target = %key.target, "automatic assignment: already done");
            return Fired::AlreadyDone;
        }
        if !attempt.retryable() || retry >= policy.retries {
            tracing::warn!(node, contract = %cid, target = %key.target, retries = retry,
                reason = %attempt.reason(), "automatic assignment gave up; Assign can try again");
            return Fired::GaveUp;
        }
        retry += 1;
        tracing::info!(node, contract = %cid, retry, reason = %attempt.reason(),
            "automatic assignment will retry");
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(policy.backoff_max);
    }
}

/// Start the assigner. Returns where to feed it; it stops when every sender
/// drops.
pub fn spawn<A: Assigner>(a: Arc<A>, policy: Policy) -> UnboundedSender<Feed> {
    let (tx, rx) = unbounded_channel();
    tokio::spawn(run(a, policy, rx));
    tx
}

async fn run<A: Assigner>(a: Arc<A>, policy: Policy, mut rx: UnboundedReceiver<Feed>) {
    let mut queued: BTreeSet<Key> = BTreeSet::new();
    let (done_tx, mut done_rx) = unbounded_channel::<Key>();
    let permits = Arc::new(tokio::sync::Semaphore::new(PARALLEL));
    let schedule = |queued: &mut BTreeSet<Key>, key: Key, stakeholders: &[PartyId], base: Option<i64>| {
        if !a.may_assign(&key, stakeholders) {
            tracing::debug!(node = a.node(), contract = %key.contract_id.0, target = %key.target,
                "automatic assignment: this node may submit for no stakeholder on the target");
            return;
        }
        if !queued.insert(key.clone()) {
            tracing::debug!(node = a.node(), contract = %key.contract_id.0, counter = key.counter,
                "automatic assignment already queued");
            return;
        }
        let at = fire_at(base, policy.delay, draw());
        let wait = at.map_or(0, |at| at.saturating_sub(now_micros()).max(0)) as u64;
        tracing::info!(node = a.node(), contract = %key.contract_id.0, target = %key.target,
            counter = key.counter, in_ms = wait / 1000, "automatic assignment scheduled");
        let (a, done, permits) = (a.clone(), done_tx.clone(), permits.clone());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_micros(wait)).await;
            let _permit = permits.acquire_owned().await;
            fire(a.as_ref(), &key, &policy).await;
            let _ = done.send(key);
        });
    };
    loop {
        tokio::select! {
            feed = rx.recv() => match feed {
                None => return,
                Some(Feed::Unassigned { key, stakeholders, record_time }) =>
                    schedule(&mut queued, key, &stakeholders, record_time),
                Some(Feed::Started) => {
                    let mut after: Option<ContractId> = None;
                    loop {
                        let page = match a.in_transit(after.as_ref(), PAGE).await {
                            Ok(page) => page,
                            Err(e) => {
                                tracing::warn!(node = a.node(), reason = %e,
                                    "automatic assignment could not read the contracts in transit");
                                break;
                            }
                        };
                        for (key, stakeholders, base) in page.found {
                            schedule(&mut queued, key, &stakeholders, base);
                        }
                        match page.next {
                            Some(next) => after = Some(next),
                            None => break,
                        }
                    }
                }
            },
            Some(key) = done_rx.recv() => { queued.remove(&key); }
        }
    }
}

impl<O> Assigner for SubmissionService<O>
where
    O: Orderer + Send + Sync + 'static,
{
    fn node(&self) -> &str { self.id() }

    fn may_assign(&self, key: &Key, stakeholders: &[PartyId]) -> bool {
        self.orders_on(&key.target) && stakeholders.iter()
            .any(|p| self.topologies().may_submit(&key.target, p, self.id(), crate::topology::LATEST))
    }

    async fn standing(&self, key: &Key) -> Result<Standing, String> {
        match self.transit(&key.contract_id).await {
            Ok(Transit::InTransit(u, _)) if u.target == key.target && u.counter == key.counter =>
                Ok(Standing::InTransit),
            Ok(Transit::Arrived(u)) if u.target == key.target && u.counter == key.counter =>
                Ok(Standing::Arrived),
            Ok(_) => Ok(Standing::Gone),
            Err(s) if matches!(s.code(), tonic::Code::NotFound | tonic::Code::FailedPrecondition) =>
                Ok(Standing::Gone),
            Err(s) => Err(s.message().to_string()),
        }
    }

    async fn attempt(&self, key: &Key) -> Attempt {
        let (u, contract) = match self.transit(&key.contract_id).await {
            Ok(Transit::InTransit(u, c)) if u.target == key.target && u.counter == key.counter => (u, c),
            Ok(Transit::Arrived(u)) if u.target == key.target && u.counter == key.counter =>
                return Attempt::Arrived,
            Ok(_) => return Attempt::Refused(format!(
                "the contract is no longer in transit to {} at counter {}", key.target, key.counter)),
            Err(s) => return Attempt::Refused(s.message().to_string()),
        };
        let env = match self.assignment(&u, *contract, None).await {
            Ok(env) => env,
            Err(s) => return Attempt::Refused(s.message().to_string()),
        };
        match self.assign_attempts(env, 1).await {
            Ok((half, _)) => match half.outcome {
                ApplyOutcome::Applied => Attempt::Applied,
                ApplyOutcome::Rejected(r) => Attempt::Rejected(r),
                other => Attempt::Refused(format!("{other:?}")),
            },
            Err(HalfError::Order(e @ OrderError::Conflict { .. })) => Attempt::Conflict(e.to_string()),
            Err(HalfError::Order(e)) => Attempt::Refused(e.to_string()),
            Err(HalfError::Wait(s)) => Attempt::WaitFailed(s.message().to_string()),
            Err(HalfError::Refused(s)) => Attempt::Refused(s.message().to_string()),
        }
    }

    async fn in_transit(&self, after: Option<&ContractId>, limit: usize) -> Result<Page, String> {
        let page = altcanton_view::in_transit(&self.participant_store(), after, limit).await
            .map_err(|e| e.to_string())?;
        let mut found = Vec::with_capacity(page.found.len());
        for u in page.found {
            let info = self.store().contract_info_async(&u.contract_id).await.map_err(|e| e.to_string())?;
            let stakeholders = info.signatories.into_iter().chain(info.observers).collect();
            found.push((Key { contract_id: u.contract_id, counter: u.counter, target: u.target },
                stakeholders, u.record_time));
        }
        Ok(Page { found, next: page.next })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;

    fn key() -> Key {
        Key { contract_id: ContractId("c1".into()), counter: 1, target: DomainId::new("b").unwrap() }
    }

    fn reject(code: ReasonCode) -> Attempt { Attempt::Rejected(ViewRejection::new(code, "said so")) }

    /// Answers from scripts: each `standing` call pops one answer, repeating
    /// the last, and each `attempt` call likewise.
    struct Fake {
        standings: Mutex<VecDeque<Standing>>,
        attempts: Mutex<VecDeque<Attempt>>,
        made: AtomicU32,
        transit: Vec<(Key, Vec<PartyId>, Option<i64>)>,
        hold: Duration,
    }

    impl Fake {
        fn new(standings: Vec<Standing>, attempts: Vec<Attempt>) -> Fake {
            Fake { standings: Mutex::new(standings.into()), attempts: Mutex::new(attempts.into()),
                made: AtomicU32::new(0), transit: vec![], hold: Duration::ZERO }
        }
        fn pop<T>(q: &Mutex<VecDeque<T>>, again: impl Fn(&T) -> T) -> T {
            let mut q = q.lock().unwrap();
            if q.len() > 1 { q.pop_front().unwrap() } else { again(q.front().expect("a script")) }
        }
    }

    fn again_standing(s: &Standing) -> Standing {
        match s { Standing::InTransit => Standing::InTransit, Standing::Arrived => Standing::Arrived,
            Standing::Gone => Standing::Gone }
    }

    fn again_attempt(a: &Attempt) -> Attempt {
        match a {
            Attempt::Applied => Attempt::Applied,
            Attempt::Arrived => Attempt::Arrived,
            Attempt::Rejected(r) => Attempt::Rejected(r.clone()),
            Attempt::Conflict(m) => Attempt::Conflict(m.clone()),
            Attempt::WaitFailed(m) => Attempt::WaitFailed(m.clone()),
            Attempt::Refused(m) => Attempt::Refused(m.clone()),
        }
    }

    impl Assigner for Fake {
        fn node(&self) -> &str { "fake-node" }
        fn may_assign(&self, _: &Key, _: &[PartyId]) -> bool { true }
        async fn standing(&self, _: &Key) -> Result<Standing, String> {
            Ok(Fake::pop(&self.standings, again_standing))
        }
        async fn attempt(&self, _: &Key) -> Attempt {
            self.made.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(self.hold).await;
            Fake::pop(&self.attempts, again_attempt)
        }
        async fn in_transit(&self, after: Option<&ContractId>, _: usize) -> Result<Page, String> {
            // Two pages when the script holds more than one entry: the first, then the rest.
            Ok(match after {
                None if self.transit.len() > 1 => Page { found: self.transit[..1].to_vec(),
                    next: Some(self.transit[0].0.contract_id.clone()) },
                None => Page { found: self.transit.clone(), next: None },
                Some(_) => Page { found: self.transit[1..].to_vec(), next: None },
            })
        }
    }

    fn quick() -> Policy {
        Policy { delay: Duration::ZERO, backoff_start: Duration::from_millis(1),
            backoff_max: Duration::from_millis(4), retries: 5 }
    }

    /// The log lines `f` writes on this thread, as plain text.
    async fn logged<F: Future>(f: F) -> (F::Output, Vec<String>) {
        #[derive(Clone, Default)]
        struct Buf(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Buf {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
        }
        let buf = Buf::default();
        let writer = buf.clone();
        let subscriber = tracing_subscriber::fmt().with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .with_writer(move || writer.clone()).finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let out = f.await;
        let text = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        (out, text.lines().map(String::from).collect())
    }

    fn warns(lines: &[String]) -> Vec<&String> { lines.iter().filter(|l| l.contains(" WARN ")).collect() }

    #[test]
    fn a_contract_fires_no_earlier_than_the_delay_and_before_twice_it() {
        let d = Duration::from_secs(60);
        let micros = 60_000_000;
        assert_eq!(fire_at(Some(1_000), d, 0), Some(1_000 + micros));
        assert_eq!(fire_at(Some(1_000), d, u64::MAX), Some(1_000 + micros + (u64::MAX % micros as u64) as i64));
        for draw in [1, 59_999_999, 60_000_000, 123_456_789_012, u64::MAX] {
            let at = fire_at(Some(0), d, draw).unwrap();
            assert!((micros..2 * micros).contains(&at), "{draw} fires at {at}");
        }
        // Canton's: a delay of 0 fires at once rather than turning it off.
        assert_eq!(fire_at(Some(5), Duration::ZERO, 77), Some(5));
        // A record with no time fires at once.
        assert_eq!(fire_at(None, d, 0), None);
    }

    #[test]
    fn only_a_retry_that_can_change_the_answer_is_retried() {
        for retried in [reject(ReasonCode::UnassignmentUnknown), reject(ReasonCode::Timeout),
            reject(ReasonCode::MediatorOverloaded), Attempt::Conflict("c".into()), Attempt::WaitFailed("w".into())]
        {
            assert!(retried.retryable(), "{retried:?}");
        }
        for not in [reject(ReasonCode::NotReassigning), reject(ReasonCode::Reassignment),
            reject(ReasonCode::WrongDomain), reject(ReasonCode::UnvettedPackage),
            Attempt::Refused("r".into()), Attempt::Applied, Attempt::Arrived]
        {
            assert!(!not.retryable(), "{not:?}");
        }
    }

    /// Acceptance criterion 7's assigner half: a race lost to another
    /// participant's assignment ends with "already done" and no WARN, even when
    /// the reject is one no retry would follow.
    #[tokio::test]
    async fn a_lost_race_ends_quietly_whatever_the_reject_said() {
        let fake = Fake::new(vec![Standing::InTransit, Standing::Arrived],
            vec![reject(ReasonCode::Reassignment)]);
        let (fired, lines) = logged(fire(&fake, &key(), &quick())).await;
        assert_eq!(fired, Fired::AlreadyDone);
        assert_eq!(fake.made.load(Ordering::SeqCst), 1);
        assert!(warns(&lines).is_empty(), "{lines:#?}");
        assert!(lines.iter().any(|l| l.contains("already done")), "{lines:#?}");
    }

    /// Acceptance criterion 8: a reject outside the retry set is not retried,
    /// and the assigner logs one WARN naming it.
    #[tokio::test]
    async fn a_reject_outside_the_retry_set_gives_up_once_with_its_reason() {
        let fake = Fake::new(vec![Standing::InTransit], vec![reject(ReasonCode::NotReassigning)]);
        let (fired, lines) = logged(fire(&fake, &key(), &quick())).await;
        assert_eq!(fired, Fired::GaveUp);
        assert_eq!(fake.made.load(Ordering::SeqCst), 1);
        let w = warns(&lines);
        assert_eq!(w.len(), 1, "{lines:#?}");
        assert!(w[0].contains("not_reassigning"), "{}", w[0]);
    }

    /// Acceptance criterion 8's other half: a `timeout` is retried, five times
    /// at most, and the give-up is one WARN.
    #[tokio::test]
    async fn a_timeout_is_retried_up_to_the_policys_retries() {
        let fake = Fake::new(vec![Standing::InTransit], vec![reject(ReasonCode::Timeout)]);
        let (fired, lines) = logged(fire(&fake, &key(), &quick())).await;
        assert_eq!(fired, Fired::GaveUp);
        assert_eq!(fake.made.load(Ordering::SeqCst), 6);
        assert_eq!(warns(&lines).len(), 1, "{lines:#?}");
    }

    #[tokio::test]
    async fn a_retry_that_succeeds_stops_there() {
        let fake = Fake::new(vec![Standing::InTransit],
            vec![Attempt::Conflict("in flight".into()), reject(ReasonCode::UnassignmentUnknown), Attempt::Applied]);
        assert_eq!(fire(&fake, &key(), &quick()).await, Fired::Applied);
        assert_eq!(fake.made.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn a_contract_no_longer_in_transit_is_left_alone() {
        for (standing, fired) in [(Standing::Arrived, Fired::AlreadyDone), (Standing::Gone, Fired::Gone)] {
            let fake = Fake::new(vec![standing], vec![Attempt::Applied]);
            assert_eq!(fire(&fake, &key(), &quick()).await, fired);
            assert_eq!(fake.made.load(Ordering::SeqCst), 0);
        }
    }

    /// Acceptance criterion 9: handed over by the apply loop and again by the
    /// start-up read before it fired, a contract is queued once.
    #[tokio::test]
    async fn a_contract_handed_over_twice_is_queued_once() {
        let mut fake = Fake::new(vec![Standing::InTransit], vec![Attempt::Applied]);
        let now = now_micros();
        fake.transit = vec![(key(), vec![], Some(now))];
        let fake = Arc::new(fake);
        let policy = Policy { delay: Duration::from_millis(200), ..quick() };
        let feed = spawn(fake.clone(), policy);
        feed.send(Feed::Unassigned { key: key(), stakeholders: vec![], record_time: Some(now) }).unwrap();
        feed.send(Feed::Started).unwrap();
        // Another counter of the same contract is another move.
        let later = Key { counter: 2, ..key() };
        feed.send(Feed::Unassigned { key: later, stakeholders: vec![], record_time: Some(now) }).unwrap();
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        assert_eq!(fake.made.load(Ordering::SeqCst), 2);
    }

    /// The start-up read follows the page cursor past the first page, even a
    /// page that found nothing to schedule.
    #[tokio::test]
    async fn the_start_up_read_reads_every_page() {
        let mut fake = Fake::new(vec![Standing::InTransit], vec![Attempt::Applied]);
        let other = Key { contract_id: ContractId("c2".into()), ..key() };
        fake.transit = vec![(key(), vec![], None), (other, vec![], None)];
        let fake = Arc::new(fake);
        let feed = spawn(fake.clone(), quick());
        feed.send(Feed::Started).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(fake.made.load(Ordering::SeqCst), 2);
    }
}
