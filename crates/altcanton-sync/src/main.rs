use altcanton_proto::SequencerServer;
use altcanton_sync::{SequencerHandle, SequencerService, SyncConfig};
use tonic::transport::Server;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Newline-delimited JSON on stderr, filtered by RUST_LOG. The default is WARN,
    // so an unconfigured run reports problems and nothing else. There is no shared
    // helper for this block: the three copies are identical, which is what a tokio
    // or tonic binary does.
    //
    // Two lines can still reach stderr without being JSON. A config error leaves
    // `main` through `?`, and Rust's `Termination` writes `Error: <Debug>` itself.
    // And an unparseable RUST_LOG makes `from_env_lossy` print `ignoring ...` and
    // then run at the default, so a typo'd level shows neither events nor a
    // machine-readable reason.
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::WARN.into())
        .from_env_lossy();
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
