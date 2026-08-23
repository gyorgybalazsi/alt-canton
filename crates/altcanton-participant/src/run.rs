//! Subscribe -> decode -> apply loop. The gRPC stream is drained promptly into a
//! bounded channel; a single serial task applies each transaction in sequence
//! order so the participant is never dropped by the sequencer mid-stream (3a's
//! slow-subscriber isolation). Local-queue overrun surfaces as an error.

use altcanton_model::PartyId;
use altcanton_proto::{codec, SequencerClient, SubscribeRequest};
use altcanton_view::{apply_sequenced, ApplyOutcome, ParticipantStore};
use tokio::sync::mpsc::error::TrySendError;
use tonic::transport::Channel;

/// The apply queue's depth. The 3c outcome broadcast matches it: a smaller channel
/// could lag a waiting request while the apply loop itself is healthy.
pub const QUEUE: usize = 1024;

// `Send + Sync` so callers can spawn the loop onto another task.
type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Register as a subscriber. The sequencer registers before it answers, so a
/// message submitted after this returns is delivered. Callers that must not miss
/// a message subscribe with this first, then spawn [`apply_stream`] — waiting a
/// fixed time instead is a race, because delivery is live-only and a message
/// missed is a message gone.
pub async fn subscribe(
    client: &mut SequencerClient<Channel>,
    id: &str,
) -> Result<tonic::Streaming<altcanton_proto::SequencedMessage>, BoxError> {
    Ok(client
        .subscribe(SubscribeRequest { subscriber: id.to_string() })
        .await?
        .into_inner())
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

    // Serial worker: apply in arrival (sequence) order. It returns early only
    // when a store write fails.
    let mut worker = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            match codec::decode_bytes(&msg.payload) {
                Ok(txn) => match apply_sequenced(&store, msg.sequence, &txn, &parties).await {
                    Ok(outcome) => {
                        match &outcome {
                            ApplyOutcome::Applied => println!("[{}] applied seq={}", id, msg.sequence),
                            ApplyOutcome::Skipped => {}
                            ApplyOutcome::Rejected(r) => {
                                eprintln!("[{}] rejected seq={}: {}", id, msg.sequence, r)
                            }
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
                    Err(e) => return Err(format!("[{}] store error at seq {}: {:?}", id, msg.sequence, e)),
                },
                // The sequencer hands every subscriber the same bytes, so an
                // undecodable payload is the sender's problem, not this node's.
                // No outcome is published for this sequence: a well-formed submission
                // always encodes, so this arm never fires for a request this node's
                // own submission service is waiting on. That request waits on the
                // sequence it encoded itself, and the wait's timeout is the client's,
                // per the spec — not this loop's, so there is nothing here to answer.
                Err(e) => eprintln!("[{}] undecodable payload seq={}: {}", id, msg.sequence, e),
            }
        }
        Ok(())
    });

    // Drain the stream promptly. Watch the worker at the same time, so a failed
    // apply stops the node now instead of waiting for the next message to arrive.
    loop {
        tokio::select! {
            incoming = stream.message() => match incoming? {
                Some(msg) => match tx.try_send(msg) {
                    Ok(()) => {}
                    // Durable catch-up is deferred, so a full queue is an error
                    // rather than silent loss.
                    Err(TrySendError::Full(_)) => return Err("participant apply queue overrun".into()),
                    // The worker is gone; await it below for the real cause.
                    Err(TrySendError::Closed(_)) => break,
                },
                None => break,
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
