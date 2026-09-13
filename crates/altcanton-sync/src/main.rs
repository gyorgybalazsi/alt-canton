use altcanton_proto::SequencerServer;
use altcanton_sync::{SequencerHandle, SequencerService, SyncConfig, SYNCHRONIZER};
use tonic::transport::Server;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Newline-delimited JSON on stderr, filtered by RUST_LOG. The default is INFO,
    // so an unconfigured run reports what each node did as well as what went wrong.
    // A node that says nothing is then a node that did nothing, which is what the
    // 3a transport path needs: its whole output is one event per delivered message. There is no shared
    // helper for this block: the three copies are identical, which is what a tokio
    // or tonic binary does.
    //
    // Two lines can still reach stderr without being JSON. A config error, or a
    // mediator that stopped, leaves `main` with an `Err`, and Rust's `Termination`
    // writes `Error: <Debug>` itself.
    // And an unparseable RUST_LOG makes `from_env_lossy` print `ignoring ...` and
    // then run at the default, so a typo'd level shows neither events nor a
    // machine-readable reason.
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    // neo4rs talks at INFO about its connection pool — eight lines per demo run
    // about pool sizes and new connections, none of them about the ledger. This
    // cuts that target to WARN, which keeps every warning it raises: the
    // client-side-routing notice, and the two that matter, telling an operator that
    // a store URI's embedded credentials and its path are being ignored. An earlier
    // revision used `neo4rs=error` here and lost those two.
    //
    // Applied only when RUST_LOG carries directives, so the variable stays
    // authoritative. Tested for a non-empty value rather than for presence:
    // `RUST_LOG=` is set but supplies nothing, and `from_env_lossy` then yields the
    // same filter as an unset one. Matching on presence alone would drop this cut
    // for a shell wrapper or a compose file that exports the name empty.
    let filter = match std::env::var("RUST_LOG") {
        Ok(directives) if !directives.trim().is_empty() => filter,
        _ => filter.add_directive("neo4rs=warn".parse().expect("a literal directive")),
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
    // Subscribe, then spawn. Delivery is live-only, so a mediator that subscribed
    // inside its own spawned future could miss a tree submitted meanwhile: the
    // rule `altcanton_participant::run::subscribe` states, applied here. The event
    // sits between the two, so a line saying the mediator subscribed is written
    // only once it has.
    let mediator_cfg = cfg.mediator_config();
    let inbox = handle.subscribe(mediator_cfg.mediator.clone()).await;
    tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, "mediator subscribed");
    let mut mediator =
        tokio::spawn(altcanton_sync::mediator::run(handle.clone(), mediator_cfg, inbox));
    let svc = SequencerService::new(handle, cfg.parties.clone());
    // `node` here too. This event is outside the actor, so it has no span, and it
    // is the one event a reader of this binary's stream sees first.
    tracing::info!(node = SYNCHRONIZER, listen = %cfg.listen, "sequencer listening");
    let serving = Server::builder().add_service(SequencerServer::new(svc)).serve(addr);
    // **A stopped mediator stops the binary.** It returns when a verdict fails to
    // order, which can strand every recipient's locks, or when its inbox closes. The
    // inbox closes when the sequencer drops the mediator as a slow subscriber (§7),
    // or when the sequencer stops. A synchronizer serving submits with no mediator
    // behind it would sequence requests that never draw a verdict.
    tokio::select! {
        served = serving => served?,
        stopped = &mut mediator => {
            stopped??;
            return Err("the mediator's inbox closed".into());
        }
    }
    Ok(())
}
