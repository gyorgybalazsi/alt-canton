use altcanton_chain::config::ChainConfig;
use altcanton_chain::reader::{self, Start};
use altcanton_chain::{Delivery, Orderer};
use altcanton_participant::client;
use altcanton_participant::config::ParticipantConfig;
use altcanton_participant::run;
use altcanton_participant::submission::SubmissionService;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::{Envelope, SubscribeRequest};
use altcanton_store::Neo4jStore;
use altcanton_view::ParticipantStore;
use std::time::Duration;
use tokio_stream::Stream;
use tonic::transport::Server;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

type BoxError = Box<dyn std::error::Error>;

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // The same block as the synchronizer binary and the demo. See the comment in
    // crates/altcanton-sync/src/main.rs for why there is no shared helper, and for
    // the two ways stderr can carry a line that is not JSON.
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

    let mut cfg = ParticipantConfig::parse(std::env::args().skip(1))?;
    // Joined rather than recorded with `?`, for the reason submission.rs gives:
    // `Debug` on a `Vec<String>` puts escaped Rust syntax into the JSON.
    tracing::info!(
        node = %cfg.id,
        parties = %cfg.parties.join(","),
        // The chain path has no synchronizer to name, and the relay is what it talks to.
        synchronizer = %cfg.synchronizer.clone().unwrap_or_default(),
        ordering = ?cfg.ordering,
        "participant starting"
    );
    match cfg.chain.take() {
        Some(chain) => on_chain(cfg, chain).await,
        None => on_grpc(cfg).await,
    }
}

/// `--ordering grpc`: subscribe to the synchronizer and order through it.
async fn on_grpc(cfg: ParticipantConfig) -> Result<(), BoxError> {
    let synchronizer = cfg.synchronizer.clone().expect("--ordering grpc requires --synchronizer");
    let mut c = client::connect(synchronizer).await?;

    if let Some(uri) = cfg.store_uri.clone() {
        let store = connect_store(&cfg, &uri).await?;
        // Delivery is live-only. A submission sequenced before this participant
        // subscribes never reaches it, and the request then waits for an outcome
        // that cannot arrive. So register first, and bind the listener only after.
        let stream = run::subscribe(&mut c, &cfg.id, &cfg.parties)
            .await
            .map_err(|e| -> BoxError { e })?;
        // The gRPC stream carries no cursor, so no delivery ever reads this bound. The chain
        // path passes `--fetch-timeout-ms` instead.
        return serve(cfg, store, stream, c, reader::DEFAULT_FETCH_TIMEOUT).await;
    }

    // 3a behaviour: subscribe first (live-only), so the node observes its own
    // submission in the ordered stream, then report what arrives.
    let stream = c
        .subscribe(SubscribeRequest { subscriber: cfg.id.clone(), parties: cfg.parties.clone() })
        .await?
        .into_inner();
    report(cfg, stream, c).await
}

/// `--ordering solana`: read the chain and order on it. The synchronizer runs no sequencer here,
/// so nothing is dialled but the relay and the RPC endpoint.
async fn on_chain(cfg: ParticipantConfig, chain: ChainConfig) -> Result<(), BoxError> {
    let orderer = chain.orderer(&cfg.id)?;

    if let Some(uri) = cfg.store_uri.clone() {
        let store = connect_store(&cfg, &uri).await?;
        // **A persisted store resumes, a fresh one starts live, and a mixed one is refused.**
        // The watermark alone is not enough: the reader pages by signature. `start_from` holds
        // the decision and its reasons, because no test here runs a binary.
        // One domain, the default: this binary reads one ordering authority until
        // its configuration can name several.
        let domain = altcanton_model::DomainId::default_domain();
        let start = reader::start_from(
            store.applied_seq(&domain).await?, store.last_signature(&domain).await?.as_deref())?;
        tracing::info!(node = %cfg.id, start = ?start, "reading the chain");
        let stream = reader::read(chain.reader(&cfg.id), start).await?;
        return serve(cfg, store, stream, orderer, chain.fetch_timeout).await;
    }

    let stream = reader::read(chain.reader(&cfg.id), Start::Live).await?;
    report(cfg, stream, orderer).await
}

async fn connect_store(cfg: &ParticipantConfig, uri: &str) -> Result<ParticipantStore, BoxError> {
    let store = ParticipantStore::connect(
        &cfg.id,
        uri,
        cfg.store_user.as_deref().unwrap_or("neo4j"),
        cfg.store_pass.as_deref().unwrap_or("neo4j"),
    )
    .await?;
    store.bootstrap().await?;
    Ok(store)
}

/// The 3b view path: project, validate and apply every delivery, and serve submissions when
/// `--listen` is given. **One function for both orderings**, because only the stream and the
/// orderer differ between them.
async fn serve<S, M, E, O>(
    cfg: ParticipantConfig,
    store: ParticipantStore,
    stream: S,
    orderer: O,
    queue_wait: Duration,
) -> Result<(), BoxError>
where
    S: Stream<Item = Result<M, E>> + Unpin + Send + 'static,
    M: Into<Delivery> + Send + 'static,
    E: Into<Box<dyn std::error::Error + Send + Sync>> + Send + 'static,
    O: Orderer + Clone + Send + Sync + 'static,
{
    let parties: Vec<altcanton_model::PartyId> =
        cfg.parties.iter().cloned().map(altcanton_model::PartyId).collect();

    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    // Taken before `store` moves into the apply loop. `Neo4jStore` clones as a
    // handle onto one pool, so the service opens no second connection.
    let submission_store: Neo4jStore = store.inner.clone();

    // The apply loop takes the sender itself, not a clone, so it holds the last
    // one. A broadcast channel closes only when every sender drops, and a sender
    // kept here would leave a request waiting on a loop that has stopped.
    // Subscribed only when `--listen` is given: without it nothing would ever read
    // it, and a live, never-read receiver would make `send`'s "nothing is
    // subscribed" comment in `run.rs` false for this binary.
    let submission_outcomes = cfg.listen.is_some().then(|| outcomes.subscribe());

    let mut apply = tokio::spawn(run::apply_stream(
        vec![(altcanton_model::DomainId::default_domain(), stream)],
        store,
        cfg.id.clone(),
        parties,
        run::default_route(cfg.mediator.clone(), orderer.clone()),
        cfg.components.clone(),
        outcomes,
        queue_wait,
    ));

    let Some(listen) = cfg.listen.clone() else {
        return apply.await?.map_err(|e| -> BoxError { e });
    };

    let svc = SubmissionService::new(
        cfg.id.clone(),
        cfg.parties.clone(),
        cfg.party_map.clone(),
        altcanton_model::DomainId::default_domain(),
        cfg.mediator.clone(),
        submission_store,
        cfg.components.clone(),
        orderer,
        submission_outcomes.expect("--listen was Some, so outcomes was subscribed above"),
    );
    // Worded as a start, not a success: the bind that could still fail happens
    // inside the spawned `serve` below, after this reports.
    tracing::info!(node = %cfg.id, listen = %listen, "submission service starting");
    let addr = listen.parse()?;
    let mut serving =
        tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc)).serve(addr));

    // A participant whose apply loop stopped would accept submissions whose
    // outcome it can never report, answering every one with Aborted. Stop
    // instead, with the apply loop's own error.
    tokio::select! {
        applied = &mut apply => {
            applied?.map_err(|e| -> BoxError { e })?;
            Ok(())
        }
        served = &mut serving => {
            served??;
            Ok(())
        }
    }
}

/// The 3a transport path: submit once if asked, then report what arrives. No store, no apply.
///
/// Every event below is INFO, and so is the default filter. This path's whole
/// output is one event per delivered message, and it printing nothing on an
/// unconfigured run is what settled the default level — see CLAUDE.md, "Logging
/// is `tracing`".
async fn report<S, M, E, O>(cfg: ParticipantConfig, mut stream: S, orderer: O) -> Result<(), BoxError>
where
    S: Stream<Item = Result<M, E>> + Unpin,
    M: Into<Delivery>,
    E: std::error::Error + Send + Sync + 'static,
    O: Orderer,
{
    use tokio_stream::StreamExt;
    if let Some(payload) = cfg.submit.clone() {
        let seq = orderer
            .submit(cfg.id.clone(), vec![Envelope::broadcast(payload.into_bytes())])
            .await?;
        tracing::info!(node = %cfg.id, seq, "submitted payload");
    }
    while let Some(item) = stream.next().await {
        let m = item?.into().message;
        // The 3a path has no store and no apply loop, so this event has no span to
        // sit in. `node` as a field is what carries the identity here.
        tracing::info!(
            node = %cfg.id,
            seq = m.sequence,
            sender = %m.sender,
            envelopes = m.envelopes.len(),
            bytes = m.envelopes.iter().map(|e| e.payload.len()).sum::<usize>(),
            "delivered"
        );
    }
    Ok(())
}
