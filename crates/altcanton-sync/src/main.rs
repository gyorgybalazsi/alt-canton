use altcanton_chain::config::{ChainConfig, Ordering};
use altcanton_chain::reader::{self, Start};
use altcanton_chain::solana;
use altcanton_proto::relay_proto::relay_server::RelayServer;
use altcanton_proto::{SequencedMessage, SequencerServer};
use altcanton_model::Topology;
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_chain::relay::MemberView;
use altcanton_sync::{CatchUp, RelayService, SequencerHandle, SequencerService, SharedTopology, SyncConfig,
    TopologyAdminService, TopologyKey, SYNCHRONIZER};
use altcanton_validation::topology::SigningKey;
use std::sync::Arc;
use tokio::sync::mpsc;
use tonic::transport::Server;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

type BoxError = Box<dyn std::error::Error>;

/// How many deliveries wait for the mediator before the chain reader waits for it. It matches the
/// depth `SequencerHandle::spawn` gives the mediator's subscription on the gRPC path.
const INBOX: usize = 1024;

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
    let mediator_cfg = cfg.mediator_config(topology.clone(),
        SigningKey::from_bytes(topology_keypair.secret_bytes()));
    let inbox = handle.subscribe(mediator_cfg.mediator.clone()).await;
    tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, "mediator subscribed");
    let mut mediator =
        tokio::spawn(altcanton_sync::mediator::run(handle.clone(), mediator_cfg, inbox));
    let svc = SequencerService::new(handle.clone());
    let admin = TopologyAdminService { orderer: handle, sender: SYNCHRONIZER.to_string(),
        signer: topology_keypair, domain: cfg.domain.clone(), state: topology };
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
async fn on_chain(cfg: SyncConfig, chain: ChainConfig) -> Result<(), BoxError> {
    let addr = cfg.listen.parse()?;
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

    // Piece 4: the mediator orders with this process's `--keypair`, so that key alone may release
    // locks, and `--lock-ttl` is N9's `D`. Both are fixed when the counter is created.
    let mediator_key = solana_signer::Signer::pubkey(&chain.keypair);
    let created = solana::initialize_if_absent(&chain.rpc(), &relay_keypair, &mediator_key, cfg.lock_ttl)
        .await?;
    tracing::info!(node = SYNCHRONIZER, counter = %solana::counter_address(&relay_key), created,
        "the ordering counter is ready");

    // T6: on the chain the synchronizer's own `--keypair` is the topology key, and
    // the mediator's member entry is implied by genesis, so the reader can
    // attribute the first topology transaction.
    let topology_keypair = Arc::new(chain.keypair.insecure_clone());
    let topology_key = solana_signer::Signer::pubkey(topology_keypair.as_ref()).to_bytes();
    // K11: the same key signs the mediator's verdicts.
    let verdict_key = SigningKey::from_bytes(topology_keypair.secret_bytes());
    let topology = SharedTopology::new(Topology::genesis_with_members(
        [(cfg.mediator.clone(), Some(topology_key))]));
    // Piece 3: the relay, the mediator's submitter and its reader all read the member list off
    // this one topology, which the pump and the mediator fold.
    let members = MemberView::new(topology.clone());
    // The mediator's own submitter and its own view of the chain. **It reads from genesis**
    // (T9), because every member and hosting is in that history, and it settles only what the
    // chain orders from the live head on: this piece persists no mediator state.
    let orderer = chain.orderer(&cfg.mediator, &members)?;
    let reading_config = chain.reader(&cfg.mediator, cfg.domain.as_str(), &members);
    let below = reader::live_head(&reading_config).await?;
    let stream = reader::read(reading_config, Start::Genesis).await?;
    let (tx, inbox) = mpsc::channel::<SequencedMessage>(INBOX);
    let admin = TopologyAdminService { orderer: chain.orderer(&cfg.mediator, &members)?,
        sender: cfg.mediator.clone(), signer: topology_keypair, domain: cfg.domain.clone(),
        state: topology.clone() };
    let catch_up = CatchUp { below, topology: topology.clone(),
        key: TopologyKey { domain: cfg.domain.clone(), key: topology_key }, node: SYNCHRONIZER.to_string() };
    // The pump is `altcanton_sync::pump`, a function rather than a block, so that a test can
    // drive it. Nothing in this repository runs a binary.
    let mut reading = tokio::spawn(altcanton_sync::pump(stream, tx, Some(catch_up)));
    tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, live_head = below,
        "mediator reading the chain from genesis");
    let mut mediator =
        tokio::spawn(altcanton_sync::mediator::run(orderer, cfg.mediator_config(topology, verdict_key),
            inbox));

    let svc = RelayService::new(relay_keypair, members, batch_dir);
    tracing::info!(node = SYNCHRONIZER, listen = %cfg.listen, domain = %cfg.domain,
        "relay listening");
    let serving = Server::builder().add_service(RelayServer::new(svc))
        .add_service(TopologyAdminServer::new(admin)).serve(addr);
    tokio::select! {
        served = serving => served?,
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
