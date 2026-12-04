//! The single serialization point (spec §6). One `tokio` task owns the
//! monotonic counter and the subscriber set; all submits/subscribes reach it
//! over an mpsc, so there is exactly one global order and every subscriber
//! observes it identically.
//!
//! **The actor writes an event per submit, and that write can block it.** The
//! subscriber writes to stderr synchronously, so a reader that stops draining a
//! pipe stalls global ordering for every participant. `try_send`'s promise below
//! covers the fan-out, not the whole body.
//!
//! **This is reachable in the default configuration.** `sequenced` is INFO and the
//! default filter is INFO, so piping this binary's stderr into a consumer that
//! blocks is enough. It was not reachable by default while the default was WARN,
//! which is the premise issue #62 was filed under. Issue #62 carries the fix, a
//! non-blocking writer, and now carries the corrected premise too.

use altcanton_model::DomainId;
use altcanton_chain::{OrderError, OrderItem, Orderer};
use altcanton_proto::order::nullifiers_to_wire;
use crate::order_locks::{OrderLocks, DEFAULT_LOCK_TTL};
use altcanton_proto::{Envelope, SequencedMessage};
use tokio::sync::{mpsc, oneshot};
use tracing::Instrument;

/// What this process calls itself in the event stream. A constant, because one
/// process runs one sequencer — but a field all the same, so that every event in
/// this project carries `node` whatever the consumer does with span context. The
/// Layer 3 demo runs this actor and both participants in one process.
///
/// Public because `main.rs` reports its own startup and must use the same name.
pub const SYNCHRONIZER: &str = "synchronizer";

enum Command {
    Submit {
        item: OrderItem,
        reply: oneshot::Sender<Result<u64, OrderError>>,
    },
    Subscribe {
        subscriber: String,
        tx: mpsc::Sender<SequencedMessage>,
        ack: oneshot::Sender<()>,
    },
}

struct Subscriber {
    id: String,
    tx: mpsc::Sender<SequencedMessage>,
}

/// Handle to the sequencer actor. Cheap to clone (shares the command channel).
#[derive(Clone)]
pub struct SequencerHandle {
    cmds: mpsc::Sender<Command>,
    sub_capacity: usize,
}

impl SequencerHandle {
    /// Spawn the serialization task. `sub_capacity` bounds each subscriber's
    /// delivery channel — the mechanism for slow-subscriber isolation (§7): a
    /// subscriber whose channel fills is dropped rather than stalling ordering.
    pub fn spawn(sub_capacity: usize) -> SequencerHandle {
        SequencerHandle::spawn_on(DomainId::default_domain(), "mediator", sub_capacity)
    }

    /// [`SequencerHandle::spawn`] for a named domain (piece 2a). **Every message it delivers
    /// carries `domain`**, and a participant that subscribed for another domain stops on it.
    ///
    /// **It takes the mediator's name** (piece 4), because only that sender may release
    /// locks. A sequencer naming another one refuses every verdict that releases, and its
    /// mediator stops on the first.
    pub fn spawn_on(domain: DomainId, mediator: &str, sub_capacity: usize) -> SequencerHandle {
        SequencerHandle::spawn_with(domain, sub_capacity, OrderLocks::new(mediator, DEFAULT_LOCK_TTL))
    }

    /// [`SequencerHandle::spawn_on`] with piece 4's lock set: the mediator that alone
    /// may release, and N9's `D`. `spawn` names the mediator `mediator`, the default
    /// `--mediator`, and both it and `spawn_on` use the default `D`.
    pub fn spawn_with(domain: DomainId, sub_capacity: usize, locks: OrderLocks) -> SequencerHandle {
        let (cmds, rx) = mpsc::channel(1024);
        // A spawned task does not inherit the current span, so the actor gets its
        // own. The Layer 3 demo runs this and both participants in one process, and
        // the span is how a reader tells their events apart.
        //
        // ERROR, not INFO or WARN. A span's level says when it should be recorded, and a
        // node's identity is significant whenever anything is, so no *level* filter
        // excludes this one. A filter that names targets does: `RUST_LOG=altcanton_sync=debug`
        // disables every target it does not name, this span included. So a span is not
        // a guarantee of identity, which is why every event that has a node in scope
        // carries it as a field, `altcanton-view`'s included.
        // `parent: None` rather than relying on where this line sits. Without it the
        // span takes whatever span is current in the caller, for the actor's whole
        // life. No caller is inside a span today, but `spawn` is public and 3d adds
        // a mediator.
        tokio::spawn(
            run(rx, domain, locks).instrument(tracing::error_span!(parent: None, "sequencer")),
        );
        SequencerHandle { cmds, sub_capacity }
    }

    /// Submit a batch of addressed envelopes; resolves to the assigned global
    /// sequence number, shared by the whole batch.
    ///
    /// **An error, not a panic, when the actor has stopped.** Both awaits fail for
    /// that one reason. A runtime shutting down stops the actor, and so does a panic
    /// inside it. Dropping every handle ends it too, but this call holds a handle, so
    /// that cause cannot fail a submit. A caller ordering through `Orderer` decides
    /// what a failed order means; the mediator stops on one.
    pub async fn submit(&self, sender: String, envelopes: Vec<Envelope>) -> Result<u64, OrderError> {
        self.order(OrderItem::new(sender, envelopes)).await
    }

    /// Order one item. Piece 4: **a refused item takes no sequence**, and the error
    /// names why (`Conflict`, `DuplicateNullifier`, `NotTheMediator`, `StaleRelease`).
    pub async fn order(&self, item: OrderItem) -> Result<u64, OrderError> {
        let (reply, resp) = oneshot::channel();
        self.cmds
            .send(Command::Submit { item, reply })
            .await
            .map_err(|_| OrderError::SequencerStopped)?;
        resp.await.map_err(|_| OrderError::SequencerStopped)?
    }

    /// Register a subscriber and return its delivery channel. Returns only
    /// AFTER the actor has registered it (registration-before-response, §6),
    /// so a subsequent submit is guaranteed to be delivered.
    pub async fn subscribe(&self, subscriber: String) -> mpsc::Receiver<SequencedMessage> {
        let (tx, rx) = mpsc::channel(self.sub_capacity);
        let (ack, acked) = oneshot::channel();
        self.cmds
            .send(Command::Subscribe { subscriber, tx, ack })
            .await
            .expect("sequencer task alive");
        acked.await.expect("sequencer task acked");
        rx
    }
}

impl Orderer for SequencerHandle {
    /// An in-process gRPC domain: this machine's clock, which its sequencer stamps.
    fn domain_time(&self) -> impl Future<Output = Result<i64, OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros()))
    }

    fn order(&self, item: OrderItem) -> impl Future<Output = Result<u64, OrderError>> + Send {
        // The inherent method, which path resolution finds before this one.
        SequencerHandle::order(self, item)
    }
}

/// The envelopes of one batch this subscriber may see (§7.1). An empty
/// recipient list is a broadcast: 3a's messages carry one, and their tests keep
/// their meaning only while that holds.
fn addressed_to(envelopes: &[Envelope], subscriber: &str) -> Vec<Envelope> {
    envelopes
        .iter()
        .filter(|e| e.recipients.is_empty() || e.recipients.iter().any(|r| r == subscriber))
        .cloned()
        .collect()
}

/// Microseconds since the Unix epoch on this machine's clock. A clock before 1970 reads as 0, and
/// one past `i64::MAX` microseconds (the year 294,247) as `i64::MAX`.
fn now_micros() -> i64 {
    let since_epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since_epoch.as_micros()).unwrap_or(i64::MAX)
}

/// The ledger time design's L1: the machine's clock, or one microsecond past the last stamp if
/// the clock has not moved past it, so every stamp is strictly greater than the one before.
fn stamp(now: i64, last: i64) -> i64 {
    now.max(last.saturating_add(1))
}

/// The ledger time design's L8: the `max_record_time` an item stamped at `record_time` would
/// pass, if any. A stamp at the maximum itself is in time, as the Solana program's
/// `record_time <= max_record_time` is.
fn passed(record_time: i64, max_record_time: Option<i64>) -> Option<i64> {
    max_record_time.filter(|latest| record_time > *latest)
}

async fn run(mut rx: mpsc::Receiver<Command>, domain: DomainId, mut locks: OrderLocks) {
    let mut next: u64 = 0;
    // The ledger time design's L1. The clamp lives as long as `next` does: this sequencer keeps
    // no state across a restart, so a restart starts a new numbering and a new clamp together.
    let mut last_record_time: i64 = i64::MIN;
    let mut subs: Vec<Subscriber> = Vec::new();
    while let Some(cmd) = rx.recv().await {
        match cmd {
            Command::Subscribe { subscriber, tx, ack } => {
                // Before the push: `subscriber` moves into `Subscriber`.
                tracing::info!(node = SYNCHRONIZER, subscriber = %subscriber, "subscribed");
                subs.push(Subscriber { id: subscriber, tx });
                let _ = ack.send(());
            }
            Command::Submit { item, reply } => {
                // The ledger time design, L8: the record time this item would get, judged
                // against its `max_record_time` before any lock is taken, as the Solana
                // program does. A refusal takes no sequence and moves no clamp.
                let record_time = stamp(now_micros(), last_record_time);
                if let Some(latest) = passed(record_time, item.max_record_time) {
                    let e = OrderError::OrderedTooLate { max_record_time: latest };
                    tracing::info!(node = SYNCHRONIZER, sender = %item.sender, record_time, error = %e,
                        "refused an order");
                    let _ = reply.send(Err(e));
                    continue;
                }
                // Piece 4: the lock set judges the item before it takes a sequence,
                // so a refusal leaves `next` where it was (N4).
                if let Err(e) = locks.admit(next, &item) {
                    tracing::info!(node = SYNCHRONIZER, sender = %item.sender, error = %e,
                        "refused an order");
                    let _ = reply.send(Err(e));
                    continue;
                }
                let OrderItem { sender, envelopes, nullifiers, release, max_record_time: _ } = item;
                let nullifiers = nullifiers_to_wire(&nullifiers);
                let release = release.map(|r| r.holder);
                let sequence = next;
                next += 1;
                last_record_time = record_time;
                tracing::info!(
                    node = SYNCHRONIZER,
                    seq = sequence,
                    record_time,
                    sender = %sender,
                    envelopes = envelopes.len(),
                    bytes = envelopes.iter().map(|e| e.payload.len()).sum::<usize>(),
                    "sequenced"
                );
                // Fan out in sequence order. Every subscriber receives the
                // sequence; only its own envelopes travel with it (§7.1). A
                // subscriber addressed nothing gets an empty list rather than
                // nothing at all, which is what keeps `check_watermark`
                // meaning what it means (§11).
                //
                // `try_send` never blocks the actor: a subscriber whose bounded
                // channel is Full, or that has hung up (Closed), is dropped and
                // logged — it cannot stall the global order (§7). Global
                // assignment stays gap-free regardless.
                //
                // Dropping is submit-driven: a hung/disconnected subscriber is
                // removed only when a later Submit try-sends to it and observes
                // Full/Closed. With no submit traffic, dropped subscribers linger
                // in `subs`. That is acceptable for 3a (any submit bounds it, and
                // the expected workload submits); independent liveness — dropping
                // on stream-drop or on a timer, plus the broader subscriber
                // lifecycle — is a 3b concern (per the Layer 3 decomposition).
                subs.retain(|s| {
                    let msg = SequencedMessage {
                        sequence,
                        sender: sender.clone(),
                        envelopes: addressed_to(&envelopes, &s.id),
                        domain: domain.as_str().to_string(),
                        nullifiers: nullifiers.clone(),
                        release,
                        record_time,
                    };
                    match s.tx.try_send(msg) {
                        Ok(()) => true,
                        Err(e) => {
                            // The two causes are not the same event. `Full` means a
                            // subscriber fell behind and is now losing the ledger.
                            // `Closed` means it hung up, which is orderly. A reader of a
                            // 3d multi-node trace has to tell data loss from a normal
                            // disconnect, so the discriminant is a field.
                            //
                            // Both at WARN, and the `reason` field is what separates
                            // them. An earlier revision put `closed` at INFO, on the
                            // argument that a subscriber which hung up did so on
                            // purpose. It need not have: a participant killed by
                            // SIGKILL, by the OOM killer, or by a dropped link presents
                            // to this actor as `Closed` too. A drop is the only record
                            // either process keeps of that, so it does not get a level
                            // that says nothing is wrong.
                            //
                            // `full` means the subscriber fell behind and is losing the
                            // ledger. `closed` means it went away, for a reason this
                            // actor cannot know.
                            let reason = match e {
                                mpsc::error::TrySendError::Full(_) => "full",
                                mpsc::error::TrySendError::Closed(_) => "closed",
                            };
                            tracing::warn!(
                                node = SYNCHRONIZER,
                                subscriber = %s.id,
                                reason,
                                "dropping subscriber"
                            );
                            false
                        }
                    }
                });
                let _ = reply.send(Ok(sequence));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{passed, stamp};

    /// L8's boundary: a stamp at the maximum is ordered, one past it is refused, and an item
    /// with no maximum, a mediator's, is never refused for its time.
    #[test]
    fn an_item_is_too_late_only_past_its_max_record_time() {
        assert_eq!(passed(100, Some(100)), None);
        assert_eq!(passed(99, Some(100)), None);
        assert_eq!(passed(101, Some(100)), Some(100));
        assert_eq!(passed(i64::MAX, None), None);
    }

    #[test]
    fn a_stamp_follows_the_clock_when_it_moves_forward() {
        assert_eq!(stamp(1_000, 900), 1_000);
    }

    /// Two orders in one microsecond, and a clock stepped back, both still get a later stamp.
    #[test]
    fn a_stamp_never_repeats_or_goes_backwards() {
        assert_eq!(stamp(1_000, 1_000), 1_001);
        assert_eq!(stamp(500, 1_000), 1_001);
    }

    /// The first stamp starts from `i64::MIN`, and a stamp at `i64::MAX` stays there rather than
    /// wrapping.
    #[test]
    fn a_stamp_saturates_at_both_ends() {
        assert_eq!(stamp(0, i64::MIN), 0);
        assert_eq!(stamp(0, i64::MAX), i64::MAX);
    }
}
