//! `altcanton-explorer`: serve one participant's ledger to a browser.
//!
//! ```text
//! altcanton-explorer --node <participant-id> --store-uri <neo4j-uri> --participant <grpc-uri>
//!     [--store-user neo4j] [--store-pass neo4j] [--listen 127.0.0.1:8090]
//!     [--ui <dir>] [--catalog <file>] [--component <package>=<path>]...
//! ```
//!
//! `--node` is the participant's id, the one its hosting transactions name. `--store-uri` is that
//! participant's own database, and `--participant` its submission service. `--ui` is the
//! directory `cargo xtask build-explorer` writes, and defaults to it. `--catalog` replaces the
//! compiled-in catalog of the example packages. `--component` takes the participant's own flags:
//! with them the bridge checks the catalog and answers who controls a choice; without them it
//! serves the catalog unchecked.

use altcanton_explorer::{catalog, router, AppState, InterpHandle};
use altcanton_explorer_api::Info;
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_view::ParticipantStore;
use std::path::PathBuf;
use std::sync::Arc;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

type BoxError = Box<dyn std::error::Error>;

struct Config {
    node: String,
    store_uri: String,
    store_user: String,
    store_pass: String,
    participant: String,
    listen: String,
    ui: PathBuf,
    catalog: Option<PathBuf>,
    components: Vec<(String, PathBuf)>,
}

fn parse(mut it: impl Iterator<Item = String>) -> Result<Config, String> {
    let (mut node, mut store_uri, mut participant) = (None, None, None);
    let mut cfg = Config {
        node: String::new(),
        store_uri: String::new(),
        store_user: "neo4j".into(),
        store_pass: "neo4j".into(),
        participant: String::new(),
        listen: "127.0.0.1:8090".into(),
        ui: PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../explorer-ui/dist")),
        catalog: None,
        components: Vec::new(),
    };
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--node" => node = Some(value()?),
            "--store-uri" => store_uri = Some(value()?),
            "--store-user" => cfg.store_user = value()?,
            "--store-pass" => cfg.store_pass = value()?,
            "--participant" => participant = Some(value()?),
            "--listen" => cfg.listen = value()?,
            "--ui" => cfg.ui = value()?.into(),
            "--catalog" => cfg.catalog = Some(value()?.into()),
            "--component" => {
                let v = value()?;
                let (pkg, path) = v.split_once('=')
                    .ok_or_else(|| format!("--component takes <package>=<path>, not {v}"))?;
                cfg.components.push((pkg.to_string(), path.into()));
            }
            other => return Err(format!("unknown flag {other}")),
        }
    }
    cfg.node = node.ok_or("--node is required")?;
    cfg.store_uri = store_uri.ok_or("--store-uri is required")?;
    cfg.participant = participant.ok_or("--participant is required")?;
    Ok(cfg)
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // The participant's block, for the reason its own comment gives about neo4rs.
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    let filter = match std::env::var("RUST_LOG") {
        Ok(directives) if !directives.trim().is_empty() => filter,
        _ => filter.add_directive("neo4rs=warn".parse().expect("a literal directive")),
    };
    tracing_subscriber::fmt()
        .json()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .init();

    let cfg = parse(std::env::args().skip(1))?;
    // The explorer only reads, so it never bootstraps: a missing schema is the participant's to
    // write, and a store this bridge created would be one no participant owns.
    let store = ParticipantStore::connect(&cfg.node, &cfg.store_uri, &cfg.store_user, &cfg.store_pass).await?;
    let participant = SubmissionClient::new(
        tonic::transport::Endpoint::from_shared(cfg.participant.clone())?.connect_lazy());

    let raw = match &cfg.catalog {
        Some(path) => catalog::parse(&std::fs::read_to_string(path)
            .map_err(|e| format!("--catalog {}: {e}", path.display()))?)?,
        None => catalog::parse(catalog::EXAMPLES)?,
    };
    let (interp, catalog) = if cfg.components.is_empty() {
        tracing::warn!("no --component given: the catalog is served unchecked");
        (None, raw)
    } else {
        let interp = InterpHandle::spawn(cfg.components.clone())?;
        let (checked, problems) = catalog::verify(raw, &interp).await;
        for p in problems {
            tracing::warn!(problem = %p, "a catalog entry was dropped");
        }
        (Some(interp), checked)
    };

    let ui = cfg.ui.join("index.html").is_file().then(|| cfg.ui.clone());
    if ui.is_none() {
        tracing::warn!(dir = %cfg.ui.display(), "no built UI there; run `cargo xtask build-explorer`");
    }
    let state = Arc::new(AppState {
        store,
        participant,
        info: Info { node: cfg.node.clone(), participant: cfg.participant.clone() },
        catalog,
        ui,
        interp,
    });
    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    tracing::info!(node = %cfg.node, listen = %listener.local_addr()?, "explorer serving");
    println!("The explorer is at http://{}", listener.local_addr()?);
    axum::serve(listener, router(state)).await?;
    Ok(())
}
