use altcanton_participant::client;
use altcanton_participant::config::ParticipantConfig;
use altcanton_proto::SubscribeRequest;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ParticipantConfig::parse(std::env::args().skip(1))?;
    println!(
        "participant {} (parties: {:?}) connecting to {}",
        cfg.id, cfg.parties, cfg.synchronizer
    );
    let mut c = client::connect(cfg.synchronizer.clone()).await?;
    // Subscribe first (live-only): registering before submitting guarantees the
    // node observes its own submission in the ordered stream.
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
