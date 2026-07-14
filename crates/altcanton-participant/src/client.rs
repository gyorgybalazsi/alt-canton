//! gRPC client helpers. In 3a the participant is a pure transport client: it
//! connects, subscribes, and logs the ordered stream (no store, no validation).

use altcanton_proto::SequencerClient;
use tonic::transport::Channel;

/// Connect to the synchronizer at `addr` (e.g. "http://127.0.0.1:50051").
pub async fn connect(addr: String) -> Result<SequencerClient<Channel>, tonic::transport::Error> {
    SequencerClient::connect(addr).await
}
