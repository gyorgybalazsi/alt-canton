//! gRPC client helpers. In 3a the participant is a pure transport client: it
//! connects, submits, and subscribes to the ordered stream (no store, no
//! validation).

use altcanton_proto::{Envelope, SequencerClient, SubmitRequest};
use tonic::transport::Channel;

/// Connect to the synchronizer at `addr` (e.g. "http://127.0.0.1:50051").
pub async fn connect(addr: String) -> Result<SequencerClient<Channel>, tonic::transport::Error> {
    SequencerClient::connect(addr).await
}

/// Submit a batch of envelopes for global ordering; returns the assigned
/// sequence. The batch gets one sequence, per §7.1.
pub async fn submit(
    client: &mut SequencerClient<Channel>,
    sender: String,
    envelopes: Vec<Envelope>,
) -> Result<u64, tonic::Status> {
    let resp = client
        .submit(SubmitRequest { sender, envelopes })
        .await?
        .into_inner();
    Ok(resp.sequence)
}
