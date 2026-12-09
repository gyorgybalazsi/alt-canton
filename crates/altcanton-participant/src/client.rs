//! gRPC client helpers. A submit goes through `altcanton_chain::Orderer`, which
//! `SequencerClient<Channel>` implements, so the one helper left is the connect.

use altcanton_auth::tls::ClientTls;
use altcanton_proto::SequencerClient;
use tonic::transport::Channel;

/// Connect to the synchronizer at `addr` (e.g. "http://127.0.0.1:50051"), plaintext.
pub async fn connect(addr: String) -> Result<SequencerClient<Channel>, tonic::transport::Error> {
    SequencerClient::connect(addr).await
}

/// Connect to the synchronizer at `addr`, over TLS for an `https://` address (issue #317's
/// design, D1). `tls` must be given exactly when the address is `https://`.
pub async fn connect_with(addr: &str, tls: Option<&ClientTls>)
    -> Result<SequencerClient<Channel>, Box<dyn std::error::Error + Send + Sync>>
{
    let channel = altcanton_auth::tls::endpoint(addr, tls)?.connect().await?;
    Ok(SequencerClient::new(channel))
}
