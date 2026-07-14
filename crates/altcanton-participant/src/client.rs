//! gRPC client helpers. In 3a the participant is a pure transport client: it
//! connects, submits, and subscribes to the ordered stream (no store, no
//! validation).

use altcanton_proto::{SequencerClient, SubmitRequest};
use tonic::transport::Channel;

/// Connect to the synchronizer at `addr` (e.g. "http://127.0.0.1:50051").
pub async fn connect(addr: String) -> Result<SequencerClient<Channel>, tonic::transport::Error> {
    SequencerClient::connect(addr).await
}

/// Submit an opaque payload for global ordering; returns the assigned sequence.
pub async fn submit(
    client: &mut SequencerClient<Channel>,
    sender: String,
    payload: Vec<u8>,
) -> Result<u64, tonic::Status> {
    let resp = client
        .submit(SubmitRequest { sender, payload })
        .await?
        .into_inner();
    Ok(resp.sequence)
}
