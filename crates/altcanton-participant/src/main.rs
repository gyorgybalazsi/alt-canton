use altcanton_participant::client;
use altcanton_participant::config::ParticipantConfig;
use altcanton_participant::run;
use altcanton_proto::SubscribeRequest;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ParticipantConfig::parse(std::env::args().skip(1))?;
    println!(
        "participant {} (parties: {:?}) connecting to {}",
        cfg.id, cfg.parties, cfg.synchronizer
    );
    let mut c = client::connect(cfg.synchronizer.clone()).await?;

    // With a store the node runs the 3b view path: subscribe, decode, project,
    // validate and apply. `run::subscribe_and_apply` owns the subscription, so
    // `--submit` applies only to the 3a transport path below.
    if let Some(uri) = cfg.store_uri.clone() {
        // The view projects to the hosted parties. With none, the node witnesses
        // nothing, stores nothing, and still looks healthy — so refuse instead.
        if cfg.parties.is_empty() {
            return Err("--parties is required with --store-uri: it is the set the view projects to".into());
        }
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
        return run::subscribe_and_apply(c, store, cfg.id.clone(), parties, outcomes)
            .await
            .map_err(|e| -> Box<dyn std::error::Error> { e });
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
