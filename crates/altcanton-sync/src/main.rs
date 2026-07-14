use altcanton_proto::SequencerServer;
use altcanton_sync::{SequencerHandle, SequencerService, SyncConfig};
use tonic::transport::Server;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = SyncConfig::parse(std::env::args().skip(1))?;
    let addr = cfg.listen.parse()?;
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle);
    println!("synchronizer: sequencer listening on {}", cfg.listen);
    Server::builder()
        .add_service(SequencerServer::new(svc))
        .serve(addr)
        .await?;
    Ok(())
}
