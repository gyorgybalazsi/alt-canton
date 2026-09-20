use altcanton_chain::Orderer;
use altcanton_participant::client;
use altcanton_participant::config::ParticipantConfig;
use altcanton_participant::run;
use altcanton_participant::submission::SubmissionService;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::{Envelope, SubscribeRequest};
use tonic::transport::Server;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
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

    let cfg = ParticipantConfig::parse(std::env::args().skip(1))?;
    // Joined rather than recorded with `?`, for the reason submission.rs gives:
    // `Debug` on a `Vec<String>` puts escaped Rust syntax into the JSON.
    tracing::info!(
        node = %cfg.id,
        parties = %cfg.parties.join(","),
        synchronizer = %cfg.synchronizer.clone().unwrap_or_default(),
        "participant starting"
    );
    let mut c = client::connect(
        cfg.synchronizer.clone().ok_or("--ordering grpc requires --synchronizer")?,
    )
    .await?;

    // With a store the node runs the 3b view path: subscribe, decode, project,
    // validate and apply. This block owns the subscription (`run::subscribe`
    // then `run::apply_stream`), so `--submit` applies only to the 3a transport
    // path below.
    if let Some(uri) = cfg.store_uri.clone() {
        // The view path owns the subscription and never returns, so it cannot
        // also submit. Say so rather than accepting the flag and ignoring it.
        if cfg.submit.is_some() {
            return Err("--submit is not supported with --store-uri: a node applying the stream cannot also submit".into());
        }
        let parties: Vec<altcanton_model::PartyId> =
            cfg.parties.iter().cloned().map(altcanton_model::PartyId).collect();
        let store = altcanton_view::ParticipantStore::connect(
            &cfg.id,
            &uri,
            cfg.store_user.as_deref().unwrap_or("neo4j"),
            cfg.store_pass.as_deref().unwrap_or("neo4j"),
        )
        .await?;
        store.bootstrap().await?;

        let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
        // Taken before `store` moves into the apply loop. `Neo4jStore` clones as a
        // handle onto one pool, so the service opens no second connection.
        let submission_store = store.inner.clone();

        // The apply loop takes the sender itself, not a clone, so it holds the last
        // one. A broadcast channel closes only when every sender drops, and a sender
        // kept here would leave a request waiting on a loop that has stopped.
        // Subscribed only when `--listen` is given, and before `outcomes` moves
        // into the apply loop below: without `--listen` nothing would ever read
        // it, and a live, never-read receiver would make `send`'s "nothing is
        // subscribed" comment in `run.rs` false for this binary.
        let submission_outcomes = cfg.listen.is_some().then(|| outcomes.subscribe());

        // Delivery is live-only. A submission sequenced before this participant
        // subscribes never reaches it, and the request then waits for an outcome
        // that cannot arrive. So register first, and bind the listener only after.
        let stream = run::subscribe(&mut c, &cfg.id, &cfg.parties)
            .await
            .map_err(|e| -> Box<dyn std::error::Error> { e })?;
        let mut apply = tokio::spawn(run::apply_stream(
            stream,
            store,
            cfg.id.clone(),
            parties,
            cfg.mediator.clone(),
            cfg.components.clone(),
            c.clone(),
            outcomes,
            altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        ));

        let Some(listen) = cfg.listen.clone() else {
            return apply.await?.map_err(|e| -> Box<dyn std::error::Error> { e });
        };

        let svc = SubmissionService::new(
            cfg.id.clone(),
            cfg.parties.clone(),
            cfg.party_map.clone(),
            cfg.mediator.clone(),
            submission_store,
            cfg.components.clone(),
            c.clone(),
            submission_outcomes.expect("--listen was Some, so outcomes was subscribed above"),
        );
        // Worded as a start, not a success: the bind that could still fail happens
        // inside the spawned `serve` below, after this reports.
        tracing::info!(node = %cfg.id, listen = %listen, "submission service starting");
        let addr = listen.parse()?;
        let mut serving = tokio::spawn(
            Server::builder().add_service(SubmissionServer::new(svc)).serve(addr),
        );

        // A participant whose apply loop stopped would accept submissions whose
        // outcome it can never report, answering every one with Aborted. Stop
        // instead, with the apply loop's own error.
        tokio::select! {
            applied = &mut apply => {
                applied?.map_err(|e| -> Box<dyn std::error::Error> { e })?;
                return Ok(());
            }
            served = &mut serving => {
                served??;
                return Ok(());
            }
        }
    }

    // 3a behaviour: subscribe first (live-only), so the node observes its own
    // submission in the ordered stream, then report what arrives.
    //
    // Every event below is INFO, and so is the default filter. This path's whole
    // output is one event per delivered message, and it printing nothing on an
    // unconfigured run is what settled the default level — see CLAUDE.md, "Logging
    // is `tracing`".
    let mut stream = c
        .subscribe(SubscribeRequest { subscriber: cfg.id.clone(), parties: cfg.parties.clone() })
        .await?
        .into_inner();
    if let Some(payload) = cfg.submit.clone() {
        let seq = Orderer::submit(
            &c,
            cfg.id.clone(),
            vec![Envelope::broadcast(payload.into_bytes())],
        )
        .await?;
        tracing::info!(node = %cfg.id, seq, "submitted payload");
    }
    while let Some(m) = stream.message().await? {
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
