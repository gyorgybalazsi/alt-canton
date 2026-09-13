//! gRPC client helpers. A submit goes through `altcanton_chain::Orderer`, which
//! `SequencerClient<Channel>` implements, so the one helper left is the connect.

use altcanton_proto::SequencerClient;
use tonic::transport::Channel;

/// Connect to the synchronizer at `addr` (e.g. "http://127.0.0.1:50051").
pub async fn connect(addr: String) -> Result<SequencerClient<Channel>, tonic::transport::Error> {
    SequencerClient::connect(addr).await
}
