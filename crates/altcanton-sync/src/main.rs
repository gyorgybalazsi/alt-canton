use altcanton_chain::config::{ChainConfig, Ordering};
use altcanton_proto::SequencerServer;
use altcanton_model::Topology;
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_sync::on_chain::{self, ChainDomainConfig, Running};
use altcanton_sync::{SequencerHandle, SequencerService, SharedTopology, SyncConfig, TopologyAdminService,
    TopologySigners,
    INBOX, SYNCHRONIZER};
use altcanton_validation::topology::SigningKey;
use std::sync::Arc;
use tonic::transport::Server;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), BoxError> {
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
    // The SurrealDB client's own events are about its connection, not the ledger.
    // This cuts its target to WARN, which keeps every warning it raises and drops
    // the rest. Neo4j's client needed the same cut for its pool chatter; `=error`
    // would lose the client's warnings too, so it stays at WARN.
    //
    // Applied only when RUST_LOG carries directives, so the variable stays
    // authoritative. Tested for a non-empty value rather than for presence:
    // `RUST_LOG=` is set but supplies nothing, and `from_env_lossy` then yields the
    // same filter as an unset one. Matching on presence alone would drop this cut
    // for a shell wrapper or a compose file that exports the name empty.
    let filter = match std::env::var("RUST_LOG") {
        Ok(directives) if !directives.trim().is_empty() => filter,
        _ => filter.add_directive("surrealdb=warn".parse().expect("a literal directive")),
    };
    tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .init();

    let mut cfg = SyncConfig::parse(std::env::args().skip(1))?;
    match cfg.ordering {
        Ordering::Grpc => on_grpc(cfg).await,
        Ordering::Solana => {
            let chain = cfg.chain.take().expect("--ordering solana resolves a chain config");
            on_chain(cfg, chain).await
        }
    }
}

/// `--ordering grpc`: the in-memory sequencer serves `--listen`, and the mediator subscribes to it.
async fn on_grpc(cfg: SyncConfig) -> Result<(), BoxError> {
    let addr = cfg.listen.parse()?;
    let path = cfg.topology_keypair.as_ref().expect("--ordering grpc requires it");
    let topology_keypair = Arc::new(solana_keypair::read_keypair_file(path)
        .map_err(|e| format!("--topology-keypair {}: {e}", path.display()))?);
    // Piece 3: the domain starts empty, and every member and hosting arrives as a
    // topology transaction this process orders and folds.
    let topology = SharedTopology::new(Topology::genesis());
    // Piece 4: the sequencer holds the in-flight lock set, and only this mediator releases.
    let handle = SequencerHandle::spawn_with(cfg.domain.clone(), INBOX,
        altcanton_sync::order_locks::OrderLocks::new(cfg.mediator.clone(), cfg.lock_ttl));
    // Subscribe, then spawn. Delivery is live-only, so a mediator that subscribed
    // inside its own spawned future could miss a tree submitted meanwhile: the
    // rule `altcanton_participant::run::subscribe` states, applied here. The event
    // sits between the two, so a line saying the mediator subscribed is written
    // only once it has.
    // #306 A4a: every key the topology key may rotate to, beside the genesis key.
    let mut next = Vec::new();
    for path in &cfg.next_topology_keypairs {
        let k = solana_keypair::read_keypair_file(path)
            .map_err(|e| format!("--next-topology-keypair {}: {e}", path.display()))?;
        next.push(SigningKey::from_bytes(k.secret_bytes()));
    }
    let signers = TopologySigners::new(SigningKey::from_bytes(topology_keypair.secret_bytes()), next);
    let mediator_cfg = cfg.mediator_config(topology.clone(), signers.clone());
    let inbox = handle.subscribe(mediator_cfg.mediator.clone()).await;
    tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, "mediator subscribed");
    let mut mediator =
        tokio::spawn(altcanton_sync::mediator::run(handle.clone(), mediator_cfg, inbox));
    let svc = SequencerService::new(handle.clone());
    let admin = TopologyAdminService { orderer: handle, sender: SYNCHRONIZER.to_string(),
        signers, domain: cfg.domain.clone(), state: topology };
    // `node` here too. This event is outside the actor, so it has no span, and it
    // is the one event a reader of this binary's stream sees first.
    tracing::info!(node = SYNCHRONIZER, listen = %cfg.listen, domain = %cfg.domain,
        "sequencer listening");
    let serving = Server::builder().add_service(SequencerServer::new(svc))
        .add_service(TopologyAdminServer::new(admin)).serve(addr);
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

/// `--ordering solana`: `--listen` serves the relay, the chain assigns every sequence, and the
/// mediator reads the chain rather than an in-process subscription. **No sequencer runs here.**
/// `altcanton_sync::on_chain::start` does the work once the keys are read.
async fn on_chain(cfg: SyncConfig, chain: ChainConfig) -> Result<(), BoxError> {
    let relay_keypair = cfg.relay_keypair.as_ref().expect("--ordering solana requires it");
    let relay_keypair = Arc::new(
        solana_keypair::read_keypair_file(relay_keypair)
            .map_err(|e| format!("--relay-keypair {}: {e}", relay_keypair.display()))?,
    );
    // **The relay's key derives the counter**, so a `--relay-key` naming another one would point
    // every reader at a counter this process never writes. Refused here, where the message can
    // name both keys, rather than leaving every participant idling on an empty history.
    //
    // The comparison lives in `altcanton_chain::config` because that module already imports
    // `solana_address::Address`, and because a free function can be tested without a binary.
    let relay_key = solana_signer::Signer::pubkey(relay_keypair.as_ref());
    altcanton_chain::config::check_relay_key(&chain.relay_key, &relay_key)?;
    let batch_dir = cfg.batch_dir.clone().expect("--ordering solana requires it");
    // `RelayService::new` needs the directory to exist. Created here, with its parents, because
    // refusing to start over a missing directory helps nobody.
    std::fs::create_dir_all(&batch_dir)
        .map_err(|e| format!("--batch-dir {}: {e}", batch_dir.display()))?;
    let listener = tokio::net::TcpListener::bind(&cfg.listen).await
        .map_err(|e| format!("--listen {}: {e}", cfg.listen))?;

    let domain = ChainDomainConfig { mediator: cfg.mediator.clone(), domain: cfg.domain.clone(),
        relay_keypair, batch_dir, lock_ttl: cfg.lock_ttl, confirmation_timeout_ms: cfg.confirmation_timeout_ms,
        deadline_backstop_ms: cfg.deadline_backstop_ms, limits: cfg.limits,
        receipt_ttl: std::time::Duration::from_millis(cfg.receipt_ttl_ms),
        pruning_interval: std::time::Duration::from_millis(cfg.pruning_interval_ms),
        retention: altcanton_sync::relay::Retention { period: std::time::Duration::from_millis(cfg.retention_ms),
            min_sequences: cfg.retention_min_sequences } };
    let Running { serving, mut reading, mut mediator } = on_chain::start(&chain, domain, listener).await?;
    tokio::select! {
        served = serving => served??,
        stopped = &mut mediator => {
            stopped??;
            return Err("the mediator's inbox closed".into());
        }
        read = &mut reading => {
            read??;
            return Err("the chain reader ended".into());
        }
    }
    Ok(())
}
