//! Subscribe -> decode -> apply loop. The gRPC stream is drained promptly into a
//! bounded channel; a single serial task applies each transaction in sequence
//! order so the participant is never dropped by the sequencer mid-stream (3a's
//! slow-subscriber isolation). Local-queue overrun surfaces as an error.
//!
//! **The worker writes an event per sequence, and that write can block it.** The
//! subscriber writes to stderr synchronously, and every event below is INFO or
//! above, so a reader that stops draining a pipe stalls this apply loop at the
//! default filter. Delivery is live-only, so what the sequencer orders meanwhile
//! is not queued for this node. Issue #62 carries the fix, a non-blocking writer,
//! and covers the sequencer and the submission service for the same reason.

use altcanton_model::PartyId;
use altcanton_proto::{codec, SequencerClient, SubscribeRequest};
use altcanton_view::{apply_sequenced, record_skipped, ApplyOutcome, ParticipantStore};
use tokio::sync::mpsc::error::TrySendError;
use tonic::transport::Channel;
use tracing::Instrument;

/// The apply queue's depth. The 3c outcome broadcast matches it: a smaller channel
/// could lag a waiting request while the apply loop itself is healthy.
pub const QUEUE: usize = 1024;

// `Send + Sync` so callers can spawn the loop onto another task.
type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Register as a subscriber, declaring the parties this node hosts. The
/// synchronizer refuses a declaration that disagrees with its own map, per §19
/// point 14. The sequencer registers before it answers, so a message submitted
/// after this returns is delivered. Callers that must not miss a message
/// subscribe with this first, then spawn [`apply_stream`] — waiting a fixed
/// time instead is a race, because delivery is live-only and a message missed
/// is a message gone.
pub async fn subscribe(
    client: &mut SequencerClient<Channel>,
    id: &str,
    parties: &[String],
) -> Result<tonic::Streaming<altcanton_proto::SequencedMessage>, BoxError> {
    Ok(client
        .subscribe(SubscribeRequest { subscriber: id.to_string(), parties: parties.to_vec() })
        .await?
        .into_inner())
}

/// Advance the watermark for a delivered sequence that carried nothing to
/// apply, or stop the node if the store refuses.
///
/// It was delivered; it just held nothing. Left behind, the next sequence reads
/// as a hole and `apply_sequenced` stops the node for a delivery that was never
/// missed. Three arms reach here: an empty delivery, a delivery this node cannot
/// read, and an undecodable payload.
async fn skip(store: &ParticipantStore, id: &str, seq: u64) -> Result<(), String> {
    match record_skipped(store, seq).await {
        Ok(()) => Ok(()),
        Err(e) => {
            tracing::error!(node = %id, seq, error = ?e, "store error");
            Err(format!("[{id}] store error at seq {seq}: {e:?}"))
        }
    }
}

/// Drain an already-registered subscription and apply each message in order.
pub async fn apply_stream(
    mut stream: tonic::Streaming<altcanton_proto::SequencedMessage>,
    store: ParticipantStore,
    id: String,
    parties: Vec<PartyId>,
    outcomes: tokio::sync::broadcast::Sender<(u64, ApplyOutcome)>,
) -> Result<(), BoxError> {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<altcanton_proto::SequencedMessage>(QUEUE);

    // A spawned task does not inherit the current span, so the worker is
    // instrumented explicitly. The Layer 3 demo runs both participants and the
    // sequencer in one process, and this span is how a reader tells them apart.
    //
    // ERROR, not INFO or WARN. A span's level says when it should be recorded, and a
    // node's identity is significant whenever anything is, so no *level* filter
    // excludes this one. A filter that names targets does: `RUST_LOG=altcanton_sync=debug`
    // disables every target it does not name, this span included. So a span is not
    // a guarantee of identity, which is why every event that has a node in scope
    // carries it as a field, `altcanton-view`'s included.
    //
    // The `node` field on every event below is what actually guarantees the
    // identity. The span is the convenience: a consumer that does not project span
    // fields onto events — a compact formatter, an OTLP exporter — sees only fields.
    //
    // There is no per-sequence span. Every event carries `seq` as a field, and
    // `apply_sequenced` puts the same field on its own events, so the sequence is
    // there without wrapping each message's body in its own future.
    // `parent: None` rather than relying on every caller spawning this future. An
    // async fn's body runs on first poll, so a caller that spawns it is safe today;
    // one that awaits it from inside a span would nest every apply event under that
    // span for the node's whole life. `apply_stream` is public and 3d adds a
    // mediator. `sequencer.rs` carries the same guard for the same reason.
    let node = tracing::error_span!(parent: None, "participant", node = %id);
    // The drain loop below reports the queue overrun and cannot borrow `id`, which
    // moves into the worker.
    let node_id = id.clone();

    // Serial worker: apply in arrival (sequence) order. It returns early only
    // when a store write fails.
    let mut worker = tokio::spawn(
        async move {
            while let Some(msg) = rx.recv().await {
                // §7.1 delivers every sequence to every subscriber, carrying only
                // that subscriber's envelopes. A subscriber addressed nothing
                // receives the message with an empty list, and the watermark still
                // has to move: `check_watermark` reads a hole as loss this node can
                // never recover, which an empty delivery is not (§11, §19 point 1).
                //
                // PR A sends exactly one envelope per submit, always a broadcast.
                // A batch of several is PR B's shape, and until the two-phase loop
                // exists this node cannot say which one it should apply. It reports
                // that and moves its watermark rather than guessing.
                let payload = match msg.envelopes.as_slice() {
                    [one] => one.payload.clone(),
                    [] => {
                        tracing::debug!(node = %id, seq = msg.sequence, "nothing addressed here");
                        skip(&store, &id, msg.sequence).await?;
                        continue;
                    }
                    many => {
                        tracing::warn!(
                            node = %id,
                            seq = msg.sequence,
                            envelopes = many.len(),
                            "more than one envelope in a delivery"
                        );
                        skip(&store, &id, msg.sequence).await?;
                        continue;
                    }
                };
                match codec::decode_bytes(&payload) {
                    Ok(txn) => match apply_sequenced(&store, msg.sequence, &txn, &parties).await {
                        Ok(outcome) => {
                            match &outcome {
                                ApplyOutcome::Applied => {
                                    tracing::info!(node = %id, seq = msg.sequence, "applied")
                                }
                                ApplyOutcome::Skipped => {
                                    tracing::debug!(node = %id, seq = msg.sequence, "skipped")
                                }
                                // §11: a transaction applied in part is neither
                                // applied whole nor skipped, and the event
                                // reports how many views this participant
                                // discarded. WARN rather than INFO: a discard
                                // means this node's own checks rejected part of
                                // a transaction the network committed, which
                                // §18.1's contrapositive makes an alarm rather
                                // than routine.
                                ApplyOutcome::PartiallyApplied { discarded } => tracing::warn!(
                                    node = %id,
                                    seq = msg.sequence,
                                    discarded,
                                    "applied in part"
                                ),
                                // `node` is a field as well as the span's. The span
                                // above reaches this event at every level, and the
                                // field is what keeps the event readable on its own
                                // if that ever stops being true.
                                ApplyOutcome::Rejected(r) => tracing::warn!(
                                    node = %id,
                                    seq = msg.sequence,
                                    reason = %r,
                                    "rejected"
                                ),
                            }
                            // A submitting request waits on this. `send` fails only when
                            // nothing is subscribed, which is the ordinary case for a
                            // participant that never submits.
                            let _ = outcomes.send((msg.sequence, outcome));
                        }
                        // A store failure leaves this sequence unapplied and the
                        // watermark unmoved. Delivery is live-only, so nothing
                        // redelivers it, and the next success would advance the
                        // watermark past it. Stop rather than lose it in silence.
                        //
                        // Both the event and the returned error are wanted. The error
                        // is the process's dying message on a terminal; the event is
                        // what reaches a reader of the stream.
                        Err(e) => {
                            tracing::error!(
                                node = %id,
                                seq = msg.sequence,
                                error = ?e,
                                "store error"
                            );
                            return Err(format!(
                                "[{}] store error at seq {}: {:?}",
                                id, msg.sequence, e
                            ));
                        }
                    },
                    // An undecodable payload is the sender's fault, and this node
                    // cannot repair it. §7.1 addresses envelopes, so this node cannot
                    // even assume another subscriber received the same bytes.
                    // No outcome is published for this sequence: a well-formed submission
                    // always encodes, so this arm never fires for a request this node's
                    // own submission service is waiting on. That request waits on the
                    // sequence it encoded itself, and the wait's timeout is the client's,
                    // per the spec — not this loop's, so there is nothing here to answer.
                    //
                    // The watermark still has to move. It was delivered; it just held
                    // nothing to apply. Left behind, the next sequence reads as a hole
                    // and `apply_sequenced` stops the node for a delivery that was never
                    // missed — so one sender's malformed bytes would take down every
                    // store-backed participant, which is the opposite of what the
                    // paragraph above says this arm is for.
                    Err(e) => {
                        tracing::warn!(
                            node = %id,
                            seq = msg.sequence,
                            error = %e,
                            "undecodable payload"
                        );
                        skip(&store, &id, msg.sequence).await?;
                    }
                }
            }
            Ok(())
        }
        .instrument(node.clone()),
    );

    // Drain the stream promptly. Watch the worker at the same time, so a failed
    // apply stops the node now instead of waiting for the next message to arrive.
    loop {
        tokio::select! {
            // Two ways this subscription ends, and they are different events.
            // A transport fault answers `Err`. A reaped subscriber answers `Ok(None)`
            // instead: the sequencer drops its `Subscriber`'s sender, the
            // `ReceiverStream` behind the gRPC service yields `None`, and the stream
            // ends cleanly. Reaping is the common one, so the arm below matters more
            // than this one.
            //
            // Neither may be silent. The participant binary surfaces an `Err` through
            // `main`, but the demo drops these join handles and never awaits them, so
            // a node would die showing only a lower witnessed count.
            incoming = stream.message() => match incoming.inspect_err(|e| {
                tracing::error!(parent: &node, node = %node_id, error = %e, "subscription failed");
            })? {
                Some(msg) => match tx.try_send(msg) {
                    Ok(()) => {}
                    // Durable catch-up is deferred, so a full queue is an error
                    // rather than silent loss. `parent: &node` attaches the event to
                    // the span explicitly: only the worker's future was instrumented,
                    // and this drain loop is not inside it.
                    Err(TrySendError::Full(_)) => {
                        tracing::error!(parent: &node, node = %node_id, "apply queue overrun");
                        return Err("participant apply queue overrun".into());
                    }
                    // The worker is gone; await it below for the real cause.
                    Err(TrySendError::Closed(_)) => break,
                },
                // Delivery is live-only, so this node now applies nothing more,
                // whatever the sequencer keeps ordering. WARN rather than ERROR
                // because an orderly sequencer shutdown ends here too, and this
                // participant cannot tell the two apart: the sequencer knows which
                // it was — `reason=full` against `reason=closed` — but that fact is
                // in the other process.
                //
                // The consequence is that a participant reaped for lag exits 0, and
                // a supervisor does not restart it. Issue #61 carries that; changing
                // the exit code is a behaviour change, not an observability one.
                None => {
                    tracing::warn!(parent: &node, node = %node_id, "subscription ended");
                    break;
                }
            },
            finished = &mut worker => {
                finished?.map_err(|e| -> BoxError { e.into() })?;
                return Ok(());
            }
        }
    }

    drop(tx);
    worker.await?.map_err(|e| -> BoxError { e.into() })?;
    Ok(())
}
