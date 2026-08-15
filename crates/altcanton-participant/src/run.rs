//! Subscribe -> decode -> apply loop. The gRPC stream is drained promptly into a
//! bounded channel; a single serial task applies each transaction in sequence
//! order so the participant is never dropped by the sequencer mid-stream (3a's
//! slow-subscriber isolation). Local-queue overrun surfaces as an error.

use altcanton_model::PartyId;
use altcanton_proto::{codec, SequencerClient, SubscribeRequest};
use altcanton_view::{apply_sequenced, ApplyOutcome, ParticipantStore};
use tonic::transport::Channel;

const QUEUE: usize = 1024;

pub async fn subscribe_and_apply(
    mut client: SequencerClient<Channel>,
    store: ParticipantStore,
    id: String,
    parties: Vec<PartyId>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut stream = client
        .subscribe(SubscribeRequest { subscriber: id.clone() })
        .await?
        .into_inner();

    let (tx, mut rx) = tokio::sync::mpsc::channel::<altcanton_proto::SequencedMessage>(QUEUE);

    // Serial worker: apply in arrival (sequence) order.
    let worker = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            match codec::decode_bytes(&msg.payload) {
                Ok(txn) => match apply_sequenced(&store, msg.sequence, &txn, &parties).await {
                    Ok(ApplyOutcome::Applied) => println!("[{}] applied seq={}", id, msg.sequence),
                    Ok(ApplyOutcome::Skipped) => {}
                    Ok(ApplyOutcome::Rejected(r)) => eprintln!("[{}] rejected seq={}: {}", id, msg.sequence, r),
                    Err(e) => eprintln!("[{}] store error seq={}: {:?}", id, msg.sequence, e),
                },
                Err(e) => eprintln!("[{}] undecodable payload seq={}: {}", id, msg.sequence, e),
            }
        }
    });

    // Drain the stream promptly; if the local queue is full, that is an error
    // (durable catch-up is deferred), not silent loss.
    while let Some(msg) = stream.message().await? {
        if tx.try_send(msg).is_err() {
            return Err("participant apply queue overrun".into());
        }
    }
    drop(tx);
    worker.await?;
    Ok(())
}
