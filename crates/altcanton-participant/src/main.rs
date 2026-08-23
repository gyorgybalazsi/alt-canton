use altcanton_participant::client;
use altcanton_participant::config::ParticipantConfig;
use altcanton_participant::run;
use altcanton_participant::submission::SubmissionService;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::SubscribeRequest;
use tonic::transport::Server;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ParticipantConfig::parse(std::env::args().skip(1))?;
    println!(
        "participant {} (parties: {:?}) connecting to {}",
        cfg.id, cfg.parties, cfg.synchronizer
    );
    let mut c = client::connect(cfg.synchronizer.clone()).await?;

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
        let stream = run::subscribe(&mut c, &cfg.id)
            .await
            .map_err(|e| -> Box<dyn std::error::Error> { e })?;
        let mut apply = tokio::spawn(run::apply_stream(
            stream,
            store,
            cfg.id.clone(),
            parties,
            outcomes,
        ));

        let Some(listen) = cfg.listen.clone() else {
            return apply.await?.map_err(|e| -> Box<dyn std::error::Error> { e });
        };

        let svc = SubmissionService::new(
            cfg.id.clone(),
            cfg.parties.clone(),
            submission_store,
            cfg.components.clone(),
            c.clone(),
            submission_outcomes.expect("--listen was Some, so outcomes was subscribed above"),
        );
        // Worded as a start, not a success: the bind that could still fail happens
        // inside the spawned `serve` below, after this prints.
        println!("participant {}: submission service starting on {}", cfg.id, listen);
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
    // submission in the ordered stream, then log what arrives.
    let mut stream = c
        .subscribe(SubscribeRequest { subscriber: cfg.id.clone() })
        .await?
        .into_inner();
    if let Some(payload) = cfg.submit.clone() {
        let seq = client::submit(&mut c, cfg.id.clone(), payload.into_bytes()).await?;
        println!("[{}] submitted payload at seq={}", cfg.id, seq);
    }
    while let Some(m) = stream.message().await? {
        println!(
            "[{}] seq={} sender={} bytes={}",
            cfg.id,
            m.sequence,
            m.sender,
            m.payload.len()
        );
    }
    Ok(())
}
