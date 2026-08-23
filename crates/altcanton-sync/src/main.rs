use altcanton_proto::SequencerServer;
use altcanton_sync::{SequencerHandle, SequencerService, SyncConfig};
use tonic::transport::Server;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Newline-delimited JSON on stderr, filtered by RUST_LOG. The default is WARN,
    // so an unconfigured run reports problems and nothing else. There is no shared
    // helper for this block: the participant binary and the Layer 3 demo carry the
    // same one, which is what a tokio or tonic binary does.
    //
    // Built before the config is parsed, so a bad flag is reported through the same
    // stream as everything else.
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::WARN.into())
        .from_env_lossy();
    // neo4rs warns once per connection that it does not do client-side routing.
    // This project connects to one local instance, so that warning names a risk
    // which cannot occur here, and four of them per demo run is exactly the noise
    // the WARN default exists to prevent. Applied only when RUST_LOG is unset, so
    // the variable stays authoritative: `RUST_LOG=warn` shows the warning again.
    let filter = match std::env::var_os("RUST_LOG") {
        Some(_) => filter,
        None => filter.add_directive("neo4rs=error".parse().expect("a literal directive")),
    };
    tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .init();

    let cfg = SyncConfig::parse(std::env::args().skip(1))?;
    let addr = cfg.listen.parse()?;
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle);
    tracing::info!(listen = %cfg.listen, "sequencer listening");
    Server::builder()
        .add_service(SequencerServer::new(svc))
        .serve(addr)
        .await?;
    Ok(())
}
