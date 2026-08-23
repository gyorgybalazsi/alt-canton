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
    // Those two also quiet `neo4rs` below ERROR. This binary does not, because it
    // links no store — `cargo tree -p altcanton-sync -e normal` finds no neo4rs, so
    // the directive could never match a callsite here.
    //
    // Built first, so the config errors below report through it. They do not
    // entirely: `?` out of `main` goes through Rust's `Termination`, which writes
    // one `Error: <Debug>` line straight to stderr rather than through this
    // subscriber, so a config failure is the one line that is not JSON.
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
