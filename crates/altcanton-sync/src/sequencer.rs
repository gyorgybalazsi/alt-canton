//! The single serialization point (spec §6). One `tokio` task owns the
//! monotonic counter and the subscriber set; all submits/subscribes reach it
//! over an mpsc, so there is exactly one global order and every subscriber
//! observes it identically.

use altcanton_proto::SequencedMessage;
use tokio::sync::{mpsc, oneshot};
use tracing::Instrument;

enum Command {
    Submit {
        sender: String,
        payload: Vec<u8>,
        reply: oneshot::Sender<u64>,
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
        // The span is created inside the spawned future, not here. Built at this
        // call site it would take whatever span is current in the *caller* as its
        // parent, for the actor's whole life. No caller is inside a span today, but
        // `spawn` is public and 3d adds a mediator.
        tokio::spawn(async move {
            run(rx).instrument(tracing::error_span!("sequencer")).await;
        });
        SequencerHandle { cmds, sub_capacity }
    }

    /// Submit a payload; resolves to the assigned global sequence number.
    pub async fn submit(&self, sender: String, payload: Vec<u8>) -> u64 {
        let (reply, resp) = oneshot::channel();
        self.cmds
            .send(Command::Submit { sender, payload, reply })
            .await
            .expect("sequencer task alive");
        resp.await.expect("sequencer task replied")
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

async fn run(mut rx: mpsc::Receiver<Command>) {
    let mut next: u64 = 0;
    let mut subs: Vec<Subscriber> = Vec::new();
    while let Some(cmd) = rx.recv().await {
        match cmd {
            Command::Subscribe { subscriber, tx, ack } => {
                // Before the push: `subscriber` moves into `Subscriber`.
                tracing::info!(subscriber = %subscriber, "subscribed");
                subs.push(Subscriber { id: subscriber, tx });
                let _ = ack.send(());
            }
            Command::Submit { sender, payload, reply } => {
                let sequence = next;
                next += 1;
                let msg = SequencedMessage { sequence, sender, payload };
                // Read off `msg`: `sender` and `payload` moved into it above.
                tracing::info!(
                    seq = msg.sequence,
                    sender = %msg.sender,
                    bytes = msg.payload.len(),
                    "sequenced"
                );
                // Fan out in sequence order. `try_send` never blocks the actor:
                // a subscriber whose bounded channel is Full, or that has hung up
                // (Closed), is dropped and logged — it cannot stall the global
                // order (§7). Global assignment stays gap-free regardless.
                //
                // Reaping is submit-driven: a hung/disconnected subscriber is
                // removed only when a later Submit try-sends to it and observes
                // Full/Closed. With no submit traffic, dropped subscribers linger
                // in `subs`. That is acceptable for 3a (any submit bounds it, and
                // the expected workload submits); independent liveness — reaping
                // on stream-drop or on a timer, plus the broader subscriber
                // lifecycle — is a 3b concern (per the Layer 3 decomposition).
                subs.retain(|s| match s.tx.try_send(msg.clone()) {
                    Ok(()) => true,
                    Err(e) => {
                        // The two causes are not the same event. `Full` means a
                        // subscriber fell behind and is now losing the ledger.
                        // `Closed` means it hung up, which is orderly. A reader of a
                        // 3d multi-node trace has to tell data loss from a normal
                        // disconnect, so the discriminant is a field.
                        //
                        // The id is a field because the `sequencer` span carries none.
                        // The span names the actor; this field names who it dropped,
                        // which is the event's own fact.
                        // Different levels, because they are different events. A
                        // subscriber that fell behind is losing the ledger, which is
                        // a problem. One that hung up did so on purpose, and an
                        // operator alerting on WARN should not be woken by a restart.
                        match e {
                            mpsc::error::TrySendError::Full(_) => tracing::warn!(
                                subscriber = %s.id,
                                reason = "full",
                                "dropping subscriber"
                            ),
                            mpsc::error::TrySendError::Closed(_) => tracing::info!(
                                subscriber = %s.id,
                                reason = "closed",
                                "dropping subscriber"
                            ),
                        }
                        false
                    }
                });
                let _ = reply.send(sequence);
            }
        }
    }
}
